use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant as Reading};

use serde_json::{Value, json};

use super::super::cell::channel::{Call, Replied, Reply, SOCKET};
use super::super::cell::commands::{self, Seen, last_open, own_euid, readied, taken};
use super::super::cell::exercise::{
    Ended, Exercise, end_record, record_name, start_record, tenure_record,
};
use super::super::cell::inputs::Base;
use super::super::cell::ledger::{Book, Header, LEDGER, Ledger, Line};
use super::super::cell::measure::{Stopped, clock_us};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Fate, Pattern as Acts};
use super::super::cell::rules::{Arm, Event, Opening};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::super::cell::units::{Live, Units, stated_over};
use super::commands::counted;
use super::commands_tests::{FIRST_BOOT, Raised, SPAN, based, rebooted, unhooked};
use super::crash::{
    Handed, Interrupted, JUDGED, Lacking, MARKED, NO_IDENTITY, NODE_LATE, Noted, Reused, STOOD,
    Shared, Signals, StateDir, Stream, Timing, UNPROVEN_STOP, Word, checking, filled, filling,
    filling_with, kill_run, kill_words, misses, owing, reported, reusing, ruled, settled, streamed,
    unplaced, unreached, watched,
};
use super::hold::Arming;
use super::instant_tests::heard;
use super::instants::{Armed, Given, Instant, Record, Watch, line, recorded, refilled, watching};
use super::owner::{SERVICING, Tenured};
use super::owner_tests::{Doubled, Paced, PacedTicks, Run, SEED, rig, shape};
use super::reading_tests::By;
use super::successor::Taking;
use super::successor_tests::local;
use super::takeover;
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::failover::record::LocalRecord;
use crate::storage::device::sim::{SimControl, Stage};
use crate::storage::owner_fixture::TestPlatform;

const KEYS: u64 = 8;
pub(super) const WORKLOAD: &[u8] = include_bytes!("../cell/fixtures/workload.json");
const FIXTURE: &str = "src/storage/device/spdk/hardware_tests/cell/fixtures/workload.json";

/// One cycle over a simulated device: the state directory of its tenures, the exercise its commands read, and
/// the pattern that exercise's workload gives.
pub(super) struct Cycle {
    pub(super) setup: Setup,
    pub(super) exercise: Exercise,
    pub(super) acts: Acts,
}

impl Cycle {
    pub(super) fn new() -> Self {
        Self::of(KEYS)
    }

    /// A cycle whose exercise states `keys` keys.
    pub(super) fn of(keys: u64) -> Self {
        let setup = owner_setup();
        super::owner_tests::bind_alone(&setup);
        let exercise = Exercise {
            base: based(&setup.state),
            workload: Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE),
            seed: SEED,
            keys,
            event: Event::Plain,
            arm: Arm::Event,
            peer: None,
            boundary: None,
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

    pub(super) fn dir(&self) -> &Path {
        &self.setup.state
    }

    pub(super) fn base(&self) -> &Base {
        &self.exercise.base
    }

    /// The records a gated start and its owner's command write around the tenure of `ordinal`: the start, tenure
    /// and ready records, the armed record of a start that was given an instant, and the record of a takeover's form.
    pub(super) fn started(&self, ordinal: u64, given: &Given) {
        let (base, dir) = (self.base(), self.dir());
        let start = start_record(base, ordinal, FIRST_BOOT, (1_000_000, None, None), true);
        state::publish(dir, &record_name("start", ordinal), start.as_bytes()).unwrap();
        let tenure = tenure_record(base, ordinal);
        state::publish(dir, &record_name("tenure", ordinal), tenure.as_bytes()).unwrap();
        readied(base, ordinal, &sha256_of(WORKLOAD)).unwrap();
        if given.instant.is_some() {
            assert_eq!(super::commands::armed(&self.exercise, given), 0);
        }
        takeover::lodged(base, ordinal, given.takeover).unwrap();
    }

    pub(super) fn ledger(&self) -> Ledger {
        let held = Book::open(self.dir(), &self.exercise.header()).unwrap();
        held.expect("the cycle's ledger").0
    }

    pub(super) fn record(&self, ordinal: u64) -> Option<Record> {
        Record::read(self.dir(), self.base(), ordinal).unwrap()
    }

    pub(super) fn report(&self, ordinal: u64) -> Value {
        let name = record_name("check", ordinal);
        let text = state::read(self.dir(), &name)
            .unwrap()
            .expect("the check report");
        serde_json::from_str(text.trim_end()).unwrap()
    }

    /// The end record that the owner's command writes behind a tenure of `ordinal` that stopped clean.
    pub(super) fn ended(&self, ordinal: u64) {
        let end = end_record(self.base(), ordinal, Ended::Clean);
        state::publish(self.dir(), &record_name("end", ordinal), end.as_bytes()).unwrap();
    }
}

/// What a case does to the device of a serving tenure: it runs at each service of the owner's rig.
pub(super) type Device = Box<dyn FnMut(&SimControl)>;

pub(super) fn untouched() -> Device {
    Box::new(|_| {})
}

/// `killable` arms the kill of a simulated owner: once `kill` is raised, no device command executes from the
/// owner's next service on, and the tenure's `stop` is raised. `device` runs ahead of each look at `kill`.
fn killable(rig: &mut Sim<'_>, kill: Arc<AtomicBool>, stop: Arc<AtomicBool>, mut device: Device) {
    let attached = Rc::new(RefCell::new(None::<SimControl>));
    let watched = Rc::clone(&attached);
    rig.watch = Some(Box::new(move |control| {
        let ended = watched.replace(control.cloned());
        // The rig drops its driver behind this call. The cache's table knows none of the recording disk's writes, so
        // without this a copy of the control could still land one from a buffer that the stop gave back.
        if let (None, Some(ended)) = (control, ended) {
            ended.drop_pending();
        }
    }));
    let servicing = move || {
        if let Some(control) = attached.borrow().as_ref() {
            device(control);
        }
        if !kill.load(Ordering::Acquire) {
            return;
        }
        if let Some(control) = attached.borrow().as_ref() {
            for token in control.ready(Stage::Execute) {
                control.hold(token);
            }
        }
        stop.store(true, Ordering::Release);
    };
    SERVICING.with(|hook| *hook.borrow_mut() = Some(Box::new(servicing)));
}

/// `tenure` runs the tenure of start `ordinal` on the calling thread under the watch of `given`'s instant, while
/// `commands` runs on a thread of its own once the open record stands. A park or a raised `kill` ends the tenure
/// as a kill does; the end of `commands` asks for its stop where no `kill` is raised. It returns the tenure, what
/// `commands` returned and how often the owner parked.
fn tenure<T: Send>(
    cycle: &Cycle,
    rigs: (&mut Sim<'_>, &mut Doubled),
    start: (u64, &Given),
    commands: impl FnOnce(&AtomicBool) -> T + Send,
) -> (Tenured, T, u32) {
    tenure_over(cycle, rigs, start, untouched(), commands)
}

/// `tenure_over` is [`tenure`] with `device` run at each service. A start that was given a takeover's form runs
/// over the recording disk and its shortened shape, as the owner's command runs one; the disk waits for no
/// terminal at its hand-back, since nothing services the simulated device there.
pub(super) fn tenure_over<T: Send>(
    cycle: &Cycle,
    rigs: (&mut Sim<'_>, &mut Doubled),
    start: (u64, &Given),
    device: Device,
    commands: impl FnOnce(&AtomicBool) -> T + Send,
) -> (Tenured, T, u32) {
    tenure_as(cycle, rigs, start, device, &Hosting::OWN, commands)
}

/// Whose tenure [`tenure_as`] runs. `taking` is the second host's takeover with that host's own record, and `None` for
/// the cycle's first host. `turn` runs on the owner's thread ahead of each reading of its turn clock, where the owner
/// holds none of the thread's hooks. `clock` is the clock of an armed tenure's disk, with the microseconds that the disk
/// waits for its terminals at the hand-back. `ended` takes the tenure once it returned, while the case's commands still
/// run. `threaded` gives the tenure's store lane and recovery helpers threads of their own, as a cell's owner has.
pub(super) struct Hosting<'h> {
    pub(super) taking: Option<(&'h Taking, &'h LocalRecord)>,
    pub(super) turn: &'h dyn Fn(),
    pub(super) clock: (fn() -> Option<u64>, u64),
    pub(super) ended: Option<&'h dyn Fn(&Tenured)>,
    pub(super) threaded: bool,
}

impl Hosting<'_> {
    pub(super) const OWN: Self = Self {
        taking: None,
        turn: &|| {},
        clock: (clock_us, 0),
        ended: None,
        threaded: false,
    };
}

/// `tenure_as` is [`tenure_over`] for the host of `hosting`.
pub(super) fn tenure_as<T: Send>(
    cycle: &Cycle,
    (rig, doubled): (&mut Sim<'_>, &mut Doubled),
    (ordinal, given): (u64, &Given),
    device: Device,
    hosting: &Hosting<'_>,
    commands: impl FnOnce(&AtomicBool) -> T + Send,
) -> (Tenured, T, u32) {
    cycle.started(ordinal, given);
    let (kill, stop) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    killable(rig, Arc::clone(&kill), Arc::clone(&stop), device);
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
            let requested = Raised(&requested);
            let begun = Reading::now();
            while !open.exists() && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            let done = commands(&kill);
            if kill.load(Ordering::Acquire) {
                std::mem::forget(requested);
            }
            done
        });
        let turns = PacedTicks::default();
        let (first, plain) = (ordinal == 1 && hosting.taking.is_none(), Run::of(ordinal));
        let run = Run {
            pattern: counted(&cycle.acts).refilling(refills).unwrap(),
            keys: KEYS,
            stop: Some(&stop),
            requested: Some(&requested),
            stops_at_open: false,
            patience_us: if first { 200_000 } else { 10_000_000 },
            ceiling_ns: super::commands::ceiling(
                super::hold::Armed::Nothing,
                given.ceiling_ns,
                cycle.base().limit_s,
            ),
            serving_clock: &Paced::open,
            ticks_ns: &|| {
                (hosting.turn)();
                turns.read()
            },
            shape: takeover::shortened(shape(), given.takeover).unwrap(),
            local: hosting
                .taking
                .map(|(_, record)| local(&cycle.setup, record)),
            successor: hosting.taking.map(|(taking, _)| taking),
            pair: hosting
                .taking
                .map_or(plain.pair, |(_, record)| record.pair()),
            threaded: hosting.threaded,
            ..plain
        };
        let inside = doubled.again();
        let armed = given.takeover.map(|form| takeover::Armed {
            former: hosting.taking.is_none(),
            form,
            dir: cycle.dir().to_path_buf(),
            base: cycle.base().clone(),
            ordinal,
            ends: takeover::shortened(shape(), given.takeover).unwrap().bytes,
            clock: hosting.clock.0,
            patience_us: hosting.clock.1,
        });
        let by = By(&cycle.setup, run);
        let (tenured, _) = takeover::tenured(rig, inside, Arming::Plain, by, armed);
        if let Some(ended) = hosting.ended {
            ended(&tenured);
        }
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

pub(super) fn fill(exercise: &Exercise, given: &Given) -> (i32, String) {
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
    let exit = filling(
        exercise,
        own_euid(),
        given,
        commands::remote,
        timing,
        &mut out,
    );
    (exit, String::from_utf8(out).unwrap())
}

/// A flag that is raised at this value's drop.
struct AtEnd(Arc<AtomicBool>);

impl Drop for AtEnd {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

thread_local! {
    /// The flags that the thread raises at its end. A thread's local values are dropped behind the return of
    /// the thread's closure. A flag that the fill's watcher lodges here from a call of the fill's output is
    /// therefore raised behind every store that the watcher's thread makes, that of the lost flag behind its
    /// error among them.
    static AT_END: RefCell<Vec<AtEnd>> = const { RefCell::new(Vec::new()) };
}

/// `at_end` lodges `flag` to be raised at the end of the calling thread, once.
fn at_end(flag: &Arc<AtomicBool>) {
    AT_END.with(|flags| {
        let mut flags = flags.borrow_mut();
        if !flags.iter().any(|lodged| Arc::ptr_eq(&lodged.0, flag)) {
            flags.push(AtEnd(Arc::clone(flag)));
        }
    });
}

/// `Relayed::flush` lodges `seen` with [`at_end`] when `text` starts with `\nHELD ` and ends with `last`: the
/// flag signals the fill's driver at the end of the flushing thread, the fill's watcher. A case can block in
/// `ahead` to hold `Relayed::flush` before it lodges `seen`, and in `first` to hold the first write of a line
/// ahead of its first byte.
struct Relayed<'s> {
    text: Vec<u8>,
    last: String,
    seen: Arc<AtomicBool>,
    first: Option<&'s (dyn Fn() + Sync)>,
    ahead: Option<&'s (dyn Fn() + Sync)>,
}

impl Relayed<'_> {
    fn of(instant: Instant, seen: &Arc<AtomicBool>) -> Self {
        Self {
            text: Vec::new(),
            last: format!("\nINSTANT {}\n", instant.word()),
            seen: Arc::clone(seen),
            first: None,
            ahead: None,
        }
    }
}

impl std::io::Write for Relayed<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if let Some(first) = self.first.take() {
            first();
        }
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.text.starts_with(b"\nHELD ") && self.text.ends_with(self.last.as_bytes()) {
            if let Some(ahead) = self.ahead {
                ahead();
            }
            at_end(&self.seen);
        }
        Ok(())
    }
}

/// `driven` waits for the end of the watcher that flushed a matching relay, fill completion, or expiry of `SPAN`
/// before setting `kill`.
fn driven(exercise: &Exercise, given: &Given, kill: &AtomicBool) -> ((i32, String), bool) {
    let instant = given.instant.expect("a fill at an instant");
    let (seen, returned) = (Arc::new(AtomicBool::new(false)), AtomicBool::new(false));
    let mut out = Relayed::of(instant, &seen);
    let (exit, live) = std::thread::scope(|threads| {
        let fill = threads.spawn(|| {
            let _returned = Raised(&returned);
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            filling(
                exercise,
                own_euid(),
                given,
                commands::remote,
                timing,
                &mut out,
            )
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

pub(super) fn check(exercise: &Exercise) -> (i32, String) {
    let mut out = Vec::new();
    let exit = check_into(exercise, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// `check_into` runs `check` over `exercise` with its lines written to `out`, and returns its exit.
fn check_into(exercise: &Exercise, out: &mut impl std::io::Write) -> i32 {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let seams = (commands::answering, commands::remote);
    let exercise = exercise.clone();
    checking(
        exercise,
        (own_euid(), None),
        &seen,
        seams,
        &mut clock_us,
        out,
    )
}

/// The report that a standing check of start `ordinal` hands: the record's name and `text`.
fn handed(ordinal: u64, text: &str) -> Handed {
    Handed {
        name: record_name("check", ordinal),
        text: text.to_owned(),
    }
}

/// The object of the line `out` holds under `tag`.
pub(super) fn tagged(out: &str, tag: &str) -> Option<Value> {
    let line = (out.lines()).find_map(|line| line.strip_prefix(tag)?.strip_prefix(' '))?;
    serde_json::from_str(line).ok()
}

/// The member `result` of a check report. Every report of a check states it, as a null where the cycle is no
/// result, so a report with no such member is none of them: `result_of` panics on one, where indexing the
/// report would read the absent member as a null.
fn result_of(report: &Value) -> &Value {
    let stated = report.get("result");
    stated.unwrap_or_else(|| panic!("the report states no result: {report}"))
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
        let (second, (reused, late, (checked, out)), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
                let late = Cell::new(0);
                let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    let call = commands::remote(exercise, acts, opening)?;
                    Ok(Past {
                        call,
                        of: (exercise.base.clone(), 2),
                        late: &late,
                    })
                };
                let reused = reusing(exercise, own_euid(), connect, &mut clock_us);
                (reused, late.get(), check(exercise))
            });
        assert_eq!(
            late, 0,
            "{word}: the reuse sends nothing behind the answer that states every range covered"
        );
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
            assert_eq!(*result_of(&report), Value::Null);
            continue;
        }
        let result = tagged(&out, "RESULT").expect("a RESULT line");
        assert_eq!(
            (checked, result["ok"].as_bool()),
            (0, Some(true)),
            "{word}: {out}"
        );
        assert_eq!(
            (result_of(&report), &report["no_result"]),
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

/// The coverage rule holds on the carried path. Start 1 holds at `payload-write-outstanding` with one range
/// recorded and is killed. The reuse of start 2 reads a miss of the first filled key, covers the range
/// behind its refill of another key, and start 2 stops clean with no `check`. The check of start 3 judges
/// the recorded miss at the recovery that read it: the ledger holds the refill's row under the session of
/// start 2, so that recovery's coverage stands and the cycle has a verdict. The same record with its exact
/// hit named at a key that holds no fill under that session states a coverage that no row backs. The miss
/// that the record names is a fill that start 1 owes, and it fails whatever the coverage reads: the cycle
/// fails, and the report names the coverage beside the failure. Where the record of start 1 counts no act
/// as owed the miss fails nothing, and the coverage that no row backs keeps its refusal: the recovery's own
/// check were no result, so the miss is judged by no later check.
#[test]
fn a_carried_miss_that_fails_stands_beside_a_coverage_that_no_fill_under_its_recovery_s_session_backs()
 {
    let instant = Instant::PayloadWrite;
    let given = Given {
        instant: Some(instant),
        ..Given::default()
    };
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, ((exit, out), _), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        driven(exercise, &given, kill)
    });
    assert_eq!(exit, 0, "the fill held and was killed: {out}");
    let missed = first_filled(exercise);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, reused, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        let missing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(Changing {
                call,
                miss: Some(missed),
                other: None,
                sent: None,
            })
        };
        reusing(exercise, own_euid(), missing, &mut clock_us)
    });
    assert_eq!(second.stopped, Stopped::Clean, "{second:?}");
    cycle.ended(2);
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        (
            reused,
            &tally.missed,
            tally.ranges,
            tally.covered,
            tally.exact
        ),
        (0, &vec![missed], 1, 1, 1),
        "premise: the reuse read the miss and covered the one range behind one refill: {tally:?}"
    );
    // A filled key that the pass did not read: it holds no fill under the session of start 2.
    let ledger = cycle.ledger();
    let unread = filled(&ledger)
        .into_iter()
        .map(|(key, _)| key)
        .find(|key| !tally.keys.contains(key))
        .expect("premise: a filled key that the pass did not read");
    let mut forged = tally.clone();
    *forged.keys.last_mut().unwrap() = unread;
    let latest = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &latest);
    let plain = Given::default();
    let (third, (judged, unbacked, unowed), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (3, &plain), |_| {
            let judged = check_with(exercise, None, 3);
            let name = record_name("reuse", 2);
            state::publish(dir, &name, line(&forged).as_bytes()).unwrap();
            let unbacked = check_with(exercise, None, 3);
            // The hold's record of start 1 with no act owed: the recorded miss then fails nothing.
            let hold = Record::read(dir, base, 1).unwrap();
            let mut hold = hold.expect("the hold's record of start 1");
            hold.owed = 0;
            state::publish(dir, &record_name("instant", 1), line(&hold).as_bytes()).unwrap();
            (judged, unbacked, check_with(exercise, None, 3))
        });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    let (exit, result, report) = judged;
    assert_eq!(
        (exit, result.is_object()),
        (0, true),
        "the refill's row backs the coverage of start 2, and the recorded miss is judged: {report}"
    );
    let (exit, result, report) = unbacked;
    let told = report["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            result["ok"].as_bool(),
            &result["reason_code"],
            result_of(&report),
            &report["no_result"],
            &report["missed_carried"]
        ),
        (
            0,
            Some(false),
            &json!("check:missed-fill"),
            &result,
            &Value::Null,
            &json!(1)
        ),
        "the recorded miss of a fill that start 1 owes fails beside a coverage that no fill under the session \
         of start 2 backs: {report}"
    );
    assert!(
        told.contains("cell-reuse.2") && told.contains("the reuse covers 0 of the 1 ranges"),
        "the report names the coverage beside the failure: {report}"
    );
    let (exit, result, report) = unowed;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result, result_of(&report), report.get("refused")),
        (1, &Value::Null, &Value::Null, None),
        "the same records where start 1 owes no act: no miss fails, and the coverage that no fill under the \
         session of start 2 backs is no result, as before: {report}"
    );
    assert!(
        told.contains("cell-reuse.2") && told.contains("the reuse covers 0 of the 1 ranges"),
        "{report}"
    );
}

#[test]
fn a_range_in_the_answer_of_an_armed_watch_that_ended_ahead_of_its_hold_is_none_for_the_reuse_to_cover()
 {
    let given = Given {
        instant: Some(Instant::PayloadWrite),
        ..Given::default()
    };
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, ((exit, out), _), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        driven(exercise, &given, kill)
    });
    assert_eq!(exit, 0, "the fill at the held instant: {out}");
    // The record of start 1 as its armed watch answers an ask on a turn ahead of its hold: the fill in flight,
    // the extent that fill holds and the count of acknowledged acts are the hold's own, under an ask's number
    // and with no payload write outstanding yet, so the watch held at nothing on that turn.
    let hold = cycle.record(1).expect("the owner's record");
    assert_eq!(
        hold.ranges.len(),
        1,
        "the fill in flight held one extent: {hold:?}"
    );
    let mut answer = hold.clone();
    (answer.instant, answer.ask) = (super::instants::ASKED.to_owned(), Some(1));
    answer.outstanding.payload_writes = 0;
    let name = record_name("instant", 1);
    state::publish(cycle.dir(), &name, line(&answer).as_bytes()).unwrap();
    let written = cycle.ledger();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, reused, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        reusing(exercise, own_euid(), commands::remote, &mut clock_us)
    });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let tally: Reused = recorded(cycle.dir(), "reuse", 2, cycle.base())
        .unwrap()
        .unwrap();
    let keys = filled(&written).len() as u64;
    assert_eq!(
        (
            reused,
            tally.earlier,
            tally.ranges,
            tally.covered,
            tally.read
        ),
        (0, Some(1), 0, 0, keys),
        "the recovery's owner adopts the ranges of a hold alone and counts none behind this answer, so the \
         reuse expects none, tries each filled key once and exits 0: {tally:?}"
    );
}

/// A connection that passes each call through and counts in `late` the calls it is handed while the owner's
/// record of the start `of` names states each recorded range of the earlier start covered.
struct Past<'p, C> {
    call: C,
    of: (Base, u64),
    late: &'p Cell<u32>,
}

impl<C: Call> Call for Past<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let (base, ordinal) = &self.of;
        let stated = Record::read(&base.state, base, *ordinal).ok().flatten();
        let reuse = stated.and_then(|record| record.reuse);
        if reuse.is_some_and(|reuse| reuse.ranges > 0 && reuse.covered >= reuse.ranges) {
            self.late.set(self.late.get() + 1);
        }
        self.call.call(request)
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
                while !(self.answered)() {
                    assert!(
                        begun.elapsed() < SPAN,
                        "the event ahead of the kill did not come"
                    );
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
            ..Given::default()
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
                let (seen, live) = (Arc::new(AtomicBool::new(false)), AtomicBool::new(false));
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
                let exit = filling(exercise, own_euid(), &given, connect, timing, &mut out);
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
                rows - sent - u64::from(whole),
                Some(&Duration::from_millis(1)),
                Some(&Duration::from_millis(1))
            ),
            "one pause of the stated pace between two refills: one ahead of the call that the kill cut, and \
             none behind the last refill of a whole stream"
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
                    (result_of(&report), &report["no_result"]),
                    (&result, &Value::Null)
                );
            }
            true => {
                assert_eq!((checked, out.as_str()), (1, ""), "no RESULT line");
                let why = report["no_result"].as_str().unwrap();
                assert!(why.contains("the stream's last act"), "{why}");
                assert_eq!(*result_of(&report), Value::Null);
            }
        }
    }
}

/// A connection whose answers a case changes: a miss for each read of `miss`, and other bytes in each hit of
/// `other`. A hit with no bytes, which the judged-error form is, stays as it is. It notes the act and the key of
/// each request it hands on in `sent`.
pub(super) struct Changing<'s, C> {
    pub(super) call: C,
    pub(super) miss: Option<u64>,
    pub(super) other: Option<u64>,
    pub(super) sent: Option<&'s RefCell<Vec<(Op, u64)>>>,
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
            && let Some(first) = bytes.first_mut()
        {
            *first ^= 0xff;
        }
        Ok(reply)
    }
}

pub(super) fn check_with(
    exercise: &Exercise,
    miss: Option<u64>,
    ordinal: u64,
) -> (i32, Value, Value) {
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        let call = commands::remote(exercise, acts, opening)?;
        Ok(Changing {
            call,
            miss,
            other: None,
            sent: None,
        })
    };
    check_over(exercise, connect, ordinal)
}

/// `check_over` runs `check` over the connection that `connect` makes and returns its exit, the `RESULT` it
/// printed, null where it printed none, and the report of start `ordinal`.
fn check_over<C: Call>(
    exercise: &Exercise,
    connect: impl FnOnce(&Exercise, &Acts, &Opening) -> Result<C, String>,
    ordinal: u64,
) -> (i32, Value, Value) {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let mut out = Vec::new();
    let seams = (commands::answering, connect);
    let held = exercise.clone();
    let exit = checking(
        held,
        (own_euid(), None),
        &seen,
        seams,
        &mut clock_us,
        &mut out,
    );
    let out = String::from_utf8(out).unwrap();
    let result = tagged(&out, "RESULT");
    // The command prints a verdict as an object with `CLOCK` behind it, and beside no verdict it prints no line.
    match &result {
        Some(Value::Object(_)) => assert!(out.contains("\nCLOCK "), "no CLOCK line: {out}"),
        _ => assert_eq!(out, "", "a check that prints no verdict prints no line"),
    }
    let result = result.unwrap_or(Value::Null);
    let name = record_name("check", ordinal);
    let report = state::read(&exercise.base.state, &name).unwrap().unwrap();
    (
        exit,
        result,
        serde_json::from_str(report.trim_end()).unwrap(),
    )
}

/// A connection that hands each call on and ends its `at`th call as one that passed its limit: the owner took
/// the act and answered it, and the caller reads no reply. It ends that call once `relayed` reads true.
struct Late<'l, C> {
    call: C,
    at: u64,
    relayed: &'l dyn Fn() -> bool,
}

impl<C: Call> Call for Late<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.call.call(request)?;
        self.at = self.at.wrapping_sub(1);
        if self.at != 0 {
            return Ok(reply);
        }
        let begun = Reading::now();
        while !(self.relayed)() {
            assert!(
                begun.elapsed() < SPAN,
                "the relay ahead of the limit did not come"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        Err("the owner did not answer inside the limit".to_owned())
    }
}

/// A streaming fill whose call ends at its limit behind the relay leaves the ledger one row short of the acts
/// that its owner acknowledged. The owner took that act, the first fill of its key, and its answer to an ask
/// behind the fill counts the act as acknowledged and owed, so a recovery owes the key though no ledger row
/// names it. The check behind the kill fails the cycle where that key misses, outside both counts of missed
/// fills, and holds where the key is served. No record of the cycle is written by hand.
#[test]
fn a_miss_of_the_owed_fill_that_the_ledger_lacks_fails_the_check_behind_a_streaming_fill_cut_at_its_limit()
 {
    let given = Given {
        instant: Some(Instant::Streaming),
        rounds: 2,
        pace_ms: 1,
        ..Given::default()
    };
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let lost = cycle.acts.steps().nth(5).expect("the pattern's sixth act");
    assert!(
        lost.op == Op::Fill && cycle.acts.steps().take(5).all(|act| act.key != lost.key),
        "premise: the pattern's sixth act is the first fill of its key"
    );
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, (exit, relayed, answer), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
            let seen = Arc::new(AtomicBool::new(false));
            let relayed = || seen.load(Ordering::Acquire);
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(Late {
                    call,
                    at: 6,
                    relayed: &relayed,
                })
            };
            let mut out = Relayed::of(Instant::Streaming, &seen);
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            let exit = filling(exercise, own_euid(), &given, connect, timing, &mut out);
            // The owner is asked until its record counts the sixth act as owed, and the kill lands behind that
            // answer.
            let begun = Reading::now();
            let answer = loop {
                let number = super::instants::ask(dir, base, 1).unwrap();
                let answered = || {
                    let record = Record::read(dir, base, 1).unwrap();
                    record.filter(|record| record.ask == Some(number))
                };
                let answer = loop {
                    match answered() {
                        None if begun.elapsed() < SPAN => {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        answer => break answer,
                    }
                };
                if answer.as_ref().is_none_or(|answer| answer.owed >= 6) {
                    break answer;
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            kill.store(true, Ordering::Release);
            (exit, relayed(), answer)
        });
    assert_eq!(
        (exit, relayed),
        (0, true),
        "the fill's sixth call ended at its limit behind the relayed instant"
    );
    let answer = answer.expect("the owner's answer to an ask behind the fill");
    assert_eq!(
        (
            cycle.ledger().lines.len(),
            answer.acked,
            answer.owed,
            cycle.record(1).as_ref()
        ),
        (5, 6, 6, Some(&answer)),
        "the ledger lacks the row of the sixth act, which the owner's record counts as acknowledged and owed"
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, (served, missing), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
            (
                check_with(exercise, None, 2),
                check_with(exercise, Some(lost.key), 2),
            )
        });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let counts = |report: &Value| {
        [
            "missed_fills",
            "missed_noted",
            "missed_failing",
            "missed_passing",
        ]
        .map(|member| report[member].as_u64())
    };
    let (exit, result, report) = served;
    assert_eq!(
        (exit, result["ok"].as_bool(), counts(&report)),
        (0, Some(true), [Some(0); 4]),
        "the key of the act that the ledger lacks is served: the verdict holds as before: {report}"
    );
    let (exit, result, report) = missing;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:missed-fill")),
        "the key of the owed fill that the ledger lacks misses: {report}"
    );
    assert_eq!(
        counts(&report),
        [Some(0), Some(0), Some(1), Some(0)],
        "no ledger row names the key, so neither count of missed fills holds it, and its miss fails: {report}"
    );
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
            let exit = filling(
                exercise,
                own_euid(),
                &given,
                commands::remote,
                timing,
                &mut out,
            );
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
    // Text at the name of a settle record, which an exercise with `late` alone writes: behind a start with no
    // instant neither `check` nor `reuse` reads it, so it refuses nothing here.
    state::publish(dir, &record_name("settle", 1), b"no record of a settle\n").unwrap();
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
        let ahead = (filled(&rows()), rows().lines.len() as u64);
        unreserved(dir, 2);
        let reused = reusing(
            exercise,
            own_euid(),
            changing(None, Some(key)),
            &mut clock_us,
        );
        let ended = (sent.take(), ahead.0, rows().lines.len() as u64 - ahead.1);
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
        let missing = (skipped, skipping, grown, trace, ended);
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
    let (skipped, skipping, grown, (requests, tried), ended) = missing;
    assert_eq!(
        (skipped, &skipping.missed, skipping.exact, grown),
        (0, &vec![key], skipping.read - 1, skipping.read - 1),
        "a key that misses stays as it is, and each other key gets a row behind its refill"
    );
    let keys_of = |tried: &[(u64, u64)]| tried.iter().map(|(key, _)| *key).collect::<Vec<_>>();
    assert_eq!(
        (skipping.keys.clone(), skipping.read as usize),
        (keys_of(&tried), tried.len()),
        "the record lists each key the pass read, in the ledger's order"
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
    let told = passing.2["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (passing.0, &passing.1, counts(&passing.2)),
        (1, &Value::Null, [1, 1, 0, 1]),
        "the same miss beside an answer of start 1 that counts no act as owed: the fill ended only once \
         each act was owed, so the answer lowers no debt and excuses no miss, and the cycle is no result: \
         {told}"
    );
    assert!(
        told.contains("the record of start 1 is an answer that counts 0 owed acts")
            && told.contains(&format!("its session holds {sent} rows of the pattern"))
            && told.contains(&format!(
                "of the keys that missed, {{{key}}} were filled above"
            )),
        "the words name the record's count, the session's rows and the key that missed above the count: \
         {told}"
    );
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        (reused, &tally.other, tally.exact),
        (0, &vec![key], 0),
        "a reuse that met other bytes exits 0 behind a record that holds the key: {tally:?}"
    );
    let (requests, tried, grown) = ended;
    let met = tried.iter().position(|(tried, _)| *tried == key);
    let met = met.expect("the key with other bytes is a filled key");
    let refilled_ahead =
        (tried[..met].iter()).flat_map(|&(tried, _)| [(Op::Get, tried), (Op::Fill, tried)]);
    assert_eq!(
        (requests, grown),
        (
            refilled_ahead.chain([(Op::Get, key)]).collect::<Vec<_>>(),
            met as u64
        ),
        "the reuse ends at the read that met other bytes: that key is sent no fill, no request follows it, \
         and the ledger grows by the refills ahead of it alone"
    );
    assert_eq!(
        tally.keys,
        keys_of(&tried[..=met]),
        "the record of the pass that met other bytes lists its reads up to that key, which is its last"
    );
    assert_eq!(
        (other.0, verdict(&other.1)),
        (0, (false, json!("check:1"))),
        "a hit with other bytes in the reuse record"
    );
    let latest = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &latest);
    let (acts, reported) = (&cycle.acts, || {
        let text = state::read(dir, &record_name("check", 3)).unwrap();
        serde_json::from_str::<Value>(text.expect("the check report").trim_end()).unwrap()
    });
    let (third, twice, _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
        let name = record_name("instant", 1);
        state::publish(dir, &name, line(&record).as_bytes()).unwrap();
        let met = check_with(exercise, None, 3);
        // The record of the second start's first reuse, which met no other bytes, stands in its place again.
        let name = record_name("reuse", 2);
        state::publish(dir, &name, line(&skipping).as_bytes()).unwrap();
        let carried = check_with(exercise, None, 3);
        // A standing failure beside that carried miss stays as it reads.
        let stale = check_reading((exercise, acts), Standing::Covered, || ());
        let stale = (stale, reported());
        // A hit with other bytes in the reuse record of the third start itself, beside the carried miss of the
        // second: the hit stands, and no miss is carried beside it.
        let mut hit = serde_json::to_value(&skipping).unwrap();
        (hit["ordinal"], hit["earlier"]) = (3.into(), 2.into());
        (hit["keys"], hit["other"], hit["missed"]) = (json!([key]), json!([key]), json!([]));
        (hit["read"], hit["exact"]) = (1.into(), 0.into());
        let hit: Reused = serde_json::from_value(hit).unwrap();
        let name = record_name("reuse", 3);
        state::publish(dir, &name, line(&hit).as_bytes()).unwrap();
        let both = check_with(exercise, None, 3);
        std::fs::remove_file(dir.join(&name)).unwrap();
        // The same history where the record of start 1 counts no act as owed, and then as it stood.
        let mut unowed = record.clone();
        unowed.owed = 0;
        let name = record_name("instant", 1);
        state::publish(dir, &name, line(&unowed).as_bytes()).unwrap();
        let served = check_with(exercise, None, 3);
        state::publish(dir, &name, line(&record).as_bytes()).unwrap();
        let lost = check_with(exercise, Some(key), 3);
        std::fs::remove_file(dir.join(record_name("instant", 2))).unwrap();
        let unrecorded = check_with(exercise, None, 3);
        // The record of start 2 as bytes that are no owner's record: the judged start's history is refused.
        state::publish(dir, &record_name("instant", 2), b"{}\n").unwrap();
        let unread = check_with(exercise, None, 3);
        (
            met,
            carried,
            (stale, both),
            served,
            lost,
            (unrecorded, unread),
        )
    });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    let (met, carried, (stale, both), served, lost, (unrecorded, unread)) = twice;
    let why = unread.2["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (
            unread.0,
            verdict(&unread.1),
            &unread.2["no_result"],
            unread.2.get("missed_carried"),
            why.contains("cell-instant.2")
        ),
        (
            0,
            (false, json!("check:missed-fill")),
            &Value::Null,
            Some(&json!(1)),
            true
        ),
        "the carried miss stands ahead of the refusal of the judged start's history, an interrupted start's \
         record that does not read, and the report names that record beside it: {}",
        unread.2
    );
    assert_eq!(
        (both.0, verdict(&both.1), both.2.get("missed_carried")),
        (0, (false, json!("check:1")), None),
        "a hit with other bytes in a later reuse record beside the carried miss reads check:1, and the \
         report states no carried miss: {}",
        both.2
    );
    let ((exit, out), report) = stale;
    let result = tagged(&out, "RESULT").unwrap_or(Value::Null);
    assert_eq!(
        (
            exit,
            result["reason_code"].as_str(),
            report.get("missed_carried")
        ),
        (0, Some("check:2"), None),
        "a standing failure of rule 2 beside the carried miss stays as it reads, and the report states no \
         carried miss: {report}"
    );
    assert_eq!(
        (met.0, verdict(&met.1), &met.2["interruptions"]),
        (0, (false, json!("check:1")), &json!(2)),
        "the reuse record of the second start names a hit with other bytes, which fails the cycle at the third \
         start too: {}",
        met.2
    );
    assert_eq!(
        (
            carried.0,
            verdict(&carried.1),
            counts(&carried.2),
            &carried.2["missed_carried"]
        ),
        (0, (false, json!("check:missed-fill")), [0; 4], &json!(1)),
        "every filled key is served behind both interruptions, and the reuse record of the second start \
         holds the miss of a fill that start 1 owes: the miss is carried to the check of the third start, \
         judged against the records that the second start stood behind, and fails the cycle: {}",
        carried.2
    );
    let told = served.2["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (served.0, &served.1, served.2.get("missed_carried")),
        (1, &Value::Null, None),
        "the same recorded miss where the record of start 1 is rewritten to count no act as owed: that \
         answer lowers no debt, so the recorded miss is excused by no record and the cycle is no result: {}",
        served.2
    );
    assert!(
        told.contains("cell-reuse.2")
            && told.contains("is an answer that counts 0 owed acts")
            && told.contains("lowers no debt"),
        "{told}"
    );
    assert_eq!(
        (
            lost.0,
            verdict(&lost.1),
            &lost.2["interrupted"],
            counts(&lost.2)
        ),
        (
            0,
            (false, json!("check:missed-fill")),
            &json!(2),
            [1, 1, 1, 0]
        ),
        "a fill owed at the first interruption and lost at the second recovery: the judged start's own rules \
         count the miss of its own read as one that fails, beside the carried one: {}",
        lost.2
    );
    let why = unrecorded.2["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (
            unrecorded.0,
            verdict(&unrecorded.1),
            &unrecorded.2["no_result"],
            unrecorded.2.get("missed_carried")
        ),
        (
            0,
            (false, json!("check:missed-fill")),
            &Value::Null,
            Some(&json!(1))
        ),
        "the carried miss was judged by the records of its own recovery: it stands ahead of a rule that \
         withholds the result at the judged start, and the report names that rule beside it: {}",
        unrecorded.2
    );
    assert!(
        why.contains("start 2 acknowledged acts and left no record"),
        "{why}"
    );
}

/// `check_losing` runs `check` as [`check_over`] does, over an owner whose recovery lost `keys`.
fn check_losing(exercise: &Exercise, keys: &[u64]) -> (i32, Value, Value) {
    let loss = Loss::of(keys.iter().copied());
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        Ok(Lost {
            call: commands::remote(exercise, acts, opening)?,
            loss: &loss,
            at_fill: &|| {},
            behind: &|_, _| Ok(()),
        })
    };
    check_over(exercise, connect, 2)
}

/// The first of the ledger's first `acts` rows, at or behind row `from`, that fills a filled key other than
/// `but`: its place and its key.
fn filling_row(ledger: &Ledger, (from, acts): (usize, usize), but: Option<u64>) -> (usize, u64) {
    let kept: BTreeSet<u64> = filled(ledger).into_iter().map(|(key, _)| key).collect();
    let mut rows = ledger.lines[..acts].iter().enumerate().skip(from);
    let fills = |line: &Line| line.op == Op::Fill && kept.contains(&line.key);
    let row = rows.find(|(_, line)| fills(line) && Some(line.key) != but);
    let (at, line) = row.expect("a filled key behind the row");
    (at, line.key)
}

/// What a check of start 2 that gave no verdict beside one miss above the record of start 1 reports: its exit
/// and its `RESULT`, the counts of the misses noted, failing and passing, and its words.
fn unjudged_miss(
    (exit, result, report): &(i32, Value, Value),
) -> (i32, &Value, [Option<u64>; 3], &str) {
    let counts = ["missed_noted", "missed_failing", "missed_passing"];
    let counts = counts.map(|member| report[member].as_u64());
    let words = report["no_result"].as_str().unwrap_or_default();
    (*exit, result, counts, words)
}

/// A start that streamed on behind its one answer, whose count is right and hides a loss. The fill of start 1
/// asks behind half of its first fills and holds its next act until the owner's answer is relayed, so that
/// answer counts fewer owed acts than the pattern has. The fill then sends the whole pattern and streams, and
/// the kill lands once the owner owes each act. A key filled above the answer's count is lost: `check` gives no
/// verdict under that answer, passes the cycle where every key is served, and fails it under the owner's last
/// answer, which counts each act. The words of each record are the owner's own.
#[test]
fn a_key_lost_above_the_right_count_of_a_start_that_streamed_on_gives_no_verdict() {
    let given = Given {
        instant: Some(Instant::Streaming),
        rounds: 2,
        pace_ms: 1,
        ..Given::default()
    };
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let sent = cycle.acts.steps().count() as u64;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, (exit, answer), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let (seen, acked) = (Arc::new(AtomicBool::new(false)), Cell::new(0_u64));
        let at_fill = || {
            let begun = Reading::now();
            while acked.get() == KEYS / 2 && !seen.load(Ordering::Acquire) {
                assert!(begun.elapsed() < SPAN, "the fill relayed no answer");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        // The fourth refill of the stream ends at its limit, so the fill ends and its owner serves on.
        let behind = |_: Request, _: bool| {
            acked.set(acked.get() + 1);
            match acked.get() == sent + 4 {
                true => Err("the owner did not answer inside the limit".to_owned()),
                false => Ok(()),
            }
        };
        let unlost = Loss::of([]);
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            Ok(Lost {
                call: commands::remote(exercise, acts, opening)?,
                loss: &unlost,
                at_fill: &at_fill,
                behind: &behind,
            })
        };
        let mut out = Relayed::of(Instant::Streaming, &seen);
        let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
        let exit = filling(exercise, own_euid(), &given, connect, timing, &mut out);
        let answer = Record::read(dir, base, 1).unwrap();
        let answer = answer.expect("the answer that the fill relayed");
        let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
        settled((dir, base, 1), (sent + 4, answer.session), timing).expect("each act is owed");
        kill.store(true, Ordering::Release);
        (exit, answer)
    });
    let (ledger, last) = (cycle.ledger(), cycle.record(1).expect("the last answer"));
    assert_eq!(
        (exit, answer.acked, ledger.lines.len() as u64, last.owed),
        (0, KEYS / 2, sent + 3, sent + 4),
        "premise: the answer stands behind half of the first fills, and each act was owed at the kill"
    );
    let (_, key) = filling_row(&ledger, (answer.acked as usize, sent as usize), None);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, (lost, served, owed), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
            let name = record_name("instant", 1);
            state::publish(dir, &name, line(&answer).as_bytes()).unwrap();
            let (lost, served) = (check_losing(exercise, &[key]), check_losing(exercise, &[]));
            state::publish(dir, &name, line(&last).as_bytes()).unwrap();
            (lost, served, check_losing(exercise, &[key]))
        });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let (exit, result, counts, told) = unjudged_miss(&lost);
    assert_eq!(
        (exit, result, counts),
        (1, &Value::Null, [Some(1), Some(0), Some(1)]),
        "a fill that start 1 owed is lost above its answer's right count: {}",
        lost.2
    );
    let owed_acts = format!("start 1 is an answer that counts {} owed acts", answer.owed);
    assert!(
        told.contains(&owed_acts)
            && told.contains(&format!("its session holds {sent} rows of the pattern"))
            && told.contains(&format!("{{{key}}} were filled above")),
        "the words name the answer's count, the rows and the key, and no refill of the stream: {told}"
    );
    assert_eq!(
        (served.0, served.1["ok"].as_bool(), served.2.get("refused")),
        (0, Some(true), None),
        "every key is served beside the same answer: {}",
        served.2
    );
    assert_eq!(
        (owed.0, &owed.1["reason_code"]),
        (0, &json!("check:missed-fill")),
        "the same loss under the owner's last answer, which counts each act: {}",
        owed.2
    );
}

/// A start that was held at a write. The hold's record counts the first fill of the pattern as owed, and a hand
/// then lowers its count to 0. The key of that fill is lost: `check` gives no verdict under the lowered count
/// and fails the cycle under the owner's own.
#[test]
fn a_key_lost_above_the_lowered_count_of_a_start_held_at_a_write_gives_no_verdict() {
    let given = Given {
        instant: Some(Instant::PayloadWrite),
        ..Given::default()
    };
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, ((exit, out), _), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        driven(exercise, &given, kill)
    });
    assert_eq!(exit, 0, "the fill held and was killed: {out}");
    let (ledger, hold) = (cycle.ledger(), cycle.record(1).expect("the hold's record"));
    let rows = ledger.lines.len();
    let (at, key) = filling_row(&ledger, (0, rows), None);
    assert!(
        hold.ask.is_none() && at == 0 && hold.owed > 0,
        "premise: the hold's record counts the ledger's first fill as owed: {hold:?}"
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, (reused, owed, lost), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            let owed = check_losing(exercise, &[key]);
            let mut lowered = hold.clone();
            lowered.owed = 0;
            let name = record_name("instant", 1);
            state::publish(dir, &name, line(&lowered).as_bytes()).unwrap();
            (reused, owed, check_losing(exercise, &[key]))
        });
    assert_eq!((second.open, reused), (Opened::Warm, 0), "{second:?}");
    assert_eq!(
        (owed.0, &owed.1["reason_code"]),
        (0, &json!("check:missed-fill")),
        "the loss of a fill inside the hold's own count: {}",
        owed.2
    );
    let (exit, result, counts, told) = unjudged_miss(&lost);
    assert_eq!(
        (exit, result, counts[1]),
        (1, &Value::Null, Some(0)),
        "the same loss above the lowered count: {}",
        lost.2
    );
    assert!(
        told.contains(&format!(
            "the record of start 1 counts 0 owed acts, and its session holds {rows} rows of the pattern"
        )) && told.contains(&format!("of the keys that missed, {{{key}"))
            && !told.contains("answer"),
        "the words name the hold's count, the rows and the key, and call the hold no answer: {told}"
    );
}

/// A session that was cut ahead of the pattern's end. The fill of start 1 ends at the pattern's first
/// invalidation, which reaches no owner, and the kill lands once the owner owes each of its fills. A hand then
/// lowers the count of the owner's answer. A key whose fill is the first above the count is lost: `check` gives
/// no verdict. With a count one higher the fill stands inside it, and the cycle fails, as under the owner's own
/// count. With every key served it passes under the low count.
#[test]
fn a_key_lost_above_the_lowered_count_of_a_session_cut_ahead_of_the_pattern_s_end_gives_no_verdict()
{
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (judged, ()) = behind_a_halt(
        &cycle,
        |rows, _, gone| {
            let answer = Record::read(dir, &exercise.base, 1).unwrap();
            let answer = answer.expect("the answer that counts each fill");
            let held = Book::open(dir, &exercise.header()).unwrap();
            let ledger = held.expect("the cycle's ledger").0;
            let (at, key) = filling_row(&ledger, (2, rows), Some(gone.key));
            assert!(
                at + 1 < rows && answer.owed == rows as u64,
                "premise: a row stands behind the key's fill, and each row was owed: {answer:?}"
            );
            let under = |owed: u64, lost: &[u64]| {
                let mut answer = answer.clone();
                answer.owed = owed;
                let name = record_name("instant", 1);
                state::publish(dir, &name, line(&answer).as_bytes()).unwrap();
                check_losing(exercise, lost)
            };
            let at = at as u64;
            let counts = [(at, true), (at, false), (at + 1, true), (answer.owed, true)];
            let judged = counts.map(|(owed, lost)| match lost {
                true => under(owed, &[key]),
                false => under(owed, &[]),
            });
            (judged, (at, key, rows))
        },
        |_, _, _| (),
    );
    let ([lost, served, inside, owed], (at, key, rows)) = judged;
    let (exit, result, counts, told) = unjudged_miss(&lost);
    assert_eq!(
        (exit, result, counts),
        (1, &Value::Null, [Some(1), Some(0), Some(1)]),
        "the loss of the first fill above the lowered count: {}",
        lost.2
    );
    assert!(
        told.contains(&format!("start 1 is an answer that counts {at} owed acts"))
            && told.contains(&format!("its session holds {rows} rows of the pattern"))
            && told.contains(&format!("{{{key}}} were filled above")),
        "the words name the answer's count, the rows and the key: {told}"
    );
    assert_eq!(
        (served.0, served.1["ok"].as_bool(), served.2.get("refused")),
        (0, Some(true), None),
        "every key is served beside the lowered count: {}",
        served.2
    );
    for (judged, row) in [
        (inside, "the last fill inside a low count"),
        (owed, "the owner's own count"),
    ] {
        assert_eq!(
            (judged.0, &judged.1["reason_code"], judged.2.get("refused")),
            (0, &json!("check:missed-fill"), None),
            "{row}: {}",
            judged.2
        );
    }
}

/// A fill of a tenure that stopped clean stays owed behind a later interruption. Start 1 fills and stops clean,
/// start 2 opens warm, takes no act and is killed, and start 3 opens warm: its check fails the cycle where a key
/// that start 1 filled misses, and holds where each key is served. No record of the cycle is written by hand.
#[test]
fn a_fill_of_a_tenure_that_stopped_clean_stays_owed_behind_a_later_interruption() {
    let given = Given::default();
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
        fill(exercise, &given)
    });
    assert_eq!(
        (first.open, &first.stopped, sent),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "the fill of start 1, which stops clean: {first:?}"
    );
    cycle.ended(1);
    let (key, _) = filled(&cycle.ledger())[0];
    let rows = cycle.ledger().lines.len();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |kill| {
        kill.store(true, Ordering::Release);
    });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let latest = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &latest);
    let (third, (served, lost), _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
        (
            check_with(exercise, None, 3),
            check_with(exercise, Some(key), 3),
        )
    });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    assert_eq!(
        (cycle.ledger().lines.len(), cycle.record(2)),
        (rows, None),
        "the killed start 2 wrote no row and left no record"
    );
    let counts = |report: &Value| {
        [
            "missed_fills",
            "missed_noted",
            "missed_failing",
            "missed_passing",
        ]
        .map(|member| report[member].as_u64())
    };
    let (exit, result, report) = served;
    assert_eq!(
        (exit, result["ok"].as_bool(), counts(&report)),
        (0, Some(true), [Some(0); 4]),
        "every key that start 1 filled is served behind the kill of start 2: {report}"
    );
    assert_eq!(
        (&report["interrupted"], &report["interruptions"]),
        (&json!(2), &json!(1)),
        "start 2 is the cycle's one interrupted start: {report}"
    );
    let (exit, result, report) = lost;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:missed-fill")),
        "a key that the clean tenure of start 1 filled misses behind the kill of start 2: {report}"
    );
    assert_eq!(
        counts(&report),
        [Some(1), Some(1), Some(1), Some(0)],
        "the miss is counted as one that fails: {report}"
    );
}

/// The carried judgment takes its debt from the list of the cycle's accepted opens and its interruptions from
/// reads of the open records behind that list, and holds each open of those reads to the accepted one of its
/// ordinal. Start 1 fills and stops clean, start 2 is killed with no row, the reuse of start 3 records a miss
/// of a key that start 1 filled, and start 3 stops clean. The `check` of start 4 judges that miss: the fill of
/// a clean tenure stays owed behind the kill of start 2, so the cycle fails. Each arm runs a hook between the
/// list of the accepted opens and the reads behind it. With the three open records published again as they
/// stood, the judgment is as it is with no hook. Another session in the open of the recording start at the
/// judgment's read of it, in the open of the interrupted start at the read of the interruptions, and in the
/// open of the clean start, which that read takes for no interrupted start, each leave the judged history
/// unknown, and the check gives no result. The first two stand as accepted again behind the read that took
/// them, so the list of the accepted opens reads the same behind the interruptions as ahead of them.
#[test]
fn a_carried_miss_is_no_result_where_an_open_reads_another_session_behind_the_list_of_the_accepted_opens()
 {
    use super::instants::LISTED;
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
        fill(exercise, &given)
    });
    assert_eq!(
        (first.open, &first.stopped, sent),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "the fill of start 1, which stops clean: {first:?}"
    );
    cycle.ended(1);
    let (key, _) = filled(&cycle.ledger())[0];
    let second = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &second);
    let (second, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |kill| {
        kill.store(true, Ordering::Release);
    });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let third = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &third);
    let (third, reused, _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
        let missing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(Changing {
                call,
                miss: Some(key),
                other: None,
                sent: None,
            })
        };
        reusing(exercise, own_euid(), missing, &mut clock_us)
    });
    assert_eq!(
        (reused, third.open, &third.stopped),
        (0, Opened::Warm, &Stopped::Clean),
        "{third:?}"
    );
    cycle.ended(3);
    let fourth = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fourth);
    let (fourth, checked, _) = tenure(&cycle, (&mut rig, &mut doubled), (4, &given), |_| {
        // One check whose first reader of the open records behind the list of the accepted opens publishes the
        // opens of starts 1 to 3 again: as they stood, but for `changed`, which reads another session of a
        // later generation. The reader of that kind that runs as the `until`th publishes that open as it stood
        // again, where one does. The three records stand as they stood behind the check.
        let behind = |(changed, until): (Option<u64>, usize)| {
            let stood = [1, 2, 3].map(|ordinal| {
                let name = record_name("open", ordinal);
                let text = state::read(dir, &name).unwrap().expect("the open record");
                (ordinal, name, text)
            });
            let (held, opens, mut fired) = (dir.to_path_buf(), stood.clone(), 0);
            let hook = move |_: &str| {
                fired += 1;
                if fired != 1 && fired != until {
                    return;
                }
                for (ordinal, name, text) in &opens {
                    let mut open: Value = serde_json::from_str(text.trim_end()).unwrap();
                    let session = open["session"].as_u64().expect("an accepted open") + (1 << 40);
                    (open["session"], open["generation"]) =
                        (session.into(), (session >> 32).into());
                    let other = format!("{open}\n");
                    let text = if changed == Some(*ordinal) && fired == 1 {
                        &other
                    } else {
                        text
                    };
                    state::publish(&held, name, text.as_bytes()).unwrap();
                }
            };
            LISTED.with(|listed| *listed.borrow_mut() = Some(Box::new(hook)));
            let checked = check_with(exercise, None, 4);
            LISTED.with(|listed| listed.borrow_mut().take());
            for (_, name, text) in &stood {
                state::publish(dir, name, text.as_bytes()).unwrap();
            }
            checked
        };
        [(None, 0), (Some(3), 2), (Some(2), 3), (Some(1), 0)].map(behind)
    });
    assert_eq!(fourth.open, Opened::Warm, "{fourth:?}");
    let [unchanged, recording, interrupted, clean] = checked;
    let (exit, result, report) = unchanged;
    assert_eq!(
        (exit, &result["reason_code"], &report["missed_carried"]),
        (0, &json!("check:missed-fill"), &json!(1)),
        "each open published again as it stood: the miss of a fill that the clean start 1 owes fails the \
         cycle, as with no hook: {report}"
    );
    let rows = [
        (
            recording,
            "the open record of start 3",
            "the recording start at the judgment's read of it",
        ),
        (
            interrupted,
            "the open record of start 2",
            "the interrupted start at the read of the interruptions",
        ),
        (
            clean,
            "the accepted opens of the cycle read another list",
            "the clean start, whose open the interruptions' read takes for no interrupted start",
        ),
    ];
    for ((exit, result, report), why, row) in rows {
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (
                exit,
                &result,
                result_of(&report),
                told.contains("cell-reuse.3") && told.contains(why)
            ),
            (1, &Value::Null, &Value::Null, true),
            "another session in the open of {row}, behind the list of the accepted opens: the judged \
             history is unknown, and the check publishes no judgment: {report}"
        );
    }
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
pub(super) struct Behind<'b, C> {
    pub(super) call: C,
    pub(super) behind: Option<Box<dyn FnOnce() + 'b>>,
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
fn a_fill_a_reuse_and_a_check_act_in_the_directory_their_caller_hands_them_behind_another_at_the_state_path()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let given = Given::default();
    let sent = cycle.acts.steps().count() as u64;
    let handed = || {
        let held = commands::state_held(dir, own_euid()).expect("the cycle's state directory");
        (StateDir::Held(held), Swapped::of(dir))
    };
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, filled, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let (held, swapped) = handed();
        let mut out = Vec::new();
        let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
        let exit = filling(exercise, held, &given, commands::remote, timing, &mut out);
        let planted = swapped.planted();
        drop(swapped);
        kill.store(true, Ordering::Release);
        (exit, planted)
    });
    assert_eq!(
        filled,
        (0, Vec::new()),
        "the fill sends its pattern from the handed directory and writes no entry at the state path"
    );
    assert_eq!(
        cycle.ledger().lines.len() as u64,
        sent,
        "the row of each act stands in the handed directory's ledger"
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let commands = |_: &AtomicBool| {
        let (held, swapped) = handed();
        let reused = reusing(exercise, held, commands::remote, &mut clock_us);
        let reused = (reused, swapped.planted());
        drop(swapped);
        let (held, swapped) = handed();
        let seen = Seen {
            boot: None,
            host_time: false,
        };
        let (seams, mut out) = ((commands::answering, commands::remote), Vec::new());
        let checked = checking(
            exercise.clone(),
            (held, None),
            &seen,
            seams,
            &mut clock_us,
            &mut out,
        );
        let checked = (checked, swapped.planted());
        drop(swapped);
        (reused, checked, String::from_utf8(out).unwrap())
    };
    let (second, (reused, checked, out), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (2, &given), commands);
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    assert_eq!(
        (reused, checked),
        ((0, Vec::new()), (0, Vec::new())),
        "the reuse and the check exit 0 and write no entry at the state path: {out}"
    );
    let tally: Option<Reused> = recorded(dir, "reuse", 2, cycle.base()).unwrap();
    assert!(tally.is_some(), "the reuse record of the handed directory");
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    assert_eq!(result["ok"].as_bool(), Some(true), "{out}");
    assert_eq!(
        result_of(&cycle.report(2))["ok"].as_bool(),
        Some(true),
        "the check's report stands in the handed directory"
    );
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

#[test]
fn a_suffix_hold_s_record_whose_persisted_prefix_reached_the_head_refuses_the_reuse_and_the_check()
{
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let name = record_name("instant", 1);
    let (below, reached, kept) = behind_a_kill(&cycle, || {
        // The record of start 1 as a suffix hold writes it, and the same with a persisted prefix at the head.
        // Only a start that was armed holds, so the armed record of start 1 stands beside it.
        let armed = Given {
            instant: Some(Instant::SuffixWrite),
            ..Given::default()
        };
        Armed::lodged(dir, base, 1, &armed).unwrap();
        let answer = Record::read(dir, base, 1).unwrap();
        let mut hold = answer.expect("the answer to the fill's ask");
        hold.instant = Instant::SuffixWrite.word().to_owned();
        (hold.ask, hold.in_flight, hold.reuse) = (None, None, None);
        hold.ranges.clear();
        hold.outstanding.metadata_commands = 1;
        let publish = |persisted: u64, head: u64| {
            let mut record = hold.clone();
            (record.journal.persisted, record.journal.head) = (persisted, head);
            state::publish(dir, &name, line(&record).as_bytes()).unwrap();
        };
        let reuse = || {
            let made = Cell::new(false);
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                made.set(true);
                commands::remote(exercise, acts, opening)
            };
            let exit = reusing(exercise, own_euid(), connect, &mut clock_us);
            (exit, made.get())
        };
        let head = hold.journal.head.max(1);
        publish(head - 1, head);
        let below = reuse();
        let kept = state::read(dir, &record_name("reuse", 2)).unwrap();
        publish(head, head);
        (below, (reuse(), check(exercise)), kept)
    });
    assert_eq!(
        below,
        (0, true),
        "a suffix hold's record with a block of the journal unwritten is read"
    );
    let ((reuse, connected), (check, out)) = reached;
    assert_eq!(
        (reuse, connected),
        (2, false),
        "no hold writes a suffix hold whose persisted prefix reached the head: the reuse sends nothing"
    );
    assert_eq!(
        state::read(dir, &record_name("reuse", 2)).unwrap(),
        kept,
        "the refused reuse leaves the reuse record as it stood"
    );
    assert_eq!(
        (check, tagged(&out, "RESULT")),
        (1, None),
        "the check behind that record is no result: {out}"
    );
}

#[test]
fn an_owner_s_record_that_counts_more_owed_acts_than_acknowledged_ones_refuses_the_reuse_and_the_check()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let name = record_name("instant", 1);
    let (counted, over, kept) = behind_a_kill(&cycle, || {
        // The answer that start 1 gave the fill counts every acknowledged act as owed.
        let answer = Record::read(dir, base, 1).unwrap();
        let answer = answer.expect("the answer to the fill's ask");
        let reuse = || {
            let made = Cell::new(false);
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                made.set(true);
                commands::remote(exercise, acts, opening)
            };
            let exit = reusing(exercise, own_euid(), connect, &mut clock_us);
            (exit, made.get())
        };
        let counted = ((answer.acked, answer.owed), reuse());
        let kept = state::read(dir, &record_name("reuse", 2)).unwrap();
        let mut more = answer.clone();
        more.owed = more.acked + 1;
        state::publish(dir, &name, line(&more).as_bytes()).unwrap();
        (counted, (reuse(), check(exercise)), kept)
    });
    let ((acked, owed), reused) = counted;
    assert_eq!(
        (acked == owed, reused),
        (true, (0, true)),
        "a record that counts each acknowledged act as owed is read"
    );
    let ((reuse, connected), (check, out)) = over;
    assert_eq!(
        (reuse, connected),
        (2, false),
        "no owner counts more owed acts than acknowledged ones: the reuse sends nothing"
    );
    assert_eq!(
        state::read(dir, &record_name("reuse", 2)).unwrap(),
        kept,
        "the refused reuse leaves the reuse record as it stood"
    );
    assert_eq!(
        (check, tagged(&out, "RESULT")),
        (1, None),
        "the check behind that record is no result: {out}"
    );
    let why = cycle.report(2)["no_result"].clone();
    assert!(
        (why.as_str())
            .is_some_and(|why| why.contains("counts more owed acts than acknowledged ones")),
        "the report of the judged start names the refused record: {why}"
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
    let exit = checking(
        held,
        (own_euid(), None),
        &seen,
        seams,
        &mut clock_us,
        &mut out,
    );
    (exit, String::from_utf8(out).unwrap())
}

/// A connection that passes each call through and answers the read of one key with a hit of the stated bytes at
/// version 0, which the standing check resolves to the issued version whose content the bytes equal.
pub(super) struct Stale<C> {
    pub(super) call: C,
    pub(super) hit: Option<(u64, Vec<u8>)>,
}

impl<C: Call> Call for Stale<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.call.call(request)?;
        if let Some((key, bytes)) = &self.hit
            && request.op == Op::Get
            && request.key == *key
        {
            reply.replied = Replied::Hit {
                version: 0,
                bytes: bytes.clone(),
                at_us: None,
                judged_error: false,
            };
        }
        Ok(reply)
    }
}

/// The verdict a case makes the standing check read: one that holds; a failure of rule 1, behind the hit of a
/// filled key with other bytes; or a failure of rule 2, behind the hit of a key at the version that the ledger's
/// row of its invalidation covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Holds,
    Other,
    Covered,
}

impl Standing {
    fn code(self) -> Option<&'static str> {
        match self {
            Self::Holds => None,
            Self::Other => Some("check:1"),
            Self::Covered => Some("check:2"),
        }
    }
}

/// `check_reading` runs `check` over a connection that makes the standing check read `standing`, and runs
/// `behind` between the standing check and the judgment.
fn check_reading(
    (exercise, acts): (&Exercise, &Acts),
    standing: Standing,
    behind: impl FnOnce(),
) -> (i32, String) {
    let held = Book::open(&exercise.base.state, &exercise.header()).unwrap();
    let (ledger, book) = held.expect("the cycle's ledger");
    drop(book);
    let other = (standing == Standing::Other).then(|| filled(&ledger)[0].0);
    let hit = (standing == Standing::Covered).then(|| {
        let gone =
            |line: &&Line| line.op == Op::Invalidate && acts.fate(line.key) == Fate::Invalidated;
        let gone = ledger.lines.iter().find(gone);
        let gone = gone.expect("a key that the pattern invalidates and fills no more");
        (gone.key, acts.content(gone.key, gone.version))
    });
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let behind: Box<dyn FnOnce() + '_> = Box::new(behind);
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        let call = Changing {
            call: commands::remote(exercise, acts, opening)?,
            miss: None,
            other,
            sent: None,
        };
        Ok(Behind {
            call: Stale { call, hit },
            behind: Some(behind),
        })
    };
    let mut out = Vec::new();
    let seams = (commands::answering, connect);
    let held = exercise.clone();
    let exit = checking(
        held,
        (own_euid(), None),
        &seen,
        seams,
        &mut clock_us,
        &mut out,
    );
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
        (&report["interrupted"], result_of(&report)),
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
        (result_of(&report), report["no_result"].is_string()),
        (&Value::Null, true),
        "and its void stands in the report of the held directory: {report}"
    );
}

/// `stood_under` runs `check`, one of the forms in which a case runs the gated check, with the hook `STOOD`
/// installed, and returns what `check` returned beside what the hook read under the report's name of start
/// `ordinal` in `dir`: the entry that stood there between the standing check's return and the first read of the
/// crash's rules, or `None` where none stood.
fn stood_under<T>(dir: &Path, ordinal: u64, check: impl FnOnce() -> T) -> (T, Option<String>) {
    let stood = Rc::new(RefCell::new(None));
    let (read, held) = (Rc::clone(&stood), dir.to_owned());
    let name = record_name("check", ordinal);
    STOOD.set(Some(Box::new(move || {
        *read.borrow_mut() = Some(state::read(&held, &name).unwrap());
    })));
    let checked = check();
    let stood = stood.borrow_mut().take();
    (
        checked,
        stood.expect("the check returned from its standing check"),
    )
}

/// What stands under the report's name of start `ordinal`: the entry's text, or `None` for no entry.
fn standing_under(dir: &Path, ordinal: u64) -> Option<String> {
    state::read(dir, &record_name("check", ordinal)).unwrap()
}

/// The exit of the cell's standing check over `exercise`, with its report handed to a publisher that keeps
/// nothing, so the check writes no report. A case takes it as the premise that the standing check of its
/// fixture passes where the gated check's own exit cannot show it.
fn standing_exit(exercise: &Exercise) -> i32 {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let seams = (commands::answering, commands::remote);
    let mut dropped = |_: &Path, _: &str, _: &[u8], _: commands::Put| Ok(());
    let mut out = Vec::new();
    let publisher: commands::Publish<'_> = &mut dropped;
    commands::checked(
        exercise,
        &seen,
        seams,
        &mut clock_us,
        &mut out,
        Some(publisher),
    )
}

/// The rule on the report: a check stopped between the standing check's return and the first read of the
/// crash's rules finds no entry under the report's name, and none stands there until the command's one
/// publication renames its report into place. Behind the command the name holds the report as the rules
/// return it.
#[test]
fn no_report_stands_under_the_final_name_between_the_standing_check_and_the_crash_s_rules() {
    use super::super::cell::binding::{RecordStep, SCRIPT, Script};
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let ((exit, out), stood, renames) = behind_a_kill(&cycle, || {
        let renames = Rc::new(RefCell::new(Vec::new()));
        let (seen, at) = (Rc::clone(&renames), dir.join(record_name("check", 2)));
        // Each rename of the command notes whether an entry stands under the report's name as it begins.
        let observe = move |step: RecordStep| {
            if step == RecordStep::Rename {
                seen.borrow_mut().push(at.exists());
            }
        };
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(observe),
        }));
        let (checked, stood) = stood_under(dir, 2, || check(exercise));
        drop(SCRIPT.take());
        (checked, stood, renames.take())
    });
    assert_eq!(
        stood, None,
        "no entry stands under the report's name while the crash's rules are still to run"
    );
    assert_eq!(
        renames,
        [false],
        "the command renames one file into place, its one report, and no entry stands under the name as \
         that rename begins"
    );
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    assert_eq!((exit, result["ok"].as_bool()), (0, Some(true)), "{out}");
    let report = cycle.report(2);
    assert_eq!(
        (
            &report["interrupted"],
            result_of(&report),
            &report["no_result"]
        ),
        (&json!(1), &result, &Value::Null),
        "behind the command the name holds the report as the crash's rules return it: {report}"
    );
}

/// A check whose standing check exits above 0 is handed no report and publishes none: the exit and the lines
/// are the standing check's, and the report that an earlier whole check of the start left stays byte for byte,
/// between the two judgments and behind the command.
#[test]
fn a_check_behind_a_standing_exit_above_0_publishes_no_report_and_leaves_an_earlier_one_as_it_was()
{
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (filled, whole, left), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            let filled = fill(exercise, &given);
            (filled, check(exercise), standing_under(dir, 1))
        });
    assert_eq!(
        (first.open, &first.stopped, filled),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "{first:?}"
    );
    assert_eq!(whole.0, 0, "the whole check of start 1: {}", whole.1);
    let left = left.expect("the report of the whole check");
    cycle.ended(1);
    let plain = standing_check(exercise);
    assert_eq!(
        plain.0, 1,
        "premise: a standing check behind the owner's end"
    );
    let (tapped, stood) = stood_under(dir, 1, || check(exercise));
    assert_eq!(tapped, plain, "the standing check's exit and its lines");
    assert_eq!(
        (stood.as_deref(), standing_under(dir, 1).as_deref()),
        (Some(left.as_str()), Some(left.as_str())),
        "the earlier report stays as it was between the two judgments and behind the command"
    );
}

/// The keys that an owner's recovery lost: each read of one misses, over whichever connection, until the owner
/// acknowledges a fill of that key. The hits of the second member read other bytes.
struct Loss(Mutex<BTreeSet<u64>>, Option<u64>);

impl Loss {
    fn of(keys: impl IntoIterator<Item = u64>) -> Self {
        Self(Mutex::new(keys.into_iter().collect()), None)
    }
}

/// A connection to an owner that lost the keys of `loss`. `at_fill` runs ahead of each fill that the connection
/// hands on, and `behind` behind each reply, with whether the owner has taken a fill of every lost key. Its error
/// ends the call as a channel that ended.
struct Lost<'l, C> {
    call: C,
    loss: &'l Loss,
    at_fill: &'l dyn Fn(),
    behind: &'l dyn Fn(Request, bool) -> Result<(), String>,
}

impl<C: Call> Call for Lost<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        if request.op == Op::Fill {
            (self.at_fill)();
        }
        let mut reply = self.call.call(request)?;
        let mut lost = self.loss.0.lock().unwrap();
        if (request.op, &reply.replied) == (Op::Fill, &Replied::Acked) {
            lost.remove(&request.key);
        } else if request.op == Op::Get && lost.contains(&request.key) {
            reply.replied = Replied::Miss;
        }
        let refilled = lost.is_empty();
        drop(lost);
        (self.behind)(request, refilled)?;
        Ok(reply)
    }
}

/// `check_of_a_loss` runs `check` over `exercise` through a [`Lost`] of `loss`, and returns its exit and lines.
fn check_of_a_loss(
    exercise: &Exercise,
    loss: &Loss,
    at_fill: &dyn Fn(),
    behind: &dyn Fn(Request, bool) -> Result<(), String>,
) -> (i32, String) {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        let call = Changing {
            call: commands::remote(exercise, acts, opening)?,
            miss: None,
            other: loss.1,
            sent: None,
        };
        Ok(Lost {
            call,
            loss,
            at_fill,
            behind,
        })
    };
    let (held, seams) = (exercise.clone(), (commands::answering, connect));
    let (caller, mut out) = ((own_euid(), None), Vec::new());
    let exit = checking(held, caller, &seen, seams, &mut clock_us, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// `listening` waits for the owner's socket: an owner listens behind its check of the entry at the open record's
/// name, so a case restates that record behind it alone.
fn listening(dir: &Path) {
    let begun = Reading::now();
    while !dir.join(SOCKET).exists() && begun.elapsed() < SPAN {
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// `restated` publishes the record of `kind` and `ordinal` again with `members` in the place of its own.
fn restated(dir: &Path, (kind, ordinal): (&str, u64), members: &[(&str, Value)]) {
    let name = record_name(kind, ordinal);
    let text = state::read(dir, &name).unwrap().expect("the record");
    let mut record: Value = serde_json::from_str(text.trim_end()).unwrap();
    for (member, value) in members {
        record[*member] = value.clone();
    }
    state::publish(dir, &name, format!("{record}\n").as_bytes()).unwrap();
}

/// `recorded_cold` puts the open of the serving start 2 on record as a cold one whose store named no checkpoint,
/// the open behind which the standing check refills each filled key that missed. It returns the first filled key,
/// a fill that start 1 owes.
fn recorded_cold(exercise: &Exercise) -> u64 {
    use super::super::cell::rules::OPENED_COLD;
    let dir = exercise.base.state.as_path();
    listening(dir);
    let cold = [
        ("open", "cold".into()),
        ("reason_code", OPENED_COLD.into()),
        ("warm_reads_peak", Value::Null),
    ];
    restated(dir, ("open", 2), &cold);
    restated(dir, ("gated", 2), &[("checkpoint_named", false.into())]);
    let held = Book::open(dir, &exercise.header()).unwrap();
    filled(&held.expect("the cycle's ledger").0)[0].0
}

/// `behind_a_cold_recovery` is [`behind_a_kill`] behind [`recorded_cold`], whose key it hands `commands`.
fn behind_a_cold_recovery<T: Send>(cycle: &Cycle, commands: impl FnOnce(u64) -> T + Send) -> T {
    let exercise = &cycle.exercise;
    behind_a_kill(cycle, || commands(recorded_cold(exercise)))
}

/// The rule on a second check, behind a check that a kill ends ahead of its report. Start 2 lost a fill that
/// start 1 owes. Its first check misses the key, refills it and ends between the standing check's return and
/// the report; the record of the missed key, tied to start 2 and its session, stands as that refill is sent.
/// The second check finds the key served: it exits 1, prints no line, publishes no report and tells the
/// record's path. The case refuses a check that keeps the keys it missed in memory until it publishes its
/// report.
#[test]
fn a_check_behind_one_that_ended_between_its_refill_of_an_owed_key_and_its_report_gives_no_result()
{
    use super::super::cell::said::{Deferred, waiting};
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let (key, session, stood, first, (again, told)) = behind_a_cold_recovery(&cycle, |key| {
        let stood = RefCell::new(Vec::new());
        let at_fill = || {
            let record = state::read(dir, &record_name("missed", 2)).unwrap();
            stood.borrow_mut().push(record);
        };
        let end = || std::panic::resume_unwind(Box::new("the check ends ahead of its report"));
        STOOD.set(Some(Box::new(end)));
        let loss = Loss::of([key]);
        let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            check_of_a_loss(exercise, &loss, &at_fill, &|_, _| Ok(()))
        }));
        let first = (first.is_err(), standing_under(dir, 2));
        let said = Deferred::begin();
        let again = check_of_a_loss(exercise, &loss, &at_fill, &|_, _| Ok(()));
        let again = (again, standing_under(dir, 2));
        let told = waiting();
        drop(said);
        let again = (again, told);
        (key, second_session(dir), stood.take(), first, again)
    });
    assert_eq!(first, (true, None), "the first check ended with no report");
    let row = cycle.ledger().lines.pop().expect("the row of the refill");
    assert_eq!(
        (row.op, row.key, row.session),
        (Op::Fill, key, session),
        "premise: the owner acknowledged the first check's refill of the key"
    );
    let record = json!({
        "form": super::super::cell::owner::FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": 2,
        "session": session,
        "keys": [key],
    });
    assert_eq!(
        again,
        ((1, String::new()), None),
        "the second check prints no RESULT over the repaired key and publishes no report"
    );
    let path = dir.canonicalize().unwrap().join(record_name("missed", 2));
    let named = format!(
        "{} stands: a refill by an earlier check of start 2 cannot be excluded",
        path.display()
    );
    assert!(told.iter().any(|line| line.contains(&named)), "{told:?}");
    assert_eq!(
        stood,
        [Some(format!("{record}\n"))],
        "the record of the missed key stands as the one refill is sent"
    );
}

/// The rule on a second check, behind a check that fails behind the owner's acknowledgment of its refill: at
/// the append of the refill's row, which leaves the ledger as it stood, and at its second read of the key. The
/// case refuses a rule that finds an earlier refill by its row in the ledger, and a record that a check lodges
/// behind its refills.
#[test]
fn a_check_behind_one_that_failed_behind_its_acknowledged_refill_of_an_owed_key_gives_no_result() {
    use super::super::cell::ledger::FAILED_SYNCS;
    for appended in [false, true] {
        let cycle = Cycle::new();
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        let rows = || {
            let held = Book::open(dir, &exercise.header()).unwrap();
            held.expect("the cycle's ledger").0.lines.len()
        };
        let (acked, first, grown, again) = behind_a_cold_recovery(&cycle, |key| {
            let (before, acked) = (rows(), Cell::new(false));
            let behind = |request: Request, refilled: bool| {
                acked.set(refilled);
                match request.op {
                    Op::Fill if !appended => FAILED_SYNCS.set(1),
                    Op::Get if refilled => return Err("the channel ended".to_owned()),
                    _ => {}
                }
                Ok(())
            };
            let loss = Loss::of([key]);
            let first = check_of_a_loss(exercise, &loss, &|| {}, &behind);
            let grown = rows() - before;
            let again = check_of_a_loss(exercise, &loss, &|| {}, &|_, _| Ok(()));
            let again = (again, standing_under(dir, 2));
            (acked.get(), first, grown, again)
        });
        assert_eq!(
            (acked, first, grown),
            (true, (1, String::new()), usize::from(appended)),
            "appended {appended}: premise: the first check failed behind the acknowledged refill"
        );
        assert_eq!(
            again,
            ((1, String::new()), None),
            "appended {appended}: the second check prints no RESULT over the repaired key and publishes no \
             report"
        );
    }
}

/// The control: one uninterrupted check of the same cycle fails it on the owed fill that it missed, and leaves
/// the cache filled. A second check gives no result there either, and the first one's report stays. The case
/// refuses a record that is cleared at the report's publication.
#[test]
fn an_uninterrupted_check_fails_on_the_owed_fill_it_missed_and_a_second_one_leaves_its_report() {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (first, report, again, left) = behind_a_cold_recovery(&cycle, |key| {
        let loss = Loss::of([key]);
        let checked = || check_of_a_loss(exercise, &loss, &|| {}, &|_, _| Ok(()));
        let (first, report) = (checked(), standing_under(dir, 2));
        (first, report, checked(), standing_under(dir, 2))
    });
    let result = tagged(&first.1, "RESULT").expect("a RESULT line");
    assert_eq!(
        (first.0, &result["ok"], &result["reason_code"]),
        (0, &json!(false), &json!("check:missed-fill")),
        "{}",
        first.1
    );
    let report = report.expect("the report of the first check");
    let stated: Value = serde_json::from_str(report.trim_end()).unwrap();
    assert_eq!(
        (result_of(&stated), &stated["missed_fills"]),
        (&result, &json!(1)),
        "{stated}"
    );
    assert_eq!(again, (1, String::new()), "the second check");
    assert_eq!(left, Some(report), "the first check's report stays");
}

/// A check that missed no filled key sends no refill and leaves no record, so a second check of its start
/// judges the cycle as the first did. The case refuses a record that each check leaves, whatever it missed.
#[test]
fn a_second_check_of_a_start_whose_first_check_missed_no_key_passes_behind_a_cold_open() {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (first, again, record) = behind_a_cold_recovery(&cycle, |_| {
        let (first, again) = (check(exercise), check(exercise));
        let record = state::read(dir, &record_name("missed", 2)).unwrap();
        (first, again, record)
    });
    let result = tagged(&first.1, "RESULT").expect("a RESULT line");
    assert_eq!((first.0, &result["ok"]), (0, &json!(true)), "{}", first.1);
    assert_eq!((&again, record), (&first, None), "the second check passes");
}

/// A record of missed keys binds the start that its name states and no other. Start 2's check fails on the
/// owed fill that it missed, refills it and leaves its record, and start 2 stops clean. Start 3 misses nothing,
/// and its first check passes beside that record. The case refuses a rule that takes the record of any start of
/// the cycle for the judged one's.
#[test]
fn the_record_of_one_start_s_missed_keys_withholds_no_pass_from_the_next_start_of_its_cycle() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(sent, (0, String::new()), "the fill ahead of the kill");
    let second = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &second);
    let loss = Loss::of([]);
    let checked = || check_of_a_loss(exercise, &loss, &|| {}, &|_, _| Ok(()));
    let (second, lost, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        loss.0.lock().unwrap().insert(recorded_cold(exercise));
        checked()
    });
    assert_eq!(second.stopped, Stopped::Clean, "{second:?}");
    cycle.ended(2);
    let result = tagged(&lost.1, "RESULT").expect("a RESULT line");
    assert_eq!(
        (lost.0, &result["reason_code"]),
        (0, &json!("check:missed-fill")),
        "{}",
        lost.1
    );
    let third = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &third);
    let (third, (served, records), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
            let served = checked();
            let stands = |ordinal| dir.join(record_name("missed", ordinal)).exists();
            (served, [2, 3].map(stands))
        });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    assert_eq!(records, [true, false], "the record of start 2 alone stands");
    let passed = tagged(&served.1, "RESULT").map(|result| result["ok"].clone());
    assert_eq!(
        (served.0, passed),
        (0, Some(json!(true))),
        "start 3 passes at its first check: {}",
        served.1
    );
}

/// An entry under the name of the record of missed keys withholds a pass whatever it holds: bytes that are no
/// record, another start's record, one of another session, and a link to no file. The case refuses a reader
/// that takes an entry it cannot read or place for the record of no missed key.
#[test]
fn a_record_of_missed_keys_that_does_not_read_or_names_another_start_or_session_is_no_result() {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let checks = behind_a_cold_recovery(&cycle, |key| {
        let session = second_session(dir);
        let record = |ordinal: u64, session: u64| {
            let form = super::super::cell::owner::FORM;
            let record = json!({"form": form, "run": base.run, "cycle": base.cycle, "ordinal": ordinal,
                                "session": session, "keys": [key]});
            format!("{record}\n")
        };
        let whole = record(2, session);
        let planted = [
            ("a cut record", whole[..whole.len() / 2].to_owned()),
            ("another start", record(1, session)),
            ("another session", record(2, session + 2)),
        ];
        let path = dir.join(record_name("missed", 2));
        let mut checks: Vec<_> = (planted.into_iter())
            .map(|(row, text)| {
                std::fs::write(&path, text).unwrap();
                (row, check(exercise), standing_under(dir, 2))
            })
            .collect();
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("absent", &path).unwrap();
        checks.push(("a link to no file", check(exercise), standing_under(dir, 2)));
        std::fs::remove_file(&path).unwrap();
        checks
    });
    let withheld = |(row, ..): &(&'static str, (i32, String), Option<String>)| {
        (*row, (1, String::new()), None)
    };
    let withheld: Vec<_> = checks.iter().map(withheld).collect();
    assert_eq!(checks, withheld, "each row's check and the report it left");
}

/// A check that cannot lodge the record of the keys it missed sends no refill: it fails by the miss that its own
/// first read found, it tells the write that failed and names it in its report, and the loss stays for the next check
/// to read. Where another key hits with other bytes the same check prints that failure, which its first reads show
/// too. The case refuses a check that goes on to its refills without the record, and one that hides what it read.
#[test]
fn a_check_that_cannot_record_its_missed_keys_refills_none_and_the_next_one_reads_the_loss() {
    use super::super::cell::said::{Deferred, waiting};
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (first, left, fills, again, other) = behind_a_cold_recovery(&cycle, |key| {
        let fills = Cell::new(0);
        let at_fill = || fills.set(fills.get() + 1);
        let held = dir.join(format!("{}.tmp", record_name("missed", 2)));
        std::fs::write(&held, b"another writer's").unwrap();
        let (loss, said) = (Loss::of([key]), Deferred::begin());
        let first = check_of_a_loss(exercise, &loss, &at_fill, &|_, _| Ok(()));
        let report = standing_under(dir, 2).expect("the report of the first check");
        let left = (waiting().join("\n"), report);
        drop(said);
        let book = Book::open(dir, &exercise.header()).unwrap();
        let mut changed = Loss::of([key]);
        changed.1 = Some(filled(&book.expect("the cycle's ledger").0)[1].0);
        let other = check_of_a_loss(exercise, &changed, &at_fill, &|_, _| Ok(()));
        std::fs::remove_file(&held).unwrap();
        let sent = fills.get();
        let again = check_of_a_loss(exercise, &loss, &at_fill, &|_, _| Ok(()));
        (first, left, sent, again, other)
    });
    assert_eq!(fills, 0, "the refills of the checks that lodged no record");
    for ((exit, out), code) in [
        (first, "check:missed-fill"),
        (other, "check:1"),
        (again, "check:missed-fill"),
    ] {
        let result = tagged(&out, "RESULT").map(|result| result["reason_code"].clone());
        assert_eq!((exit, result), (0, Some(json!(code))), "{out}");
    }
    let (told, left) = left;
    let left: Value = serde_json::from_str(left.trim_end()).unwrap();
    let path = dir.canonicalize().unwrap().join(record_name("missed", 2));
    let unwritten = format!("{} is not recorded", path.display());
    for named in [&told, left["refused"].as_str().unwrap_or_default()] {
        assert!(named.contains(&unwritten), "{told}: {left}");
    }
}

/// A connection of a check to start 2, which serves under a session of its own, as the records and the check of
/// the case name it: under `session`, the one of start 1. `served` answers that own session ahead of the dial.
fn check_under_one_session(
    exercise: &Exercise,
    (loss, session): (&Loss, u64),
    at_fill: &dyn Fn(),
    served: impl FnOnce() -> u64,
) -> (i32, String) {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        let mut serving = opening.clone();
        serving.session = Some(served());
        let call = commands::remote(exercise, acts, &serving)?;
        Ok(Lost {
            call: Under { call, session },
            loss,
            at_fill,
            behind: &|_, _| Ok(()),
        })
    };
    let (held, seams) = (exercise.clone(), (commands::answering, connect));
    let (caller, mut out) = ((own_euid(), None), Vec::new());
    let exit = checking(held, caller, &seen, seams, &mut clock_us, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// A turnover between a check's lookup of the end and its dial. The check selected start 1, which then stops
/// clean. Start 2 opens warm under the same session and lost a fill that it owes, and its owner takes the dial.
/// The check sends no fill, leaves no record and exits 1, and start 2's own check then reads the loss. The case
/// refuses a check that refills a key of another start than the one its record names.
#[test]
fn a_check_whose_start_gives_way_ahead_of_its_dial_refills_no_key_and_the_next_start_s_check_reads_the_loss()
 {
    use std::sync::mpsc::channel;
    let given = &Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (loss, fills) = (Loss::of([]), AtomicU64::new(0));
    let (loss, fills) = (&loss, &fills);
    let at_fill = || {
        fills.fetch_add(1, Ordering::AcqRel);
    };
    let ((dialing, dials), (opened, serves)) = (channel(), channel());
    let (early, left, sent, later) = std::thread::scope(|threads| {
        let (first, (early, session), _) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, given), move |_| {
                assert_eq!(fill(exercise, given), (0, String::new()), "the fill");
                let held = Book::open(dir, &exercise.header()).unwrap();
                let rows = held.expect("the cycle's ledger").0;
                loss.0.lock().unwrap().insert(filled(&rows)[0].0);
                let session = rows.lines[0].session;
                let served = move || {
                    dialing.send(()).unwrap();
                    serves.recv_timeout(SPAN).expect("start 2 serves")
                };
                let early = threads.spawn(move || {
                    check_under_one_session(exercise, (loss, session), &at_fill, served)
                });
                dials.recv_timeout(SPAN).expect("the check's dial");
                (early, session)
            });
        assert_eq!(first.stopped, Stopped::Clean, "{first:?}");
        cycle.ended(1);
        let second = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &second);
        let (second, checks, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, given), |_| {
            listening(dir);
            let served = second_session(dir);
            restated(dir, ("open", 2), &[("session", session.into())]);
            opened.send(served).unwrap();
            let early = early.join().unwrap();
            let left = [1, 2].map(|ordinal| dir.join(record_name("missed", ordinal)).exists());
            let sent = fills.load(Ordering::Acquire);
            let later = check_under_one_session(exercise, (loss, session), &at_fill, || served);
            (early, left, sent, later)
        });
        assert_eq!(second.open, Opened::Warm, "{second:?}");
        checks
    });
    let result = tagged(&later.1, "RESULT").map(|result| result["reason_code"].clone());
    assert_eq!(
        (early, left, sent),
        ((1, String::new()), [false, false], 0),
        "the check that selected start 1; start 2's own check then read {result:?}"
    );
    assert_eq!(
        (later.0, result),
        (0, Some(json!("check:3"))),
        "start 2's own check reads the fill that start 2 lost: {}",
        later.1
    );
}

/// `recorded_emptied` puts the open of start 2 on record as a warm one that loaded nothing under an untrusted
/// reading of the segment clock. Rule 3 then asks for a refill of each filled key.
fn recorded_emptied(exercise: &Exercise) {
    listening(&exercise.base.state);
    emptied_open(exercise);
}

/// The records of [`recorded_emptied`], for a start 2 whose records stand.
fn emptied_open(exercise: &Exercise) {
    use super::super::cell::rules::{CLOCK_MARK, Clock};
    let dir = exercise.base.state.as_path();
    state::publish(dir, CLOCK_MARK, Clock::mark().as_bytes()).unwrap();
    let states = |ordinal: u64, reading: &str, reason: Value, load: Value| {
        let clock = json!({"provider": "segment", "reading": reading, "reason": reason});
        restated(dir, ("open", ordinal), &[("clock", clock), ("load", load)]);
    };
    states(1, "unread", Value::Null, Value::Null);
    let load = json!({"installed": 0, "omitted": KEYS, "cause": null, "reason": null});
    states(2, "untrusted", "UnorderedWriter".into(), load);
}

/// A failure that no refill changes stands beside a record of missed keys. Start 2 lost its filled keys, and in
/// two rows the first of them hits with other bytes instead. A first check ends at its first refill, which the
/// owner acknowledged and no row holds. The second one sends none: it prints and publishes `check:1` for the other
/// bytes, and without them `check:missed-fill` for the keys that its own first read missed again, which no refill
/// can stand for. The case refuses a record that hides either failure, and a rule that fails
/// by a refill which the check left out or whose row it does not find.
#[test]
fn a_check_behind_a_record_of_missed_keys_prints_the_other_bytes_it_reads_and_fails_by_no_refill_left_out()
 {
    for (emptied, other) in [(false, true), (false, false), (true, true), (true, false)] {
        let cycle = Cycle::new();
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        let (recorded, again, seen) = behind_a_kill(&cycle, || {
            match emptied {
                true => recorded_emptied(exercise),
                false => drop(recorded_cold(exercise)),
            }
            let held = Book::open(dir, &exercise.header()).unwrap();
            let keys = filled(&held.expect("the cycle's ledger").0);
            let mut loss = Loss::of(keys.iter().skip(usize::from(other)).map(|key| key.0));
            loss.1 = other.then_some(keys[0].0);
            let ends = |request: Request, _| match request.op {
                Op::Fill => Err("the channel ended".to_owned()),
                _ => Ok(()),
            };
            check_of_a_loss(exercise, &loss, &|| {}, &ends);
            let recorded = dir.join(record_name("missed", 2)).exists();
            let fills = Cell::new(0);
            let at_fill = || fills.set(fills.get() + 1);
            let again = check_of_a_loss(exercise, &loss, &at_fill, &|_, _| Ok(()));
            let seen = (fills.get(), standing_under(dir, 2).is_some());
            (recorded, again, seen)
        });
        assert!(recorded, "premise: the first check lodged its record");
        let result = tagged(&again.1, "RESULT").map(|result| result["reason_code"].clone());
        let code = if other {
            "check:1"
        } else {
            "check:missed-fill"
        };
        assert_eq!(
            (again.0, result, seen),
            (0, Some(json!(code)), (0, true)),
            "emptied {emptied}, other bytes {other}: {}",
            again.1
        );
    }
}

/// A check that passes the standing lines through publishes the standing report once, behind its own judgment:
/// no entry stands under the report's name between the two judgments, and behind the command the name holds
/// the bytes that the cell's check builds for the start and the printed `RESULT`. That publication replaces a
/// regular file that stands under the name: a second check, between whose standing check and judgment another
/// report takes the name, leaves its own report there.
#[test]
fn a_check_that_passes_the_standing_lines_through_publishes_the_standing_bytes_behind_its_judgment()
{
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let name = record_name("check", 1);
    // A report of this exercise and start that states no result: other bytes than a passing check's report.
    let plant = commands::check_report(exercise, 1, &Value::Null, 0);
    let (first, (filled, ((exit, out), stood), published, again), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            let filled = fill(exercise, &given);
            let checked = stood_under(dir, 1, || check(exercise));
            let published = standing_under(dir, 1);
            let planted = Cell::new(false);
            let again = check_behind(exercise, || {
                state::publish(dir, &name, plant.as_bytes()).unwrap();
                planted.set(true);
            });
            let behind = (again, planted.get(), standing_under(dir, 1));
            (filled, checked, published, behind)
        });
    assert_eq!(
        (first.open, &first.stopped, filled),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "{first:?}"
    );
    assert_eq!(
        stood, None,
        "no entry stands under the report's name while the judgment is still to run"
    );
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    assert_eq!((exit, result["ok"].as_bool()), (0, Some(true)), "{out}");
    let built = commands::check_report(exercise, 1, &result, 0);
    assert_eq!(
        published.as_deref(),
        Some(built.as_str()),
        "behind the command the name holds the standing report's bytes as the cell's check builds them"
    );
    let ((exit, out), planted, replaced) = again;
    assert!(
        planted,
        "premise: the file took the report's name behind the second standing check"
    );
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    assert_eq!(
        (exit, result["ok"].as_bool()),
        (0, Some(true)),
        "the second check: the file under the report's name is no input of its judgment: {out}"
    );
    let built = commands::check_report(exercise, 1, &result, 0);
    assert_ne!(built, plant, "premise: the planted file holds other bytes");
    assert_eq!(
        replaced.as_deref(),
        Some(built.as_str()),
        "the second check's one publication replaces the file that took the report's name"
    );
}

/// A check that passes the standing lines through exits 1 with no line where its one publication is refused,
/// and the entry that refused it stays. Where the publication stands and a line cannot be written, it exits 1
/// behind the published report: the report goes under its name ahead of the lines.
#[test]
fn a_pass_through_whose_publication_is_refused_prints_no_line_and_one_whose_line_is_refused_has_published()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let taken = dir.join(record_name("check", 1));
    let (first, (filled, refused, closed, whole), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            let filled = fill(exercise, &given);
            // A directory under the report's name refuses the publication ahead of any change. The standing
            // check passes over it, so the exit that follows is the publication's.
            std::fs::create_dir(&taken).unwrap();
            let refused = (standing_exit(exercise), check(exercise), taken.is_dir());
            std::fs::remove_dir(&taken).unwrap();
            // An output that refuses every write.
            let mut shut = Refusing(Arc::default());
            let closed = (check_into(exercise, &mut shut), standing_under(dir, 1));
            std::fs::remove_file(&taken).unwrap();
            (filled, refused, closed, check(exercise))
        });
    assert_eq!(
        (first.open, &first.stopped, filled),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "{first:?}"
    );
    assert_eq!(
        refused,
        (0, (1, String::new()), true),
        "a refused publication behind a standing check that passes: exit 1, no line, and the entry under \
         the name stays"
    );
    let result = tagged(&whole.1, "RESULT").expect("a RESULT line");
    assert_eq!(whole.0, 0, "premise: the same check passes: {}", whole.1);
    let built = commands::check_report(exercise, 1, &result, 0);
    assert_eq!(
        closed,
        (1, Some(built)),
        "a line that cannot be written: exit 1 behind the report, which stands under its name"
    );
}

/// A check that keeps a standing failure of rule 1 ahead of a refusal of its judgment publishes one report,
/// behind that judgment: no entry stands under the report's name between the two judgments, and behind the
/// command the name holds the standing report with its `result` and the refusal under `refused`.
#[test]
fn a_check_that_keeps_a_standing_failure_ahead_of_a_refusal_publishes_the_report_with_the_refusal_behind_its_judgment()
 {
    let cycle = Cycle::new();
    let (exercise, acts, dir) = (&cycle.exercise, &cycle.acts, cycle.dir());
    let reuse = record_name("reuse", 2);
    let (((exit, out), stood), published) = behind_a_kill(&cycle, || {
        state::publish(dir, &reuse, b"{}\n").unwrap();
        let reading = || check_reading((exercise, acts), Standing::Other, || ());
        let checked = stood_under(dir, 2, reading);
        std::fs::remove_file(dir.join(&reuse)).unwrap();
        (checked, standing_under(dir, 2))
    });
    assert_eq!(
        stood, None,
        "no entry stands under the report's name while the judgment is still to run"
    );
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    assert_eq!(
        (exit, result["reason_code"].as_str()),
        (0, Some("check:1")),
        "{out}"
    );
    let report: Value = serde_json::from_str(published.expect("the report").trim_end()).unwrap();
    assert_eq!(
        (result_of(&report), &report["no_result"]),
        (&result, &Value::Null),
        "behind the command the name holds the report with the standing failure as its result: {report}"
    );
    let refused = report["refused"].as_str().unwrap_or_default();
    assert!(refused.contains("cell-reuse.2"), "{report}");
}

/// A check whose cycle the crash's rules withhold publishes one report, behind those rules: no entry stands
/// under the report's name between the two judgments, and behind the command the name holds the report as the
/// rules return it, with a null `result`, the reason under `no_result` and the crash's members.
#[test]
fn a_check_whose_cycle_the_crash_s_rules_withhold_publishes_the_report_with_no_result_behind_those_rules()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let reuse = record_name("reuse", 2);
    let (((exit, out), stood), published) = behind_a_kill(&cycle, || {
        // The record of start 1 names no range, so a reuse record that counts one is no record of its recovery.
        let counted = line(&reuse_record(1, 1));
        state::publish(dir, &reuse, counted.as_bytes()).unwrap();
        let checked = stood_under(dir, 2, || check(exercise));
        std::fs::remove_file(dir.join(&reuse)).unwrap();
        (checked, standing_under(dir, 2))
    });
    assert_eq!(
        stood, None,
        "no entry stands under the report's name while the crash's rules are still to run"
    );
    assert_eq!((exit, out.as_str()), (1, ""), "a cycle that is no result");
    let report: Value = serde_json::from_str(published.expect("the report").trim_end()).unwrap();
    assert_eq!(
        (result_of(&report), &report["interrupted"]),
        (&Value::Null, &json!(1)),
        "behind the command the name holds the report as the crash's rules return it: {report}"
    );
    let why = report["no_result"].as_str().unwrap_or_default();
    assert!(why.contains("the reuse record counts 1 ranges"), "{report}");
}

/// A check that refuses its cycle ahead of the crash's rules publishes one report, behind that refusal: no entry
/// stands under the report's name between the two judgments, and behind the command the name holds the
/// standing report with a null `result` and the reason under `no_result`, and no member of the crash.
#[test]
fn a_check_refused_ahead_of_the_crash_s_rules_publishes_the_standing_report_voided_behind_that_refusal()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let later = record_name("start", 3);
    let (((exit, out), stood), published) = behind_a_kill(&cycle, || {
        let behind = || {
            check_behind(exercise, || {
                let start = start_record(base, 3, FIRST_BOOT, (1_000_000, None, None), true);
                state::publish(dir, &later, start.as_bytes()).unwrap();
            })
        };
        let checked = stood_under(dir, 2, behind);
        std::fs::remove_file(dir.join(&later)).unwrap();
        (checked, standing_under(dir, 2))
    });
    assert_eq!(
        stood, None,
        "no entry stands under the report's name while the judgment is still to run"
    );
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "a start that began behind the standing check is no start that check judged"
    );
    let report: Value = serde_json::from_str(published.expect("the report").trim_end()).unwrap();
    assert_eq!(
        (
            result_of(&report),
            report["no_result"].is_string(),
            report.get("interrupted")
        ),
        (&Value::Null, true, None),
        "behind the command the name holds the standing report, voided: {report}"
    );
    let own = commands::check_report(exercise, 2, &Value::Null, 0);
    let own: Value = serde_json::from_str(own.trim_end()).unwrap();
    for member in ["form", "run", "cycle", "ordinal", "arm", "missed_fills"] {
        assert_eq!(report[member], own[member], "{member}: {report}");
    }
}

/// A check that cannot tell which start its standing check judged publishes no report: a report names the
/// start it judges. The standing check passes and hands its report, and no entry stands under the report's
/// name between the two judgments or behind the command.
#[test]
fn a_check_whose_judged_start_is_unknown_publishes_no_report() {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (((exit, out), stood), published) = behind_a_kill(&cycle, || {
        assert_eq!(
            standing_exit(exercise),
            0,
            "premise: the standing check of start 2 passes"
        );
        let session = second_session(dir);
        let planted = RefCell::new(Vec::new());
        // Behind the standing check start 3 opens under the session of start 2: two opens name the session
        // that the check read under.
        let behind = || {
            check_behind(exercise, || {
                *planted.borrow_mut() = later(exercise, (3, session), false);
            })
        };
        let checked = stood_under(dir, 2, behind);
        for name in planted.borrow().iter() {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        (checked, standing_under(dir, 2))
    });
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "two opens name the reply's session: the judged start is unknown"
    );
    assert_eq!(
        (stood, published),
        (None, None),
        "no entry under the report's name between the two judgments, and none behind the command"
    );
}

/// Whether a holder has the ledger's lock in `dir`: a second descriptor of the ledger's file is refused it.
fn ledger_locked(dir: &Path) -> bool {
    let ledger = std::fs::File::open(dir.join(LEDGER)).unwrap();
    match ledger.try_lock() {
        Ok(()) => false,
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(error) => panic!("the ledger's lock: {error}"),
    }
}

/// What a case reads of one gated check and its one publication.
#[derive(Debug)]
struct Way {
    exit: i32,
    out: String,
    /// For each rename that installs the report, whether the ledger's lock is held as that rename begins.
    locked: Vec<bool>,
    /// The entry under the report's name at the first call behind each such rename: the report as it becomes
    /// visible.
    visible: Vec<Option<String>>,
    /// The entry under the report's name behind the command.
    left: Option<String>,
    /// Whether the ledger's lock is free as the command returns.
    free: bool,
}

/// `way` runs `check`, one of the forms in which a case runs the gated check, over the state directory `dir`
/// and reads what [`Way`] names around the publication of the report of start `ordinal`. A rename installs the
/// report where the report's staging file stands as the rename begins; `renaming` runs as such a rename
/// begins, ahead of the read of the ledger's lock.
fn way(
    dir: &Path,
    ordinal: u64,
    mut renaming: impl FnMut() + 'static,
    check: impl FnOnce() -> (i32, String),
) -> Way {
    use super::super::cell::binding::{RecordStep, SCRIPT, Script};
    let name = record_name("check", ordinal);
    let (at, staging) = (dir.join(&name), dir.join(format!("{name}.tmp")));
    let seen = Rc::new(RefCell::new((Vec::new(), Vec::new())));
    let (noted, held) = (Rc::clone(&seen), dir.to_owned());
    let mut renamed = false;
    let observe = move |step: RecordStep| {
        if renamed {
            let entry = std::fs::read(&at).ok();
            let entry = entry.map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
            noted.borrow_mut().1.push(entry);
        }
        renamed = step == RecordStep::Rename && staging.exists();
        if renamed {
            renaming();
            noted.borrow_mut().0.push(ledger_locked(&held));
        }
    };
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(observe),
    }));
    let (exit, out) = check();
    drop(SCRIPT.take());
    let (locked, visible) = seen.take();
    Way {
        exit,
        out,
        locked,
        visible,
        left: standing_under(dir, ordinal),
        free: !ledger_locked(dir),
    }
}

/// Where a case's second check stands as the first one's rename begins: at the write of a report of its own,
/// which is a publication at the same time as the first one's, or ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Second {
    Staged,
    Ended,
}

/// Two checks of one state directory never publish at one time. The first check holds the ledger's lock from
/// its standing check's read of the ledger to its one publication. A second check that starts between the
/// first one's check of its staging file and its rename, on a thread of its own, is refused by its standing
/// check with exit 2 and no line: it begins no publication, so the rename installs the file the first check
/// wrote, and the entry under the report's name holds that check's whole report from the instant it becomes
/// visible. Behind the first check's end the lock is free, and the same second check runs whole and leaves its
/// own whole report. Outside the lock two checks publish at one time, and the name then holds what the first
/// check did not rule.
#[test]
fn a_check_that_starts_inside_another_one_s_publication_is_refused_by_the_ledger_s_lock_and_each_report_under_the_name_is_whole()
 {
    use super::super::cell::binding::{RecordStep, SCRIPT, Script};
    use std::sync::mpsc;
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (filled, overlapped, behind), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            let filled = fill(exercise, &given);
            let (go, gone) = mpsc::channel::<()>();
            let (tell, told) = mpsc::channel::<Second>();
            let (resume, resumed) = mpsc::channel::<()>();
            let overlapped = std::thread::scope(|threads| {
                let staged = tell.clone();
                let second = threads.spawn(move || {
                    // The second check starts at the first one's word. Where it comes to write a report of its
                    // own it says so and waits there: it then publishes at the same time as the first check.
                    gone.recv_timeout(SPAN).ok()?;
                    let mut resumed = Some(resumed);
                    let observe = move |step: RecordStep| {
                        if step == RecordStep::Write
                            && let Some(resumed) = resumed.take()
                        {
                            let _ = staged.send(Second::Staged);
                            let _ = resumed.recv_timeout(SPAN);
                        }
                    };
                    SCRIPT.set(Some(Script {
                        outcomes: Vec::new(),
                        reached: Vec::new(),
                        observe: Box::new(observe),
                    }));
                    let checked = check(exercise);
                    let script = SCRIPT.take().expect("the second check's script");
                    let created = |(step, _): &(RecordStep, _)| *step == RecordStep::Create;
                    let staged = script.reached.iter().any(created);
                    let _ = tell.send(Second::Ended);
                    Some((checked, staged))
                });
                let met = Rc::new(RefCell::new(None));
                let noted = Rc::clone(&met);
                // As the first check's rename begins, the second check starts, and the rename waits until that
                // check has come to write a report of its own or has ended.
                let renaming = move || {
                    go.send(()).unwrap();
                    *noted.borrow_mut() = told.recv_timeout(SPAN).ok();
                };
                let first = way(dir, 1, renaming, || check(exercise));
                let _ = resume.send(());
                let second = second.join().unwrap();
                (first, met.take(), second)
            });
            let behind = way(dir, 1, || (), || check(exercise));
            (filled, overlapped, behind)
        });
    assert_eq!(
        (first.open, &first.stopped, filled),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "{first:?}"
    );
    let (first, met, second) = overlapped;
    assert_eq!(
        met,
        Some(Second::Ended),
        "the second check, started as the first one's rename began, ended ahead of that rename and never \
         came to write a report of its own"
    );
    assert_eq!(
        second,
        Some(((2, String::new()), false)),
        "the second check is refused under the first one's hold of the ledger: exit 2, no line, and no \
         file of a publication created"
    );
    for (which, way) in [
        ("the first check", &first),
        ("the second, run again", &behind),
    ] {
        let result = tagged(&way.out, "RESULT").expect("a RESULT line");
        assert_eq!(
            (way.exit, result["ok"].as_bool()),
            (0, Some(true)),
            "{which}: {way:?}"
        );
        let built = commands::check_report(exercise, 1, &result, 0);
        assert_eq!(
            (&way.locked, &way.visible, &way.left, way.free),
            (&vec![true], &vec![Some(built.clone())], &Some(built), true),
            "{which} renames its report under the ledger's lock, the entry holds its whole report from the \
             instant it becomes visible, and the lock is free behind the command"
        );
    }
}

/// The one publication of a check runs under the ledger's lock on every way out that publishes, and the lock
/// is let go behind it on every way out. For each of the seven ways: as the rename that installs the report
/// begins, a second descriptor of the ledger is refused its lock; the entry under the report's name holds, at
/// the first call behind that rename, the whole report that stands there behind the command; as the command
/// returns the lock is free; and a standing check that follows on the same thread takes the lock at once and
/// exits as it does with no check ahead of it. The two ways that publish nothing rename no report.
#[test]
fn each_way_out_of_a_check_publishes_under_the_ledger_s_lock_and_lets_it_go_behind_the_publication()
{
    let given = Given::default();
    let plain = |exercise: &Exercise, ordinal: u64| {
        let dir = exercise.base.state.as_path();
        way(dir, ordinal, || (), || check(exercise))
    };
    // Behind a start with no interruption: the pass-through, and a standing exit above 0 behind the owner's end.
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (filled, passed), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            let filled = fill(exercise, &given);
            (filled, (plain(exercise, 1), standing_exit(exercise)))
        });
    assert_eq!(
        (first.open, &first.stopped, filled),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "{first:?}"
    );
    cycle.ended(1);
    let ended = (plain(exercise, 1), standing_exit(exercise));
    // Behind a kill: the four ways that publish a report of the crash's judgment, and the way that cannot tell
    // the judged start.
    let killed = Cycle::new();
    let (exercise, acts) = (&killed.exercise, &killed.acts);
    let (base, dir) = (killed.base(), killed.dir());
    let (reuse, later_start) = (record_name("reuse", 2), record_name("start", 3));
    let [judged, kept, withheld, voided, unknown] = behind_a_kill(&killed, || {
        let judged = (plain(exercise, 2), standing_exit(exercise));
        state::publish(dir, &reuse, b"{}\n").unwrap();
        let reading = || check_reading((exercise, acts), Standing::Other, || ());
        let kept = way(dir, 2, || (), reading);
        std::fs::remove_file(dir.join(&reuse)).unwrap();
        let kept = (kept, standing_exit(exercise));
        let counted = line(&reuse_record(1, 1));
        state::publish(dir, &reuse, counted.as_bytes()).unwrap();
        let withheld = plain(exercise, 2);
        std::fs::remove_file(dir.join(&reuse)).unwrap();
        let withheld = (withheld, standing_exit(exercise));
        let behind = || {
            check_behind(exercise, || {
                let start = start_record(base, 3, FIRST_BOOT, (1_000_000, None, None), true);
                state::publish(dir, &later_start, start.as_bytes()).unwrap();
            })
        };
        let voided = way(dir, 2, || (), behind);
        std::fs::remove_file(dir.join(&later_start)).unwrap();
        let voided = (voided, standing_exit(exercise));
        let session = second_session(dir);
        let planted = RefCell::new(Vec::new());
        let behind = || {
            check_behind(exercise, || {
                *planted.borrow_mut() = later(exercise, (3, session), false);
            })
        };
        let unknown = way(dir, 2, || (), behind);
        for name in planted.borrow().iter() {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        let unknown = (unknown, standing_exit(exercise));
        [judged, kept, withheld, voided, unknown]
    });
    // Each way with the exit of its check, whether it publishes a report, and the exit of the standing check
    // that follows it.
    let ways = [
        ("a standing exit above 0", ended, (1, false, 1)),
        ("the pass-through", passed, (0, true, 0)),
        ("a cycle the crash's rules judge", judged, (0, true, 0)),
        (
            "a standing failure kept ahead of a refusal",
            kept,
            (0, true, 0),
        ),
        ("a cycle the crash's rules withhold", withheld, (1, true, 0)),
        (
            "a cycle refused ahead of the crash's rules",
            voided,
            (1, true, 0),
        ),
        ("a judged start that is unknown", unknown, (1, false, 0)),
    ];
    for (which, (way, followed), (exit, publishes, standing)) in ways {
        assert_eq!(way.exit, exit, "{which}: {way:?}");
        let renamed = if publishes { vec![true] } else { Vec::new() };
        assert_eq!(
            way.locked, renamed,
            "{which}: the ledger's lock is held as the rename that installs the report begins: {way:?}"
        );
        let whole = if publishes {
            vec![way.left.clone()]
        } else {
            Vec::new()
        };
        assert_eq!(
            (&way.visible, publishes && way.left.is_none()),
            (&whole, false),
            "{which}: the entry holds the whole report from the instant it becomes visible: {way:?}"
        );
        assert!(
            way.free,
            "{which}: the ledger's lock is free as the command returns"
        );
        assert_eq!(
            followed, standing,
            "{which}: a standing check that follows on the same thread takes the ledger's lock at once"
        );
    }
}

/// The crash's rules judge the ledger that the standing check read under the ledger's lock, with the row of
/// each refill that its owner acknowledged, and read the ledger's file no second time. In the first cycle the
/// standing check stands behind a cold open, meets a miss of a filled key and refills it, which appends a row;
/// in the second it stands behind a warm open and sends no refill. In each the ledger that the rules are
/// handed is, row for row, the ledger that the file holds behind the command.
#[test]
fn the_crash_s_rules_judge_the_ledger_the_standing_check_read_with_the_row_of_each_refill_it_acknowledged()
 {
    let given = Given::default();
    // The rows of the file ahead of a check that misses the first filled key, the ledger its rules are handed,
    // its exit, and the rows of the file behind it.
    let judging = |exercise: &Exercise, ordinal: u64| {
        let rows = || {
            let held = Book::open(&exercise.base.state, &exercise.header()).unwrap();
            held.expect("the cycle's ledger").0
        };
        let before = rows();
        let (key, _) = filled(&before)[0];
        let judged = Rc::new(RefCell::new(None));
        let noted = Rc::clone(&judged);
        JUDGED.set(Some(Box::new(move |ledger: &Ledger| {
            *noted.borrow_mut() = Some(ledger.clone());
        })));
        let (exit, ..) = check_with(exercise, Some(key), ordinal);
        (before, judged.take(), exit, rows())
    };
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (filled, cold), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
        (fill(exercise, &given), judging(exercise, 1))
    });
    assert_eq!(
        (first.open, &first.stopped, filled),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "{first:?}"
    );
    let (before, judged, exit, after) = cold;
    assert_eq!(exit, 0, "premise: the standing check behind the cold open");
    assert!(
        after.lines.len() > before.lines.len() && after.lines.starts_with(&before.lines),
        "premise: the standing check appended the row of a refill: {after:?}"
    );
    assert_eq!(
        judged,
        Some(after),
        "the rules judge the standing check's read with the rows of its own refills"
    );
    let killed = Cycle::new();
    let exercise = &killed.exercise;
    let (before, judged, exit, after) = behind_a_kill(&killed, || judging(exercise, 2));
    assert_eq!(
        (exit, &after),
        (0, &before),
        "premise: the standing check behind the warm open sends no refill"
    );
    assert_eq!(
        judged,
        Some(after),
        "the rules judge the standing check's read where it refilled no key"
    );
}

/// `check_behind_a_written_start` runs `check` in the second tenure of `cycle`, whose standing check passes, and
/// between the standing check and the judgment it writes, under the name of the record of start 2, what `record`
/// makes of the record that stood there ahead of the command. It returns what `check` returned beside the entry
/// under the report's name of start 2 behind the command, `None` for no entry, and puts the first record back.
fn check_behind_a_written_start(
    cycle: &Cycle,
    record: impl FnOnce(&Exercise, &str) -> String + Send,
) -> ((i32, String), Option<String>) {
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    behind_a_kill(cycle, || {
        assert_eq!(
            standing_exit(exercise),
            0,
            "premise: the standing check of start 2 passes"
        );
        let name = record_name("start", 2);
        let sampled = state::read(dir, &name).unwrap();
        let sampled = sampled.expect("the record of start 2");
        let checked = check_behind(exercise, || {
            let written = record(exercise, &sampled);
            state::publish(dir, &name, written.as_bytes()).unwrap();
        });
        let published = standing_under(dir, 2);
        state::publish(dir, &name, sampled.as_bytes()).unwrap();
        (checked, published)
    })
}

/// The judged start is held to the record that named the last start ahead of the standing check, by that
/// record's digest. A record of the same bytes that is written again under the name behind the standing check
/// has the sampled digest: the start is the sampled one, and the check publishes its report under it.
#[test]
fn a_check_whose_last_start_s_record_keeps_its_bytes_behind_the_standing_check_publishes_its_report_under_that_start()
 {
    let cycle = Cycle::new();
    let again = |_: &Exercise, sampled: &str| sampled.to_owned();
    let ((exit, out), published) = check_behind_a_written_start(&cycle, again);
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    assert_eq!(
        (exit, result["ok"].as_bool()),
        (0, Some(true)),
        "the record under the last start's name holds the sampled bytes: {out}"
    );
    let published = published.expect("the report under the name of start 2");
    let report: Value = serde_json::from_str(published.trim_end()).unwrap();
    assert_eq!(
        (&report["ordinal"], result_of(&report)),
        (&json!(2), &result),
        "the report of start 2 holds the printed result: {report}"
    );
}

/// A record that another launch wrote under the last start's ordinal behind the sample names another start than
/// the one the standing check judged: the ordinal is unchanged and no later start began, and the judged start
/// is unknown. The check exits 1 with no `RESULT` and publishes nothing, so the report of the start that was
/// judged is not installed under the start that took its ordinal.
#[test]
fn a_check_whose_last_start_s_record_is_another_launch_s_behind_the_standing_check_publishes_nothing_and_exits_1()
 {
    let cycle = Cycle::new();
    // The same ordinal on the same boot, launched at another reading of the clock.
    let relaunched = |exercise: &Exercise, sampled: &str| {
        let other = start_record(&exercise.base, 2, FIRST_BOOT, (2_000_000, None, None), true);
        assert_ne!(other, sampled, "premise: the record of another launch");
        other
    };
    let ((exit, out), published) = check_behind_a_written_start(&cycle, relaunched);
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "another launch's record stands under the sampled ordinal: the judged start is unknown"
    );
    assert_eq!(
        published, None,
        "no report is published under the start that took the ordinal"
    );
}

/// `check_behind_a_later_start_and_a_written_start` runs `check` in the second tenure of `cycle`, whose standing
/// check passes with no report under the name of start 2. Between the standing check and the judgment it
/// writes, under the name of the record of start 2, what `record` makes of the record that stood there ahead of
/// the command, and plants a start 3 whose open names another session than the open of start 2. It returns what
/// `check` returned beside the entries under the report's names of start 2 and of start 3 behind the command,
/// `None` for no entry, removes the records of start 3 and puts the first record back.
fn check_behind_a_later_start_and_a_written_start(
    cycle: &Cycle,
    record: impl FnOnce(&Exercise, &str) -> String + Send,
) -> ((i32, String), [Option<String>; 2]) {
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    behind_a_kill(cycle, || {
        assert_eq!(
            (standing_exit(exercise), standing_under(dir, 2)),
            (0, None),
            "premise: the standing check of start 2 passes, and no report stands under that start's name"
        );
        let session = second_session(dir);
        let name = record_name("start", 2);
        let sampled = state::read(dir, &name).unwrap();
        let sampled = sampled.expect("the record of start 2");
        let planted = RefCell::new(None);
        let checked = check_behind(exercise, || {
            let written = record(exercise, &sampled);
            state::publish(dir, &name, written.as_bytes()).unwrap();
            *planted.borrow_mut() = Some(later(exercise, (3, session + 2), false));
        });
        let published = [2, 3].map(|ordinal| standing_under(dir, ordinal));
        let planted = planted.into_inner();
        for left in planted.expect("the standing check connected") {
            std::fs::remove_file(dir.join(left)).unwrap();
        }
        state::publish(dir, &name, sampled.as_bytes()).unwrap();
        (checked, published)
    })
}

/// Behind a later start whose open names another session, the one open that names the session of the check's
/// reply is the open of the start that was sampled ahead of the standing check. Another launch's record under
/// that start's name behind the sample names another start than the one the standing check judged, as it does
/// behind no later start: the judged start is unknown. The check exits 1 with no `RESULT` and publishes
/// nothing, so no void of the judged start's report is installed under the start that took its ordinal.
#[test]
fn a_check_whose_sampled_start_s_record_is_another_launch_s_behind_the_standing_check_and_a_later_start_publishes_nothing_and_exits_1()
 {
    let cycle = Cycle::new();
    // The same ordinal on the same boot, launched at another reading of the clock.
    let relaunched = |exercise: &Exercise, sampled: &str| {
        let other = start_record(&exercise.base, 2, FIRST_BOOT, (2_000_000, None, None), true);
        assert_ne!(other, sampled, "premise: the record of another launch");
        other
    };
    let ((exit, out), published) =
        check_behind_a_later_start_and_a_written_start(&cycle, relaunched);
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "another launch's record stands under the sampled ordinal behind a later start: the judged start is \
         unknown"
    );
    assert_eq!(
        published,
        [None, None],
        "no report is published under the start that took the ordinal, and none under the later start"
    );
}

/// The same history with the record of the sampled start written again with the bytes it was sampled with: the
/// record has the sampled digest, so the check names the sampled start, and the comparison refuses no record
/// that kept its bytes. The later start is another start than the one the standing check judged, so the check
/// exits 1 with no `RESULT` and publishes the void of the judged start's report under that start's name, and
/// nothing under the later start's.
#[test]
fn a_check_whose_sampled_start_s_record_keeps_its_bytes_behind_the_standing_check_and_a_later_start_voids_that_start_s_report_and_exits_1()
 {
    let cycle = Cycle::new();
    let again = |_: &Exercise, sampled: &str| sampled.to_owned();
    let ((exit, out), [second, third]) =
        check_behind_a_later_start_and_a_written_start(&cycle, again);
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "a later start is another start than the one the standing check judged"
    );
    let void = second.expect("the void under the name of start 2");
    let void: Value = serde_json::from_str(void.trim_end()).unwrap();
    let why = void["no_result"].as_str().unwrap_or("");
    assert_eq!(
        (&void["ordinal"], result_of(&void)),
        (&json!(2), &Value::Null),
        "the record under the sampled start's name holds the sampled bytes, and the check names that start: \
         {void}"
    );
    assert!(
        why.contains("start 3 is another start than start 2"),
        "the void names the later start as the reason: {why}"
    );
    assert_eq!(
        third, None,
        "the void writes no report under the later start"
    );
}

#[test]
fn a_standing_failure_of_rule_1_or_rule_2_stands_ahead_of_each_refusal_of_the_judgment_and_a_verdict_that_holds_is_no_result()
 {
    let cycle = Cycle::new();
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let (base, dir) = (cycle.base(), cycle.dir());
    let (instant, reuse) = (record_name("instant", 1), record_name("reuse", 2));
    let report = || {
        let text = state::read(dir, &record_name("check", 2)).unwrap();
        serde_json::from_str::<Value>(text.expect("the check report").trim_end()).unwrap()
    };
    let ledger = dir.join(super::super::cell::ledger::LEDGER);
    let aside = {
        let mut name = dir.as_os_str().to_owned();
        name.push(".ledger");
        PathBuf::from(name)
    };
    let (refusals, both, unopened, unadmitted) = behind_a_kill(&cycle, || {
        let answer = Record::read(dir, base, 1).unwrap();
        let answer = answer.expect("the answer to the fill's ask");
        let stated = |record: &Record| {
            state::publish(dir, &instant, line(record).as_bytes()).unwrap();
        };
        // Each standing verdict in turn behind one refusal: `plant` makes the refusal ahead of the check or
        // `behind` makes it between the standing check and the judgment, and `restore` takes it away.
        let judge = |plant: &dyn Fn(), behind: &dyn Fn(), restore: &dyn Fn()| {
            [Standing::Other, Standing::Covered, Standing::Holds].map(|standing| {
                plant();
                let checked = check_reading((exercise, acts), standing, behind);
                let judged = (standing, checked, report());
                restore();
                judged
            })
        };
        let (none, answered) = (|| (), || stated(&answer));
        let mut over = answer.clone();
        over.owed = over.acked + 1;
        let mut foreign = answer.clone();
        foreign.session += 2;
        // A suffix hold's record, which only an owner that was armed writes; start 1 was given no instant.
        let mut hold = answer.clone();
        hold.instant = Instant::SuffixWrite.word().to_owned();
        (hold.ask, hold.in_flight, hold.reuse) = (None, None, None);
        hold.ranges.clear();
        hold.outstanding.metadata_commands = 1;
        let head = hold.journal.head.max(1);
        (hold.journal.persisted, hold.journal.head) = (head - 1, head);
        let unformed = || state::publish(dir, &reuse, b"{}\n").unwrap();
        let formed = || std::fs::remove_file(dir.join(&reuse)).unwrap();
        let given = Given {
            instant: Some(Instant::PayloadWrite),
            ..Given::default()
        };
        let (end, armed) = (record_name("end", 1), record_name("armed", 2));
        let clean = || {
            let ended = end_record(base, 1, Ended::Clean);
            state::publish(dir, &end, ended.as_bytes()).unwrap();
            Armed::lodged(dir, base, 2, &given).unwrap();
        };
        let killed = || {
            for name in [&end, &armed] {
                std::fs::remove_file(dir.join(name)).unwrap();
            }
        };
        let refusals = [
            (
                "counts more owed acts than acknowledged ones",
                judge(&|| stated(&over), &none, &answered),
            ),
            (
                "names another session than the open of its start",
                judge(&|| stated(&foreign), &none, &answered),
            ),
            (
                "states a hold, and start 1 holds no armed record",
                judge(&|| stated(&hold), &none, &answered),
            ),
            ("cell-reuse.2", judge(&unformed, &none, &formed)),
            (
                "the cycle holds no ledger",
                judge(
                    &none,
                    &|| std::fs::rename(&ledger, &aside).unwrap(),
                    &|| std::fs::rename(&aside, &ledger).unwrap(),
                ),
            ),
            (
                "stands behind no interrupted start",
                judge(&clean, &none, &killed),
            ),
        ];
        // A reuse that meets other bytes, and behind its record a standing failure of rule 2.
        let key = {
            let held = Book::open(dir, &exercise.header()).unwrap();
            filled(&held.expect("the cycle's ledger").0)[0].0
        };
        let changing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(Changing {
                call,
                miss: None,
                other: Some(key),
                sent: None,
            })
        };
        let reused = reusing(exercise, own_euid(), changing, &mut clock_us);
        let checked = check_reading((exercise, acts), Standing::Covered, none);
        let both = (reused, checked, report());
        // Behind that record, each standing verdict over a ledger that leaves its name behind the standing
        // check, and one that holds over a record of start 1 that is refused, which admits no reuse record.
        let unopened = [Standing::Holds, Standing::Covered].map(|standing| {
            let moved = || std::fs::rename(&ledger, &aside).unwrap();
            let checked = check_reading((exercise, acts), standing, moved);
            let judged = (checked, report());
            std::fs::rename(&aside, &ledger).unwrap();
            judged
        });
        stated(&over);
        let unadmitted = check_reading((exercise, acts), Standing::Holds, none);
        (refusals, both, unopened, (unadmitted, report()))
    });
    for (why, rows) in refusals {
        for (standing, (exit, out), report) in rows {
            let Some(code) = standing.code() else {
                assert_eq!(
                    (
                        exit,
                        out.as_str(),
                        result_of(&report),
                        report.get("refused")
                    ),
                    (1, "", &Value::Null, None),
                    "{why}: behind a standing verdict that holds the refusal is no result: {report}"
                );
                let told = report["no_result"].as_str().unwrap_or_default();
                assert!(told.contains(why), "{why}: the void names it: {report}");
                continue;
            };
            let result = tagged(&out, "RESULT").unwrap_or(Value::Null);
            assert_eq!(
                (exit, result["ok"].as_bool(), result["reason_code"].as_str()),
                (0, Some(false), Some(code)),
                "{why}: a standing {code} of the judged start stands ahead of the refusal: {out}"
            );
            assert!(out.contains("\nCLOCK "), "{why}: {out}");
            assert_eq!(
                (result_of(&report), &report["no_result"]),
                (&result, &Value::Null),
                "{why}: the report keeps the standing {code} as its result: {report}"
            );
            let refused = report["refused"].as_str().unwrap_or_default();
            assert!(
                refused.contains(why),
                "{why}: the report states the refusal beside the result: {report}"
            );
        }
    }
    let (reused, (exit, out), report) = both;
    let result = tagged(&out, "RESULT").unwrap_or(Value::Null);
    assert_eq!(
        (reused, exit, result["reason_code"].as_str()),
        (0, 0, Some("check:1")),
        "beside a hit with other bytes in the reuse record a standing check:2 reads check:1: {out}"
    );
    assert_eq!(
        (
            result_of(&report),
            &report["no_result"],
            report.get("refused")
        ),
        (&result, &Value::Null, None),
        "{report}"
    );
    for ((exit, out), report) in unopened {
        let result = tagged(&out, "RESULT").unwrap_or(Value::Null);
        assert_eq!(
            (exit, result["ok"].as_bool(), result["reason_code"].as_str()),
            (0, Some(false), Some("check:1")),
            "a hit with other bytes in the reuse record stands ahead of a ledger that cannot be reopened, \
             whatever the standing verdict reads: {out}"
        );
        assert!(out.contains("\nCLOCK "), "{out}");
        assert_eq!(
            (result_of(&report), &report["no_result"]),
            (&result, &Value::Null),
            "the report keeps check:1 as its result: {report}"
        );
        let refused = report["refused"].as_str().unwrap_or_default();
        assert!(
            refused.contains("the cycle holds no ledger"),
            "the report states the refusal beside the result: {report}"
        );
    }
    let ((exit, out), report) = unadmitted;
    assert_eq!(
        (
            exit,
            out.as_str(),
            result_of(&report),
            report.get("refused")
        ),
        (1, "", &Value::Null, None),
        "a reuse record behind a start whose record is refused is not admitted and names no hit: {report}"
    );
}

#[test]
fn a_hold_s_record_of_a_start_with_no_armed_record_refuses_the_reuse_and_the_check_and_is_read_beside_one()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let name = record_name("instant", 1);
    let (unarmed, armed) = behind_a_kill(&cycle, || {
        // The record of start 1 as a suffix hold writes it. Start 1 was given no instant and holds no armed
        // record, and an owner that was armed with no held instant holds at none.
        let answer = Record::read(dir, base, 1).unwrap();
        let mut hold = answer.expect("the answer to the fill's ask");
        hold.instant = Instant::SuffixWrite.word().to_owned();
        (hold.ask, hold.in_flight, hold.reuse) = (None, None, None);
        hold.ranges.clear();
        hold.outstanding.metadata_commands = 1;
        let head = hold.journal.head.max(1);
        (hold.journal.persisted, hold.journal.head) = (head - 1, head);
        state::publish(dir, &name, line(&hold).as_bytes()).unwrap();
        let reuse = || {
            let made = Cell::new(false);
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                made.set(true);
                commands::remote(exercise, acts, opening)
            };
            let exit = reusing(exercise, own_euid(), connect, &mut clock_us);
            let record = state::read(dir, &record_name("reuse", 2)).unwrap();
            (exit, made.get(), record.is_some())
        };
        let report = || {
            let text = state::read(dir, &record_name("check", 2)).unwrap();
            serde_json::from_str::<Value>(text.expect("the check report").trim_end()).unwrap()
        };
        let unarmed = (reuse(), check(exercise), report());
        let given = Given {
            instant: Some(Instant::SuffixWrite),
            ..Given::default()
        };
        Armed::lodged(dir, base, 1, &given).unwrap();
        (unarmed, (reuse(), check(exercise), report()))
    });
    let (reused, (exit, out), report) = unarmed;
    assert_eq!(
        reused,
        (2, false, false),
        "a hold's record of a start with no armed record: the reuse connects to no owner and leaves no record"
    );
    assert_eq!(
        (exit, out.as_str(), result_of(&report)),
        (1, "", &Value::Null),
        "the check behind that record prints no RESULT: {report}"
    );
    let why = report["no_result"].as_str().unwrap_or_default();
    assert!(
        why.contains("cell-instant.1 states a hold, and start 1 holds no armed record"),
        "{report}"
    );
    let (reused, (exit, out), report) = armed;
    assert_eq!(
        reused,
        (0, true, true),
        "the same record beside the armed record of its start is read: the reuse tries each key"
    );
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    assert_eq!(
        (exit, result_of(&report), &report["instant"]),
        (0, &result, &json!("suffix-write-outstanding")),
        "and the check judges the cycle at that instant: {report}"
    );
}

/// `behind_two_kills` runs the first tenure of `cycle` to the end of a fill with no instant and kills it, kills
/// the second tenure with no command sent, and runs `commands` in the third, which stands behind two
/// interruptions. It returns what `commands` returned.
fn behind_two_kills<T: Send>(cycle: &Cycle, commands: impl FnOnce() -> T + Send) -> T {
    let given = Given::default();
    let exercise = &cycle.exercise;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, filled, _) = tenure(cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let filled = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        filled
    });
    assert_eq!(filled, (0, String::new()), "the fill of start 1");
    let second = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &second);
    let (second, (), _) = tenure(cycle, (&mut rig, &mut doubled), (2, &given), |kill| {
        kill.store(true, Ordering::Release);
    });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let third = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &third);
    let (third, done, _) = tenure(cycle, (&mut rig, &mut doubled), (3, &given), |_| commands());
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    done
}

/// The record `answer` as a payload hold writes it: no ask's number, no act in flight, no range, no reuse and
/// one payload write outstanding.
fn payload_hold(mut answer: Record) -> Record {
    answer.instant = Instant::PayloadWrite.word().to_owned();
    (answer.ask, answer.in_flight, answer.reuse) = (None, None, None);
    answer.ranges.clear();
    answer.outstanding.payload_writes = 1;
    answer
}

/// `arm` publishes the armed record of start `ordinal` as a start that was given `instant` writes it, over one
/// that stands.
fn arm(dir: &Path, base: &Base, ordinal: u64, instant: Instant) {
    let given = Given {
        instant: Some(instant),
        ..Given::default()
    };
    let armed = Armed::of((base, ordinal), &given).expect("the armed record of an instant");
    let name = record_name("armed", ordinal);
    state::publish(dir, &name, line(&armed).as_bytes()).unwrap();
}

#[test]
fn a_hold_of_an_older_interruption_beside_the_armed_record_of_another_word_refuses_the_check() {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let (other, same) = behind_two_kills(&cycle, || {
        // Start 1 is the older interruption. Its record reads as a payload hold writes it, with the count of
        // acknowledged acts that its answer to the fill's ask stated, which numbers its session's rows.
        let answer = Record::read(dir, base, 1).unwrap();
        let hold = payload_hold(answer.expect("the answer to the fill's ask"));
        state::publish(dir, &record_name("instant", 1), line(&hold).as_bytes()).unwrap();
        let judged = || {
            let checked = check(exercise);
            let text = state::read(dir, &record_name("check", 3)).unwrap();
            let report = serde_json::from_str::<Value>(text.expect("the check report").trim_end());
            (checked, report.unwrap())
        };
        arm(dir, base, 1, Instant::SuffixWrite);
        let other = judged();
        arm(dir, base, 1, Instant::PayloadWrite);
        (other, judged())
    });
    let ((exit, out), report) = other;
    assert_eq!(
        (exit, out.as_str(), result_of(&report)),
        (1, "", &Value::Null),
        "a payload hold beside the armed record of the suffix word, in the older interruption: {report}"
    );
    let why = report["no_result"].as_str().unwrap_or_default();
    let refusal = "cell-instant.1 states a hold at payload-write-outstanding, and start 1 was armed with \
                   suffix-write-outstanding";
    assert!(why.contains(refusal), "{report}");
    let ((exit, out), report) = same;
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    assert_eq!(
        (exit, result_of(&report), &report["interruptions"]),
        (0, &result, &json!(2)),
        "the same hold beside the armed record of its own word is read with both interruptions: {report}"
    );
}

#[test]
fn an_answer_that_names_a_range_refuses_the_reuse_and_the_check_unless_its_start_was_armed_with_a_held_instant()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let (unarmed, streaming, idle, early, held) = behind_a_kill(&cycle, || {
        // The answer that start 1 gave the fill's ask, with one range. The watch takes the ranges of a fill in
        // flight only while a held instant is armed, and start 1 was given no instant.
        let answer = Record::read(dir, base, 1).unwrap();
        let mut ranged = answer.expect("the answer to the fill's ask");
        ranged.ranges = vec![[4096, 8192]];
        state::publish(dir, &record_name("instant", 1), line(&ranged).as_bytes()).unwrap();
        let read = || {
            let (last, opening) = last_open(exercise, WORKLOAD).unwrap();
            let ranges = |start: &Interrupted| start.record.as_ref().map(|own| own.ranges.len());
            let all = Interrupted::all(dir, base, (last, &opening));
            all.map(|all| {
                all.iter()
                    .map(|start| (start.ordinal, ranges(start), start.ranges()))
                    .collect::<Vec<_>>()
            })
        };
        let reuse = || {
            let made = Cell::new(false);
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                made.set(true);
                commands::remote(exercise, acts, opening)
            };
            let exit = reusing(exercise, own_euid(), connect, &mut clock_us);
            let record = state::read(dir, &record_name("reuse", 2)).unwrap();
            (exit, made.get(), record.is_some())
        };
        let report = || {
            let text = state::read(dir, &record_name("check", 2)).unwrap();
            serde_json::from_str::<Value>(text.expect("the check report").trim_end()).unwrap()
        };
        let unarmed = read();
        arm(dir, base, 1, Instant::Streaming);
        let streaming = (reuse(), check(exercise), report(), read());
        arm(dir, base, 1, Instant::PayloadWrite);
        // Beside the armed record of a held instant the answer still states no fill in flight, and a watch takes
        // the ranges of a fill in flight alone.
        let idle = read();
        // The same answer with a fill in flight, behind fewer acknowledged acts than half of the keys: a watch
        // is armed behind that half, so no armed watch wrote it.
        let (acked, owed) = (ranged.acked, ranged.owed);
        ranged.in_flight = Some(super::instants::Flight {
            op: Op::Fill.word().to_owned(),
            key: 0,
            version: 1,
        });
        (ranged.acked, ranged.owed) = (KEYS / 2 - 1, owed.min(KEYS / 2 - 1));
        state::publish(dir, &record_name("instant", 1), line(&ranged).as_bytes()).unwrap();
        let early = (reuse(), check(exercise), report());
        // The answer as an armed watch could write it: the range of a fill in flight, behind the count of
        // acknowledged acts that the fill's ask was answered at.
        (ranged.acked, ranged.owed) = (acked, owed);
        state::publish(dir, &record_name("instant", 1), line(&ranged).as_bytes()).unwrap();
        (unarmed, streaming, idle, early, read())
    });
    let refusal =
        "cell-instant.1 names a range, and start 1 holds no armed record of a held instant";
    let (reused, (exit, out), report, read) = streaming;
    assert_eq!(
        reused,
        (2, false, false),
        "an answer with one range of a start armed with streaming: the reuse connects to no owner and leaves \
         no record"
    );
    assert_eq!(
        (exit, out.as_str(), result_of(&report)),
        (1, "", &Value::Null),
        "the check behind that record prints no RESULT: {report}"
    );
    let why = report["no_result"].as_str().unwrap_or_default();
    assert!(why.contains(refusal), "{report}");
    for (arm, read) in [("streaming", read), ("no instant", unarmed)] {
        let refused = read.expect_err("a range with no armed record of a held instant");
        assert!(refused.contains(refusal), "{arm}: {refused}");
    }
    let refused =
        idle.expect_err("a range beside the armed record of a held instant and no fill in flight");
    let refusal = "cell-instant.1 names a range and states no fill in flight";
    assert!(refused.contains(refusal), "{refused}");
    let (reused, (exit, out), report) = early;
    assert_eq!(
        reused,
        (2, false, false),
        "an answer with one range behind fewer acknowledged acts than half of the keys: the reuse connects to \
         no owner and leaves no record"
    );
    assert_eq!(
        (exit, out.as_str(), result_of(&report)),
        (1, "", &Value::Null),
        "the check behind that record prints no RESULT: {report}"
    );
    let why = report["no_result"].as_str().unwrap_or_default();
    let refusal = format!(
        "cell-instant.1 states a hold or names a range behind {} acknowledged acts, and a watch over {KEYS} \
         keys is armed behind {}",
        KEYS / 2 - 1,
        KEYS / 2
    );
    assert!(why.contains(&refusal), "{report}");
    assert_eq!(
        held,
        Ok(vec![(1, Some(1), 0)]),
        "the answer that an armed watch could write, with a fill in flight behind half of the keys or more, is \
         read with its range, which counts as none: the recovery's owner adopts the ranges of a hold alone"
    );
}

#[test]
fn a_hold_in_the_record_of_a_start_that_stands_behind_an_earlier_start_refuses_the_reuse_and_the_check()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let (reused, (exit, out), report) = behind_two_kills(&cycle, || {
        // Start 2 stands behind start 1, so its tenure armed no hold. Its records read as those of a start that
        // was given the payload word and held there: the armed record of that word, and a payload hold under
        // its own session that counts no acknowledged act, as its session has no row.
        arm(dir, base, 2, Instant::PayloadWrite);
        let answer = Record::read(dir, base, 1).unwrap();
        let hold = payload_hold(answer.expect("the answer to the fill's ask"));
        let mut hold = serde_json::to_value(&hold).unwrap();
        (hold["ordinal"], hold["session"]) = (2.into(), second_session(dir).into());
        (hold["acked"], hold["owed"]) = (0.into(), 0.into());
        let hold: Record = serde_json::from_value(hold).unwrap();
        let name = record_name("instant", 2);
        state::publish(dir, &name, line(&hold).as_bytes()).unwrap();
        let made = Cell::new(false);
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            made.set(true);
            commands::remote(exercise, acts, opening)
        };
        let exit = reusing(exercise, own_euid(), connect, &mut clock_us);
        let record = state::read(dir, &record_name("reuse", 3)).unwrap();
        let checked = check(exercise);
        let text = state::read(dir, &record_name("check", 3)).unwrap();
        let report = serde_json::from_str::<Value>(text.expect("the check report").trim_end());
        (
            (exit, made.get(), record.is_some()),
            checked,
            report.unwrap(),
        )
    });
    assert_eq!(
        reused,
        (2, false, false),
        "a hold of a start behind an earlier start: the reuse connects to no owner and leaves no record"
    );
    assert_eq!(
        (exit, out.as_str(), result_of(&report)),
        (1, "", &Value::Null),
        "the check behind that record prints no RESULT: {report}"
    );
    let why = report["no_result"].as_str().unwrap_or_default();
    let refusal = "cell-instant.2 states a hold, and start 2 stands behind start 1, where a tenure arms no hold";
    assert!(why.contains(refusal), "{report}");
}

#[test]
fn an_answer_that_names_a_range_in_the_record_of_a_start_behind_an_earlier_start_refuses_the_reuse()
{
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let reused = behind_two_kills(&cycle, || {
        // Start 2 stands behind start 1, so its watch was never armed and took no range. Its records read as
        // those of a start that was given the payload word and whose armed watch answered an ask: the armed
        // record of that word, and an answer under its own session that names the range of a fill in flight
        // behind the count of acknowledged acts of start 1's answer, which is no less than half of the keys.
        arm(dir, base, 2, Instant::PayloadWrite);
        let answer = Record::read(dir, base, 1).unwrap();
        let answer = answer.expect("the answer to the fill's ask");
        assert!(answer.acked >= KEYS / 2, "{answer:?}");
        let mut answer = serde_json::to_value(&answer).unwrap();
        (answer["ordinal"], answer["session"]) = (2.into(), second_session(dir).into());
        answer["ranges"] = json!([[4096, 8192]]);
        answer["in_flight"] = json!({"op": Op::Fill.word(), "key": 0, "version": 1});
        let answer: Record = serde_json::from_value(answer).unwrap();
        let name = record_name("instant", 2);
        state::publish(dir, &name, line(&answer).as_bytes()).unwrap();
        let made = Cell::new(false);
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            made.set(true);
            commands::remote(exercise, acts, opening)
        };
        let exit = reusing(exercise, own_euid(), connect, &mut clock_us);
        let record = state::read(dir, &record_name("reuse", 3)).unwrap();
        (exit, made.get(), record.is_some())
    });
    assert_eq!(
        reused,
        (2, false, false),
        "an answer with a range of a start behind an earlier start, where a tenure arms no hold and its watch \
         takes no range: the reuse connects to no owner and leaves no record"
    );
}

#[test]
fn an_open_record_that_leaves_its_name_behind_the_listing_refuses_the_list_of_interruptions_and_the_check()
 {
    use super::instants::LISTED;
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, filled, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let filled = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        filled
    });
    assert_eq!(filled, (0, String::new()), "the fill of start 1");
    // Start 2 is killed too, so start 3 stands behind two interruptions: the list reads the open of start 2.
    let second = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &second);
    let (second, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |kill| {
        kill.store(true, Ordering::Release);
    });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let third = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &third);
    let name = record_name("open", 2);
    let (third, read, _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
        let listed = || {
            let (last, opening) = last_open(exercise, &exercise.snapshot().unwrap()).unwrap();
            let all = Interrupted::all(dir, base, (last, &opening));
            all.map(|all| all.iter().map(|start| start.ordinal).collect::<Vec<u64>>())
        };
        let whole = listed();
        let kept = std::fs::read(dir.join(&name)).unwrap();
        // The open record of start 2 leaves its name between the listing of the interruptions and its read.
        let leaving = || {
            let (gone, left) = (dir.join(&name), Rc::new(Cell::new(0)));
            let counted = Rc::clone(&left);
            let hook = move |reader: &str| {
                if reader == "interruptions" {
                    counted.set(counted.get() + 1);
                    std::fs::remove_file(&gone).unwrap();
                }
            };
            LISTED.with(|listed| *listed.borrow_mut() = Some(Box::new(hook)));
            left
        };
        let stands = |left: Rc<Cell<u32>>| {
            LISTED.with(|listed| listed.borrow_mut().take());
            state::publish(dir, &name, &kept).unwrap();
            left.get()
        };
        let left = leaving();
        let partial = (listed(), stands(left));
        let left = leaving();
        let checked = (check(exercise), stands(left));
        let report = state::read(dir, &record_name("check", 3)).unwrap();
        let report: Value = serde_json::from_str(report.unwrap().trim_end()).unwrap();
        // The same record standing as a refused open: the list passes it over.
        let mut open: Value = serde_json::from_slice(&kept).unwrap();
        (open["open"], open["reason_code"]) = ("refused".into(), "custody".into());
        (open["generation"], open["session"]) = (Value::Null, Value::Null);
        state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
        let refused = listed();
        state::publish(dir, &name, &kept).unwrap();
        (whole, partial, checked, report, refused)
    });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    let (whole, (partial, ran), ((exit, out), judged), report, refused) = read;
    assert_eq!(
        whole,
        Ok(vec![1, 2]),
        "both interrupted starts, oldest first"
    );
    assert_eq!(ran, 1, "the hook runs once in a list, behind its listing");
    let refusal =
        partial.expect_err("an open record that the listing named and the read does not find");
    assert!(
        refusal.contains("cell-open.2 left its name behind the listing"),
        "a list that lacks the interruption behind that open is no list of the cycle's: {refusal}"
    );
    assert_eq!(
        (exit, out.as_str(), judged, result_of(&report)),
        (1, "", 1, &Value::Null),
        "the check behind such a list prints no RESULT: {report}"
    );
    let why = report["no_result"].as_str().unwrap_or_default();
    assert!(why.contains("cell-open.2 left its name"), "{report}");
    assert_eq!(
        refused,
        Ok(vec![1]),
        "an open record that stands and reads refused is passed over, as before"
    );
}

/// `unreserved` takes away what the `reuse` of start `start` left, its reservation and its reuse record where
/// one stands, as a case does that runs one more first attempt behind that start: a start takes one `reuse`,
/// and a reservation or a reuse record that stands ends the next one at its head.
pub(super) fn unreserved(dir: &Path, start: u64) {
    std::fs::remove_file(dir.join(record_name("reuse-attempt", start))).unwrap();
    let _ = std::fs::remove_file(dir.join(record_name("reuse", start)));
}

/// Each entry of `dir` that is a regular file, by its name, with its bytes.
pub(super) fn entries(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let listed = std::fs::read_dir(dir).unwrap().map(Result::unwrap);
    let files = listed.filter(|entry| entry.file_type().unwrap().is_file());
    files
        .map(|entry| {
            let name = entry.file_name().into_string().unwrap();
            (name, std::fs::read(entry.path()).unwrap())
        })
        .collect()
}

/// One attempt of `reuse` for each start. The first `reuse` behind start 2 reserves its attempt and runs its
/// pass. Each further `reuse` behind that start exits 2, connects to no owner, appends no row and leaves
/// every entry of the state directory as it stands: behind a record of exact hits, behind a record of a hit
/// with other bytes, and behind a record that it could not read. A reuse record that stands ends the attempt
/// with no reservation beside it as well, whatever it names: a record of a hit with other bytes, a record of
/// another start, a record of a key outside the ledger's filled keys and bytes that are no record each stay
/// as they stand, and no pass runs over them. A reservation beside no record, which a pass leaves that a
/// signal cut, ends the attempt too.
#[test]
fn a_second_reuse_behind_one_start_exits_2_sends_nothing_and_changes_no_entry() {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let name = record_name("reuse", 2);
    let rows = || {
        let held = Book::open(dir, &exercise.header()).unwrap();
        held.expect("the cycle's ledger").0
    };
    let (runs, judged, key) = behind_a_kill(&cycle, || {
        let key = filled(&rows())[0].0;
        // One reuse over a connection that answers the read of `other` with other bytes: its exit, whether it
        // connected, the record that stands behind it, the count of rows it appended and whether it left
        // every entry of the state directory as it stood.
        let run = |other: Option<u64>| {
            let (made, before, stood) = (Cell::new(false), rows().lines.len(), entries(dir));
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                made.set(true);
                let call = commands::remote(exercise, acts, opening)?;
                Ok(Changing {
                    call,
                    miss: None,
                    other,
                    sent: None,
                })
            };
            let exit = reusing(exercise, own_euid(), connect, &mut clock_us);
            let record = state::read(dir, &name).unwrap();
            let grown = rows().lines.len() - before;
            (exit, made.get(), record, grown, entries(dir) == stood)
        };
        // The reservation alone is taken away, and the record that stands beside it stays.
        let unmarked = || std::fs::remove_file(dir.join(record_name("reuse-attempt", 2))).unwrap();
        // Whether the reservation of start 2 stands. Each pass that sent leaves it, and the case holds that
        // ahead of each line that takes the reservation away.
        let marked = || entries(dir).contains_key(&record_name("reuse-attempt", 2));
        let (first, again) = (run(None), run(None));
        assert!(
            marked(),
            "the first reuse behind start 2 left its reservation beside its record"
        );
        unreserved(dir, 2);
        let (met, kept) = (run(Some(key)), run(None));
        let judged = check_with(exercise, None, 2);
        assert!(
            marked(),
            "the reuse that met other bytes left its reservation beside its record"
        );
        // The record of the hit with no reservation beside it: the record ends the attempt.
        unmarked();
        let standing = run(None);
        // The same hit in a record of another interrupted start.
        let mut foreign: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
        foreign.earlier = Some(3);
        state::publish(dir, &name, line(&foreign).as_bytes()).unwrap();
        let replaced = run(None);
        // The hit of the earlier run at a key that is no filled key of the ledger, which no pass over that
        // ledger reads.
        let stood = met.2.as_deref().expect("the record of the hit");
        let mut outside: Reused = serde_json::from_str(stood.trim_end()).unwrap();
        (outside.keys, outside.other) = (vec![99], vec![99]);
        state::publish(dir, &name, line(&outside).as_bytes()).unwrap();
        let unfilled = run(None);
        state::publish(dir, &name, b"{}\n").unwrap();
        let refused = run(None);
        // A reservation beside no reuse record: what a pass leaves that a signal cut.
        std::fs::remove_file(dir.join(&name)).unwrap();
        cut_pass(dir, 2);
        let unread = run(None);
        (
            [
                first, again, met, kept, standing, replaced, unfilled, refused, unread,
            ],
            judged,
            key,
        )
    });
    let tally = |record: &Option<String>| {
        let record = record.as_deref().expect("a reuse record");
        serde_json::from_str::<Reused>(record.trim_end()).unwrap()
    };
    let [
        first,
        again,
        met,
        kept,
        standing,
        replaced,
        unfilled,
        refused,
        unread,
    ] = runs;
    let (exit, connected, record, grown, _) = &first;
    let written = tally(record);
    assert_eq!(
        (*exit, *connected, written.other.len(), *grown as u64),
        (0, true, 0, written.exact),
        "the first reuse behind start 2 runs its pass and writes its record: {written:?}"
    );
    assert_eq!(
        again,
        (2, false, record.clone(), 0, true),
        "a second reuse behind start 2 exits 2, connects to no owner, appends no row and changes no entry"
    );
    let (exit, connected, record, grown, _) = &met;
    assert_eq!(
        (*exit, *connected, &tally(record).other, *grown),
        (0, true, &vec![key], 0),
        "the reuse that meets other bytes at its first read records the key"
    );
    assert_eq!(
        kept,
        (2, false, record.clone(), 0, true),
        "a second reuse behind the record of a hit with other bytes exits 2 as every second attempt does: \
         it connects to no owner, appends no row and changes no entry"
    );
    let (exit, result, _) = judged;
    assert_eq!(
        (exit, result["ok"].as_bool(), result["reason_code"].as_str()),
        (0, Some(false), Some("check:1")),
        "the check behind both reuses fails the cycle on the record that stayed"
    );
    assert_eq!(
        standing,
        (2, false, record.clone(), 0, true),
        "that record with no reservation beside it ends the attempt in the same way: the reuse exits 2, \
         connects to no owner, appends no row and changes no entry"
    );
    let (exit, connected, record, grown, same) = &replaced;
    assert_eq!(
        (*exit, *connected, tally(record).earlier, *grown, *same),
        (2, false, Some(3), 0, true),
        "a record of another interrupted start stands under the name: no pass runs over it"
    );
    let (exit, connected, record, grown, same) = &unfilled;
    assert_eq!(
        (*exit, *connected, &tally(record).keys, *grown, *same),
        (2, false, &vec![99], 0, true),
        "a record whose hit lies at a key outside the ledger's filled keys stands under the name: no pass \
         runs over it"
    );
    assert_eq!(
        refused,
        (2, false, Some("{}\n".to_owned()), 0, true),
        "bytes that are no reuse record stand under the name: the reuse exits 2 ahead of its connection, \
         and they stay"
    );
    assert_eq!(
        unread,
        (2, false, None, 0, true),
        "a reservation beside no reuse record ends the attempt: the reuse behind a pass that was cut \
         changes no entry"
    );
}

/// Only a pass that sends spends the attempt. A `reuse` behind start 2 whose dial fails ends ahead of its
/// reservation: it exits 1, leaves neither the reservation nor a reuse record and changes no entry. The same
/// start is asked again, and that `reuse` runs its pass, reserves its attempt, writes its record and exits 0.
#[test]
fn a_reuse_whose_dial_fails_leaves_neither_record_and_a_second_reuse_behind_the_start_serves() {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let (undialed, served, judged) = behind_a_kill(&cycle, || {
        let stood = entries(dir);
        let refusing = Cell::new(true);
        let dial = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            match refusing.get() {
                true => Err("the owner's channel refused the dial".to_owned()),
                false => Ok(call),
            }
        };
        let undialed = reusing(exercise, own_euid(), dial, &mut clock_us);
        let undialed = (undialed, entries(dir) == stood);
        refusing.set(false);
        let served = reusing(exercise, own_euid(), dial, &mut clock_us);
        let reserved = entries(dir).contains_key(&record_name("reuse-attempt", 2));
        let tally: Option<Reused> = recorded(dir, "reuse", 2, base).unwrap();
        (
            undialed,
            (served, reserved, tally),
            check_with(exercise, None, 2),
        )
    });
    assert_eq!(
        undialed,
        (1, true),
        "a reuse whose dial fails exits 1 and leaves no reservation, no reuse record and no other change"
    );
    let (exit, reserved, tally) = served;
    let tally = tally.expect("the reuse record of the second reuse");
    assert_eq!(
        (exit, reserved, tally.exact > 0, tally.other.len()),
        (0, true, true, 0),
        "the same start asked again: the reuse runs its pass, reserves its attempt and writes its record: \
         {tally:?}"
    );
    let (exit, result, report) = judged;
    assert_eq!(
        (exit, result["ok"].as_bool()),
        (0, Some(true)),
        "the check behind that pass reads its record: {report}"
    );
}

/// A `reuse` whose first look came ahead of a rival's reservation repairs the ledger's tail ahead of its
/// refusal. The first look of the `reuse` behind start 2 finds neither a reservation nor a reuse record.
/// Ahead of its opening of the ledger a rival reserves and leaves bytes with no line feed behind the
/// ledger's last row, as a pass that ended inside the append of a row does. The `reuse` opens the ledger,
/// which cuts that tail, and only then meets the reservation, which refuses it: it exits 2, the rival's
/// reservation stands as it was left, each whole row stands as it was, the torn tail is gone, and no other
/// entry changes.
#[test]
fn a_reuse_that_meets_a_rival_s_reservation_behind_its_first_look_cuts_the_torn_tail_and_exits_2() {
    use super::instants::LISTED;
    use std::io::Write as _;
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let tail = b"{\"seq\"";
    let (exit, rival, behind) = behind_a_kill(&cycle, || {
        let left = Rc::new(RefCell::new(None));
        let (noted, state) = (Rc::clone(&left), dir.to_path_buf());
        // The rival acts at the command's lookup of the start that the last start stands behind, which
        // follows the command's first look at the two names and stands ahead of its opening of the ledger.
        let hook = move |reader: &str| {
            if reader != "earlier" || noted.borrow().is_some() {
                return;
            }
            cut_pass(&state, 2);
            let ledger = std::fs::OpenOptions::new()
                .append(true)
                .open(state.join(LEDGER));
            ledger.unwrap().write_all(tail).unwrap();
            *noted.borrow_mut() = Some(entries(&state));
        };
        LISTED.with(|listed| *listed.borrow_mut() = Some(Box::new(hook)));
        let exit = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
        LISTED.with(|listed| listed.borrow_mut().take());
        let rival = left.borrow_mut().take();
        (exit, rival, entries(dir))
    });
    let mut rival = rival.expect("the rival acted behind the command's first look");
    let rows = rival.get_mut(LEDGER).expect("the ledger");
    assert!(rows.ends_with(tail), "premise: the torn tail stood");
    rows.truncate(rows.len() - tail.len());
    assert_eq!(
        (exit, behind == rival),
        (2, true),
        "the reuse exits 2 at the rival's reservation, behind the repair of its opening: the torn tail is \
         gone, and the reservation, each whole row and every other entry stand as the rival left them"
    );
}

/// A pass whose connection wrote no request spends no attempt. The `reuse` behind start 2 dials, reserves its
/// attempt and sends its first read over a channel that ended behind the dial: the connection says that it
/// wrote no byte of that request. The pass takes its reservation away and publishes no reuse record, and it
/// exits 1 with every entry of the state directory as it stood. The same start is asked again, and that
/// `reuse` runs its pass and writes its record.
#[test]
fn a_reuse_whose_channel_ends_ahead_of_its_first_request_leaves_neither_record_and_a_second_reuse_serves()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let (unsent, served) = behind_a_kill(&cycle, || {
        let stood = entries(dir);
        // An owner's end under the session of start 2, in a directory beside the state directory: it
        // answers the dial's session check and leaves ahead of the pass's first request.
        let (session, beside) = (second_session(dir), dir.with_file_name("o"));
        let mut private = std::fs::DirBuilder::new();
        private.mode(0o700).create(&beside).unwrap();
        let (taken, closed) = (AtomicU64::new(0), AtomicBool::new(false));
        let first = std::cell::OnceCell::new();
        let exit = std::thread::scope(|threads| {
            let _closed = Raised(&closed);
            let (taken, closed, state) = (&taken, &closed, &beside);
            let owner =
                threads.spawn(move || standing_in(state, session, taken, &|| false, closed));
            let ahead = || {
                closed.store(true, Ordering::Release);
                while !owner.is_finished() {
                    std::thread::sleep(Duration::from_millis(1));
                }
            };
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let mut exercise = exercise.clone();
                exercise.base.state = beside.clone();
                Ok(Noting {
                    call: commands::remote(&exercise, acts, opening)?,
                    ahead: &ahead,
                    first: &first,
                })
            };
            reusing(exercise, own_euid(), connect, &mut clock_us)
        });
        let unsent = (
            exit,
            first.into_inner(),
            taken.into_inner(),
            entries(dir) == stood,
        );
        let served = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
        let reserved = entries(dir).contains_key(&record_name("reuse-attempt", 2));
        let tally: Option<Reused> = recorded(dir, "reuse", 2, base).unwrap();
        (unsent, (served, reserved, tally))
    });
    assert_eq!(
        unsent,
        (
            1,
            Some((false, Some("the channel ended".to_owned()))),
            0,
            true
        ),
        "the channel ended ahead of the first byte of the pass's first request: the reuse exits 1 and \
         leaves no reservation, no reuse record and no other change"
    );
    let (exit, reserved, tally) = served;
    let tally = tally.expect("the reuse record of the second reuse");
    assert_eq!(
        (exit, reserved, tally.exact > 0, tally.other.len()),
        (0, true, true, 0),
        "the same start asked again: the reuse runs its pass, reserves its attempt and writes its record: \
         {tally:?}"
    );
}

/// A `reuse` over a ledger with no filled key sends no request: it dials no owner, reserves nothing and
/// publishes no reuse record. The first tenure holds the cycle's pattern record and a ledger of no row. Its
/// `reuse` exits 0, as a pass that read no key and owed no range did, and changes no entry.
#[test]
fn a_reuse_over_a_ledger_with_no_filled_key_dials_no_owner_and_leaves_neither_record() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (exit, dialed, kept), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            let workload = exercise.snapshot().unwrap();
            let (pattern, _) = commands::patterned(exercise, &workload).unwrap();
            state::publish(dir, commands::PATTERN, pattern.as_bytes()).unwrap();
            drop(Book::create(dir, &exercise.header()).unwrap());
            let stood = entries(dir);
            let dialed = Cell::new(0);
            let noting = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                dialed.set(dialed.get() + 1);
                commands::remote(exercise, acts, opening)
            };
            let exit = reusing(exercise, own_euid(), noting, &mut clock_us);
            (exit, dialed.get(), entries(dir) == stood)
        });
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_eq!(
        (exit, dialed, kept),
        (0, 0, true),
        "a pass over no filled key reads none: the reuse exits 0 with no dial, no reservation, no reuse \
         record and no other change"
    );
}

/// A second `reuse` is refused at its head, ahead of the ledger's opening. The first `reuse` behind start 2
/// runs its pass. Bytes with no line feed then stand behind the ledger's last row, a torn tail, which the
/// opening of the ledger cuts. The second `reuse` exits 2 and changes no entry: the tail stays as it was.
#[test]
fn a_second_reuse_behind_a_torn_ledger_tail_exits_2_and_leaves_the_tail_as_it_was() {
    use std::io::Write as _;
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (first, second, kept) = behind_a_kill(&cycle, || {
        let first = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
        let tail = b"{\"seq\"";
        let mut ledger = std::fs::OpenOptions::new()
            .append(true)
            .open(dir.join(LEDGER))
            .unwrap();
        ledger.write_all(tail).unwrap();
        drop(ledger);
        let stood = entries(dir);
        assert!(
            stood[LEDGER].ends_with(tail),
            "premise: the torn tail stands behind the ledger's last row"
        );
        let second = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
        (first, second, entries(dir) == stood)
    });
    assert_eq!(
        (first, second, kept),
        (0, 2, true),
        "the second reuse exits 2 at its head: it opens no ledger, so the torn tail and every other entry \
         stay as they were"
    );
}

/// A reuse record that states no member `pass` does not say which rows of the ledger its pass wrote. The
/// reuse of start 2 runs, and the check behind it passes. The same record with that one member taken out does
/// not read, with words that name the member and say nothing of who wrote the record, and the cycle is no
/// result. A record that holds the members of its identity and no other reads the same words.
#[test]
fn a_reuse_record_that_states_no_pass_is_no_result_under_words_that_name_the_member() {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let name = record_name("reuse", 2);
    let (whole, older, bare) = behind_a_kill(&cycle, || {
        let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
        let whole = (reused, check_with(exercise, None, 2));
        let text = state::read(dir, &name).unwrap().expect("the reuse record");
        let mut record: Value = serde_json::from_str(text.trim_end()).unwrap();
        let stated = record.as_object_mut().unwrap().remove("pass");
        assert!(stated.is_some(), "premise: the reuse wrote the member");
        state::publish(dir, &name, format!("{record}\n").as_bytes()).unwrap();
        let older = check_with(exercise, None, 2);
        let identity = ["form", "run", "cycle", "ordinal"];
        let members = record.as_object_mut().unwrap();
        members.retain(|member, _| identity.contains(&member.as_str()));
        state::publish(dir, &name, format!("{record}\n").as_bytes()).unwrap();
        (whole, older, check_with(exercise, None, 2))
    });
    let (reused, (exit, result, report)) = whole;
    assert_eq!(
        (reused, exit, result["ok"].as_bool()),
        (0, 0, Some(true)),
        "the record as the reuse wrote it: the cycle passes: {report}"
    );
    for (exit, result, report) in [older, bare] {
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (exit, &result, result_of(&report)),
            (1, &Value::Null, &Value::Null),
            "a record without the member gives no result: {report}"
        );
        assert!(
            told.contains("cell-reuse.2 states no member `pass`"),
            "the words name the missing member: {report}"
        );
        assert!(
            !told.contains("wrote") && !told.contains("earlier form"),
            "the words say nothing of who wrote the record: {report}"
        );
    }
}

/// `cut_pass` lodges the reservation of a `reuse` behind start `start` as that command lodges it, beside no
/// reuse record: what a pass leaves that a signal cut.
fn cut_pass(dir: &Path, start: u64) {
    let name = record_name("reuse-attempt", start);
    let line = json!({"form": 1, "run": RUN, "cycle": CYCLE, "ordinal": start});
    state::lodged_first(dir, &name, format!("{line}\n").as_bytes()).unwrap();
}

/// A lookup of a reuse record that fails is no completion. Beside the reservation of a start, an entry at the
/// reuse record's name shows a pass that published, and no entry shows a pass that did not. Any other answer
/// of that lookup shows neither, and it is the refusal of that start. The case holds a reservation in a
/// directory and moves the directory to a path so long that the record's own path passes the longest one the
/// host takes, while the directory's listing still reads.
#[test]
fn a_lookup_of_the_reuse_record_that_fails_beside_a_reservation_is_the_refusal_of_that_start() {
    // The longest path that the host takes: `PATH_MAX` of Linux less its terminator.
    const LONGEST: usize = 4095;
    let cycle = Cycle::new();
    let room = cycle.dir().parent().expect("the state directory's room");
    let short = room.join("held");
    std::fs::create_dir(&short).unwrap();
    cut_pass(&short, 3);
    let cut = super::crash::cut_short(&short, 3).unwrap();
    let cut = cut.expect("a reservation beside no reuse record");
    assert!(
        cut.contains("start 3") && cut.contains("no reuse record"),
        "an absent record: {cut}"
    );
    // The directory at a path four bytes below the longest: the path of each entry in it passes the longest.
    let length = |path: &Path| path.as_os_str().len();
    let mut deep = room.join("deep");
    while LONGEST - 4 - length(&deep) - 1 > 255 {
        deep.push("d".repeat(200));
    }
    std::fs::create_dir_all(&deep).unwrap();
    let long = deep.join("d".repeat(LONGEST - 4 - length(&deep) - 1));
    std::fs::rename(&short, &long).unwrap();
    let name = record_name("reuse", 3);
    let lookup = std::fs::symlink_metadata(long.join(&name));
    let kind = lookup.expect_err("a path beyond the longest").kind();
    let refused = super::crash::cut_short(&long, 3);
    std::fs::rename(&long, &short).unwrap();
    assert_ne!(
        kind,
        std::io::ErrorKind::NotFound,
        "premise: the lookup fails, and not on an absent entry"
    );
    let refused = refused.unwrap().expect("the refusal of start 3");
    assert!(
        refused.contains("start 3")
            && refused.contains(&format!("{name}: {kind:?}"))
            && !refused.contains("no reuse record"),
        "a lookup that fails shows neither a record nor the lack of one: {refused}"
    );
    // An entry at the record's name: the pass published, and nothing is withheld.
    state::publish(&short, &name, b"{}\n").unwrap();
    assert_eq!(super::crash::cut_short(&short, 3), Ok(None));
}

/// A pass of `reuse` that a signal cut leaves its reservation and no reuse record, and `check` says so. Start 1
/// fills and is killed, start 2 is killed with no command sent, and start 3 is judged. A reservation at start
/// 3 beside no reuse record is no result, and the miss of an owed fill stands beside it. A reservation at
/// start 2, an earlier start, is no result as well, whatever that start was armed with: its pass can have
/// read the one answer that showed a loss, which the owner of start 3 then serves right. The miss of an owed
/// fill stands beside it too.
#[test]
fn a_reservation_of_a_reuse_beside_no_reuse_record_is_no_result_at_the_judged_start_and_at_an_earlier_one()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let (plain, cut, lost, earlier, below, late) = behind_two_kills(&cycle, || {
        let key = first_filled(exercise);
        let plain = check_with(exercise, None, 3);
        cut_pass(dir, 3);
        let cut = check_with(exercise, None, 3);
        let lost = check_with(exercise, Some(key), 3);
        unreserved(dir, 3);
        cut_pass(dir, 2);
        let earlier = check_with(exercise, None, 3);
        let below = check_with(exercise, Some(key), 3);
        arm(dir, base, 2, Instant::Late);
        let late = check_with(exercise, None, 3);
        (plain, cut, lost, earlier, below, late)
    });
    let (exit, result, report) = &plain;
    assert_eq!(
        (*exit, result["ok"].as_bool(), report.get("reuse_cut")),
        (0, Some(true), None),
        "premise: with no reservation the cycle passes: {report}"
    );
    let (exit, result, report) = cut;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result, result_of(&report)),
        (1, &Value::Null, &Value::Null),
        "a reservation at the judged start beside no reuse record: no record holds what its pass read, \
         and the cycle is no result: {report}"
    );
    assert!(
        told.contains("start 3 holds the reservation of a reuse and no reuse record")
            && !told.contains("was cut"),
        "the words say which record is missing, and nothing of how its pass ended: {report}"
    );
    let (exit, result, report) = lost;
    let named = report["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result["reason_code"], &report["no_result"]),
        (0, &json!("check:missed-fill"), &Value::Null),
        "the miss of a fill that start 1 owes stands beside the cut pass: {report}"
    );
    assert!(
        named.contains("start 3 holds the reservation of a reuse and no reuse record"),
        "{report}"
    );
    let (exit, result, report) = earlier;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result, result_of(&report), report.get("reuse_cut")),
        (1, &Value::Null, &Value::Null, None),
        "a reservation at an earlier start beside no reuse record withholds the result as at the judged \
         start: the pass can have read an answer that the next owner serves right: {report}"
    );
    assert!(
        told.contains("start 2 holds the reservation of a reuse and no reuse record"),
        "{report}"
    );
    let (exit, result, report) = below;
    let named = report["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result["reason_code"], &report["no_result"]),
        (0, &json!("check:missed-fill"), &Value::Null),
        "the miss of a fill that start 1 owes stands beside the cut pass of the earlier start: {report}"
    );
    assert!(
        named.contains("start 2 holds the reservation of a reuse and no reuse record"),
        "{report}"
    );
    let (exit, result, report) = late;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result, result_of(&report)),
        (1, &Value::Null, &Value::Null),
        "the same reservation at an earlier start that was armed with late is no result: {report}"
    );
    assert!(
        told.contains("start 2 holds the reservation of a reuse and no reuse record"),
        "{report}"
    );
}

/// The same at a judged start that stands behind no interrupted start, whose check passes the standing lines
/// through. Start 1 fills and stops clean, and start 2 is judged. A reservation at start 1 beside no reuse
/// record withholds the standing verdict: the pass of start 1 left no record of what it read, and start 2
/// serves each key.
#[test]
fn a_reservation_at_an_earlier_start_behind_a_clean_stop_withholds_the_standing_verdict() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
        fill(exercise, &given)
    });
    assert_eq!(
        (&first.stopped, sent),
        (&Stopped::Clean, (0, String::new())),
        "{first:?}"
    );
    cycle.ended(1);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (_, (plain, named), _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        let plain = check_with(exercise, None, 2);
        cut_pass(dir, 1);
        (plain, check_with(exercise, None, 2))
    });
    let (exit, result, report) = &plain;
    assert_eq!(
        (*exit, result["ok"].as_bool(), report.get("reuse_cut")),
        (0, Some(true), None),
        "premise: with no reservation the standing verdict passes through: {report}"
    );
    let (exit, result, report) = named;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result, result_of(&report), report.get("reuse_cut")),
        (1, &Value::Null, &Value::Null, None),
        "the standing verdict is withheld beside the reservation of start 1: {report}"
    );
    assert!(
        told.contains("start 1 holds the reservation of a reuse and no reuse record"),
        "{report}"
    );
}

#[test]
fn a_check_behind_a_refused_open_names_no_judged_start_behind_a_later_start_and_rewrites_no_report()
{
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let reports =
        || [2, 3, 4].map(|ordinal| state::read(dir, &record_name("check", ordinal)).unwrap());
    let ((exit, out), before, after) = behind_a_kill(&cycle, || {
        // The check of start 2 leaves the report that the later start's own is made of.
        let first = check(exercise);
        assert_eq!(first.0, 0, "the check of start 2: {}", first.1);
        let session = second_session(dir);
        // Start 3 opens refused, so the standing check selects it and adopts the owner of start 2.
        let mut planted = later(exercise, (3, session), false);
        refuse(dir, 3);
        assert_eq!(
            standing_exit(exercise),
            0,
            "premise: the standing check passes behind the refused open of start 3"
        );
        // Behind the standing check start 4 opens under the session that the adopted owner answered under, and
        // holds a report of its own under its name: that open and that entry name start 4, which the standing
        // check neither selected nor reported under.
        let stood = RefCell::new(None);
        let checked = check_behind(exercise, || {
            let fourth = later(exercise, (4, session), true);
            *stood.borrow_mut() = Some((fourth, reports()));
        });
        let (fourth, before) = stood.into_inner().expect("the standing check connected");
        let after = reports();
        planted.extend(fourth);
        for name in &planted {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        (checked, before, after)
    });
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "the start that an adopting check judged is unknown behind a later start: no RESULT"
    );
    assert!(
        before[1].is_none() && before[2].is_some(),
        "premise: the report that the standing check handed for start 3 stands under no name, and start 4 \
         holds its own report"
    );
    assert_eq!(
        before, after,
        "no report is judged, rewritten or voided: neither the refused start's nor the later start's"
    );
}

#[test]
fn a_check_behind_a_later_start_whose_open_was_refused_judges_no_start_and_voids_the_report_it_read()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let reports =
        || [2, 3].map(|ordinal| state::read(dir, &record_name("check", ordinal)).unwrap());
    let ((exit, out), before, after) = behind_a_kill(&cycle, || {
        let session = second_session(dir);
        // The standing check connects behind the accepted open of start 2. Behind it start 3 begins and its
        // open is refused: the one open that names the reply's session is start 2's, no check report stands
        // above it and the handed report is start 2's, so the check read start 2, and the cycle's last start
        // is start 3, whose open names no session.
        let stood = RefCell::new(None);
        let checked = check_behind(exercise, || {
            let planted = later(exercise, (3, session), false);
            refuse(dir, 3);
            *stood.borrow_mut() = Some((planted, reports()));
        });
        let (planted, before) = stood.into_inner().expect("the standing check connected");
        let after = reports();
        for name in &planted {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        (checked, before, after)
    });
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "a later start whose open was refused is another start than the one the standing check read: no \
         RESULT"
    );
    let parsed = |report: &Option<String>| {
        let report = report.as_deref().expect("the report of start 2");
        serde_json::from_str::<Value>(report.trim_end()).unwrap()
    };
    assert_eq!(
        before[0], None,
        "premise: the report that the standing check handed for start 2 stands under no name between the \
         two judgments"
    );
    let void = parsed(&after[0]);
    let why = void["no_result"].as_str().unwrap_or("");
    assert_eq!(*result_of(&void), Value::Null, "{void}");
    assert!(
        why.contains("start 3 is another start than start 2"),
        "the refusal names the later start, which the check judges in no place of start 2: {why}"
    );
    assert_eq!(
        (&before[1], &after[1]),
        (&None, &None),
        "no report is written under the later start, which this check never judged"
    );
}

/// The accepted open alone counts toward the session of the check's reply, also where a refused open names the same generation and session. The check therefore voids the report of start 2 and cites start 3 as the later start.
#[test]
fn a_later_refused_open_that_states_the_judged_start_s_generation_and_session_is_no_second_open_of_that_session()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let reports =
        || [2, 3].map(|ordinal| state::read(dir, &record_name("check", ordinal)).unwrap());
    let stated = |ordinal: u64| {
        let open = state::read(dir, &record_name("open", ordinal)).unwrap();
        let open: Value = serde_json::from_str(open.expect("the open record").trim_end()).unwrap();
        let word = open["open"].as_str().map(str::to_owned);
        (word, open["generation"].as_u64(), open["session"].as_u64())
    };
    let ((exit, out), opens, before, after) = behind_a_kill(&cycle, || {
        let session = second_session(dir);
        let stood = RefCell::new(None);
        let checked = check_behind(exercise, || {
            let planted = later(exercise, (3, session), false);
            let name = record_name("open", 3);
            let open = state::read(dir, &name).unwrap().expect("the open record");
            let mut open: Value = serde_json::from_str(open.trim_end()).unwrap();
            let waits = super::super::cell::binding::WAITS;
            (open["open"], open["reason_code"]) = ("refused".into(), waits.into());
            state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
            *stood.borrow_mut() = Some((planted, [stated(2), stated(3)], reports()));
        });
        let (planted, opens, before) = stood.into_inner().expect("the standing check connected");
        let after = reports();
        for name in &planted {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        (checked, opens, before, after)
    });
    let [(accepted, generation, session), refused] = opens;
    assert!(
        generation.is_some() && session.is_some() && accepted.as_deref() != Some("refused"),
        "premise: the open of start 2 is accepted under a generation and a session"
    );
    assert_eq!(
        refused,
        (Some("refused".to_owned()), generation, session),
        "premise: the refused open of start 3 states the generation and the session of start 2"
    );
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "start 3 is another start than the one the standing check read: no RESULT"
    );
    assert_eq!(before[0], None, "premise: the handed report of start 2");
    let report = after[0].as_deref().expect("the report of start 2");
    let void: Value = serde_json::from_str(report.trim_end()).unwrap();
    let why = void["no_result"].as_str().unwrap_or("");
    assert_eq!(*result_of(&void), Value::Null, "{void}");
    assert!(
        why.contains("start 3 is another start than start 2"),
        "the accepted open of start 2 is the one open of the reply's session: {why}"
    );
    assert_eq!(
        (&before[1], &after[1]),
        (&None, &None),
        "no report is written under the later start"
    );
}

/// `read_start` counts both cold and warm opens when identifying the start for the reply's session.
#[test]
fn a_cold_open_under_the_reply_s_session_is_the_one_open_of_that_session_behind_a_later_start() {
    use super::super::cell::rules::{OPENED_COLD, OPENED_WARM};
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let reports =
        || [2, 3].map(|ordinal| state::read(dir, &record_name("check", ordinal)).unwrap());
    let second = record_name("open", 2);
    let ((exit, out), words, before, after) = behind_a_kill(&cycle, || {
        let session = second_session(dir);
        let kept = state::read(dir, &second)
            .unwrap()
            .expect("the open of start 2");
        let stood = RefCell::new(None);
        let checked = check_behind(exercise, || {
            let planted = later(exercise, (3, session + 2), false);
            let mut open: Value = serde_json::from_str(kept.trim_end()).unwrap();
            let written = (open["open"].clone(), open["reason_code"].clone());
            (open["open"], open["reason_code"]) = ("cold".into(), OPENED_COLD.into());
            if open.get("warm_reads_peak").is_some() {
                open["warm_reads_peak"] = Value::Null;
            }
            state::publish(dir, &second, format!("{open}\n").as_bytes()).unwrap();
            let read = stated_open(dir, 2);
            *stood.borrow_mut() = Some((planted, (written, read), reports()));
        });
        let (planted, words, before) = stood.into_inner().expect("the standing check connected");
        let after = reports();
        for name in &planted {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        state::publish(dir, &second, kept.as_bytes()).unwrap();
        (checked, words, before, after)
    });
    let (written, read) = words;
    assert_eq!(
        written,
        (Value::from("warm"), Value::from(OPENED_WARM)),
        "premise: the owner wrote the open of start 2 as a warm one"
    );
    assert_eq!(
        read,
        Some(Opened::Cold),
        "premise: the rewritten open of start 2 reads as a cold open record"
    );
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "start 3 is another start than the one the standing check read: no RESULT"
    );
    assert_eq!(before[0], None, "premise: the handed report of start 2");
    let report = after[0].as_deref().expect("the report of start 2");
    let void: Value = serde_json::from_str(report.trim_end()).unwrap();
    let why = void["no_result"].as_str().unwrap_or("");
    assert_eq!(*result_of(&void), Value::Null, "{void}");
    assert!(
        why.contains("start 3 is another start than start 2"),
        "the cold open of start 2 is the one open of the reply's session: {why}"
    );
    assert_eq!(
        (&before[1], &after[1]),
        (&None, &None),
        "no report is written under the later start"
    );
}

fn stated_open(dir: &Path, ordinal: u64) -> Option<Opened> {
    let text = state::read(dir, &record_name("open", ordinal)).unwrap()?;
    Opening::parse(&text).map(|opening| opening.open)
}

#[test]
fn a_check_refused_behind_a_later_start_voids_the_report_of_the_start_it_judged_and_of_no_other() {
    // A walk over every ordinal up to the later start would not end inside the child's 120 seconds.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::crash_tests::a_check_refused_behind_a_later_start_voids_the_report_of_the_start_it_judged_and_of_no_other",
        Duration::from_secs(120),
        voids_behind_a_distant_later_start,
    );
}

fn voids_behind_a_distant_later_start() {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    // The later start stands far above the judged one: the check finds the judged start among the open
    // records the directory lists and walks no ordinal between the two.
    let far = 1 << 40;
    let later = record_name("check", far);
    let ((exit, out), kept) = behind_a_kill(&cycle, || {
        let checked = check_behind(exercise, || {
            let start = start_record(base, far, FIRST_BOOT, (1_000_000, None, None), true);
            state::publish(dir, &record_name("start", far), start.as_bytes()).unwrap();
        });
        let kept = state::read(dir, &later).unwrap();
        std::fs::remove_file(dir.join(record_name("start", far))).unwrap();
        (checked, kept)
    });
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "a start that began behind the standing check is no start that check judged"
    );
    let report = cycle.report(2);
    assert_eq!(
        (result_of(&report), report["no_result"].is_string()),
        (&Value::Null, true),
        "the report of the start the standing check judged is void: {report}"
    );
    assert_eq!(
        kept, None,
        "the void writes no report under the later start, which this check never judged"
    );
}

/// The judgment reads the report that the standing check handed and no check report of the state directory,
/// so an entry that is no object, put under the report's name between the standing check and the judgment, is
/// no input of it: the check judges the cycle, and its one report replaces the entry.
#[test]
fn an_entry_that_is_no_object_under_the_report_s_name_behind_the_standing_check_is_replaced_by_the_judged_report()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let name = record_name("check", 2);
    let checks = behind_a_kill(&cycle, || {
        ["[]\n", "null\n"].map(|planted| {
            let checked = check_behind(exercise, || {
                state::publish(dir, &name, planted.as_bytes()).unwrap();
            });
            (checked, state::read(dir, &name).unwrap(), planted)
        })
    });
    for ((exit, out), stands, planted) in checks {
        let result = tagged(&out, "RESULT").expect("a RESULT line");
        assert_eq!(
            (exit, result["ok"].as_bool()),
            (0, Some(true)),
            "{planted:?} under the report's name is no input of the judgment: {out}"
        );
        let report: Value = serde_json::from_str(stands.expect("the report").trim_end()).unwrap();
        assert_eq!(
            (&report["interrupted"], result_of(&report)),
            (&json!(1), &result),
            "the judged report replaces {planted:?}: {report}"
        );
    }
}

#[test]
fn a_check_whose_rewrite_of_the_report_fails_publishes_no_more_under_its_name_and_another_writer_s_staging_file_stays()
 {
    use super::super::cell::binding::{RecordStep, SCRIPT, Script};
    use crate::bind::LINKED;
    use std::os::unix::fs::MetadataExt;
    const OTHER: &[u8] = b"another writer's report\n";
    /// The first link callback that finds `staging` present simulates a competing writer replacing that entry
    /// with [`OTHER`]. A callback that finds `staging` absent arms the next link.
    fn taken_behind_the_link(staging: PathBuf, planted: Rc<Cell<Option<(u64, u64)>>>) {
        LINKED.set(Some(Box::new(move || {
            if !staging.exists() {
                return taken_behind_the_link(staging, planted);
            }
            std::fs::remove_file(&staging).unwrap();
            std::fs::write(&staging, OTHER).unwrap();
            let meta = std::fs::metadata(&staging).unwrap();
            planted.set(Some((meta.dev(), meta.ino())));
        })));
    }
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let name = record_name("check", 2);
    let staging = dir.join(format!("{name}.tmp"));
    let ((exit, out), standing, planted, begun, left) = behind_a_kill(&cycle, || {
        let standing = RefCell::new(None);
        let planted = Rc::new(Cell::new(None));
        let begun = Rc::new(Cell::new(0));
        let checked = check_behind(exercise, || {
            *standing.borrow_mut() = state::read(dir, &name).unwrap();
            taken_behind_the_link(staging.clone(), Rc::clone(&planted));
            let (planted, begun) = (Rc::clone(&planted), Rc::clone(&begun));
            let observe = move |step: RecordStep| {
                if planted.get().is_some() && step == RecordStep::Create {
                    begun.set(begun.get() + 1);
                }
            };
            SCRIPT.set(Some(Script {
                outcomes: Vec::new(),
                reached: Vec::new(),
                observe: Box::new(observe),
            }));
        });
        drop(SCRIPT.take());
        drop(LINKED.take());
        let entry = std::fs::metadata(&staging).ok();
        let entry = entry.map(|meta| (meta.dev(), meta.ino()));
        let left = (
            entry,
            std::fs::read(&staging).ok(),
            state::read(dir, &name).unwrap(),
        );
        let _ = std::fs::remove_file(&staging);
        (
            checked,
            standing.into_inner(),
            planted.get(),
            begun.get(),
            left,
        )
    });
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "a check whose rewrite of the report fails exits 1 and prints no RESULT"
    );
    let planted = planted.expect("the rewrite reached its file sync with its staging file");
    assert_eq!(
        standing, None,
        "premise: no report stands under the name between the two judgments, so no entry is there for a \
         rename to replace"
    );
    let (entry, bytes, report) = left;
    assert_eq!(
        (entry, bytes.as_deref()),
        (Some(planted), Some(OTHER)),
        "the other writer's file stands at the staging name with its inode and its bytes"
    );
    assert_eq!(begun, 0, "no publication begins behind the one that failed");
    assert_eq!(
        report, None,
        "the refused publication ran no rename, and no void followed it: no report stands under the name"
    );
}

/// `later` simulates start `ordinal` opening while the check of start 2 is pending.
pub(super) fn later(exercise: &Exercise, opened: (u64, u64), report: bool) -> Vec<String> {
    opening_from(exercise, 2, opened, report)
}

/// `opening_from` plants the records of a start `ordinal` that opened under `session`: its start, tenure and ready
/// records, and the open and gated records of start `from` under the new ordinal, with the report of start `from`
/// where `report` is set. It returns the names of the records it planted.
fn opening_from(
    exercise: &Exercise,
    from: u64,
    (ordinal, session): (u64, u64),
    report: bool,
) -> Vec<String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let start = start_record(base, ordinal, FIRST_BOOT, (1_000_000, None, None), true);
    let begun = [("start", start), ("tenure", tenure_record(base, ordinal))];
    let mut names = vec![record_name("ready", ordinal)];
    for (kind, record) in begun {
        names.push(record_name(kind, ordinal));
        state::publish(dir, &record_name(kind, ordinal), record.as_bytes()).unwrap();
    }
    readied(base, ordinal, &sha256_of(WORKLOAD)).unwrap();
    for kind in ["open", "gated"]
        .into_iter()
        .chain(report.then_some("check"))
    {
        let text = state::read(dir, &record_name(kind, from)).unwrap();
        let text = text.expect("a record of the start that opened ahead");
        let mut record: Value = serde_json::from_str(text.trim_end()).unwrap();
        record["ordinal"] = ordinal.into();
        if kind == "open" {
            record["session"] = session.into();
        }
        names.push(record_name(kind, ordinal));
        state::publish(
            dir,
            &record_name(kind, ordinal),
            format!("{record}\n").as_bytes(),
        )
        .unwrap();
    }
    names
}

/// `refuse` rewrites the open record of start `ordinal`, which [`later`] planted, as a refused open that names
/// no generation and no session.
pub(super) fn refuse(dir: &Path, ordinal: u64) {
    let name = record_name("open", ordinal);
    let open = state::read(dir, &name).unwrap().expect("the open record");
    let mut open: Value = serde_json::from_str(open.trim_end()).unwrap();
    (open["open"], open["reason_code"]) = ("refused".into(), "custody".into());
    (open["generation"], open["session"]) = (Value::Null, Value::Null);
    state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
}

pub(super) fn second_session(dir: &Path) -> u64 {
    let open = state::read(dir, &record_name("open", 2)).unwrap();
    let open: Value = serde_json::from_str(open.expect("the open record").trim_end()).unwrap();
    open["session"].as_u64().expect("the session of start 2")
}

#[test]
fn a_check_behind_a_later_start_voids_the_report_its_two_witnesses_name_and_none_where_they_differ()
{
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let reports =
        || [2, 3].map(|ordinal| state::read(dir, &record_name("check", ordinal)).unwrap());
    let rows = [(2, false), (0, false), (0, true), (2, true)];
    let checks = behind_a_kill(&cycle, || {
        let session = second_session(dir);
        rows.map(|(offset, report)| {
            // A whole check ahead of the row leaves the report of start 2 with its result under its name.
            let whole = check(exercise);
            assert_eq!(whole.0, 0, "the check ahead of the row: {}", whole.1);
            let stood = RefCell::new(None);
            let checked = check_behind(exercise, || {
                let planted = later(exercise, (3, session + offset), report);
                *stood.borrow_mut() = Some((planted, reports()));
            });
            let (planted, before) = stood.into_inner().expect("the standing check connected");
            let after = reports();
            for name in &planted {
                std::fs::remove_file(dir.join(name)).unwrap();
            }
            (checked, before, after)
        })
    });
    let [named, twice, twice_reported, reported] = checks;
    let ((exit, out), before, after) = named;
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "a later start is another start than the one the standing check judged"
    );
    let void: Value = serde_json::from_str(after[0].as_deref().unwrap().trim_end()).unwrap();
    let why = void["no_result"].as_str().unwrap_or("");
    assert_eq!(*result_of(&void), Value::Null, "{void}");
    assert!(
        why.contains("start 3 is another start than start 2"),
        "one open names the reply's session and the highest report is that start's: {why}"
    );
    assert_eq!(
        (&before[1], &after[1]),
        (&None, &None),
        "the void writes no report under the later start"
    );
    let unknown = [
        (twice, "two opens name the reply's session"),
        (twice_reported, "two opens name the reply's session"),
        (reported, "the highest report stands under another start"),
    ];
    for (((exit, out), before, after), row) in unknown {
        assert_eq!((exit, out.as_str()), (1, ""), "{row}");
        let left = before[0].as_deref().expect("the report of start 2");
        let left: Value = serde_json::from_str(left.trim_end()).unwrap();
        assert!(
            result_of(&left).is_object(),
            "{row}: premise: the report that the check ahead of the row left holds a result: {left}"
        );
        assert_eq!(before, after, "{row}: every report keeps its bytes");
    }
}

/// Behind a later start whose open alone names the session of the check's reply, while the handed report is
/// that of the earlier start, which the standing check selected, the two witnesses name different starts and
/// the judged start is unknown: the check exits 1 with no `RESULT` and publishes nothing. The earlier start's
/// report and the entry under the later start's name keep their bytes.
#[test]
fn a_check_whose_handed_report_and_the_session_s_one_open_name_different_starts_publishes_nothing_and_exits_1()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let reports =
        || [2, 3].map(|ordinal| state::read(dir, &record_name("check", ordinal)).unwrap());
    let ((exit, out), before, after) = behind_a_kill(&cycle, || {
        // A whole check ahead leaves the report of start 2 with its result under its name.
        let whole = check(exercise);
        assert_eq!(whole.0, 0, "the check ahead: {}", whole.1);
        let session = second_session(dir);
        let second = record_name("open", 2);
        let kept = state::read(dir, &second)
            .unwrap()
            .expect("the open of start 2");
        let stood = RefCell::new(None);
        let checked = check_behind(exercise, || {
            // Start 3 opens under the reply's session and holds a report under its name, and the open of
            // start 2 names another session: the one open that names the reply's session is start 3's.
            let planted = later(exercise, (3, session), true);
            let mut open: Value = serde_json::from_str(kept.trim_end()).unwrap();
            open["session"] = (session + 4).into();
            state::publish(dir, &second, format!("{open}\n").as_bytes()).unwrap();
            *stood.borrow_mut() = Some((planted, reports()));
        });
        let (planted, before) = stood.into_inner().expect("the standing check connected");
        let after = reports();
        for name in &planted {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        state::publish(dir, &second, kept.as_bytes()).unwrap();
        (checked, before, after)
    });
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "the handed report is start 2's and the session's one open is start 3's: no RESULT"
    );
    assert!(
        before.iter().all(Option::is_some),
        "premise: a report stands under each start's name: {before:?}"
    );
    assert_eq!(
        before, after,
        "no report is judged, rewritten or voided under either start"
    );
}

#[test]
fn the_judged_start_is_the_sampled_one_behind_no_later_start_and_unknown_where_a_witness_is_absent()
{
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let name = record_name("check", 2);
    let ((exit, out), rows, told, published) = behind_a_kill(&cycle, || {
        // Between the standing check and the judgment an entry takes the report's name: a report of this
        // exercise and start that states no result, which is not the report the command publishes.
        let plant = commands::check_report(exercise, 2, &Value::Null, 0);
        let checked = check_behind(exercise, || {
            state::publish(dir, &name, plant.as_bytes()).unwrap();
        });
        let session = second_session(dir);
        // The whole check's report of start 2 stands in for the one its standing check handed, and the same
        // report under another ordinal for the one a standing check of that start hands.
        let standing = state::read(dir, &name).unwrap().expect("the report");
        assert_ne!(
            standing, plant,
            "the final name holds the report the command published and not the planted bytes"
        );
        let stating = |ordinal: u64| {
            let mut report: Value = serde_json::from_str(standing.trim_end()).unwrap();
            report["ordinal"] = ordinal.into();
            format!("{report}\n")
        };
        let (own, third) = (handed(2, &standing), stating(3));
        // The record of start 2 as the check samples it ahead of its standing check.
        let launch = super::reading::launched(dir, 2);
        let sampled = (2, launch.as_deref());
        let read = |session: Option<u64>, handed: &Handed| {
            super::crash::read_start(exercise, sampled, (session, false), handed).ok()
        };
        let adopted = |session: Option<u64>, handed: &Handed| {
            super::crash::read_start(exercise, sampled, (session, true), handed).ok()
        };
        let other = sha256_of(b"the record of another launch");
        let resampled = |launch: Option<&str>, adopted: bool| {
            super::crash::read_start(exercise, (2, launch), (None, adopted), &own).ok()
        };
        let mut rows = vec![
            ("no later start and no reply", read(None, &own), Some(2)),
            (
                "no later start and a session no open names",
                read(Some(session + 4), &own),
                Some(2),
            ),
            (
                "no later start behind a refused open, whose owner the check adopted",
                adopted(Some(session + 4), &own),
                Some(2),
            ),
            (
                "no later start and a handed report of another start",
                read(Some(session), &handed(3, &third)),
                None,
            ),
            (
                "no later start and the start's own text handed under another start's name",
                read(None, &handed(3, &standing)),
                None,
            ),
            (
                "no later start and the record of another launch at the sample",
                resampled(Some(&other), false),
                None,
            ),
            (
                "no later start and no record at the sample where one stands now",
                resampled(None, false),
                None,
            ),
            // An adopted owner changes neither witness of the last start: the handed report and the record.
            (
                "no later start behind a refused open and a handed report of another start",
                adopted(Some(session + 4), &handed(3, &third)),
                None,
            ),
            (
                "no later start behind a refused open and the record of another launch at the sample",
                resampled(Some(&other), true),
                None,
            ),
        ];
        let planted = later(exercise, (3, session + 2), false);
        rows.extend([
            (
                "one open names the session and the handed report is its start's",
                read(Some(session), &own),
                Some(2),
            ),
            (
                "the later open names the session and the handed report is start 2's",
                read(Some(session + 2), &own),
                None,
            ),
            (
                "no open names the session",
                read(Some(session + 4), &own),
                None,
            ),
            ("no reply behind a later start", read(None, &own), None),
            // The later reply's session names start 3, whose standing check hands that start's report: no
            // entry stands under its name, and the earlier check's entry of start 2 lies below it.
            (
                "the later open names the session and the handed report is the later start's own",
                read(Some(session + 2), &handed(3, &third)),
                Some(3),
            ),
            (
                "the same two witnesses behind a refused open: the adopted owner's session names the \
                 start that answered, and the check selected and reported under another",
                adopted(Some(session + 2), &handed(3, &third)),
                None,
            ),
            (
                "the handed report is no object",
                read(Some(session), &handed(2, "[]\n")),
                None,
            ),
            (
                "the handed report states another ordinal than its name's",
                read(Some(session), &handed(2, &third)),
                None,
            ),
            (
                "the judged start's own text is handed under another start's name",
                read(Some(session), &handed(3, &standing)),
                None,
            ),
            (
                "the handed report is of a start below the interval",
                read(Some(session), &handed(1, &stating(1))),
                None,
            ),
        ]);
        // An entry that stands under the later start's name is that start's own, above the handed one. It is
        // no input of the judgment, whose witness is the handed report: the row that names the later start
        // holds whatever bytes stand there. None of these is the handed report's text, and a judgment that
        // read the entry in the handed report's place would refuse the first two.
        let third_name = record_name("check", 3);
        let entries = [
            "[]\n".to_owned(),
            stating(4),
            commands::check_report(exercise, 3, &Value::Null, 0),
        ];
        for entry in &entries {
            assert_ne!(
                entry, &third,
                "premise: the entry differs from the handed report"
            );
            state::publish(dir, &third_name, entry.as_bytes()).unwrap();
            rows.push((
                "the later start's handed report beside an entry of other bytes under its own name",
                read(Some(session + 2), &handed(3, &third)),
                Some(3),
            ));
        }
        rows.extend([
            (
                "one open names the session and a later start's report stands above the handed one",
                read(Some(session), &own),
                None,
            ),
            (
                "the later open names the session, an entry stands under its start's name and the handed \
                 report is start 2's",
                read(Some(session + 2), &own),
                None,
            ),
        ]);
        // Each of those two refusals names its report: the entry above the judged start's, and the handed one.
        let told = [
            (session, "cell-check.3 is no report of start 2,"),
            (session + 2, "cell-check.2 is no report of start 3,"),
        ]
        .map(|(session, names)| {
            let refused = super::crash::read_start(exercise, sampled, (Some(session), false), &own);
            (refused.unwrap_err(), names)
        });
        std::fs::remove_file(dir.join(&third_name)).unwrap();
        state::publish(dir, &record_name("open", 3), b"{}\n").unwrap();
        rows.push((
            "an open of the interval is refused",
            read(Some(session), &own),
            None,
        ));
        for name in &planted {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        // Two opens of the interval name the session, whichever start's report is handed.
        let planted = later(exercise, (3, session), false);
        rows.extend([
            (
                "two opens name the session and the handed report is start 2's",
                read(Some(session), &own),
                None,
            ),
            (
                "two opens name the session and the handed report is the later start's",
                read(Some(session), &handed(3, &third)),
                None,
            ),
        ]);
        for name in &planted {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        (checked, rows, told, standing)
    });
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    assert_eq!(
        (exit, result["ok"].as_bool()),
        (0, Some(true)),
        "the check whose report the rows read: the entry under the report's name is no input of its \
         judgment: {out}"
    );
    let report: Value = serde_json::from_str(published.trim_end()).unwrap();
    assert_eq!(
        (&report["ordinal"], result_of(&report)),
        (&json!(2), &result),
        "the command's one report replaced the planted entry: {report}"
    );
    let differing: Vec<_> = (rows.iter())
        .filter(|(_, read, judged)| read != judged)
        .collect();
    assert!(differing.is_empty(), "{differing:?}");
    for (refused, names) in told {
        assert!(refused.starts_with(names), "{names}: {refused}");
    }
}

#[test]
fn a_miss_behind_an_unwritten_invalidation_fails_where_the_hold_s_record_shows_no_act_in_flight() {
    let (payload, acts) = ("payload-write-outstanding", super::commands_tests::acts());
    let fills = acts.steps().take_while(|act| act.op == Op::Fill);
    let first: Vec<_> = fills
        .map(|act| (act.op, act.key, act.version, SESSION))
        .collect();
    let (ledger, rows) = (rows_of(&first), first.len());
    let gone = acts
        .steps()
        .nth(rows)
        .expect("an act behind the first fills");
    assert_eq!(gone.op, Op::Invalidate, "the pattern's first unwritten act");
    let (acked, flown) = (rows as u64, Ok(Some((rows, gone.key))));
    let judge = |session: u64, record: Option<Record>| {
        let interrupted = Interrupted {
            ordinal: 1,
            session: Some(session),
            armed: Some(armed(payload, None)),
            record,
            settled: None,
        };
        let flight = super::crash::in_flight(&acts, &ledger, &[interrupted]);
        let missed = BTreeSet::from([gone.key]);
        let judged = (flight.clone().ok()).map(|flight| {
            let sessions = [(SESSION, acked)];
            misses(&ledger, &sessions, &missed, flight)
        });
        (flight, judged)
    };
    let hold = |acked: u64, flight: Value| {
        let mut record = held_record(payload, (1, 1), &[]);
        record.acked = acked;
        record.in_flight = serde_json::from_value(flight).unwrap();
        record
    };
    assert_eq!(
        judge(SESSION, Some(hold(acked, Value::Null))),
        (Ok(None), Some((1, 0))),
        "a hold's record with no act in flight and a row for each acknowledged act: the miss fails"
    );
    let named = json!({"op": "invalidate", "key": gone.key, "version": gone.version});
    assert_eq!(
        judge(SESSION, Some(hold(acked, named.clone()))),
        (flown.clone(), Some((0, 1))),
        "a hold's record that names the invalidation in flight: the miss passes"
    );
    // The owner counts an act behind its flight's end: a hold that names the invalidation in flight and
    // counts it as acknowledged too is one that no owner writes, and its cycle is no result.
    let (flight, judged) = judge(SESSION, Some(hold(acked + 1, named)));
    let refusal = flight.expect_err("a flight that the hold counts as acknowledged too");
    assert!(
        refusal.contains("in flight and counts") && judged.is_none(),
        "{refusal}"
    );
    assert_eq!(
        judge(SESSION, Some(hold(acked + 1, Value::Null))),
        (flown.clone(), Some((0, 1))),
        "an acknowledged act lacks its row, which the kill cost: the miss passes"
    );
    // A hold's record of the pattern's writer that names another act in flight than the pattern's first act
    // with no row places no act of the pattern: the cycle is no result, and the miss is excused by nothing.
    let fill = json!({"op": "fill", "key": gone.key, "version": gone.version});
    let elsewhere = json!({"op": "invalidate", "key": gone.key + 1, "version": gone.version});
    // The invalidation of that key at another version is another act than the one with no row.
    let versioned = json!({"op": "invalidate", "key": gone.key, "version": gone.version + 1});
    let other_version = format!(
        "the invalidate of key {} at version {} in flight",
        gone.key,
        gone.version + 1
    );
    for (flight, stated) in [
        (fill, "the fill of key"),
        (elsewhere, "the invalidate of key"),
        (versioned, other_version.as_str()),
    ] {
        for acked in [acked, acked + 1] {
            let (flight, judged) = judge(SESSION, Some(hold(acked, flight.clone())));
            let refusal = flight.expect_err("a flight that is not the pattern's next act");
            assert!(
                refusal.contains(stated) && refusal.contains("in flight") && judged.is_none(),
                "{refusal}"
            );
        }
    }
    let other = json!({"op": "fill", "key": gone.key, "version": gone.version});
    assert_eq!(
        judge(SESSION + 2, Some(hold(0, other.clone()))),
        (flown.clone(), Some((0, 1))),
        "a fill in flight at the hold of a session that wrote none of the pattern's rows names no act of the \
         pattern's writer: the miss passes as before"
    );
    let mut snapshot = hold(acked, other);
    (snapshot.instant, snapshot.ask) = ("asked".to_owned(), Some(1));
    assert_eq!(
        judge(SESSION, Some(snapshot)),
        (flown.clone(), Some((0, 1))),
        "an answer to an ask that names a fill in flight is older than the cut: the miss passes as before"
    );
    let mut answer = hold(acked, Value::Null);
    (answer.instant, answer.ask) = ("asked".to_owned(), Some(1));
    assert_eq!(
        judge(SESSION, Some(answer)),
        (flown.clone(), Some((0, 1))),
        "an answer to an ask is older than the cut: the miss passes"
    );
    assert_eq!(
        judge(SESSION, None),
        (flown.clone(), Some((0, 1))),
        "no record: the miss passes"
    );
    assert_eq!(
        judge(SESSION + 2, Some(hold(0, Value::Null))),
        (flown, Some((0, 1))),
        "the hold of a session that wrote none of the pattern's rows: the miss passes"
    );
    let writer = Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: Some(armed(payload, None)),
        record: Some(hold(acked, Value::Null)),
        settled: None,
    };
    let later = Interrupted {
        ordinal: 2,
        session: Some(SESSION + (1 << 32)),
        armed: None,
        record: None,
        settled: None,
    };
    assert_eq!(
        super::crash::in_flight(&acts, &ledger, &[writer, later]),
        Ok(None),
        "the hold's record of the start that wrote the pattern's rows rules the invalidation out behind a \
         later interruption too"
    );
}

/// The clauses of the refusal of an acknowledged invalidation that left no row, through `unplaced` over a
/// directory that holds no record. The ledger holds the pattern's first fills under one session, and the
/// pattern's next act is an invalidation. `unplaced` hands the refusal to its caller for the record of that
/// session, a hold's and an answer's alike, that counts one acknowledged act more than the rows, and for an
/// answer that names that invalidation in flight and counts it too. It hands none for another count, for a
/// hold's record that names that invalidation in flight, which `in_flight` refuses, for an answer that names
/// it in flight beside as many acknowledged acts as rows, for a record of a session that wrote none of the
/// pattern's rows, and for a session one row short of a fill.
#[test]
fn an_acknowledged_invalidation_with_no_row_is_refused_for_the_writer_s_record_one_act_above_its_rows_and_for_no_other()
 {
    let (payload, acts) = ("payload-write-outstanding", super::commands_tests::acts());
    let fills = acts.steps().take_while(|act| act.op == Op::Fill);
    let first: Vec<_> = fills
        .map(|act| (act.op, act.key, act.version, SESSION))
        .collect();
    let rows = first.len() as u64;
    let gone = acts
        .steps()
        .nth(first.len())
        .expect("an act behind the first fills");
    assert_eq!(gone.op, Op::Invalidate, "the pattern's first unwritten act");
    let judge = |ledger: &[(Op, u64, u64, u64)], starts: &[(u64, Record)]| {
        let interrupted = |(ordinal, (session, record)): (u64, &(u64, Record))| Interrupted {
            ordinal,
            session: Some(*session),
            armed: Some(armed(payload, None)),
            record: Some(record.clone()),
            settled: None,
        };
        let interrupted: Vec<_> = (1..).zip(starts).map(interrupted).collect();
        unplaced(
            Path::new("a-directory-with-no-record"),
            &acts,
            &rows_of(ledger),
            &interrupted,
        )
    };
    let hold = |acked: u64, flight: Value| {
        let mut record = held_record(payload, (1, 1), &[]);
        record.acked = acked;
        record.in_flight = serde_json::from_value(flight).unwrap();
        record
    };
    let answer = |acked: u64, flight: Value| {
        let mut record = hold(acked, flight);
        (record.instant, record.ask) = ("asked".to_owned(), Some(1));
        record
    };
    let named = json!({"op": "invalidate", "key": gone.key, "version": gone.version});
    let idle = Value::Null;
    for (record, row, words) in [
        (
            hold(rows + 1, idle.clone()),
            "a hold's record",
            "does not name as in flight",
        ),
        (
            answer(rows + 1, idle.clone()),
            "an answer to an ask",
            "does not name as in flight",
        ),
        (
            answer(rows + 1, named.clone()),
            "an answer that names the invalidation in flight",
            "names as in flight and counts as acknowledged too",
        ),
    ] {
        let refusal = judge(&first, &[(SESSION, record)]);
        let refusal = refusal.expect(row).expect(row);
        let counts = format!(
            "counts {} acknowledged acts beside the {rows} rows",
            rows + 1
        );
        assert!(
            refusal.contains(&counts)
                && refusal.contains(words)
                && refusal.contains("acknowledged an invalidation that left no row"),
            "{row} of the pattern's writer, one acknowledged act above its rows: {refusal}"
        );
    }
    let later = SESSION + (1 << 32);
    let short = &first[..first.len() - 1];
    let admitted = [
        (
            judge(&first, &[(SESSION, hold(rows, idle.clone()))]),
            "a hold's record with a row for each acknowledged act",
        ),
        (
            judge(&first, &[(SESSION, answer(rows, idle.clone()))]),
            "an answer with a row for each acknowledged act",
        ),
        (
            judge(&first, &[(SESSION, answer(rows + 2, idle.clone()))]),
            "an answer two acknowledged acts above its rows, which the rule on a session's rows refuses",
        ),
        (
            judge(&first, &[(SESSION, hold(rows + 1, named.clone()))]),
            "a hold's record that names the invalidation in flight, which `in_flight` refuses",
        ),
        (
            judge(&first, &[(SESSION, answer(rows, named))]),
            "an answer that names the invalidation in flight beside a row for each acknowledged act",
        ),
        (
            judge(
                &first,
                &[
                    (SESSION, answer(rows, idle.clone())),
                    (later, answer(1, idle.clone())),
                ],
            ),
            "a later session with no row, which wrote none of the pattern's rows, one act above them",
        ),
        (
            judge(short, &[(SESSION, answer(rows, idle))]),
            "a session one row short whose lacking act is a fill",
        ),
    ];
    for (judged, row) in admitted {
        assert_eq!(judged, Ok(None), "{row}");
    }
}

/// A connection that hands each fill on and ends the first invalidation as a call with no reply, which it
/// hands to no owner: the pattern's first act with no ledger row is then that invalidation.
struct Halting<C>(C);

impl<C: Call> Call for Halting<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        match request.op {
            Op::Invalidate => Err("the channel ended".to_owned()),
            _ => self.0.call(request),
        }
    }
}

/// `behind_a_halt` runs the first tenure of `cycle` over a fill that ends at the pattern's first invalidation,
/// which reaches no owner, and kills it. It runs `second` in the second tenure, which stops clean, and `third`
/// in a third tenure behind that stop. Each takes the count of the ledger's rows behind the fill, the session
/// they stand under and the invalidation that has no row, whose key is a filled key.
fn behind_a_halt<T: Send, U: Send>(
    cycle: &Cycle,
    second: impl FnOnce(usize, u64, super::super::cell::pattern::Act) -> T + Send,
    third: impl FnOnce(usize, u64, super::super::cell::pattern::Act) -> U + Send,
) -> (T, U) {
    let given = Given::default();
    let exercise = &cycle.exercise;
    let (base, dir) = (cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, sent, _) = tenure(cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let halting = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            commands::remote(exercise, acts, opening).map(Halting)
        };
        let mut out = Vec::new();
        let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
        let exit = filling(exercise, own_euid(), &given, halting, timing, &mut out);
        // A fill that ends at its halt waits for no settlement. The owner is asked until its record counts
        // each acknowledged fill as owed, so the kill lands behind the journal's write of each of them and
        // costs the recovery no fill but the one a case takes away.
        let held = Book::open(dir, &exercise.header()).unwrap();
        let (ledger, book) = held.expect("the ledger of the fill");
        drop(book);
        let counted = (ledger.lines.len() as u64, ledger.lines[0].session);
        let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
        settled((dir, base, 1), counted, timing).expect("each acknowledged fill is owed");
        kill.store(true, Ordering::Release);
        exit
    });
    assert_eq!(sent, 1, "the fill ended at its first invalidation");
    let ledger = cycle.ledger();
    let (rows, session) = (ledger.lines.len(), ledger.lines[0].session);
    let gone = cycle.acts.steps().nth(rows).expect("the act with no row");
    assert_eq!(
        (
            gone.op,
            filled(&ledger).iter().any(|(key, _)| *key == gone.key)
        ),
        (Op::Invalidate, true),
        "the pattern's first act with no ledger row is the invalidation of a filled key"
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (recovered, done, _) = tenure(cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        second(rows, session, gone)
    });
    assert_eq!(
        (recovered.open, &recovered.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{recovered:?}"
    );
    cycle.ended(2);
    let latest = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &latest);
    let (last, judged, _) = tenure(cycle, (&mut rig, &mut doubled), (3, &given), |_| {
        third(rows, session, gone)
    });
    assert_eq!(last.open, Opened::Warm, "{last:?}");
    (done, judged)
}

/// The flight that a hold's record of the pattern's writer names is held to the pattern's first act with no
/// ledger row, through `check`. Start 1 sends the pattern's first fills, each with its row, and is killed ahead
/// of the first invalidation; the check of start 2 reads a miss of that invalidation's key, whose fill start 1
/// owes. A hold's record with a fill in flight, or with that invalidation at another version in flight, makes
/// the cycle no result; a
/// record with a `get` in flight is refused by the check and by the reuse; and a hold's record with no act in
/// flight and one acknowledged act more than its rows makes the cycle no result too: that act is the
/// invalidation, which the owner acknowledged and which left no row.
#[test]
fn a_hold_s_record_with_another_act_in_flight_than_the_unwritten_invalidation_is_no_result_and_so_is_one_with_a_lost_row()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let payload = Instant::PayloadWrite;
    let judged = |rows: usize, session: u64, gone: super::super::cell::pattern::Act| {
        // Only a start that was armed holds, so the armed record of start 1 stands beside each hold's record.
        let armed = Given {
            instant: Some(payload),
            ..Given::default()
        };
        Armed::lodged(dir, base, 1, &armed).unwrap();
        let held = |acked: usize, flight: Value| {
            let mut record = held_record(payload.word(), (1, 1), &[]);
            (record.session, record.acked, record.owed) = (session, acked as u64, rows as u64);
            record.in_flight = serde_json::from_value(flight).unwrap();
            state::publish(dir, &record_name("instant", 1), line(&record).as_bytes()).unwrap();
            check_with(exercise, Some(gone.key), 2)
        };
        let flight = |op: &str| json!({"op": op, "key": gone.key, "version": gone.version});
        let filling = held(rows, flight("fill"));
        // The same act in an answer to an ask, which the reader refuses as it refuses it in a hold's record.
        let mut answer = held_record(payload.word(), (1, 1), &[]);
        (answer.instant, answer.ask) = (super::instants::ASKED.to_owned(), Some(1));
        (answer.session, answer.acked, answer.owed) = (session, rows as u64, rows as u64);
        answer.in_flight = serde_json::from_value(flight("get")).unwrap();
        state::publish(dir, &record_name("instant", 1), line(&answer).as_bytes()).unwrap();
        let answering = check_with(exercise, Some(gone.key), 2);
        let getting = held(rows, flight("get"));
        let made = Cell::new(false);
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            made.set(true);
            commands::remote(exercise, acts, opening)
        };
        let reused = reusing(exercise, own_euid(), connect, &mut clock_us);
        let lost = held(rows + 1, Value::Null);
        let idle = held(rows, Value::Null);
        let flown = held(rows, flight("invalidate"));
        // The same word and key at another version than the act with no row: another act.
        let other = json!({"op": "invalidate", "key": gone.key, "version": gone.version + 1});
        let versioned = held(rows, other);
        (
            (filling, versioned),
            [answering, getting],
            (reused, made.get()),
            lost,
            idle,
            flown,
        )
    };
    let (checked, ()) = behind_a_halt(&cycle, judged, |_, _, _| ());
    let ((filling, versioned), getting, reused, lost, idle, flown) = checked;
    let verdict = |(exit, result, _): &(i32, Value, Value)| {
        (*exit, result["ok"].as_bool(), result["reason_code"].clone())
    };
    let (exit, result, report) = &filling;
    assert_eq!(
        (*exit, result, result_of(report)),
        (1, &Value::Null, &Value::Null),
        "a fill in flight at the hold behind an unwritten invalidation: the cycle is no result: {report}"
    );
    let told = report["no_result"].as_str().unwrap_or_default();
    assert!(
        told.contains("states the fill of key") && told.contains("in flight"),
        "{report}"
    );
    let (exit, result, report) = &versioned;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (*exit, result, result_of(report)),
        (1, &Value::Null, &Value::Null),
        "the invalidation of that key at another version in flight at the hold names another act than the \
         one with no row: the cycle is no result: {report}"
    );
    assert!(
        told.contains("states the invalidate of key") && told.contains("at version"),
        "{report}"
    );
    for (exit, result, report) in &getting {
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!((*exit, result), (1, &Value::Null), "{report}");
        assert!(
            told.contains(
                "cell-instant.1 states an act in flight that is neither a fill nor an invalidation"
            ) && !told.contains("get"),
            "an answer's record and a hold's record that state a get in flight are refused alike, by a \
             refusal that names the record and none of its text: {report}"
        );
    }
    assert_eq!(
        reused,
        (2, false),
        "the reuse refuses the record that states a get in flight ahead of its connection"
    );
    let (exit, result, report) = &lost;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (*exit, result, result_of(report)),
        (1, &Value::Null, &Value::Null),
        "a hold's record that names no flight and counts one acknowledged act more than its rows: the \
         owner acknowledged the invalidation, which left no row, and the cycle is no result: {report}"
    );
    assert!(
        told.contains("acknowledged an invalidation that left no row"),
        "{report}"
    );
    assert_eq!(
        verdict(&idle),
        (0, Some(false), json!("check:missed-fill")),
        "the same miss behind an idle record fails: the excuse is the one thing that passed it: {}",
        idle.2
    );
    assert_eq!(
        (verdict(&flown).0, verdict(&flown).1),
        (0, Some(true)),
        "a hold's record that names that invalidation in flight keeps the excuse: {}",
        flown.2
    );
}

/// What the check of start 2 holds where the record of start 1 counts the pattern's first invalidation as
/// acknowledged and the ledger holds no row of it. `standing` is what the standing check printed over the
/// same recovery and `checked` what the crash's check gave; `rows` counts the ledger's rows, each of start
/// 1's session, and `key` is the invalidation's key. The premise: the recovery served every filled key, the
/// invalidation's among them, at the version that the invalidation covers, and the standing check passed.
/// Required: no `RESULT`, and the refusal's sentence with both counts and the key.
fn unrowed(
    standing: &(i32, String),
    (exit, result, report): &(i32, Value, Value),
    (rows, key): (usize, u64),
) {
    let stood = tagged(&standing.1, "RESULT").expect("the standing RESULT");
    assert_eq!(
        (standing.0, stood["ok"].as_bool(), &report["missed_fills"]),
        (0, Some(true), &json!(0)),
        "premise: the standing check passed a recovery that served each filled key: {}",
        standing.1
    );
    assert_eq!(
        (*exit, result, result_of(report)),
        (1, &Value::Null, &Value::Null),
        "the owner acknowledged the invalidation, which left no row, and the recovery serves the version \
         that it covers: the cycle is no result: {report}"
    );
    let told = report["no_result"].as_str().unwrap_or_default();
    let counts = format!(
        "counts {} acknowledged acts beside the {rows} rows of its session",
        rows + 1
    );
    let names =
        format!("the invalidation of key {key}, which that record does not name as in flight");
    assert!(
        told.contains(&counts)
            && told.contains(&names)
            && told.contains("acknowledged an invalidation that left no row"),
        "{report}"
    );
}

/// An acknowledged invalidation that left no row is no result where a hold's record states the count. Start 1
/// sends the pattern's first fills, each with its row, and is killed ahead of the first invalidation; its
/// hold's record names no act in flight and counts its rows and one more, so the act beyond the rows is that
/// invalidation. The recovery of start 2 serves the key's filled version, which the invalidation covers, and
/// the standing check passes it: the ledger holds no row for its rule on a hit to read.
#[test]
fn a_hold_s_count_one_above_its_rows_is_no_result_where_the_recovery_serves_the_version_that_the_unwritten_invalidation_covers()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let payload = Instant::PayloadWrite;
    let judged = |rows: usize, session: u64, gone: super::super::cell::pattern::Act| {
        // Only a start that was armed holds, so the armed record of start 1 stands beside the hold's record.
        let armed = Given {
            instant: Some(payload),
            ..Given::default()
        };
        Armed::lodged(dir, base, 1, &armed).unwrap();
        let mut record = held_record(payload.word(), (1, 1), &[]);
        (record.session, record.acked, record.owed) = (session, rows as u64 + 1, rows as u64);
        state::publish(dir, &record_name("instant", 1), line(&record).as_bytes()).unwrap();
        let standing = standing_check(exercise);
        (standing, check_with(exercise, None, 2), (rows, gone.key))
    };
    let ((standing, checked, placed), ()) = behind_a_halt(&cycle, judged, |_, _, _| ());
    unrowed(&standing, &checked, placed);
}

/// The same state where an owner's answer to an ask states the count, as the cycle of a kill leaves the record
/// of a fill that armed no instant. The answer that the fill of start 1 took counts each of its rows; with
/// one acknowledged act more, the act beyond the rows is the invalidation, and the cycle is no result over a
/// recovery that serves the version it covers.
#[test]
fn an_answer_s_count_one_above_its_rows_is_no_result_where_the_recovery_serves_the_version_that_the_unwritten_invalidation_covers()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let judged = |rows: usize, _: u64, gone: super::super::cell::pattern::Act| {
        let mut record = Record::read(dir, base, 1)
            .unwrap()
            .expect("the answer of start 1");
        assert_eq!(
            (
                record.ask.is_some(),
                record.acked,
                record.in_flight.is_none()
            ),
            (true, rows as u64, true),
            "premise: the fill's answer counts each row and names no act in flight"
        );
        record.acked += 1;
        state::publish(dir, &record_name("instant", 1), line(&record).as_bytes()).unwrap();
        let standing = standing_check(exercise);
        (standing, check_with(exercise, None, 2), (rows, gone.key))
    };
    let ((standing, checked, placed), ()) = behind_a_halt(&cycle, judged, |_, _, _| ());
    unrowed(&standing, &checked, placed);
}

/// A loss that the cycle read stands ahead of the refusal of an acknowledged invalidation that left no row.
/// Start 1 sends the pattern's first fills, each owed, and is killed ahead of the first invalidation; its
/// hold's record names no act in flight and counts its rows and one more. The recovery of start 2 misses the
/// invalidation's key, which the act beyond the rows excuses, and one more key, whose fill start 1 owes and
/// nothing invalidates. That miss fails the cycle with `check:missed-fill` at the check of start 2, and at
/// the check of start 3 as a miss that the reuse of start 2 recorded. With the invalidation's key missed
/// alone the cycle is no result, as the cases of the two counts above and of a count beside a reuse record
/// hold.
#[test]
fn an_owed_miss_fails_the_cycle_ahead_of_the_refusal_of_an_acknowledged_invalidation_that_left_no_row()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let payload = Instant::PayloadWrite;
    let direct = |rows: usize, session: u64, gone: super::super::cell::pattern::Act| {
        let armed = Given {
            instant: Some(payload),
            ..Given::default()
        };
        Armed::lodged(dir, base, 1, &armed).unwrap();
        let mut record = held_record(payload.word(), (1, 1), &[]);
        (record.session, record.acked, record.owed) = (session, rows as u64 + 1, rows as u64);
        state::publish(dir, &record_name("instant", 1), line(&record).as_bytes()).unwrap();
        let owed = first_filled(exercise);
        assert_ne!(
            owed, gone.key,
            "premise: a filled key other than the invalidation's"
        );
        // The recovery answers a miss for the invalidation's key and for the owed key.
        let missing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            let call = Changing {
                call,
                miss: Some(gone.key),
                other: None,
                sent: None,
            };
            Ok(Changing {
                call,
                miss: Some(owed),
                other: None,
                sent: None,
            })
        };
        let failed = check_over(exercise, missing, 2);
        let passed = reusing(exercise, own_euid(), missing, &mut clock_us);
        (failed, passed)
    };
    let carried_on =
        |_: usize, _: u64, _: super::super::cell::pattern::Act| check_with(exercise, None, 3);
    let ((failed, passed), carried) = behind_a_halt(&cycle, direct, carried_on);
    let (exit, result, report) = failed;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:missed-fill")),
        "the miss of an owed fill fails the cycle ahead of the refusal: {report}"
    );
    assert_eq!(
        (&report["missed_failing"], &report["missed_passing"]),
        (&json!(1), &json!(1)),
        "the owed key's miss fails and the invalidation's key is excused: {report}"
    );
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        (passed, tally.missed.len()),
        (0, 2),
        "the reuse of start 2 recorded both misses: {tally:?}"
    );
    let (exit, result, report) = carried;
    assert_eq!(
        (
            exit,
            result["ok"].as_bool(),
            &result["reason_code"],
            &report["missed_carried"]
        ),
        (0, Some(false), &json!("check:missed-fill"), &json!(1)),
        "the owed key's miss that the reuse of start 2 recorded fails the check of start 3: {report}"
    );
}

/// A reuse record of start 1 as a pass that failed at its first refill writes it: the pass read the first filled
/// key, met the pattern's bytes, or other bytes where `other` holds, and sent a refill that left no row. It
/// began behind the rows of the ledger's first session, the first tenure's, and states that count twice.
fn failed_pass(exercise: &Exercise, other: bool) -> Reused {
    let held = Book::open(&exercise.base.state, &exercise.header()).unwrap();
    let ledger = held.expect("the cycle's ledger").0;
    let (base, first) = (&exercise.base, filled(&ledger)[0].0);
    let tenure = ledger.lines[0].session;
    let rows = (ledger.lines.iter())
        .take_while(|line| line.session == tenure)
        .count();
    let met: &[u64] = if other { &[first] } else { &[] };
    let record = json!({
        "form": 1, "run": base.run, "cycle": base.cycle, "ordinal": 1, "earlier": null,
        "read": 1, "keys": [first], "exact": u64::from(!other), "other": met, "missed": [], "pass": [rows, rows],
        "ranges": 0, "covered": 0,
    });
    serde_json::from_value(record).unwrap()
}

/// A hold's count above its session's rows places no act where a command that refills left a record in that
/// tenure. Start 1 sends the pattern's first fills, each with its row, and is killed ahead of the first
/// invalidation, whose key holds a fill inside the owed count; its hold's record names no act in flight and
/// counts its rows and one more. With no reuse record and no check report at the ordinal of start 1 the count
/// places the invalidation, which the owner acknowledged and which left no row, and the cycle is no result,
/// on the direct path at the `check` of start 2 and on the carried path at the `check` of start 3, which
/// judges the miss that the reuse of start 2 recorded. A reuse record at the ordinal of start 1, as a pass that
/// failed at its first refill writes it, and a check report there, whatever either reads, make the cycle no
/// result on both paths: the acknowledgment beyond the rows can be that command's refill. A standing `check:1`
/// and a hit with other bytes in that reuse record keep their place ahead of the refusal.
#[test]
fn a_hold_s_count_above_its_rows_beside_a_reuse_record_or_a_check_report_of_its_tenure_is_no_result()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let (reuse, report) = (record_name("reuse", 1), record_name("check", 1));
    let (acts, payload) = (&cycle.acts, Instant::PayloadWrite);
    let direct = |rows: usize, session: u64, gone: super::super::cell::pattern::Act| {
        let armed = Given {
            instant: Some(payload),
            ..Given::default()
        };
        Armed::lodged(dir, base, 1, &armed).unwrap();
        let mut record = held_record(payload.word(), (1, 1), &[]);
        (record.session, record.acked, record.owed) = (session, rows as u64 + 1, rows as u64);
        state::publish(dir, &record_name("instant", 1), line(&record).as_bytes()).unwrap();
        let kept = check_with(exercise, Some(gone.key), 2);
        let planted = |record: &Reused| {
            state::publish(dir, &reuse, line(record).as_bytes()).unwrap();
        };
        planted(&failed_pass(exercise, false));
        let reused = check_with(exercise, Some(gone.key), 2);
        // The same record with a count that no pass writes, which the admission of a hit would refuse: the
        // record stands whatever it reads.
        let mut miscounted = failed_pass(exercise, false);
        miscounted.read += 3;
        planted(&miscounted);
        let unwritten = check_with(exercise, Some(gone.key), 2);
        // A standing failure of rule 1 beside the first record, and a hit with other bytes in the record.
        planted(&failed_pass(exercise, false));
        let stale = check_reading((exercise, acts), Standing::Other, || ());
        let text = state::read(dir, &record_name("check", 2)).unwrap();
        let stood = serde_json::from_str::<Value>(text.expect("the check report").trim_end());
        let stale = (stale, stood.unwrap());
        planted(&failed_pass(exercise, true));
        let met = check_with(exercise, Some(gone.key), 2);
        std::fs::remove_file(dir.join(&reuse)).unwrap();
        // A check report at the ordinal of start 1 in the place of the reuse record.
        carried(dir, "check", (2, 1));
        let checked = check_with(exercise, Some(gone.key), 2);
        std::fs::remove_file(dir.join(&report)).unwrap();
        // The reuse of start 2 reads a miss of the invalidation's key, behind the checks of its start.
        let missing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(Changing {
                call,
                miss: Some(gone.key),
                other: None,
                sent: None,
            })
        };
        let passed = reusing(exercise, own_euid(), missing, &mut clock_us);
        (kept, [reused, unwritten, checked], (stale, met), passed)
    };
    let carried_on = |_: usize, _: u64, _: super::super::cell::pattern::Act| {
        let kept = check_with(exercise, None, 3);
        state::publish(dir, &reuse, line(&failed_pass(exercise, false)).as_bytes()).unwrap();
        let reused = check_with(exercise, None, 3);
        std::fs::remove_file(dir.join(&reuse)).unwrap();
        carried(dir, "check", (3, 1));
        let checked = check_with(exercise, None, 3);
        (kept, [reused, checked])
    };
    let (direct, carried_on) = behind_a_halt(&cycle, direct, carried_on);
    let verdict = |(exit, result, _): &(i32, Value, Value)| {
        (*exit, result["ok"].as_bool(), result["reason_code"].clone())
    };
    let (kept, refused, (stale, met), passed) = direct;
    let (exit, result, report) = &kept;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (*exit, result, result_of(report)),
        (1, &Value::Null, &Value::Null),
        "no reuse record and no check report at the ordinal of start 1: the act beyond the rows is the \
         invalidation, acknowledged with no row, and the check of start 2 gives no result: {report}"
    );
    assert!(
        told.contains("acknowledged an invalidation that left no row"),
        "{report}"
    );
    let names = [
        "cell-reuse.1 stands",
        "cell-reuse.1 stands",
        "cell-check.1 stands",
    ];
    for ((exit, result, report), name) in refused.iter().zip(names) {
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (*exit, result, result_of(report), told.contains(name)),
            (1, &Value::Null, &Value::Null, true),
            "{name}, as a pass that failed at its first refill writes it, with a count that no pass \
             writes, and as a check report: the count of the hold places no act, and the check of start \
             2 gives no result: {report}"
        );
        assert!(
            told.contains("counts") && told.contains("names no act in flight"),
            "{report}"
        );
    }
    let ((exit, out), report) = stale;
    let result = tagged(&out, "RESULT").unwrap_or(Value::Null);
    let told = report["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            result["reason_code"].as_str(),
            told.contains("cell-reuse.1 stands")
        ),
        (0, Some("check:1"), true),
        "a standing failure of rule 1 keeps its place ahead of the refusal, which the report states: {report}"
    );
    assert_eq!(
        verdict(&met),
        (0, Some(false), json!("check:1")),
        "a hit with other bytes in the reuse record of start 1 keeps its place ahead of the refusal: {}",
        met.2
    );
    assert_eq!(
        passed, 0,
        "the reuse of start 2, whose session wrote no act of the pattern, is sent"
    );
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        tally.missed.len(),
        1,
        "the reuse of start 2 recorded its one miss: {tally:?}"
    );
    let (kept, refused) = carried_on;
    let (exit, result, report) = &kept;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (*exit, result, result_of(report)),
        (1, &Value::Null, &Value::Null),
        "no reuse record and no check report at the ordinal of start 1: the miss that the reuse of start 2 \
         recorded is judged by the records of start 1, whose count places an acknowledged invalidation \
         with no row, so the check of start 3 gives no result: {report}"
    );
    assert!(
        told.contains("cell-reuse.2")
            && told.contains("acknowledged an invalidation that left no row"),
        "{report}"
    );
    let names = ["cell-reuse.1 stands", "cell-check.1 stands"];
    for ((exit, result, report), name) in refused.iter().zip(names) {
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (
                *exit,
                result,
                result_of(report),
                told.contains(name) && told.contains("cell-reuse.2")
            ),
            (1, &Value::Null, &Value::Null, true),
            "{name}: the miss that the reuse of start 2 recorded is judged by the records of start 1, \
             whose count places no act, so the check of start 3 gives no result: {report}"
        );
    }
}

/// A hold's count above its rows places no act where the act that the ledger lacks is a fill, either. The
/// fill of start 1 ends at the pattern's sixth fill, which reaches no owner, and start 1 is killed; its hold's
/// record names no act in flight and counts its rows and one more as acknowledged and as owed. With no reuse
/// record at the ordinal of start 1 that count places the lacking fill as an owed one, and the miss of its
/// key at the check of start 2 reads `check:missed-fill`. With a reuse record there the acknowledgment
/// beyond the rows can be that pass's refill, and the cycle is no result in the place of that failure.
#[test]
fn a_hold_s_count_above_its_rows_beside_a_reuse_record_of_its_tenure_is_no_result_where_the_ledger_lacks_a_fill()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let halting = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(HaltingAt {
                call,
                op: Op::Fill,
                left: 6,
            })
        };
        let mut out = Vec::new();
        let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
        let exit = filling(exercise, own_euid(), &given, halting, timing, &mut out);
        // The owner is asked until its record counts each acknowledged fill as owed, so the kill costs the
        // recovery no fill but the one that reached no owner.
        let held = Book::open(dir, &exercise.header()).unwrap();
        let (ledger, book) = held.expect("the ledger of the fill");
        drop(book);
        let counted = (ledger.lines.len() as u64, ledger.lines[0].session);
        let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
        settled((dir, base, 1), counted, timing).expect("each acknowledged fill is owed");
        kill.store(true, Ordering::Release);
        exit
    });
    assert_eq!(sent, 1, "the fill ended at its sixth fill");
    let ledger = cycle.ledger();
    let (rows, session) = (ledger.lines.len() as u64, ledger.lines[0].session);
    let lacking = cycle.acts.steps().nth(ledger.lines.len());
    let lacking = lacking.expect("the act with no row");
    assert!(
        lacking.op == Op::Fill
            && rows == 5
            && filled(&ledger).iter().all(|(key, _)| *key != lacking.key),
        "premise: the ledger holds five rows and lacks the first fill of a key: {lacking:?}"
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, (owed, refused), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
            // Only a start that was armed holds, so the armed record of start 1 stands beside the hold's
            // record.
            let payload = Instant::PayloadWrite;
            let armed = Given {
                instant: Some(payload),
                ..Given::default()
            };
            Armed::lodged(dir, base, 1, &armed).unwrap();
            let mut record = held_record(payload.word(), (1, 1), &[]);
            (record.session, record.acked, record.owed) = (session, rows + 1, rows + 1);
            state::publish(dir, &record_name("instant", 1), line(&record).as_bytes()).unwrap();
            let owed = check_with(exercise, Some(lacking.key), 2);
            let pass = failed_pass(exercise, false);
            state::publish(dir, &record_name("reuse", 1), line(&pass).as_bytes()).unwrap();
            (owed, check_with(exercise, Some(lacking.key), 2))
        });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let (exit, result, report) = owed;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:missed-fill")),
        "no reuse record at the ordinal of start 1: the count places the lacking fill as owed, and the miss \
         of its key fails: {report}"
    );
    let (exit, result, report) = refused;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result, result_of(&report)),
        (1, &Value::Null, &Value::Null),
        "a reuse record at the ordinal of start 1: the acknowledgment beyond the rows can be its refill, \
         and the cycle is no result in the place of the missed fill: {report}"
    );
    assert!(
        told.contains("cell-reuse.1 stands") && told.contains("names no act in flight"),
        "{report}"
    );
}

/// A connection that hands each call on and ends the `left`th act of the kind `op` as a call with no reply,
/// which it hands to no owner: the pattern's first act with no ledger row is then that act.
struct HaltingAt<C> {
    call: C,
    op: Op,
    left: u64,
}

impl<C: Call> Call for HaltingAt<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        if request.op == self.op {
            self.left = self.left.saturating_sub(1);
            if self.left == 0 {
                return Err("the channel ended".to_owned());
            }
        }
        self.call.call(request)
    }
}

/// No command refills in the tenure of a fill that did not end whole. The fill of start 1 ends at the pattern's
/// first invalidation, and in a second cycle at the pattern's second fill, which reaches no owner, so the
/// ledger lacks an act of the pattern and holds rows of
/// start 1's session. A `reuse` and a `check` in that tenure each exit 2 ahead of their connection: the first
/// sends nothing and leaves no reuse record, and the second sends nothing, prints no line and leaves no report.
#[test]
fn a_reuse_and_a_check_in_the_tenure_of_a_fill_that_did_not_end_whole_exit_2_ahead_of_their_connection()
 {
    use super::super::cell::ledger::SCANNED;
    for (op, nth) in [(Op::Invalidate, 1), (Op::Fill, 2)] {
        let given = Given::default();
        let cycle = Cycle::new();
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (first, (filled, reused, checked, moved), _) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
                let halting = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    let call = commands::remote(exercise, acts, opening)?;
                    Ok(HaltingAt {
                        call,
                        op,
                        left: nth,
                    })
                };
                let mut out = Vec::new();
                let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
                let filled = filling(exercise, own_euid(), &given, halting, timing, &mut out);
                let (dialed, sent) = (Cell::new(0), RefCell::new(Vec::new()));
                let noting = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    dialed.set(dialed.get() + 1);
                    let call = commands::remote(exercise, acts, opening)?;
                    Ok(Changing {
                        call,
                        miss: None,
                        other: None,
                        sent: Some(&sent),
                    })
                };
                let reused = reusing(exercise, own_euid(), noting, &mut clock_us);
                let reused = (reused, dialed.get(), sent.borrow().len());
                let seen = Seen {
                    boot: None,
                    host_time: false,
                };
                let mut out = Vec::new();
                let seams = (commands::answering, noting);
                let held = exercise.clone();
                let exit = checking(
                    held,
                    (own_euid(), None),
                    &seen,
                    seams,
                    &mut clock_us,
                    &mut out,
                );
                let report = state::read(dir, &record_name("check", 1)).unwrap();
                let checked = (
                    exit,
                    out,
                    dialed.get(),
                    sent.borrow().len(),
                    report.is_some(),
                );
                let path = dir.join(LEDGER);
                let torn = move || {
                    let mut ledger = std::fs::OpenOptions::new().append(true).open(path).unwrap();
                    std::io::Write::write_all(&mut ledger, br#"{"seq":"#).unwrap();
                };
                SCANNED.with(|hook| *hook.borrow_mut() = Some(Box::new(torn)));
                let mut out = Vec::new();
                let seams = (commands::answering, noting);
                let held = exercise.clone();
                let exit = checking(
                    held,
                    (own_euid(), None),
                    &seen,
                    seams,
                    &mut clock_us,
                    &mut out,
                );
                let opened = SCANNED.with(|hook| hook.borrow_mut().take().is_none());
                let report = state::read(dir, &record_name("check", 1)).unwrap();
                let moved = (
                    (exit, out, dialed.get(), sent.borrow().len()),
                    (opened, report.is_some()),
                );
                (filled, reused, checked, moved)
            });
        assert_eq!(
            (filled, first.open),
            (1, Opened::Cold),
            "{op:?}: the fill ended at that act, behind a cold open: {first:?}"
        );
        let ledger = cycle.ledger();
        let session = ledger.lines[0].session;
        let lacking = cycle.acts.steps().nth(ledger.lines.len());
        assert!(
            lacking.is_some_and(|act| act.op == op)
                && ledger.lines.iter().all(|line| line.session == session),
            "{op:?}: the ledger lacks that act of the pattern, and each of its rows stands under the session \
             of start 1"
        );
        let stands = |kind: &str| state::read(dir, &record_name(kind, 1)).unwrap().is_some();
        assert_eq!(
            (reused, stands("reuse")),
            ((2, 0, 0), false),
            "{op:?}: the reuse exits 2 ahead of its connection, sends no request and leaves no reuse record"
        );
        assert_eq!(
            checked,
            (2, Vec::new(), 0, 0, false),
            "{op:?}: the check exits 2 ahead of its connection, sends no request, prints no line and leaves \
             no report"
        );
        assert_eq!(
            moved,
            ((2, Vec::new(), 0, 0), (true, false)),
            "{op:?}: the check whose first open of the ledger fails exits 2 ahead of its connection as well, \
             sends no request, prints no line and leaves no report"
        );
        cycle.ended(1);
        let dialed = Cell::new(0);
        let noting = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            dialed.set(dialed.get() + 1);
            commands::remote(exercise, acts, opening)
        };
        let seen = Seen {
            boot: None,
            host_time: false,
        };
        let mut out = Vec::new();
        let seams = (commands::answering, noting);
        let held = exercise.clone();
        let exit = checking(
            held,
            (own_euid(), None),
            &seen,
            seams,
            &mut clock_us,
            &mut out,
        );
        assert_eq!(
            (exit, out, dialed.get(), stands("check")),
            (1, Vec::new(), 0, false),
            "{op:?}: behind the end of the tenure's owner the check exits 1, as the standing check does \
             ahead of its open of the ledger"
        );
    }
}

/// The unterminated tail makes `Book::open` observable: opening the ledger would truncate the tail. An intact
/// tail verifies that `check` rejects the missing pattern record before opening the ledger.
#[test]
fn a_check_with_no_pattern_record_exits_2_behind_a_serving_owner_and_leaves_a_torn_ledger_as_it_stood()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (checked, torn, left), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            drop(Book::create(dir, &exercise.header()).unwrap());
            let path = dir.join(LEDGER);
            let mut tail = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            std::io::Write::write_all(&mut tail, br#"{"seq":0"#).unwrap();
            drop(tail);
            let torn = std::fs::read(&path).unwrap();
            let dialed = Cell::new(0);
            let noting = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                dialed.set(dialed.get() + 1);
                commands::remote(exercise, acts, opening)
            };
            let seen = Seen {
                boot: None,
                host_time: false,
            };
            let mut out = Vec::new();
            let seams = (commands::answering, noting);
            let held = exercise.clone();
            let exit = checking(
                held,
                (own_euid(), None),
                &seen,
                seams,
                &mut clock_us,
                &mut out,
            );
            let report = state::read(dir, &record_name("check", 1)).unwrap();
            let checked = (exit, out, dialed.get(), report.is_some());
            (checked, torn, std::fs::read(&path).unwrap())
        });
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_eq!(
        checked,
        (2, Vec::new(), 0, false),
        "the check behind a serving owner refuses a cycle that no fill gave a pattern record: it makes no \
         connection, prints no line and leaves no report"
    );
    assert!(
        torn.ends_with(br#"{"seq":0"#) && left == torn,
        "the refused check leaves each byte of the ledger, its unterminated tail among them, as it stood"
    );
}

/// A miss that an earlier recovery's reuse recorded under the invalidation in flight is carried to a later
/// `check` and passes there. Start 1 is killed ahead of the pattern's first invalidation, and its record, an
/// answer to an ask, counts each of its rows as owed. At start 2 the reuse reads a miss of that invalidation's
/// key and its record names it; start 2 stops clean. The `check` of start 3 judges the miss against the
/// records that start 2 stood behind: the invalidation may have been applied, so the miss passes and the
/// standing check's lines stand. Behind an idle hold's record of start 1, which rules the invalidation out,
/// the same recorded miss fails the cycle.
#[test]
fn a_miss_under_the_invalidation_in_flight_that_an_earlier_recovery_s_reuse_recorded_passes_the_check_behind_a_clean_stop()
 {
    use super::instants::LISTED;
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let payload = Instant::PayloadWrite;
    let stated = |record: &Record| {
        state::publish(dir, &record_name("instant", 1), line(record).as_bytes()).unwrap();
    };
    let recorded_by = |rows: usize, session: u64| {
        let mut record = held_record(payload.word(), (1, 1), &[]);
        (record.session, record.acked, record.owed) = (session, rows as u64, rows as u64);
        record
    };
    let reused = |rows: usize, session: u64, gone: super::super::cell::pattern::Act| {
        let mut answer = recorded_by(rows, session);
        (answer.instant, answer.ask) = (super::instants::ASKED.to_owned(), Some(1));
        stated(&answer);
        let missing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(Changing {
                call,
                miss: Some(gone.key),
                other: None,
                sent: None,
            })
        };
        let exit = reusing(exercise, own_euid(), missing, &mut clock_us);
        let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
        (exit, tally.missed == [gone.key])
    };
    let judged = |rows: usize, session: u64, gone: super::super::cell::pattern::Act| {
        let flown = (check(exercise), standing_check(exercise));
        // Only a start that was armed holds, so the armed record of start 1 stands beside the hold's record.
        let armed = Given {
            instant: Some(payload),
            ..Given::default()
        };
        Armed::lodged(dir, base, 1, &armed).unwrap();
        let idle = recorded_by(rows, session);
        stated(&idle);
        let failing = check_with(exercise, None, 3);
        // A hold's record of start 1 that states a fill in flight places no act of the pattern: the miss that
        // start 2 recorded is judged by no later check.
        let mut filling = idle.clone();
        let flight = json!({"op": "fill", "key": gone.key, "version": gone.version});
        filling.in_flight = serde_json::from_value(flight).unwrap();
        stated(&filling);
        let unplaced = check_with(exercise, None, 3);
        // The invalidation of that key at another version in flight names another act than the one with no
        // row, and places no act of the pattern either.
        let mut versioned = idle.clone();
        let flight = json!({"op": "invalidate", "key": gone.key, "version": gone.version + 1});
        versioned.in_flight = serde_json::from_value(flight).unwrap();
        stated(&versioned);
        let unplaced = [unplaced, check_with(exercise, None, 3)];
        // The rules that withhold a result at the recovery stand ahead of that judgment, over the recovery's
        // own reuse record. The hold's record names a range, and the reuse record of start 2 as one that
        // counts it: uncovered, the reuse left the recorded range uncovered; covered, that rule passes and the
        // next one refuses the flight.
        let mut ranged = filling.clone();
        ranged.ranges = vec![[4096, 8192]];
        stated(&ranged);
        let name = record_name("reuse", 2);
        let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
        let covering = [0, 1].map(|covered| {
            let mut counted = tally.clone();
            (counted.ranges, counted.covered) = (1, covered);
            state::publish(dir, &name, line(&counted).as_bytes()).unwrap();
            check_with(exercise, None, 3)
        });
        // The judgment of the carried miss reads the records of start 1 again, behind the read that admitted
        // the reuse record. `hooked` runs the check with `planted` published at the lookup numbered `at` of
        // the start that a start stands behind, and counts those lookups: with the records as they stand the
        // admission and the judgment make the same lookups, so the first lookup of the judgment follows
        // half of them.
        let lookups = Rc::new(Cell::new(0_usize));
        let hooked = |at: Option<usize>, planted: (String, String)| {
            lookups.set(0);
            let (seen, state_dir) = (Rc::clone(&lookups), dir.to_path_buf());
            let hook = move |reader: &str| {
                if reader != "earlier" {
                    return;
                }
                seen.set(seen.get() + 1);
                if Some(seen.get()) == at {
                    state::publish(&state_dir, &planted.0, planted.1.as_bytes()).unwrap();
                }
            };
            LISTED.with(|listed| *listed.borrow_mut() = Some(Box::new(hook)));
            let checked = check_with(exercise, None, 3);
            LISTED.with(|listed| listed.borrow_mut().take());
            checked
        };
        let stable = hooked(None, Default::default());
        let behind = lookups.get() / 2 + 1;
        assert_eq!(
            (lookups.get() % 2, stable.0),
            (0, 1),
            "the admission and the judgment each look the interrupted start up: {stable:?}"
        );
        // Between the two reads the hold's record of start 1 becomes one that names no range: the reuse
        // record, which counts one, is admitted against the first and not against the second.
        let swapped = hooked(Some(behind), (record_name("instant", 1), line(&idle)));
        // Between the two reads start 1 gains a clean end record: the judgment finds no interrupted start.
        stated(&ranged);
        let end = record_name("end", 1);
        let ended = end_record(base, 1, Ended::Clean);
        let emptied = hooked(Some(behind), (end.clone(), ended));
        std::fs::remove_file(dir.join(&end)).unwrap();
        let reread = (swapped, emptied);
        state::publish(dir, &name, line(&tally).as_bytes()).unwrap();
        // With no record of start 1 beside its armed record, the recovery's instant was not reached.
        std::fs::remove_file(dir.join(record_name("instant", 1))).unwrap();
        let unreached = check_with(exercise, None, 3);
        (flown, failing, (unplaced, covering, unreached, reread))
    };
    let (reused, ((flown, plain), (exit, result, report), withheld)) =
        behind_a_halt(&cycle, reused, judged);
    let (unplaced, covering, unreached, reread) = withheld;
    let whys = [
        "the reuse record counts 1 ranges, and the record of start 1 names 0",
        "show none that it stands behind",
    ];
    for ((exit, result, report), why) in <[_; 2]>::from(reread).into_iter().zip(whys) {
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (
                exit,
                &result,
                told.contains("cell-reuse.2") && told.contains(why)
            ),
            (1, &Value::Null, true),
            "{why}: the records of start 1 changed between the read that admitted the reuse record and the \
             read that its misses are judged by, and the miss is judged by neither: {report}"
        );
    }
    assert_eq!(
        reused,
        (0, true),
        "the reuse read a miss of the invalidation's key, and its record names it"
    );
    let standing = tagged(&plain.1, "RESULT").expect("the standing RESULT");
    assert_eq!(
        (&flown, plain.0, standing["ok"].as_bool()),
        (&plain, 0, Some(true)),
        "the recorded miss lies under the invalidation in flight: the standing check's exit and its lines, \
         byte for byte"
    );
    assert_eq!(
        (
            exit,
            result["ok"].as_bool(),
            &result["reason_code"],
            &report["missed_carried"]
        ),
        (0, Some(false), &json!("check:missed-fill"), &json!(1)),
        "an idle hold's record of start 1 rules the invalidation out, and the same recorded miss fails: \
         {report}"
    );
    let whys = ["states the fill of key", "states the invalidate of key"];
    for ((exit, result, report), why) in unplaced.into_iter().zip(whys) {
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (
                exit,
                &result,
                told.contains(why) && told.contains("at version")
            ),
            (1, &Value::Null, true),
            "a hold's record of start 1 with a fill in flight, or with the invalidation at another version \
             in flight: the recorded miss is not judged, and the cycle is no result: {report}"
        );
    }
    let whys = [
        "the reuse covers 0 of the 1 ranges that start 1 recorded",
        "states the fill of key",
    ];
    for ((exit, result, report), why) in covering.into_iter().zip(whys) {
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (exit, &result, told.contains(why)),
            (1, &Value::Null, true),
            "{why}: the recovery's own rules read its own reuse record ahead of the judgment of its \
             misses: {report}"
        );
    }
    let (exit, result, report) = unreached;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            &result,
            told.contains(
                "the reuse of start 2 recorded a miss that its own check could not judge"
            ),
            told.contains("was armed with")
        ),
        (1, &Value::Null, true, true),
        "an armed start 1 that left no record: the recovery's instant was not reached, which stands ahead \
         of what its session owes: {report}"
    );
}

#[test]
fn a_check_behind_a_refused_open_judges_the_cycle_under_the_session_its_adopted_owner_answers() {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let ((exit, out), report) = behind_a_kill(&cycle, || {
        let planted = later(exercise, (3, second_session(dir)), false);
        let name = record_name("open", 3);
        let open = state::read(dir, &name).unwrap().expect("the open record");
        let mut open: Value = serde_json::from_str(open.trim_end()).unwrap();
        (open["open"], open["reason_code"]) = ("refused".into(), "custody".into());
        (open["generation"], open["session"]) = (Value::Null, Value::Null);
        state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
        // A reuse record at the refused start, where no `reuse` publishes one: it names the interrupted start
        // and a hit with other bytes at a filled key, and the check passes it over ahead of its read. Its first
        // count is the largest one, behind each row, so no row count keeps the key from being one that its pass
        // read: the place alone decides.
        let key = first_filled(exercise);
        let hit = json!({
            "form": 1, "run": exercise.base.run, "cycle": exercise.base.cycle, "ordinal": 3,
            "earlier": 2, "read": 1, "keys": [key], "exact": 0, "other": [key], "missed": [], "pass": [u64::MAX, u64::MAX],
            "ranges": 0, "covered": 0,
        });
        let hit: Reused = serde_json::from_value(hit).unwrap();
        let reuse = record_name("reuse", 3);
        state::publish(dir, &reuse, line(&hit).as_bytes()).unwrap();
        let checked = check(exercise);
        let report = state::read(dir, &record_name("check", 3)).unwrap();
        for name in planted.iter().chain([&record_name("check", 3), &reuse]) {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        (checked, report)
    });
    let report: Value = serde_json::from_str(report.expect("the report").trim_end()).unwrap();
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    assert_eq!(
        (exit, result["ok"].as_bool(), result["reason_code"].as_str()),
        (0, Some(false), Some("check:open")),
        "the owner that answers behind a refused open is the judged start's: {out} {report}"
    );
    assert_eq!(
        (
            &report["interrupted"],
            &report["no_result"],
            result_of(&report)
        ),
        (&json!(2), &Value::Null, &result),
        "the report of the refused start holds the crash's members: {report}"
    );
}

#[test]
fn a_fill_behind_a_standing_pattern_reaches_the_owner_of_the_next_generation_alone() {
    use super::super::cell::replace::{Change, GENERATION, Report, Side, change_record};
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
        fill(exercise, &given)
    });
    assert_eq!(sent, (0, String::new()), "premise: the first pattern");
    opening_from(exercise, 1, (2, (2 << 32) | 2), false);
    let name = record_name("open", 2);
    let open = state::read(dir, &name).unwrap().expect("the open record");
    let mut open: Value = serde_json::from_str(open.trim_end()).unwrap();
    open["generation"] = 2.into();
    state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
    let filled = |event: Event, answers: bool| {
        let reached = Cell::new(false);
        let connect = |_: &Exercise, _: &Acts, _: &Opening| {
            reached.set(true);
            answers
                .then_some(Unanswered)
                .ok_or_else(|| "no owner listens".to_owned())
        };
        let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
        let exercise = Exercise {
            event,
            ..exercise.clone()
        };
        let mut out = Vec::new();
        let exit = filling(&exercise, own_euid(), &given, connect, timing, &mut out);
        (exit, reached.get())
    };
    let next = [Event::Replace, Event::Return];
    let refused = |what: &str| {
        for event in next {
            assert_eq!(filled(event, true), (2, false), "{event:?}: {what}");
        }
    };
    refused("no generation record");
    let side = |serial: &str, generation, attempts| Side {
        serial: serial.to_owned(),
        generation,
        owner: 1,
        attempts,
    };
    let change = Change {
        former: side("vol0a", 1, 1),
        successor: side("vol0b", 2, 0),
        report: Report::Harness,
    };
    let line = change_record(base, 2, &change);
    state::publish(dir, &record_name(GENERATION, 2), line.as_bytes()).unwrap();
    assert_eq!(filled(Event::Plain, true), (2, false), "another event");
    let claim = dir.join("cell-second-fill.2");
    for _ in 0..2 {
        assert_eq!(
            filled(Event::Replace, false),
            (1, true),
            "an owner that listens no more"
        );
        assert!(
            !claim.exists(),
            "a fill that connected to nobody can run again"
        );
    }
    let ledger = std::fs::read(dir.join(LEDGER)).unwrap();
    assert_eq!(
        filled(Event::Replace, true),
        (1, true),
        "a first act with no reply"
    );
    assert!(
        std::fs::read(dir.join(LEDGER)).unwrap() == ledger,
        "premise: no row"
    );
    refused("a second fill connected ahead");
    std::fs::remove_file(claim).unwrap();
    let header = ledger
        .split_inclusive(|byte| *byte == b'\n')
        .next()
        .unwrap();
    std::fs::write(dir.join(LEDGER), header).unwrap();
    refused("a ledger with no act");
    std::fs::remove_file(dir.join(LEDGER)).unwrap();
    refused("no ledger");
    assert_eq!(
        filled(Event::Plain, true),
        (2, false),
        "no ledger under another event"
    );
    std::fs::remove_file(dir.join(record_name(GENERATION, 2))).unwrap();
    refused("no ledger and no generation record");
}

struct Unanswered;

impl super::super::cell::channel::Call for Unanswered {
    fn call(
        &mut self,
        _: super::super::cell::ops::Request,
    ) -> Result<super::super::cell::channel::Reply, String> {
        Err("no reply".to_owned())
    }
}

/// What [`returned`] returns: the exit and the lines of its two checks, and the reader's read of the planted
/// record.
type Returned = ([(i32, String); 2], Result<Option<Reused>, String>);

/// `returned` runs the `check` of a judged start whose open was refused as superseded, under the event `return`,
/// with a verdict of the standing check that holds. Start 1 fills and is killed. Start 2 is a former owner's
/// return: its open record reads refused with the reason of a superseded recovery, and no owner listens, so the
/// standing check reads no hit and its verdict holds. It returns the exit and the lines of that `check` with no
/// reuse record at start 2, then with `planted` there, the text of a record for the first filled key, and
/// how the reader of a reuse record reads that text.
fn returned(planted: impl FnOnce(&Exercise, u64) -> String) -> Returned {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(
        sent,
        (0, String::new()),
        "the fill behind which the kill lands"
    );
    opening_from(exercise, 1, (2, cycle.ledger().lines[0].session), false);
    let name = record_name("open", 2);
    let open = state::read(dir, &name).unwrap().expect("the open record");
    let mut open: Value = serde_json::from_str(open.trim_end()).unwrap();
    let superseded = super::super::cell::binding::WAITS.to_owned();
    (open["open"], open["reason_code"]) = ("refused".into(), superseded.as_str().into());
    (open["generation"], open["session"]) = (Value::Null, Value::Null);
    state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
    let returning = Exercise {
        event: Event::Return,
        ..exercise.clone()
    };
    let check = || {
        let seen = Seen {
            boot: None,
            host_time: false,
        };
        let mut out = Vec::new();
        let seams = (|_: &Path| Ok(false), commands::remote);
        let held = returning.clone();
        let exit = checking(
            held,
            (own_euid(), None),
            &seen,
            seams,
            &mut clock_us,
            &mut out,
        );
        (exit, String::from_utf8(out).unwrap())
    };
    let whole = check();
    let result = tagged(&whole.1, "RESULT").expect("a RESULT line");
    assert_eq!(
        (
            whole.0,
            result["ok"].as_bool(),
            result["open"].as_str(),
            result["reason_code"].as_str()
        ),
        (0, Some(true), Some("refused"), Some(superseded.as_str())),
        "a return that was refused as superseded and serves no hit: the standing verdict holds: {}",
        whole.1
    );
    let text = planted(exercise, first_filled(exercise));
    state::publish(dir, &record_name("reuse", 2), text.as_bytes()).unwrap();
    let read = recorded(dir, "reuse", 2, base);
    ([whole, check()], read)
}

/// A reuse record at a judged start whose open was refused counts for no rule of its `check`, also where the
/// standing verdict holds: `reuse` publishes behind an accepted open alone. The record is well formed, names
/// the interrupted start and a hit with other bytes at a filled key, and the `check` of the return that was
/// refused as superseded prints the lines it prints with no record there. The record's first count is the
/// largest one, behind each row of the ledger, so no row count keeps the key from being one that its pass read.
#[test]
fn a_hit_in_a_reuse_record_at_a_return_that_was_refused_as_superseded_leaves_a_verdict_that_holds()
{
    let ([whole, checked], read) = returned(|exercise, key| {
        let hit = json!({
            "form": 1, "run": exercise.base.run, "cycle": exercise.base.cycle, "ordinal": 2,
            "earlier": 1, "read": 1, "keys": [key], "exact": 0, "other": [key], "missed": [], "pass": [u64::MAX, u64::MAX],
            "ranges": 0, "covered": 0,
        });
        line(&serde_json::from_value::<Reused>(hit).unwrap())
    });
    let read = read
        .expect("a record that reads")
        .expect("the planted record");
    assert_eq!(
        (read.other.len(), read.earlier),
        (1, Some(1)),
        "the planted record reads as a reuse record of start 2 that names a hit with other bytes: {read:?}"
    );
    assert_eq!(
        checked, whole,
        "the record at the refused start is passed over ahead of its read: the exit and the lines of the \
         check with no record there, byte for byte"
    );
}

/// The same start with a record that has no member `keys`, which the reader of a reuse record refuses: the
/// `check` passes it over ahead of its read, so the refusal of its text withholds no result.
#[test]
fn a_reuse_record_with_no_keys_at_a_return_that_was_refused_as_superseded_is_passed_over_unread() {
    let ([whole, checked], read) = returned(|exercise, key| {
        let unlisted = json!({
            "form": 1, "run": exercise.base.run, "cycle": exercise.base.cycle, "ordinal": 2,
            "earlier": 1, "read": 1, "exact": 0, "other": [key], "missed": [],
            "ranges": 0, "covered": 0,
        });
        format!("{unlisted}\n")
    });
    let refusal = read.expect_err("a record with no member `keys` is no reuse record");
    assert!(refusal.contains("cell-reuse.2"), "{refusal}");
    assert_eq!(
        checked, whole,
        "the record at the refused start is passed over ahead of its read: the exit and the lines of the \
         check with no record there, byte for byte"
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
    assert_eq!(*result_of(&report), Value::Null);
}

#[test]
fn a_last_start_behind_a_clean_stop_and_an_entered_start_with_no_open_stands_behind_no_interruption()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let listed = |last: u64| {
        let (_, opening) = last_open(exercise, &exercise.snapshot().unwrap()).unwrap();
        let all = Interrupted::all(dir, base, (last, &opening)).unwrap();
        all.iter().map(|start| start.ordinal).collect::<Vec<u64>>()
    };
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, filled, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let filled = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        filled
    });
    assert_eq!(
        filled,
        (0, String::new()),
        "the fill behind which the kill lands"
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, older, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| listed(2));
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    assert_eq!(older, [1], "start 2 stands behind the killed start 1");
    cycle.ended(2);
    cycle.started(3, &given);
    let latest = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &latest);
    let both = || (standing_check(exercise), check(exercise));
    let (fourth, (all, (plain, tapped)), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (4, &given), |_| {
            (listed(4), both())
        });
    assert_eq!(fourth.open, Opened::Warm, "{fourth:?}");
    assert_eq!(
        all,
        Vec::<u64>::new(),
        "the latest accepted open ahead of start 4 ended in a clean stop and start 3 entered with no \
         open: the interruption of start 1 lies ahead of that stop and is none of start 4's"
    );
    assert_eq!(plain.0, 0, "{}", plain.1);
    assert_eq!(
        tapped, plain,
        "the check of start 4 prints the standing check's exit and its lines, byte for byte"
    );
    let report = cycle.report(4);
    assert_eq!(
        (report.get("interrupted"), report.get("no_result")),
        (None, None),
        "the report of start 4 holds no member of the crash: {report}"
    );
}

/// A hit with other bytes that an earlier recovery's `reuse` recorded fails the check of a later start that
/// stands behind a clean stop and was given no instant: `check` reads the reuse records of the cycle ahead of
/// its pass-through of the standing check's lines. The same history under a reuse record that names no key
/// passes those lines through.
#[test]
fn a_hit_with_other_bytes_in_an_earlier_recovery_s_reuse_record_fails_the_check_of_a_start_behind_a_clean_stop()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(
        sent,
        (0, String::new()),
        "the fill behind which the kill lands"
    );
    let (key, _) = filled(&cycle.ledger())[0];
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, (exact, whole, met), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
            let changing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(Changing {
                    call,
                    miss: None,
                    other: Some(key),
                    sent: None,
                })
            };
            let exact = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            let whole: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
            unreserved(dir, 2);
            let met = reusing(exercise, own_euid(), changing, &mut clock_us);
            (exact, whole, met)
        });
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        ((exact, whole.other.is_empty()), (met, &tally.other)),
        ((0, true), (0, &vec![key])),
        "the recovery's first reuse met the pattern's bytes at every key it read, and its second met other \
         bytes at one: {whole:?} {tally:?}"
    );
    cycle.ended(2);
    let latest = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &latest);
    let (third, (failed, plain, tapped), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
            let failed = check_with(exercise, None, 3);
            let name = record_name("reuse", 2);
            state::publish(dir, &name, line(&whole).as_bytes()).unwrap();
            (failed, standing_check(exercise), check(exercise))
        });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    let (exit, result, report) = failed;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:1")),
        "start 3 stands behind the clean stop of start 2, whose reuse record names a hit with other bytes: \
         {report}"
    );
    assert_eq!(
        (result_of(&report), report.get("interrupted")),
        (&result, None),
        "the report holds the printed result and no member of the crash's rules: {report}"
    );
    let refused = report["refused"].as_str().unwrap_or_default();
    assert!(
        refused.contains("start 3 stands behind no interrupted start"),
        "{report}"
    );
    assert_eq!(plain.0, 0, "{}", plain.1);
    let standing = tagged(&plain.1, "RESULT").expect("the standing RESULT");
    assert_eq!(standing["ok"].as_bool(), Some(true), "{}", plain.1);
    assert_eq!(
        tapped, plain,
        "the same history under a reuse record that names no key: the standing check's exit and its lines, \
         byte for byte"
    );
    let report = cycle.report(3);
    assert_eq!(
        (
            report.get("interrupted"),
            report.get("no_result"),
            report.get("refused")
        ),
        (None, None, None),
        "the report of the start that passed through holds no member of the crash: {report}"
    );
}

/// A listing of the cycle's reuse records that fails is a refusal of the judgment also for a start that stands
/// behind a clean stop and was given no instant: `check` passes the standing check's lines through only where
/// the listing read and names no hit. Here the record of the second start names a hit with other bytes, and an
/// entry under the reuse records' name that holds no ordinal stands beside it. With the listing whole the same
/// history fails with `check:1`.
#[test]
fn a_listing_of_the_reuse_records_that_fails_is_no_result_for_a_start_behind_a_clean_stop() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(
        sent,
        (0, String::new()),
        "the fill behind which the kill lands"
    );
    let (key, _) = filled(&cycle.ledger())[0];
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, met, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        let changing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(Changing {
                call,
                miss: None,
                other: Some(key),
                sent: None,
            })
        };
        reusing(exercise, own_euid(), changing, &mut clock_us)
    });
    assert_eq!(
        (second.open, &second.stopped, met),
        (Opened::Warm, &Stopped::Clean, 0),
        "the recovery's reuse met other bytes at one key: {second:?}"
    );
    cycle.ended(2);
    let latest = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &latest);
    let stray = dir.join("cell-reuse.x");
    let (third, (unlisted, listed), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
            std::fs::write(&stray, b"{}\n").unwrap();
            let unlisted = check_with(exercise, None, 3);
            std::fs::remove_file(&stray).unwrap();
            (unlisted, check_with(exercise, None, 3))
        });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    let (exit, result, report) = unlisted;
    assert_eq!(
        (exit, &result, result_of(&report)),
        (1, &Value::Null, &Value::Null),
        "the reuse records cannot be listed, so the hit that the record of start 2 names is not read: {report}"
    );
    let why = report["no_result"].as_str().unwrap_or_default();
    assert!(why.contains("the reuse records: InvalidData"), "{report}");
    let (exit, result, report) = listed;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:1")),
        "with the listing whole the hit with other bytes fails the cycle, as before: {report}"
    );
}

/// The reuse records of a cycle read as three: a proven hit, no hit, and evidence that was not read. Start 1 is
/// killed behind its fill, the reuse of start 2 meets other bytes at one key, start 2 stops clean, and start 3
/// was given no instant. A record of start 2 that was read and that the admission refuses, while it names the
/// hit, is unread evidence: the cycle is no result, and it fails on no refused record's hit.
/// A listed record that leaves its name ahead of its read is named as unread beside a miss that another record
/// proves. One whose bytes cannot be read,
/// and a record that names a key with other bytes while a record of its interrupted start cannot be read each
/// leave the cycle no result. A record that proves a hit beside one that cannot be read fails the cycle.
#[test]
fn a_reuse_record_whose_evidence_is_not_read_is_no_result_unless_another_record_proves_a_hit() {
    use super::instants::LISTED;
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(
        sent,
        (0, String::new()),
        "the fill behind which the kill lands"
    );
    let key = first_filled(exercise);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, met, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        reuse_meeting(exercise, Some(key))
    });
    assert_eq!(
        (second.open, &second.stopped, met),
        (Opened::Warm, &Stopped::Clean, 0),
        "the recovery's reuse met other bytes at one key: {second:?}"
    );
    cycle.ended(2);
    let (second, third) = (record_name("reuse", 2), record_name("reuse", 3));
    let instant = record_name("instant", 1);
    let latest = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &latest);
    let (opened, checks, _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
        let kept = state::read(dir, &second).unwrap();
        let kept = kept.expect("the reuse record of start 2");
        // The record names a range, and the record of start 1 names none: the admission refuses it.
        let mut ranged: Reused = serde_json::from_str(kept.trim_end()).unwrap();
        ranged.ranges = 1;
        state::publish(dir, &second, line(&ranged).as_bytes()).unwrap();
        let unadmitted = check_with(exercise, None, 3);
        // The reuse record of start 3, which names no hit, leaves its name between the listing of the reuse
        // records and its read: in the lookup of the start that start 1 stands behind, which the scan makes
        // for the record of start 1 ahead of its read of the record of start 3. The record of start 1 names
        // the miss of the first filled key, which that start's own session filled, and the record of start 2
        // names nothing here.
        let ledger = Book::open(dir, &exercise.header()).unwrap();
        let ledger = ledger.expect("the cycle's ledger").0;
        let keys: Vec<u64> = filled(&ledger).into_iter().map(|(key, _)| key).collect();
        let missing = json!({
            "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1, "earlier": null, "read": keys.len(),
            "keys": keys, "exact": keys.len() - 1, "other": [], "missed": [key], "ranges": 0, "covered": 0,
            "pass": [ledger.lines.len(), ledger.lines.len()],
        });
        let missing: Reused = serde_json::from_value(missing).unwrap();
        let first = record_name("reuse", 1);
        state::publish(dir, &first, line(&missing).as_bytes()).unwrap();
        let mut silent: Reused = serde_json::from_str(kept.trim_end()).unwrap();
        (silent.other, silent.exact) = (Vec::new(), silent.read);
        state::publish(dir, &second, line(&silent).as_bytes()).unwrap();
        let stands = reuse_meeting(exercise, None);
        let gone = dir.join(&third);
        let leaving = move |reader: &str| {
            if reader == "earlier" {
                let _ = std::fs::remove_file(&gone);
            }
        };
        LISTED.with(|listed| *listed.borrow_mut() = Some(Box::new(leaving)));
        let absent = check_with(exercise, None, 3);
        LISTED.with(|listed| listed.borrow_mut().take());
        std::fs::remove_file(dir.join(&first)).unwrap();
        // The record of start 2 holds bytes that are no text: its read fails behind a listing that reads.
        std::fs::write(dir.join(&second), [0xff, b'\n']).unwrap();
        let unread = check_with(exercise, None, 3);
        // Beside it the reuse of start 3 meets other bytes, and its record is the start's own.
        unreserved(dir, 3);
        let hit = reuse_meeting(exercise, Some(key));
        let proven = check_with(exercise, None, 3);
        std::fs::remove_file(dir.join(&third)).unwrap();
        // The record of start 2 as its reuse wrote it, which names the hit, and the owner's record of start 1,
        // the start it stands behind, as bytes that are no text.
        state::publish(dir, &second, kept.as_bytes()).unwrap();
        std::fs::write(dir.join(&instant), [0xff, b'\n']).unwrap();
        let unfound = check_with(exercise, None, 3);
        // The same record with a key that the exercise does not hold in its list: the lookup of the start it
        // stands behind fails first, and the record is not passed over as one that names no hit.
        let mut beyond: Reused = serde_json::from_str(kept.trim_end()).unwrap();
        beyond.keys.push(KEYS);
        state::publish(dir, &second, line(&beyond).as_bytes()).unwrap();
        let unfound = [unfound, check_with(exercise, None, 3)];
        (unadmitted, (stands, absent), unread, (hit, proven), unfound)
    });
    assert_eq!(opened.open, Opened::Warm, "{opened:?}");
    let (unadmitted, (stands, absent), unread, (hit, proven), unfound) = checks;
    let refused = |(exit, result, report): &(i32, Value, Value), why: &str| {
        assert_eq!(
            (*exit, result, result_of(report)),
            (1, &Value::Null, &Value::Null),
            "{why}: no RESULT: {report}"
        );
        let told = report["no_result"].as_str().unwrap_or_default();
        assert!(told.contains(why), "{why}: {report}");
    };
    refused(
        &unadmitted,
        "cell-reuse.2: the reuse record counts 1 ranges, and the record of start 1 names 0",
    );
    assert_eq!(stands, 0, "the reuse of start 3, which met no other bytes");
    let (exit, result, report) = absent;
    let named = report["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            &result["reason_code"],
            named.contains("cell-reuse.3 left its name behind the listing of the reuse records")
        ),
        (0, &json!("check:missed-fill"), true),
        "the record that left its name is unread evidence, and the report names it beside the miss that the \
         record of start 1 proves: {report}"
    );
    refused(&unread, "cell-reuse.2: InvalidData");
    let (exit, result, report) = proven;
    assert_eq!(
        (hit, exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, 0, Some(false), &json!("check:1")),
        "a record that proves a hit fails the cycle beside one that cannot be read: {report}"
    );
    for unfound in &unfound {
        refused(unfound, "cell-instant.1: InvalidData");
    }
}

/// A reuse record counts only at a start whose open was accepted. Start 2 fills and is killed, and start 5 opens
/// warm behind it. The open of start 1, ahead of the first accepted start, and of start 3, between the two
/// accepted starts, was refused, and ordinal 4 holds no open record. A well-formed reuse record at each of the
/// three names a key with other bytes, with the earlier start and the counts that a `reuse` at that place
/// would write. At the two refused starts it leaves the check of start 5 with the verdict it has without the
/// record. At ordinal 4 it shows a start that served and lost its open record, so the cycle has no verdict and the
/// words name that record; with no `pass` it states no service and changes nothing there. The first count of each
/// is the largest one, behind each row of the ledger, so the place of the record alone decides.
#[test]
fn a_reuse_record_at_a_refused_start_changes_no_verdict_and_at_an_ordinal_with_no_open_record_gives_no_result()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(
        (first.open, sent),
        (Opened::Cold, (0, String::new())),
        "the fill of start 2, behind which the kill lands: {first:?}"
    );
    let (key, session) = (first_filled(exercise), second_session(dir));
    for refused in [1, 3] {
        opening_from(exercise, 2, (refused, session), false);
        refuse(dir, refused);
    }
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (last, (whole, planted), _) = tenure(&cycle, (&mut rig, &mut doubled), (5, &given), |_| {
        let whole = check_with(exercise, None, 5);
        let places = [
            (1, None, true),
            (3, Some(2), true),
            (4, Some(2), true),
            (4, Some(2), false),
        ];
        let planted = places.map(|(ordinal, earlier, passes): (u64, Option<u64>, bool)| {
            let record = json!({
                "form": 1, "run": base.run, "cycle": base.cycle, "ordinal": ordinal,
                "earlier": earlier, "read": 1, "keys": [key], "exact": 0, "other": [key], "missed": [], "pass": [u64::MAX, u64::MAX],
                "ranges": 0, "covered": 0,
            });
            let record: Reused = serde_json::from_value(record).unwrap();
            let record = match passes {
                true => line(&record),
                false => line(&record).replace(&format!(",\"pass\":[{0},{0}]", u64::MAX), ""),
            };
            assert_eq!(record.contains("pass"), passes, "{record}");
            let name = record_name("reuse", ordinal);
            state::publish(dir, &name, record.as_bytes()).unwrap();
            let checked = check_with(exercise, None, 5);
            std::fs::remove_file(dir.join(&name)).unwrap();
            ((ordinal, passes), checked)
        });
        (whole, planted)
    });
    assert_eq!(last.open, Opened::Warm, "{last:?}");
    let verdict = |(exit, result, report): &(i32, Value, Value)| {
        let stated = ["ok", "reason_code"].map(|member| result[member].clone());
        (*exit, stated, report["interrupted"].clone())
    };
    assert_eq!(
        verdict(&whole),
        (0, [json!(true), json!("opened warm")], json!(2)),
        "the cycle with no reuse record: every key is served behind the kill of start 2: {}",
        whole.2
    );
    for (ordinal, checked) in &planted {
        if *ordinal == (4, true) {
            let told = checked.2["no_result"].as_str().unwrap_or_default();
            assert_eq!((checked.0, &checked.1), (1, &Value::Null), "{}", checked.2);
            assert!(
                told.contains("cell-reuse.4 stands and cell-open.4 is missing"),
                "{told}"
            );
            continue;
        }
        assert_eq!(
            verdict(checked),
            verdict(&whole),
            "a reuse record at {ordinal:?}, which is no accepted start of the cycle: {}",
            checked.2
        );
    }
}

/// A miss of an owed fill that the reuse of a recovery recorded fails the cycle also where the key is served at
/// the check. Start 1 fills and is killed with every act owed. At start 2 the reuse reads a miss of one filled
/// key and its record names the key; the standing check then reads the pattern's bytes at every key. The same
/// recorded miss is counted and the cycle is no result where the record of start 1 counts no act as owed.
#[test]
fn an_owed_miss_that_the_reuse_record_holds_fails_the_check_where_the_key_is_served_at_its_read() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(
        sent,
        (0, String::new()),
        "the fill behind which the kill lands"
    );
    let key = first_filled(exercise);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, (reused, owed, unowed), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
            let missing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(Changing {
                    call,
                    miss: Some(key),
                    other: None,
                    sent: None,
                })
            };
            let reused = reusing(exercise, own_euid(), missing, &mut clock_us);
            let owed = check_with(exercise, None, 2);
            let record = Record::read(dir, base, 1).unwrap();
            let mut record = record.expect("the answer to the fill's ask");
            record.owed = 0;
            state::publish(dir, &record_name("instant", 1), line(&record).as_bytes()).unwrap();
            (reused, owed, check_with(exercise, None, 2))
        });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        (reused, &tally.missed, tally.other.is_empty()),
        (0, &vec![key], true),
        "the reuse read a miss of the key and its record names it: {tally:?}"
    );
    let counts = |report: &Value| {
        [
            "missed_fills",
            "missed_noted",
            "missed_failing",
            "missed_passing",
        ]
        .map(|member| report[member].as_u64())
    };
    let (exit, result, report) = owed;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:missed-fill")),
        "the reuse record holds the miss of a fill that start 1 owes: {report}"
    );
    assert_eq!(
        counts(&report),
        [Some(0), Some(0), Some(1), Some(0)],
        "the standing check read the key served, so its count holds no miss, and the recorded miss fails: \
         {report}"
    );
    assert_eq!(
        report.get("missed_carried"),
        None,
        "the miss stands in the judged start's own reuse record: the rules of its check count it once, and \
         no miss is carried: {report}"
    );
    let (exit, result, report) = unowed;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result, counts(&report)),
        (1, &Value::Null, [Some(0), Some(0), Some(0), Some(1)]),
        "the same recorded miss beside an answer of start 1 that counts no act as owed: the answer lowers \
         no debt, and the cycle is no result: {report}"
    );
    assert!(
        told.contains("is an answer that counts 0 owed acts") && told.contains("lowers no debt"),
        "{report}"
    );
    assert!(
        told.contains(&format!(
            "of the keys that missed, {{{key}}} were filled above"
        )),
        "the words name the key that the reuse alone missed, which the standing check read served: \
         {report}"
    );
}

/// A miss of an owed fill that the reuse of an earlier recovery recorded is carried to the `check` of a later
/// start and judged at the recovery that observed it. Start 1 fills and is killed with every act owed. At start
/// 2 the reuse reads a miss of one filled key and its record names the key; start 2 stops clean and no `check`
/// runs in its tenure. The `check` of start 3, which stands behind that clean stop and was given no instant,
/// reads the pattern's bytes at every key and fails the cycle on the recorded miss. Where the ready record of
/// start 2 names another workload than the one this check reads, that recovery ran under a workload that its
/// miss is not judged by: the miss is unread and the cycle is no result. So is the cycle of the same recorded
/// miss where the record of start 1 counts no act as owed.
#[test]
fn an_owed_miss_that_an_earlier_recovery_s_reuse_recorded_fails_the_check_of_a_start_behind_a_clean_stop()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(
        sent,
        (0, String::new()),
        "the fill behind which the kill lands"
    );
    let key = first_filled(exercise);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, reused, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        let missing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(Changing {
                call,
                miss: Some(key),
                other: None,
                sent: None,
            })
        };
        reusing(exercise, own_euid(), missing, &mut clock_us)
    });
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        (reused, &tally.missed, tally.other.is_empty()),
        (0, &vec![key], true),
        "the reuse read a miss of the key and its record names it: {tally:?}"
    );
    cycle.ended(2);
    // A key that the pattern filled and invalidated: a key of the exercise that is no filled key of the ledger.
    let ledger = cycle.ledger();
    let kept: BTreeSet<u64> = filled(&ledger).into_iter().map(|(key, _)| key).collect();
    let mut rows = ledger.lines.iter().map(|line| line.key);
    let gone = rows.find(|key| !kept.contains(key));
    let gone = gone.expect("a key whose last ledger row is an invalidation");
    let latest = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &latest);
    let (acts, reported) = (&cycle.acts, || {
        let text = state::read(dir, &record_name("check", 3)).unwrap();
        serde_json::from_str::<Value>(text.expect("the check report").trim_end()).unwrap()
    });
    let (third, (owed, unread, sides, unowed, plain), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
            let owed = check_with(exercise, None, 3);
            // The ready record of start 2 names another workload than the one this check reads; then the
            // record as that start left it.
            readied(base, 2, &sha256_of(b"another workload")).unwrap();
            let elsewhere = check_with(exercise, None, 3);
            readied(base, 2, &sha256_of(WORKLOAD)).unwrap();
            let owed = (owed, elsewhere);
            // The record of start 2 as one that names another interrupted start, which the admission refuses,
            // and as bytes that are no reuse record; then as the reuse wrote it.
            let name = record_name("reuse", 2);
            let mut foreign = tally.clone();
            foreign.earlier = Some(5);
            let unread = [line(&foreign), "{}\n".to_owned()].map(|planted| {
                state::publish(dir, &name, planted.as_bytes()).unwrap();
                check_with(exercise, None, 3)
            });
            state::publish(dir, &name, line(&tally).as_bytes()).unwrap();
            // A clean end record of start 1: start 2 then stands behind no interrupted start, and its record,
            // which names start 1 as the interrupted one, is not its start's own. The miss that it names is
            // not read, and is passed over as no miss by no check.
            let end = record_name("end", 1);
            let ended = end_record(base, 1, Ended::Clean);
            state::publish(dir, &end, ended.as_bytes()).unwrap();
            let unplaced = check_with(exercise, None, 3);
            std::fs::remove_file(dir.join(&end)).unwrap();
            // The same where the open record of start 1 has left the directory: no start stands behind
            // start 2 then either.
            let open = dir.join(record_name("open", 1));
            let mut away = dir.as_os_str().to_owned();
            away.push(".open");
            std::fs::rename(&open, &away).unwrap();
            let unopened_start = check_with(exercise, None, 3);
            std::fs::rename(&away, &open).unwrap();
            let unplaced = [unplaced, unopened_start];
            // A standing failure beside the recorded miss stays as it reads.
            let stale = check_reading((exercise, acts), Standing::Covered, || ());
            let stale = (stale, reported());
            // The ledger leaves its name behind the standing check: the recorded miss meets no ledger.
            let ledger = dir.join(LEDGER);
            let mut aside = dir.as_os_str().to_owned();
            aside.push(".ledger");
            let moved = || std::fs::rename(&ledger, &aside).unwrap();
            let unopened = check_reading((exercise, acts), Standing::Holds, moved);
            let unopened = (unopened, reported());
            std::fs::rename(&aside, &ledger).unwrap();
            // In place of the miss, a hit with other bytes at a key that is no filled key of the ledger, which
            // no pass over that ledger reads: the record is refused, and the hit that it names is unread.
            let mut planted = tally.clone();
            planted.missed.clear();
            (planted.other, planted.exact, planted.read) =
                (vec![gone], tally.exact + 1, tally.read + 1);
            planted.keys.push(gone);
            state::publish(dir, &name, line(&planted).as_bytes()).unwrap();
            let outside = (check(exercise), standing_check(exercise));
            // The same hit at the first key that the exercise does not hold, where the ledger leaves its name
            // behind the standing check: the record is refused beside a ledger that cannot be reopened
            // too, behind an interrupted start and, with a clean end record of start 1 and no earlier start
            // named, behind none.
            let mut edge = planted.clone();
            (edge.other, *edge.keys.last_mut().unwrap()) = (vec![KEYS], KEYS);
            let beside_no_ledger = |record: &Reused| {
                state::publish(dir, &name, line(record).as_bytes()).unwrap();
                let moved = || std::fs::rename(&ledger, &aside).unwrap();
                let checked = check_reading((exercise, acts), Standing::Holds, moved);
                std::fs::rename(&aside, &ledger).unwrap();
                checked
            };
            let behind = beside_no_ledger(&edge);
            edge.earlier = None;
            state::publish(dir, &end, ended.as_bytes()).unwrap();
            let alone = beside_no_ledger(&edge);
            std::fs::remove_file(dir.join(&end)).unwrap();
            let unbounded = [behind, alone];
            state::publish(dir, &name, line(&tally).as_bytes()).unwrap();
            let record = Record::read(dir, base, 1).unwrap();
            let mut record = record.expect("the answer to the fill's ask");
            // With no record of start 1, what the recovery owed is unknown: its own check were no result.
            std::fs::remove_file(dir.join(record_name("instant", 1))).unwrap();
            let unrecorded = check_with(exercise, None, 3);
            record.owed = 0;
            state::publish(dir, &record_name("instant", 1), line(&record).as_bytes()).unwrap();
            let sides = (
                stale,
                unopened,
                (outside, unbounded),
                (unrecorded, unplaced),
            );
            (
                owed,
                unread,
                sides,
                check(exercise),
                standing_check(exercise),
            )
        });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    let (stale, unopened, (outside, unbounded), (unrecorded, unplaced)) = sides;
    for (exit, result, report) in unplaced {
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (
                exit,
                &result,
                result_of(&report),
                told.contains("cell-reuse.2") && told.contains("names an earlier start or a range")
            ),
            (1, &Value::Null, &Value::Null, true),
            "a reuse record that names a miss and an interrupted start, at a start that stands behind none, \
             with a clean end record of start 1 and with no open record of it: the record is not its \
             start's own and its miss is not read, so the cycle is no result: {report}"
        );
    }
    for (exit, out) in unbounded {
        assert_eq!(
            (exit, out.as_str()),
            (1, ""),
            "a record that names a hit at the first key that the exercise does not hold is refused where the \
             ledger cannot be reopened, behind an interrupted start and behind none: the cycle neither fails \
             on the hit nor passes by it"
        );
    }
    let ((exit, out), report) = stale;
    let result = tagged(&out, "RESULT").unwrap_or(Value::Null);
    assert_eq!(
        (
            exit,
            result["reason_code"].as_str(),
            report.get("refused"),
            report.get("missed_carried")
        ),
        (0, Some("check:2"), None, None),
        "a standing failure of rule 2 beside the recorded miss stays as it reads: the standing check's \
         lines and its report: {report}"
    );
    let ((exit, out), report) = unopened;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            out.as_str(),
            told.contains("the cycle holds no ledger")
        ),
        (1, "", true),
        "a ledger that cannot be opened beside a reuse record that names a miss is a refusal: {report}"
    );
    assert_eq!(
        outside.0,
        (1, String::new()),
        "a hit at a key outside the ledger's filled keys is refused where the check holds the ledger: no \
         RESULT, though the standing check passes the cycle"
    );
    let standing = tagged(&outside.1.1, "RESULT").expect("the standing RESULT");
    assert_eq!(
        (outside.1.0, standing["ok"].as_bool()),
        (0, Some(true)),
        "{}",
        outside.1.1
    );
    let (exit, result, report) = unrecorded;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            &result,
            told.contains("left no record of what it owes")
        ),
        (1, &Value::Null, true),
        "a recorded miss whose recovery's own check were no result is judged by no later check: {report}"
    );
    let (owed, (exit, result, report)) = owed;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result, result_of(&report)),
        (1, &Value::Null, &Value::Null),
        "the ready record of start 2 names another workload: the miss that its reuse recorded is unread, \
         and the cycle is no result: {report}"
    );
    assert!(
        told.contains("cell-reuse.2") && told.contains("start 2 loaded another workload"),
        "{report}"
    );
    let (exit, result, report) = owed;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:missed-fill")),
        "start 3 stands behind the clean stop of start 2, whose reuse record holds the miss of a fill that \
         start 1 owes: {report}"
    );
    assert_eq!(
        (
            result_of(&report),
            report.get("interrupted"),
            &report["missed_carried"]
        ),
        (&result, None, &json!(1)),
        "the report holds the printed result and the count of the carried misses, and no member of the \
         crash's rules: {report}"
    );
    let refused = report["refused"].as_str().unwrap_or_default();
    assert!(
        refused.contains("start 3 stands behind no interrupted start"),
        "{report}"
    );
    let whys = ["names start Some(5) as the interrupted one", "cell-reuse.2"];
    for ((exit, result, report), why) in unread.into_iter().zip(whys) {
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (exit, &result, result_of(&report), told.contains(why)),
            (1, &Value::Null, &Value::Null, true),
            "{why}: a reuse record of an earlier recovery that names a miss and is refused, or that is not \
             read, is a refusal of the judgment and no pass: {report}"
        );
    }
    assert_eq!(
        unowed,
        (1, String::new()),
        "the same recorded miss beside an answer of start 1 that is rewritten to count no act as owed: the \
         answer lowers no debt, the recorded miss is excused by no record, and the check prints no line"
    );
    let standing = tagged(&plain.1, "RESULT").expect("the standing RESULT");
    assert_eq!(
        (plain.0, standing["ok"].as_bool()),
        (0, Some(true)),
        "{}",
        plain.1
    );
}

/// A proven miss at the judged start stands beside a reuse record that does not read. Start 1 fills and is
/// killed with every act owed, and at start 2 the entry under the reuse record's name holds bytes that are no
/// reuse record. Where the standing check's first read of a filled key misses, the miss of that owed fill
/// fails the cycle, and the report names the record beside the failure. Where each key is served, the same
/// entry is no result, as before: what shows no miss keeps its refusal. Where the record of start 1 does not
/// read either, what that start owes is unknown and the check is refused ahead of its rules on a miss: the
/// cycle is no result, the words of the refusal count the filled key that missed, and the report lists it.
#[test]
fn an_owed_miss_that_the_check_reads_stands_beside_a_reuse_record_of_its_start_that_does_not_read()
{
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (missed, served, unjudged) = behind_a_kill(&cycle, || {
        let key = first_filled(exercise);
        state::publish(dir, &record_name("reuse", 2), b"{}\n").unwrap();
        let judged = (
            check_with(exercise, Some(key), 2),
            check_with(exercise, None, 2),
        );
        // The record of start 1 as bytes that are no owner's record: what that start owes is not read, so
        // the check is refused ahead of its rules on a miss.
        state::publish(dir, &record_name("instant", 1), b"{}\n").unwrap();
        (
            judged.0,
            judged.1,
            (check_with(exercise, Some(key), 2), key),
        )
    });
    let ((exit, result, report), key) = unjudged;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            &result,
            result_of(&report),
            &report["missed_unattributed"]
        ),
        (1, &Value::Null, &Value::Null, &json!([key])),
        "a check that is refused ahead of its rules on a miss is no result, and its report lists the filled \
         key that missed at the standing check's first read: {report}"
    );
    assert!(
        told.contains("cell-instant.1")
            && told.contains("1 filled keys of the pattern missed at the check's first read")
            && told.contains("no rule could attribute them"),
        "the words of the no result count the key, so a reader sees that a loss is not excluded: {told}"
    );
    let (exit, result, report) = missed;
    let named = report["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            result["ok"].as_bool(),
            &result["reason_code"],
            result_of(&report),
            &report["no_result"],
            &report["missed_failing"]
        ),
        (
            0,
            Some(false),
            &json!("check:missed-fill"),
            &result,
            &Value::Null,
            &json!(1)
        ),
        "the miss of a fill that start 1 owes fails the cycle beside a reuse record that does not read: \
         {report}"
    );
    assert!(
        named.contains("cell-reuse.2"),
        "the report names the record beside the failure: {report}"
    );
    let (exit, result, report) = served;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            &result,
            result_of(&report),
            report.get("refused"),
            told.contains("cell-reuse.2")
        ),
        (1, &Value::Null, &Value::Null, None, true),
        "the same entry where each key is served shows no miss, and the cycle is no result, as before: \
         {report}"
    );
}

/// A proven miss of one recovery stands beside another recovery whose misses are unread. Start 1 fills and is
/// killed with every act owed. The reuse of start 2 reads a miss of one filled key, and start 2 is killed.
/// The reuse of start 3 reads the same miss, and start 3 stops clean; its ready record then names another
/// workload than the one the check of start 4 reads, so the misses of its record are unread. The miss that
/// the record of start 2 names fails at that recovery: the cycle fails, and the report names the record of
/// start 3 beside the failure. Where the record of start 2 names a hit in the place of its miss, no record
/// proves a miss, and the unread record of start 3 keeps its refusal.
#[test]
fn an_owed_miss_of_one_recovery_stands_beside_a_later_recovery_that_ran_under_another_workload() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(sent, (0, String::new()), "the fill of start 1");
    let key = first_filled(exercise);
    let missing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        let call = commands::remote(exercise, acts, opening)?;
        Ok(Changing {
            call,
            miss: Some(key),
            other: None,
            sent: None,
        })
    };
    let second = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &second);
    let (_, reused, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |kill| {
        let reused = reusing(exercise, own_euid(), missing, &mut clock_us);
        kill.store(true, Ordering::Release);
        reused
    });
    assert_eq!(
        reused, 0,
        "the reuse of start 2, behind which the kill lands"
    );
    let third = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &third);
    let (third, reused, _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
        reusing(exercise, own_euid(), missing, &mut clock_us)
    });
    assert_eq!((reused, &third.stopped), (0, &Stopped::Clean), "{third:?}");
    cycle.ended(3);
    for start in [2, 3] {
        let tally: Reused = recorded(dir, "reuse", start, base).unwrap().unwrap();
        assert_eq!(
            (&tally.missed, tally.earlier),
            (&vec![key], Some(start - 1)),
            "premise: the reuse of start {start} recorded the miss behind the start ahead of it: {tally:?}"
        );
    }
    let fourth = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fourth);
    let (fourth, (failing, unshown), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (4, &given), |_| {
            readied(base, 3, &sha256_of(b"another workload")).unwrap();
            let failing = check_with(exercise, None, 4);
            // The record of start 2 with a hit in the place of its miss: it names no key to judge.
            let mut served: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
            served.missed.clear();
            served.exact += 1;
            state::publish(dir, &record_name("reuse", 2), line(&served).as_bytes()).unwrap();
            (failing, check_with(exercise, None, 4))
        });
    assert_eq!(fourth.open, Opened::Warm, "{fourth:?}");
    let (exit, result, report) = failing;
    let named = report["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            result["ok"].as_bool(),
            &result["reason_code"],
            result_of(&report),
            &report["missed_carried"]
        ),
        (
            0,
            Some(false),
            &json!("check:missed-fill"),
            &result,
            &json!(1)
        ),
        "the miss that start 2 recorded is a fill that start 1 owes: it fails the cycle beside a later \
         recovery whose misses are unread: {report}"
    );
    assert!(
        named.contains("cell-reuse.3") && named.contains("start 3 loaded another workload"),
        "the report names the unread record beside the failure: {report}"
    );
    let (exit, result, report) = unshown;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result, result_of(&report), report.get("refused")),
        (1, &Value::Null, &Value::Null, None),
        "where no recorded miss fails, the recovery that ran under another workload is no result, as \
         before: {report}"
    );
    assert!(
        told.contains("cell-reuse.3") && told.contains("start 3 loaded another workload"),
        "{report}"
    );
}

/// A reuse record that names only misses, at a start behind no interrupted start, is held to the filled keys
/// that its pass could read, whether or not an earlier record of the same `check` asked for the ledger's
/// name. Start 1 fills and is killed with every act owed. The reuse of start 2 records a miss of one filled
/// key, and start 2 stops clean. Start 3 stands behind that clean stop and stops clean; its reuse record names
/// that miss and no hit, with no earlier start and no range. The `check` of start 4 judges the miss of start
/// 2's record against the ledger and reads the record of start 3 behind it. The same record of start 3 with
/// a read of a key that no pass could read is refused in both places: behind a record whose miss fails, the
/// failure stands and the report names the record, and behind a record that names no miss the cycle is no
/// result.
#[test]
fn a_record_of_misses_alone_behind_no_interrupted_start_is_held_to_the_keys_that_its_pass_could_read()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(
        sent,
        (0, String::new()),
        "the fill behind which the kill lands"
    );
    let key = first_filled(exercise);
    let second = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &second);
    let (second, reused, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        let missing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(Changing {
                call,
                miss: Some(key),
                other: None,
                sent: None,
            })
        };
        reusing(exercise, own_euid(), missing, &mut clock_us)
    });
    assert_eq!(
        (reused, second.open, &second.stopped),
        (0, Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    cycle.ended(2);
    let third = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &third);
    let (third, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| ());
    assert_eq!(
        (third.open, &third.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{third:?}"
    );
    cycle.ended(3);
    // The record of start 3 as a pass behind no interrupted start writes it: the reads and the miss of start
    // 2's pass, with no earlier start named.
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        (&tally.missed, tally.other.is_empty(), tally.ranges),
        (&vec![key], true, 0),
        "{tally:?}"
    );
    let text = state::read(dir, &record_name("reuse", 2)).unwrap();
    let mut third: Value =
        serde_json::from_str(text.expect("the reuse record").trim_end()).unwrap();
    (third["ordinal"], third["earlier"]) = (3.into(), Value::Null);
    let own: Reused = serde_json::from_value(third).unwrap();
    // The same record with one read more, a miss of a key that the pattern filled and invalidated: a key that
    // is no filled key of the ledger, which no pass over that ledger reads.
    let ledger = cycle.ledger();
    let kept: BTreeSet<u64> = filled(&ledger).into_iter().map(|(key, _)| key).collect();
    let mut rows = ledger.lines.iter().map(|line| line.key);
    let gone = rows.find(|key| !kept.contains(key));
    let gone = gone.expect("a key whose last ledger row is an invalidation");
    let mut outside = own.clone();
    outside.read += 1;
    outside.keys.push(gone);
    outside.missed.push(gone);
    // The record of start 2 with a hit in place of its miss: it names no key to judge.
    let mut served = tally.clone();
    served.missed.clear();
    served.exact += 1;
    let fourth = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fourth);
    let (fourth, (passed, refused, alone), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (4, &given), |_| {
            let name = record_name("reuse", 3);
            state::publish(dir, &name, line(&own).as_bytes()).unwrap();
            let passed = check_with(exercise, None, 4);
            state::publish(dir, &name, line(&outside).as_bytes()).unwrap();
            let refused = check_with(exercise, None, 4);
            let earlier = record_name("reuse", 2);
            state::publish(dir, &earlier, line(&served).as_bytes()).unwrap();
            (passed, refused, check_with(exercise, None, 4))
        });
    assert_eq!(fourth.open, Opened::Warm, "{fourth:?}");
    let (exit, result, report) = passed;
    assert_eq!(
        (exit, &result["reason_code"], &report["missed_carried"]),
        (0, &json!("check:missed-fill"), &json!(1)),
        "the record of start 3 as one pass over the ledger's filled keys writes it carries no miss: the \
         check fails on the miss of start 2's record alone: {report}"
    );
    let (exit, result, report) = refused;
    let told = report["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            &result["reason_code"],
            result_of(&report),
            &report["missed_carried"],
            told.contains("cell-reuse.3") && told.contains("is no filled key of the ledger")
        ),
        (0, &json!("check:missed-fill"), &result, &json!(1), true),
        "a record of misses alone that lists a read of a key outside the ledger's filled keys, behind a \
         record whose miss fails: it is no pass's record, and the miss that it names is not read. The \
         miss of start 2's record fails and stands, and the report names the record of start 3 beside \
         it: {report}"
    );
    let (exit, result, report) = alone;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            &result,
            result_of(&report),
            report.get("missed_carried")
        ),
        (1, &Value::Null, &Value::Null, None),
        "the same record of start 3 where the record of start 2 names no miss: it is held to the same \
         keys, whatever an earlier record asked of the ledger's name, and the miss that it names is \
         unread: {report}"
    );
    assert!(
        told.contains("cell-reuse.3") && told.contains("is no filled key of the ledger"),
        "{report}"
    );
}

/// `reuse_meeting` runs `reuse` over a connection that answers the read of `other`, where one is named, with
/// other bytes than the owner's, and returns its exit.
fn reuse_meeting(exercise: &Exercise, other: Option<u64>) -> i32 {
    let changing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        let call = commands::remote(exercise, acts, opening)?;
        Ok(Changing {
            call,
            miss: None,
            other,
            sent: None,
        })
    };
    reusing(exercise, own_euid(), changing, &mut clock_us)
}

/// The first filled key of the cycle's ledger, in ledger order: the key a `reuse` reads first.
fn first_filled(exercise: &Exercise) -> u64 {
    let held = Book::open(&exercise.base.state, &exercise.header()).unwrap();
    filled(&held.expect("the cycle's ledger").0)[0].0
}

/// A `reuse` at a start that stands behind a clean stop names no earlier start in its record, and `check` takes
/// that record as the start's own: a hit with other bytes in it fails the cycle with `check:1` at that start's
/// `check`, where the standing check itself reads the pattern's bytes at every key.
#[test]
fn a_reuse_behind_a_clean_stop_that_meets_other_bytes_fails_the_check_of_its_start() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
        fill(exercise, &given)
    });
    assert_eq!(
        (first.open, &first.stopped, sent),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "the fill of a start that stops cleanly: {first:?}"
    );
    cycle.ended(1);
    let key = first_filled(exercise);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, (met, checked, plain), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
            let met = reuse_meeting(exercise, Some(key));
            let checked = check_with(exercise, None, 2);
            (met, checked, standing_check(exercise))
        });
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        (met, tally.earlier, &tally.other, tally.ranges),
        (0, None, &vec![key], 0),
        "the reuse of start 2, behind the clean stop of start 1, met other bytes at one key and names no \
         earlier start and no range: {tally:?}"
    );
    let (exit, result, report) = checked;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:1")),
        "the reuse record of start 2 is that start's own and names a hit with other bytes: {report}"
    );
    assert_eq!(
        (result_of(&report), report.get("interrupted")),
        (&result, None),
        "the report holds the printed result and no member of the crash's rules: {report}"
    );
    let refused = report["refused"].as_str().unwrap_or_default();
    assert!(
        refused.contains("start 2 stands behind no interrupted start"),
        "{report}"
    );
    let standing = tagged(&plain.1, "RESULT").expect("the standing RESULT");
    assert_eq!(
        (plain.0, standing["ok"].as_bool()),
        (0, Some(true)),
        "the standing check reads the pattern's bytes at every key: the record alone states the hit"
    );
}

/// The order of the crash exercise's sibling: `reuse` runs in the pattern's own tenure, behind no stop and no
/// second start. A hit with other bytes in its record fails the cycle with `check:1`.
#[test]
fn a_reuse_in_the_pattern_s_own_tenure_that_meets_other_bytes_fails_the_check() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (sent, key, met, checked), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            let sent = fill(exercise, &given);
            let key = first_filled(exercise);
            let met = reuse_meeting(exercise, Some(key));
            (sent, key, met, check_with(exercise, None, 1))
        });
    assert_eq!(
        (first.open, &first.stopped, sent),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "{first:?}"
    );
    let tally: Reused = recorded(dir, "reuse", 1, base).unwrap().unwrap();
    assert_eq!(
        (met, tally.earlier, &tally.other, tally.ranges),
        (0, None, &vec![key], 0),
        "the reuse of the pattern's own tenure met other bytes at one key: {tally:?}"
    );
    let (exit, result, report) = checked;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:1")),
        "the reuse record of start 1 is that start's own and names a hit with other bytes: {report}"
    );
    let refused = report["refused"].as_str().unwrap_or_default();
    assert!(
        refused.contains("start 1 stands behind no interrupted start"),
        "{report}"
    );
    assert_eq!(*result_of(&report), result, "{report}");
}

/// A miss in the first tenure's own `reuse` is counted. Start 1 fills, and its `reuse` in the same tenure reads
/// a miss of one filled key, which no interruption can account for; start 1 is killed, and start 2 opens warm
/// and serves each key again. The check of start 2 fails the cycle on the miss that the record of start 1
/// names, and its report counts it. Where that `reuse` met each key, the same cycle passes, as before.
#[test]
fn a_miss_in_the_first_tenure_s_own_reuse_fails_the_check_behind_a_restart_that_serves_the_key_again()
 {
    for missing in [true, false] {
        let given = Given::default();
        let cycle = Cycle::new();
        let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (_, (sent, key, reused), _) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
                let sent = fill(exercise, &given);
                let key = first_filled(exercise);
                let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    let call = commands::remote(exercise, acts, opening)?;
                    Ok(Changing {
                        call,
                        miss: missing.then_some(key),
                        other: None,
                        sent: None,
                    })
                };
                let reused = reusing(exercise, own_euid(), connect, &mut clock_us);
                kill.store(true, Ordering::Release);
                (sent, key, reused)
            });
        assert_eq!(
            (sent, reused),
            ((0, String::new()), 0),
            "missing: {missing}"
        );
        let tally: Reused = recorded(dir, "reuse", 1, base).unwrap().unwrap();
        let named = if missing { vec![key] } else { Vec::new() };
        assert_eq!(
            (tally.earlier, &tally.missed),
            (None, &named),
            "premise: the record of the first tenure's own reuse: {tally:?}"
        );
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let (second, checked, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
            check_with(exercise, None, 2)
        });
        assert_eq!(second.open, Opened::Warm, "{second:?}");
        let (exit, result, report) = checked;
        let verdict = (
            exit,
            result["ok"].as_bool(),
            result["reason_code"].as_str() == Some("check:missed-fill"),
            report.get("missed_carried"),
        );
        match missing {
            true => assert_eq!(
                verdict,
                (0, Some(false), true, Some(&json!(1))),
                "the miss that the first tenure's own reuse read fails the cycle, though start 2 serves \
                 each key: {report}"
            ),
            false => assert_eq!(
                verdict,
                (0, Some(true), false, None),
                "a first tenure's reuse that met each key leaves the verdict as it reads: {report}"
            ),
        }
    }
}

/// A refused reuse record of the judged start that names a miss is unread evidence where that start stands
/// behind no interrupted start. Start 1 fills, and its `reuse` in the same tenure reads a miss of one filled
/// key; its check reads each key. With the record as the pass wrote it the miss fails the cycle. With the two
/// counts of its `pass` reversed, which no `reuse` writes, the record is refused: the miss that it names is
/// not read, and the cycle is no result and does not pass.
#[test]
fn a_refused_reuse_record_of_the_judged_start_that_names_a_miss_is_no_result_and_does_not_pass() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (sent, reused, whole, reversed), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            let sent = fill(exercise, &given);
            let key = first_filled(exercise);
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(Changing {
                    call,
                    miss: Some(key),
                    other: None,
                    sent: None,
                })
            };
            let reused = reusing(exercise, own_euid(), connect, &mut clock_us);
            let whole = check_with(exercise, None, 1);
            let mut tally: Reused = recorded(dir, "reuse", 1, base).unwrap().unwrap();
            assert!(
                tally.pass[0] < tally.pass[1] && tally.missed == [key],
                "premise: the pass refilled a key and names the one miss: {tally:?}"
            );
            tally.pass.reverse();
            state::publish(dir, &record_name("reuse", 1), line(&tally).as_bytes()).unwrap();
            (sent, reused, whole, check_with(exercise, None, 1))
        });
    assert_eq!(
        (first.open, sent, reused),
        (Opened::Cold, (0, String::new()), 0),
        "{first:?}"
    );
    let (exit, result, report) = whole;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:missed-fill")),
        "the record as the pass wrote it: its miss fails the cycle at the start's own check: {report}"
    );
    let (exit, result, report) = reversed;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result, result_of(&report)),
        (1, &Value::Null, &Value::Null),
        "the same record with a pass that no reuse writes is refused, and the miss that it names is unread: \
         the cycle is no result and does not pass: {report}"
    );
    assert!(
        told.contains("cell-reuse.1") && told.contains("states a pass that began"),
        "the words name the record and why it is refused: {report}"
    );
}

/// A record that names a hit with other bytes and a miss is judged by its hit first. Start 1 fills, and its
/// `reuse` in the same tenure reads a miss of the first filled key and other bytes at the second, at which it
/// ends. The check of start 1 fails the cycle with `check:1`. Where the ledger leaves its name between the
/// standing check and the judgment, the hit is judged by the bytes of the ledger that the standing check
/// holds, and the cycle still fails
/// with `check:1`: the miss that the record names beside the hit asks for no ledger ahead of it. The same
/// record with its hit at a key whose last row is an invalidation names a read that no pass made: beside
/// the ledger that has left its name it is refused as beside one that stands, the miss that it names is
/// unread, and the cycle is no result and reads no `check:1`.
#[test]
fn a_record_that_names_a_hit_with_other_bytes_and_a_miss_fails_on_its_hit_where_the_ledger_has_left_its_name()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (sent, reused, named, moved, unmade), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            let sent = fill(exercise, &given);
            let held = Book::open(dir, &exercise.header()).unwrap();
            let ledger = held.expect("the cycle's ledger").0;
            let keys = filled(&ledger);
            let (missed, other) = (keys[0].0, keys[1].0);
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(Changing {
                    call,
                    miss: Some(missed),
                    other: Some(other),
                    sent: None,
                })
            };
            let reused = reusing(exercise, own_euid(), connect, &mut clock_us);
            let tally: Reused = recorded(dir, "reuse", 1, base).unwrap().unwrap();
            assert_eq!(
                (&tally.missed, &tally.other),
                (&vec![missed], &vec![other]),
                "premise: the record names the miss and the hit with other bytes: {tally:?}"
            );
            let named = check(exercise);
            let ledger_name = dir.join(LEDGER);
            let mut aside = dir.as_os_str().to_owned();
            aside.push(".ledger");
            let apart =
                || check_behind(exercise, || std::fs::rename(&ledger_name, &aside).unwrap());
            let moved = apart();
            std::fs::rename(&aside, &ledger_name).unwrap();
            // The same record with its hit at a key that the pattern filled and invalidated.
            let kept: BTreeSet<u64> = keys.iter().map(|(key, _)| *key).collect();
            let mut gone = ledger.lines.iter().map(|line| line.key);
            let gone = gone.find(|key| !kept.contains(key));
            let gone = gone.expect("a key whose last ledger row is an invalidation");
            let mut unread = tally.clone();
            *unread.keys.last_mut().expect("the key of the hit") = gone;
            unread.other = vec![gone];
            state::publish(dir, &record_name("reuse", 1), line(&unread).as_bytes()).unwrap();
            let unmade = [check(exercise), apart()];
            std::fs::rename(&aside, &ledger_name).unwrap();
            (sent, reused, named, moved, unmade)
        });
    assert_eq!(
        (first.open, sent, reused),
        (Opened::Cold, (0, String::new()), 0),
        "{first:?}"
    );
    for (held, (exit, out)) in [("stands under", named), ("has left", moved)] {
        let result = tagged(&out, "RESULT").unwrap_or(Value::Null);
        assert_eq!(
            (exit, result["ok"].as_bool(), result["reason_code"].as_str()),
            (0, Some(false), Some("check:1")),
            "the ledger {held} its name: the hit with other bytes that the record names fails the cycle: \
             {out}"
        );
    }
    for (held, (exit, out)) in ["stands under", "has left"].into_iter().zip(unmade) {
        assert_eq!(
            (exit, tagged(&out, "RESULT")),
            (1, None),
            "the ledger {held} its name: a hit at a key whose last row is an invalidation is no read of a \
             pass, so the record is refused and the miss that it names is unread: {out}"
        );
    }
}

/// A failure of rule 1 that the rules find in the judged start's own record stands beside a listing of the
/// reuse records that does not read. Start 1 fills and is killed, and the `reuse` of start 2 meets other
/// bytes at one key: the check fails the cycle with `check:1`. An entry `cell-reuse.x` then stands in the
/// state directory, which the listing of the reuse records refuses. The record of start 2 still reads, and
/// the hit that it names still fails the cycle, with the listing's refusal under `refused`.
#[test]
fn a_hit_with_other_bytes_in_the_judged_start_s_own_record_stands_beside_a_listing_that_does_not_read()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (met, listed, stray) = behind_a_kill(&cycle, || {
        let met = reuse_meeting(exercise, Some(first_filled(exercise)));
        let listed = check_with(exercise, None, 2);
        let stray = dir.join("cell-reuse.x");
        std::fs::write(&stray, b"").unwrap();
        let unlisted = check_with(exercise, None, 2);
        std::fs::remove_file(&stray).unwrap();
        (met, listed, unlisted)
    });
    let (exit, result, report) = listed;
    assert_eq!(
        (met, exit, result["reason_code"].as_str()),
        (0, 0, Some("check:1")),
        "premise: the reuse of start 2 met other bytes, and its record fails the cycle: {report}"
    );
    let (exit, result, report) = stray;
    let named = report["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            result["reason_code"].as_str(),
            result_of(&report),
            &report["no_result"]
        ),
        (0, Some("check:1"), &result, &Value::Null),
        "the hit that the judged start's own record names stands beside the listing that does not read: \
         {report}"
    );
    assert!(
        named.contains("the reuse records"),
        "the report names the listing under `refused`: {report}"
    );
}

/// A miss behind clean stops of a key that an earlier session filled is no result. Start 1 fills and stops
/// clean, start 2 sends nothing and stops clean, and the `reuse` of start 3 reads a miss of one filled key,
/// which the check of start 3 reads served. The key's last fill ahead of that pass stands under the session
/// of start 1. Whether the cache owed the key at the open of start 3, no record of the check proves: an
/// open between the two may rightly have loaded less than the clean stop settled. So the cycle is no result,
/// in words that name the start, the key and the session of its fill, where start 2 opened warm under an
/// untrusted reading of the segment clock and loaded nothing, and where it opened as the fixture opens it.
#[test]
fn a_miss_behind_clean_stops_of_a_key_that_an_earlier_session_filled_is_no_result() {
    for emptied in [true, false] {
        let given = Given::default();
        let cycle = Cycle::new();
        let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (first, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            fill(exercise, &given)
        });
        assert_eq!(
            (&first.stopped, sent),
            (&Stopped::Clean, (0, String::new())),
            "{first:?}"
        );
        cycle.ended(1);
        let filled_by = |ordinal: u64| {
            let open = state::read(dir, &record_name("open", ordinal)).unwrap();
            let open: Value =
                serde_json::from_str(open.expect("the open record").trim_end()).unwrap();
            open["session"].as_u64().expect("the open's session")
        };
        let (key, under) = (filled(&cycle.ledger())[0].0, filled_by(1));
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let (second, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {});
        assert_eq!(
            (second.open, &second.stopped),
            (Opened::Warm, &Stopped::Clean),
            "{second:?}"
        );
        cycle.ended(2);
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        // The cycle's records as a cycle under the segment clock states them: start 2 loaded nothing under an
        // untrusted reading, and start 3 loaded nothing under a trusted one.
        let clocked = |ordinal: u64, reading: &str, reason: Option<&str>, load: Value| {
            let name = record_name("open", ordinal);
            let text = state::read(dir, &name).unwrap().expect("the open record");
            let mut open: Value = serde_json::from_str(text.trim_end()).unwrap();
            open["clock"] = json!({"provider": "segment", "reading": reading, "reason": reason});
            open["load"] = load;
            state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
        };
        let loaded = |omitted: usize| json!({"installed": 0, "omitted": omitted, "cause": null, "reason": null});
        let (third, (reused, checked), _) =
            tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
                let lacking = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    let call = commands::remote(exercise, acts, opening)?;
                    Ok(Changing {
                        call,
                        miss: Some(key),
                        other: None,
                        sent: None,
                    })
                };
                let reused = reusing(exercise, own_euid(), lacking, &mut clock_us);
                if emptied {
                    let mark = super::super::cell::rules::Clock::mark();
                    state::publish(dir, super::super::cell::rules::CLOCK_MARK, mark.as_bytes())
                        .unwrap();
                    clocked(1, "unread", None, Value::Null);
                    clocked(
                        2,
                        "untrusted",
                        Some("UnorderedWriter"),
                        loaded(KEYS as usize),
                    );
                    clocked(3, "trusted", None, loaded(0));
                }
                (reused, check_with(exercise, None, 3))
            });
        assert_eq!((third.open, reused), (Opened::Warm, 0), "{third:?}");
        let tally: Reused = recorded(dir, "reuse", 3, base).unwrap().unwrap();
        assert_eq!(
            (tally.earlier, &tally.missed),
            (None, &vec![key]),
            "premise: the record of start 3 names the one miss: {tally:?}"
        );
        let (exit, result, report) = checked;
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (
                exit,
                &result,
                result_of(&report),
                report.get("missed_carried")
            ),
            (1, &Value::Null, &Value::Null, None),
            "emptied: {emptied}: the miss of a key that the session of start 1 filled is neither a \
             failure nor a pass: {report}"
        );
        assert!(
            told.contains(&format!("start 3 names the miss of key {key}"))
                && told.contains(&format!("under session {under}, an earlier session"))
                && told.contains("no record of this check proves"),
            "emptied: {emptied}: the words name the start, the key and the session of its fill: {report}"
        );
    }
}

/// A lookup that fails on the way to a miss of the judged start's own record leaves that miss unread. Start 1
/// fills and stops clean, and the `reuse` of start 2 reads a miss of one filled key. The check of start 2
/// reads no interrupted start behind its own, so no rule of its own judges that miss: the judgment of the
/// reuse records alone does. Where the open record of start 1 leaves its name ahead of that judgment's own
/// lookup of the start that start 2 stands behind, the lookup fails. Its error is the record's: the cycle is
/// no result in words that name the record, and it does not pass.
#[test]
fn a_lookup_of_the_interruption_that_fails_leaves_a_miss_of_the_judged_start_s_own_record_unread() {
    use super::instants::LISTED;
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
        fill(exercise, &given)
    });
    assert_eq!(
        (&first.stopped, sent),
        (&Stopped::Clean, (0, String::new())),
        "{first:?}"
    );
    cycle.ended(1);
    let key = filled(&cycle.ledger())[0].0;
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, (reused, lookups, checked), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
            let lacking = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(Changing {
                    call,
                    miss: Some(key),
                    other: None,
                    sent: None,
                })
            };
            let reused = reusing(exercise, own_euid(), lacking, &mut clock_us);
            // `hooked` runs the check with the open record of start 1 set aside at the lookup numbered `at`
            // of the start that a start stands behind, counts those lookups and puts the record back.
            let open = dir.join(record_name("open", 1));
            let aside = dir.with_extension("open");
            let lookups = Rc::new(Cell::new(0_usize));
            let hooked = |at: Option<usize>| {
                lookups.set(0);
                let (seen, from, to) = (Rc::clone(&lookups), open.clone(), aside.clone());
                let hook = move |reader: &str| {
                    if reader != "earlier" {
                        return;
                    }
                    seen.set(seen.get() + 1);
                    if Some(seen.get()) == at {
                        std::fs::rename(&from, &to).unwrap();
                    }
                };
                LISTED.with(|listed| *listed.borrow_mut() = Some(Box::new(hook)));
                let checked = check_with(exercise, None, 2);
                LISTED.with(|listed| listed.borrow_mut().take());
                if at.is_some() {
                    std::fs::rename(&aside, &open).unwrap();
                }
                checked
            };
            let stable = hooked(None);
            let count = lookups.get();
            (reused, count, (stable, hooked(Some(1))))
        });
    assert_eq!((second.open, reused), (Opened::Warm, 0), "{second:?}");
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        (tally.earlier, &tally.missed),
        (None, &vec![key]),
        "premise: the record of start 2 names the one miss: {tally:?}"
    );
    let (stable, moved) = checked;
    let told = stable.2["no_result"].as_str().unwrap_or_default();
    assert!(
        lookups == 1 && told.contains(&format!("start 2 names the miss of key {key}")),
        "premise: the judgment of the reuse records looks up once the start that start 2 stands behind, \
         and with the records as they stand it reads the record's miss: {lookups} lookups, {stable:?}"
    );
    let (exit, result, report) = moved;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result, result_of(&report)),
        (1, &Value::Null, &Value::Null),
        "the lookup failed, so the miss that the record names is unread: the cycle is no result and \
         does not pass: {report}"
    );
    assert!(
        told.contains("cell-reuse.2") && told.contains("cell-open.1 left its name"),
        "the words name the record and the lookup's error: {report}"
    );
}

/// A reuse record at the earlier of two opens under one session proves no miss of the later one's fills.
/// Start 1 fills nothing and stops clean, and start 2 fills the pattern. Both open records name one
/// session, and a reuse record at start 1 lists each filled key and names one as missed. Where its pass
/// began ahead of each row of the ledger, no read of that pass saw a filled key: the record lists keys that
/// it could not read, what it names is unread, and the cycle is no result. Where its pass began behind those
/// rows, the fill stands under a
/// session that two accepted opens name, whose rows cannot be told apart between them: the cycle is no
/// result, in words that name the start, the key and the session.
#[test]
fn a_reuse_record_at_the_earlier_of_two_opens_under_one_session_proves_no_miss_of_the_later_one_s_fills()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let held = || {
        let held = Book::open(dir, &exercise.header()).unwrap();
        held.expect("the cycle's ledger").0
    };
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {});
    assert_eq!(first.stopped, Stopped::Clean, "{first:?}");
    cycle.ended(1);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, (sent, key, session, ahead, behind), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
            let sent = fill(exercise, &given);
            // The open record of start 1 under the session of start 2.
            let session = second_session(dir);
            let name = record_name("open", 1);
            let open = state::read(dir, &name).unwrap().expect("the open record");
            let mut open: Value = serde_json::from_str(open.trim_end()).unwrap();
            open["session"] = session.into();
            state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
            let ledger = held();
            let keys: Vec<u64> = filled(&ledger).into_iter().map(|(key, _)| key).collect();
            // The reuse record of start 1 whose pass began at `began` rows of the ledger.
            let stated = |began: usize| {
                let tally = json!({
                    "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1, "earlier": null,
                    "read": keys.len(), "keys": keys, "exact": keys.len() - 1, "other": [],
                    "missed": [keys[0]], "ranges": 0, "covered": 0, "pass": [began, began],
                });
                let tally: Reused = serde_json::from_value(tally).unwrap();
                state::publish(dir, &record_name("reuse", 1), line(&tally).as_bytes()).unwrap();
                check_with(exercise, None, 2)
            };
            let (ahead, behind) = (stated(0), stated(ledger.lines.len()));
            (sent, keys[0], session, ahead, behind)
        });
    assert_eq!(
        (second.open, sent),
        (Opened::Warm, (0, String::new())),
        "{second:?}"
    );
    let (exit, result, report) = ahead;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            &result,
            result_of(&report),
            report.get("missed_carried")
        ),
        (1, &Value::Null, &Value::Null, None),
        "a pass that began over no row lists keys that it could not read: what it names is unread, and \
         the cycle is no result: {report}"
    );
    assert!(
        told.contains("cell-reuse.1") && told.contains("is what admits it"),
        "{report}"
    );
    let (exit, result, report) = behind;
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result, result_of(&report)),
        (1, &Value::Null, &Value::Null),
        "a pass that began behind the later open's rows: the fill stands under a session that two \
         accepted opens name, and the cycle is no result: {report}"
    );
    assert!(
        told.contains(&format!("start 1 names the miss of key {key}"))
            && told.contains(&format!(
                "under session {session}, which more than one accepted open of the cycle names"
            )),
        "the words name the start, the key and the session: {report}"
    );
}

/// The other side of the two cases above: a `reuse` behind no interrupted start that meets the pattern's bytes
/// at every key leaves a record that names no key, and `check` passes the standing check's lines through, in
/// the pattern's own tenure and behind a clean stop alike.
#[test]
fn a_reuse_behind_no_interrupted_start_that_meets_exact_bytes_leaves_the_standing_lines_as_they_are()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let both = || (standing_check(exercise), check(exercise));
    let (first, (sent, met, (plain, tapped)), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            let sent = fill(exercise, &given);
            (sent, reuse_meeting(exercise, None), both())
        });
    assert_eq!(
        (first.open, &first.stopped, sent),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "{first:?}"
    );
    let tally: Reused = recorded(dir, "reuse", 1, base).unwrap().unwrap();
    assert_eq!(
        (met, tally.earlier, tally.other.is_empty(), tally.exact > 0),
        (0, None, true, true),
        "the reuse of the pattern's own tenure met the pattern's bytes at every key it read: {tally:?}"
    );
    let standing = tagged(&plain.1, "RESULT").expect("the standing RESULT");
    assert_eq!(
        (plain.0, standing["ok"].as_bool()),
        (0, Some(true)),
        "{}",
        plain.1
    );
    assert_eq!(
        tapped, plain,
        "the pattern's own tenure under a reuse record that names no key: the standing check's exit and \
         its lines, byte for byte"
    );
    cycle.ended(1);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, (met, (plain, tapped)), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
            (reuse_meeting(exercise, None), both())
        });
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        (met, tally.earlier, tally.other.is_empty(), tally.exact > 0),
        (0, None, true, true),
        "the reuse behind the clean stop met the pattern's bytes at every key it read: {tally:?}"
    );
    let standing = tagged(&plain.1, "RESULT").expect("the standing RESULT");
    assert_eq!(
        (plain.0, standing["ok"].as_bool()),
        (0, Some(true)),
        "{}",
        plain.1
    );
    assert_eq!(
        tapped, plain,
        "a start behind a clean stop under two reuse records that name no key: the standing lines again"
    );
    let report = cycle.report(2);
    assert_eq!(
        (
            report.get("interrupted"),
            report.get("no_result"),
            report.get("refused")
        ),
        (None, None, None),
        "the report of the start that passed through holds no member of the crash: {report}"
    );
}

/// The hit that the record of a start behind no interrupted start names stands for every later start of the
/// cycle: behind the clean stop of the start whose `reuse` met other bytes, the `check` of the next start fails
/// the cycle with `check:1`. A record of that start that names an earlier start or a range is none that a
/// `reuse` writes behind no interrupted start: it is refused, and the hit that it names is unread evidence, so
/// the cycle neither fails on it nor passes by it.
#[test]
fn a_hit_in_the_reuse_record_of_a_start_behind_no_interrupted_start_fails_the_check_of_a_later_start()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
        fill(exercise, &given)
    });
    assert_eq!(
        (first.open, &first.stopped, sent),
        (Opened::Cold, &Stopped::Clean, (0, String::new())),
        "{first:?}"
    );
    cycle.ended(1);
    let key = first_filled(exercise);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, met, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        reuse_meeting(exercise, Some(key))
    });
    assert_eq!(
        (second.open, &second.stopped, met),
        (Opened::Warm, &Stopped::Clean, 0),
        "the reuse of start 2 met other bytes at one key: {second:?}"
    );
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        (tally.earlier, &tally.other),
        (None, &vec![key]),
        "{tally:?}"
    );
    cycle.ended(2);
    let latest = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &latest);
    let name = record_name("reuse", 2);
    let (mut earlier, mut ranged) = (tally.clone(), tally.clone());
    (earlier.earlier, ranged.ranges) = (Some(1), 1);
    let (third, (failed, others), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
            let failed = check_with(exercise, None, 3);
            let others = [&earlier, &ranged].map(|other| {
                state::publish(dir, &name, line(other).as_bytes()).unwrap();
                (standing_check(exercise), check_with(exercise, None, 3))
            });
            (failed, others)
        });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    let (exit, result, report) = failed;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:1")),
        "start 3 stands behind the clean stop of start 2, whose own reuse record names a hit with other \
         bytes: {report}"
    );
    let refused = report["refused"].as_str().unwrap_or_default();
    assert!(
        refused.contains("start 3 stands behind no interrupted start"),
        "{report}"
    );
    for ((plain, refused), row) in others.into_iter().zip(["an earlier start", "a range"]) {
        let standing = tagged(&plain.1, "RESULT").expect("the standing RESULT");
        assert_eq!(
            (plain.0, standing["ok"].as_bool()),
            (0, Some(true)),
            "{}",
            plain.1
        );
        let (exit, result, report) = refused;
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (exit, &result, result_of(&report)),
            (1, &Value::Null, &Value::Null),
            "a record of start 2 that names {row} is none that a reuse writes behind no interrupted start: \
             the hit that it names is unread, and the cycle does not pass by it: {report}"
        );
        assert!(
            told.contains("cell-reuse.2") && told.contains("names an earlier start or a range"),
            "{report}"
        );
    }
}

/// A reuse record is held to the keys that its pass could read: the filled keys of the ledger's rows ahead of
/// the record's first count. Start 1 stops clean, start 2 is killed and start 3
/// stops clean, each with no fill, and start 4 sends the pattern. A record at start 1, which stands behind no
/// interrupted start, and a record at start 3, which stands behind the interrupted start 2, each name a hit of
/// the pattern's first key with other bytes, over a first count of 0: the ledger held no row as either pass
/// began. No pass at either start could read that key, which start 4
/// filled first, while the whole ledger admits each record: what such a record names is not read, so the
/// check of start 4 gives no result beside each, no pass and no `check:1`. The same tally at start 4,
/// whose first count stands behind the fill, is that start's own and fails the cycle with `check:1`.
///
/// A first count that takes in the fill of start 4 admits that key at start 1 and at start 3, and no writer
/// states one there: the pass of each ran ahead of each row of a later session. Such a record is refused in
/// words that name the first such row's session, whether it names the hit or, at start 3, a miss of the key,
/// and its cycle is no result. A check that holds a record to the keys of its rows alone fails the sound
/// cycle with `check:1` beside the hit and passes it beside the miss.
#[test]
fn a_reuse_record_at_a_start_ahead_of_the_cycle_s_first_fill_names_no_hit_of_a_key_that_a_later_start_filled()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| ());
    assert_eq!(first.stopped, Stopped::Clean, "{first:?}");
    cycle.ended(1);
    let second = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &second);
    tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |kill| {
        kill.store(true, Ordering::Release);
    });
    let third = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &third);
    let (third, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| ());
    assert_eq!(third.stopped, Stopped::Clean, "{third:?}");
    cycle.ended(3);
    let fourth = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fourth);
    // The tally of a pass that ended at its first read, a hit of `key` with other bytes, as a record of start
    // `ordinal` behind the interrupted start `earlier`, or behind none. The pass began over `began` rows of
    // the ledger and appended none.
    let met = |ordinal: u64, earlier: Option<u64>, (key, began): (u64, u64)| {
        let record = json!({
            "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": ordinal, "earlier": earlier,
            "read": 1, "keys": [key], "exact": 0, "other": [key], "missed": [], "pass": [began, began],
            "ranges": 0, "covered": 0,
        });
        let record: Reused = serde_json::from_value(record).unwrap();
        let name = record_name("reuse", ordinal);
        state::publish(dir, &name, line(&record).as_bytes()).unwrap();
    };
    let (last, (sent, lone, behind, own, taken), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (4, &given), |_| {
            let sent = fill(exercise, &given);
            let key = first_filled(exercise);
            let held = Book::open(dir, &exercise.header()).unwrap();
            let ledger = held.expect("the cycle's ledger").0;
            let rows = ledger.lines.len() as u64;
            let standing = standing_check(exercise);
            met(1, None, (key, 0));
            let lone = (standing, check_with(exercise, None, 4));
            std::fs::remove_file(dir.join(record_name("reuse", 1))).unwrap();
            // The records whose first count takes in the fill: the hit at each of the two starts, and at start
            // 3 the miss of the key beside an exact hit of the next one.
            let missing = || {
                let record = json!({
                    "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 3, "earlier": 2, "read": 2,
                    "keys": [key, filled(&ledger)[1].0], "exact": 1, "other": [], "missed": [key],
                    "pass": [rows, rows + 1], "ranges": 0, "covered": 0,
                });
                let record: Reused = serde_json::from_value(record).unwrap();
                let name = record_name("reuse", 3);
                state::publish(dir, &name, line(&record).as_bytes()).unwrap();
            };
            let taken = [(1, None, true), (3, Some(2), true), (3, Some(2), false)];
            let taken = taken.map(|(ordinal, earlier, hit)| {
                match hit {
                    true => met(ordinal, earlier, (key, rows)),
                    false => missing(),
                }
                let checked = check_with(exercise, None, 4);
                let name = record_name("reuse", ordinal);
                std::fs::remove_file(dir.join(&name)).unwrap();
                (name, checked)
            });
            met(3, Some(2), (key, 0));
            let behind = check_with(exercise, None, 4);
            met(4, None, (key, rows));
            (sent, lone, behind, check_with(exercise, None, 4), taken)
        });
    assert_eq!(
        (&last.stopped, sent),
        (&Stopped::Clean, (0, String::new())),
        "{last:?}"
    );
    let opens = super::super::cell::exercise::accepted_opens(dir, base, 4).unwrap();
    let (starts, sessions): (Vec<u64>, Vec<u64>) = opens.iter().copied().unzip();
    assert!(
        starts == [1, 2, 3, 4] && sessions.is_sorted() && sessions[2] < sessions[3],
        "premise: each start opened, and start 4 under a later session than start 3: {opens:?}"
    );
    let rows = cycle.ledger().lines;
    assert!(
        rows.iter().all(|row| row.session == sessions[3]),
        "premise: each row of the ledger stands under the session of start 4: {rows:?}"
    );
    let (standing, lone) = lone;
    let stood = tagged(&standing.1, "RESULT").expect("the standing RESULT");
    assert_eq!(
        (standing.0, stood["ok"].as_bool()),
        (0, Some(true)),
        "premise: the standing check passes the cycle: {}",
        standing.1
    );
    let roads = [
        (lone, "cell-reuse.1", "behind no interrupted start"),
        (behind, "cell-reuse.3", "behind the interrupted start 2"),
    ];
    for ((exit, result, report), name, row) in roads {
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (exit, &result, result_of(&report)),
            (1, &Value::Null, &Value::Null),
            "{name}, {row}, names a hit of a key that start 4 filled first: no read of its pass saw \
             the key, and the cycle is no result, with no pass and no `check:1`: {report}"
        );
        assert!(
            told.contains(name) && told.contains("is what admits it"),
            "{report}"
        );
    }
    for (name, (exit, result, report)) in taken {
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!(
            (exit, &result, result_of(&report)),
            (1, &Value::Null, &Value::Null),
            "{name} states a first count that takes in a row of start 4's session: no `reuse` writes it, and \
             the cycle neither fails on what the record names nor passes by it: {report}"
        );
        let row = format!("takes in a row under session {}", sessions[3]);
        assert!(told.contains(&name) && told.contains(&row), "{report}");
    }
    let (exit, result, report) = own;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:1")),
        "the same tally at start 4, behind the fill of its key, is that start's own: {report}"
    );
}

/// A settle record that does not read takes only the words on a settle record that was never stated out of the
/// report. Start 1 fills and stops clean, and start 2 is killed with no act and reads as one that was armed
/// with `late`: its owner left no record, and the bytes under its settle record's name are no record. The
/// check of start 3 misses the first filled key, which the clean stop of start 1 settled, and the cycle fails
/// on that miss. The report names both refusals beside it: the settle record that does not read, and the owner
/// that left no record. A judgment that takes each reason of the late rules for the one of an absent settle
/// record loses the second.
#[test]
fn a_settle_record_that_does_not_read_keeps_the_words_on_an_owner_that_left_no_record() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
        fill(exercise, &given)
    });
    assert_eq!(
        (&first.stopped, sent),
        (&Stopped::Clean, (0, String::new())),
        "{first:?}"
    );
    cycle.ended(1);
    let second = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &second);
    tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |kill| {
        kill.store(true, Ordering::Release);
    });
    let late = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 2, "instant": "late", "rounds": null, "pace_ms": null,
    });
    let late: Armed = serde_json::from_value(late).unwrap();
    state::publish(dir, &record_name("armed", 2), line(&late).as_bytes()).unwrap();
    state::publish(dir, &record_name("settle", 2), b"no record\n").unwrap();
    let key = first_filled(exercise);
    let third = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &third);
    let (third, checked, _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
        check_with(exercise, Some(key), 3)
    });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    let (exit, result, report) = checked;
    assert_eq!(
        (exit, &result["reason_code"], &report["missed_failing"]),
        (0, &json!("check:missed-fill"), &json!(1)),
        "premise: the miss of a fill that a clean stop settled fails the cycle: {report}"
    );
    let refused = report["refused"].as_str().unwrap_or_default();
    assert!(
        refused.contains("cell-settle.2")
            && refused.contains("start 2 was armed with late and its owner left no record"),
        "the report names the settle record that does not read and the owner that left no record: {report}"
    );
}

/// A start is interrupted where the start it stands behind left no clean stop, and an end record of status 0
/// alone reads as one. An end record of a failure, which an owner's command writes behind a tenure that ended
/// in error, and no end record, which a killed command leaves, both leave the start behind them interrupted:
/// `check` then judges the cycle and passes no standing line through unjudged.
#[test]
fn a_start_behind_a_failed_end_record_or_none_is_interrupted_and_one_behind_a_clean_stop_is_not() {
    for status in [Some(0), Some(1), None] {
        let row = format!("the end record of start 1 reads status {status:?}");
        let given = Given::default();
        let cycle = Cycle::new();
        let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (first, filled, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
            let filled = fill(exercise, &given);
            kill.store(status != Some(0), Ordering::Release);
            filled
        });
        assert_eq!(filled, (0, String::new()), "{row}");
        let ended = match status {
            Some(0) => {
                assert_eq!(first.stopped, Stopped::Clean, "{row}: {first:?}");
                Some(Ended::Clean)
            }
            Some(_) => Some(Ended::Failed),
            None => None,
        };
        if let Some(ended) = ended {
            let end = end_record(base, 1, ended);
            state::publish(dir, &record_name("end", 1), end.as_bytes()).unwrap();
        }
        assert_eq!(
            super::super::cell::exercise::end_status(dir, 1, base),
            Ok(status),
            "{row}"
        );
        let listed = || {
            let (_, opening) = last_open(exercise, &exercise.snapshot().unwrap()).unwrap();
            let all = Interrupted::all(dir, base, (2, &opening)).unwrap();
            all.iter().map(|start| start.ordinal).collect::<Vec<u64>>()
        };
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let (second, (older, plain, tapped), _) =
            tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
                (listed(), standing_check(exercise), check(exercise))
            });
        assert_eq!(second.open, Opened::Warm, "{row}: {second:?}");
        let report = cycle.report(2);
        if status == Some(0) {
            assert_eq!(older, Vec::<u64>::new(), "{row}: a clean stop");
            assert_eq!(plain.0, 0, "{row}: the standing check passes: {}", plain.1);
            assert_eq!(
                tapped, plain,
                "{row}: behind a clean stop the check prints the standing check's lines"
            );
            assert_eq!(report.get("interrupted"), None, "{row}: {report}");
            continue;
        }
        assert_eq!(older, [1], "{row}: start 2 stands behind an interruption");
        assert_eq!(
            (&report["interrupted"], &report["interruptions"]),
            (&json!(1), &json!(1)),
            "{row}: the check judged the cycle against the interrupted start 1: {report}"
        );
        let (exit, out) = &tapped;
        assert_eq!(*exit, 0, "{row}: the check judges the cycle: {out}");
        let printed = tagged(out, "RESULT").expect("a judged RESULT");
        assert_eq!(
            (report.get("result"), report.get("no_result")),
            (Some(&printed), Some(&Value::Null)),
            "{row}: the report holds the printed result and names no refusal: {report}"
        );
        let owed = cycle.record(1).expect("the record of start 1").owed;
        assert_eq!(
            (
                printed["ok"].as_bool(),
                &report["owed"],
                &report["missed_noted"]
            ),
            (Some(true), &json!(owed), &json!(0)),
            "{row}: every filled key is served behind the debt of start 1: {report}"
        );
    }
}

fn carried(dir: &Path, kind: &str, (from, to): (u64, u64)) {
    let text = state::read(dir, &record_name(kind, from)).unwrap();
    let mut value: Value = serde_json::from_str(text.expect("the record").trim_end()).unwrap();
    value["ordinal"] = to.into();
    let name = record_name(kind, to);
    state::publish(dir, &name, format!("{value}\n").as_bytes()).unwrap();
}

#[test]
fn a_fourth_start_given_a_held_instant_or_streaming_is_held_to_the_start_directly_ahead_of_it() {
    for (instant, clean) in [
        (Instant::PayloadWrite, true),
        (Instant::PayloadWrite, false),
        (Instant::Streaming, true),
        (Instant::Streaming, false),
    ] {
        let row = format!("{}, start 3 stopped cleanly: {clean}", instant.word());
        // Each start of the cycle is given the same instant and the same stream.
        let given = Given {
            instant: Some(instant),
            rounds: 2,
            pace_ms: 1,
            ..Given::default()
        };
        let cycle = Cycle::new();
        let exercise = &cycle.exercise;
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        // Start 1 is killed at its instant, and start 2 stops cleanly: the cycle holds an older interruption.
        let (_, ((exit, out), _), _) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
                driven(exercise, &given, kill)
            });
        assert_eq!(exit, 0, "{row}: {out}");
        assert!(
            out.ends_with(&format!("\nINSTANT {}\n", instant.word())),
            "{row}: the fill of start 1 relayed its instant: {out}"
        );
        let second = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &second);
        let (second, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| ());
        assert_eq!(
            (second.open, &second.stopped),
            (Opened::Warm, &Stopped::Clean),
            "{row}: {second:?}"
        );
        cycle.ended(2);
        // Start 3, the start directly ahead of the judged one, stops cleanly in the one arm and is killed in
        // the other.
        let third = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &third);
        let (third, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |kill| {
            kill.store(!clean, Ordering::Release);
        });
        assert_eq!(third.open, Opened::Warm, "{row}: {third:?}");
        if clean {
            assert_eq!(third.stopped, Stopped::Clean, "{row}: {third:?}");
            cycle.ended(3);
        }
        let fourth = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fourth);
        let (fourth, (exit, out), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (4, &given), |_| {
                check(exercise)
            });
        assert_eq!((fourth.open, parks), (Opened::Warm, 0), "{row}: {fourth:?}");
        let report = cycle.report(4);
        let why = report["no_result"].as_str().unwrap_or_default();
        match clean {
            true => {
                assert_eq!(
                    (exit, out.as_str(), report.get("interrupted")),
                    (1, "", None),
                    "{row}: the interruption of start 1 is none of start 4's: {report}"
                );
                assert!(
                    why.contains("stands behind no interrupted start"),
                    "{row}: {report}"
                );
            }
            false => {
                assert_eq!(
                    (
                        exit,
                        out.as_str(),
                        result_of(&report),
                        &report["interrupted"]
                    ),
                    (1, "", &Value::Null, &json!(3)),
                    "{row}: start 4 is judged behind the start directly ahead of it: {report}"
                );
                assert_eq!(
                    why,
                    format!(
                        "start 3 was armed with {} and its owner left no record",
                        instant.word()
                    ),
                    "{row}: the cycle is cut by the record of start 3 and of no older start: {report}"
                );
                assert!(cycle.record(3).is_none(), "{row}: start 3 left no record");
            }
        }
    }
}

#[test]
fn the_interruptions_of_a_distant_last_start_are_read_from_the_open_records_that_stand() {
    // Scanning every ordinal through `1 << 40` would exceed the child's 120-second timeout.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::crash_tests::the_interruptions_of_a_distant_last_start_are_read_from_the_open_records_that_stand",
        Duration::from_secs(120),
        || {
            let given = Given::default();
            let cycle = Cycle::new();
            let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let mut doubled = Doubled::new();
            let (_, filled, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
                let filled = fill(exercise, &given);
                kill.store(true, Ordering::Release);
                filled
            });
            assert_eq!(filled, (0, String::new()), "the fill of start 1");
            let far = 1 << 40;
            cycle.started(far, &given);
            for kind in ["gated", "open"] {
                carried(dir, kind, (1, far));
            }
            let admitted = last_open(exercise, &exercise.snapshot().unwrap());
            let (last, opening) = admitted.expect("the records of the distant start are admitted");
            let all = Interrupted::all(dir, base, (last, &opening)).unwrap();
            let found: Vec<u64> = all.iter().map(|start| start.ordinal).collect();
            assert_eq!(
                (last, found),
                (far, vec![1]),
                "the list reads the open records that stand, whatever the last start's ordinal"
            );
        },
    );
}

#[test]
fn a_reuse_and_a_check_refuse_an_interrupted_start_whose_open_stands_with_no_start_or_tenure_record()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, filled, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let filled = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        filled
    });
    assert_eq!(
        filled,
        (0, String::new()),
        "the fill behind which the kill lands"
    );
    cycle.started(2, &given);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let ledger = dir.join(super::super::cell::ledger::LEDGER);
    let (third, (refused, admitted), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
            // Start 1's open stands with no tenure record, and then with no start record.
            let refused = ["tenure", "start"].map(|kind| {
                let name = record_name(kind, 1);
                let kept = std::fs::read(dir.join(&name)).unwrap();
                std::fs::remove_file(dir.join(&name)).unwrap();
                let rows = std::fs::read(&ledger).unwrap();
                let connected = Cell::new(false);
                let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    connected.set(true);
                    commands::remote(exercise, acts, opening)
                };
                let exit = reusing(exercise, own_euid(), connect, &mut clock_us);
                let record = state::read(dir, &record_name("reuse", 3)).unwrap();
                let reused = (exit, connected.get(), record);
                let unreused = std::fs::read(&ledger).unwrap() == rows;
                let judged = check(exercise);
                let unjudged = std::fs::read(&ledger).unwrap() == rows;
                let report = state::read(dir, &record_name("check", 3)).unwrap();
                let report: Value = serde_json::from_str(report.unwrap().trim_end()).unwrap();
                state::publish(dir, &name, &kept).unwrap();
                (reused, judged, (unreused, unjudged), report)
            });
            let admitted = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            (refused, admitted)
        });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    for ((reused, judged, unwritten, report), kind) in refused.into_iter().zip(["tenure", "start"])
    {
        assert_eq!(
            reused,
            (2, false, None),
            "start 2 entered and left no open, so start 3 stands behind start 1, whose open stands with \
             no {kind} record: the reuse connects to no owner and publishes no record"
        );
        assert_eq!(
            judged,
            (1, String::new()),
            "no {kind} record: the check of that cycle prints no RESULT"
        );
        assert_eq!(
            unwritten,
            (true, true),
            "no {kind} record: the ledger holds its bytes behind the refused reuse and the refused check"
        );
        let why = report["no_result"].as_str().unwrap_or_default();
        assert!(
            why.contains(&format!("{kind} record")) || why.contains(&record_name(kind, 1)),
            "the judged start's report names the {kind} record of start 1: {report}"
        );
        assert_eq!(*result_of(&report), Value::Null);
    }
    assert_eq!(
        admitted, 0,
        "the reuse of the same cycle with the start and tenure records of start 1 in their place"
    );
}

#[test]
fn a_successor_s_exercise_is_refused_by_the_fill_the_reuse_and_the_check_ahead_of_any_act() {
    use super::super::cell::exercise::open_record;
    use super::super::cell::ledger::LEDGER;
    use super::super::cell::owner::OpenRecord;
    let given = Given::default();
    let cycle = Cycle::new();
    let (plain, dir) = (&cycle.exercise, cycle.dir());
    let beside = dir.parent().expect("the state directory's parent");
    let peer = crate::scratch::own_dir(beside, "peer", 0o700);
    let (open_dir, ledger_dir) = (peer.join("open"), peer.join("ledger"));
    for made in [&open_dir, &ledger_dir] {
        std::fs::create_dir(made).unwrap();
    }
    let former = OpenRecord {
        open: Opened::Warm,
        reason_code: "Open".to_owned(),
        reason: None,
        generation: Some(SESSION >> 32),
        session: Some(SESSION),
        owner_file: true,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    };
    let line = open_record(cycle.base(), 1, &former);
    state::publish(&open_dir, "open", line.as_bytes()).unwrap();
    let mut book = Book::create(&ledger_dir, &plain.header()).unwrap();
    book.append(Op::Fill, 0, 1, SESSION).unwrap();
    drop(book);
    // An exercise beside a former owner's records, one that names the successor's event alone, and one with
    // both: the former's ledger holds a row, above whose version a successor's pattern would be based.
    let peer_files = Some((open_dir.join("open"), ledger_dir.join(LEDGER)));
    let peered = Exercise {
        peer: peer_files.clone(),
        ..plain.clone()
    };
    let evented = Exercise {
        event: Event::Successor,
        ..plain.clone()
    };
    let both = Exercise {
        event: Event::Successor,
        peer: peer_files,
        ..plain.clone()
    };
    let successors = [&peered, &evented, &both];
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, (unfilled, filled), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
            let unfilled = successors.map(|successor| {
                let (made, mut out) = (Cell::new(false), Vec::new());
                let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    made.set(true);
                    commands::remote(exercise, acts, opening)
                };
                let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
                let exit = filling(successor, own_euid(), &given, connect, timing, &mut out);
                let written = Book::open(dir, &plain.header()).unwrap().is_some();
                (exit, made.get(), out.is_empty(), written)
            });
            let filled = fill(plain, &given);
            kill.store(true, Ordering::Release);
            (unfilled, filled)
        });
    assert_eq!(
        unfilled,
        [(2, false, true, false); 3],
        "the fill of a successor's exercise under the gated owner exits 2 with no connection made, no line \
         and no ledger"
    );
    assert_eq!(filled, (0, String::new()), "the fill of the cycle itself");
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let rows = cycle.ledger().lines.len();
    let (second, refused, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        successors.map(|successor| {
            let made = Cell::new(false);
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                made.set(true);
                commands::remote(exercise, acts, opening)
            };
            let reused = reusing(successor, own_euid(), connect, &mut clock_us);
            let recorded = state::read(dir, &record_name("reuse", 2)).unwrap();
            let reuse = (reused, made.replace(false), recorded.is_some());
            let mut out = Vec::new();
            let seams = (commands::answering, connect);
            let judged = successor.clone();
            let checked = checking(
                judged,
                (own_euid(), None),
                &seen,
                seams,
                &mut clock_us,
                &mut out,
            );
            let reported = state::read(dir, &record_name("check", 2)).unwrap();
            let check = (checked, made.get(), out.is_empty(), reported.is_some());
            (reuse, check)
        })
    });
    std::fs::remove_dir_all(&peer).unwrap();
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    for (reuse, check) in refused {
        assert_eq!(
            reuse,
            (2, false, false),
            "the reuse of a successor's exercise exits 2 with no connection made and no record"
        );
        assert_eq!(
            check,
            (2, false, true, false),
            "the check of a successor's exercise exits 2 with no connection made, no line and no report"
        );
    }
    assert_eq!(
        cycle.ledger().lines.len(),
        rows,
        "no refused command appends a row"
    );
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
        unreserved(dir, 2);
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
    let repeated = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
    unreserved(dir, 2);
    let ended = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
    assert_eq!(
        (repeated, ended, rows() - before),
        (2, 1, 0),
        "a reuse behind the end of the last start's owner sends nothing: a first attempt is told of that \
         end with exit 1, and one behind the record of an earlier reuse of that start exits 2 at its head"
    );
}

/// A connection that hands each call on and changes the answer to a read: the session of the reply where
/// `strayed`, and else the owner's own judgment of a hit, which then reads as judged in error over the same
/// bytes.
struct Misread<C> {
    call: C,
    strayed: bool,
}

impl<C: Call> Call for Misread<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.call.call(request)?;
        if request.op != Op::Get {
            return Ok(reply);
        }
        if self.strayed {
            reply.session ^= 1;
        } else if let Replied::Hit { judged_error, .. } = &mut reply.replied {
            *judged_error = true;
        }
        Ok(reply)
    }
}

#[test]
fn a_reuse_takes_no_read_under_another_session_and_counts_no_hit_the_owner_judged_in_error_as_exact()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let rows = || {
        let held = Book::open(dir, &exercise.header()).unwrap();
        held.expect("the cycle's ledger").0.lines.len()
    };
    let (first, strayed, judged) = behind_a_kill(&cycle, || {
        let misread = |strayed: bool| {
            move |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(Misread { call, strayed })
            }
        };
        let tally = || -> Reused { recorded(dir, "reuse", 2, base).unwrap().unwrap() };
        let before = rows();
        let first = {
            let held = Book::open(dir, &exercise.header()).unwrap();
            let keys = filled(&held.expect("the cycle's ledger").0);
            keys.first().map(|(key, _)| *key)
        };
        let strayed = reusing(exercise, own_euid(), misread(true), &mut clock_us);
        let strayed = (strayed, rows() - before, tally());
        unreserved(dir, 2);
        let judged = reusing(exercise, own_euid(), misread(false), &mut clock_us);
        let judged = (judged, rows() - before, tally());
        (first, strayed, judged)
    });
    let first = first.expect("a key whose last ledger row is a fill");
    let (exit, appended, tally) = strayed;
    assert_eq!(
        (
            exit,
            appended,
            tally.read,
            tally.keys.as_slice(),
            tally.exact,
            tally.other.len()
        ),
        (1, 0, 1, [first].as_slice(), 0, 0),
        "a read answered under another session than the open record's is no hit: the reuse ends there \
         with exit 1, refills nothing and counts no exact hit, and its record lists the key of that read, \
         which it noted ahead of the read's answer"
    );
    let (exit, appended, tally) = judged;
    assert_eq!(
        (
            exit,
            appended,
            tally.read,
            tally.keys.as_slice(),
            tally.exact,
            tally.other.as_slice()
        ),
        (0, 0, 1, [first].as_slice(), 0, [first].as_slice()),
        "a hit that the owner judged in error is no hit with exact bytes, whatever its bytes read: the \
         reuse names its key among the hits with other bytes and refills nothing"
    );
}

#[test]
fn an_answer_with_no_reuse_or_of_another_start_or_count_or_with_more_covered_than_ranges_is_refused()
 {
    let tally = reuse_record(2, 0);
    let answer = |earlier: u64, ranges: u64, covered: u64| {
        let reuse = super::instants::Reuse {
            earlier,
            ranges,
            covered,
        };
        super::crash::stated(Some(reuse), &tally)
    };
    assert_eq!(
        (answer(1, 2, 1), answer(1, 2, 2)),
        (Ok(1), Ok(2)),
        "an answer of the tally's earlier start and count of ranges states its covered count"
    );
    let absent = super::crash::stated(None, &tally).unwrap_err();
    assert!(absent.contains("states nothing"), "{absent}");
    let another = answer(3, 2, 2).unwrap_err();
    assert!(another.contains("2 ranges of start 3"), "{another}");
    let recounted = answer(1, 3, 2).unwrap_err();
    assert!(recounted.contains("3 ranges of start 1"), "{recounted}");
    let over = answer(1, 2, 3).unwrap_err();
    assert!(over.contains("3 of 2 ranges covered"), "{over}");
}

#[test]
fn a_reuse_exits_1_with_no_range_covered_behind_an_answer_that_counts_other_ranges_than_its_own() {
    let given = Given {
        instant: Some(Instant::PayloadWrite),
        ..Given::default()
    };
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, ((exit, out), live), parks) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
            driven(exercise, &given, kill)
        });
    assert_eq!((exit, live, parks), (0, true, 1), "{out}");
    let record = cycle.record(1).expect("the owner's record");
    assert_eq!(record.ranges.len(), 1, "{record:?}");
    // At the start of tenure 2, the owner counts the same held range twice.
    let mut twice = record.clone();
    twice.ranges.push(record.ranges[0]);
    let name = record_name("instant", 1);
    state::publish(dir, &name, line(&twice).as_bytes()).unwrap();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, reused, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        state::publish(dir, &name, line(&record).as_bytes()).unwrap();
        reusing(exercise, own_euid(), commands::remote, &mut clock_us)
    });
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        (reused, tally.ranges, tally.covered, tally.exact),
        (1, 1, 0, 1),
        "an answer that counts 2 ranges ends a reuse of 1 range behind its first refill, with none recorded \
         as covered: {tally:?}"
    );
}

#[test]
fn a_reuse_exits_2_ahead_of_its_connection_where_a_ledger_row_stands_under_a_session_above_the_open_s()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (reused, connected, appended, record) = behind_a_kill(&cycle, || {
        let (_, opening) = last_open(exercise, WORKLOAD).unwrap();
        let above = opening.session.expect("the session of the last open") + (1 << 32);
        let planted = {
            let held = Book::open(dir, &exercise.header()).unwrap();
            let (ledger, mut book) = held.expect("the cycle's ledger");
            let (key, version) = filled(&ledger)[0];
            book.append(Op::Fill, key, version, above).unwrap();
            ledger.lines.len() + 1
        };
        let connected = Cell::new(false);
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            connected.set(true);
            commands::remote(exercise, acts, opening)
        };
        let reused = reusing(exercise, own_euid(), connect, &mut clock_us);
        let held = Book::open(dir, &exercise.header()).unwrap();
        let rows = held.expect("the cycle's ledger").0.lines.len();
        let record = state::read(dir, &record_name("reuse", 2)).unwrap();
        (reused, connected.get(), rows - planted, record)
    });
    assert_eq!(
        (reused, connected, appended, record),
        (2, false, 0, None),
        "a refill of a session above the last open's is a row of no tenure up to that open: the reuse \
         connects to no owner, appends no row and leaves no record"
    );
}

/// `behind_a_kill_and_a_killed_fill` kills the first tenure of `cycle` with no command sent, runs the second to
/// the end of a fill with no instant and kills it, and runs `commands` in the third. The fill's start is then
/// start 2, whose session lies above the session of start 1.
fn behind_a_kill_and_a_killed_fill<T: Send>(
    cycle: &Cycle,
    commands: impl FnOnce() -> T + Send,
) -> T {
    let given = Given::default();
    let exercise = &cycle.exercise;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (), _) = tenure(cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        kill.store(true, Ordering::Release);
    });
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    let second = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &second);
    let (_, filled, _) = tenure(cycle, (&mut rig, &mut doubled), (2, &given), |kill| {
        let filled = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        filled
    });
    assert_eq!(filled, (0, String::new()), "the fill of start 2");
    let third = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &third);
    let (third, done, _) = tenure(cycle, (&mut rig, &mut doubled), (3, &given), |_| commands());
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    done
}

/// `relabeled` plants, behind the kill of start 2, a ledger whose first rows stand under a session that no accepted
/// open of the cycle names. The answer of start 2 reads as an ask behind its first fills leaves it, with each
/// first fill acknowledged and owed, so the session's later rows stand above that count as an owner that served
/// on leaves them. The ledger's first rows, up to the row of the first key that the pattern fills once and two at
/// the least, are rewritten under the session of start 1, which lies below the session of start 2, and the open
/// record of start 1, which left no end record, is rewritten as a refused one, which names no session. It
/// returns that key, that session and the ledger's text as it stood.
fn relabeled(exercise: &Exercise) -> (u64, u64, String) {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let answer = Record::read(dir, base, 2).unwrap();
    let mut answer = answer.expect("the answer to the fill's ask");
    (answer.acked, answer.owed) = (KEYS, KEYS);
    state::publish(dir, &record_name("instant", 2), line(&answer).as_bytes()).unwrap();
    let rows = {
        let held = Book::open(dir, &exercise.header()).unwrap();
        held.expect("the cycle's ledger").0
    };
    let ((key, _), own) = (filled(&rows)[0], second_session(dir));
    let open = state::read(dir, &record_name("open", 1)).unwrap();
    let open: Value = serde_json::from_str(open.expect("the open record").trim_end()).unwrap();
    let lower = open["session"].as_u64().expect("the session of start 1");
    assert!(
        lower < own,
        "the session of start 1 lies below that of start 2"
    );
    refuse(dir, 1);
    let count = usize::try_from(key + 1).unwrap().max(2);
    let (own, other) = (
        format!("\"session\":{own}}}"),
        format!("\"session\":{lower}}}"),
    );
    let kept = std::fs::read_to_string(dir.join(LEDGER)).unwrap();
    // The file's first line is the ledger's header, and row `at` of the ledger is line `at + 1`.
    let row = |(at, row): (usize, &str)| match (1..=count).contains(&at) {
        true => format!("{}\n", row.replace(&own, &other)),
        false => format!("{row}\n"),
    };
    let text: String = kept.lines().enumerate().map(row).collect();
    std::fs::write(dir.join(LEDGER), text).unwrap();
    (key, lower, kept)
}

/// Two owed fill rows of the interrupted session that stand under a lower session, which no open names, bind
/// nothing where the rule on missed fills passes over them: behind an answer to an ask the session's later rows
/// fill its owed count, and the miss of a key that only such a row filled would pass. `check` refuses the
/// ledger, and the same ledger with every row under the open's session fails on that miss.
#[test]
fn a_check_is_no_result_where_owed_fill_rows_stand_under_a_session_that_no_accepted_open_names() {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (unbound, bound, lower) = behind_a_kill_and_a_killed_fill(&cycle, || {
        let (key, lower, kept) = relabeled(exercise);
        let unbound = check_with(exercise, Some(key), 3);
        std::fs::write(dir.join(LEDGER), kept).unwrap();
        (unbound, check_with(exercise, Some(key), 3), lower)
    });
    let (exit, result, report) = unbound;
    assert_eq!(
        (exit, &result, result_of(&report)),
        (1, &Value::Null, &Value::Null),
        "the miss of a key whose one fill row stands under a session of no open: {report}"
    );
    let why = report["no_result"].as_str().unwrap_or_default();
    let refusal = format!("a row under session {lower}, which no accepted open of the cycle names");
    assert!(why.contains(&refusal), "{report}");
    let (exit, result, report) = bound;
    assert_eq!(
        (exit, &result["reason_code"], &report["missed_failing"]),
        (0, &json!("check:missed-fill"), &json!(1)),
        "the same rows under the session of the open of start 2: the miss of an owed fill fails: {report}"
    );
}

#[test]
fn a_reuse_exits_2_ahead_of_its_connection_where_a_ledger_row_stands_under_a_session_that_no_accepted_open_names()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let refused = behind_a_kill_and_a_killed_fill(&cycle, || {
        relabeled(exercise);
        let rows = || {
            let held = Book::open(dir, &exercise.header()).unwrap();
            held.expect("the cycle's ledger").0.lines.len()
        };
        let (connected, before) = (Cell::new(false), rows());
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            connected.set(true);
            commands::remote(exercise, acts, opening)
        };
        let reused = reusing(exercise, own_euid(), connect, &mut clock_us);
        let record = state::read(dir, &record_name("reuse", 3)).unwrap();
        (reused, connected.get(), rows() - before, record)
    });
    assert_eq!(
        refused,
        (2, false, 0, None),
        "a row under a session below the last open's that no accepted open names is a row of no command of \
         the cycle: the reuse connects to no owner, appends no row and leaves no record"
    );
}

/// `reuse` selects the cycle's last start once and dials under that start's open. It reads the last start's
/// ordinal again ahead of the dial and behind it: a later start that stands at one of those reads is refused
/// there, also where it opened under the session of the start before it, and the reuse sends no request. Neither
/// read tells a start that opens behind the second one. A reuse that ends at one of the two reads ends ahead of
/// its reservation: it leaves neither the reservation nor a reuse record, where the reuse that reads and
/// refills leaves both.
#[test]
fn a_reuse_exits_1_with_no_request_where_a_later_start_opens_between_its_selection_and_its_first_read()
 {
    use super::instants::LISTED;
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let rows = || {
        let held = Book::open(dir, &exercise.header()).unwrap();
        held.expect("the cycle's ledger").0.lines.len()
    };
    // Where start 3 opens, under the session of start 2: in the reuse's lookup of the interrupted start, which
    // stands behind its selection of start 2, in its dial, or nowhere.
    let places = ["earlier", "dial", ""];
    let runs = behind_a_kill(&cycle, || {
        let session = second_session(dir);
        places.map(|at| {
            let planted = Rc::new(RefCell::new(Vec::new()));
            let (names, cycled) = (Rc::clone(&planted), exercise.clone());
            let plant: Rc<dyn Fn()> = Rc::new(move || {
                *names.borrow_mut() = later(&cycled, (3, session), false);
            });
            let hooked = Rc::clone(&plant);
            let hook = move |reader: &str| {
                if at == "earlier" && reader == "earlier" {
                    hooked();
                }
            };
            LISTED.with(|listed| *listed.borrow_mut() = Some(Box::new(hook)));
            let (made, sent, before) = (Cell::new(false), Cell::new(0), rows());
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                made.set(true);
                if at == "dial" {
                    plant();
                }
                let call = commands::remote(exercise, acts, opening)?;
                let (sent, lost) = (&sent, false);
                Ok(Losing { call, sent, lost })
            };
            let exit = reusing(exercise, own_euid(), connect, &mut clock_us);
            LISTED.with(|listed| listed.borrow_mut().take());
            let last = last_open(exercise, WORKLOAD).map(|(last, _)| last);
            for name in planted.borrow().iter() {
                std::fs::remove_file(dir.join(name)).unwrap();
            }
            // What the reuse left of its attempt, the reservation and the reuse record, each taken away for
            // the next run.
            let left = ["reuse-attempt", "reuse"]
                .map(|kind| std::fs::remove_file(dir.join(record_name(kind, 2))).is_ok());
            (exit, made.get(), sent.get(), rows() - before, last, left)
        })
    });
    let [ahead, dialing, none] = runs;
    let neither = [false, false];
    assert_eq!(
        (ahead, dialing),
        (
            (1, false, 0, 0, Ok(3), neither),
            (1, true, 0, 0, Ok(3), neither)
        ),
        "a start that opened under the same session behind the reuse's selection is another start: the reuse \
         asks for a connection only where that start opened in the dial, sends no request, appends no row and \
         leaves neither a reservation nor a reuse record"
    );
    let (exit, made, sent, appended, last, left) = none;
    assert!(
        exit == 0 && made && sent > 0 && appended > 0 && last == Ok(2) && left == [true, true],
        "behind no later start the same reuse reads and refills and leaves its reservation and its record: \
         exit {exit}, {sent} requests, {appended} rows, {left:?}"
    );
}

#[test]
fn a_reuse_with_no_pattern_record_exits_1_behind_an_ended_owner_or_a_refused_open_and_2_while_served()
 {
    use super::super::cell::exercise::open_record;
    use super::super::cell::owner::OpenRecord;
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let reuse = || reusing(exercise, own_euid(), commands::remote, &mut clock_us);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, served, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| reuse());
    assert_eq!(
        (first.open, &first.stopped),
        (Opened::Cold, &Stopped::Clean),
        "{first:?}"
    );
    assert_eq!(
        served, 2,
        "a reuse behind a serving owner refuses a cycle that no fill gave a pattern record"
    );
    cycle.ended(1);
    assert_eq!(
        reuse(),
        1,
        "the end of the last start's owner is told ahead of the absent pattern record"
    );
    cycle.started(2, &given);
    let refused = OpenRecord {
        open: Opened::Refused,
        reason_code: "Unloadable".to_owned(),
        reason: None,
        stop: None,
        generation: None,
        session: None,
        owner_file: false,
        fallback: false,
        unproven: false,
        cut: None,
    };
    let text = open_record(cycle.base(), 2, &refused);
    state::publish(dir, &record_name("open", 2), text.as_bytes()).unwrap();
    assert_eq!(
        reuse(),
        1,
        "a refused open of the last start is told ahead of the absent pattern record"
    );
    let left = ["reuse", "ask"].map(|kind| state::read(dir, &record_name(kind, 2)).unwrap());
    assert_eq!(left, [None, None], "and the reuse asks and records nothing");
}

const SESSION: u64 = (1 << 32) | 2;
/// A stream of one act and one refilled key, for the cases whose start was armed with no stream.
const ONE: Stream = Stream {
    acts: 1,
    refilled: 1,
    written: 1,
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

/// The accepted opens of a cycle in which every row of `ledger` stands under one: each interrupted start's own,
/// and behind them one further start for each other session that `ledger` holds a row under.
fn opens_of(interrupted: &[Interrupted], ledger: &Ledger) -> Vec<(u64, u64)> {
    let own = |start: &Interrupted| Some((start.ordinal, start.session?));
    let mut opens: Vec<(u64, u64)> = interrupted.iter().filter_map(own).collect();
    for line in &ledger.lines {
        if opens.iter().all(|&(_, session)| session != line.session) {
            let last = opens.iter().map(|&(ordinal, _)| ordinal).max();
            opens.push((last.unwrap_or(0) + 1, line.session));
        }
    }
    opens
}

#[test]
fn a_miss_fails_behind_a_last_binding_fill_and_passes_behind_an_invalidation_or_no_binding_row() {
    let (fill, gone, later) = (Op::Fill, Op::Invalidate, SESSION + 2);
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
        cut(&kept, [1, 1]),
        (0, 1),
        "the invalidation in flight stands behind the pattern's one row and ahead of a later session's \
         row of another key: it binds there, behind the owed fill of its key"
    );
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

/// The rows of a tenure that stopped clean bind in the ledger's order beside those of the interrupted sessions.
/// Start 1 fills key 0 and stops clean, start 2 is interrupted, and key 0 misses at start 3: the miss fails. Where
/// the session of start 2 holds a later invalidation of key 0, which binds wherever it lies, and a fill of it
/// beyond that session's `owed`, the invalidation is the key's last binding row and the miss fails nothing. That
/// fill stands above the low count of start 2, so the cycle has no verdict.
#[test]
fn a_binding_invalidation_behind_the_fill_of_a_clean_tenure_excuses_the_miss_of_its_key() {
    let (clean, judging) = (SESSION - (1 << 32), SESSION + (1 << 32));
    let missed = BTreeSet::from([0]);
    let rule = |rows: &[(Op, u64, u64, u64)], record: Option<Record>| {
        let interrupted = Interrupted {
            ordinal: 2,
            session: Some(SESSION),
            armed: None,
            record,
            settled: None,
        };
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 1, "result": result});
        let whole = Stream {
            acts: 3,
            refilled: 1,
            written: 3,
        };
        let opens = [(1, clean), (2, SESSION), (3, judging)];
        let (report, verdict) = ruled(
            (&[interrupted], &opens),
            None,
            (&rows_of(rows), whole, None),
            &missed,
            (result, report),
        );
        let verdict = verdict.map(|result| (result["ok"].clone(), result["reason_code"].clone()));
        let counts = ["missed_failing", "missed_passing"].map(|member| report[member].as_u64());
        (verdict, counts)
    };
    let filled = (Op::Fill, 0, 1, clean);
    assert_eq!(
        rule(&[filled], None),
        (
            Ok((json!(false), json!("check:missed-fill"))),
            [Some(1), Some(0)]
        ),
        "the fill of the clean tenure is the key's last binding row"
    );
    let mut answer = held_record("asked", (1, 1), &[]);
    (answer.ask, answer.acked, answer.owed) = (Some(1), 2, 1);
    let invalidated = [
        filled,
        (Op::Invalidate, 0, 1, SESSION),
        (Op::Fill, 0, 2, SESSION),
    ];
    let (verdict, counts) = rule(&invalidated, Some(answer));
    assert_eq!(
        counts,
        [Some(0), Some(1)],
        "a later invalidation under the interrupted session binds behind the clean tenure's fill"
    );
    let refusal = verdict.expect_err("a miss of a fill above the count of start 2");
    assert!(
        refusal.contains("the record of start 2 is an answer that counts 1 owed acts")
            && refusal.contains("missed, {0} were"),
        "the refill of key 0 stands above the count, so its miss is no failure and no pass: {refusal}"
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
        "tries": {
            "pool_gate": 0, "shard_gates": 0, "capture_owner": 0,
            "capture_lane": {
                "sample": 0, "continuation": 0, "certification": 0, "extension": 0, "placement": 0,
                "open": 0,
            },
        },
        "acked": 4, "owed": 4, "in_flight": null, "ranges": ranges, "unlisted_rise": 0,
        "reuse": null,
    });
    serde_json::from_value(record).unwrap()
}

/// A reuse record of a pass over a ledger whose first row fills key 0: the pass began behind that one row,
/// read the key, met the pattern's bytes and refilled it, and the row of its refill stands behind its first
/// count. A case that hands it beside a ledger whose pass could read more states that count itself.
fn reuse_record(ranges: u64, covered: u64) -> Reused {
    let record = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 2, "earlier": 1,
        "read": 1, "keys": [0], "exact": 1, "other": [], "missed": [], "pass": [1, u64::MAX],
        "ranges": ranges, "covered": covered,
    });
    serde_json::from_value(record).unwrap()
}

/// A reuse record of a reuse that ended at the hit of `key` with other bytes, the first key it read: the key is
/// read and counts as neither an exact hit nor a miss. A pass writes it over a ledger whose first filled key
/// is `key`; the admission holds a record to the set of the filled keys that its pass could read and to no
/// order of them. Such a pass appends no row, and the record states the largest first count, behind every row
/// of any ledger, so a
/// case hands it beside any ledger that holds `key` as a filled key.
fn met_record(ranges: u64, covered: u64, key: u64) -> Reused {
    let mut record = reuse_record(ranges, covered);
    (record.other, record.keys, record.exact) = (vec![key], vec![key], 0);
    record.pass = [u64::MAX; 2];
    record
}

#[test]
fn a_cycle_that_missed_its_instant_its_coverage_or_its_stream_is_no_result() {
    let (payload, suffix) = ("payload-write-outstanding", "suffix-write-outstanding");
    let stream = [(Op::Fill, 0, 1, SESSION); 16];
    // Each reuse record of the case is of start 2, whose open stands under a session of its own.
    let recovery = SESSION + 2;
    let judge = |word: &str,
                 record: Option<Record>,
                 reused: Option<Reused>,
                 rows: &[(Op, u64, u64, u64)]| {
        let interrupted = Interrupted {
            ordinal: 1,
            session: Some(SESSION),
            armed: (!word.is_empty()).then(|| armed(word, (word == "streaming").then_some(2))),
            record,
            settled: None,
        };
        let why = unreached(
            &interrupted,
            reused.as_ref(),
            Stream {
                acts: 10,
                refilled: 3,
                written: 10,
            },
            &rows_of(rows),
            &[(1, SESSION), (2, recovery)],
        );
        why.unwrap_or_default()
    };
    let cut = |word: &str, record: Option<Record>, reused: Option<Reused>, rows: usize| {
        judge(word, record, reused, &stream[..rows])
    };
    let two = [[4096, 8192], [12288, 16384]];
    assert_eq!(cut("", None, None, 16), "", "a start with no instant");
    assert!(cut(payload, None, None, 0).contains("left no record"));
    let mut asked = held_record("asked", (1, 1), &[]);
    assert!(
        cut("streaming", Some(asked.clone()), None, 12).contains("is no answer to an ask"),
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
    // The pass of start 2 refilled key 0, and the row of that refill stands under the session of start 2.
    let refilled = [(Op::Fill, 0, 1, SESSION), (Op::Fill, 0, 1, recovery)];
    let covering = |reused: Reused| judge(payload, ranged(), Some(reused), &refilled);
    assert!(cut(payload, ranged(), None, 0).contains("covers 0 of the 2 ranges"));
    let partly = covering(reuse_record(2, 1));
    assert!(partly.contains("covers 1 of the 2 ranges"), "{partly}");
    let unbacked = cut(payload, ranged(), Some(reuse_record(2, 1)), 1);
    assert!(
        unbacked.contains("covers 0 of the 2 ranges"),
        "a range covered behind no fill under the session of the record's start: {unbacked}"
    );
    let other = covering(reuse_record(1, 1));
    assert!(
        other.contains("covers 0 of the 2 ranges"),
        "another start's ranges: {other}"
    );
    assert_eq!(covering(reuse_record(2, 2)), "");
    assert!(
        cut(payload, ranged(), Some(reuse_record(2, 2)), 1).contains("covers 0 of the 2 ranges"),
        "every range covered behind no fill under the session of the record's start"
    );
    // The rows ahead of the pass hold no filled key: the pass began behind a fill and the invalidation of
    // its key.
    let emptied = [(Op::Fill, 0, 1, recovery), (Op::Invalidate, 0, 1, recovery)];
    let mut behind = reuse_record(2, 2);
    behind.pass[0] = 2;
    assert!(
        judge(payload, ranged(), Some(behind), &emptied).contains("covers 0 of the 2 ranges"),
        "a reuse record that lists a key read over a ledger that holds no filled key covers nothing"
    );
    let mut foreign = reuse_record(2, 2);
    foreign.earlier = Some(3);
    assert!(
        covering(foreign).contains("covers 0 of the 2 ranges"),
        "a reuse record of another interrupted start covers nothing of this one"
    );
    let mut elsewhere = met_record(2, 0, 0);
    elsewhere.earlier = Some(3);
    assert!(
        cut(payload, ranged(), Some(elsewhere), 1).contains("covers 0 of the 2 ranges"),
        "a hit with other bytes that a reuse behind another interrupted start read ends no reuse of this one"
    );
    assert!(
        covering(reuse_record(2, 3)).contains("covers 0 of the 2 ranges"),
        "a reuse record that states 3 of its 2 ranges covered covers nothing"
    );
    let changed = met_record(2, 0, 0);
    assert_eq!(
        cut(payload, ranged(), Some(changed), 1),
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
        settled: None,
    };
    let mut mixed = stream[..15].to_vec();
    mixed.push((Op::Fill, 0, 1, SESSION + 2));
    assert_eq!(
        unreached(
            &streamed,
            None,
            Stream {
                acts: 10,
                refilled: 3,
                written: 10,
            },
            &rows_of(&mixed),
            &[]
        ),
        None,
        "a later session's row is no act of the stream"
    );
    let sent = cut("streaming", Some(asked), None, 16);
    assert!(sent.contains("the stream's last act"), "{sent}");
}

/// A reuse record earns its coverage by the ledger's fills under the session of its own start. Start 1 held
/// with two ranges recorded and wrote the pattern's four fills; the pass of start 2 states its coverage. One
/// tally that states both ranges covered behind one exact hit, of key 0, is judged over four ledgers: with no
/// row of start 2's session the cycle is no result; with the refill of key 0 under that session it passes,
/// one row for two ranges; with that fill under the interrupted session alone, and with a fill of another key
/// under start 2's session, it is no result. A tally of two exact hits that states both ranges covered needs
/// the row of each, and with one row reads as not covered; the same tally with one range covered is of a
/// pass that ended on its second refill, and keeps that range behind one row. A tally that counts its
/// acknowledged refills needs the rows of those keys alone. A row counts only at the key's version, and two
/// such rows of one key under the session count for nothing, so that no key of the record counts. A hit
/// with other bytes stands
/// ahead of the rule. The report's `covered` is the count that the
/// rule reads.
#[test]
fn a_reuse_record_s_coverage_counts_only_behind_the_fills_of_its_exact_hits_under_its_own_start_s_session()
 {
    let (payload, recovery) = ("payload-write-outstanding", SESSION + (1 << 32));
    let two = [[4096, 8192], [12288, 16384]];
    let pattern = [0, 3, 4, 5].map(|key| (Op::Fill, key, 1, SESSION));
    let rule = |reused: &Reused, refills: &[(Op, u64, u64, u64)]| {
        let rows: Vec<_> = pattern.iter().chain(refills).copied().collect();
        // Each pass of the case began behind the pattern's four rows.
        let mut reused = reused.clone();
        reused.pass = [4, u64::MAX];
        let reused = &reused;
        // The hold counts each row of its session, so the rows of each ledger are placed against it.
        let mut hold = held_record(payload, (1, 0), &two);
        hold.acked = rows.iter().filter(|row| row.3 == SESSION).count() as u64;
        let interrupted = [Interrupted {
            ordinal: 1,
            session: Some(SESSION),
            armed: Some(armed(payload, None)),
            record: Some(hold),
            settled: None,
        }];
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let whole = Stream {
            acts: 4,
            refilled: 1,
            written: 4,
        };
        let (report, verdict) = ruled(
            (&interrupted, &[(1, SESSION), (2, recovery)]),
            Some(reused),
            (&rows_of(&rows), whole, None),
            &BTreeSet::new(),
            (result, report),
        );
        let verdict = verdict.map(|result| result["reason_code"].clone());
        (verdict, report["covered"].clone())
    };
    let passes = (Ok(json!("opened warm")), json!(2));
    let uncovered = |(verdict, covered): (Result<Value, String>, Value), covers: u64, row: &str| {
        let why = match verdict {
            Err(why) => why,
            Ok(result) => panic!("{row}: the cycle reads {result}"),
        };
        let wanted = format!("the reuse covers {covers} of the 2 ranges");
        assert!(why.contains(&wanted), "{row}: {why}");
        assert_eq!(covered, json!(covers), "{row}: the report's count");
    };
    let refill = |key: u64, session: u64| (Op::Fill, key, 1, session);
    let once = reuse_record(2, 2);
    uncovered(rule(&once, &[]), 0, "no fill under the session of start 2");
    assert_eq!(
        rule(&once, &[refill(0, recovery)]),
        passes,
        "the refill of the credited key under the session of the record's start: one row earns both ranges"
    );
    let interrupted = "a fill of the credited key under the interrupted session alone";
    uncovered(rule(&once, &[refill(0, SESSION)]), 0, interrupted);
    let another = "a fill of key 3, which the record does not credit, under the session of start 2";
    uncovered(rule(&once, &[refill(3, recovery)]), 0, another);
    let versioned = "a fill of the credited key at another version than its fill's";
    uncovered(rule(&once, &[(Op::Fill, 0, 2, recovery)]), 0, versioned);
    let doubled =
        "two refills of the credited key under the session of start 2, which two passes wrote";
    let both = [refill(0, recovery), refill(0, recovery)];
    uncovered(rule(&once, &both), 0, doubled);
    // A pass that ended at a hit with other bytes behind one refill: the hit stands ahead of the rule.
    let mut met = reuse_record(2, 1);
    (met.read, met.keys, met.other) = (2, vec![0, 3], vec![3]);
    assert_eq!(
        rule(&met, &[]),
        (Ok(json!("check:1")), json!(0)),
        "a hit with other bytes beside a range covered behind no row fails the cycle with `check:1`"
    );
    let mut twice = reuse_record(2, 2);
    (twice.read, twice.keys, twice.exact) = (2, vec![0, 3], 2);
    assert_eq!(
        rule(&twice, &[refill(0, recovery), refill(3, recovery)]),
        passes,
        "every range covered behind the row of each exact hit"
    );
    let short = "every range covered behind the row of one exact hit of two";
    uncovered(rule(&twice, &[refill(0, recovery)]), 0, short);
    // The pass ended on its second refill, which the owner did not acknowledge: one row, one range.
    twice.covered = 1;
    let ended = "one range covered by a pass that ended on its second refill";
    uncovered(rule(&twice, &[refill(0, recovery)]), 1, ended);
    uncovered(rule(&twice, &[]), 0, "one range covered behind no row");
    // A pass behind `late` went on past the refill of key 3, which the owner left with no acknowledgment, and
    // ended behind the acknowledged refill of key 0: that record credits key 0 alone.
    let mut counted = reuse_record(2, 2);
    (counted.read, counted.keys, counted.exact) = (2, vec![3, 0], 2);
    (counted.unacked, counted.acked) = (vec![3], Some(1));
    assert_eq!(
        rule(&counted, &[refill(0, recovery)]),
        passes,
        "a record that counts one refill acknowledged needs the row of that key alone"
    );
    let unacked = "a fill of the key whose refill the record names as left with no acknowledgment";
    uncovered(rule(&counted, &[refill(3, recovery)]), 0, unacked);
}

#[test]
fn two_counts_of_missed_fills_that_differ_are_no_result_and_other_bytes_read_check_1() {
    let interrupted = Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: None,
        record: Some(held_record("asked", (0, 0), &[])),
        settled: None,
    };
    let acts = [
        (Op::Fill, 0, 1, SESSION),
        (Op::Fill, 3, 1, SESSION),
        (Op::Fill, 4, 1, SESSION),
    ];
    let (ledger, missed) = (rows_of(&acts), BTreeSet::from([0]));
    let pattern = Stream {
        acts: 3,
        refilled: 1,
        written: 3,
    };
    let rule = |standing: &str, counted: u64, reused: Option<&Reused>| {
        let result = json!({"ok": standing == "opened warm", "reason_code": standing});
        let report = json!({"missed_fills": counted, "result": result});
        let read = (&ledger, pattern, None);
        let starts = std::slice::from_ref(&interrupted);
        let (report, verdict) = ruled(
            (starts, &opens_of(starts, read.0)),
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
    assert_eq!(
        result_of(&report)["reason_code"],
        json!("check:missed-fill")
    );
    let (reason, report) = rule("opened warm", 0, None);
    let why = reason.unwrap_err();
    assert!(why.contains("counts Some(0) missed fills"), "{why}");
    assert_eq!(
        (result_of(&report), report["no_result"].is_string()),
        (&Value::Null, true)
    );
    // The two counts are one read taken twice, so beside their difference no rule attributes the miss: the
    // cycle is no result, its words count the filled keys that missed and the report lists them.
    assert!(
        why.contains("1 filled keys of the pattern missed at the check's first read")
            && why.contains("no rule could attribute them"),
        "{why}"
    );
    assert_eq!(
        (&report["missed_unattributed"], report.get("refused")),
        (&json!([0]), None),
        "{report}"
    );
    // The same difference where no filled key missed says nothing of a miss.
    let served = BTreeSet::new();
    let result = json!({"ok": true, "reason_code": "opened warm"});
    let standing = json!({"missed_fills": 1, "result": result});
    let starts = std::slice::from_ref(&interrupted);
    let (report, verdict) = ruled(
        (starts, &opens_of(starts, &ledger)),
        None,
        (&ledger, pattern, None),
        &served,
        (result, standing),
    );
    let why = verdict.unwrap_err();
    assert!(
        why.contains("counts Some(1) missed fills") && !why.contains("first read"),
        "{why}"
    );
    assert_eq!(report.get("missed_unattributed"), None, "{report}");
    let (reason, _) = rule("check:3", 1, None);
    assert_eq!(
        reason,
        Ok((json!(false), json!("check:3"))),
        "a standing failure stays"
    );
    let other = met_record(0, 0, 3);
    let (reason, _) = rule("check:3", 1, Some(&other));
    assert_eq!(reason, Ok((json!(false), json!("check:1"))));
    let (payload, range) = ("payload-write-outstanding", [[4096, 8192]]);
    let held = Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: Some(armed(payload, None)),
        record: Some(held_record(payload, (1, 0), &range)),
        settled: None,
    };
    let ended = met_record(1, 0, 3);
    let result = json!({"ok": true, "reason_code": "opened warm"});
    let report = json!({"missed_fills": 1, "result": result});
    let read = (&ledger, pattern, None);
    let held = [held];
    let (report, verdict) = ruled(
        (&held, &opens_of(&held, read.0)),
        Some(&ended),
        read,
        &missed,
        (result, report),
    );
    assert_eq!(
        verdict.map(|result| result["reason_code"].clone()),
        Ok(json!("check:1")),
        "other bytes behind a held instant fail the cycle though its range stays uncovered"
    );
    assert_eq!(
        (&report["no_result"], &report["covered"]),
        (&Value::Null, &json!(0))
    );
    let mut foreign = ended.clone();
    foreign.earlier = Some(3);
    let unadmitted = [
        (foreign, "names start Some(3) as the interrupted one"),
        (reuse_record(2, 2), "counts 2 ranges"),
        (reuse_record(1, 2), "states 2 of 1 ranges covered"),
    ];
    let unmissed = BTreeSet::new();
    for (reused, why) in unadmitted {
        // Beside no miss the refusal of the record stands, as before.
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let (report, verdict) = ruled(
            (&held, &opens_of(&held, read.0)),
            Some(&reused),
            read,
            &unmissed,
            (result, report),
        );
        let refusal = verdict.expect_err("a reuse record that is not the interrupted start's");
        assert!(refusal.contains(why), "{refusal}");
        assert_eq!(
            (
                result_of(&report),
                &report["covered"],
                report.get("refused")
            ),
            (&Value::Null, &json!(0), None),
            "a reuse record that is not admitted gives no verdict, no `check:1` and no covered range: {report}"
        );
        // Beside the miss of a fill that the interrupted start owes, which the standing check's own read
        // shows, the failure stands and the report names the record's refusal beside it.
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 1, "result": result});
        let (report, verdict) = ruled(
            (&held, &opens_of(&held, read.0)),
            Some(&reused),
            read,
            &missed,
            (result, report),
        );
        assert_eq!(
            verdict.map(|result| result["reason_code"].clone()),
            Ok(json!("check:missed-fill")),
            "an owed miss stands beside a reuse record that is not admitted: {report}"
        );
        let named = report["refused"].as_str().unwrap_or_default();
        assert_eq!(
            (
                named.contains(why),
                &report["no_result"],
                &report["missed_failing"],
                &report["covered"]
            ),
            (true, &Value::Null, &json!(1), &json!(0)),
            "the report names the refusal beside the failure, and the record gives no covered range: {report}"
        );
    }
    let silent = || Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: None,
        record: None,
        settled: None,
    };
    let rule = |ledger: &Ledger| {
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let read = (ledger, ONE, None);
        let starts = [silent()];
        ruled(
            (&starts, &opens_of(&starts, read.0)),
            None,
            read,
            &unmissed,
            (result, report),
        )
        .1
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
        let whole = Stream {
            acts: 4,
            refilled: 1,
            written: rows as u64,
        };
        let read = (&ledger, whole, None);
        let recorded = std::slice::from_ref(&interrupted);
        ruled(
            (recorded, &opens_of(recorded, read.0)),
            None,
            read,
            &unmissed,
            (result, report),
        )
        .1
    };
    assert!(
        counted(4).is_ok() && counted(3).is_ok(),
        "rows equal to the record's acknowledged acts, and one below them inside the pattern's acts, are judged"
    );
    let short = counted(2).unwrap_err();
    assert!(
        short.contains("holds 2 rows") && short.contains("counts 4 acknowledged acts"),
        "rows two below the record's acknowledged acts cannot be placed: {short}"
    );
}

#[test]
fn a_hit_with_other_bytes_fails_the_cycle_ahead_of_each_rule_that_withholds_a_result() {
    let (payload, suffix) = ("payload-write-outstanding", "suffix-write-outstanding");
    let rows = [
        (Op::Fill, 0, 1, SESSION),
        (Op::Fill, 3, 1, SESSION),
        (Op::Fill, 4, 1, SESSION),
    ];
    let (ledger, unmissed) = (rows_of(&rows), BTreeSet::new());
    let started = |word: &str, record: Option<Record>| Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: Some(armed(word, (word == "streaming").then_some(2))),
        record,
        settled: None,
    };
    let mut answer = held_record("asked", (0, 0), &[]);
    answer.ask = Some(1);
    // A record that counts three acknowledged acts more than its session has rows.
    let mut far = held_record(payload, (1, 0), &[]);
    (far.acked, far.owed) = (6, 6);
    let pattern = Stream {
        acts: 3,
        refilled: 1,
        written: 3,
    };
    // Each row is a cycle that one rule calls no result: its interrupted starts, the stream's shape, the count
    // of missed fills the standing report states, and the rule's reason.
    let ranged = held_record(payload, (1, 0), &[[4096, 8192]]);
    // A hold's record that counts one acknowledged act fewer than its session has rows.
    let mut few = held_record(payload, (1, 0), &[]);
    (few.acked, few.owed) = (2, 2);
    let mut twin = held_record("asked", (0, 0), &[]);
    (twin.ask, twin.acked, twin.owed) = (Some(1), 3, 3);
    let asked = |ordinal: u64| Interrupted {
        ordinal,
        session: Some(SESSION),
        armed: None,
        record: Some(twin.clone()),
        settled: None,
    };
    let withheld = [
        (
            vec![started(payload, None)],
            pattern,
            0,
            "its owner left no record",
        ),
        (
            vec![started(payload, Some(held_record(suffix, (0, 1), &[])))],
            pattern,
            0,
            "held at no instant",
        ),
        (
            vec![started(payload, Some(held_record(payload, (0, 0), &[])))],
            pattern,
            0,
            "names 0 device operations outstanding",
        ),
        (
            vec![started(
                "streaming",
                Some(held_record(payload, (1, 0), &[])),
            )],
            pattern,
            0,
            "is no answer to an ask with its number",
        ),
        (
            vec![started(payload, Some(ranged))],
            pattern,
            0,
            "the reuse covers 0 of the 1 ranges",
        ),
        (
            vec![started("streaming", Some(answer))],
            ONE,
            0,
            "the ledger holds the stream's last act",
        ),
        (
            vec![started(payload, Some(held_record(payload, (1, 0), &[])))],
            pattern,
            5,
            "counts Some(5) missed fills",
        ),
        (
            vec![Interrupted {
                ordinal: 1,
                session: Some(SESSION),
                armed: None,
                record: None,
                settled: None,
            }],
            pattern,
            0,
            "acknowledged acts and left no record",
        ),
        (
            vec![started(payload, Some(far))],
            pattern,
            0,
            "counts 6 acknowledged acts",
        ),
        (
            vec![started(payload, Some(few))],
            pattern,
            0,
            "more than the 2 acts that its owner acknowledged ahead of its hold",
        ),
        (
            vec![asked(1), asked(2)],
            pattern,
            0,
            "starts 1 and 2 opened under one session",
        ),
    ];
    for (interrupted, stream, counted, why) in withheld {
        let latest = interrupted.last().expect("an interrupted start");
        let ranges = (latest.record.as_ref()).map_or(0, |record| record.ranges.len() as u64);
        // The reuse record of the row's own interrupted start, which ended at a hit with other bytes.
        let mut met = met_record(ranges, 0, 3);
        met.earlier = Some(latest.ordinal);
        let rule = |standing: &str, reused: Option<&Reused>| {
            let result = json!({"ok": standing == "opened warm", "reason_code": standing});
            let report = json!({"missed_fills": counted, "result": result});
            let read = (&ledger, stream, None);
            let (report, verdict) = ruled(
                (&interrupted, &opens_of(&interrupted, read.0)),
                reused,
                read,
                &unmissed,
                (result, report),
            );
            let verdict =
                verdict.map(|result| (result["ok"].clone(), result["reason_code"].clone()));
            (verdict, report["no_result"].clone())
        };
        for standing in ["opened warm", "check:3"] {
            let (verdict, reason) = rule(standing, None);
            let refusal = verdict.expect_err("a cycle that the rule calls no result");
            assert!(
                refusal.contains(why) && reason.as_str() == Some(refusal.as_str()),
                "{why}: behind a standing {standing:?}, with no hit with other bytes, the cycle is no \
                 result: {refusal}"
            );
        }
        let failed = (Ok((json!(false), json!("check:1"))), Value::Null);
        assert_eq!(
            rule("opened warm", Some(&met)),
            failed,
            "{why}: a hit with other bytes in the reuse record fails the cycle ahead of the rule"
        );
        assert_eq!(
            rule("check:1", None),
            failed,
            "{why}: a standing verdict of other bytes fails the cycle ahead of the rule"
        );
        assert_eq!(
            rule("check:2", None),
            (Ok((json!(false), json!("check:2"))), Value::Null),
            "{why}: a standing failure of rule 2 fails the cycle ahead of the rule, under its own code"
        );
        assert_eq!(
            rule("check:2", Some(&met)),
            failed,
            "{why}: beside a hit with other bytes in the reuse record, `check:1` stands first"
        );
    }
    // The rule on the reuse record itself: a record that is not the interrupted start's own is no result, names
    // no hit, and yields to a standing failure of rule 1 or of rule 2 alone.
    let own = [started(payload, Some(held_record(payload, (1, 0), &[])))];
    let mut foreign = met_record(0, 0, 3);
    foreign.earlier = Some(3);
    let rule = |standing: &str| {
        let result = json!({"ok": standing == "opened warm", "reason_code": standing});
        let report = json!({"missed_fills": 0, "result": result});
        let read = (&ledger, pattern, None);
        let (_, verdict) = ruled(
            (&own, &opens_of(&own, read.0)),
            Some(&foreign),
            read,
            &unmissed,
            (result, report),
        );
        verdict.map(|result| result["reason_code"].clone())
    };
    for standing in ["opened warm", "check:3"] {
        let refusal = rule(standing).expect_err("a reuse record of another interrupted start");
        assert!(
            refusal.contains("names start Some(3) as the interrupted one"),
            "{standing}: {refusal}"
        );
    }
    for standing in ["check:1", "check:2"] {
        assert_eq!(
            rule(standing),
            Ok(json!(standing)),
            "a standing {standing} stands ahead of the refusal of the reuse record, whose hit counts for nothing"
        );
    }
    // The rule on a ledger row under a session that no accepted open names: the cycle is no result, and a hit
    // with other bytes and a standing failure of rule 1 or of rule 2 stand ahead of it.
    let stray = SESSION - 1;
    let unbound = rows_of(&[(Op::Fill, 5, 1, stray), rows[0], rows[1], rows[2]]);
    let four = Stream {
        acts: 4,
        refilled: 1,
        written: 4,
    };
    let mut met = met_record(0, 0, 3);
    met.earlier = Some(1);
    let rule = |standing: &str, reused: Option<&Reused>| {
        let result = json!({"ok": standing == "opened warm", "reason_code": standing});
        let report = json!({"missed_fills": 0, "result": result});
        let read = (&unbound, four, None);
        let opens = [(1, SESSION), (2, SESSION + (1 << 32))];
        let (_, verdict) = ruled((&own, &opens), reused, read, &unmissed, (result, report));
        verdict.map(|result| result["reason_code"].clone())
    };
    for standing in ["opened warm", "check:3"] {
        let refusal = rule(standing, None).expect_err("a row under a session of no accepted open");
        let why = format!("a row under session {stray}, which no accepted open of the cycle names");
        assert!(refusal.contains(&why), "{standing}: {refusal}");
    }
    for (standing, reused, code) in [
        ("opened warm", Some(&met), "check:1"),
        ("check:1", None, "check:1"),
        ("check:2", None, "check:2"),
    ] {
        assert_eq!(
            rule(standing, reused),
            Ok(json!(code)),
            "a hit with other bytes and a standing {standing} stand ahead of the row under no open's session"
        );
    }
}

#[test]
fn a_ledger_one_row_short_is_judged_inside_its_fill_s_rows_and_is_no_result_behind_a_later_command_s_row()
 {
    let payload = "payload-write-outstanding";
    let unmissed = BTreeSet::new();
    let two = Stream {
        acts: 2,
        refilled: 1,
        written: 2,
    };
    let rule = |word: &str, stream: Stream, rows: &[(Op, u64, u64, u64)]| {
        let mut record = match word {
            "" | "streaming" => held_record("asked", (1, 1), &[]),
            held => held_record(held, (1, 0), &[]),
        };
        record.ask = (word.is_empty() || word == "streaming").then_some(1);
        let interrupted = Interrupted {
            ordinal: 1,
            session: Some(SESSION),
            armed: (!word.is_empty()).then(|| armed(word, (word == "streaming").then_some(2))),
            record: Some(record),
            settled: None,
        };
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let read = (&rows_of(rows), stream, None);
        let starts = [interrupted];
        ruled(
            (&starts, &opens_of(&starts, read.0)),
            None,
            read,
            &unmissed,
            (result, report),
        )
        .1
    };
    let own = [(Op::Fill, 9, 1, SESSION); 4];
    for word in ["", payload] {
        let whole = Stream {
            acts: 4,
            refilled: 1,
            written: 3,
        };
        assert!(
            rule(word, whole, &own[..3]).is_ok(),
            "{word}: 3 rows inside the pattern's 4 acts lack the row of the 4th acknowledgment alone"
        );
        assert!(
            rule(word, two, &own).is_ok(),
            "{word}: a row for each of the 4 acknowledged acts is judged with rows behind the pattern's"
        );
        let later = rule(word, two, &own[..3]).err().unwrap_or_default();
        assert!(
            later.contains("holds 3 rows of the session of start 1")
                && later.contains("a later command's rows stand behind its fill's"),
            "{word}: a row behind the pattern's 2 acts is a later command's, so the absent row has no \
             place: {later}"
        );
    }
    assert!(
        rule("streaming", two, &own[..3]).is_ok(),
        "a row behind the pattern's 2 acts is the stream's own where the start was armed with 2 rounds"
    );
    // The ledger holds the pattern's 2 acts under two sessions, so the later session wrote one of them: a fill
    // streams only behind a pattern under its own session, and its 2 rows behind the pattern are no stream's.
    let split = [
        (Op::Fill, 9, 1, SESSION - 1),
        (Op::Fill, 8, 1, SESSION),
        (Op::Fill, 9, 1, SESSION),
        (Op::Fill, 8, 1, SESSION),
    ];
    let later = rule("streaming", two, &split).err().unwrap_or_default();
    assert!(
        later.contains("holds 3 rows of the session of start 1")
            && later.contains("a later command's rows stand behind its fill's"),
        "a session that wrote one of the pattern's 2 acts has no stream of 2 rounds to place 2 rows behind \
         the pattern in, though the ledger holds the pattern whole: {later}"
    );
    let cut = Stream {
        acts: 4,
        refilled: 1,
        written: 2,
    };
    for word in ["", payload, "streaming"] {
        let later = rule(word, cut, &own[..3]).err().unwrap_or_default();
        assert!(
            later.contains("a later command's rows stand behind its fill's"),
            "{word}: a row behind a pattern that the ledger holds 2 of 4 acts of is a later command's, \
             whatever the start was armed with: {later}"
        );
    }
    let earlier = [
        (Op::Fill, 9, 1, SESSION - 1),
        (Op::Fill, 8, 1, SESSION - 1),
        (Op::Fill, 9, 1, SESSION),
        (Op::Fill, 8, 1, SESSION),
        (Op::Fill, 9, 1, SESSION),
    ];
    // The judged session wrote refills alone, behind the pattern's 2 acts of an earlier session: no fill's row
    // and no stream's is its own, whatever the start was armed with.
    for word in ["", "streaming"] {
        let lacking = rule(word, two, &earlier).err().unwrap_or_default();
        assert!(
            lacking.contains("holds 3 rows of the session of start 1")
                && lacking.contains("wrote no act of the pattern"),
            "{word}: a session that wrote refills alone and lacks one row of its 4 acknowledged acts has no \
             place for the absent row: {lacking}"
        );
    }
    // Two rounds over 2 refilled keys would hold 4 rows, more than the session's 3: the refusal is the one of
    // a session that wrote no act of the pattern, whatever the stream's rounds would allow.
    let wide = Stream {
        acts: 2,
        refilled: 2,
        written: 2,
    };
    let lacking = rule("streaming", wide, &earlier).err().unwrap_or_default();
    assert!(
        lacking.contains("wrote no act of the pattern"),
        "a session of refills alone gets no row of a stream whose rounds would hold its rows: {lacking}"
    );
    let under = |standing: &str| {
        let mut record = held_record("asked", (1, 1), &[]);
        record.ask = Some(1);
        let interrupted = Interrupted {
            ordinal: 1,
            session: Some(SESSION),
            armed: None,
            record: Some(record),
            settled: None,
        };
        let result = json!({"ok": false, "reason_code": standing});
        let report = json!({"missed_fills": 0, "result": result});
        let read = (&rows_of(&earlier), two, None);
        let starts = [interrupted];
        let verdict = ruled(
            (&starts, &opens_of(&starts, read.0)),
            None,
            read,
            &unmissed,
            (result, report),
        )
        .1;
        verdict.map(|result| result["reason_code"].clone())
    };
    assert_eq!(
        (under("check:1"), under("check:2")),
        (Ok(json!("check:1")), Ok(json!("check:2"))),
        "a standing failure of rule 1 or of rule 2 stands ahead of the absent row"
    );
    assert!(
        under("check:3").is_err(),
        "a standing failure of rule 3 stays behind the absent row"
    );
    let whole = [
        (Op::Fill, 9, 1, SESSION - 1),
        (Op::Fill, 8, 1, SESSION - 1),
        (Op::Fill, 9, 1, SESSION),
        (Op::Fill, 8, 1, SESSION),
        (Op::Fill, 9, 1, SESSION),
        (Op::Fill, 8, 1, SESSION),
    ];
    assert!(
        rule("", two, &whole).is_ok(),
        "a session that wrote refills alone and holds a row for each of its 4 acknowledged acts is placed"
    );
    let short = rule("", two, &earlier[..4]).err().unwrap_or_default();
    assert!(
        short.contains("holds 2 rows") && short.contains("counts 4 acknowledged acts"),
        "rows two below the acknowledged acts are placed nowhere, as before: {short}"
    );
    // A session with no row at all that lacks one lacks the row of its one acknowledgment.
    let once = |rows: &[(Op, u64, u64, u64)]| {
        let mut record = held_record("asked", (1, 1), &[]);
        (record.ask, record.acked, record.owed) = (Some(1), 1, 0);
        let interrupted = Interrupted {
            ordinal: 1,
            session: Some(SESSION),
            armed: None,
            record: Some(record),
            settled: None,
        };
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let read = (&rows_of(rows), two, None);
        let starts = [interrupted];
        ruled(
            (&starts, &opens_of(&starts, read.0)),
            None,
            read,
            &unmissed,
            (result, report),
        )
        .1
    };
    assert!(
        once(&earlier[..2]).is_ok() && once(&earlier[..3]).is_ok(),
        "one acknowledged act with no row of the session, and with its one row, are placed"
    );
}

/// The twin of the case above with the missed key handed in. A session one row short of its record's
/// acknowledged acts is placed, and where the record's `owed` passes the session's rows the act that the ledger
/// lacks is owed: [`owing`] names its key where that act is a fill of a key that is no filled key of the ledger,
/// the first fill of a key with no row and the refill of a key whose last row is an invalidation alike. A miss
/// of that key fails the cycle, counted beside the misses of the filled keys and outside the count that is held
/// to the standing check's.
#[test]
fn a_ledger_one_row_short_owes_the_fill_it_lacks_and_a_miss_of_that_key_fails_outside_both_counts()
{
    let acts = super::commands_tests::acts();
    let rows = |count: usize| {
        let taken = acts.steps().take(count);
        rows_of(
            &taken
                .map(|act| (act.op, act.key, act.version, SESSION))
                .collect::<Vec<_>>(),
        )
    };
    let answer = |acked: u64, owed: u64| {
        let mut record = held_record("asked", (1, 1), &[]);
        (record.ask, record.acked, record.owed) = (Some(1), acked, owed);
        record
    };
    let start = |session: u64, record: Option<Record>| Interrupted {
        ordinal: 1,
        session: Some(session),
        armed: None,
        record,
        settled: None,
    };
    let (ledger, lost) = (rows(3), acts.steps().nth(3).expect("a fourth act"));
    assert_eq!(
        (
            lost.op,
            ledger.lines.iter().any(|line| line.key == lost.key)
        ),
        (Op::Fill, false),
        "premise: the act that the ledger lacks is the first fill of a key with no row"
    );
    let owed =
        |session: u64, record: Option<Record>| owing(&acts, &ledger, &[start(session, record)]);
    assert_eq!(
        owed(SESSION, Some(answer(4, 4))),
        Some(lost.key),
        "one more acknowledged act than rows, and each of them owed"
    );
    assert_eq!(
        owed(SESSION, Some(answer(4, 3))),
        None,
        "`owed` ends at the session's rows: the act that the ledger lacks is not owed"
    );
    assert_eq!(
        owed(SESSION, Some(answer(3, 3))),
        None,
        "a row for each acknowledged act: the record counts no act that the ledger lacks"
    );
    assert_eq!(owed(SESSION, None), None, "no record of the session");
    assert_eq!(
        owed(SESSION + (1 << 32), Some(answer(1, 1))),
        None,
        "the record of a session that wrote none of the pattern's rows"
    );
    // The refill of a key whose last ledger row is its invalidation: no filled key either.
    let again = acts
        .steps()
        .position(|act| act.op == Op::Fill && act.version == 2);
    let again = again.expect("a key that the pattern fills twice");
    let (refilled, short) = (acts.steps().nth(again).unwrap(), rows(again));
    let before = short.lines.last().map(|line| (line.op, line.key));
    assert_eq!(before, Some((Op::Invalidate, refilled.key)), "premise");
    let acked = again as u64 + 1;
    assert_eq!(
        owing(&acts, &short, &[start(SESSION, Some(answer(acked, acked)))]),
        Some(refilled.key),
        "the owed refill of a key whose last ledger row is an invalidation"
    );
    let rule = |lacking: Option<Lacking>, missed: &[u64]| {
        let stream = Stream {
            acts: acts.steps().count() as u64,
            refilled: 1,
            written: 3,
        };
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let starts = [start(SESSION, Some(answer(4, 4)))];
        let (report, verdict) = ruled(
            (&starts, &opens_of(&starts, &ledger)),
            None,
            (&ledger, stream, lacking),
            &missed.iter().copied().collect(),
            (result, report),
        );
        let verdict = verdict.map(|result| (result["ok"].clone(), result["reason_code"].clone()));
        let counts = ["missed_noted", "missed_failing", "missed_passing"];
        (verdict, counts.map(|member| report[member].as_u64()))
    };
    let holds = Ok((json!(true), json!("opened warm")));
    assert_eq!(
        rule(Some(Lacking::Owed(lost.key)), &[lost.key]),
        (
            Ok((json!(false), json!("check:missed-fill"))),
            [Some(0), Some(1), Some(0)]
        ),
        "the key of the owed fill that the ledger lacks misses"
    );
    assert_eq!(
        rule(Some(Lacking::Owed(lost.key)), &[]),
        (holds.clone(), [Some(0); 3]),
        "the same key served: the verdict holds as before"
    );
    assert_eq!(
        rule(None, &[lost.key]),
        (holds, [Some(0); 3]),
        "a key with no row that misses where no record counts its fill as owed passes, as before"
    );
}

#[test]
fn a_reuse_record_whose_counts_no_reuse_writes_is_refused_and_names_no_hit_with_other_bytes() {
    let (payload, range) = ("payload-write-outstanding", [[4096, 8192]]);
    // The ledger the pass ran over: the fills of keys 0 to 5 and the invalidation of key 5, each under the
    // interrupted session. Its filled keys are 0 to 4, which a pass reads in that order, and key 5 is a key
    // that was filled and is none.
    let fills = (0..6).map(|key| (Op::Fill, key, 1, SESSION));
    let acts: Vec<_> = fills.chain([(Op::Invalidate, 5, 1, SESSION)]).collect();
    let ledger = rows_of(&acts);
    let filled: BTreeSet<u64> = filled(&ledger).into_iter().map(|(key, _)| key).collect();
    assert_eq!(filled, BTreeSet::from([0, 1, 2, 3, 4]), "the filled keys");
    // The hold counts each row as acknowledged and names a fill in flight beside its range.
    let mut record = held_record(payload, (1, 0), &range);
    (record.acked, record.owed) = (acts.len() as u64, acts.len() as u64);
    record.in_flight =
        serde_json::from_value(json!({"op": "fill", "key": 6, "version": 1})).unwrap();
    let held = Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: Some(armed(payload, None)),
        record: Some(record),
        settled: None,
    };
    let counts = |read: u64, exact: u64, missed: &[u64], other: &[u64], covered: u64| {
        let mut record = reuse_record(1, covered);
        (record.read, record.keys, record.exact) = (read, (0..read.min(5)).collect(), exact);
        (record.missed, record.other) = (missed.to_vec(), other.to_vec());
        // The pass began behind every row of the hold's session.
        record.pass[0] = acts.len() as u64;
        record
    };
    // A record as one pass writes it: the keys it read in the pass's order, each once, with the count of them.
    let pass = |keys: &[u64], exact: u64, missed: &[u64], other: &[u64], covered: u64| {
        let mut record = counts(keys.len() as u64, exact, missed, other, covered);
        record.keys = keys.to_vec();
        record
    };
    let written = [
        (pass(&[], 0, &[], &[], 0), "no key read"),
        (
            pass(&[0, 1, 2, 3], 4, &[], &[], 1),
            "each key read is an exact hit, and the pass ends at the refill that covers the range",
        ),
        (
            pass(&[0, 1, 2, 3], 3, &[1], &[], 1),
            "or a miss, behind which the pass reads on to that refill",
        ),
        (
            pass(&[0, 1, 2, 3, 4], 3, &[1], &[], 0),
            "a read that ended on its own error is counted, is the last and is neither",
        ),
        (
            pass(&[0, 1, 2, 3, 4], 3, &[1], &[4], 0),
            "the key with other bytes is the last one read and is neither",
        ),
        (
            pass(&[0, 1, 2, 3, 4], 4, &[4], &[], 0),
            "a miss is the last read of a pass that read every filled key",
        ),
        (
            pass(&[0, 1, 2], 0, &[0, 1], &[2], 0),
            "two misses in the order of their reads, ahead of the hit with other bytes",
        ),
        (pass(&[0], 0, &[], &[0], 0), "other bytes at the first read"),
        (
            pass(&[0], 1, &[], &[], 1),
            "a range covered behind one exact hit",
        ),
    ];
    for (record, row) in &written {
        let admitted = super::crash::admitted(&held, Some(record), Some(&filled));
        assert_eq!(admitted, Ok(Some(record)), "{row}");
    }
    let counted = "keys read beside";
    let unwritten = [
        (
            counts(4, 3, &[7], &[3], 0),
            "a hit with other bytes that accounts for no read",
            counted,
        ),
        (
            counts(0, 0, &[], &[3], 0),
            "a hit with other bytes behind no read",
            counted,
        ),
        (
            counts(6, 3, &[7], &[3], 0),
            "a read beyond the one that met other bytes, at which a reuse ends",
            counted,
        ),
        (
            counts(6, 3, &[7], &[3, 5], 0),
            "two keys with other bytes: a reuse ends at the first",
            counted,
        ),
        (
            counts(3, 3, &[7], &[], 0),
            "fewer keys read than hit or missed",
            counted,
        ),
        (
            counts(6, 3, &[7], &[], 0),
            "two keys read that neither hit nor missed",
            counted,
        ),
        (
            counts(1, 0, &[7], &[], 1),
            "a range covered behind no exact hit",
            "covered behind no hit with exact bytes",
        ),
        (
            counts(0, u64::MAX, &[7], &[], 0),
            "hits and misses whose sum passes u64 and wraps to the count of keys read",
            counted,
        ),
        (
            counts(0, u64::MAX, &[], &[3], 0),
            "the same sum with the key of other bytes beside it",
            counted,
        ),
        (
            pass(&[0, 8], 2, &[], &[], 0),
            "a key read that is no filled key of the ledger: a pass reads the filled keys alone",
            "is no filled key of the ledger",
        ),
        (
            pass(&[0, 5], 2, &[], &[], 0),
            "a key read whose last ledger row is an invalidation: the key was filled and is no filled key",
            "is no filled key of the ledger",
        ),
        (
            pass(&[0, 3, 0], 3, &[], &[], 0),
            "a key read twice: a pass reads each key once",
            "as read twice",
        ),
        (
            pass(&[0, 3], 1, &[7], &[], 0),
            "a miss of a key that the pass did not read",
            "outside its one read",
        ),
        (
            pass(&[0, 3], 0, &[3], &[3], 0),
            "one key that both missed and hit with other bytes",
            "outside its one read",
        ),
        (
            pass(&[3, 0], 1, &[], &[3], 0),
            "a read behind the hit with other bytes, at which a pass ends",
            "lists a read behind the hit",
        ),
        (
            {
                let mut short = pass(&[0, 3], 3, &[], &[], 0);
                short.read = 3;
                short
            },
            "fewer keys listed than counted as read",
            "keys read and counts",
        ),
        (
            pass(&[0, 1, 2], 0, &[1, 0], &[2], 0),
            "two misses against the order of their reads: a pass notes a miss at its read",
            "out of the order of its reads",
        ),
        (
            pass(&[0, 1, 2, 3, 4], 4, &[4], &[], 1),
            "a miss behind the refill that covered the range, at which a pass ends",
            "ends at that read",
        ),
        (
            pass(&[0, 1, 2, 3, 4], 3, &[4], &[], 0),
            "a miss behind the read that ended on its own error, at which a pass ends",
            "ends at that read",
        ),
        (
            pass(&[0, 1, 2, 3], 3, &[3], &[], 0),
            "a miss as the last read with a filled key unread: a pass reads on behind a miss",
            "filled keys of the ledger unread",
        ),
    ];
    for (record, row, rule) in &unwritten {
        let refusal = super::crash::admitted(&held, Some(record), Some(&filled));
        let refusal = refusal.expect_err(row);
        assert!(
            refusal.contains("which no reuse writes") && refusal.contains(rule),
            "{row}: the refusal of the row's own rule: {refusal}"
        );
    }
    let outside = pass(&[0, 8], 2, &[], &[], 0);
    assert_eq!(
        super::crash::admitted(&held, Some(&outside), None),
        Ok(Some(&outside)),
        "a caller that holds no ledger holds the record to its own list alone"
    );
    let short = pass(&[0, 1, 2, 3], 3, &[3], &[], 0);
    assert_eq!(
        super::crash::admitted(&held, Some(&short), None),
        Ok(Some(&short)),
        "and holds a list that ends on a miss to no count of the filled keys"
    );
    let unlisted = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 2, "earlier": 1,
        "read": 1, "exact": 1, "other": [], "missed": [], "ranges": 1, "covered": 1,
    });
    assert!(
        serde_json::from_value::<Reused>(unlisted).is_err(),
        "a record with no list of the keys read is no reuse record"
    );
    // Through the judgment: the admitted record's hit fails the cycle, and the refused record's hit counts for
    // nothing, so its cycle is no result and reads no `check:1`.
    let stream = Stream {
        acts: 7,
        refilled: 1,
        written: 7,
    };
    let rule = |reused: &Reused| {
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let read = (&ledger, stream, None);
        let held = std::slice::from_ref(&held);
        let (report, verdict) = ruled(
            (held, &opens_of(held, read.0)),
            Some(reused),
            read,
            &BTreeSet::new(),
            (result, report),
        );
        (
            verdict.map(|result| result["reason_code"].clone()),
            result_of(&report).is_null(),
        )
    };
    assert_eq!(
        rule(&pass(&[0, 1, 2, 3, 4], 3, &[1], &[4], 0)),
        (Ok(json!("check:1")), false)
    );
    let (verdict, void) = rule(&counts(4, 3, &[7], &[3], 0));
    let refusal = verdict.expect_err("a hit with other bytes that accounts for no read");
    assert!(
        refusal.contains("which no reuse writes") && void,
        "{refusal}"
    );
    let (verdict, void) = rule(&pass(&[0, 8], 1, &[], &[8], 0));
    let refusal = verdict.expect_err("a hit with other bytes at a key outside the pass's domain");
    assert!(
        refusal.contains("is no filled key of the ledger") && void,
        "{refusal}"
    );
    let (verdict, void) = rule(&pass(&[0, 0, 3], 2, &[], &[3], 0));
    let refusal = verdict.expect_err("a hit with other bytes behind a key read twice");
    assert!(refusal.contains("as read twice") && void, "{refusal}");
    let (verdict, void) = rule(&pass(&[0, 5], 1, &[], &[5], 0));
    let refusal =
        verdict.expect_err("a hit with other bytes at a key whose last row is an invalidation");
    assert!(
        refusal.contains("is no filled key of the ledger") && void,
        "{refusal}"
    );
    // The standing verdict holds and the record names no hit: the coverage of a record that no pass writes is
    // credited to no cycle.
    let (verdict, void) = rule(&pass(&[0, 1, 2, 3, 4], 4, &[4], &[], 1));
    let refusal = verdict.expect_err("the one range covered and a miss read behind that refill");
    assert!(refusal.contains("ends at that read") && void, "{refusal}");
}

/// A pass of `reuse` ends at the first hit with other bytes and at the refill that covers its last range, so no
/// record of a pass states both. A record that states every one of a positive count of ranges covered beside a
/// key with other bytes, or beside a read beyond its exact hits and misses, is refused as one that no `reuse`
/// writes, and its cycle is no result: it reads no `check:1`. The tally of a pass that ended at the refill of the
/// last range, and of one that ended at a hit with other bytes, is admitted as before.
#[test]
fn a_reuse_record_that_states_every_range_covered_beside_other_bytes_or_a_further_read_is_refused()
{
    let (payload, range) = ("payload-write-outstanding", [[4096, 8192]]);
    let held = Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: Some(armed(payload, None)),
        record: Some(held_record(payload, (1, 0), &range)),
        settled: None,
    };
    let counts = |read: u64, other: &[u64], covered: u64| {
        let mut record = reuse_record(1, covered);
        (record.read, record.exact, record.other) = (read, 1, other.to_vec());
        record.keys = [0, 3][..read as usize].to_vec();
        // The pass began behind the four rows of the judgment's ledger.
        record.pass[0] = 4;
        record
    };
    let filled = BTreeSet::from([0, 3]);
    let written = [
        (
            counts(1, &[], 1),
            "a pass that ended at the refill of the last range",
        ),
        (
            counts(2, &[3], 0),
            "a pass that ended at a hit with other bytes",
        ),
        (counts(2, &[], 0), "a pass that ended on a read's own error"),
    ];
    for (record, row) in &written {
        let admitted = super::crash::admitted(&held, Some(record), Some(&filled));
        assert_eq!(admitted, Ok(Some(record)), "{row}");
    }
    let unwritten = [
        (
            counts(2, &[3], 1),
            "the one range covered beside a key with other bytes",
        ),
        (
            counts(2, &[], 1),
            "the one range covered beside a read beyond the exact hit",
        ),
    ];
    for (record, row) in &unwritten {
        let refusal = super::crash::admitted(&held, Some(record), Some(&filled));
        let refusal = refusal.expect_err(row);
        assert!(
            refusal.contains("a pass ends at the refill that covers its last range"),
            "{row}: {refusal}"
        );
    }
    // Through the judgment: the refused tally names no hit, so its cycle is no result and reads no `check:1`,
    // where the tally of a pass that ended at the hit fails the cycle.
    let ledger = rows_of(&[0, 3, 0, 3].map(|key| (Op::Fill, key, 1, SESSION)));
    let stream = Stream {
        acts: 4,
        refilled: 1,
        written: 4,
    };
    let rule = |reused: &Reused| {
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let read = (&ledger, stream, None);
        let held = std::slice::from_ref(&held);
        let (report, verdict) = ruled(
            (held, &opens_of(held, read.0)),
            Some(reused),
            read,
            &BTreeSet::new(),
            (result, report),
        );
        (
            verdict.map(|result| result["reason_code"].clone()),
            result_of(&report).is_null(),
        )
    };
    assert_eq!(rule(&counts(2, &[3], 0)), (Ok(json!("check:1")), false));
    let (verdict, void) = rule(&counts(2, &[3], 1));
    let refusal = verdict.expect_err("every range covered beside a key with other bytes");
    assert!(
        refusal.contains("which no reuse writes") && void,
        "{refusal}"
    );
}

/// The reader of a reuse record takes each record that one pass over its exercise's keys writes. A pass over
/// 200,000 keys lists each key it read, and that list alone renders in 1,288,891 bytes: 1,088,890 digits,
/// 199,999 commas and two brackets, beyond `state::TEXT_LIMIT`. A pass whose every read missed names each key
/// a second time. Both records, published as `reuse` publishes its tally, read back as they were published
/// under an exercise of that count of keys. The bound follows the exercise: the same bytes under the cycle's
/// own exercise of eight keys, which no pass over eight keys writes, are refused unread.
#[test]
fn a_reuse_record_of_a_pass_over_200_000_keys_reads_as_published_under_its_exercise_and_is_refused_under_one_of_eight_keys()
 {
    const PASS: u64 = 200_000;
    let cycle = Cycle::new();
    let (dir, base, name) = (cycle.dir(), cycle.base(), record_name("reuse", 2));
    let wide = Exercise {
        keys: PASS,
        ..cycle.exercise.clone()
    };
    let keys: Vec<u64> = (0..PASS).collect();
    assert_eq!(serde_json::to_string(&keys).unwrap().len(), 1_288_891);
    let pass = |exact: u64, missed: &[u64]| -> Reused {
        let record = json!({
            "form": 1, "run": base.run, "cycle": base.cycle, "ordinal": 2, "earlier": 1,
            "read": PASS, "keys": keys, "exact": exact, "other": [], "missed": missed, "pass": [PASS, u64::MAX],
            "ranges": 0, "covered": 0,
        });
        serde_json::from_value(record).unwrap()
    };
    let passes = [
        ("every read a hit", pass(PASS, &[])),
        ("every read a miss", pass(0, &keys)),
    ];
    for (row, published) in passes {
        let text = line(&published);
        assert!(
            text.len() > state::TEXT_LIMIT,
            "{row}: {} bytes",
            text.len()
        );
        state::publish(dir, &name, text.as_bytes()).unwrap();
        let read = Reused::read(&wide, 2).map(|read| read.as_ref() == Some(&published));
        assert_eq!(
            read,
            Ok(true),
            "{row}: the record under an exercise of {PASS} keys"
        );
        assert_eq!(
            Reused::read(&cycle.exercise, 2).map(|read| read.is_some()),
            Err(format!("{name}: InvalidData")),
            "{row}: the record under an exercise of {KEYS} keys"
        );
    }
}

/// A reuse record is held to the filled keys of the rows ahead of its first count, at its admission and at
/// the charge of its misses, whatever a row behind that count holds. Start 1 fills the keys 0, 3 and 4 and is
/// interrupted with each fill owed, and the pass of start 2 begins behind those rows. It reads key 0 as a
/// miss and refills the keys 3 and 4, and a later round of start 2 invalidates key 0: the miss is one of an
/// owed fill and fails the cycle, though the whole ledger holds key 0 as no filled key. A hit with other
/// bytes of a key whose last row ahead of the pass is an invalidation, and which a later row fills again, is
/// no read of that pass, and a record that names a key over a first count of 0 read nothing: each is
/// refused, and its cycle is no result and reads no `check:1`, though the whole ledger holds each key as
/// filled. A key that the standing check's first read missed too is judged by each read's own rows: behind the
/// invalidation the whole ledger holds key 0 as no filled key and excuses that check's own miss of it, and the
/// record's miss still fails the cycle; where no row invalidates it both misses fail, and the key counts once.
/// A judgment that leaves such a key to the standing check's rows alone passes the first of the two.
#[test]
fn a_reuse_record_is_held_to_the_rows_ahead_of_its_first_count_whatever_a_later_row_holds() {
    let later = SESSION + (1 << 32);
    // `scan` holds the keys that the standing check's first read missed, with the count that it prints of them.
    let read = |rows: &[(Op, u64, u64, u64)], reused: &Reused, scan: (&[u64], u64)| {
        let owed = rows.iter().filter(|row| row.3 == SESSION).count() as u64;
        let mut record = held_record("asked", (0, 0), &[]);
        (record.ask, record.acked, record.owed) = (Some(1), owed, owed);
        let interrupted = [Interrupted {
            ordinal: 1,
            session: Some(SESSION),
            armed: None,
            record: Some(record),
            settled: None,
        }];
        let stream = Stream {
            acts: owed,
            refilled: 1,
            written: owed,
        };
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": scan.1, "result": result});
        let (report, verdict) = ruled(
            (&interrupted, &[(1, SESSION), (2, later)]),
            Some(reused),
            (&rows_of(rows), stream, None),
            &scan.0.iter().copied().collect(),
            (result, report),
        );
        let verdict = verdict.map(|result| result["reason_code"].clone());
        (
            verdict,
            report["missed_failing"].clone(),
            result_of(&report).is_null(),
        )
    };
    let judged = |rows: &[(Op, u64, u64, u64)], reused: &Reused| read(rows, reused, (&[], 0));
    // A record of start 2 as one pass writes it: the keys it read, its misses and its hit with other bytes,
    // over the span of its two counts.
    let pass = |keys: &[u64], missed: &[u64], other: &[u64], span: [u64; 2]| {
        let mut record = reuse_record(0, 0);
        (record.keys, record.read) = (keys.to_vec(), keys.len() as u64);
        (record.missed, record.other) = (missed.to_vec(), other.to_vec());
        record.exact = (keys.len() - missed.len() - other.len()) as u64;
        record.pass = span;
        record
    };
    let fill = |key: u64, session: u64| (Op::Fill, key, 1, session);
    let owed = [fill(0, SESSION), fill(3, SESSION), fill(4, SESSION)];
    let refills = [fill(3, later), fill(4, later)];
    let round = [(Op::Invalidate, 0, 1, later)];
    let rows: Vec<_> = owed.iter().chain(&refills).chain(&round).copied().collect();
    assert_eq!(
        judged(&rows, &pass(&[0, 3, 4], &[0], &[], [3, 5])),
        (Ok(json!("check:missed-fill")), json!(1), false),
        "the miss of a key that a later round invalidated is the miss of an owed fill"
    );
    assert_eq!(
        read(&rows, &pass(&[0, 3, 4], &[0], &[], [3, 5]), (&[0], 0)),
        (Ok(json!("check:missed-fill")), json!(1), false),
        "the same miss where the standing check's first read missed the invalidated key too"
    );
    let kept: Vec<_> = owed.iter().chain(&refills).copied().collect();
    assert_eq!(
        read(&kept, &pass(&[0, 3, 4], &[0], &[], [3, 5]), (&[0], 1)),
        (Ok(json!("check:missed-fill")), json!(1), false),
        "a key that both reads missed, and that both reads' rows owe, counts once"
    );
    let refused = |(verdict, _, void): (Result<Value, String>, Value, bool), row: &str| {
        let refusal = verdict.expect_err(row);
        assert!(
            refusal.contains("is no filled key of the ledger") && void,
            "{row}: {refusal}"
        );
    };
    let emptied = [
        fill(0, SESSION),
        fill(3, SESSION),
        (Op::Invalidate, 3, 1, SESSION),
        fill(4, SESSION),
        (Op::Fill, 3, 2, later),
    ];
    refused(
        judged(&emptied, &pass(&[3], &[], &[3], [4, 4])),
        "a hit with other bytes of a key whose last row ahead of the pass is an invalidation",
    );
    refused(
        judged(&owed, &pass(&[0], &[], &[0], [0, 0])),
        "a hit with other bytes in a record whose pass began over no row",
    );
}

/// The ends of a fill of start 1 whose session wrote four rows of the pattern: what the start was armed with,
/// with no word for none, and the count of the pattern's acts, above four where the session was cut.
const FILL_ENDS: [(&str, u64); 4] = [
    ("", 4),
    ("streaming", 4),
    ("payload-write-outstanding", 6),
    ("", 6),
];

/// `counting` is start `ordinal` armed with `word` under `session`, whose owner's record counts `owed` of four
/// acknowledged acts as owed: the hold's record at a held word, and an answer to an ask at every other.
fn counting((ordinal, session): (u64, u64), word: &str, owed: u64) -> Interrupted {
    let held = word.ends_with("outstanding");
    let mut record = held_record(if held { word } else { "asked" }, (1, 1), &[]);
    (record.ask, record.session) = ((!held).then_some(1), session);
    (record.acked, record.owed) = (4, owed);
    Interrupted {
        ordinal,
        session: Some(session),
        armed: (!word.is_empty()).then(|| armed(word, (word == "streaming").then_some(2))),
        record: Some(stated_at(&record, ordinal)),
        settled: None,
    }
}

/// `record` as the owner of start `ordinal` states it.
fn stated_at<T: serde::Serialize + serde::de::DeserializeOwned>(record: &T, ordinal: u64) -> T {
    let mut record = serde_json::to_value(record).unwrap();
    record["ordinal"] = ordinal.into();
    serde_json::from_value(record).unwrap()
}

/// `judged_under` judges a cycle whose start 1 filled the keys 0 to 3 in that order, ended as `end` of
/// [`FILL_ENDS`] states, and left a record that counts `owed` acts. `missed` are the keys that the standing
/// check's first read missed beside its verdict `standing`. It returns the verdict's reason or the refusal, the
/// counts of the misses that fail and that pass, and what the report names under `refused`.
fn judged_under(
    (word, acts): (&str, u64),
    owed: u64,
    (missed, standing): (&[u64], &str),
) -> (Result<String, String>, [u64; 2], String) {
    let rows = rows_of(&[0, 1, 2, 3].map(|key| (Op::Fill, key, 1, SESSION)));
    let stream = Stream {
        acts,
        refilled: 4,
        written: 4,
    };
    let result = json!({"ok": standing == "opened warm", "reason_code": standing});
    let report = json!({"missed_fills": missed.len(), "result": result});
    let (report, verdict) = ruled(
        (
            &[counting((1, SESSION), word, owed)],
            &[(1, SESSION), (2, SESSION + 2)],
        ),
        None,
        (&rows, stream, None),
        &missed.iter().copied().collect(),
        (result, report),
    );
    (
        verdict.map(|result| result["reason_code"].as_str().unwrap().to_owned()),
        ["missed_failing", "missed_passing"].map(|member| report[member].as_u64().unwrap()),
        report["refused"].as_str().unwrap_or_default().to_owned(),
    )
}

/// A record of start 1 counts two of its session's four rows as owed. The key of the first row and the key of the
/// last one are missed: the first stands inside the count, so the cycle fails, and the report names the low
/// count with the other key beside the failure. That holds of a whole pattern, of a stream, of a start held at a
/// write and of a cut session.
#[test]
fn a_miss_inside_a_low_count_fails_the_cycle_beside_one_above_it_whatever_ended_the_fill() {
    let named = FILL_ENDS.map(|end| {
        let (verdict, counts, refused) = judged_under(end, 2, (&[0, 3], "opened warm"));
        let low = refused.contains("counts 2 owed acts, and its session holds 4 rows");
        (verdict, counts, low && refused.contains("missed, {3} were"))
    });
    let failed = Ok("check:missed-fill".to_owned());
    assert_eq!(
        named,
        std::array::from_fn(|_| (failed.clone(), [1, 1], true))
    );
}

/// A low count with no miss above it changes no verdict, whatever ended the fill of its start: with every key
/// served the cycle reads as the standing check read it, a pass and a failure of another rule alike, and a key
/// missed inside the count fails it. A count of every row is no low one, and a miss of the last row's key fails
/// under it.
#[test]
fn a_low_count_with_no_miss_above_it_leaves_the_verdict_that_the_full_count_gives() {
    type Row = (
        &'static [u64],
        &'static str,
        [u64; 2],
        &'static str,
        [u64; 2],
    );
    let rows: [Row; 4] = [
        (&[], "opened warm", [2, 4], "opened warm", [0, 0]),
        (&[], "check:3", [2, 4], "check:3", [0, 0]),
        (&[1], "opened warm", [2, 4], "check:missed-fill", [1, 0]),
        (&[3], "opened warm", [4, 4], "check:missed-fill", [1, 0]),
    ];
    for (missed, standing, owed, verdict, counts) in rows {
        let stands = (Ok(verdict.to_owned()), counts, String::new());
        let judged =
            FILL_ENDS.map(|end| owed.map(|owed| judged_under(end, owed, (missed, standing))));
        let stand = std::array::from_fn(|_| [stands.clone(), stands.clone()]);
        assert_eq!(
            judged, stand,
            "missed {missed:?} beside {standing}, owed {owed:?}"
        );
    }
}

/// The hold at a journal write is the one form that a low count leaves alone: a miss above the count passes and is
/// counted, and one inside it fails with no word on the count. The case lets by a finished journal record beside
/// an owner's count that was wrong: a hand that lowers the count of a start that owed each row gives the same
/// records, and the key of the last row was then lost.
#[test]
fn a_low_count_of_a_start_held_at_the_journal_s_write_passes_the_miss_above_it() {
    let suffix = ("suffix-write-outstanding", 6);
    let above = judged_under(suffix, 2, (&[3], "opened warm"));
    let passed = (Ok("opened warm".to_owned()), [0, 1], String::new());
    assert_eq!(above, passed, "the miss of the last row's key");
    let inside = judged_under(suffix, 2, (&[0], "opened warm"));
    let failed = (Ok("check:missed-fill".to_owned()), [1, 0], String::new());
    assert_eq!(inside, failed, "the miss of the first row's key");
}

/// Two interrupted starts that each count fewer owed acts than their session has rows of the pattern. Start 1
/// filled the keys 0 and 1 and counts one act, and no key that it filled missed. Start 2 filled the keys 2 and 3,
/// counts one act, and key 3 missed: the rule passes start 1 over and reads the low count of start 2.
#[test]
fn a_start_with_no_miss_above_its_low_count_is_passed_over_and_the_next_one_is_read() {
    let later = SESSION + 2;
    let starts = [(1, SESSION), (2, later)].map(|of| {
        let mut start = counting(of, "", 1);
        start.record.as_mut().unwrap().acked = 2;
        start
    });
    let rows = [(0, SESSION), (1, SESSION), (2, later), (3, later)];
    let rows = rows_of(&rows.map(|(key, session)| (Op::Fill, key, 1, session)));
    let stream = Stream {
        acts: 4,
        refilled: 4,
        written: 4,
    };
    let result = json!({"ok": true, "reason_code": "opened warm"});
    let report = json!({"missed_fills": 1, "result": result});
    let (_, verdict) = ruled(
        (&starts, &[(1, SESSION), (2, later), (3, later + 2)]),
        None,
        (&rows, stream, None),
        &BTreeSet::from([3]),
        (result, report),
    );
    let refusal = verdict.expect_err("a miss above the low count of start 2");
    assert!(
        refusal.contains("the record of start 2 is an answer that counts 1 owed acts")
            && refusal.contains("its session holds 2 rows of the pattern")
            && refusal.contains("missed, {3} were"),
        "{refusal}"
    );
}

/// The reuse of start 2 read a miss of key 3, whose fill stands above the low count of start 1, and a later
/// round of start 2 then invalidated the key. The ledger's last row of the key is no fill by then, and the miss
/// that the pass read stays a miss above the count: the cycle has no verdict.
#[test]
fn a_recorded_miss_above_a_low_count_gives_no_verdict_though_a_later_round_invalidated_the_key() {
    let later = SESSION + 2;
    let fill = |session: u64| move |key: u64| (Op::Fill, key, 1, session);
    let mut rows = [0, 1, 2, 3].map(fill(SESSION)).to_vec();
    rows.extend([0, 1, 2].map(fill(later)));
    rows.push((Op::Invalidate, 3, 1, later));
    let mut record = reuse_record(0, 0);
    (record.keys, record.read) = (vec![0, 1, 2, 3], 4);
    (record.missed, record.exact, record.pass) = (vec![3], 3, [4, 7]);
    let stream = Stream {
        acts: 6,
        refilled: 4,
        written: 4,
    };
    let result = json!({"ok": true, "reason_code": "opened warm"});
    let report = json!({"missed_fills": 0, "result": result});
    let (report, verdict) = ruled(
        (
            &[counting((1, SESSION), "", 3)],
            &[(1, SESSION), (2, later)],
        ),
        Some(&record),
        (&rows_of(&rows), stream, None),
        &BTreeSet::from([3]),
        (result, report),
    );
    let refusal = verdict.expect_err("a recorded miss above the low count of start 1");
    assert!(
        refusal.contains("counts 3 owed acts") && refusal.contains("missed, {3} were"),
        "{refusal}"
    );
    assert_eq!(
        (&report["missed_failing"], &report["missed_passing"]),
        (&json!(0), &json!(1)),
        "the scan missed the invalidated key as well, which is no missed fill of its own: {report}"
    );
}

/// The same key filled, invalidated and filled again. A miss is above a low count only where the count is what
/// excuses it: the fill that the read could have met decides, and not another fill of the key. In the first row
/// the pass of `reuse` ran ahead of the second fill, and the fill that it missed stands inside the count. In the
/// second the first version is dead behind its invalidation, and a later start owes the second one. In the third
/// the judged start wrote that second fill itself, which no recovery owes.
#[test]
fn a_miss_of_a_key_that_was_filled_twice_is_judged_by_the_fill_that_its_read_could_have_met() {
    let (later, judged) = (SESSION + 2, SESSION + 4);
    let twice = |second: u64| {
        let gone = (Op::Invalidate, 0, 1, SESSION);
        rows_of(&[(Op::Fill, 0, 1, SESSION), gone, (Op::Fill, 0, 2, second)])
    };
    let rule = |starts: &[Interrupted], rows: &Ledger, pass: Option<u64>, missed: &[u64]| {
        let opens = [(1, SESSION), (2, later), (3, judged)];
        let stream = Stream {
            acts: 4,
            refilled: 1,
            written: 3,
        };
        let record = pass.map(|began| {
            let mut record = reuse_record(0, 0);
            record.earlier = starts.last().map(|start| start.ordinal);
            (record.missed, record.exact, record.pass) = (vec![0], 0, [began; 2]);
            record
        });
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": missed.len(), "result": result});
        let missed = missed.iter().copied().collect();
        let rows = (rows, stream, None);
        let (report, verdict) = ruled(
            (starts, &opens),
            record.as_ref(),
            rows,
            &missed,
            (result, report),
        );
        let verdict = verdict.map(|result| result["reason_code"].as_str().unwrap().to_owned());
        (verdict, report.get("refused").cloned())
    };
    let start = |of: (u64, u64), (acked, owed): (u64, u64)| {
        let mut start = counting(of, "", owed);
        start.record.as_mut().unwrap().acked = acked;
        start
    };
    let first = |counts| start((1, SESSION), counts);
    let failed = (Ok("check:missed-fill".to_owned()), None);
    assert_eq!(
        rule(&[first((3, 1))], &twice(SESSION), Some(1), &[]),
        failed,
        "the pass missed the fill inside the count, and the one above it came behind the pass"
    );
    assert_eq!(
        rule(
            &[first((2, 0)), start((2, later), (1, 1))],
            &twice(later),
            None,
            &[0]
        ),
        failed,
        "start 2 owes the second version, and the count of start 1 leaves out the dead one"
    );
    assert_eq!(
        rule(&[first((2, 0))], &twice(judged), None, &[0]),
        (Ok("opened warm".to_owned()), None),
        "the full count of start 1 owes no fill either"
    );
}

/// A failure of the standing check stands beside a miss above a low count, whatever rule failed and whatever
/// ended the fill: the number is named beside it and withholds no verdict.
#[test]
fn a_standing_failure_stands_beside_a_miss_above_a_low_count_whatever_ended_the_fill() {
    for standing in [
        "check:1",
        "check:2",
        "check:3",
        "check:4",
        "check:5",
        "check:open",
    ] {
        let judged = FILL_ENDS.map(|end| {
            let (verdict, counts, refused) = judged_under(end, 2, (&[3], standing));
            let low = refused.contains("counts 2 owed acts, and its session holds 4 rows");
            (verdict, counts, low && refused.contains("missed, {3} were"))
        });
        let failed = (Ok(standing.to_owned()), [0, 1], true);
        assert_eq!(judged, std::array::from_fn(|_| failed.clone()));
    }
}

/// An owner that no device stands behind. Under `session` it serves each filled key of `rows` with the bytes of
/// its last fill, and misses the keys of `lost`.
struct Scripted<'l> {
    acts: Acts,
    rows: Ledger,
    session: u64,
    lost: &'l [u64],
}

impl Call for Scripted<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        assert_eq!(request.op, Op::Get, "{request:?}");
        let last = self.rows.last(request.key);
        let held = last.filter(|line| line.op == Op::Fill && !self.lost.contains(&line.key));
        let hit = |line: &Line| Replied::Hit {
            version: line.version,
            bytes: self.acts.content(line.key, line.version),
            at_us: None,
            judged_error: false,
        };
        Ok(Reply {
            session: self.session,
            replied: held.map_or(Replied::Miss, hit),
        })
    }
}

/// `written_cycle` is a cycle whose history its case writes. Start 1 opened over a simulated device and took no
/// act; its owner left no end record, so it reads as an interrupted start. The ledger holds `rows`, and the
/// pattern record stands.
fn written_cycle(rows: &[(Op, u64, u64, u64)]) -> Cycle {
    let (cycle, given) = (Cycle::new(), Given::default());
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    tenure(&cycle, (&mut rig, &mut Doubled::new()), (1, &given), |_| ());
    restated(dir, ("open", 1), &[("session", SESSION.into())]);
    let (pattern, _) = commands::patterned(exercise, WORKLOAD).unwrap();
    state::publish(dir, commands::PATTERN, pattern.as_bytes()).unwrap();
    let mut book = Book::created(dir, &exercise.header()).unwrap();
    for &(op, key, version, session) in rows {
        book.append(op, key, version, session).unwrap();
    }
    cycle
}

/// `written_start` adds start `ordinal` to a [`written_cycle`], which opened warm or cold under `session`, the
/// cold one beside a checkpoint that its store named.
fn written_start(cycle: &Cycle, (ordinal, session): (u64, u64), open: Opened) {
    let (word, code, peak) = match open {
        Opened::Warm => ("warm", "opened warm", json!(1)),
        _ => ("cold", "opened cold", Value::Null),
    };
    opening_from(&cycle.exercise, 1, (ordinal, session), false);
    let members = [
        ("open", word.into()),
        ("reason_code", code.into()),
        ("warm_reads_peak", peak),
        ("generation", (session >> 32).into()),
    ];
    restated(cycle.dir(), ("open", ordinal), &members);
    let named = [("checkpoint_named", true.into())];
    restated(cycle.dir(), ("gated", ordinal), &named);
}

/// `written_count` leaves the record of start `ordinal`, an answer that counts `owed` of `acked` acts as owed.
fn written_count(cycle: &Cycle, (ordinal, session): (u64, u64), (acked, owed): (u64, u64)) {
    let mut record = held_record("asked", (0, 0), &[]);
    (record.ask, record.session) = (Some(1), session);
    (record.acked, record.owed) = (acked, owed);
    let record = stated_at(&record, ordinal);
    let name = record_name("instant", ordinal);
    state::publish(cycle.dir(), &name, line(&record).as_bytes()).unwrap();
}

/// `check_written` runs the `check` of start `ordinal`, whose [`Scripted`] owner lost `lost`.
fn check_written(
    (cycle, exercise): (&Cycle, &Exercise),
    (ordinal, session): (u64, u64),
    lost: &[u64],
) -> (i32, Value, Value) {
    let rows = cycle.ledger();
    let connect = |_: &Exercise, acts: &Acts, _: &Opening| {
        Ok(Scripted {
            acts: acts.clone(),
            rows,
            session,
            lost,
        })
    };
    check_over(exercise, connect, ordinal)
}

/// A control host that lost a fill of its second round. Start 1 wrote the first round whole and stopped clean. The
/// volume changed hands, and start 2 filled the first keys again at the second round's version, up to the first one
/// that the first round left invalidated, and was killed; its record counts each of its acts but the last as owed.
/// The key of that last act missed: no verdict, as in a first round, at the check of start 3 and, where the
/// `reuse` of start 3 read the miss, at the check of a start 4 that serves the key again. With the count of every
/// act the same miss fails, and with each key served the cycle passes.
#[test]
fn a_key_lost_above_a_low_count_of_the_second_round_gives_no_verdict_as_in_a_first_round() {
    use super::super::cell::replace::{Change, GENERATION, Report, Side, change_record};
    let (second, third, fourth) = ((2 << 32) | 2, (2 << 32) | 4, (2 << 32) | 6);
    let pattern = Cycle::new().acts;
    let gone = |key: &u64| pattern.fate(*key) == Fate::Invalidated;
    let lost = (0..KEYS).find(gone).expect("a key left invalidated");
    let acts = pattern.acts();
    let version = acts.iter().map(|act| act.version).max().unwrap() + 1;
    let first = acts
        .iter()
        .map(|act| (act.op, act.key, act.version, SESSION));
    let rows = first.chain((0..=lost).map(|key| (Op::Fill, key, version, second)));
    let cycle = written_cycle(&rows.collect::<Vec<_>>());
    let dir = cycle.dir();
    cycle.ended(1);
    let side = |serial: &str, generation, attempts| Side {
        serial: serial.to_owned(),
        generation,
        owner: 1,
        attempts,
    };
    let change = Change {
        former: side("vol0a", 1, 1),
        successor: side("vol0b", 2, 0),
        report: Report::Harness,
    };
    let change = change_record(cycle.base(), 2, &change);
    state::publish(dir, &record_name(GENERATION, 2), change.as_bytes()).unwrap();
    written_start(&cycle, (2, second), Opened::Warm);
    written_start(&cycle, (3, third), Opened::Warm);
    let control = Exercise {
        event: Event::Return,
        arm: Arm::Control,
        ..cycle.exercise.clone()
    };
    let judged = |owed: u64, of: (u64, u64), missing: &[u64]| {
        written_count(&cycle, (2, second), (lost + 1, owed));
        check_written((&cycle, &control), of, missing)
    };
    let (exit, result, report) = judged(lost, (3, third), &[lost]);
    let low = format!(
        "start 2 is an answer that counts {lost} owed acts, and its session holds {} rows of the pattern",
        lost + 1
    );
    let above = format!("{{{lost}}} were");
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, result),
        (1, Value::Null),
        "the scan's miss: {report}"
    );
    assert!(told.contains(&low) && told.contains(&above), "{told}");
    let (exit, result, report) = judged(lost + 1, (3, third), &[lost]);
    let failed = (0, &json!("check:missed-fill"));
    assert_eq!((exit, &result["reason_code"]), failed, "{report}");
    let (exit, result, report) = judged(lost, (3, third), &[]);
    assert_eq!((exit, result["ok"].as_bool()), (0, Some(true)), "{report}");
    // The pass of start 3, which read each filled key and missed the lost one, and the clean stop of its owner.
    let (keys, rows) = (filled(&cycle.ledger()), cycle.ledger().lines.len() as u64);
    let mut pass = reuse_record(0, 0);
    (pass.earlier, pass.pass) = (Some(2), [rows; 2]);
    pass.keys = keys.iter().map(|(key, _)| *key).collect();
    pass.missed = vec![lost];
    (pass.read, pass.exact) = (keys.len() as u64, keys.len() as u64 - 1);
    let pass = stated_at(&pass, 3);
    state::publish(dir, &record_name("reuse", 3), line(&pass).as_bytes()).unwrap();
    cycle.ended(3);
    written_start(&cycle, (4, fourth), Opened::Warm);
    let (exit, result, report) = judged(lost, (4, fourth), &[]);
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, result),
        (1, Value::Null),
        "the recorded miss: {report}"
    );
    assert!(
        told.contains(&low) && told.contains("cell-reuse.3"),
        "{told}"
    );
}

/// A start that served and whose open record is gone. Start 1 was armed at an instant of the capture pass and filled
/// the keys 0 and 1, and took the invalidation of key 1 with no answer; its owner left a record, and start 2 opens
/// warm behind it. No open record names start 1, so no rule on an interrupted start finds it: the cycle gives no
/// verdict where key 1 misses, and where it is served, as by a recovery that lost the removal. In the third row
/// its owner left no record, and the ledger's rows alone show its session. In the fourth a start that took no act
/// lost its open record between a clean start and an honest interrupted one. A standing failure stays in each, and
/// the report names the missing record beside it.
#[test]
fn a_start_that_served_and_lost_its_open_record_gives_no_verdict_and_hides_no_standing_failure() {
    use super::pass::Stage as Held;
    let of = |start: u64| (start, SESSION + 2 * (start - 1));
    let judged = |recorded: bool, lost: &[u64], open: Opened| {
        let cycle = written_cycle(&[0, 1].map(|key| (Op::Fill, key, 1, SESSION)));
        arm(
            cycle.dir(),
            cycle.base(),
            1,
            Instant::Pass(Held::PublishSubmitted),
        );
        if recorded {
            written_count(&cycle, of(1), (2, 2));
        }
        written_start(&cycle, of(2), open);
        std::fs::remove_file(cycle.dir().join(record_name("open", 1))).unwrap();
        check_written((&cycle, &cycle.exercise), of(2), lost)
    };
    let between = |open: Opened| {
        let cycle = written_cycle(&[(Op::Fill, 0, 1, SESSION)]);
        cycle.ended(1);
        for start in [2, 3] {
            written_start(&cycle, of(start), Opened::Warm);
            written_count(&cycle, of(start), (0, 0));
        }
        written_start(&cycle, of(4), open);
        std::fs::remove_file(cycle.dir().join(record_name("open", 2))).unwrap();
        check_written((&cycle, &cycle.exercise), of(4), &[])
    };
    let one = "cell-instant.1 stands and cell-open.1 is missing";
    let row = format!("a row under session {SESSION}, which no accepted open");
    type Judge<'j> = &'j dyn Fn(Opened) -> (i32, Value, Value);
    let rows: [(&str, Judge<'_>, &str); 4] = [
        ("the key misses", &|open| judged(true, &[1], open), one),
        ("the key is served", &|open| judged(true, &[], open), one),
        ("no owner's record", &|open| judged(false, &[], open), &row),
        (
            "an earlier start",
            &between,
            "cell-instant.2 stands and cell-open.2 is missing",
        ),
    ];
    for (what, judge, words) in rows {
        let (exit, result, report) = judge(Opened::Warm);
        let told = report["no_result"].as_str().unwrap_or_default();
        assert_eq!((exit, result), (1, Value::Null), "{what}: {report}");
        assert!(told.contains(words), "{what}: {told}");
        let (exit, result, report) = judge(Opened::Cold);
        let named = report["refused"].as_str().unwrap_or_default();
        let failed = (0, &json!("check:3"));
        assert_eq!((exit, &result["reason_code"]), failed, "{what}: {report}");
        assert!(named.contains(words), "{what}: {named}");
    }
}

/// What leaves a standing verdict that holds: a start that died ahead of its open and was armed, with no row and
/// no owner's record; a start whose open was refused, beside an owner's record at its ordinal; and a cycle that
/// holds each open record. In each, start 1 filled a key and stopped clean, and start 3 serves it.
#[test]
fn a_start_with_no_open_and_no_act_a_refused_open_and_a_whole_cycle_keep_a_standing_verdict_that_holds()
 {
    let of = |start: u64| (start, SESSION + 2 * (start - 1));
    for form in ["died ahead of its open", "refused", "whole"] {
        let cycle = written_cycle(&[(Op::Fill, 0, 1, SESSION)]);
        cycle.ended(1);
        let open = match form {
            "refused" => Opened::Cold,
            _ => Opened::Warm,
        };
        written_start(&cycle, of(2), open);
        match form {
            "refused" => {
                refuse(cycle.dir(), 2);
                written_count(&cycle, of(2), (0, 0));
            }
            "whole" => cycle.ended(2),
            _ => {
                std::fs::remove_file(cycle.dir().join(record_name("open", 2))).unwrap();
                arm(cycle.dir(), cycle.base(), 2, Instant::PayloadWrite);
            }
        }
        written_start(&cycle, of(3), Opened::Warm);
        let (exit, result, report) = check_written((&cycle, &cycle.exercise), of(3), &[]);
        assert_eq!(
            (exit, result["ok"].as_bool()),
            (0, Some(true)),
            "{form}: {report}"
        );
        assert_eq!(report.get("refused"), None, "{form}: {report}");
    }
}

/// A failure that no refill could turn stands at a second check of a start. An earlier check's record of missed keys
/// stands at start 2, and each key that start 1 filled hits. In the first row start 2 is the one behind a replaced
/// volume and opened warm, which fails rule 4 by the open alone. In the others it opened warm over a clock that reads
/// untrusted and loaded nothing. There the earlier check's refill explains the hit of each key that its record names,
/// with no row in the ledger behind a check that was cut ahead of it: the hit of the one key that the record leaves
/// out fails rule 3, and where it names each key there is no verdict.
#[test]
fn a_second_check_prints_a_failure_that_no_refill_it_left_out_could_turn() {
    for (event, unnamed, code) in [
        (Event::Replace, 0, Some("check:4")),
        (Event::Plain, 1, Some("check:3")),
        (Event::Plain, 0, None),
    ] {
        let acts = Cycle::new().acts.acts();
        let rows = acts
            .iter()
            .map(|act| (act.op, act.key, act.version, SESSION));
        let cycle = written_cycle(&rows.collect::<Vec<_>>());
        cycle.ended(1);
        let second = (2, SESSION + 2);
        written_start(&cycle, second, Opened::Warm);
        if event == Event::Plain {
            emptied_open(&cycle.exercise);
        }
        let (base, held) = (cycle.base(), filled(&cycle.ledger()));
        let keys: Vec<u64> = held.iter().skip(unnamed).map(|fill| fill.0).collect();
        let record = json!({
            "form": super::super::cell::owner::FORM, "run": base.run, "cycle": base.cycle, "ordinal": 2,
            "session": second.1, "keys": keys,
        });
        // A replace is checked once, so no earlier report stands there.
        let report = (event != Event::Replace).then(|| ("check", json!({"stays": 1})));
        for (kind, record) in [("missed", record)].into_iter().chain(report) {
            let name = record_name(kind, 2);
            state::publish(cycle.dir(), &name, format!("{record}\n").as_bytes()).unwrap();
        }
        let exercise = Exercise {
            event,
            ..cycle.exercise.clone()
        };
        let (exit, result, report) = check_written((&cycle, &exercise), second, &[]);
        assert_eq!(
            (exit, result["reason_code"].as_str()),
            (i32::from(code.is_none()), code),
            "{unnamed}: {report}"
        );
        assert_eq!(report.get("stays").is_some(), code.is_none(), "{report}");
    }
}

/// A miss that no refill of an earlier check can stand for fails a second check, and the record of that check's
/// missed keys withholds a pass alone. Start 1 filled key 0 and was cut. The key misses at the second check's own
/// first read, or the `reuse` of start 2 read the miss and the key is served again: each fails where start 1 owed the
/// fill. Where its record leaves the fill out of its debt, and where no read but the earlier check's missed the key,
/// there is no verdict, and the earlier check's report stays.
#[test]
fn a_second_check_fails_by_a_miss_that_no_refill_stands_for_and_gives_no_verdict_on_a_served_key() {
    use super::super::cell::said::{Deferred, waiting};
    let of = |start: u64| (start, SESSION + 2 * (start - 1));
    let low = "start 1 is an answer that counts 0 owed acts";
    type Row<'r> = (&'r str, u64, bool, &'r [u64], Option<&'r str>);
    let rows: [Row<'_>; 5] = [
        ("missed again", 1, false, &[0], None),
        ("read by an earlier reuse", 1, true, &[], None),
        ("missed again above the count", 0, false, &[0], Some(low)),
        ("read by a reuse above the count", 0, true, &[], Some(low)),
        ("served", 1, false, &[], Some("cannot be excluded")),
    ];
    for (what, owed, carried, lost, withheld) in rows {
        let cycle = written_cycle(&[(Op::Fill, 0, 1, SESSION)]);
        let dir = cycle.dir();
        written_count(&cycle, of(1), (1, owed));
        written_start(&cycle, of(2), Opened::Warm);
        let last = if carried { 3 } else { 2 };
        if carried {
            let mut pass = reuse_record(0, 0);
            (pass.missed, pass.exact, pass.pass) = (vec![0], 0, [1; 2]);
            let name = record_name("reuse", 2);
            state::publish(dir, &name, line(&pass).as_bytes()).unwrap();
            cycle.ended(2);
            written_start(&cycle, of(3), Opened::Warm);
        }
        let stands = record_name("missed", last);
        std::fs::write(dir.join(&stands), b"{}\n").unwrap();
        let earlier = json!({"an earlier check's": "report"});
        let name = record_name("check", last);
        state::publish(dir, &name, format!("{earlier}\n").as_bytes()).unwrap();
        let said = Deferred::begin();
        let (exit, result, report) = check_written((&cycle, &cycle.exercise), of(last), lost);
        let told = waiting().join("\n");
        drop(said);
        let code = result["reason_code"].as_str();
        let Some(words) = withheld else {
            let failed = (0, Some("check:missed-fill"));
            assert_eq!((exit, code), failed, "{what}: {report}");
            let named = report["refused"].as_str().unwrap_or_default();
            assert!(named.contains(&stands), "{what}: {report}");
            continue;
        };
        assert_eq!((exit, code), (1, None), "{what}: {told}");
        assert_eq!(report, earlier, "{what}: the earlier report stays");
        for words in [words, &stands] {
            assert!(told.contains(words), "{what}: {told}");
        }
    }
}

/// A miss above a low count that the `reuse` of an earlier recovery recorded is no evidence against a later
/// failure. Start 1 was cut behind one fill, which its record leaves out of its debt, and the `reuse` of start 2
/// missed the key. Start 3 serves it again: its check gives no verdict where the standing one holds, and where
/// start 3 opened cold beside a named checkpoint it reads `check:3`, with the low count named beside it.
#[test]
fn a_recorded_miss_above_a_low_count_stands_beside_the_failure_of_a_later_start() {
    let of = |start: u64| (start, SESSION + 2 * (start - 1));
    let judged = |open: Opened| {
        let cycle = written_cycle(&[(Op::Fill, 0, 1, SESSION)]);
        written_count(&cycle, of(1), (1, 0));
        written_start(&cycle, of(2), Opened::Warm);
        let mut pass = reuse_record(0, 0);
        (pass.missed, pass.exact, pass.pass) = (vec![0], 0, [1; 2]);
        let name = record_name("reuse", 2);
        state::publish(cycle.dir(), &name, line(&pass).as_bytes()).unwrap();
        cycle.ended(2);
        written_start(&cycle, of(3), open);
        check_written((&cycle, &cycle.exercise), of(3), &[])
    };
    let low = "start 1 is an answer that counts 0 owed acts";
    let (exit, result, report) = judged(Opened::Warm);
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!((exit, result), (1, Value::Null), "{report}");
    assert!(told.contains(low), "{told}");
    let (exit, result, report) = judged(Opened::Cold);
    let named = report["refused"].as_str().unwrap_or_default();
    assert_eq!(
        (exit, &result["reason_code"]),
        (0, &json!("check:3")),
        "{report}"
    );
    assert!(named.contains(low), "{named}");
}

/// What `check` withholds a pass for leaves a standing failure as it reads. Start 2 opens cold beside a
/// checkpoint that its store named, which fails rule 3. In the first row start 1 was cut behind one fill, which
/// its record counts as acknowledged and not owed, and the key missed. In the others every key is served beside
/// evidence that proves no failure and would withhold a pass: a pass of `reuse` that left no record, and a
/// record that states no `pass`, behind the interruption of start 1 and behind its clean stop, where the rules
/// behind an interruption ask nothing.
#[test]
fn a_standing_failure_stands_beside_each_doubt_that_withholds_a_pass_alone() {
    let later = SESSION + 2;
    let judge = |clean: bool, lost: &[u64], plant: &dyn Fn(&Cycle)| {
        let cycle = written_cycle(&[(Op::Fill, 0, 1, SESSION)]);
        if clean {
            cycle.ended(1);
        }
        written_count(&cycle, (1, SESSION), (1, 0));
        written_start(&cycle, (2, later), Opened::Cold);
        plant(&cycle);
        let (exit, result, report) = check_written((&cycle, &cycle.exercise), (2, later), lost);
        let named = report["refused"].as_str().unwrap_or_default().to_owned();
        (exit, result["reason_code"].clone(), named)
    };
    let reserved = |cycle: &Cycle| {
        let name = record_name("reuse-attempt", 2);
        state::publish(cycle.dir(), &name, b"{}\n").unwrap();
    };
    let unpassed = |cycle: &Cycle| {
        let mut record = serde_json::to_value(reuse_record(0, 0)).unwrap();
        record.as_object_mut().unwrap().remove("pass");
        let name = record_name("reuse", 2);
        state::publish(cycle.dir(), &name, format!("{record}\n").as_bytes()).unwrap();
    };
    type Plant<'p> = &'p dyn Fn(&Cycle);
    let rows: [(bool, &[u64], Plant<'_>, &str); 5] = [
        (
            false,
            &[0],
            &|_| (),
            "start 1 is an answer that counts 0 owed acts",
        ),
        (
            false,
            &[],
            &reserved,
            "start 2 holds the reservation of a reuse",
        ),
        (false, &[], &unpassed, "states no member `pass`"),
        (
            true,
            &[],
            &reserved,
            "start 2 holds the reservation of a reuse",
        ),
        (true, &[], &unpassed, "states no member `pass`"),
    ];
    let judged = rows.map(|(clean, lost, plant, words)| {
        let (exit, code, named) = judge(clean, lost, plant);
        (exit, code, named.contains(words))
    });
    let failed = (0, json!("check:3"), true);
    assert_eq!(judged, std::array::from_fn(|_| failed.clone()));
}

#[test]
fn two_interrupted_starts_under_one_session_are_no_result_and_under_two_sessions_each_keeps_its_debt()
 {
    let later = SESSION + (1 << 32);
    // Three fills of the first session, and one refill of key 3 under the second.
    let rows = |second: u64| {
        rows_of(&[
            (Op::Fill, 0, 1, SESSION),
            (Op::Fill, 3, 1, SESSION),
            (Op::Fill, 4, 1, SESSION),
            (Op::Fill, 3, 1, second),
        ])
    };
    let answered = |ordinal: u64, session: u64, (acked, owed): (u64, u64)| {
        let mut record = held_record("asked", (0, 0), &[]);
        (record.ask, record.session) = (Some(1), session);
        (record.acked, record.owed) = (acked, owed);
        Interrupted {
            ordinal,
            session: Some(session),
            armed: None,
            record: Some(record),
            settled: None,
        }
    };
    let stream = Stream {
        acts: 3,
        refilled: 1,
        written: 3,
    };
    let missed = BTreeSet::from([0]);
    let among = |(starts, opens): (&[Interrupted], &[(u64, u64)]),
                 ledger: &Ledger,
                 standing: &str,
                 reused: Option<&Reused>| {
        let result = json!({"ok": standing == "opened warm", "reason_code": standing});
        let report = json!({"missed_fills": 1, "result": result});
        let (report, verdict) = ruled(
            (starts, opens),
            reused,
            (ledger, stream, None),
            &missed,
            (result, report),
        );
        (
            verdict.map(|result| result["reason_code"].clone()),
            report["missed_failing"].clone(),
        )
    };
    let rule =
        |starts: &[Interrupted], ledger: &Ledger, standing: &str, reused: Option<&Reused>| {
            among(
                (starts, &opens_of(starts, ledger)),
                ledger,
                standing,
                reused,
            )
        };
    // Start 1's answer counts none of its three acts as owed, where its fill sent each act of the pattern and
    // ended only once each was owed: the answer lowers no debt, and under two sessions the miss of key 0,
    // whose fill stands above the answer's count, is excused by no record.
    let apart = [answered(1, SESSION, (3, 0)), answered(2, later, (1, 1))];
    let (verdict, failing) = rule(&apart, &rows(later), "opened warm", None);
    let refusal =
        verdict.expect_err("an answer that counts fewer owed acts than its session's rows");
    assert!(
        refusal.contains("the record of start 1 is an answer that counts 0 owed acts")
            && refusal.contains("its session holds 3 rows of the pattern")
            && refusal.contains("lowers no debt")
            && refusal.contains("of the keys that missed, {0} were filled above"),
        "the words name the record's count, the session's rows and the key that missed above the count: \
         {refusal}"
    );
    assert!(
        !refusal.contains("waited for"),
        "the words state the low count and nothing of what the fill did: {refusal}"
    );
    assert_eq!(
        failing,
        json!(0),
        "two sessions: no row of start 2 is a debt of start 1, and no miss fails"
    );
    let owing = [answered(1, SESSION, (3, 3)), answered(2, later, (1, 1))];
    assert_eq!(
        rule(&owing, &rows(later), "opened warm", None),
        (Ok(json!("check:missed-fill")), json!(1)),
        "two sessions: the fill of key 0 inside start 1's debt fails on its miss"
    );
    // Under one session the four rows are counted for both starts and held to the first start's debt alone:
    // the second start owes each of its acts, and which rows are its acts cannot be told.
    let merged = [answered(1, SESSION, (4, 0)), answered(2, SESSION, (4, 4))];
    let (verdict, _) = rule(&merged, &rows(SESSION), "opened warm", None);
    let refusal = verdict.expect_err("two interrupted starts under one session");
    assert!(
        refusal.contains("starts 1 and 2 opened under one session"),
        "{refusal}"
    );
    let mut met = met_record(0, 0, 3);
    met.earlier = Some(2);
    assert_eq!(
        rule(&merged, &rows(SESSION), "opened warm", Some(&met)).0,
        Ok(json!("check:1")),
        "a hit with other bytes stands ahead of the shared session"
    );
    assert_eq!(
        rule(&merged, &rows(SESSION), "check:2", None).0,
        Ok(json!("check:2")),
        "and so does a standing failure of rule 2"
    );
    // Every accepted open of the cycle is held to the interrupted starts' sessions: a clean start's and the
    // judged start's too. Start 2 owes each of its four acts, and under the session of a clean start 1 or of
    // the judged start 3 which rows are its acts cannot be told.
    let alone = [answered(2, SESSION, (4, 4))];
    let (clean, judging) = (
        [(1, SESSION), (2, SESSION), (3, later)],
        [(1, later), (2, SESSION), (3, SESSION)],
    );
    for (opens, twins) in [(clean, "starts 1 and 2"), (judging, "starts 2 and 3")] {
        let (verdict, _) = among((&alone, &opens), &rows(SESSION), "opened warm", None);
        let refusal =
            verdict.expect_err("an interrupted start under another accepted open's session");
        assert!(
            refusal.contains(&format!("{twins} opened under one session {SESSION}")),
            "{refusal}"
        );
        assert_eq!(
            among((&alone, &opens), &rows(SESSION), "check:2", None).0,
            Ok(json!("check:2")),
            "a standing failure of rule 2 stands ahead of that shared session too"
        );
    }
    let distinct = [(1, SESSION), (2, later), (3, later + (1 << 32))];
    assert_eq!(
        among((&owing, &distinct), &rows(later), "opened warm", None),
        (Ok(json!("check:missed-fill")), json!(1)),
        "each accepted open under a session of its own: the interrupted starts keep their debts"
    );
    // Start 1 stopped cleanly before start 2 was interrupted, so its acknowledged fill of key 0 still counts.
    // If start 3 reuses the session, the judge can mistake start 3's refill for start 1's acknowledged fill.
    let between = [answered(2, later, (1, 1))];
    let rejoined = [(1, SESSION), (2, later), (3, SESSION)];
    assert_eq!(
        among((&between, &distinct), &rows(later), "opened warm", None),
        (Ok(json!("check:missed-fill")), json!(1)),
        "the clean start 1 under a session of its own: its fill of key 0 binds, and the miss fails"
    );
    let (verdict, _) = among((&between, &rejoined), &rows(later), "opened warm", None);
    let refusal = verdict.expect_err("a clean start under the judged start's session");
    assert!(
        refusal.contains(&format!(
            "starts 1 and 3 opened under one session {SESSION}"
        )),
        "{refusal}"
    );
    assert_eq!(
        among((&between, &rejoined), &rows(later), "check:2", None).0,
        Ok(json!("check:2")),
        "a standing failure of rule 2 stands ahead of the clean start's shared session"
    );
}

/// A connection whose every reply reads under `session`, whatever session its owner serves under.
struct Under<C> {
    call: C,
    session: u64,
}

impl<C: Call> Call for Under<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.call.call(request)?;
        reply.session = self.session;
        Ok(reply)
    }
}

#[test]
fn a_check_is_no_result_where_the_judged_start_opened_under_the_interrupted_start_s_session() {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let session_of = |ordinal: u64| {
        let open = state::read(dir, &record_name("open", ordinal)).unwrap();
        let open: Value = serde_json::from_str(open.expect("the open record").trim_end()).unwrap();
        open["session"]
            .as_u64()
            .expect("the session of an accepted open")
    };
    // The open record of start 2 names `session`; its owner serves under the session it opened under.
    let opened_under = |session: u64| {
        let name = record_name("open", 2);
        let open = state::read(dir, &name).unwrap().expect("the open record");
        let mut open: Value = serde_json::from_str(open.trim_end()).unwrap();
        open["session"] = session.into();
        state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
    };
    let report = || {
        let text = state::read(dir, &record_name("check", 2)).unwrap();
        serde_json::from_str::<Value>(text.expect("the check report").trim_end()).unwrap()
    };
    let (apart, shared) = behind_a_kill(&cycle, || {
        let (first, served) = (session_of(1), session_of(2));
        let check_under = |session: u64| {
            let seen = Seen {
                boot: None,
                host_time: false,
            };
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let mut serving = opening.clone();
                serving.session = Some(served);
                let call = commands::remote(exercise, acts, &serving)?;
                Ok(Under { call, session })
            };
            let mut out = Vec::new();
            let seams = (commands::answering, connect);
            let held = exercise.clone();
            let exit = checking(
                held,
                (own_euid(), None),
                &seen,
                seams,
                &mut clock_us,
                &mut out,
            );
            (exit, String::from_utf8(out).unwrap(), report())
        };
        let apart = check_under(served);
        opened_under(first);
        let shared = check_under(first);
        opened_under(served);
        (apart, shared)
    });
    let result = tagged(&apart.1, "RESULT").unwrap_or(Value::Null);
    assert_eq!(
        (apart.0, result["ok"].as_bool(), &apart.2["no_result"]),
        (0, Some(true), &Value::Null),
        "the judged start under a session of its own: {}",
        apart.2
    );
    let why = shared.2["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (shared.0, shared.1.as_str(), result_of(&shared.2)),
        (1, "", &Value::Null),
        "the judged start under the session of the start it stands behind: {}",
        shared.2
    );
    assert!(
        why.contains("starts 1 and 2 opened under one session"),
        "{why}"
    );
}

/// A connection that answers each read with a miss and hands every other request on.
struct Unserved<C>(C);

impl<C: Call> Call for Unserved<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.0.call(request)?;
        if request.op == Op::Get {
            reply.replied = Replied::Miss;
        }
        Ok(reply)
    }
}

/// `refilled_behind_a_clean_start` runs a cycle of five starts and returns the `check` of the fifth. Start 1
/// fills and is killed, and its record is rewritten to count no act as owed, so each of its fills stands past
/// its owed count; that answer is below what its fill waited for and lowers no debt.
/// Start 2 stops clean and start 3 is killed, each with no row. At start 4 a reuse reads a miss of every filled
/// key, so it writes no row, and start 4 stops clean. Start 5 opens, and a refill of the first filled key stands
/// in the ledger under the session of its open: the session of start 2 where `shared` holds, with the owner's
/// replies read under it, and start 5's own else. Where `shared` holds, the open record of start 5 is published
/// again only behind the socket of its owner: the owner links the record, syncs the directory, holds the entry
/// at the name to the file it linked and listens behind that alone, so a record that took the name ahead of
/// that check would end the owner with no socket and leave the check of start 5 with no owner to dial.
///
/// `carried` selects the miss that the returned `check` judges. With `carried` set, the reuse of start 4
/// records the miss and the `check` of start 5 carries it. With `carried` clear, the cycle ends at start 4,
/// and the connection of its `check` answers a miss to each read of the refilled key.
fn refilled_behind_a_clean_start(shared: bool, carried: bool) -> (i32, Value, Value) {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, sent, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(
        sent,
        (0, String::new()),
        "the fill behind which the kill lands"
    );
    let mut record = cycle.record(1).expect("the answer to the fill's ask");
    record.owed = 0;
    state::publish(dir, &record_name("instant", 1), line(&record).as_bytes()).unwrap();
    let rows = cycle.ledger().lines.len();
    let (key, version) = filled(&cycle.ledger())[0];
    let second = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &second);
    let (second, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| ());
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    cycle.ended(2);
    let third = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &third);
    let (third, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |kill| {
        kill.store(true, Ordering::Release);
    });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    let fourth = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fourth);
    if carried {
        let (fourth, reused, _) = tenure(&cycle, (&mut rig, &mut doubled), (4, &given), |_| {
            let unserved = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                commands::remote(exercise, acts, opening).map(Unserved)
            };
            reusing(exercise, own_euid(), unserved, &mut clock_us)
        });
        assert_eq!(
            (reused, fourth.open, &fourth.stopped),
            (0, Opened::Warm, &Stopped::Clean),
            "{fourth:?}"
        );
        cycle.ended(4);
        let tally: Reused = recorded(dir, "reuse", 4, base).unwrap().unwrap();
        assert_eq!(
            (tally.earlier, tally.exact, tally.missed.contains(&key)),
            (Some(3), 0, true),
            "the reuse of start 4 stands behind the kill of start 3 and read a miss of every key: {tally:?}"
        );
    }
    assert_eq!(
        cycle.ledger().lines.len(),
        rows,
        "starts 2, 3 and 4 wrote no row"
    );
    let session_of = |ordinal: u64| {
        let open = state::read(dir, &record_name("open", ordinal)).unwrap();
        let open: Value = serde_json::from_str(open.expect("the open record").trim_end()).unwrap();
        open["session"]
            .as_u64()
            .expect("the session of an accepted open")
    };
    let last = if carried { 5 } else { 4 };
    let closing = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &closing);
    let (closing, checked, _) = tenure(&cycle, (&mut rig, &mut doubled), (last, &given), |_| {
        let (clean, served) = (session_of(2), session_of(last));
        let under = if shared { clean } else { served };
        if shared {
            // The owner listens behind its check of the entry at the open record's name.
            let socket = dir.join(SOCKET);
            let begun = Reading::now();
            while !socket.exists() && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(
                socket.exists(),
                "the owner of start {last} listens behind its open record"
            );
            let name = record_name("open", last);
            let open = state::read(dir, &name).unwrap().expect("the open record");
            let mut open: Value = serde_json::from_str(open.trim_end()).unwrap();
            open["session"] = clean.into();
            state::publish(dir, &name, format!("{open}\n").as_bytes()).unwrap();
        }
        let held = Book::open(dir, &exercise.header()).unwrap();
        let (_, mut book) = held.expect("the cycle's ledger");
        book.append(Op::Fill, key, version, under).unwrap();
        drop(book);
        let seen = Seen {
            boot: None,
            host_time: false,
        };
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let mut serving = opening.clone();
            serving.session = Some(served);
            let call = commands::remote(exercise, acts, &serving)?;
            let call = Under {
                call,
                session: under,
            };
            Ok(Changing {
                call,
                miss: (!carried).then_some(key),
                other: None,
                sent: None,
            })
        };
        let mut out = Vec::new();
        let seams = (commands::answering, connect);
        let held = exercise.clone();
        let exit = checking(
            held,
            (own_euid(), None),
            &seen,
            seams,
            &mut clock_us,
            &mut out,
        );
        let out = String::from_utf8(out).unwrap();
        let report = state::read(dir, &record_name("check", last)).unwrap();
        let report = serde_json::from_str::<Value>(report.expect("the check report").trim_end());
        (
            exit,
            tagged(&out, "RESULT").unwrap_or(Value::Null),
            report.unwrap(),
        )
    });
    assert_eq!(closing.open, Opened::Warm, "{closing:?}");
    checked
}

/// A later open under the session of an earlier clean start makes the carried judgment no result. Every row of
/// a clean start's session binds the recovery that stands behind a later interruption, so the refill that
/// start 5 sent under the session of start 2 would bind the recovery of start 4 as a fill that start 2
/// acknowledged, and the miss that the reuse of start 4 recorded, which that recovery did not owe, would fail
/// the cycle. The rows of the two starts cannot be told apart, so the check of start 5 gives no result.
#[test]
fn a_carried_miss_is_no_result_where_a_later_open_shares_the_session_of_a_clean_start_that_binds_it()
 {
    let (exit, result, report) = refilled_behind_a_clean_start(true, true);
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            &result,
            result_of(&report),
            told.contains("cell-reuse.4")
                && told.contains("starts 2 and 5 opened under one session")
        ),
        (1, &Value::Null, &Value::Null, true),
        "start 5 opened under the session of the clean start 2 and refilled a key that the reuse of start \
         4 missed: the carried judgment is refused, and the miss is no missed fill: {report}"
    );
}

/// The same history with start 5 under a session of its own: its refill binds no recovery. The record of
/// start 1 is an answer that counts no act as owed where its fill sent each act of the pattern and ended only
/// once each was owed, so it lowers no debt: the miss that the reuse of start 4 recorded is excused by no
/// record, and the cycle is no result under those words, and no more under the words of a shared session.
#[test]
fn a_carried_miss_is_no_result_by_the_answer_that_lowers_no_debt_where_the_later_open_has_a_session_of_its_own()
 {
    let (exit, result, report) = refilled_behind_a_clean_start(false, true);
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            &result,
            report.get("missed_carried"),
            report.get("refused")
        ),
        (1, &Value::Null, None, None),
        "start 5 under a session of its own: its refill binds nothing at the recovery of start 4, and the \
         answer of start 1 that counts no act as owed excuses no recorded miss: {report}"
    );
    assert!(
        told.contains("cell-reuse.4")
            && told.contains("the record of start 1 is an answer that counts 0 owed acts")
            && told.contains("lowers no debt")
            && !told.contains("opened under one session"),
        "{report}"
    );
}

/// Start 4's `check` and the carried judgment apply the same session-binding rule to a miss. Under a session
/// of its own, start 4 counts the miss and passes the check. Where start 2 and start 4 share the session that
/// recorded the refill, `check` returns `no_result` for the miss.
#[test]
fn a_miss_is_no_result_where_the_judged_start_shares_the_session_of_a_clean_start_that_binds_it() {
    let (exit, result, report) = refilled_behind_a_clean_start(false, false);
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            &result,
            &report["missed_fills"],
            &report["missed_failing"],
            report.get("refused")
        ),
        (1, &Value::Null, &json!(1), &json!(0), None),
        "start 4 under a session of its own: the check counts the miss of the refilled key, the refill \
         binds nothing at the recovery of start 4, and the answer of start 1 that counts no act as owed \
         excuses no miss: {report}"
    );
    assert!(
        told.contains("the record of start 1 is an answer that counts 0 owed acts")
            && told.contains("lowers no debt")
            && !told.contains("opened under one session"),
        "{report}"
    );
    let (exit, result, report) = refilled_behind_a_clean_start(true, false);
    let told = report["no_result"].as_str().unwrap_or_default();
    assert_eq!(
        (
            exit,
            &result,
            result_of(&report),
            told.contains("starts 2 and 4 opened under one session")
        ),
        (1, &Value::Null, &Value::Null, true),
        "start 4 opened under the session of the clean start 2 and missed a key that a row of that session \
         refilled: the judgment is refused, and the miss is no missed fill: {report}"
    );
}

#[test]
fn session_rows_above_a_hold_s_acknowledged_acts_are_no_result_and_stay_placed_behind_an_answer() {
    let payload = "payload-write-outstanding";
    let ledger = rows_of(&[(Op::Fill, 9, 1, SESSION); 3]);
    let stream = Stream {
        acts: 4,
        refilled: 1,
        written: 3,
    };
    let unmissed = BTreeSet::new();
    // `held` is the record of a hold; else the record answers an ask of a start with no instant.
    let rule = |held: bool, acked: u64, standing: &str, reused: Option<&Reused>| {
        let mut record = match held {
            true => held_record(payload, (1, 0), &[]),
            false => held_record("asked", (1, 1), &[]),
        };
        record.ask = (!held).then_some(1);
        (record.acked, record.owed) = (acked, acked);
        let interrupted = Interrupted {
            ordinal: 1,
            session: Some(SESSION),
            armed: held.then(|| armed(payload, None)),
            record: Some(record),
            settled: None,
        };
        let result = json!({"ok": standing == "opened warm", "reason_code": standing});
        let report = json!({"missed_fills": 0, "result": result});
        let read = (&ledger, stream, None);
        let starts = [interrupted];
        let verdict = ruled(
            (&starts, &opens_of(&starts, read.0)),
            reused,
            read,
            &unmissed,
            (result, report),
        )
        .1;
        verdict.map(|result| result["reason_code"].clone())
    };
    let placed = Ok(json!("opened warm"));
    assert_eq!(
        (
            rule(true, 3, "opened warm", None),
            rule(true, 4, "opened warm", None)
        ),
        (placed.clone(), placed.clone()),
        "a hold's record that counts the session's 3 rows, or one acknowledgment more, places them"
    );
    let above = rule(true, 2, "opened warm", None).expect_err("a row above a hold's count");
    assert!(
        above.contains("holds 3 rows of the session of start 1")
            && above.contains("more than the 2 acts that its owner acknowledged ahead of its hold"),
        "a parked owner acknowledges no further act, so a third row is no row of an act it acknowledged: \
         {above}"
    );
    assert_eq!(
        rule(false, 2, "opened warm", None),
        placed,
        "an owner that answered an ask served on: rows above the answer's count stay placed"
    );
    assert_eq!(
        (
            rule(true, 2, "opened warm", Some(&met_record(0, 0, 9))),
            rule(true, 2, "check:1", None),
            rule(true, 2, "check:2", None)
        ),
        (
            Ok(json!("check:1")),
            Ok(json!("check:1")),
            Ok(json!("check:2"))
        ),
        "a hit with other bytes and a standing failure of rule 2 stand ahead of the row above the count"
    );
    assert!(
        rule(true, 2, "check:3", None).is_err(),
        "a standing failure of rule 3 stays behind it"
    );
}

/// The judgment reads the report that the standing check handed and no check report of the state directory,
/// so a report of another ordinal, cycle or run that another writer puts under the report's name between the
/// standing check and the judgment is no input of it: the check judges the cycle, and its one report
/// replaces the entry.
#[test]
fn a_report_of_another_ordinal_cycle_or_run_under_the_report_s_name_behind_the_standing_check_is_replaced_by_the_judged_report()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let name = record_name("check", 2);
    let result = json!({"ok": true, "reason_code": "opened warm"});
    let (mut cycled, mut run) = (exercise.clone(), exercise.clone());
    cycled.base.cycle += 1;
    run.base.run.push('x');
    let others = [
        ("ordinal", commands::check_report(exercise, 3, &result, 0)),
        ("cycle", commands::check_report(&cycled, 2, &result, 0)),
        ("run", commands::check_report(&run, 2, &result, 0)),
    ];
    let checks = behind_a_kill(&cycle, || {
        others.map(|(member, planted)| {
            let checked = check_behind(exercise, || {
                state::publish(dir, &name, planted.as_bytes()).unwrap();
            });
            (checked, state::read(dir, &name).unwrap(), member)
        })
    });
    let own = commands::check_report(exercise, 2, &Value::Null, 0);
    let own: Value = serde_json::from_str(own.trim_end()).unwrap();
    for ((exit, out), stands, member) in checks {
        assert_eq!(
            (exit, tagged(&out, "RESULT").is_some()),
            (0, true),
            "a report of another {member} under the report's name is no input of the judgment: {out}"
        );
        let report: Value = serde_json::from_str(stands.expect("the report").trim_end()).unwrap();
        for fixed in ["ordinal", "cycle", "run"] {
            assert_eq!(
                report[fixed], own[fixed],
                "{member}: the judged report replaces the entry and states the exercise's own {fixed}"
            );
        }
        assert_eq!(report["interrupted"], json!(1), "{member}: {report}");
    }
}

/// The judgment reads the report that the standing check handed and no check report of the state directory,
/// so a report of the other arm, or of an event that states a replacement, that another writer puts under the
/// report's name between the standing check and the judgment is no input of it: the check judges the cycle,
/// and its one report replaces the entry, as it replaces a report of the exercise's own form.
#[test]
fn a_report_of_the_other_arm_or_a_replacement_under_the_report_s_name_behind_the_standing_check_is_replaced_by_the_judged_report()
 {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let name = record_name("check", 2);
    let result = json!({"ok": true, "reason_code": "opened warm"});
    let (mut control, mut cut) = (exercise.clone(), exercise.clone());
    control.arm = Arm::Control;
    cut.event = Event::Cut;
    let others = [
        (
            "the control arm",
            commands::check_report(&control, 2, &result, 0),
        ),
        (
            "an event that states a replacement",
            commands::check_report(&cut, 2, &result, 0),
        ),
        (
            "the exercise's own arm, with no replacement member",
            commands::check_report(exercise, 2, &result, 0),
        ),
    ];
    let checks = behind_a_kill(&cycle, || {
        others.map(|(member, planted)| {
            let checked = check_behind(exercise, || {
                state::publish(dir, &name, planted.as_bytes()).unwrap();
            });
            (checked, state::read(dir, &name).unwrap(), member)
        })
    });
    for ((exit, out), stands, member) in checks {
        assert_eq!(
            (exit, tagged(&out, "RESULT").is_some()),
            (0, true),
            "a report of {member} under the report's name is no input of the judgment: {out}"
        );
        let report: Value = serde_json::from_str(stands.expect("the report").trim_end()).unwrap();
        assert_eq!(
            (
                &report["arm"],
                report.get("replacement"),
                &report["interrupted"]
            ),
            (&json!("event"), None, &json!(1)),
            "{member}: the judged report replaces the entry: {report}"
        );
    }
}

/// `reported` holds the report that the standing check handed to each member that check's writer fixes for
/// the exercise and the start. A handed text that is no JSON or no object, or that states another form,
/// ordinal, cycle, run or arm, or the replacement member of another event, is refused, and the exercise's own
/// report is returned. It reads the handed text alone: the exercise's own report under the start's name in
/// the state directory stands in for no other start's handed report.
#[test]
fn a_handed_report_that_is_no_object_or_of_another_form_ordinal_cycle_run_arm_or_replacement_is_refused()
 {
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let result = json!({"ok": true, "reason_code": "opened warm"});
    let (mut cycled, mut run) = (exercise.clone(), exercise.clone());
    let (mut control, mut cut) = (exercise.clone(), exercise.clone());
    cycled.base.cycle += 1;
    run.base.run.push('x');
    control.arm = Arm::Control;
    cut.event = Event::Cut;
    let own = commands::check_report(exercise, 2, &result, 0);
    let formed = {
        let mut report: Value = serde_json::from_str(own.trim_end()).unwrap();
        report["form"] = json!(report["form"].as_u64().expect("the report's form") + 1);
        format!("{report}\n")
    };
    let (shapeless, another) = (
        "is no object",
        "is of another form, run, cycle, ordinal, arm or replacement",
    );
    let others = [
        ("an array", "[]\n".to_owned(), shapeless),
        ("a null", "null\n".to_owned(), shapeless),
        ("another form", formed, another),
        (
            "another ordinal",
            commands::check_report(exercise, 3, &result, 0),
            another,
        ),
        (
            "another cycle",
            commands::check_report(&cycled, 2, &result, 0),
            another,
        ),
        (
            "another run",
            commands::check_report(&run, 2, &result, 0),
            another,
        ),
        (
            "the control arm",
            commands::check_report(&control, 2, &result, 0),
            another,
        ),
        (
            "an event that states a replacement",
            commands::check_report(&cut, 2, &result, 0),
            another,
        ),
    ];
    for (member, text, refusal) in others {
        let refused = reported(exercise, 2, &handed(2, &text)).unwrap_err();
        assert!(refused.ends_with(refusal), "{member}: {refused}");
    }
    let unparsed = reported(exercise, 2, &handed(2, "{\n")).unwrap_err();
    assert!(
        unparsed.starts_with("cell-check.2: "),
        "a text that is no JSON is told under the report's name: {unparsed}"
    );
    state::publish(cycle.dir(), &record_name("check", 2), own.as_bytes()).unwrap();
    let third = commands::check_report(exercise, 3, &result, 0);
    let refused = reported(exercise, 2, &handed(3, &third)).unwrap_err();
    assert_eq!(
        refused,
        format!("cell-check.3 {another}"),
        "the handed report of another start, beside the start's own report under its name"
    );
    let report = reported(exercise, 2, &handed(2, &own)).expect("the exercise's own report");
    assert_eq!(report["result"], result, "{report}");
}

#[test]
fn a_check_exits_2_for_a_start_history_it_cannot_read_ahead_of_the_standing_check() {
    let cycle = Cycle::new();
    std::fs::write(cycle.dir().join("cell-start.x"), b"").unwrap();
    let (exit, out) = check(&cycle.exercise);
    assert_eq!(
        (exit, out.as_str()),
        (2, ""),
        "an entry under the start records' prefix that names no ordinal is a usage error, as the standing \
         check reads it"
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
    let unanswered = settled(at, (4, SESSION), (&mut clock, &mut |_| {})).unwrap_err();
    assert!(
        unanswered.contains("stated no record for ask 2"),
        "a record that answers an earlier ask does not answer this one: {unanswered}"
    );
}

fn connected(exercise: &Exercise) -> u64 {
    let (_, opening) = last_open(exercise, WORKLOAD).unwrap();
    opening.session.expect("the open's session")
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
                let (time, readings) = (AtomicU64::new(0), AtomicU64::new(0));
                let rows = Mutex::new(None);
                let now = || {
                    let step = if late { 100_000 } else { 200_000_000 };
                    let at = time.fetch_add(step, Ordering::AcqRel) + step;
                    if late && readings.fetch_add(1, Ordering::AcqRel) == 2 {
                        let ledger = Book::open(dir, &exercise.header()).unwrap();
                        *rows.lock().unwrap() = ledger.map(|(ledger, _)| ledger.lines.len() as u64);
                        let mut record = held_record(instant.word(), (1, 0), &[]);
                        record.session = connected(exercise);
                        let name = record_name("instant", 1);
                        state::publish(dir, &name, line(&record).as_bytes()).unwrap();
                    }
                    Some(at)
                };
                let mut out = Vec::new();
                let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
                let turn = (&now as Shared<'_>, || true);
                let exit =
                    filling_behind(exercise, &held, commands::remote, timing, &mut out, turn);
                kill.store(true, Ordering::Release);
                let rows = rows.into_inner().unwrap();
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

/// The system can refuse the fill's watcher its thread. No watcher then relays the owner's record, so the fill
/// ends ahead of the standing fill, which sends the pattern: it asks for no connection to an owner, writes no
/// pattern record, prints no line and exits 1. The spawner here returns the refusal of a system that has no
/// thread to give.
#[test]
fn a_fill_whose_watcher_gets_no_thread_exits_1_unconnected() {
    let (held, unheld) = (
        Given {
            instant: Some(Instant::PayloadWrite),
            ..Given::default()
        },
        Given::default(),
    );
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, filled, parks) = tenure(&cycle, (&mut rig, &mut doubled), (1, &unheld), |kill| {
        assert_eq!(super::commands::armed(exercise, &held), 0);
        let (made, sent, mut out) = (Cell::new(false), Cell::new(0), Vec::new());
        let counting = |_: &Exercise, _: &Acts, opening: &Opening| {
            made.set(true);
            let session = opening.session.ok_or("the open record names no session")?;
            Ok(Counting(&sent, session))
        };
        let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
        let exit = filling_with(
            exercise,
            own_euid(),
            &held,
            counting,
            timing,
            &mut out,
            (&clock_us, |_, _| Err(std::io::ErrorKind::WouldBlock.into())),
        );
        let (_, stands) = commands::patterned(exercise, WORKLOAD).unwrap();
        kill.store(true, Ordering::Release);
        (exit, made.get(), stands, String::from_utf8(out).unwrap())
    });
    assert_eq!((first.open, parks), (Opened::Cold, 0), "{first:?}");
    assert_eq!(
        filled,
        (1, false, false, String::new()),
        "a fill whose watcher is given no thread exits 1, asks for no connection to an owner, writes no \
         pattern record and prints no line"
    );
}

#[test]
fn a_fill_asks_settles_and_relays_in_the_directory_it_holds_whatever_the_state_path_names_behind_its_hold()
 {
    for instant in [None, Some(Instant::PayloadWrite)] {
        let (given, unheld) = (
            Given {
                instant,
                ..Given::default()
            },
            Given::default(),
        );
        let cycle = Cycle::new();
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        let sent = cycle.acts.steps().count() as u64;
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (first, (exit, out, planted), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &unheld), |kill| {
                if instant.is_some() {
                    assert_eq!(super::commands::armed(exercise, &given), 0);
                }
                let (swapped, session) = (Mutex::new(None), AtomicU64::new(0));
                let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    let call = commands::remote(exercise, acts, opening)?;
                    let named = opening.session.expect("the open's session");
                    session.store(named, Ordering::Release);
                    *swapped.lock().unwrap() = Some(Swapped::of(dir));
                    Ok(call)
                };
                let readings = AtomicU64::new(0);
                let now = || {
                    let reading = readings.fetch_add(1, Ordering::AcqRel) + 1;
                    if let Some(instant) = instant.filter(|_| reading == 2) {
                        let swapped = swapped.lock().unwrap();
                        let held: &Swapped = swapped.as_ref().expect("the fill connected");
                        let mut record = held_record(instant.word(), (1, 0), &[]);
                        record.session = session.load(Ordering::Acquire);
                        let name = record_name("instant", 1);
                        state::publish(&held.aside, &name, line(&record).as_bytes()).unwrap();
                    }
                    Some(reading * 100_000)
                };
                let mut out = Vec::new();
                // The fill with no instant settles on the command's clock, the other waits on the shared one.
                let timing: Timing<'_> = (&mut &now, &mut |pace| std::thread::sleep(pace));
                let turn = (&now as Shared<'_>, || true);
                let exit = filling_behind(exercise, &given, connect, timing, &mut out, turn);
                let swapped = swapped.into_inner().unwrap().expect("the fill connected");
                let planted = swapped.planted();
                drop(swapped);
                kill.store(true, Ordering::Release);
                (exit, String::from_utf8(out).unwrap(), planted)
            });
        assert_eq!((first.open, parks), (Opened::Cold, 0), "{first:?}");
        assert_eq!(
            planted,
            Vec::<String>::new(),
            "{instant:?}: the directory that took the state path's name behind the hold stays unwritten"
        );
        assert_eq!(
            cycle.ledger().lines.len() as u64,
            sent,
            "{instant:?}: the row of each act stands in the held directory's ledger"
        );
        let record = cycle.record(1).expect("the record of the held directory");
        let Some(instant) = instant else {
            assert_eq!(
                (exit, out.as_str()),
                (0, ""),
                "the fill settles on the record that answers its ask in the held directory"
            );
            let asked = state::read(dir, &record_name("ask", 1)).unwrap();
            assert!(asked.is_some(), "the ask stands in the held directory");
            assert_eq!((record.acked, record.owed), (sent, sent), "{record:?}");
            continue;
        };
        let lines: Vec<&str> = out.lines().filter(|line| !line.is_empty()).collect();
        assert_eq!(exit, 0, "{out}");
        assert_eq!(
            lines,
            [
                format!("HELD {}", line(&record).trim_end()),
                format!("INSTANT {}", instant.word())
            ],
            "the record of the held directory is relayed"
        );
    }
}

#[test]
fn a_fill_with_no_instant_refuses_an_answer_to_its_ask_under_another_session_and_names_the_session()
{
    for foreign in [false, true] {
        let cycle = Cycle::new();
        let (dir, name) = (cycle.dir(), record_name("instant", 1));
        let mut record = held_record(super::instants::ASKED, (0, 0), &[]);
        (record.ask, record.session) = (Some(1), SESSION + u64::from(foreign));
        // The clock is read alone and time passes in the one pause, which publishes the answer: a fill that
        // took no answer on its next read would pause again, and the case ends there.
        let now = Cell::new(0_u64);
        let mut clock = || Some(now.get());
        let mut pauses = 0;
        let mut pause = |wait: Duration| {
            assert_eq!(pauses, 0, "one pause between the two reads: {wait:?}");
            pauses += 1;
            state::publish(dir, &name, line(&record).as_bytes()).unwrap();
            now.set(now.get() + wait.as_micros() as u64);
        };
        let at = (dir, cycle.base(), 1);
        let settled = settled(at, (4, SESSION), (&mut clock, &mut pause));
        if !foreign {
            assert_eq!(
                settled,
                Ok(()),
                "an answer under the open's session that counts each act as owed"
            );
            continue;
        }
        let refused = settled.unwrap_err();
        let (answered, opened) = (
            format!("answers ask 1 under session {}", SESSION + 1),
            format!("names session {SESSION}"),
        );
        assert!(
            refused.contains(&answered) && refused.contains(&opened),
            "the refusal names the record's session and the open's: {refused}"
        );
    }
}

#[test]
fn a_fill_at_a_held_instant_relays_no_record_of_another_session_and_exits_1_on_an_answer_to_ask_0()
{
    let instant = Instant::PayloadWrite;
    for unpaired in [false, true] {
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
        let (first, (exit, out), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &unheld), |kill| {
                assert_eq!(super::commands::armed(exercise, &held), 0);
                let readings = AtomicU64::new(0);
                let now = || {
                    let reading = readings.fetch_add(1, Ordering::AcqRel) + 1;
                    if reading == 1 {
                        let mut record = match unpaired {
                            true => held_record(super::instants::ASKED, (0, 0), &[]),
                            false => held_record(instant.word(), (1, 0), &[]),
                        };
                        record.session = connected(exercise) + u64::from(!unpaired);
                        record.ask = unpaired.then_some(0);
                        let name = record_name("instant", 1);
                        state::publish(dir, &name, line(&record).as_bytes()).unwrap();
                    }
                    Some(reading * 1_000_000)
                };
                let mut out = Vec::new();
                let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
                let turn = (&now as Shared<'_>, || true);
                let exit =
                    filling_behind(exercise, &held, commands::remote, timing, &mut out, turn);
                kill.store(true, Ordering::Release);
                (exit, String::from_utf8(out).unwrap())
            });
        assert_eq!((first.open, parks), (Opened::Cold, 0), "{first:?}");
        let read = Record::read(dir, cycle.base(), 1);
        match unpaired {
            true => assert!(
                read.is_err(),
                "a record that states an answer to ask 0 is refused: {read:?}"
            ),
            false => assert_eq!(
                read.unwrap().map(|record| record.instant),
                Some(instant.word().to_owned()),
                "the record of another session names the instant's word"
            ),
        }
        assert_eq!(
            (exit, out.as_str()),
            (1, ""),
            "unpaired {unpaired}: no HELD and no INSTANT line for a record of another session or of ask 0"
        );
    }
}

#[test]
fn a_fill_refused_ahead_of_its_first_request_relays_no_record_and_an_admitted_fill_relays_the_same_record()
 {
    let instant = Instant::PayloadWrite;
    // `unread` puts a text that the record's reader refuses where the record stands in the other arms.
    for (refused, unread) in [(true, false), (true, true), (false, false)] {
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
        let (first, (exit, made, out), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &unheld), |kill| {
                assert_eq!(super::commands::armed(exercise, &held), 0);
                let session = connected(exercise);
                let mut record = held_record(instant.word(), (1, 0), &[]);
                record.session = session;
                let name = record_name("instant", 1);
                let text = if unread {
                    "none\n".into()
                } else {
                    line(&record)
                };
                state::publish(dir, &name, text.as_bytes()).unwrap();
                if refused {
                    let mut book = Book::create(dir, &exercise.header()).unwrap();
                    book.append(Op::Fill, 0, 1, session).unwrap();
                }
                let (made, mut out) = (Cell::new(false), Vec::new());
                let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    made.set(true);
                    commands::remote(exercise, acts, opening)
                };
                let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
                let exit = filling(exercise, own_euid(), &held, connect, timing, &mut out);
                kill.store(true, Ordering::Release);
                (exit, made.get(), String::from_utf8(out).unwrap())
            });
        assert_eq!((first.open, parks), (Opened::Cold, 0), "{first:?}");
        if unread {
            let read = Record::read(dir, cycle.base(), 1);
            assert!(
                read.is_err(),
                "premise: the reader refuses the text that stood ahead of the fill: {read:?}"
            );
            assert_eq!(
                (exit, made, out.as_str()),
                (2, false, ""),
                "a fill refused ahead of its connection reads nothing that stands for its start: it exits as the \
                 standing fill, with no error of a record"
            );
            continue;
        }
        let record = cycle
            .record(1)
            .expect("the record that stood ahead of the fill");
        assert_eq!(record.instant, instant.word(), "{record:?}");
        if refused {
            assert_eq!(
                cycle.ledger().lines.len(),
                1,
                "the refused fill appends no row"
            );
            assert_eq!(
                (exit, made, out.as_str()),
                (2, false, ""),
                "a fill refused for a ledger that holds a row makes no connection and prints no HELD and no \
                 INSTANT line for the record of its own start, word and session"
            );
            continue;
        }
        let lines: Vec<&str> = out.lines().filter(|line| !line.is_empty()).collect();
        assert_eq!((exit, made), (0, true), "{out}");
        assert_eq!(
            lines,
            [
                format!("HELD {}", line(&record).trim_end()),
                format!("INSTANT {}", instant.word())
            ],
            "a fill that sends its pattern relays the same record"
        );
    }
}

/// A connection to no owner: it counts each request and acknowledges it under the stated session.
struct Counting<'c>(&'c Cell<u64>, u64);

impl Call for Counting<'_> {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        self.0.set(self.0.get() + 1);
        Ok(Reply {
            session: self.1,
            replied: Replied::Acked,
        })
    }
}

/// The fill reads the armed record of the cycle's last start, and the standing fill behind it reads the last open
/// on its own. A start that opens between the two is another start than the one the fill was armed for. The fill
/// reads the last start's ordinal ahead of the standing fill's dial and behind it, and the session of the open it
/// is handed ahead of it: a later start that stands at one of those reads is refused there, also where it opened
/// under the session of the start before it, and the fill sends no request. Neither read tells a start that
/// opens behind the second one.
/// The connection here answers for whichever opening the standing fill hands it, as the later start's owner would.
#[test]
fn a_fill_exits_1_with_no_request_where_a_later_start_opens_between_its_read_of_the_armed_record_and_its_connection()
 {
    use super::instants::LISTED;
    let instant = Instant::PayloadWrite;
    // Where start 2 opens, and how far its session lies above the session of start 1.
    let rows = [
        ("ahead of the dial, under another session", "earlier", 2),
        ("ahead of the dial, under the same session", "earlier", 0),
        ("during the dial, under the same session", "dial", 0),
        ("no later start", "", 0),
    ];
    for (row, at, above) in rows {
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
        let (first, filled, parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &unheld), |kill| {
                assert_eq!(super::commands::armed(exercise, &held), 0);
                let session = connected(exercise);
                let mut record = held_record(instant.word(), (1, 0), &[]);
                record.session = session;
                let name = record_name("instant", 1);
                state::publish(dir, &name, line(&record).as_bytes()).unwrap();
                // The fill's lookup of an earlier start stands behind its read of the armed record of start 1
                // and ahead of the standing fill's read of the last open. Start 2 opens in that lookup or in
                // the standing fill's dial, with no armed record.
                let (ran, planted) = (Rc::new(Cell::new(0)), Rc::new(RefCell::new(Vec::new())));
                let (counted, names, cycled) =
                    (Rc::clone(&ran), Rc::clone(&planted), exercise.clone());
                let plant: Rc<dyn Fn()> = Rc::new(move || {
                    *names.borrow_mut() = opening_from(&cycled, 1, (2, session + above), false);
                });
                let hooked = Rc::clone(&plant);
                let hook = move |reader: &str| {
                    counted.set(counted.get() + 1);
                    if at == "earlier" && reader == "earlier" {
                        hooked();
                    }
                };
                LISTED.with(|listed| *listed.borrow_mut() = Some(Box::new(hook)));
                let (made, sent, mut out) = (Cell::new(false), Cell::new(0), Vec::new());
                let counting = |_: &Exercise, _: &Acts, opening: &Opening| {
                    made.set(true);
                    if at == "dial" {
                        plant();
                    }
                    let session = opening.session.ok_or("the open record names no session")?;
                    Ok(Counting(&sent, session))
                };
                let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
                let exit = filling(exercise, own_euid(), &held, counting, timing, &mut out);
                LISTED.with(|listed| listed.borrow_mut().take());
                let (last, _) = last_open(exercise, WORKLOAD).unwrap();
                for name in planted.borrow().iter() {
                    std::fs::remove_file(dir.join(name)).unwrap();
                }
                let (_, stands) = commands::patterned(exercise, WORKLOAD).unwrap();
                let rows = Book::open(dir, &exercise.header()).unwrap();
                let rows = rows.map(|(ledger, _)| ledger.lines.len());
                kill.store(true, Ordering::Release);
                let out = String::from_utf8(out).unwrap();
                (
                    exit,
                    made.get(),
                    sent.get(),
                    out,
                    (ran.get(), last),
                    (stands, rows),
                )
            });
        assert_eq!((first.open, parks), (Opened::Cold, 0), "{row}: {first:?}");
        let (exit, made, sent, out, (ran, last), written) = filled;
        assert_eq!(ran, 1, "{row}: the fill looks an earlier start up once");
        let acts = cycle.acts.steps().count();
        if !at.is_empty() {
            assert_eq!(
                last, 2,
                "{row}: premise: start 2 was the cycle's last start when the fill returned"
            );
            assert_eq!(
                (exit, made, sent, out.as_str(), written),
                (1, at == "dial", 0, "", (false, None)),
                "{row}: a start that opened behind the read of the armed record of start 1 is another start: \
                 the fill asks for a connection only where that start opened in the dial, sends no request, \
                 prints no line and writes no pattern record and no ledger"
            );
            continue;
        }
        assert_eq!(
            (exit, made, sent, last, written),
            (0, true, acts as u64, 1, (true, Some(acts))),
            "behind no later start the same fill sends its pattern under the session of start 1 and relays \
             the record of its instant: {out}"
        );
    }
}

#[test]
fn a_stream_sends_no_refill_behind_a_ledger_that_is_not_the_whole_pattern_under_the_connected_session()
 {
    let given = Given {
        instant: Some(Instant::Streaming),
        rounds: 2,
        pace_ms: 0,
        ..Given::default()
    };
    for row in ["whole", "a row less", "a row more", "another session"] {
        let cycle = Cycle::new();
        let (exercise, acts, dir) = (&cycle.exercise, &cycle.acts, cycle.dir());
        let steps: Vec<_> = acts.steps().collect();
        let kept = steps.len() - usize::from(row == "a row less");
        let mut book = Book::create(dir, &exercise.header()).unwrap();
        for (at, act) in steps[..kept].iter().enumerate() {
            let later = row == "another session" && at + 1 == steps.len();
            let session = SESSION + (u64::from(later) << 32);
            book.append(act.op, act.key, act.version, session).unwrap();
        }
        drop(book);
        if row == "a row more" {
            let (ledger, mut book) = Book::open(dir, &exercise.header()).unwrap().unwrap();
            let (key, version) = filled(&ledger)[0];
            book.append(Op::Fill, key, version, SESSION).unwrap();
        }
        let before = cycle.ledger().lines.len() as u64;
        let sent = Cell::new(0);
        let noted = Noted::connected(Counting(&sent, SESSION), acts.clone(), SESSION);
        let streamed = streamed(exercise, &given, &noted, &mut |_| {});
        let rows = cycle.ledger().lines.len() as u64 - before;
        if row == "whole" {
            let stream = 2 * refilled(acts);
            assert_eq!(streamed, Ok(()), "the pattern's acts under the session");
            assert_eq!(
                (sent.get(), rows),
                (stream, stream),
                "each round refills each filled key once and leaves its row"
            );
            continue;
        }
        let refused = streamed.expect_err("a ledger that is not the whole pattern ends the stream");
        assert!(
            refused.contains("each once in order under session"),
            "{row}: {refused}"
        );
        assert_eq!(
            (sent.get(), rows),
            (0, 0),
            "{row}: the stream sends no refill and appends no row"
        );
    }
}

#[test]
fn a_stream_over_a_ledger_whose_every_key_ends_on_an_invalidation_returns_with_no_request_whatever_its_rounds()
 {
    // A walk over `u64::MAX` rounds that refills no key would not end inside the child's 120 seconds.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::crash_tests::a_stream_over_a_ledger_whose_every_key_ends_on_an_invalidation_returns_with_no_request_whatever_its_rounds",
        Duration::from_secs(120),
        || {
            let cycle = Cycle::new();
            let dir = cycle.dir();
            // The first of 1,024 seeds whose pattern fills each of its two keys once and then invalidates it:
            // one seed in nine does.
            let seeded = (0..1024).map(|seed| Exercise {
                seed,
                keys: 2,
                ..cycle.exercise.clone()
            });
            let invalidated = |exercise: &Exercise| {
                let (acts, _) = exercise.loaded().unwrap();
                ((0..acts.keys).all(|key| acts.fate(key) == Fate::Invalidated)).then_some(acts)
            };
            let (exercise, acts) = seeded
                .filter_map(|exercise| invalidated(&exercise).map(|acts| (exercise, acts)))
                .next()
                .expect("a seed whose two keys both end on an invalidation");
            let mut book = Book::create(dir, &exercise.header()).unwrap();
            for act in acts.steps() {
                book.append(act.op, act.key, act.version, SESSION).unwrap();
            }
            drop(book);
            let ledger = || {
                let held = Book::open(dir, &exercise.header()).unwrap();
                held.expect("the stream's ledger").0
            };
            let before = ledger();
            assert!(
                before.lines.len() == 4 && filled(&before).is_empty() && refilled(&acts) == 0,
                "premise: the ledger holds the pattern's four acts, and no key's last row is a fill"
            );
            let given = Given {
                instant: Some(Instant::Streaming),
                rounds: u64::MAX,
                pace_ms: 0,
                ..Given::default()
            };
            let (sent, paused) = (Cell::new(0), Cell::new(0));
            let noted = Noted::connected(Counting(&sent, SESSION), acts.clone(), SESSION);
            let mut pause = |_: Duration| paused.set(paused.get() + 1);
            let streamed = streamed(&exercise, &given, &noted, &mut pause);
            assert_eq!(
                (streamed, sent.get(), paused.get(), ledger().lines.len()),
                (Ok(()), 0, 0, 4),
                "a stream with no key to refill returns ahead of its rounds: it sends no request, sleeps no \
                 pace and appends no row"
            );
        },
    );
}

/// With `lost` set, `Losing` simulates a lost acknowledgment: it returns an error in place of the owner's
/// acknowledgment of the call that raises `sent` to 1.
struct Losing<'l, C> {
    call: C,
    sent: &'l Cell<u64>,
    lost: bool,
}

impl<C: Call> Call for Losing<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.sent.set(self.sent.get() + 1);
        let reply = self.call.call(request)?;
        match self.lost && self.sent.get() == 1 && reply.replied == Replied::Acked {
            true => Err("the channel ended".to_owned()),
            false => Ok(reply),
        }
    }
}

#[test]
fn a_fill_behind_a_standing_pattern_record_exits_2_with_no_request_and_one_behind_a_failed_connection_runs_whole()
 {
    use super::super::cell::ledger::LEDGER;
    let given = Given::default();
    for connected in [true, false] {
        let cycle = Cycle::new();
        let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (_, (first, second), _) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
                let sent = Cell::new(0);
                let losing = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    if !connected {
                        return Err("the owner's socket refused the connection".to_owned());
                    }
                    let call = commands::remote(exercise, acts, opening)?;
                    let (sent, lost) = (&sent, true);
                    Ok(Losing { call, sent, lost })
                };
                let mut out = Vec::new();
                let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
                let exit = filling(exercise, own_euid(), &given, losing, timing, &mut out);
                let number = super::instants::ask(dir, base, 1).unwrap();
                let answer = || {
                    let record = Record::read(dir, base, 1).unwrap();
                    record.filter(|record| record.ask == Some(number))
                };
                let begun = Reading::now();
                while answer().is_none() && begun.elapsed() < SPAN {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let acked = answer().map(|record| record.acked);
                let (_, stands) = commands::patterned(exercise, WORKLOAD).unwrap();
                let rows = || {
                    let held = Book::open(dir, &exercise.header()).unwrap();
                    held.map(|(ledger, _)| ledger.lines.len() as u64)
                };
                let bytes = || std::fs::read(dir.join(LEDGER)).ok();
                let first = (exit, sent.get(), acked, stands, rows());
                let before = bytes();
                let (made, sent) = (Cell::new(false), Cell::new(0));
                let counting = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    made.set(true);
                    let call = commands::remote(exercise, acts, opening)?;
                    let (sent, lost) = (&sent, false);
                    Ok(Losing { call, sent, lost })
                };
                // A standing pattern record must make `filling` exit 2 before sending a request, even when the
                // clock returns `None`.
                let (mut unread, mut host) = (|| None::<u64>, clock_us);
                let clock: &mut dyn FnMut() -> Option<u64> = match connected {
                    true => &mut unread,
                    false => &mut host,
                };
                let mut out = Vec::new();
                let timing: Timing<'_> = (clock, &mut |pace| std::thread::sleep(pace));
                let exit = filling(exercise, own_euid(), &given, counting, timing, &mut out);
                kill.store(true, Ordering::Release);
                let same = bytes() == before;
                let second = (exit, made.get(), sent.get(), out.is_empty(), rows(), same);
                (first, second)
            });
        let acts = cycle.acts.steps().count() as u64;
        if connected {
            assert_eq!(
                first,
                (1, 1, Some(1), true, Some(0)),
                "the owner counts the acknowledgment of the one act a fill sent before its call returned an \
                 error: the pattern record stands beside a ledger that holds its header alone"
            );
            assert_eq!(
                second,
                (2, false, 0, true, Some(0), true),
                "a fill behind the pattern record exits 2 ahead of its connection: it sends no request, \
                 prints no line and leaves the ledger's bytes as they were"
            );
            continue;
        }
        assert_eq!(
            first,
            (1, 0, Some(0), false, None),
            "a fill whose connection failed sent no act and left neither a pattern record nor a ledger"
        );
        assert_eq!(
            second,
            (0, true, acts, true, Some(acts), false),
            "the next fill of the start connects, sends the pattern whole and leaves a row for each act"
        );
    }
}

/// `tallied` runs `filling` with `instant` set to `None`. The tuple it returns holds the exit, whether `filling`
/// attempted to connect, its request count, and whether its output stayed empty.
fn tallied(exercise: &Exercise) -> (i32, bool, u64, bool) {
    let (made, sent) = (Cell::new(false), Cell::new(0));
    let counting = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        made.set(true);
        let call = commands::remote(exercise, acts, opening)?;
        let (sent, lost) = (&sent, false);
        Ok(Losing { call, sent, lost })
    };
    let given = Given::default();
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
    let exit = filling(exercise, own_euid(), &given, counting, timing, &mut out);
    (exit, made.get(), sent.get(), out.is_empty())
}

#[test]
fn a_fill_whose_append_of_a_row_fails_behind_the_acknowledgment_leaves_the_pattern_record_and_the_next_fill_exits_2_with_no_request()
 {
    use super::super::cell::ledger::{FAILED_SYNCS, LEDGER};
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, (first, second), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let rows = || {
            let held = Book::open(dir, &exercise.header()).unwrap();
            held.map(|(ledger, _)| ledger.lines.len())
        };
        let bytes = || std::fs::read(dir.join(LEDGER)).ok();
        // `FAILED_SYNCS` is thread-local and `tallied` runs `filling` on this thread. The fill reaches the failing
        // `Book::append` after the owner acknowledges the first act.
        FAILED_SYNCS.set(1);
        let filled = tallied(exercise);
        let unspent = FAILED_SYNCS.replace(0);
        let (_, stands) = commands::patterned(exercise, WORKLOAD).unwrap();
        let first = (filled, unspent, stands, rows());
        let before = bytes();
        let filled = tallied(exercise);
        let second = (filled, rows(), before.is_some() && bytes() == before);
        kill.store(true, Ordering::Release);
        (first, second)
    });
    assert_eq!(
        first,
        ((1, true, 1, true), 0, true, Some(0)),
        "a fill whose append of its first row fails behind the owner's acknowledgment of the one act it sent \
         exits 1: the pattern record stands beside a ledger that holds its header alone"
    );
    assert_eq!(
        second,
        ((2, false, 0, true), Some(0), true),
        "the next fill of the start exits 2 ahead of its connection: it sends no request, prints no line and \
         leaves the ledger's bytes as they were"
    );
}

#[test]
fn a_fill_on_a_later_start_of_a_cycle_whose_pattern_record_stands_exits_2_with_no_request_and_leaves_the_ledger()
 {
    use super::super::cell::ledger::LEDGER;
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (last, stands, filled, same) = behind_a_kill(&cycle, || {
        let (last, _) = last_open(exercise, WORKLOAD).unwrap();
        let (_, stands) = commands::patterned(exercise, WORKLOAD).unwrap();
        let bytes = || std::fs::read(dir.join(LEDGER)).unwrap();
        let before = bytes();
        let filled = tallied(exercise);
        (last, stands, filled, bytes() == before)
    });
    let acts = cycle.acts.steps().count();
    assert_eq!(
        (last, stands, cycle.ledger().lines.len()),
        (2, true, acts),
        "premise: start 2 is the cycle's last start, behind the fill of start 1, whose pattern record stands \
         beside a row for each act"
    );
    assert_eq!(
        (filled, same),
        ((2, false, 0, true), true),
        "a fill on a later start of the cycle exits 2 ahead of its connection: it sends no request, prints no \
         line and leaves the ledger's bytes as they were"
    );
}

/// A connection that passes each call through and keeps the error of the first call that returned one.
struct Failed<'f, C> {
    call: C,
    error: &'f std::sync::OnceLock<String>,
}

impl<C: Call> Call for Failed<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.call.call(request);
        if let Err(why) = &reply {
            let _ = self.error.set(why.clone());
        }
        reply
    }
}

/// A kill that lands on the flushed `INSTANT` line is the cut that the fill was sent to take, whether the fill's
/// watcher has ended or a case holds it in that flush until the killed act's error has reached the fill.
#[test]
fn a_fill_at_a_held_instant_exits_0_where_the_kill_of_its_act_in_flight_lands_on_the_flushed_instant_line_and_behind_its_watcher_s_end()
 {
    let instant = Instant::PayloadWrite;
    for ahead in [true, false] {
        let given = Given {
            instant: Some(instant),
            ..Given::default()
        };
        let cycle = Cycle::new();
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let error = std::sync::OnceLock::new();
        let (_, (exit, out, live, freed), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
                let (seen, returned) = (Arc::new(AtomicBool::new(false)), AtomicBool::new(false));
                let freed = AtomicBool::new(false);
                let held = || {
                    let pending = error.get().is_none();
                    kill.store(true, Ordering::Release);
                    let begun = Reading::now();
                    while !freed.load(Ordering::Acquire) && begun.elapsed() < SPAN {
                        let free = pending && error.get().is_some() && !ledger_locked(dir);
                        freed.store(free, Ordering::Release);
                        std::thread::sleep(Duration::from_millis(1));
                    }
                };
                let hook: &(dyn Fn() + Sync) = &held;
                let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    let call = commands::remote(exercise, acts, opening)?;
                    let error = &error;
                    Ok(Failed { call, error })
                };
                let mut out = Relayed {
                    ahead: ahead.then_some(hook),
                    ..Relayed::of(instant, &seen)
                };
                let (exit, live) = std::thread::scope(|threads| {
                    let fill = threads.spawn(|| {
                        let _returned = Raised(&returned);
                        let timing: Timing<'_> =
                            (&mut clock_us, &mut |pace| std::thread::sleep(pace));
                        filling(exercise, own_euid(), &given, connect, timing, &mut out)
                    });
                    let begun = Reading::now();
                    let waits =
                        || !(seen.load(Ordering::Acquire) || returned.load(Ordering::Acquire));
                    while waits() && begun.elapsed() < SPAN {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    let live = seen.load(Ordering::Acquire) && !returned.load(Ordering::Acquire);
                    kill.store(true, Ordering::Release);
                    (fill.join().unwrap(), live)
                });
                let out = String::from_utf8(out.text).unwrap();
                (exit, out, live, freed.load(Ordering::Acquire))
            });
        assert_eq!(parks, 1, "ahead {ahead}: the owner holds at the instant");
        let record = cycle.record(1).expect("the owner's record");
        let lines: Vec<&str> = out.lines().filter(|line| !line.is_empty()).collect();
        assert_eq!(
            lines,
            [
                format!("HELD {}", line(&record).trim_end()),
                format!("INSTANT {}", instant.word())
            ],
            "ahead {ahead}: the INSTANT line is flushed in each order"
        );
        assert_eq!(
            cycle.ledger().lines.len() as u64,
            record.acked,
            "ahead {ahead}: the call that ends is the pattern's act in flight at the hold, which has no row"
        );
        let unanswered =
            |why: &String| why == "the channel ended" || why.starts_with("the channel: ");
        assert!(
            error.get().is_some_and(unanswered),
            "ahead {ahead}: the act in flight ends with no reply: {error:?}"
        );
        match ahead {
            true => assert!(
                freed,
                "the fill's call was in flight at the flush of the INSTANT line; while that flush was held, \
                 the call returned its error and the standing fill freed the ledger behind it"
            ),
            false => assert!(
                live,
                "the kill lands while the fill waits behind the flushed INSTANT line"
            ),
        }
        assert_eq!(
            exit, 0,
            "ahead {ahead}: a call that the kill on the flushed INSTANT line ends with no reply"
        );
    }
}

#[test]
fn a_check_whose_rewrite_of_the_report_fails_behind_its_rename_exits_1_with_no_result_line_and_publishes_no_more_under_its_name()
 {
    use super::super::cell::binding::{RecordStep, SCRIPT, Script, Scripted};
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let name = record_name("check", 2);
    let failure = Scripted::Errno(libc::EIO);
    let ((exit, out), standing, reached, left) = behind_a_kill(&cycle, || {
        let standing = RefCell::new(None);
        let checked = check_behind(exercise, || {
            *standing.borrow_mut() = state::read(dir, &name).unwrap();
            // The judgment makes no directory sync ahead of its publication, so `EIO` targets the sync after the
            // report rename.
            SCRIPT.set(Some(Script {
                outcomes: vec![(RecordStep::DirectorySync, failure)],
                reached: Vec::new(),
                observe: Box::new(|_| {}),
            }));
        });
        let script = SCRIPT.take().expect("the script of the judgment's steps");
        let left = state::read(dir, &name).unwrap();
        (checked, standing.into_inner(), script.reached, left)
    });
    let failed = reached
        .iter()
        .position(|(_, outcome)| *outcome == Some(failure));
    let failed = failed.expect("the judgment reached the directory sync that fails");
    let steps = |range: std::ops::Range<usize>| -> Vec<RecordStep> {
        reached[range].iter().map(|(step, _)| *step).collect()
    };
    assert_eq!(
        steps(failed.saturating_sub(2)..failed + 1),
        [
            RecordStep::Rename,
            RecordStep::DirectoryOpen,
            RecordStep::DirectorySync
        ],
        "premise: the sync that fails is the one behind the rename of the rewritten report: {reached:?}"
    );
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "a check whose rewrite of the report fails behind its rename exits 1 and prints no RESULT"
    );
    let begun = steps(failed + 1..reached.len());
    assert!(
        !begun.contains(&RecordStep::Create),
        "no publication begins behind the one that failed: {begun:?}"
    );
    assert_eq!(
        standing, None,
        "premise: no report stands under the name between the two judgments, so the report that stands \
         behind the failed sync is the one this publication renamed there"
    );
    let left = left.expect("the report behind the failed rewrite");
    let rewritten: Value = serde_json::from_str(left.trim_end()).unwrap();
    assert_eq!(
        (&rewritten["interrupted"], &rewritten["interruptions"]),
        (&json!(1), &json!(1)),
        "the rename ran ahead of the sync that failed, so the rewritten report stands at the name with the \
         crash's members: {rewritten}"
    );
    assert_eq!(
        (
            result_of(&rewritten)["ok"].as_bool(),
            &rewritten["no_result"]
        ),
        (Some(true), &Value::Null),
        "the report that stands names a verdict that holds, which the check did not print: its bytes are \
         unconfirmed"
    );
    let own = commands::check_report(exercise, 2, &Value::Null, 0);
    let own: Value = serde_json::from_str(own.trim_end()).unwrap();
    for member in ["form", "run", "cycle", "ordinal", "arm", "missed_fills"] {
        assert_eq!(
            rewritten[member], own[member],
            "{member}: the rewritten report keeps the member of the standing report"
        );
    }
}

/// A connection that hands each call on until `ended` is raised and ends each later one with `error`: behind its
/// caller's hook, as a call whose request was written, or with `unsent` ahead of it.
struct Erring<'e, C> {
    call: C,
    ended: &'e AtomicBool,
    error: &'e str,
    unsent: bool,
}

impl<C: Call> Call for Erring<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        if self.ended.load(Ordering::Acquire) {
            return Err(self.error.to_owned());
        }
        self.call.call(request)
    }

    fn called(&mut self, request: Request, sent: &mut dyn FnMut()) -> Result<Reply, String> {
        if !(self.unsent && self.ended.load(Ordering::Acquire)) {
            sent();
        }
        self.call(request)
    }
}

#[test]
fn a_fill_behind_its_relayed_instant_exits_0_on_a_call_with_no_reply_and_1_on_another_error_of_a_call()
 {
    let errors = [
        ("the channel ended", 0),
        ("the channel: ConnectionReset", 0),
        ("the owner did not answer inside the limit", 0),
        ("the channel failed on an earlier operation", 1),
        ("the reply is of session 9", 1),
        ("the clock is unreadable", 1),
    ];
    for (error, expected) in errors {
        let exit = ended_in_its_stream(Ends::BehindTheRelay, error, false);
        assert_eq!(
            exit, expected,
            "{error}: a fill exits 0 on a call with no reply or at its limit, and 1 on another error"
        );
    }
}

/// `filling_behind` runs `filling` on the clock `now` with a watcher that takes its first turn once `turn` reads
/// true. The bound frees a fill that failed ahead of what `turn` waits for. It runs from the watcher's start, ahead
/// of the connection and the pattern, so it is longer than one wait's `SPAN`.
fn filling_behind<C: Call>(
    exercise: &Exercise,
    given: &Given,
    connect: impl FnOnce(&Exercise, &Acts, &Opening) -> Result<C, String>,
    timing: Timing<'_>,
    out: &mut (impl std::io::Write + Send),
    (now, turn): (Shared<'_>, impl Fn() -> bool + Send + 'static),
) -> i32 {
    filling_with(
        exercise,
        own_euid(),
        given,
        connect,
        timing,
        out,
        (now, |scope, watcher| {
            std::thread::Builder::new().spawn_scoped(scope, move || {
                let begun = Reading::now();
                while !turn() && begun.elapsed() < 3 * SPAN {
                    std::thread::sleep(Duration::from_millis(1));
                }
                watcher()
            })
        }),
    )
}

/// Where a call of the stream ends beside the relay of the fill's instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// Ahead of the watcher's first turn, with the owner's answer to the fill's ask standing.
    AheadOfTheTake,
    /// While the watcher is held in its first write, ahead of the first byte of the `HELD` line.
    InTheFirstWrite,
    /// While the watcher is held in its flush of the `INSTANT` line.
    InTheFlush,
    /// Behind the watcher's end.
    BehindTheRelay,
}

/// `ended_in_its_stream` runs a streaming fill whose fourth refill ends with `error`, at the place that `ends`
/// names, and with `unsent` ahead of the request's write. It returns the fill's exit. It holds the output to the
/// owner's answer and the word on the two lines, or to no byte where the call ends ahead of the watcher's take.
fn ended_in_its_stream(ends: Ends, error: &str, unsent: bool) -> i32 {
    let given = Given {
        instant: Some(Instant::Streaming),
        rounds: 2,
        pace_ms: 1,
        ..Given::default()
    };
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let sent = cycle.acts.steps().count() as u64;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let acked = AtomicU64::new(0);
    let (_, (exit, out, freed), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
            let seen = Arc::new(AtomicBool::new(false));
            let (ended, reached) = (Arc::new(AtomicBool::new(false)), AtomicBool::new(false));
            // The stream's error leaves the ledger free behind the fill's read of the call's error.
            let (over, freed) = (Arc::clone(&ended), Arc::new(AtomicBool::new(false)));
            let (path, noted) = (dir.to_owned(), Arc::clone(&freed));
            let free = move || {
                let free = over.load(Ordering::Acquire) && !ledger_locked(&path);
                noted.fetch_or(free, Ordering::AcqRel);
                free
            };
            // The rest of the pattern and three refills can stand ahead of the call that frees the ledger, so the
            // bound is longer than one wait's `SPAN`.
            let held = || {
                reached.store(true, Ordering::Release);
                let begun = Reading::now();
                while !free() && begun.elapsed() < 3 * SPAN {
                    std::thread::sleep(Duration::from_millis(1));
                }
            };
            let hook: &(dyn Fn() + Sync) = &held;
            let answered = || match ends {
                Ends::AheadOfTheTake => {
                    let record = Record::read(dir, &exercise.base, 1).unwrap();
                    record.is_some_and(|record| record.ask == Some(1))
                }
                Ends::InTheFirstWrite | Ends::InTheFlush => reached.load(Ordering::Acquire),
                Ends::BehindTheRelay => seen.load(Ordering::Acquire),
            };
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = Cutting {
                    call: commands::remote(exercise, acts, opening)?,
                    left: sent + 3,
                    kill: &ended,
                    acked: &acked,
                    answered: &answered,
                };
                Ok(Erring {
                    call,
                    ended: &ended,
                    error,
                    unsent,
                })
            };
            let mut out = Relayed {
                first: (ends == Ends::InTheFirstWrite).then_some(hook),
                ahead: (ends == Ends::InTheFlush).then_some(hook),
                ..Relayed::of(Instant::Streaming, &seen)
            };
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            let exit = match ends {
                Ends::AheadOfTheTake => {
                    let turn = (&clock_us as Shared<'_>, free.clone());
                    filling_behind(exercise, &given, connect, timing, &mut out, turn)
                }
                _ => filling(exercise, own_euid(), &given, connect, timing, &mut out),
            };
            kill.store(true, Ordering::Release);
            let out = String::from_utf8(out.text).unwrap();
            (exit, out, freed.load(Ordering::Acquire))
        });
    assert_eq!(
        (
            cycle.ledger().lines.len() as u64,
            acked.load(Ordering::Acquire)
        ),
        (sent + 3, sent + 3),
        "{ends:?}: the call that ends with the error is the stream's fourth refill"
    );
    assert_eq!(
        freed,
        ends != Ends::BehindTheRelay,
        "{ends:?}: the stream freed the ledger behind its failed call while the watcher was held"
    );
    let answer = cycle.record(1).expect("the answer to the fill's ask");
    let lines = match ends {
        Ends::AheadOfTheTake => String::new(),
        _ => format!("\nHELD {}\n\nINSTANT streaming\n", line(&answer).trim_end()),
    };
    assert_eq!(
        out, lines,
        "{ends:?}, {error}, unsent {unsent}: exit {exit}"
    );
    exit
}

/// A call that ends with no reply is the cut only where its error finds the fill's word taken. One whose error
/// closes the word ahead of the watcher's take exits 1, and the watcher that sees the owner's answer afterwards
/// prints no line, whatever that error says. The take stands ahead of the first byte of the `HELD` line.
#[test]
fn a_fill_exits_1_with_no_line_on_a_call_with_no_reply_ahead_of_its_watcher_s_take_and_0_on_one_behind_it()
 {
    for (ends, error, expected) in [
        (Ends::AheadOfTheTake, "the channel ended", 1),
        (Ends::AheadOfTheTake, "the reply is of session 9", 1),
        (Ends::InTheFirstWrite, "the channel ended", 0),
        (Ends::InTheFlush, "the channel ended", 0),
    ] {
        let exit = ended_in_its_stream(ends, error, false);
        assert_eq!(
            exit, expected,
            "{ends:?}, {error}: exit 0 behind both lines, or exit 1 and no line"
        );
    }
}

/// A refill that ends with no reply and whose request was not written lost no reply: behind the relayed instant the
/// fill states that cut in one line and exits 0, and where its error closes the word ahead of the watcher's take
/// it exits 1 with no line. A refill whose request was written states no such line, also where it ends with the same
/// error, and neither does an unsent one that ends with another error, which exits 1 behind the relayed instant.
#[test]
fn a_refill_that_ends_unsent_with_no_reply_is_a_stated_cut_behind_the_relayed_instant_and_exits_1_ahead_of_it()
 {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::crash_tests::a_refill_that_ends_unsent_with_no_reply_is_a_stated_cut_behind_the_relayed_instant_and_exits_1_ahead_of_it",
        Duration::from_secs(120),
        || {
            for (ends, error, unsent, expected, stated) in [
                (Ends::BehindTheRelay, "the channel: BrokenPipe", true, 0, 1),
                (Ends::BehindTheRelay, "the channel ended", true, 0, 1),
                (Ends::BehindTheRelay, "the channel ended", false, 0, 0),
                (Ends::BehindTheRelay, "the clock is unreadable", true, 1, 0),
                (Ends::AheadOfTheTake, "the channel ended", true, 1, 0),
            ] {
                let (ran, told) = heard(|| ended_in_its_stream(ends, error, unsent));
                let exit =
                    ran.unwrap_or_else(|| panic!("{ends:?}, {error}, unsent {unsent}: {told}"));
                let cuts = told.lines().filter(|line| line.contains("lost no reply"));
                assert_eq!(
                    (exit, cuts.count()),
                    (expected, stated),
                    "{ends:?}, {error}, unsent {unsent}: {told}"
                );
                assert!(told.contains(error), "{ends:?}, unsent {unsent}: {told}");
            }
        },
    );
}

/// Where a whole fill's watcher first sees the record, beside the limit of the fill's wait for its relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sees {
    /// A microsecond inside the limit.
    Inside,
    /// At the limit, with the fill's own thread held ahead of its close of the word.
    AtTheLimit,
    /// At the limit, with the fill held between its reading of the wait's start and the limit that it sets on it.
    InTheArming,
    /// In a wait whose start gave no reading, so it has passed, with the fill held as for `AtTheLimit`.
    BehindAnUnreadStart,
    /// As `Inside`, for a hold that counts one acknowledged act fewer than half of the exercise's keys.
    BelowHalf,
}

/// A fill relays no record that its watcher first sees at the limit of the wait for its relay, also where the fill's
/// own thread has yet to close the word or to set that limit, and none in a wait whose start gave no reading. It
/// relays one that the watcher first sees inside the limit, and refuses there a hold below half of the keys: the fill
/// hands its watcher the count of keys that this bound is read from. The limit counts from the start of the wait: the
/// clock steps by the limit's length behind the last acknowledgment, so a limit that counted from an earlier place has
/// passed when the wait begins. The fill and its watcher read one clock, which the case alone steps, for a held
/// instant's record and for the answer to a streaming fill's ask alike. The fill's first reading starts its wait
/// and its second one is the wait's first look at the limit. In one of the two the clock comes to where `Sees`
/// says, the watcher gets its first turn, and the reading returns behind that watcher's end. A watcher that waits
/// for the limit to be set does not end there, and the reading returns after a pause. Behind a watcher that did not
/// end the clock stands at the limit, so the fill's wait ends and the case reads what the fill did.
#[test]
fn a_fill_relays_a_record_that_its_watcher_first_sees_inside_the_limit_of_its_wait_and_none_first_seen_behind_it()
 {
    for instant in [Instant::PayloadWrite, Instant::Streaming] {
        for sees in [
            Sees::Inside,
            Sees::AtTheLimit,
            Sees::InTheArming,
            Sees::BehindAnUnreadStart,
        ] {
            seen_in_the_wait(instant, sees);
        }
    }
    seen_in_the_wait(Instant::PayloadWrite, Sees::BelowHalf);
}

fn seen_in_the_wait(instant: Instant, sees: Sees) {
    let held = Given {
        instant: Some(instant),
        ..Given::default()
    };
    let streaming = Given {
        rounds: 1,
        pace_ms: 1,
        ..held
    };
    // An owner that is given no instant holds nowhere, and the case states the hold's record itself.
    let (given, owned) = match instant.held() {
        true => (held, Given::default()),
        false => (streaming, streaming),
    };
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let limit = exercise.base.limit_s * 1_000_000;
    let refills = if instant.held() {
        0
    } else {
        refilled(&cycle.acts)
    };
    let sent = cycle.acts.steps().count() as u64 + refills;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (exit, out, within), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &owned), |kill| {
            if instant.held() {
                assert_eq!(super::commands::armed(exercise, &given), 0);
                let mut record = held_record(instant.word(), (1, 0), &[]);
                record.session = connected(exercise);
                if sees == Sees::BelowHalf {
                    (record.acked, record.owed) = (KEYS / 2 - 1, KEYS / 2 - 1);
                }
                let name = record_name("instant", 1);
                state::publish(dir, &name, line(&record).as_bytes()).unwrap();
            }
            let stands = || {
                let record = Record::read(dir, &exercise.base, 1).unwrap();
                record.is_some_and(|record| instant.held() || record.ask == Some(1))
            };
            let until = |reads: &dyn Fn() -> bool, bound: Duration| {
                let begun = Reading::now();
                while !reads() && begun.elapsed() < bound {
                    std::thread::sleep(Duration::from_millis(1));
                }
                reads()
            };
            let (gate, ended) = (Arc::new(AtomicBool::new(false)), Arc::default());
            let (open, over) = (Arc::clone(&gate), Arc::clone(&ended));
            let turn = move || {
                at_end(&over);
                open.load(Ordering::Acquire)
            };
            let (time, readings) = (AtomicU64::new(0), AtomicU64::new(0));
            let (fill, within) = (std::thread::current().id(), AtomicBool::new(false));
            let (place, bound) = match sees {
                Sees::InTheArming => (1, Duration::from_millis(300)),
                _ => (2, SPAN),
            };
            let now = || {
                let at = time.load(Ordering::Acquire);
                if std::thread::current().id() != fill {
                    return Some(at);
                }
                let reading = readings.fetch_add(1, Ordering::AcqRel) + 1;
                if reading == place {
                    assert!(until(&stands, SPAN), "{instant:?}: the record stands");
                    let inside = u64::from(sees != Sees::AtTheLimit && sees != Sees::InTheArming);
                    time.store(at + limit - inside, Ordering::Release);
                    gate.store(true, Ordering::Release);
                    let ends = until(&|| ended.load(Ordering::Acquire), bound);
                    if !ends {
                        time.store(at + limit, Ordering::Release);
                    }
                    within.store(ends, Ordering::Release);
                }
                (sees != Sees::BehindAnUnreadStart || reading > 1).then_some(at)
            };
            let (acked, last) = (AtomicU64::new(0), AtomicBool::new(false));
            let steps = || {
                time.fetch_add(limit, Ordering::AcqRel);
                true
            };
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                Ok(Cutting {
                    call: commands::remote(exercise, acts, opening)?,
                    left: sent,
                    kill: &last,
                    acked: &acked,
                    answered: &steps,
                })
            };
            let mut out = Vec::new();
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            let exit = filling_behind(exercise, &given, connect, timing, &mut out, (&now, turn));
            assert!(last.into_inner(), "the clock stepped behind the last act");
            kill.store(true, Ordering::Release);
            let out = String::from_utf8(out).unwrap();
            (exit, out, within.into_inner())
        });
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_eq!(
        (cycle.ledger().lines.len() as u64, within),
        (sent, sees != Sees::InTheArming),
        "{instant:?}, {sees:?}: the fill sent every act, and its watcher ended inside the reading that let it to \
         its first turn, or waited there for the limit: {out}"
    );
    let record = cycle.record(1).expect("the record that stood");
    let lines = format!(
        "\nHELD {}\n\nINSTANT {}\n",
        line(&record).trim_end(),
        instant.word()
    );
    let expected = match sees {
        Sees::Inside => (0, lines),
        _ => (1, String::new()),
    };
    assert_eq!(
        (exit, out),
        expected,
        "{instant:?}, {sees:?}: a record that fits the fill, first seen in its wait for the relay"
    );
}

/// `stopped` runs `body` with an error stream that takes no byte until `over` reads true, and returns what `body`
/// returned with what it wrote there. A write of the error stream blocks meanwhile, so its caller is a child that
/// writes the cell's lines to its own descriptors. The bound frees a body that never raises `over`.
fn stopped<T>(over: &AtomicBool, body: impl FnOnce() -> T) -> (T, String) {
    use std::io::{Read, Write};
    use std::os::{fd::AsFd, unix::net::UnixStream};
    let (mut drain, mut full) = UnixStream::pair().unwrap();
    full.set_nonblocking(true).unwrap();
    while full.write(&[b'\n'; 4096]).is_ok() {}
    full.set_nonblocking(false).unwrap();
    std::thread::scope(|threads| {
        let drained = threads.spawn(move || {
            let begun = Reading::now();
            while !over.load(Ordering::Acquire) && begun.elapsed() < 3 * SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            let mut told = String::new();
            drain.read_to_string(&mut told).unwrap();
            told
        });
        let ran = crate::exact_child::on_standard_error(full.as_fd(), body);
        drop(full);
        let told = drained.join().unwrap();
        let ran = ran.unwrap_or_else(|_| panic!("the body panicked: {told}"));
        (ran, told)
    })
}

/// A fill ends also at an act that failed though its call returned a reply, and it prints no line for a record that
/// its watcher first sees behind the report of that failure. The owner's record stands from the start. The first act
/// is answered with a refusal, or acknowledged with no row that the ledger could take. The error stream takes no
/// byte until the watcher has ended. The watcher gets its first turn once the fill let its ledger go behind that
/// answer and the fill's thread sleeps, which it does next in the write of that failure's line: a fill that told the
/// failure ahead of its close of the word stands in that write with the word open.
#[test]
fn a_fill_that_ended_at_a_failed_act_prints_no_line_for_a_record_its_watcher_first_sees_behind_that_end()
 {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::crash_tests::a_fill_that_ended_at_a_failed_act_prints_no_line_for_a_record_its_watcher_first_sees_behind_that_end",
        Duration::from_secs(120),
        || {
            for refused in [true, false] {
                ended_at_a_failed_act(refused);
            }
        },
    );
}

fn ended_at_a_failed_act(refused: bool) {
    use super::super::cell::ledger::FAILED_SYNCS;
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
    let (first, (exit, out, call, turned, told), parks) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &unheld), |kill| {
            assert_eq!(super::commands::armed(exercise, &held), 0);
            let mut record = held_record(instant.word(), (1, 0), &[]);
            record.session = connected(exercise);
            let name = record_name("instant", 1);
            state::publish(dir, &name, line(&record).as_bytes()).unwrap();
            let (begun, turned) = (Arc::new(AtomicBool::new(false)), Arc::default());
            let over = Arc::new(AtomicBool::new(false));
            let ends = Arc::clone(&over);
            let task = std::fs::read_link("/proc/thread-self").unwrap();
            let stat = Path::new("/proc").join(task).join("stat");
            let (sent, noted, path) = (Arc::clone(&begun), Arc::clone(&turned), dir.to_owned());
            let turn = move || {
                at_end(&ends);
                let sleeps = || {
                    let stat = std::fs::read_to_string(&stat).unwrap();
                    (stat.rsplit_once(") ")).is_some_and(|(_, state)| state.starts_with('S'))
                };
                let ended = sent.load(Ordering::Acquire) && !ledger_locked(&path) && sleeps();
                AtomicBool::fetch_or(&noted, ended, Ordering::AcqRel);
                ended
            };
            let first = std::cell::OnceCell::new();
            let begins = || begun.store(true, Ordering::Release);
            let (ahead, first): (&dyn Fn(), _) = (&begins, &first);
            let mut out = Vec::new();
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            let (exit, told) = stopped(&over, || match refused {
                true => {
                    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                        let call = commands::remote(exercise, acts, opening)?;
                        let call = Unacked { call, refused };
                        Ok(Noting { call, ahead, first })
                    };
                    let turn = (&clock_us as Shared<'_>, turn);
                    filling_behind(exercise, &held, connect, timing, &mut out, turn)
                }
                false => {
                    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                        let call = commands::remote(exercise, acts, opening)?;
                        Ok(Noting { call, ahead, first })
                    };
                    // The fill reaches the failing sync in its append behind the owner's acknowledgment.
                    FAILED_SYNCS.set(1);
                    let turn = (&clock_us as Shared<'_>, turn);
                    filling_behind(exercise, &held, connect, timing, &mut out, turn)
                }
            });
            let unspent = FAILED_SYNCS.replace(0);
            assert_eq!(unspent, 0, "refused {refused}: the append's sync failed");
            kill.store(true, Ordering::Release);
            let (out, call) = (String::from_utf8(out).unwrap(), first.get().cloned());
            (exit, out, call, turned.load(Ordering::Acquire), told)
        });
    assert_eq!((first.open, parks), (Opened::Cold, 0), "{first:?}");
    let told = told.trim_start();
    assert_eq!(
        (cycle.ledger().lines.len(), call, turned),
        (0, Some((true, None)), true),
        "refused {refused}: the first act's call returned a reply, the act has no row, and the watcher's \
         first turn came while the fill told its failure: {told}"
    );
    assert_eq!(
        (exit, out.as_str(), told.lines().count()),
        (1, "", 1),
        "refused {refused}: a record of the fill's own start, instant and session, first seen behind the \
         failed act: {told}"
    );
}

/// A call that ends with no acknowledgment under the session closes the fill's word where the relay reads that end,
/// and not only at the fill's end behind it: for an error, whatever it says and whether or not that call wrote its
/// request, and for a refusal and an acknowledgment under another session. The stream runs here with no fill around
/// it, so no end of a fill closes the word.
#[test]
fn a_call_that_ends_with_no_acknowledgment_closes_the_fill_s_word_ahead_of_the_fill_s_end() {
    let given = Given {
        instant: Some(Instant::Streaming),
        rounds: 1,
        pace_ms: 0,
        ..Given::default()
    };
    // No row appends one, so the pattern's ledger serves each of them.
    let cycle = Cycle::new();
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let mut book = Book::create(cycle.dir(), &exercise.header()).unwrap();
    for act in acts.steps() {
        book.append(act.op, act.key, act.version, SESSION).unwrap();
    }
    drop(book);
    for (erred, refused) in [
        (Some(("the channel ended", false)), false),
        (Some(("the reply is of session 9", false)), false),
        (Some(("the channel ended", true)), false),
        (Some(("the clock is unreadable", true)), false),
        (None, true),
        (None, false),
    ] {
        let (sent, ended) = (Cell::new(0), AtomicBool::new(erred.is_some()));
        let (error, unsent) = erred.unwrap_or_default();
        let call = Counting(&sent, SESSION);
        let call = Erring {
            call: Unacked { call, refused },
            ended: &ended,
            error,
            unsent,
        };
        let noted = Noted::connected(call, acts.clone(), SESSION);
        let streamed = streamed(exercise, &given, &noted, &mut |_| {});
        let why = streamed.expect_err("the first refill ends the stream");
        assert!(
            erred.is_none_or(|(error, _)| why == error),
            "{erred:?}: {why}"
        );
        assert!(
            matches!(noted.word.get(), Some(Word::Closed)),
            "{erred:?}, refused {refused}: the word behind the call: {why}"
        );
    }
}

/// `last_turn` gives the watcher of start 1 under `SESSION` one turn that is its last, with a whole request written
/// and ask 1 published. It returns what the watcher returned, what it wrote and whether it left `word` open.
fn last_turn(
    cycle: &Cycle,
    instant: Instant,
    word: &std::sync::OnceLock<Word>,
    (limit, now): (Option<u64>, Shared<'_>),
) -> (Result<bool, String>, String, bool) {
    let (asked, raised) = (AtomicU64::new(1), AtomicBool::new(true));
    let mut out = Vec::new();
    let relayed = watched(
        (cycle.dir(), cycle.base(), 1),
        (instant, Some(SESSION), cycle.exercise.keys),
        (&asked, &raised),
        (&raised, word),
        (&Mutex::new(limit), now),
        &mut out,
    );
    let open = word.get().is_none();
    (relayed, String::from_utf8(out).unwrap(), open)
}

/// The record that fits a fill at `instant` under `SESSION`: a held instant's record names its word, and the record
/// beside `streaming` answers ask 1.
fn fitting(instant: Instant, ranges: &[[u64; 2]]) -> Record {
    match instant.held() {
        true => held_record(instant.word(), (1, 0), ranges),
        false => {
            let mut record = held_record(super::instants::ASKED, (0, 0), ranges);
            record.ask = Some(1);
            record
        }
    }
}

/// The watcher takes the fill's word where it is about to write its lines and not before: a turn that finds no
/// record leaves the word open, so an error of a call can still close it ahead of a record that comes later.
#[test]
fn a_watcher_that_finds_no_record_leaves_the_fill_s_word_open_and_one_that_relays_a_record_takes_it()
 {
    let cycle = Cycle::new();
    let (instant, word) = (Instant::PayloadWrite, std::sync::OnceLock::new());
    let turn = || last_turn(&cycle, instant, &word, (None, &clock_us));
    assert_eq!(turn(), (Ok(false), String::new(), true), "no record stands");
    let (name, record) = (record_name("instant", 1), fitting(instant, &[]));
    state::publish(cycle.dir(), &name, line(&record).as_bytes()).unwrap();
    let (relayed, out, open) = turn();
    assert_eq!((relayed, open), (Ok(true), false), "the record stands");
    assert!(
        out.ends_with(&format!("\nINSTANT {}\n", instant.word())),
        "{out}"
    );
    assert!(
        matches!(word.get(), Some(Word::Taken)),
        "the watcher's take"
    );
}

/// The watcher relays a record that it read inside the limit of the fill's wait and none that it read at the limit
/// or behind it, and a clock that gives no reading reads as behind it: for a held instant's record and for the
/// answer to a streaming fill's ask alike. The limit stands from the start here, and the clock gives the one
/// reading that the watcher takes behind the record. That reading takes the record's entry away, so a watcher that
/// read the clock ahead of the record finds none.
#[test]
fn a_watcher_relays_a_record_read_a_microsecond_inside_the_limit_of_the_fill_s_wait_and_none_read_at_that_limit()
 {
    const LIMIT: u64 = 1_000_000;
    let readings = [
        (Some(LIMIT - 1), true),
        (Some(LIMIT), false),
        (Some(LIMIT + 1), false),
        (None, false),
    ];
    for instant in [Instant::PayloadWrite, Instant::Streaming] {
        let cycle = Cycle::new();
        let (dir, name) = (cycle.dir(), record_name("instant", 1));
        let (entry, record) = (dir.join(&name), fitting(instant, &[]));
        for (reading, relays) in readings {
            state::publish(dir, &name, line(&record).as_bytes()).unwrap();
            let now = || {
                std::fs::remove_file(&entry).unwrap();
                reading
            };
            let word = std::sync::OnceLock::new();
            let (relayed, out, open) = last_turn(&cycle, instant, &word, (Some(LIMIT), &now));
            assert_eq!(
                (relayed, out.is_empty(), open, entry.exists()),
                (Ok(relays), !relays, !relays, false),
                "{instant:?}, {reading:?}: the clock's reading behind the record, against a limit of {LIMIT}"
            );
        }
    }
}

/// The watcher refuses a record that fits its fill and that no owner writes: a hold that counts one acknowledged act
/// fewer than half of the keys, behind which an owner arms its watch, a hold with a `get` in flight, which the
/// owner's wire counts nowhere, a streaming answer that names a range, which an armed watch alone takes, with a
/// fill in flight or none, and a streaming answer that counts one act fewer than the fill asked behind. It ends
/// with an error, prints no line and leaves the word open. The same hold at half of the keys, the same answer with
/// no range at the count of the ask, and each with a fill in flight, are relayed.
#[test]
fn a_watcher_refuses_a_record_that_fits_its_fill_and_that_no_owner_writes_and_relays_the_same_record_as_one_writes_it()
 {
    let half = KEYS / 2;
    let (bare, ranged): (&[[u64; 2]], &[[u64; 2]]) = (&[], &[[4096, 8192]]);
    let (held, streaming) = (Instant::PayloadWrite, Instant::Streaming);
    let (fill, get) = (Some(Op::Fill), Some(Op::Get));
    let rows = [
        (held, half - 1, None, bare, Some("is armed behind 4")),
        (held, half, get, bare, Some("neither a fill nor")),
        (held, half, None, bare, None),
        (held, half, fill, bare, None),
        (streaming, half, None, ranged, Some("with 1 ranges")),
        (streaming, half, fill, ranged, Some("with 1 ranges")),
        (
            streaming,
            half - 1,
            None,
            bare,
            Some("behind 3 acknowledged"),
        ),
        (streaming, half, None, bare, None),
        (streaming, half, fill, bare, None),
    ];
    for (instant, acked, flies, ranges, refusal) in rows {
        let cycle = Cycle::new();
        let mut record = fitting(instant, ranges);
        (record.acked, record.owed) = (acked, acked);
        record.in_flight = flies.map(|op| super::instants::Flight {
            op: op.word().to_owned(),
            key: 0,
            version: 1,
        });
        let name = record_name("instant", 1);
        state::publish(cycle.dir(), &name, line(&record).as_bytes()).unwrap();
        let read = Record::read(cycle.dir(), cycle.base(), 1);
        assert_eq!(
            read,
            Ok(Some(record)),
            "premise: the reader admits the record"
        );
        let word = std::sync::OnceLock::new();
        let (relayed, out, open) = last_turn(&cycle, instant, &word, (None, &clock_us));
        let row = format!("{instant:?}, {acked} acts, {flies:?}, {ranges:?}: {relayed:?}: {out}");
        assert_eq!(out.contains("INSTANT"), refusal.is_none(), "{row}");
        assert_eq!(
            (out.is_empty(), open),
            (refusal.is_some(), refusal.is_some()),
            "{row}"
        );
        match refusal {
            Some(text) => assert!(relayed.is_err_and(|why| why.contains(text)), "{row}"),
            None => assert_eq!(relayed, Ok(true), "{row}"),
        }
    }
}

/// A connection that runs `ahead` before its first call and notes how that call went in `first`: whether the
/// connection it wraps ran the caller's hook, and the error the call ended with.
struct Noting<'n, C> {
    call: C,
    ahead: &'n dyn Fn(),
    first: &'n std::cell::OnceCell<(bool, Option<String>)>,
}

impl<C: Call> Call for Noting<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.called(request, &mut || {})
    }

    fn called(&mut self, request: Request, sent: &mut dyn FnMut()) -> Result<Reply, String> {
        if self.first.get().is_none() {
            (self.ahead)();
        }
        let mut ran = false;
        let reply = self.call.called(request, &mut || {
            ran = true;
            sent();
        });
        let _ = self.first.set((ran, reply.as_ref().err().cloned()));
        reply
    }
}

/// `standing_in` serves the owner's end of the cell's channel in `dir` under `session`. It answers the session check
/// of a connection at once and counts it nowhere. It counts each request of an act that it read whole in `taken`,
/// leaves it with no reply until `answers` reads true and then acknowledges it. It returns once `closed` is
/// raised, with its end of the connection dropped.
fn standing_in(
    dir: &Path,
    session: u64,
    taken: &AtomicU64,
    answers: &dyn Fn() -> bool,
    closed: &AtomicBool,
) {
    use super::super::cell::channel::{Desk, Server};
    use super::super::cell::ops::{Ops, Outcome};
    struct Taking<'t>(&'t AtomicU64);
    impl Ops for Taking<'_> {
        fn start(&mut self, _: u64, _: Request) -> Option<Outcome> {
            self.0.fetch_add(1, Ordering::AcqRel);
            None
        }
        fn settle(&mut self, _: &mut Vec<(u64, Outcome)>) {}
    }
    let mut server = Server::bind(dir, Desk::new(RUN, CYCLE, session)).unwrap();
    let mut acked = 0;
    while !closed.load(Ordering::Acquire) {
        server.turn(&mut Taking(taken)).unwrap();
        if taken.load(Ordering::Acquire) > acked && answers() {
            acked += 1;
            server.ended(Outcome::Acked, None, None);
        }
        std::thread::sleep(Duration::from_micros(100));
    }
}

/// The fill's watcher is let to the owner's record by the first request of an act that the connection wrote whole,
/// and not by the connection or by the call. A record of the fill's own start, instant and session stands while the
/// fill is connected and has written no such request: where the channel then ends ahead of that request's first
/// byte, the fill prints no line and exits 1. In the other arm a text that the record's reader refuses stands in
/// that time, so a watcher that read it would end with an error, and the record takes its place ahead of the
/// write: the fill prints both lines while the first act's request awaits its reply. The owner's end acknowledges
/// that request once both lines stand. Where they do not come inside its bound it leaves with no acknowledgment.
#[test]
fn a_fill_reads_no_record_ahead_of_its_first_whole_request_and_relays_one_while_that_request_awaits_its_reply()
 {
    let instant = Instant::PayloadWrite;
    for ends in [true, false] {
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
        let (first, (exit, out, call, taken, waited), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &unheld), |kill| {
                assert_eq!(super::commands::armed(exercise, &held), 0);
                let mut record = held_record(instant.word(), (1, 0), &[]);
                record.session = connected(exercise);
                let publish = |text: &str| {
                    let name = record_name("instant", 1);
                    state::publish(dir, &name, text.as_bytes()).unwrap();
                };
                publish(&if ends { line(&record) } else { "none\n".into() });
                // As long a name as the state directory's own, in the parent that the setup removes.
                let beside = dir.with_file_name("o");
                let mut private = std::fs::DirBuilder::new();
                private.mode(0o700).create(&beside).unwrap();
                let (taken, closed) = (AtomicU64::new(0), AtomicBool::new(false));
                let (seen, waited) = (Arc::new(AtomicBool::new(false)), AtomicBool::new(false));
                let mut out = Relayed::of(instant, &seen);
                let call = std::cell::OnceCell::new();
                let exit = std::thread::scope(|threads| {
                    let _closed = Raised(&closed);
                    let (lined, session) = (Arc::clone(&seen), record.session);
                    let (taken, closed, waited, state) = (&taken, &closed, &waited, &beside);
                    let owner = threads.spawn(move || {
                        // `standing_in` asks `answers` first behind the first act's whole request.
                        let begun = std::cell::OnceCell::new();
                        let answers = || {
                            let lined = lined.load(Ordering::Acquire);
                            let over = begun.get_or_init(Reading::now).elapsed() >= SPAN;
                            if !lined && over {
                                waited.store(true, Ordering::Release);
                                closed.store(true, Ordering::Release);
                            }
                            lined
                        };
                        standing_in(state, session, taken, &answers, closed);
                    });
                    let ahead = || {
                        // The pause gives a watcher that needs no request thirty periods to read what stands.
                        std::thread::sleep(Duration::from_millis(300));
                        if !ends {
                            return publish(&line(&record));
                        }
                        closed.store(true, Ordering::Release);
                        while !owner.is_finished() {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    };
                    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                        let mut exercise = exercise.clone();
                        exercise.base.state = beside.clone();
                        Ok(Noting {
                            call: commands::remote(&exercise, acts, opening)?,
                            ahead: &ahead,
                            first: &call,
                        })
                    };
                    let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
                    filling(exercise, own_euid(), &held, connect, timing, &mut out)
                });
                kill.store(true, Ordering::Release);
                let out = String::from_utf8(out.text).unwrap();
                let (taken, waited) = (taken.into_inner(), waited.into_inner());
                (exit, out, call.into_inner(), taken, waited)
            });
        assert_eq!((first.open, parks), (Opened::Cold, 0), "{first:?}");
        if ends {
            assert_eq!(
                (exit, out.as_str(), call, taken),
                (
                    1,
                    "",
                    Some((false, Some("the channel ended".to_owned()))),
                    0
                ),
                "the channel ended ahead of the first byte of the first act's request"
            );
            continue;
        }
        assert!(
            !waited,
            "both lines stand while the first act's request awaits its reply: exit {exit}: {out}"
        );
        let lines: Vec<&str> = out.lines().filter(|line| !line.is_empty()).collect();
        let record = cycle
            .record(1)
            .expect("the record of the first act's request");
        assert_eq!(
            lines,
            [
                format!("HELD {}", line(&record).trim_end()),
                format!("INSTANT {}", instant.word())
            ],
            "the record that stood once the first act's request was written: exit {exit}"
        );
        assert_eq!(
            (exit, call, taken),
            (0, Some((true, None)), cycle.acts.steps().count() as u64),
            "the owner's end took every act, and the first act's call was answered"
        );
    }
}

/// The cell's connection runs the hook of `called` once for a request that it wrote whole, ahead of that request's
/// reply, and runs none for a call that wrote no request. The owner's end here counts a request of an act once it
/// read it whole, answers the first act only behind the hook's run, and leaves behind the second one with no reply.
/// Behind that failed reply, whether `call` or `called` awaited it, the connection refuses a later call ahead of its
/// write, in its words for a channel that failed on an earlier operation. The hook waits until the owner's end read
/// the request, so the connection's own limit is longer than that wait.
#[test]
fn a_connection_runs_a_call_s_hook_once_behind_its_whole_request_and_ends_behind_a_failed_reply_as_a_plain_call_does()
 {
    use super::super::cell::channel::Remote;
    for hooked in [false, true] {
        let cycle = Cycle::new();
        let (dir, acts) = (cycle.dir(), &cycle.acts);
        let fill = |key| Request {
            op: Op::Fill,
            key,
            version: 1,
            class: acts.class(key),
        };
        let (taken, closed) = (AtomicU64::new(0), AtomicBool::new(false));
        let (answer, leave) = (AtomicBool::new(false), AtomicBool::new(false));
        std::thread::scope(|threads| {
            let _closed = Raised(&closed);
            threads.spawn(|| {
                // `standing_in` asks `answers` only while a request that it read whole awaits its reply.
                let answers = || {
                    let leaves = leave.load(Ordering::Acquire);
                    closed.fetch_or(leaves, Ordering::AcqRel);
                    !leaves && answer.load(Ordering::Acquire)
                };
                standing_in(dir, SESSION, &taken, &answers, &closed);
            });
            let clock = (clock_us as fn() -> Option<u64>, 3 * SPAN);
            let mut call = Remote::connect(dir, (RUN, CYCLE, SESSION), 0, clock).unwrap();
            let (mut runs, mut whole) = (0, false);
            let first = call.called(fill(0), &mut || {
                runs += 1;
                let begun = Reading::now();
                while taken.load(Ordering::Acquire) == 0 && begun.elapsed() < SPAN {
                    std::thread::sleep(Duration::from_millis(1));
                }
                whole = taken.load(Ordering::Acquire) == 1;
                answer.store(true, Ordering::Release);
            });
            let acked = Reply {
                session: SESSION,
                replied: Replied::Acked,
            };
            assert_eq!(
                (first, runs, whole),
                (Ok(acked), 1, true),
                "one run of the hook ahead of the reply, inside which the owner's end read the whole request"
            );
            leave.store(true, Ordering::Release);
            let mut runs = 0;
            let ended = match hooked {
                true => call.called(fill(1), &mut || runs += 1),
                false => call.call(fill(1)),
            };
            assert_eq!(
                (ended, runs, taken.load(Ordering::Acquire)),
                (Err("the channel ended".to_owned()), u64::from(hooked), 2),
                "hooked {hooked}: the owner's end read the second act's request whole and left with no reply"
            );
            let mut runs = 0;
            let later = call.called(fill(2), &mut || runs += 1);
            let failed = "the channel failed on an earlier operation".to_owned();
            assert_eq!(
                (later, runs, taken.load(Ordering::Acquire)),
                (Err(failed), 0, 2),
                "hooked {hooked}: a call behind the failed reply writes no request and runs no hook"
            );
        });
    }
}

/// A `Call` that keeps the provided body of `called` runs its caller's hook once and ahead of its own `call`,
/// whatever that call returns: the connections of these cases that wrap another one rest on that order.
#[test]
fn a_call_s_provided_body_runs_its_caller_s_hook_once_ahead_of_the_call_whatever_the_call_returns()
{
    /// A connection that notes in `.1` the count `.0` of the hook's runs as each of its calls begins, and ends
    /// each call with an error where `.2` is set.
    struct Observing<'o>(&'o Cell<u64>, Vec<u64>, bool);
    impl Call for Observing<'_> {
        fn call(&mut self, _: Request) -> Result<Reply, String> {
            self.1.push(self.0.get());
            match self.2 {
                true => Err("the channel ended".to_owned()),
                false => Ok(Reply {
                    session: SESSION,
                    replied: Replied::Acked,
                }),
            }
        }
    }
    for fails in [false, true] {
        let runs = Cell::new(0);
        let mut call = Observing(&runs, Vec::new(), fails);
        let request = Request {
            op: Op::Fill,
            key: 0,
            version: 1,
            class: 0,
        };
        let reply = call.called(request, &mut || runs.set(runs.get() + 1));
        assert_eq!(
            (reply.is_err(), call.1.as_slice(), runs.get()),
            (fails, &[1][..], 1),
            "fails {fails}: the hook ran once, and it had run when the call began"
        );
    }
}

/// A connection that passes each call through and, where `at` names a count, changes the session of the
/// acknowledgment of that count to another than the owner's.
struct Strayed<'s, C> {
    call: C,
    acked: &'s Cell<u64>,
    at: Option<u64>,
}

impl<C: Call> Call for Strayed<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.call.call(request)?;
        if reply.replied == Replied::Acked {
            self.acked.set(self.acked.get() + 1);
            if Some(self.acked.get()) == self.at {
                reply.session ^= 1;
            }
        }
        Ok(reply)
    }
}

#[test]
fn a_streaming_fill_publishes_no_ask_behind_an_acknowledgment_under_another_session_than_it_connected_under()
 {
    let half = (KEYS / 2).max(1);
    for foreign in [true, false] {
        let given = Given {
            instant: Some(Instant::Streaming),
            rounds: 2,
            pace_ms: 1,
            ..Given::default()
        };
        let cycle = Cycle::new();
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (_, (exit, out, asked, acked), _) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
                let acked = Cell::new(0);
                let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    let call = commands::remote(exercise, acts, opening)?;
                    let at = foreign.then_some(half);
                    Ok(Strayed {
                        call,
                        acked: &acked,
                        at,
                    })
                };
                let mut out = Vec::new();
                let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
                let exit = filling(exercise, own_euid(), &given, connect, timing, &mut out);
                let asked = state::read(dir, &record_name("ask", 1)).unwrap();
                kill.store(true, Ordering::Release);
                (
                    exit,
                    String::from_utf8(out).unwrap(),
                    asked.is_some(),
                    acked.get(),
                )
            });
        if foreign {
            assert_eq!(
                (exit, out.as_str(), asked, acked),
                (1, "", false, half),
                "the acknowledgment at half of the first fills stands under another session: the standing \
                 fill refuses it, and the fill publishes no ask and relays no record for it"
            );
            continue;
        }
        assert!(
            asked && out.ends_with("\nINSTANT streaming\n"),
            "the same acknowledgment under the connected session publishes the ask, whose answer is \
             relayed: {out}"
        );
        assert_eq!(exit, 0, "{out}");
    }
}

/// Beside `streaming` the fill relays the record that answers its own ask. The owner here has answered three
/// asks of an earlier command, and the record that stands answers the first of them under the open's session.
/// In the stale arm that command's ask is gone, so the fill's ask takes number 2, which the owner has passed and
/// does not answer: the record that stands answers another ask, and the fill relays nothing.
#[test]
fn a_streaming_fill_relays_the_answer_to_its_own_ask_and_no_record_that_answers_another() {
    for stale in [true, false] {
        let given = Given {
            instant: Some(Instant::Streaming),
            rounds: 1,
            pace_ms: 1,
            ..Given::default()
        };
        let cycle = Cycle::new();
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (_, (exit, out, asked), _) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
                let answered = |number: u64| {
                    let begun = Reading::now();
                    loop {
                        match Record::read(dir, &exercise.base, 1).unwrap() {
                            Some(record) if record.ask == Some(number) => return record,
                            _ => assert!(begun.elapsed() < SPAN, "ask {number} has no answer"),
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                };
                let mut first = None;
                for number in 1..=3 {
                    assert_eq!(super::instants::ask(dir, &exercise.base, 1), Ok(number));
                    let record = answered(number);
                    first.get_or_insert(record);
                }
                let first = first.expect("the answer to the first ask");
                assert_eq!(first.session, connected(exercise));
                if stale {
                    let name = record_name("instant", 1);
                    state::publish(dir, &name, line(&first).as_bytes()).unwrap();
                    std::fs::remove_file(dir.join(record_name("ask", 1))).unwrap();
                }
                let time = AtomicU64::new(0);
                let stepped = || Some(time.fetch_add(200_000_000, Ordering::AcqRel));
                let now: Shared<'_> = if stale { &stepped } else { &clock_us };
                let mut out = Vec::new();
                let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
                let turn = (now, || true);
                let exit =
                    filling_behind(exercise, &given, commands::remote, timing, &mut out, turn);
                let asked = state::read(dir, &record_name("ask", 1)).unwrap();
                kill.store(true, Ordering::Release);
                (exit, String::from_utf8(out).unwrap(), asked)
            });
        let sent = cycle.acts.steps().count() as u64 + refilled(&cycle.acts);
        assert_eq!(
            cycle.ledger().lines.len() as u64,
            sent,
            "stale {stale}: the fill published its ask and sent its pattern and its stream whole"
        );
        let asked = asked.expect("the fill's ask");
        if stale {
            assert!(asked.contains("\"ask\":2"), "the fill's own ask: {asked}");
            assert_eq!(
                (exit, out.as_str()),
                (1, ""),
                "the record that stands answers ask 1 and the fill asked as ask 2: nothing is relayed, and \
                 the fill that sent every act with no record of its instant exits 1"
            );
            continue;
        }
        assert!(asked.contains("\"ask\":4"), "the fill's own ask: {asked}");
        let relayed = tagged(&out, "HELD").expect("the relayed record");
        assert_eq!(
            (
                exit,
                &relayed["ask"],
                out.ends_with("\nINSTANT streaming\n")
            ),
            (0, &json!(4), true),
            "the owner answers the fill's ask 4, and that answer is the record relayed: {out}"
        );
    }
}

/// A connection that passes each call through and notes, ahead of each call, whether the ask's entry stands.
struct Asking<'a, C> {
    call: C,
    ask: &'a Path,
    stood: &'a RefCell<Vec<bool>>,
}

impl<C: Call> Call for Asking<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.stood.borrow_mut().push(self.ask.exists());
        self.call.call(request)
    }
}

#[test]
fn a_streaming_fill_publishes_its_ask_behind_the_acknowledgment_of_half_of_the_first_fills_and_not_ahead_of_it()
 {
    let half = usize::try_from(KEYS / 2).unwrap();
    let given = Given {
        instant: Some(Instant::Streaming),
        rounds: 1,
        pace_ms: 1,
        ..Given::default()
    };
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let first: Vec<_> = cycle.acts.steps().take(2 * half).collect();
    let keys: BTreeSet<u64> = first.iter().map(|act| act.key).collect();
    assert!(
        first.iter().all(|act| act.op == Op::Fill) && keys.len() == 2 * half,
        "the pattern's first acts are the first fill of each key: {first:?}"
    );
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, (exit, out, stood), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
            let (stood, ask) = (RefCell::new(Vec::new()), dir.join(record_name("ask", 1)));
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(Asking {
                    call,
                    ask: &ask,
                    stood: &stood,
                })
            };
            let mut out = Vec::new();
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            let exit = filling(exercise, own_euid(), &given, connect, timing, &mut out);
            kill.store(true, Ordering::Release);
            (exit, String::from_utf8(out).unwrap(), stood.into_inner())
        });
    assert_eq!(exit, 0, "{out}");
    let mut expected = vec![false; half];
    expected.push(true);
    assert_eq!(
        stood[..=half],
        expected,
        "no ask stands ahead of each of the first {half} requests, and the ask stands ahead of the next: it \
         is published behind the acknowledgment of half of the first fills"
    );
}

/// A start behind an earlier start of its cycle arms no hold, so a fill that is given a held instant there has
/// no instant to reach. The earlier start here opened and was killed ahead of any fill, so no pattern record
/// stands and the refusal is the one of the start's place in the cycle.
#[test]
fn a_fill_given_a_held_instant_behind_an_earlier_start_of_its_cycle_exits_2_ahead_of_its_connection()
 {
    let point = Instant::Point(super::instant::Instant::SegmentWrite);
    let words = [
        (Instant::PayloadWrite, "KESTRIKE_CELL_INSTANT"),
        (point, "KESTRIKE_CELL_POINT"),
    ];
    for (instant, named) in words {
        let given = Given {
            instant: Some(instant),
            ..Given::default()
        };
        let cycle = Cycle::new();
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (first, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
            kill.store(true, Ordering::Release);
        });
        assert_eq!(first.open, Opened::Cold, "{first:?}");
        let second = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &second);
        let (second, (exit, out, connected), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |kill| {
                let connected = Cell::new(false);
                let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    connected.set(true);
                    commands::remote(exercise, acts, opening)
                };
                let mut now = 0;
                let mut stepped = || {
                    now += 200_000_000;
                    Some(now)
                };
                let mut out = Vec::new();
                let timing: Timing<'_> = (&mut stepped, &mut |pace| std::thread::sleep(pace));
                let exit = filling(exercise, own_euid(), &given, connect, timing, &mut out);
                kill.store(true, Ordering::Release);
                (exit, String::from_utf8(out).unwrap(), connected.get())
            });
        assert!(
            second.open != Opened::Refused && parks == 0,
            "the owner of start 2 served and held at no instant: {second:?}"
        );
        assert_eq!(
            Armed::read(dir, cycle.base(), 2)
                .unwrap()
                .map(|armed| armed.instant),
            given.instant,
            "start 2 was given the instant of its cycle"
        );
        assert_eq!(
            (exit, out.as_str(), connected),
            (2, "", false),
            "start 2 stands behind start 1 and arms no hold: the fill is refused ahead of its connection"
        );
        let ledger = Book::open(dir, &exercise.header()).unwrap();
        assert!(ledger.is_none(), "the refused fill wrote no ledger");
        let armed = Armed::read(dir, cycle.base(), 2).unwrap();
        let refusal = super::crash::unarmed_behind(&given, armed.as_ref(), 2);
        let line = format!(
            "{named}: start 2 stands behind an earlier start of the cycle and arms no hold"
        );
        assert_eq!(refusal, line);
    }
}

#[test]
fn a_stream_sends_no_further_refill_once_the_fill_s_watcher_ended_with_an_error() {
    let given = Given {
        instant: Some(Instant::Streaming),
        rounds: 2,
        pace_ms: 0,
        ..Given::default()
    };
    // The watcher's error is raised ahead of the stream, in the pause behind the third refill, or never.
    for lost in [Some(0), Some(3), None] {
        let cycle = Cycle::new();
        let (exercise, acts, dir) = (&cycle.exercise, &cycle.acts, cycle.dir());
        let mut book = Book::create(dir, &exercise.header()).unwrap();
        for act in acts.steps() {
            book.append(act.op, act.key, act.version, SESSION).unwrap();
        }
        drop(book);
        let (before, stream) = (cycle.ledger().lines.len() as u64, 2 * refilled(acts));
        assert!(stream > 3, "premise: the stream holds a fourth refill");
        let sent = Cell::new(0);
        let noted = Noted::connected(Counting(&sent, SESSION), acts.clone(), SESSION);
        let raise = || {
            if Some(sent.get()) == lost {
                noted.lost.store(true, Ordering::Release);
            }
        };
        raise();
        let streamed = streamed(exercise, &given, &noted, &mut |_| raise());
        let rows = cycle.ledger().lines.len() as u64 - before;
        let Some(lost) = lost else {
            assert_eq!(
                (streamed, sent.get(), rows),
                (Ok(()), stream, stream),
                "with no error of the watcher the stream is sent whole"
            );
            continue;
        };
        let refusal = streamed.expect_err("a stream behind a watcher that ended with an error");
        assert!(
            refusal.contains("the relay of the owner's record failed"),
            "{refusal}"
        );
        assert_eq!(
            (sent.get(), rows),
            (lost, lost),
            "the stream sends no refill behind the watcher's error and keeps the row of each one ahead of it"
        );
    }
    // The watcher's error is raised while the third refill is answered with an acknowledgment: the stream
    // keeps that refill's row and ends ahead of the pause behind it.
    let cycle = Cycle::new();
    let (exercise, acts, dir) = (&cycle.exercise, &cycle.acts, cycle.dir());
    let mut book = Book::create(dir, &exercise.header()).unwrap();
    for act in acts.steps() {
        book.append(act.op, act.key, act.version, SESSION).unwrap();
    }
    drop(book);
    let before = cycle.ledger().lines.len() as u64;
    let (sent, paused, raised) = (Cell::new(0), Cell::new(0), Cell::new(None));
    let call = Raising {
        counting: Counting(&sent, SESSION),
        at: 3,
        raised: &raised,
    };
    let noted = Noted::connected(call, acts.clone(), SESSION);
    raised.set(Some(&noted.lost));
    let mut pause = |_| paused.set(paused.get() + 1);
    let streamed = streamed(exercise, &given, &noted, &mut pause);
    let rows = cycle.ledger().lines.len() as u64 - before;
    let refusal = streamed.expect_err("a stream whose watcher ended with an error during a refill");
    assert!(
        refusal.contains("the relay of the owner's record failed"),
        "{refusal}"
    );
    assert_eq!(
        (sent.get(), rows, paused.get()),
        (3, 3, 2),
        "the refill that was in flight keeps its row, and the stream sleeps no pace and sends no refill \
         behind it: its two pauses are those ahead of the second refill and the third"
    );
}

/// A connection that counts and acknowledges each call as its [`Counting`] does, and raises the flag that
/// `raised` holds while it answers its `at`th call.
struct Raising<'r> {
    counting: Counting<'r>,
    at: u64,
    raised: &'r Cell<Option<&'r AtomicBool>>,
}

impl Call for Raising<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.counting.call(request);
        if let Some(raised) = self
            .raised
            .get()
            .filter(|_| self.counting.0.get() == self.at)
        {
            raised.store(true, Ordering::Release);
        }
        reply
    }
}

/// A fill's output that refuses each write and lodges `refused` at the first with [`at_end`]: the flag is
/// raised at the end of the writing thread, the fill's watcher, behind that watcher's store of its error.
struct Refusing(Arc<AtomicBool>);

impl std::io::Write for Refusing {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        at_end(&self.0);
        Err(std::io::Error::other("the output is closed"))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_streaming_fill_whose_relay_cannot_be_written_sends_no_refill_behind_its_pattern_and_exits_1() {
    let given = Given {
        instant: Some(Instant::Streaming),
        rounds: 2,
        pace_ms: 1,
        ..Given::default()
    };
    let cycle = Cycle::new();
    let (exercise, sent) = (&cycle.exercise, cycle.acts.steps().count() as u64);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let acked = AtomicU64::new(0);
    let (_, (exit, refused), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let (refused, held) = (Arc::new(AtomicBool::new(false)), AtomicBool::new(false));
        // The reply of the pattern's last act is held until the watcher whose write was refused has ended: its
        // thread raises its error behind that write, ahead of its end and so ahead of the stream's first refill.
        let answered = || refused.load(Ordering::Acquire);
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            Ok(Cutting {
                call: commands::remote(exercise, acts, opening)?,
                left: sent,
                kill: &held,
                acked: &acked,
                answered: &answered,
            })
        };
        let mut out = Refusing(Arc::clone(&refused));
        let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
        let exit = filling(exercise, own_euid(), &given, connect, timing, &mut out);
        kill.store(true, Ordering::Release);
        (exit, refused.load(Ordering::Acquire))
    });
    assert!(
        refused,
        "the watcher read the answer to the fill's ask, and its write of the HELD line was refused"
    );
    assert_eq!(
        (
            cycle.ledger().lines.len() as u64,
            acked.load(Ordering::Acquire)
        ),
        (sent, sent),
        "behind the watcher's error the fill sends the pattern and no refill of its stream"
    );
    assert_eq!(exit, 1, "the fill exits 1 on the watcher's error");
}

#[test]
fn a_streaming_fill_whose_ask_is_not_published_sends_no_refill_and_exits_1() {
    let given = Given {
        instant: Some(Instant::Streaming),
        rounds: 2,
        pace_ms: 1,
        ..Given::default()
    };
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let sent = cycle.acts.steps().count() as u64;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (exit, out, pauses), parks) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
            state::publish(dir, &record_name("ask", 1), b"no ask\n").unwrap();
            let (mut out, mut pauses) = (Vec::new(), 0);
            let mut pause = |pace: Duration| {
                pauses += 1;
                std::thread::sleep(pace);
            };
            let timing: Timing<'_> = (&mut clock_us, &mut pause);
            let exit = filling(
                exercise,
                own_euid(),
                &given,
                commands::remote,
                timing,
                &mut out,
            );
            kill.store(true, Ordering::Release);
            (exit, String::from_utf8(out).unwrap(), pauses)
        });
    assert_eq!((first.open, parks), (Opened::Cold, 0), "{first:?}");
    assert_eq!(
        cycle.ledger().lines.len() as u64,
        sent,
        "the ledger holds the pattern's acts and no row of a refill"
    );
    assert_eq!(
        (exit, out.as_str(), pauses),
        (1, "", 0),
        "a fill whose ask the standing entry refuses streams nothing and relays nothing"
    );
    assert!(cycle.record(1).is_none(), "the owner answered no ask");
}

#[test]
fn a_fill_with_no_instant_publishes_no_ask_behind_its_limit() {
    let cycle = Cycle::new();
    let (dir, name) = (cycle.dir(), record_name("instant", 1));
    let mut record = held_record(super::instants::ASKED, (0, 0), &[]);
    (record.ask, record.owed) = (Some(1), 3);
    // The clock is read alone and time passes in the pauses. The first, of 10 ms between two reads for the
    // answer, publishes it. The second, the 100 ms ahead of the next ask, passes the limit, and a third ends
    // the case.
    let now = Cell::new(0_u64);
    let mut clock = || Some(now.get());
    let mut pauses = Vec::new();
    let mut pause = |wait: Duration| {
        match pauses.len() {
            0 => {
                state::publish(dir, &name, line(&record).as_bytes()).unwrap();
                now.set(now.get() + wait.as_micros() as u64);
            }
            1 => now.set(now.get() + 200_000_000),
            _ => panic!("a third pause: {wait:?}"),
        }
        pauses.push(wait);
    };
    let at = (dir, cycle.base(), 1);
    let late = settled(at, (4, SESSION), (&mut clock, &mut pause))
        .expect_err("a record that counts 3 of 4 acts as owed at the limit");
    assert!(late.contains("counts 3 of 4"), "{late}");
    assert_eq!(
        pauses,
        [Duration::from_millis(10), Duration::from_millis(100)],
        "one wait for the answer and one ahead of an ask that the limit forestalls"
    );
    let ask = state::read(dir, &record_name("ask", 1)).unwrap().unwrap();
    assert!(
        ask.contains("\"ask\":1"),
        "the ask that stands is the one published ahead of the limit: {ask}"
    );
}

/// The owner's answer to ask `number` of start 1 that counts `owed` of its 4 acknowledged acts as owed.
fn answering(number: u64, owed: u64) -> Record {
    let mut record = held_record(super::instants::ASKED, (0, 0), &[]);
    (record.ask, record.owed) = (Some(number), owed);
    record
}

#[test]
fn a_fill_with_no_instant_takes_an_answer_first_read_inside_its_limit_and_refuses_one_first_read_behind_it()
 {
    for behind in [false, true] {
        let cycle = Cycle::new();
        let (dir, name) = (cycle.dir(), record_name("instant", 1));
        let limit_us = cycle.base().limit_s * 1_000_000;
        // The clock's first reading, 0, opens the window. Its second, which the fill takes behind its first
        // read of the record, publishes the answer and stands 1 us inside the limit: a fill that read the
        // clock ahead of the record would take the answer on that reading. The third reading follows the read
        // that first shows the answer, and stands inside the limit in the one arm and at it in the other.
        let last = if behind { limit_us } else { limit_us - 1 };
        let mut readings = [0, limit_us - 1, last].into_iter();
        let mut read = 0;
        let mut clock = || {
            read += 1;
            if read == 2 {
                state::publish(dir, &name, line(&answering(1, 4)).as_bytes()).unwrap();
            }
            Some(
                readings
                    .next()
                    .expect("the fill reads the clock three times"),
            )
        };
        let mut pauses = Vec::new();
        let mut pause = |wait: Duration| {
            assert!(pauses.is_empty(), "one pause between the two reads");
            pauses.push(wait);
        };
        let at = (dir, cycle.base(), 1);
        let settled = settled(at, (4, SESSION), (&mut clock, &mut pause));
        assert_eq!(pauses, [Duration::from_millis(10)]);
        match behind {
            false => assert_eq!(
                settled,
                Ok(()),
                "an answer first read inside the limit is taken"
            ),
            true => {
                let late = settled.expect_err("an answer first read at the limit");
                assert!(
                    late.contains("stated no record for ask 1 inside the limit"),
                    "an answer first read behind the limit is refused as one that never came is: {late}"
                );
            }
        }
    }
}

#[test]
fn a_fill_with_no_instant_waits_no_longer_than_the_time_left_and_asks_no_more_behind_that_wait() {
    let cycle = Cycle::new();
    let (dir, name) = (cycle.dir(), record_name("instant", 1));
    state::publish(dir, &name, line(&answering(1, 3)).as_bytes()).unwrap();
    let limit_us = cycle.base().limit_s * 1_000_000;
    let left = Duration::from_millis(30);
    // The clock is read alone and time passes in the pauses. The fill's first ask is numbered 2, above the
    // answer that stands; its first pause publishes the answer to it and ends 30 ms ahead of the limit.
    let now = Cell::new(0);
    let mut clock = || Some(now.get());
    let mut pauses = Vec::new();
    let mut pause = |wait: Duration| {
        match pauses.len() {
            0 => {
                state::publish(dir, &name, line(&answering(2, 3)).as_bytes()).unwrap();
                now.set(limit_us - left.as_micros() as u64);
            }
            1 => now.set(now.get() + wait.as_micros() as u64),
            _ => panic!("a third pause: {wait:?}"),
        }
        pauses.push(wait);
    };
    let at = (dir, cycle.base(), 1);
    let late = settled(at, (4, SESSION), (&mut clock, &mut pause))
        .expect_err("a record that counts 3 of 4 acts as owed at the limit");
    assert!(late.contains("counts 3 of 4"), "{late}");
    assert_eq!(
        pauses,
        [Duration::from_millis(10), left],
        "the wait behind the answer is the time left to the limit, which is shorter than 100 ms"
    );
    assert_eq!(now.get(), limit_us, "the wait ends at the limit");
    let ask = state::read(dir, &record_name("ask", 1)).unwrap().unwrap();
    assert!(ask.contains("\"ask\":2"), "no ask behind the limit: {ask}");
}

#[test]
fn a_fill_with_no_instant_asks_again_behind_100_ms_and_ends_on_the_answer_that_counts_every_act() {
    let cycle = Cycle::new();
    let (dir, name) = (cycle.dir(), record_name("instant", 1));
    // The clock is read alone and time passes in the pauses. Each pause between two reads of the record
    // publishes the answer to the ask that stands: 3 of 4 acts owed for ask 1, then 4 of 4 for ask 2.
    let now = Cell::new(0);
    let mut clock = || Some(now.get());
    let mut pauses = Vec::new();
    let mut pause = |wait: Duration| {
        let answer = match pauses.len() {
            0 => Some(answering(1, 3)),
            1 => None,
            2 => Some(answering(2, 4)),
            _ => panic!("a fourth pause: {wait:?}"),
        };
        if let Some(answer) = answer {
            state::publish(dir, &name, line(&answer).as_bytes()).unwrap();
        }
        now.set(now.get() + wait.as_micros() as u64);
        pauses.push(wait);
    };
    let at = (dir, cycle.base(), 1);
    assert_eq!(settled(at, (4, SESSION), (&mut clock, &mut pause)), Ok(()));
    let (poll, again) = (Duration::from_millis(10), Duration::from_millis(100));
    assert_eq!(
        pauses,
        [poll, again, poll],
        "one pause of 100 ms stands between the two asks"
    );
    let ask = state::read(dir, &record_name("ask", 1)).unwrap().unwrap();
    assert!(ask.contains("\"ask\":2"), "the second ask stands: {ask}");
}

/// The cycle's units as a `kill` meets them: the live units, whether each ends once it takes the signal, and the
/// environment that each of them states, as `systemctl show` prints it.
struct Signalled(Vec<String>, bool, String);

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

    fn launched_over(&mut self, unit: &str, state: (u64, u64), _: u64) -> Result<(), String> {
        assert!(
            self.0.iter().any(|live| live == unit),
            "the launch of {unit} is read while the unit is listed"
        );
        stated_over(&self.2, state)
    }
}

/// The state directory `dir` as a `kill` holds it, and the environment that `systemctl show` prints for a unit
/// that a start launched over that directory: the two variables of that start's launch.
fn opened(dir: &Path) -> (std::fs::File, String) {
    let held = commands::state_opened(dir, own_euid()).unwrap();
    let launch = commands::launch_of(&held).unwrap();
    let passed = launch
        .passed()
        .map(|(name, value)| format!("{name}={value}"));
    (held, format!("{}\n", passed.join(" ")))
}

impl Signals for Signalled {
    fn kill(&mut self, unit: &str, _: u64) -> Result<(), String> {
        if self.1 {
            self.0.retain(|live| live != unit);
        }
        Ok(())
    }
}

/// A release's answer as `kill_run` takes it: `answer` beside the device and inode of `dir`. The standing
/// release's settle step admits the state directory under the owner lock and answers with that pair, so a
/// stand-in that released over the directory the kill holds answers with that directory's.
fn released_in(dir: &Path, answer: Result<(), String>) -> (Result<(), String>, Option<(u64, u64)>) {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(dir).unwrap();
    (answer, Some((meta.dev(), meta.ino())))
}

/// The answer of a release as `kill_run` takes it, from a settle step that admitted `dir`. A release that fails
/// is refused as the cell's release refuses it: under the stop mark that stands in `dir` for [`FIRST_BOOT`],
/// whose text the refusal carries, and for another cause where none stands.
fn answered(dir: &Path, released: bool) -> (Result<(), String>, Option<(u64, u64)>) {
    let mark = super::super::cell::measure::marked(dir, FIRST_BOOT).err();
    let refused = mark.map_or_else(
        || "release: the mappings file: absent".to_owned(),
        |mark| format!("release: {mark}"),
    );
    released_in(dir, released.then_some(()).ok_or(refused))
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
    let (held, launched) = opened(dir);
    let run = |units: Signalled,
               (released, no_iommu): (bool, bool),
               clock: &mut dyn FnMut() -> Option<u64>| {
        let mut out = Vec::new();
        let custody = (Some(FIRST_BOOT), no_iommu);
        let release = |_: &str, _: u64, _: &mut Vec<u8>| answered(dir, released);
        let own = || Ok(release);
        let exit = kill_run(base, &held, units, clock, own, custody, &mut out);
        (exit, String::from_utf8(out).unwrap())
    };
    let kill = |live: bool, released: bool| {
        let live = live.then(|| unit.clone()).into_iter().collect();
        let units = Signalled(live, true, launched.clone());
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
    let lingering = Signalled(vec![unit.clone()], false, launched.clone());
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
    let early = || Signalled(vec![unit.clone()], true, launched.clone());
    let (exit, out) = run(early(), (false, true), &mut clock_us);
    assert_eq!(
        exit, 0,
        "no IOMMU allowed: the early tenure's own mark and the bound device are no cut: {out}"
    );
    let told =
        json!({"stop_mark": "this boot", "released": false, "next_bind": "the host's next boot"});
    assert_eq!(tagged(&out, "CUSTODY"), Some(told));
    let mut out = Vec::new();
    // A release that the owner lock refuses took no lock, so its settle step admitted no directory.
    let unrelated = |_: &str, _: u64, _: &mut Vec<u8>| {
        let refused = Err("release: the owner lock: WouldBlock".to_owned());
        (refused, None)
    };
    let custody = (Some(FIRST_BOOT), true);
    let own = || Ok(unrelated);
    let exit = kill_run(base, &held, early(), &mut clock_us, own, custody, &mut out);
    let told =
        json!({"stop_mark": "this boot", "released": false, "next_bind": "the host's next boot"});
    assert_eq!(
        (exit, tagged(&String::from_utf8(out).unwrap(), "CUSTODY")),
        (1, Some(told)),
        "the early tenure's own mark excuses no release that failed for another cause than the mark"
    );
    assert!(
        taken(dir, 2, FIRST_BOOT, true).is_err(),
        "a start in the same boot behind such a kill is refused by the custody rule"
    );
    let lingering = Signalled(vec![unit.clone()], false, launched.clone());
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
    let (held, launched) = opened(other.dir());
    let units = Signalled(
        vec![super::super::cell::units::unit_name(other.base(), 1)],
        true,
        launched,
    );
    let malformed = kill_run(
        other.base(),
        &held,
        units,
        &mut clock_us,
        || Ok(|_: &str, _: u64, _: &mut Vec<u8>| released_in(other.dir(), Ok(()))),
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
    let (held, launched) = opened(unmarked.dir());
    let unknown = |no_iommu: bool| {
        let live = super::super::cell::units::unit_name(unmarked.base(), 1);
        let (units, mut out) = (Signalled(vec![live], true, launched.clone()), Vec::new());
        let custody = (None, no_iommu);
        let released = |_: &str, _: u64, _: &mut Vec<u8>| released_in(unmarked.dir(), Ok(()));
        kill_run(
            unmarked.base(),
            &held,
            units,
            &mut clock_us,
            || Ok(released),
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
    let release = |_: &str, _: u64, _: &mut Vec<u8>| {
        asked.set(true);
        released_in(unmarked.dir(), Ok(()))
    };
    let custody = (Some(FIRST_BOOT), false);
    let none = Signalled(Vec::new(), true, launched.clone());
    let unidentified = kill_run(
        unmarked.base(),
        &held,
        none,
        &mut clock_us,
        || Ok(release),
        custody,
        &mut out,
    );
    assert_eq!(
        (unidentified, asked.get(), out.is_empty()),
        (2, false, true),
        "no identity record and no live unit: the standing stop's exit 2, with no release and no line"
    );
}

/// Units whose signal fails: `kill` returns the error of `systemctl kill`, and the unit leaves the listing all the
/// same, as one that ended by itself beside the signal does.
struct Unsignalled(Signalled);

impl Units for Unsignalled {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        self.0.active(prefix, limit_us)
    }

    fn stop(
        &mut self,
        unit: &str,
        limit_us: u64,
    ) -> Result<super::super::cell::units::Stopped, String> {
        self.0.stop(unit, limit_us)
    }

    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<(), String> {
        self.0.launched_over(unit, state, limit_us)
    }
}

impl Signals for Unsignalled {
    fn kill(&mut self, unit: &str, limit_us: u64) -> Result<(), String> {
        self.0.kill(unit, limit_us)?;
        Err(format!("systemctl kill {unit}: exit status: 1"))
    }
}

#[test]
fn kill_names_no_unit_whose_signal_failed_and_exits_1_though_the_unit_left_the_listing() {
    let cycle = Cycle::new();
    let (base, dir) = (cycle.base(), cycle.dir());
    let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    let unit = super::super::cell::units::unit_name(base, 1);
    let (held, launched) = opened(dir);
    let custody = (Some(FIRST_BOOT), false);
    let released = |_: &str, _: u64, _: &mut Vec<u8>| released_in(dir, Ok(()));
    let live = || Signalled(vec![unit.clone()], true, launched.clone());
    let killed = |out: Vec<u8>| tagged(&String::from_utf8(out).unwrap(), "KILL");
    let mut out = Vec::new();
    let own = || Ok(released);
    let exit = kill_run(base, &held, live(), &mut clock_us, own, custody, &mut out);
    assert_eq!(
        (exit, killed(out)),
        (0, Some(json!({"unit": unit, "signal": "SIGKILL"}))),
        "a unit that took the signal and ended is named, and the kill passes"
    );
    let (units, mut out) = (Unsignalled(live()), Vec::new());
    let exit = kill_run(base, &held, units, &mut clock_us, own, custody, &mut out);
    assert_eq!(
        (exit, killed(out)),
        (1, None),
        "a unit whose signal failed took no signal: no KILL line names it, and the kill is a cut though \
         the unit left the listing and the device was released"
    );
}

struct Trailed<F> {
    units: Signalled,
    signalled: bool,
    trail: F,
}

impl<F: FnMut()> Units for Trailed<F> {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        if self.signalled {
            (self.trail)();
        }
        self.units.active(prefix, limit_us)
    }

    fn stop(
        &mut self,
        unit: &str,
        limit_us: u64,
    ) -> Result<super::super::cell::units::Stopped, String> {
        self.units.stop(unit, limit_us)
    }

    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<(), String> {
        self.units.launched_over(unit, state, limit_us)
    }
}

impl<F: FnMut()> Signals for Trailed<F> {
    fn kill(&mut self, unit: &str, limit_us: u64) -> Result<(), String> {
        self.signalled = true;
        self.units.kill(unit, limit_us)
    }
}

#[test]
fn kill_exits_1_behind_a_wait_the_standing_stop_refused_as_late_or_a_final_scan_it_refused() {
    let cycle = Cycle::new();
    let (base, dir) = (cycle.base(), cycle.dir());
    let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    let unit = super::super::cell::units::unit_name(base, 1);
    let (held, launched) = opened(dir);
    let now = Cell::new(0_u64);
    let run = |trail: &mut dyn FnMut()| {
        let units = Trailed {
            units: Signalled(vec![unit.clone()], true, launched.clone()),
            signalled: false,
            trail,
        };
        let (asked, mut out) = (Cell::new(false), Vec::new());
        let release = |_: &str, _: u64, _: &mut Vec<u8>| {
            asked.set(true);
            released_in(dir, Ok(()))
        };
        let custody = (Some(FIRST_BOOT), false);
        let mut clock = || Some(now.get());
        let own = || Ok(release);
        let exit = kill_run(base, &held, units, &mut clock, own, custody, &mut out);
        for stray in ["cell-start.x", "cell-open.x"] {
            if dir.join(stray).exists() {
                std::fs::remove_file(dir.join(stray)).unwrap();
            }
        }
        let line = tagged(&String::from_utf8(out).unwrap(), "KILL");
        (exit, asked.get(), line.is_some())
    };
    let limit_us = base.limit_s * 1_000_000;
    let rows = [
        run(&mut || ()),
        run(&mut || now.set(now.get() + limit_us)),
        run(&mut || std::fs::write(dir.join("cell-start.x"), b"").unwrap()),
        run(&mut || std::fs::write(dir.join("cell-open.x"), b"").unwrap()),
    ];
    assert_eq!(
        rows,
        [
            (0, true, true),
            (1, true, true),
            (1, true, true),
            (1, true, true)
        ],
        "each row signals a unit that ends and releases the device: the first inside the limit over a start \
         history that scans, the second with the listing behind the signal answered at the wait's limit, the \
         third and the fourth with an entry of no ordinal under the start records' prefix and under the open \
         records' prefix behind the signal"
    );
}

#[test]
fn kill_exits_1_under_the_boot_s_own_mark_where_another_holds_the_lifecycle_lock_past_the_limit() {
    let cycle = Cycle::new();
    let (base, dir) = (cycle.base(), cycle.dir());
    let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    taken(dir, 1, FIRST_BOOT, true).unwrap();
    let (directory, launched) = opened(dir);
    let unit = super::super::cell::units::unit_name(base, 1);
    let units = Signalled(vec![unit], true, launched);
    let held = commands::lifecycle(dir).unwrap();
    let mut now = 0;
    let mut stepped = || {
        now += 20_000_000;
        Some(now)
    };
    let (asked, mut out) = (Cell::new(false), Vec::new());
    let release = |_: &str, _: u64, _: &mut Vec<u8>| {
        asked.set(true);
        answered(dir, false)
    };
    let custody = (Some(FIRST_BOOT), true);
    let own = || Ok(release);
    let exit = kill_run(
        base,
        &directory,
        units,
        &mut stepped,
        own,
        custody,
        &mut out,
    );
    drop(held);
    let out = String::from_utf8(out).unwrap();
    let lines = (
        tagged(&out, "KILL").is_some(),
        tagged(&out, "CUSTODY").is_some(),
    );
    assert_eq!(
        (exit, asked.get(), lines),
        (1, false, (false, true)),
        "no unit took the signal while another held the lock, and no release ran: {out}"
    );
}

struct Stamped<F> {
    bytes: Vec<u8>,
    first: F,
}

impl<F: FnMut() -> std::io::Result<()>> std::io::Write for Stamped<F> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.bytes.is_empty() {
            (self.first)()?;
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn kill_writes_its_first_byte_behind_the_wait_and_the_release_in_the_order_kill_release_custody() {
    let cycle = Cycle::new();
    let (base, dir) = (cycle.base(), cycle.dir());
    let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    taken(dir, 1, FIRST_BOOT, true).unwrap();
    let unit = super::super::cell::units::unit_name(base, 1);
    let (listed, released) = (Cell::new(false), Cell::new(false));
    let (held, launched) = opened(dir);
    let run = |out: &mut dyn std::io::Write| {
        let units = Trailed {
            units: Signalled(vec![unit.clone()], true, launched.clone()),
            signalled: false,
            trail: || listed.set(true),
        };
        let release = |_: &str, _: u64, line: &mut Vec<u8>| {
            released.set(true);
            line.extend_from_slice(b"\nRELEASE {\"kernel_read\":\"Unopened\"}\n");
            answered(dir, false)
        };
        let custody = (Some(FIRST_BOOT), true);
        kill_run(
            base,
            &held,
            units,
            &mut clock_us,
            || Ok(release),
            custody,
            out,
        )
    };
    let mut plain = Vec::new();
    let exit = run(&mut plain);
    let text = String::from_utf8(plain).unwrap();
    let at = |tag: &str| text.find(&format!("\n{tag} "));
    let order = [at("KILL"), at("RELEASE"), at("CUSTODY")];
    assert!(
        exit == 0 && order.iter().all(Option::is_some) && order.is_sorted(),
        "an early tenure's kill under its boot's own mark exits 0 and prints KILL, RELEASE and CUSTODY in \
         that order: exit {exit}, {text}"
    );
    listed.set(false);
    released.set(false);
    let first = Cell::new(None);
    let mut stamped = Stamped {
        bytes: Vec::new(),
        first: || {
            first.set(Some((listed.get(), released.get())));
            Ok(())
        },
    };
    let stamped = (run(&mut stamped), stamped.bytes);
    assert_eq!(
        first.get(),
        Some((true, true)),
        "the writer's first write stands behind the listing that follows the signal and behind the release"
    );
    assert_eq!(
        stamped,
        (exit, text.into_bytes()),
        "the exit and the lines are those of a plain writer"
    );
    let mut shut = Stamped {
        bytes: Vec::new(),
        first: || Err(std::io::ErrorKind::BrokenPipe.into()),
    };
    assert_eq!(
        run(&mut shut),
        1,
        "a writer that refuses the lines is a cut under the boot's own mark"
    );
}

#[test]
fn kill_under_the_boot_s_own_mark_exits_0_behind_a_refused_release_and_1_where_no_release_ran() {
    let cycle = Cycle::new();
    let (base, dir) = (cycle.base(), cycle.dir());
    let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    taken(dir, 1, FIRST_BOOT, true).unwrap();
    let unit = super::super::cell::units::unit_name(base, 1);
    let (held, launched) = opened(dir);
    let left = Cell::new(None::<u32>);
    let run = |trail: &mut dyn FnMut()| {
        let units = Trailed {
            units: Signalled(vec![unit.clone()], true, launched.clone()),
            signalled: false,
            trail,
        };
        let (asked, mut out) = (Cell::new(false), Vec::new());
        let release = |_: &str, _: u64, _: &mut Vec<u8>| {
            asked.set(true);
            answered(dir, false)
        };
        let mut clock = || match left.get() {
            Some(0) => None,
            Some(readings) => {
                left.set(Some(readings - 1));
                clock_us()
            }
            None => clock_us(),
        };
        let custody = (Some(FIRST_BOOT), true);
        let own = || Ok(release);
        let exit = kill_run(base, &held, units, &mut clock, own, custody, &mut out);
        let told = tagged(&String::from_utf8(out).unwrap(), "CUSTODY");
        (exit, asked.get(), told)
    };
    let told =
        json!({"stop_mark": "this boot", "released": false, "next_bind": "the host's next boot"});
    let skipped =
        json!({"stop_mark": "this boot", "released": null, "next_bind": "the host's next boot"});
    let ran = run(&mut || ());
    let unwindowed = run(&mut || left.set(Some(1)));
    left.set(None);
    std::fs::remove_file(dir.join(super::super::cell::record::IDENTITY)).unwrap();
    let unidentified = run(&mut || ());
    assert_eq!(
        [ran, unwindowed, unidentified],
        [
            (0, true, Some(told)),
            (1, false, Some(skipped.clone())),
            (1, false, Some(skipped)),
        ],
        "each row signals a unit that ends under the boot's own mark: the first with a release that ran and \
         was refused under the mark, the second with a clock that gives the release's window no reading, the \
         third with no identity record; the line states a release that did not run as null"
    );
}

#[test]
fn kill_chooses_its_path_on_the_one_read_of_the_identity_record_under_the_lifecycle_lock() {
    let identity = super::super::cell::record::IDENTITY;
    let run = |cycle: &Cycle, live: bool, first: &mut dyn FnMut()| {
        let (base, dir) = (cycle.base(), cycle.dir());
        let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
        state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
        let unit = super::super::cell::units::unit_name(base, 1);
        let (held, launched) = opened(dir);
        let units = Trailed {
            units: Signalled(live.then_some(unit).into_iter().collect(), true, launched),
            signalled: false,
            trail: || std::fs::write(dir.join("cell-start.x"), b"").unwrap(),
        };
        let (asked, mut out) = (Cell::new(false), Vec::new());
        let release = |_: &str, _: u64, _: &mut Vec<u8>| {
            asked.set(true);
            released_in(dir, Ok(()))
        };
        let mut first = Some(first);
        let mut clock = || {
            if let Some(first) = first.take() {
                first();
            }
            clock_us()
        };
        let custody = (Some(FIRST_BOOT), false);
        let own = || Ok(release);
        let exit = kill_run(base, &held, units, &mut clock, own, custody, &mut out);
        (exit, asked.get(), out.is_empty())
    };
    let leaving = Cycle::new();
    let left = run(&leaving, false, &mut || {
        std::fs::remove_file(leaving.dir().join(identity)).unwrap();
    });
    let arriving = Cycle::new();
    let record = state::read(arriving.dir(), identity).unwrap().unwrap();
    std::fs::remove_file(arriving.dir().join(identity)).unwrap();
    let arrived = run(&arriving, true, &mut || {
        state::publish(arriving.dir(), identity, record.as_bytes()).unwrap();
    });
    assert_eq!(
        [left, arrived],
        [(2, false, true), (1, true, false)],
        "the clock's first reading stands ahead of the lifecycle lock. The first row removes the identity \
         record there with no live unit: the standing stop's exit 2. The second row publishes it there, \
         and the scan behind the signal refuses the start history: a cut"
    );
}

/// `kill` makes the standing stop's comparison on the one read of the identity record that it chooses its path
/// by, under the lifecycle lock: the mappings file's serial against that read. Each row runs that comparison
/// itself over a mappings file in the state directory, with a live unit and a release that notes the serial it
/// is handed. An identity record of another device than the mappings file records, one that stands and does
/// not read, and a mappings file that the stop of its kind refuses each exit 2 ahead of any signal and of the
/// call that returns the release; the second
/// row publishes an identity of another device behind that read, where a second read of the record would find
/// it and signal the unit. The fourth row publishes that identity behind a read of the record that the mappings
/// file names: the kill releases the serial it read and compared, and no other. Behind the record that the
/// mappings file names the unit takes the signal and the device is released, and a state directory with no
/// identity record takes the path of the unit wait, which runs no release.
#[test]
fn kill_exits_2_ahead_of_any_signal_where_its_one_read_of_the_identity_does_not_read_or_names_another_device_than_the_mappings_file()
 {
    use super::super::cell::binding::Record as Mappings;
    let identity = super::super::cell::record::IDENTITY;
    let run = |plant: &dyn Fn(&Cycle), arriving: bool| {
        let cycle = Cycle::new();
        let (base, dir) = (cycle.base(), cycle.dir());
        let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
        state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
        Mappings::sample().write(dir);
        plant(&cycle);
        let unit = super::super::cell::units::unit_name(base, 1);
        let (held, launched) = opened(dir);
        let units = Signalled(vec![unit], true, launched);
        let (asked, mut out) = (RefCell::new(None), Vec::new());
        let release = |serial: &str, _: u64, _: &mut Vec<u8>| {
            *asked.borrow_mut() = Some(serial.to_owned());
            released_in(dir, Ok(()))
        };
        let owned = Cell::new(false);
        let own = || {
            owned.set(true);
            if arriving {
                let other = super::super::cell::record::identity(base, OTHER_SERIAL, "nvme1n1");
                state::publish(dir, identity, other.as_bytes()).unwrap();
            }
            Ok(release)
        };
        let custody = (Some(FIRST_BOOT), false);
        let exit = kill_run(base, &held, units, &mut clock_us, own, custody, &mut out);
        let killed = tagged(&String::from_utf8(out).unwrap(), "KILL").is_some();
        (exit, killed, asked.into_inner(), owned.get())
    };
    let foreign = |cycle: &Cycle| {
        let other = super::super::cell::record::identity(cycle.base(), OTHER_SERIAL, "nvme1n1");
        state::publish(cycle.dir(), identity, other.as_bytes()).unwrap();
    };
    let unread = |cycle: &Cycle| state::publish(cycle.dir(), identity, b"{").unwrap();
    let refused = |cycle: &Cycle| {
        Mappings::sample()
            .restored_to("vfio-pci")
            .write(cycle.dir());
    };
    let absent = |cycle: &Cycle| {
        std::fs::remove_file(cycle.dir().join(identity)).unwrap();
        assert_eq!(
            super::super::cell::exercise::identity_serial(cycle.dir(), cycle.base()),
            Err(NO_IDENTITY.to_owned()),
            "the constant is the cell's answer for a state directory with no identity record"
        );
    };
    let sample = crate::bind::mappings_tests::sample(None).nvme;
    let serial = sample.map(|nvme| nvme.serial);
    assert_eq!(
        [
            run(&foreign, false),
            run(&unread, true),
            run(&refused, false),
            run(&|_| (), true),
            run(&|_| (), false),
            run(&absent, false),
        ],
        [
            (2, false, None, false),
            (2, false, None, false),
            (2, false, None, false),
            (0, true, serial.clone(), true),
            (0, true, serial, true),
            (1, true, None, true),
        ],
        "an identity of another device than the mappings file records, an identity that does not read \
         while one of another device arrives behind that read, and a mappings file of another original \
         driver, which the stop of its kind refuses: exit 2 with no signal and no release, ahead of the \
         call that returns the release, which did not run. The identity \
         that the mappings file names, with one of another device arriving behind the read and with \
         none: the kill, and the release of the serial that was read and compared. No identity record: \
         the signal and a cut with no release, as before"
    );
}

/// A serial that the sample mappings file does not record.
const OTHER_SERIAL: &str = "vol0123456789abcdef9";

/// `kill_command` reads its base once, at its start, and uses that base throughout: the stop of its kind, which
/// runs ahead of the lifecycle lock and reads the identity itself, takes it, and `own`, which `kill_run` calls
/// under that lock, resolves no path and reads no identity record. The command reads the host, and the one
/// case that runs it is ignored outside a cell, so its source holds the order.
#[test]
fn the_kill_command_uses_the_base_it_admitted_at_its_start_and_resolves_no_path_under_the_lifecycle_lock()
 {
    let source = include_str!("crash.rs");
    let body = &source[source.find("\npub(crate) fn kill_command(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let factory = body
        .find("let own = || {")
        .expect("the factory of the release");
    let (ahead, own) = body.split_at(factory);
    assert_eq!(
        (
            ahead.matches("Reader(var)").count(),
            ahead.matches("Reader(var).stop_base()").count()
        ),
        (1, 1),
        "the one read of the base, ahead of the hold: {ahead}"
    );
    let stop =
        "|base: &Base| commands::ebs_stop(base, Binder::new(Host::system(), base.state.clone()));";
    assert_eq!(ahead.matches(stop).count(), 1, "{ahead}");
    for resolved in ["Reader(", "stop_base", "var", "placed"] {
        assert_eq!(own.matches(resolved).count(), 0, "{resolved}: {own}");
    }
    assert_eq!(
        own.matches("Binder::new(Host::system(), base.state.clone())")
            .count(),
        1,
        "the binder of the release stands on the held directory: {own}"
    );
    assert_eq!(
        (
            ahead.matches("stop(&base)?;").count(),
            own.matches("stop(").count()
        ),
        (1, 0),
        "the stop of the kind, which reads the identity itself, runs ahead of the lock alone"
    );
    assert!(!own.contains("identity_serial"), "{own}");
}

/// The stop mark exception holds for the release's own refusal under this boot's stop mark alone: the release's
/// word and the cell's refusal of a mark of this boot, by itself or with the diagnostic of the bound node behind
/// it, and with no other text behind it. A refusal for another cause is a cut, also where it holds the mark's
/// text elsewhere or lacks the release's word, and a release that answered that the device is released beside
/// this boot's mark waives no mark: the mark is the cut. Where an IOMMU is allowed the exception does not
/// hold, and the same refusal is a cut with no `CUSTODY` line. The last row is the
/// order of the two reads: one read error ends the release's read of the mark and `kill`'s own, and the mark
/// holds this boot's id at the read behind them. The two error texts match, and the kill is a cut all the same.
#[test]
fn kill_takes_a_release_as_refused_under_the_boot_s_own_mark_by_the_mark_s_own_refusal_and_by_no_other_text()
 {
    let cycle = Cycle::new();
    let (base, dir) = (cycle.base(), cycle.dir());
    let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    taken(dir, 1, FIRST_BOOT, true).unwrap();
    let marked = |dir: &Path| super::super::cell::measure::marked(dir, FIRST_BOOT);
    assert_eq!(
        marked(dir),
        Err(UNPROVEN_STOP.to_owned()),
        "the constant is the cell's refusal of a stop mark that holds this boot's id"
    );
    let unit = super::super::cell::units::unit_name(base, 1);
    let (held, launched) = opened(dir);
    let run_under = |answer: Result<(), String>, no_iommu: bool| {
        let units = Signalled(vec![unit.clone()], true, launched.clone());
        let mut out = Vec::new();
        let release = |_: &str, _: u64, _: &mut Vec<u8>| released_in(dir, answer);
        let custody = (Some(FIRST_BOOT), no_iommu);
        let own = || Ok(release);
        let exit = kill_run(base, &held, units, &mut clock_us, own, custody, &mut out);
        let told = tagged(&String::from_utf8(out).unwrap(), "CUSTODY");
        (exit, told.map(|told| told["released"].clone()))
    };
    let run = |answer: Result<(), String>| run_under(answer, true);
    let own = format!("release: {UNPROVEN_STOP}");
    assert_eq!(
        run_under(Err(own.clone()), false),
        (1, None),
        "where an IOMMU is allowed the exception does not hold: the release's refusal under this boot's \
         mark and the mark are cuts, and no `CUSTODY` line stands"
    );
    // The refusal with the diagnostic of the bound node behind it, as the cell's settlement joins the two for a
    // refused release whose block node does not return inside the limit.
    let mut passed = || Some(u64::MAX);
    let step = super::super::cell::commands::Settle::Refuse(own.clone());
    let unasked = || unreachable!("a refused settlement asks for no release");
    let (_, bound) = commands::settled_by(step, unasked, || None, (&mut passed, 0));
    let bound = bound.expect_err("the settlement hands the refusal on");
    assert_eq!(
        bound,
        format!("{own}{NODE_LATE}"),
        "the settlement's refusal with its diagnostic, which the constant holds with its separator"
    );
    // The release's word: each release of the cell hands the mark's refusal on behind it.
    let worded = "marked(&state, &boot).map_err(|blocked| format!(\"release: {blocked}\"))";
    let releases = [
        include_str!("../cell/binding.rs"),
        include_str!("../cell/binding_start.rs"),
        include_str!("../cell/binding/kinds.rs"),
    ];
    assert!(
        releases.iter().all(|source| source.contains(worded)),
        "each release of the cell refuses under the stop mark in the mark's own words behind `release: `"
    );
    let rows = [
        (
            own.clone(),
            0,
            "the release's refusal under this boot's mark",
        ),
        (
            bound,
            0,
            "that refusal with the diagnostic of the bound node behind it",
        ),
        (
            "release: the mappings file: absent".to_owned(),
            1,
            "a release that was refused for an unrelated cause",
        ),
        (
            format!("release: the admitted serial: {UNPROVEN_STOP}"),
            1,
            "another refusal that holds the mark's text behind its own cause",
        ),
        (
            format!("{own} and a further cause"),
            1,
            "the mark's text with more than a diagnostic behind it",
        ),
        (
            format!("{own}; the mappings file: absent"),
            1,
            "the mark's text with another cause than the bound node's diagnostic behind the separator",
        ),
        (
            format!("{own}; "),
            1,
            "the mark's text with the separator and no diagnostic behind it",
        ),
        (
            UNPROVEN_STOP.to_owned(),
            1,
            "the mark's text with no word of the release ahead of it",
        ),
        (
            format!("{UNPROVEN_STOP}{NODE_LATE}"),
            1,
            "the mark's text and the diagnostic of the bound node with no word of the release ahead of them",
        ),
    ];
    for (refusal, exit, row) in rows {
        assert_eq!(run(Err(refusal)), (exit, Some(json!(false))), "{row}");
    }
    assert_eq!(
        run(Ok(())),
        (1, Some(json!(true))),
        "a release that answered that the device is released beside this boot's mark: no release was \
         refused under the mark, so the mark stands as a cut, and `CUSTODY` states the release as it answered"
    );
    // The same release where the mark arrives between the kill's two reads of it: the read through `marked`
    // found none, and the mark that the read behind it finds is a cut all the same.
    let mark = dir.join("cell-unstopped");
    std::fs::remove_file(&mark).unwrap();
    let placed = mark.clone();
    let arriving = move || std::fs::write(&placed, FIRST_BOOT).unwrap();
    MARKED.with(|hook| *hook.borrow_mut() = Some(Box::new(arriving)));
    let late = run(Ok(()));
    MARKED.with(|hook| hook.borrow_mut().take());
    assert_eq!(
        (late, marked(dir)),
        ((1, Some(json!(true))), Err(UNPROVEN_STOP.to_owned())),
        "a mark of this boot that the kill's second read alone finds, beside a release that was not refused \
         under it, is a cut"
    );
    std::fs::remove_file(&mark).unwrap();
    std::fs::create_dir(&mark).unwrap();
    let unread = marked(dir).expect_err("a stop mark that is no regular file");
    assert_ne!(unread, UNPROVEN_STOP, "the read's own error");
    let arriving = move || {
        std::fs::remove_dir(&mark).unwrap();
        std::fs::write(&mark, FIRST_BOOT).unwrap();
    };
    MARKED.with(|hook| *hook.borrow_mut() = Some(Box::new(arriving)));
    let cut = run(Err(format!("release: {unread}")));
    MARKED.with(|hook| hook.borrow_mut().take());
    assert_eq!(
        (cut, marked(dir)),
        ((1, Some(json!(false))), Err(UNPROVEN_STOP.to_owned())),
        "one read error of the release and of the kill's read of the mark, and this boot's id at the read \
         behind them: no release was refused under the mark, so the kill is a cut"
    );
}

/// `kill` reads the stop mark twice through the cell's typed read, with the thread's hook between the two
/// reads. Beside a release that answered that the device is released, no mark at either read is no cut, and a
/// mark that arrives between the reads and does not read at the second is a cut: that read failed, and the
/// mark is no absent one. Beside a release that was refused under this boot's mark, a first read that returned
/// the mark's own refusal, and one that found no mark, is no cut, and a first read that failed for another
/// cause stays one.
#[test]
fn kill_takes_a_stop_mark_that_does_not_read_at_one_of_its_two_reads_as_a_failed_read_and_no_absent_mark()
 {
    let cycle = Cycle::new();
    let (base, dir) = (cycle.base(), cycle.dir());
    let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    let unit = super::super::cell::units::unit_name(base, 1);
    let (held, launched) = opened(dir);
    let mark = dir.join("cell-unstopped");
    // One kill over the mark as `ahead` leaves it, with `between` run between the kill's two reads of the mark:
    // its exit and what `CUSTODY` states of the release. The mark's name is free again behind each kill.
    let run = |answer: Result<(), String>, ahead: fn(&Path), between: fn(&Path)| {
        ahead(&mark);
        let units = Signalled(vec![unit.clone()], true, launched.clone());
        let mut out = Vec::new();
        let release = |_: &str, _: u64, _: &mut Vec<u8>| released_in(dir, answer);
        let custody = (Some(FIRST_BOOT), true);
        let own = || Ok(release);
        let placed = mark.clone();
        MARKED.with(|hook| *hook.borrow_mut() = Some(Box::new(move || between(&placed))));
        let exit = kill_run(base, &held, units, &mut clock_us, own, custody, &mut out);
        MARKED.with(|hook| hook.borrow_mut().take());
        match mark.is_dir() {
            true => std::fs::remove_dir(&mark).unwrap(),
            false => std::fs::remove_file(&mark).unwrap_or(()),
        }
        let told = tagged(&String::from_utf8(out).unwrap(), "CUSTODY");
        (exit, told.map(|told| told["released"].clone()))
    };
    let none: fn(&Path) = |_| ();
    let of_this_boot: fn(&Path) = |mark| std::fs::write(mark, FIRST_BOOT).unwrap();
    let no_file: fn(&Path) = |mark| std::fs::create_dir(mark).unwrap();
    let of_no_boot: fn(&Path) = |mark| std::fs::write(mark, "no boot's id").unwrap();
    let file_again: fn(&Path) = |mark| {
        std::fs::remove_dir(mark).unwrap();
        std::fs::write(mark, FIRST_BOOT).unwrap();
    };
    let under = || Err(format!("release: {UNPROVEN_STOP}"));
    let rows = [
        (
            (Ok(()), none, none),
            (0, None),
            "no mark at either read beside a release that answered that the device is released",
        ),
        (
            (Ok(()), none, no_file),
            (1, None),
            "a mark that arrives between the reads and is no regular file, beside that release: the second \
             read failed, and the mark is no absent one",
        ),
        (
            (Ok(()), none, of_no_boot),
            (1, None),
            "a mark that arrives between the reads and holds no boot's id, beside that release",
        ),
        (
            (under(), of_this_boot, none),
            (0, Some(json!(false))),
            "this boot's mark at both reads beside a release that was refused under it: the first read's \
             error is the mark's own refusal",
        ),
        (
            (under(), none, of_this_boot),
            (0, Some(json!(false))),
            "this boot's mark at the second read alone beside that refusal",
        ),
        (
            (under(), no_file, file_again),
            (1, Some(json!(false))),
            "a first read that failed for another cause than this boot's mark, beside that refusal: the \
             read's error stays a cut",
        ),
    ];
    for ((answer, ahead, between), expected, row) in rows {
        assert_eq!(run(answer, ahead, between), expected, "{row}");
    }
}

#[test]
fn kill_that_read_no_identity_holds_its_lifecycle_lock_through_the_wait_and_runs_no_release_behind_an_identity_that_arrives_there()
 {
    let identity = super::super::cell::record::IDENTITY;
    let run = |(arriving, live, marked): (bool, bool, bool)| {
        let cycle = Cycle::new();
        let (base, dir) = (cycle.base(), cycle.dir());
        let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
        state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
        if marked {
            taken(dir, 1, FIRST_BOOT, true).unwrap();
        }
        let record = state::read(dir, identity).unwrap().unwrap();
        std::fs::remove_file(dir.join(identity)).unwrap();
        let (locked, behind) = (Cell::new(false), RefCell::new(Vec::new()));
        let probe = |listing: bool| {
            let busy = match commands::lifecycle(dir) {
                Ok(_) => false,
                Err(error) => {
                    assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
                    true
                }
            };
            if locked.get() {
                if arriving && behind.borrow().is_empty() {
                    state::publish(dir, identity, record.as_bytes()).unwrap();
                }
                behind.borrow_mut().push((listing, busy));
            }
            locked.set(locked.get() || busy);
        };
        let unit = super::super::cell::units::unit_name(base, 1);
        let (held, launched) = opened(dir);
        let units = Trailed {
            units: Signalled(live.then_some(unit).into_iter().collect(), true, launched),
            signalled: true,
            trail: || probe(true),
        };
        let (releases, mut out) = (Cell::new(0_u32), Vec::new());
        let release = |_: &str, _: u64, _: &mut Vec<u8>| {
            releases.set(releases.get() + 1);
            released_in(dir, Ok(()))
        };
        let mut clock = || {
            probe(false);
            clock_us()
        };
        let custody = (Some(FIRST_BOOT), false);
        let own = || Ok(release);
        let exit = kill_run(base, &held, units, &mut clock, own, custody, &mut out);
        assert_eq!(
            super::super::cell::exercise::identity_serial(dir, base).is_ok(),
            arriving,
            "the record that arrives is the cycle's identity, which a second read would admit"
        );
        let behind = behind.into_inner();
        let held =
            behind.iter().any(|(listing, _)| *listing) && behind.iter().all(|(_, busy)| *busy);
        let line = tagged(&String::from_utf8(out).unwrap(), "KILL");
        (exit, releases.get(), held, line.is_some())
    };
    let rows = [
        run((true, true, false)),
        run((true, false, false)),
        run((false, true, false)),
        run((false, false, true)),
    ];
    assert_eq!(
        rows,
        [
            (1, 0, true, true),
            (2, 0, true, false),
            (1, 0, true, true),
            (1, 0, true, false)
        ],
        "each row removes the identity record ahead of the kill, and reads the lifecycle lock as a start \
         does at each clock reading and each unit listing behind the reading that first finds the lock \
         held: the lock reads busy at each, a listing among them, and no release runs. The first two rows \
         publish the cycle's identity at the first of those readings, behind the one read that found \
         none: with a live unit that ends a cut, with no live unit the exit 2. The last two rows publish \
         none: a signalled unit is a cut, and so is no unit under a custody mark of this boot"
    );
}

/// `kill` signals a listed unit only where the unit's environment states the state directory the kill holds, as
/// the standing stop ends one. A unit of the cycle's names that states another directory, or none, takes no
/// signal and cuts the kill.
#[test]
fn kill_signals_a_unit_launched_over_the_state_directory_it_holds_and_no_unit_of_another() {
    let (cycle, other) = (Cycle::new(), Cycle::new());
    let (base, dir) = (cycle.base(), cycle.dir());
    let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    let unit = super::super::cell::units::unit_name(base, 1);
    let (held, here) = opened(dir);
    let (_, elsewhere) = opened(other.dir());
    let unstated = format!("KESTRIKE_CELL_STATE={}\n", dir.display());
    let run = |environment: &str| {
        let trailed = Cell::new(false);
        let units = Trailed {
            units: Signalled(vec![unit.clone()], true, environment.to_owned()),
            signalled: false,
            trail: || trailed.set(true),
        };
        let (releases, mut out) = (Cell::new(0_u32), Vec::new());
        let release = |_: &str, _: u64, _: &mut Vec<u8>| {
            releases.set(releases.get() + 1);
            released_in(dir, Ok(()))
        };
        let custody = (Some(FIRST_BOOT), false);
        let own = || Ok(release);
        let exit = kill_run(base, &held, units, &mut clock_us, own, custody, &mut out);
        let line = tagged(&String::from_utf8(out).unwrap(), "KILL");
        (exit, trailed.get(), line.is_some(), releases.get())
    };
    assert_eq!(
        [run(&here), run(&elsewhere), run(&unstated)],
        [
            (0, true, true, 1),
            (1, false, false, 1),
            (1, false, false, 1)
        ],
        "each row lists one live unit of the cycle's names. The first states the launch of a start over the \
         held state directory: it takes the signal, a listing follows the signal and the kill exits 0. The \
         second states the launch of a start over another state directory and the third states no launch: \
         neither takes a signal, no listing follows one, and the kill is a cut behind the standing release"
    );
}

/// While another command holds the lifecycle lock, `kill` waits as the standing stop does: it reads no kind,
/// lists no unit and signals none. Each of those stands under the kill's own lock, and a kind that is refused
/// there ends the kill with exit 2 ahead of its first listing.
#[test]
fn kill_behind_a_lifecycle_lock_that_another_command_frees_reads_its_kind_and_signals_under_its_own_lock()
 {
    let cycle = Cycle::new();
    let (base, dir) = (cycle.base(), cycle.dir());
    let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    let unit = super::super::cell::units::unit_name(base, 1);
    let (held, launched) = opened(dir);
    let run = |refused: bool| {
        let other = RefCell::new(Some(
            super::super::io2::tenure_tests::lifecycle_once_free(dir).unwrap(),
        ));
        let (readings, steps) = (Cell::new(0_u32), RefCell::new(Vec::new()));
        let step = |name: &'static str| {
            let kept = other.borrow().is_some();
            let busy = match commands::lifecycle(dir) {
                Ok(_) => false,
                Err(error) => {
                    assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
                    true
                }
            };
            steps.borrow_mut().push((name, kept, busy));
        };
        let units = Trailed {
            units: Signalled(vec![unit.clone()], true, launched.clone()),
            signalled: true,
            trail: || step("listing"),
        };
        let mut clock = || {
            readings.set(readings.get() + 1);
            if readings.get() == 4 {
                other.borrow_mut().take();
            }
            clock_us()
        };
        let mut out = Vec::new();
        let release = |_: &str, _: u64, _: &mut Vec<u8>| {
            step("release");
            released_in(dir, Ok(()))
        };
        let own = || {
            step("kind");
            match refused {
                true => Err("the kind's standing record".to_owned()),
                false => Ok(release),
            }
        };
        let custody = (Some(FIRST_BOOT), false);
        let exit = kill_run(base, &held, units, &mut clock, own, custody, &mut out);
        let line = tagged(&String::from_utf8(out).unwrap(), "KILL");
        (exit, line.is_some(), steps.into_inner())
    };
    let under = |name: &'static str| (name, false, true);
    let whole = ["kind", "listing", "listing", "release"].map(under);
    assert_eq!(
        [run(false), run(true)],
        [(0, true, whole.to_vec()), (2, false, vec![under("kind")])],
        "another command holds the lifecycle lock until the clock's fourth reading, behind two tries of the \
         kill that found it held. Each step is noted with whether that command still held its lock and \
         whether a try of the lock as a start makes it found it held: the kind is read, each listing is \
         made and the release runs with that command's lock freed and the kill's own held. The first row \
         signals the unit and exits 0; the second row's kind is refused under the lock, and the kill exits \
         2 with no listing and no line"
    );
}

/// `kill` reads the identity record and the start history of the state directory it holds, whatever directory
/// its base's state path names.
#[test]
fn kill_reads_the_records_of_the_state_directory_it_holds_where_its_state_path_names_another() {
    let (cycle, other) = (Cycle::new(), Cycle::new());
    let (base, dir) = (cycle.base(), cycle.dir());
    let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    std::fs::remove_file(other.dir().join(super::super::cell::record::IDENTITY)).unwrap();
    let moved = Base {
        state: other.dir().to_path_buf(),
        ..base.clone()
    };
    let unit = super::super::cell::units::unit_name(base, 1);
    let (held, launched) = opened(dir);
    let units = Signalled(vec![unit], true, launched);
    let (releases, mut out) = (Cell::new(0_u32), Vec::new());
    // The stand-in released over the directory the kill holds, as the standing release does over the pinned path.
    let release = |_: &str, _: u64, _: &mut Vec<u8>| {
        releases.set(releases.get() + 1);
        released_in(dir, Ok(()))
    };
    let custody = (Some(FIRST_BOOT), false);
    let own = || Ok(release);
    let exit = kill_run(&moved, &held, units, &mut clock_us, own, custody, &mut out);
    let line = tagged(&String::from_utf8(out).unwrap(), "KILL");
    assert_eq!(
        (exit, line.is_some(), releases.get()),
        (0, true, 1),
        "the base's state path names a directory with no identity record and no start record. The kill \
         reads the identity and the start history of the directory it holds, signals the unit launched \
         over that directory and releases the device once"
    );
}

/// `kill` hands the directory that its release's settle step admitted under the owner lock to the standing
/// stop's comparison with the directory the kill holds.
#[test]
fn kill_exits_1_behind_a_release_whose_settle_step_admitted_another_directory_than_the_kill_holds()
{
    let (cycle, other) = (Cycle::new(), Cycle::new());
    let (base, dir) = (cycle.base(), cycle.dir());
    let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    let unit = super::super::cell::units::unit_name(base, 1);
    let (held, launched) = opened(dir);
    // One kill of the cycle's unit whose release frees the device and answers with `admitted`: its exit, the
    // count of releases, and whether it printed the `KILL` line and the release's `RELEASE` line.
    let run = |admitted: Option<(u64, u64)>| {
        let units = Signalled(vec![unit.clone()], true, launched.clone());
        let (releases, mut out) = (Cell::new(0_u32), Vec::new());
        let release = |_: &str, _: u64, line: &mut Vec<u8>| {
            releases.set(releases.get() + 1);
            line.extend_from_slice(b"RELEASE {\"kernel_read\":\"ok\"}\n");
            (Ok(()), admitted)
        };
        let custody = (Some(FIRST_BOOT), false);
        let own = || Ok(release);
        let exit = kill_run(base, &held, units, &mut clock_us, own, custody, &mut out);
        let out = String::from_utf8(out).unwrap();
        let lines = ["KILL", "RELEASE"].map(|tag| tagged(&out, tag).is_some());
        (exit, releases.get(), lines)
    };
    let (own, another) = (
        released_in(dir, Ok(())).1,
        released_in(other.dir(), Ok(())).1,
    );
    assert!(
        own.is_some() && another.is_some() && own != another,
        "premise: the two state directories differ in device or inode"
    );
    assert_eq!(
        [run(own), run(None), run(another)],
        [
            (0, 1, [true, true]),
            (0, 1, [true, true]),
            (1, 1, [true, true])
        ],
        "each row signals the unit, releases the device once and prints both lines. A settle step that \
         admitted the directory the kill holds, and one that admitted none, pass; one that admitted another \
         directory is a cut behind the release that ran"
    );
}

mod ceiling;
mod pass;
mod point;
