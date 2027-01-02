//! A handoff that lands, over two simulated rigs of one medium: the first host's tenure under the command `handoff`, and
//! behind its end the second host's start over a copy of the store.
//!
//! The simulated device belongs to one thread, so the two tenures run on it one behind the other, as they do on the pair.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;

use super::super::super::cell::channel::{Call, Replied, Reply};
use super::super::super::cell::commands::{PATTERN, admitted_workload, own_euid};
use super::super::super::cell::exercise::{
    Ended, Exercise, caused_end_record, end_record, ending, ending_stated, last_start, opening,
    pending_end_record, record_name, start_record,
};
use super::super::super::cell::inputs::{Base, Launch, Reader};
use super::super::super::cell::ledger::{Book, LEDGER, Ledger, Line};
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::ops::{Op, Request};
use super::super::super::cell::owner::Opened;
use super::super::super::cell::rules::{Arm, Event};
use super::super::super::cell::said::{Deferred, waiting};
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::super::cell::units::{Live, Stopped as Ceased, Units, stop_exit, unit_name};
use super::super::commands::{self, ended_clean};
use super::super::crash::{Timing, filled};
use super::super::crash_tests::{Cycle, Hosting, fill, tagged, tenure_as, untouched};
use super::super::instants::{Given, line, recorded};
use super::super::owner::Tenured;
use super::super::owner_tests::{Doubled, rig, shape, shard_record};
use super::super::sizing;
use super::super::successor;
use super::super::successor_tests::{copied, laid};
use super::acts_tests::{self, STANDBY, enrolled, waits};
use super::check::{self, Connect, remote, unfilled, worded};
use super::commands::{Seams, Stored, alone, stored, transfer};
use super::faults::Instant;
use super::limits;
use super::records::{ASK, Ask, HANDOFF, Handoff, Of, Row, rows_sha256};
use super::standby;
use super::tenure::{arming, next_start, requests, standing, turned, withdrew};
use crate::bind::DeviceKind;
use crate::failover::records::{NamedCheckpoint, ShardRecord, StatedLimits};
use crate::host::lane::{LANE_HOOK, LaneHook, PASS_HOOK, PassHook, Point};
use crate::storage::device::kind_block_write;
use crate::storage::device::sim::Media;
use crate::storage::owner_fixture::TestPlatform;

/// The first host's one unit, which the service manager lists until the flag is raised.
pub(super) struct Unit<'g>(pub(super) String, pub(super) &'g AtomicBool);

impl Units for Unit<'_> {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        let live = Live {
            unit: self.0.clone(),
            state: Some("active".to_owned()),
            named: true,
        };
        Ok((!self.1.load(Ordering::Acquire))
            .then_some(live)
            .into_iter()
            .collect())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Ceased, String> {
        panic!("the command stops {unit}")
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        panic!("the command reads no unit's environment")
    }
}

/// A boot id that no mark of a case names unless it says so.
pub(super) const BOOT: &str = "11111111-1111-4111-8111-111111111111";

/// Writes the end record of the start 1 as the owner's command writes it behind `tenured`.
fn ends(exercise: &Exercise, tenured: &Tenured) {
    let base = &exercise.base;
    let clean = ended_clean(tenured) && tenured.stopped == Stopped::Clean;
    let caused = (tenured.ended.as_deref()).and_then(|why| caused_end_record(base, 1, why));
    let line = match (clean, caused) {
        (true, _) => end_record(base, 1, Ended::Clean),
        (false, Some(caused)) => caused,
        (false, None) => end_record(base, 1, Ended::Failed),
    };
    state::publish(&base.state, &record_name("end", 1), line.as_bytes()).unwrap();
}

fn ledger(exercise: &Exercise) -> Ledger {
    let opened = Book::open(&exercise.base.state, &exercise.header()).unwrap();
    opened.expect("the cycle's ledger").0
}

/// What the first host's part left. `sibling` is what `check` answered while this host still served, and `beside` the
/// ledger's own refusal of a second writer while the ask stood.
pub(super) struct Former {
    pub(super) cycle: Cycle,
    pub(super) tenured: Tenured,
    sibling: (i32, Option<Value>),
    pub(super) ran: (i32, String),
    beside: Option<String>,
    pub(super) rows: Ledger,
    gone: bool,
    pub(super) media: Media,
}

/// The first host serves and fills, and `handoff` asks its owner for the transfer. The owner's thread stands still from
/// the ask on until a second `fill` ended and the command found no record of the owner. Without `threaded` the command
/// then stands still in its turn, right behind that read, until the owner's unit is gone. The owner's command writes its
/// end record late, and the unit goes later still. A faulted owner's release of the device takes the mappings record away,
/// as the binding does. The case's own lock holds the state directory throughout, so the owner's thread reads the store for
/// the command.
pub(super) fn handed_over(doubled: &mut Doubled, threaded: bool, fault: Option<Instant>) -> Former {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let [tried, gone, looked] = [const { AtomicBool::new(false) }; 3];
    let (exercise, lock) = (&cycle.exercise, &cycle.setup.lock);
    let dir: &Path = cycle.dir();
    let ask = dir.join(record_name(ASK, 1));
    let turn = || {
        if ask.exists() && !tried.load(Ordering::Acquire) {
            assert!(waits(|| tried.load(Ordering::Acquire)), "the second fill");
        }
    };
    let given = Given::default();
    let left = Mutex::new(Err("the tenure runs".to_owned()));
    let store = |_: &Path| unlocked(left.lock().unwrap().clone());
    let found = |record: Option<bool>| {
        let Some(record) = record else { return };
        if !looked.swap(true, Ordering::AcqRel) {
            assert!(!record, "the owner stands still until the command looked");
            let over = threaded || waits(|| gone.load(Ordering::Acquire));
            assert!(over, "the unit's end");
        }
    };
    let commands = |_: &AtomicBool| {
        assert_eq!(fill(exercise, &given), (0, String::new()));
        let (sibling, rows) = (checked(exercise, None), ledger(exercise));
        std::thread::scope(|threads| {
            let asking = threads.spawn(|| {
                let mut out = Vec::new();
                let mut unit = Unit(unit_name(&exercise.base, 1), &gone);
                let exit = transfer(
                    exercise,
                    (own_euid(), STANDBY, fault),
                    (&mut unit, &store, &found, &ending_stated),
                    (&mut clock_us, &mut |pause| std::thread::sleep(pause)),
                    &mut out,
                );
                let ended = gone.load(Ordering::Acquire);
                ((exit, String::from_utf8(out).unwrap()), ended)
            });
            let asked = waits(|| ask.exists() || asking.is_finished());
            assert!(asked, "the command asks");
            let beside = Book::open(dir, &exercise.header()).err();
            let (filled, _) = fill(exercise, &given);
            assert_ne!(filled, 0, "a fill beside the ask");
            assert!(waits(|| looked.load(Ordering::Acquire)), "the first look");
            tried.store(true, Ordering::Release);
            let (ran, ended) = asking.join().unwrap();
            (sibling, rows, ran, beside, ended)
        })
    };
    let ended = |tenured: &Tenured| {
        std::thread::sleep(Duration::from_millis(100));
        if fault.is_some() {
            std::fs::remove_file(dir.join("mappings")).unwrap();
        }
        *left.lock().unwrap() = stored(lock, fault.map(|_| Some(BOOT)));
        ends(exercise, tenured);
        std::thread::sleep(Duration::from_millis(100));
        gone.store(true, Ordering::Release);
    };
    let hosting = Hosting {
        turn: &turn,
        ended: Some(&ended),
        threaded,
        ..Hosting::OWN
    };
    let _armed = arming(cycle.base(), 1, acts_tests::limits(&cycle));
    let rigs = (&mut rig, &mut *doubled);
    let (tenured, (sibling, rows, ran, beside, gone), _) =
        tenure_as(&cycle, rigs, (1, &given), untouched(), &hosting, commands);
    let media = Rc::clone(&rig.media);
    drop(rig);
    Former {
        cycle,
        tenured,
        sibling,
        ran,
        beside,
        rows,
        gone,
        media,
    }
}

/// A read of the store with nothing held beside it: the case's own lock holds the state directory.
fn unlocked(read: Result<ShardRecord, String>) -> Result<Stored, String> {
    Ok((read?, Box::new(())))
}

/// Puts `end` at the name of the end record of `cycle`, or takes that record away, and the owner's record of the handoff
/// back to one that states no end of it.
pub(super) fn unended(cycle: &Cycle, end: Option<&str>) {
    let name = record_name("end", 1);
    match end {
        Some(end) => state::publish(cycle.dir(), &name, end.as_bytes()).unwrap(),
        None => std::fs::remove_file(cycle.dir().join(name)).unwrap(),
    }
    let own = recorded::<Handoff>(cycle.dir(), HANDOFF, 1, cycle.base()).unwrap();
    if let Some(own) = own {
        let own = line(&Handoff { left: None, ..own });
        state::publish(cycle.dir(), &record_name(HANDOFF, 1), own.as_bytes()).unwrap();
    }
}

/// The fault that [`asked_by`] asks for, whether the unit has gone, and what runs behind the open that the command accepted.
type Asked<'a> = (Option<Instant>, &'a AtomicBool, &'a dyn Fn());

/// `handoff` asked over the records of `cycle` as they stand, with the ask taken away: its exit, and whether it printed.
/// The unit is listed until it has gone.
fn asked_by(
    cycle: &Cycle,
    (fault, gone, accepted): Asked<'_>,
    store: &dyn Fn(&Path) -> Result<Stored, String>,
    timing: Timing<'_>,
) -> (i32, bool) {
    let _ = std::fs::remove_file(cycle.dir().join(record_name(ASK, 1)));
    let mut unit = Unit(unit_name(cycle.base(), 1), gone);
    let by = (own_euid(), STANDBY, fault);
    let mut out = Vec::new();
    let looked = |record: Option<bool>| {
        if record.is_none() {
            accepted();
        }
    };
    let seams: Seams<'_> = (&mut unit, store, &looked, &ending_stated);
    let exit = transfer(&cycle.exercise, by, seams, timing, &mut out);
    (exit, !out.is_empty())
}

/// `handoff` asked once more over the records of `cycle`, whose unit is gone, with `end` as the end record: its exit, and
/// whether it printed. The owner's record states no end of the handoff ahead of it. Every record is final, so the command
/// waits for none.
pub(super) fn again(
    cycle: &Cycle,
    end: Option<&str>,
    fault: Option<Instant>,
    store: &dyn Fn(&Path) -> Result<Stored, String>,
) -> (i32, bool) {
    unended(cycle, end);
    repeated(cycle, fault, store)
}

/// [`again`] over the records as they stand, with the ask taken away.
pub(super) fn repeated(
    cycle: &Cycle,
    fault: Option<Instant>,
    store: &dyn Fn(&Path) -> Result<Stored, String>,
) -> (i32, bool) {
    let timing: Timing<'_> = (&mut clock_us, &mut |_| panic!("a wait behind a gone unit"));
    let by: Asked<'_> = (fault, &AtomicBool::new(true), &|| ());
    asked_by(cycle, by, store, timing)
}

/// `handoff` asked once more while the unit of `cycle` lives. No end record stands at its first look. `other` stands at the
/// second, and the owner's own end, `own`, at the third, at which the unit is gone.
fn overwritten(
    cycle: &Cycle,
    fault: Option<Instant>,
    (other, own): (&str, &str),
    store: &dyn Fn(&Path) -> Result<Stored, String>,
) -> (i32, bool) {
    unended(cycle, None);
    std::fs::remove_file(cycle.dir().join(record_name(ASK, 1))).unwrap();
    let (gone, mut ends) = (AtomicBool::new(false), [other, own].into_iter());
    let mut pause = |_: Duration| {
        let end = ends.next().expect("a wait behind the owner's own end");
        state::publish(cycle.dir(), &record_name("end", 1), end.as_bytes()).unwrap();
        gone.store(ends.len() == 0, Ordering::Release);
    };
    let timing: Timing<'_> = (&mut clock_us, &mut pause);
    let ran = asked_by(cycle, (fault, &gone, &|| ()), store, timing);
    assert_eq!(ends.len(), 0, "the looks at {other} and at {own}: {ran:?}");
    ran
}

/// `handoff` asked again behind the transfer's end, or behind that of its fault, as the start's own launch, another one and
/// none write it. An open record that names no launch takes the end of none alone, and one that names `a` takes that of `a`
/// alone. Each other end is refused behind the unit's stop, by its words and by whose it is. While the unit runs it is no
/// end of the start: the command waits behind it and takes the end of `a`, or ends at its limit and says whose it is.
pub(super) fn ends_by_launch(
    cycle: &Cycle,
    fault: Option<Instant>,
    store: &dyn Fn(&Path) -> Result<Stored, String>,
) {
    let under = |id: &str| Base {
        launch: (!id.is_empty()).then(|| Launch {
            id: id.repeat(32),
            state: (1, 1),
        }),
        ..cycle.base().clone()
    };
    let end = |id: &str| match fault {
        None => end_record(&under(id), 1, Ended::Clean),
        Some(fault) => caused_end_record(&under(id), 1, fault.cause()).unwrap(),
    };
    let asks = |id: &str| {
        let _said = Deferred::begin();
        let ran = again(cycle, Some(&end(id)), fault, store);
        (ran, waiting())
    };
    let taken = || ((0, true), Vec::new());
    let refused = |whose: &str| {
        let said = fault.map_or("status 0", |fault| fault.cause());
        let road = "ended by another road than its transfer's";
        let why = format!("cell: start 1 {road}: {said}; its end record {whose}");
        ((1, false), vec![why])
    };
    let another = |id: &str| refused(&format!("is another launch's, {}", id.repeat(32)));
    assert_eq!(
        ["", "a", "b"].map(asks),
        [taken(), another("a"), another("b")],
        "beside an open of no launch"
    );
    let open = cycle.dir().join(record_name("open", 1));
    let kept = std::fs::read_to_string(&open).unwrap();
    let mut named: Value = serde_json::from_str(&kept).unwrap();
    named["launch"] = "a".repeat(32).into();
    std::fs::write(&open, format!("{named}\n")).unwrap();
    let none = refused("names no launch, and its open names one");
    assert_eq!(
        ["", "a", "b"].map(asks),
        [none, taken(), another("b")],
        "beside an open of `a`"
    );
    // A failed end with the cause that a fault asks for, and with one that no transfer leaves.
    let cause = fault.map_or("Exit::Rerun(Unwound)", |fault| fault.cause());
    for id in ["", "b"] {
        let other = caused_end_record(&under(id), 1, cause).unwrap();
        let ran = overwritten(cycle, fault, (&other, &end("a")), store);
        assert_eq!(ran, (0, true), "{other}");
    }
    // The unit lives on past the limit.
    unended(cycle, Some(&end("b")));
    let (_said, mut reads) = (Deferred::begin(), 0..);
    let mut late = || Some(clock_us()? + reads.next()? * 1_000_000 * cycle.base().limit_s);
    let timing: Timing<'_> = (&mut late, &mut |_| panic!("a wait past the limit"));
    let by: Asked<'_> = (fault, &AtomicBool::new(false), &|| ());
    let ran = asked_by(cycle, by, store, timing);
    let late = "was not seen ended behind its transfer inside the limit";
    let why = format!(
        "cell: start 1 {late}; its end record is another launch's, {}",
        "b".repeat(32)
    );
    assert_eq!((ran, waiting()), ((1, false), vec![why]));
    std::fs::write(open, kept).unwrap();
}

/// `handoff` asked once more, with each fetch of the end answered from a list: none, another launch's failed end, and the
/// owner's own, at whose turn the unit is gone. Under no fault the owner's own is the clean one, and under `fault` the one
/// of that fault's cause, which the other launch's end states as well. It returns the exit with whether it printed, the
/// turns of the wait, and the fetches. A wait that fetched twice in a turn would meet the later answer a turn early.
pub(super) fn by_snapshots(
    cycle: &Cycle,
    fault: Option<Instant>,
    store: &dyn Fn(&Path) -> Result<Stored, String>,
) -> ((i32, bool), usize, usize) {
    std::fs::remove_file(cycle.dir().join(record_name(ASK, 1))).unwrap();
    let cause = fault.map_or("Exit::Rerun(Unwound)", |fault| fault.cause());
    let own = match fault {
        None => (0, true, None, None),
        Some(_) => (1, false, Some(cause.to_owned()), None),
    };
    let ends = [
        None,
        Some((1, false, Some(cause.to_owned()), Some("b".repeat(32)))),
        Some(own),
    ];
    let (turns, fetches, gone) = (Cell::new(0), Cell::new(0), AtomicBool::new(false));
    let looked = |record: Option<bool>| {
        turns.set(turns.get() + usize::from(record.is_some()));
        gone.store(turns.get() == ends.len(), Ordering::Release);
    };
    let ending = |_: &Path, _: u64, _: &Base| {
        let at = fetches.replace(fetches.get() + 1);
        Ok(ends
            .get(at)
            .expect("a fetch behind the owner's end")
            .clone())
    };
    let mut unit = Unit(unit_name(cycle.base(), 1), &gone);
    let seams: Seams<'_> = (&mut unit, store, &looked, &ending);
    let timing: Timing<'_> = (&mut clock_us, &mut |_| ());
    let mut out = Vec::new();
    let exit = transfer(
        &cycle.exercise,
        (own_euid(), STANDBY, fault),
        seams,
        timing,
        &mut out,
    );
    ((exit, !out.is_empty()), turns.get(), fetches.get())
}

/// `handoff` asked once more beside an open record of the launch `a` and the clean end of the launch `ended`, with the open
/// record replaced by one of the launch `b` behind the command's acceptance of it: its exit, and whether it printed. The
/// unit is gone, so every record is final. A command that looked at the open record once more for its launch would hold
/// the end to `b`.
fn reopened(
    cycle: &Cycle,
    ended: &str,
    store: &dyn Fn(&Path) -> Result<Stored, String>,
) -> (i32, bool) {
    let open = cycle.dir().join(record_name("open", 1));
    let kept = std::fs::read_to_string(&open).unwrap();
    let named = |id: &str| {
        let mut named: Value = serde_json::from_str(&kept).unwrap();
        named["launch"] = id.repeat(32).into();
        format!("{named}\n")
    };
    let under = Base {
        launch: Some(Launch {
            id: ended.repeat(32),
            state: (1, 1),
        }),
        ..cycle.base().clone()
    };
    unended(cycle, Some(&end_record(&under, 1, Ended::Clean)));
    std::fs::write(&open, named("a")).unwrap();
    let replaces = || std::fs::write(&open, named("b")).unwrap();
    let timing: Timing<'_> = (&mut clock_us, &mut |_| panic!("a wait behind a gone unit"));
    let by: Asked<'_> = (None, &AtomicBool::new(true), &replaces);
    let ran = asked_by(cycle, by, store, timing);
    let stands = std::fs::read_to_string(&open).unwrap();
    assert_eq!(stands, named("b"), "premise: the other open record stands");
    std::fs::write(open, kept).unwrap();
    ran
}

/// `handoff` asked once more, with the start record replaced by another start's behind the open that the command accepted:
/// its exit, whether it printed, and the start that it asked.
fn restarted(cycle: &Cycle, store: &dyn Fn(&Path) -> Result<Stored, String>) -> ((i32, bool), Of) {
    let start = cycle.dir().join(record_name("start", 1));
    let kept = std::fs::read_to_string(&start).unwrap();
    let other = start_record(cycle.base(), 1, BOOT, (7, None, None), true);
    assert_ne!(other, kept);
    let replaces = || std::fs::write(&start, &other).unwrap();
    let timing: Timing<'_> = (&mut clock_us, &mut |_| panic!("a wait behind a gone unit"));
    let by: Asked<'_> = (None, &AtomicBool::new(true), &replaces);
    let ran = asked_by(cycle, by, store, timing);
    let stands = std::fs::read_to_string(&start).unwrap();
    assert_eq!(stands, other, "premise: the other start's record stands");
    let ask = recorded::<Ask>(cycle.dir(), ASK, 1, cycle.base()).unwrap();
    std::fs::write(&start, kept).unwrap();
    (ran, ask.expect("an ask").of)
}

/// The second host starts over a copy of the former's store and medium, and `asks` runs beside its tenure.
pub(super) fn succeeded<T: Send>(
    (from, media, threaded): (&Cycle, &Media, bool),
    doubled: &mut Doubled,
    ahead: impl FnOnce(&Cycle),
    asks: impl FnOnce(&Exercise) -> T + Send,
) -> (Cycle, Tenured, T) {
    let mut second = Cycle::new();
    let record = laid(&mut second.setup, successor::pair());
    copied(from.dir(), second.dir());
    ahead(&second);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    rig.media = Rc::clone(media);
    let taking = standby::taking();
    let hosting = Hosting {
        taking: Some((&taking, &record)),
        threaded,
        ..Hosting::OWN
    };
    let exercise = &second.exercise;
    let asks = |_: &AtomicBool| asks(exercise);
    let rigs = (&mut rig, doubled);
    let start = (1, &Given::default());
    let (tenured, asked, _) = tenure_as(&second, rigs, start, untouched(), &hosting, asks);
    (second, tenured, asked)
}

/// `check`'s exit and its report on the host of `exercise`, beside the peer's records in `peer` where it takes any. The
/// printed `RESULT` is the report's own.
pub(super) fn checked(exercise: &Exercise, peer: Option<&Path>) -> (i32, Option<Value>) {
    let exercise = Exercise {
        event: peer.map_or(Event::Plain, |_| Event::Successor),
        arm: peer.map_or(Arm::Control, |_| Arm::Event),
        peer: peer.map(|dir| (dir.join("cell-open.1"), dir.join(LEDGER))),
        ..exercise.clone()
    };
    judged(&exercise, &remote)
}

/// [`checked`] for the words of `exercise` as they stand, over the connection of `connect`. The check prints with the
/// ledger let go.
pub(super) fn judged(exercise: &Exercise, connect: Connect<'_>) -> (i32, Option<Value>) {
    struct Free<'e>(&'e Exercise, Vec<u8>);
    impl std::io::Write for Free<'_> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let book = Book::open(&self.0.base.state, &self.0.header());
            assert_ne!(book.err().as_deref(), Some("the ledger has another writer"));
            self.1.write(bytes)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let ordinal = last_start(&exercise.base.state).unwrap();
    let mut out = Free(exercise, Vec::new());
    let exit = check::check(exercise, own_euid(), connect, &mut out);
    let result = tagged(&String::from_utf8(out.1).unwrap(), "RESULT");
    let report = std::fs::read(exercise.base.state.join(record_name("check", ordinal))).ok();
    let report = report.map(|bytes| serde_json::from_slice::<Value>(&bytes).unwrap());
    let report = report.filter(|report| Some(&report["result"]) == result.as_ref());
    assert_eq!(report.is_some(), result.is_some(), "the printed result");
    (exit, report)
}

/// The former's three records, `alter`ed, in a directory of their own.
pub(super) fn carried(
    former: &Former,
    name: &str,
    alter: impl FnOnce(&mut String, &mut Ledger, &mut Handoff),
) -> PathBuf {
    let (from, base) = (former.cycle.dir(), former.cycle.base());
    let dir = from.join(name);
    std::fs::create_dir(&dir).unwrap();
    let mut open = std::fs::read_to_string(from.join("cell-open.1")).unwrap();
    let read = recorded::<Handoff>(from, HANDOFF, 1, base).unwrap();
    let (mut ledger, mut handoff) = (former.rows.clone(), read.expect("the owner's record"));
    alter(&mut open, &mut ledger, &mut handoff);
    std::fs::write(dir.join("cell-open.1"), open).unwrap();
    std::fs::write(dir.join(record_name(HANDOFF, 1)), line(&handoff)).unwrap();
    let rows = ledger.lines.iter().map(line);
    let text: String = std::iter::once(line(&ledger.header)).chain(rows).collect();
    std::fs::write(dir.join(LEDGER), text).unwrap();
    dir
}

/// A connection to the owner whose reply to the read of one key is turned.
struct Turned(Box<dyn Call>, u64, fn(&mut Replied));

impl Call for Turned {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.0.call(request)?;
        if request.key == self.1 {
            (self.2)(&mut reply.replied);
        }
        Ok(reply)
    }
}

/// The digest that `handoff` states of `ledger` up to the boundary of `handoff`.
fn read_whole(ledger: &Ledger, handoff: &mut Handoff) {
    let rows = handoff.boundary.seq as usize + 1;
    handoff.left.as_mut().unwrap().ledger_sha256 = rows_sha256(ledger, rows);
}

/// The limits of the storage that a gated owner of the words of `exercise` builds, admitted.
fn worded_limits(exercise: &Exercise) -> StatedLimits {
    let workload = admitted_workload(exercise).unwrap();
    let (_, shape) = exercise.shaped(&workload, None).unwrap();
    let shape = sizing::kinded(shape).unwrap();
    let (given, sha256) = (Given::default(), sha256_of(&workload));
    let given = commands::carried(exercise, &sha256, &given, shape.cpus).unwrap();
    let (wide, pattern) = commands::handed(&shape, given);
    let sized = sizing::sized(&wide, pattern, &wide.bounds()).unwrap();
    let storage = sizing::storage(&wide, pattern, &sized.layout).unwrap();
    let encoding = kind_block_write(DeviceKind::Ebs).unwrap();
    StatedLimits {
        admitted: true,
        ..storage.stated_limits(encoding).unwrap()
    }
}

/// The limits that the first host states for the second are those of the storage that an owner of the same words builds,
/// also for a workload whose PUT width passes the sizing's floor.
#[test]
fn the_limits_stated_for_the_second_host_are_those_of_an_owner_of_the_same_words() {
    let cycle = Cycle::new();
    let text = std::fs::read_to_string(&cycle.exercise.workload).unwrap();
    let mut seen = Vec::new();
    for width in [2, 8] {
        let workload = cycle.dir().with_file_name(format!("workload-{width}.json"));
        let stating = format!("\"concurrency\": {width},");
        let text = text.replace("\"concurrency\": 2,", &stating);
        assert!(text.contains(&stating));
        std::fs::write(&workload, text).unwrap();
        let exercise = Exercise {
            workload,
            ..cycle.exercise.clone()
        };
        let own = worded_limits(&exercise);
        assert_eq!(limits::stated(&exercise), Ok(own), "{width}");
        seen.push(own);
    }
    assert_ne!(seen[0], seen[1], "the width counts");
}

/// P-PH-1 and P-PH-2, with the requests of both hosts' stores on their owners' threads and on lanes of their own. The
/// former drains, withdraws and ends clean by its own transfer. `handoff` returns behind that end with the unit gone, and
/// its boundary is the last row that the ledger held ahead of the ask: a second writer was refused the ledger meanwhile.
/// The second host then starts warm at the attempt above the transfer's and passes the check: it serves every filled key
/// with its exact bytes and no other key. The same tenure fails it beside a ledger that lacks a key which it serves, that
/// holds a fill which it misses or another version than it serves, or that grew behind the boundary, and beside a hit that
/// states an error or another version. The check takes nothing beside a record of another tenure, cycle, store or workload,
/// a boundary's row of another session, a ledger whose earlier rows are others than `handoff` read, a handoff that was not
/// seen to end, or a `fill` that connects while it reads. In the sibling the former that still serves passes it by its own
/// ledger.
#[test]
fn a_landed_handoff_ends_the_former_and_the_second_host_serves_exactly_the_membership_at_its_boundary()
 {
    for threaded in [false, true] {
        let mut doubled = Doubled::new();
        let former = handed_over(&mut doubled, threaded, None);
        let (exit, out) = &former.ran;
        assert_eq!(*exit, 0, "{threaded}: {out} {:?}", former.tenured);
        assert!(former.gone, "the command returned ahead of the unit's end");
        let of = (former.tenured.open, &former.tenured.stopped);
        assert_eq!(of, (Opened::Cold, &Stopped::Clean), "{:?}", former.tenured);
        assert_eq!(former.tenured.ended, None);
        let end = ending(former.cycle.dir(), 1, former.cycle.base());
        assert_eq!(end, Ok(Some((0, true))));
        let stopped = stop_exit(former.cycle.dir(), former.cycle.base(), false);
        assert_eq!(stopped, Ok(0), "the cell's stop behind the landed end");
        let (exit, report) = &former.sibling;
        let result = &report.as_ref().unwrap()["result"];
        assert_eq!((*exit, &result["ok"]), (0, &true.into()));
        assert_eq!(result.get("inherited"), None, "no former of this host");

        let line: Value = tagged(out, "HANDOFF").expect("the command's line");
        let rows = &former.rows.lines;
        let last = Row::from(rows.last().unwrap());
        assert_eq!(line["boundary"], serde_json::to_value(&last).unwrap());
        let beside = former.beside.as_deref();
        assert_eq!(
            beside,
            Some("the ledger has another writer"),
            "beside the ask"
        );
        assert_eq!(ledger(&former.cycle.exercise), former.rows);

        let session = rows[0].session;
        let handed = shard_record(&former.cycle.setup);
        assert_eq!(
            (handed.owner, handed.standby, handed.attempts),
            (successor::host(), None, 2),
            "the former's one bump and its transfer"
        );
        assert_eq!(handed.checkpoint.unwrap().session, session);
        // The product compared these with the former's own storage's ahead of the transfer. A cell's owner reads its
        // sizes from its words, where the case hands its owners a shape of their own.
        let sized = acts_tests::limits(&former.cycle);
        assert_eq!(enrolled(&former.cycle.setup.lock), Some(sized));
        // The owner's record and the shard record stay as the landing left them: the end record alone decides. An owner
        // that is gone finishes no pending end and writes none.
        let base = former.cycle.base();
        let unwound = caused_end_record(base, 1, "Exit::Rerun(Unwound)").unwrap();
        let pending = pending_end_record(base, 1);
        let unread = |_: &Path| panic!("the store is read behind another end");
        for end in [Some(unwound.as_str()), Some(&pending), None] {
            assert_eq!(again(&former.cycle, end, None, &unread), (1, false));
        }
        let clean = end_record(base, 1, Ended::Clean);
        let left = |_: &Path| unlocked(Ok(handed));
        ends_by_launch(&former.cycle, None, &left);
        unended(&former.cycle, Some(&clean));
        let ran = by_snapshots(&former.cycle, None, &left);
        assert_eq!(ran, ((0, true), 3, 3), "the run, its turns and its fetches");
        let ran = ["a", "b"].map(|ended| reopened(&former.cycle, ended, &left));
        assert_eq!(
            ran,
            [(0, true), (1, false)],
            "the end is held to the launch of the open record that was accepted"
        );
        unended(&former.cycle, Some(&clean));
        let asked = Of::own(base, 1, session).unwrap();
        let ran = restarted(&former.cycle, &left);
        assert_eq!(
            ran,
            ((0, true), asked),
            "the ask names the accepted open's start"
        );
        let twice = repeated(&former.cycle, None, &unread);
        assert_eq!(twice, (1, false), "a handoff that ended is asked no more");

        let keys = former.cycle.exercise.keys;
        let filled = filled(&former.rows);
        let served = filled[0].0;
        let gone = (0..keys).find(|key| filled.iter().all(|(filled, _)| filled != key));
        let gone = gone.expect("a key with no live fill");
        let without = rows.iter().filter(|row| row.key != served);
        let without: Vec<Line> = (0..)
            .zip(without)
            .map(|(seq, row)| Line { seq, ..*row })
            .collect();
        let end = rows.len();
        let behind = |op, key| {
            let act = Line {
                seq: end as u64,
                op,
                key,
                version: 9,
                session,
            };
            [&rows[..], &[act]].concat()
        };
        let (missed, altered) = (behind(Op::Fill, gone), behind(Op::Fill, served));
        let late = behind(Op::Invalidate, gone);
        let forms = [
            ("whole", &rows[..], end - 1, None, None),
            (
                "kept",
                &without,
                without.len() - 1,
                Some("check:kept"),
                Some(served),
            ),
            (
                "missed",
                &missed,
                end,
                Some("check:missed-fill"),
                Some(gone),
            ),
            (
                "altered",
                &altered,
                end,
                Some("check:altered"),
                Some(served),
            ),
            ("late", &late, end - 1, Some("check:late-row"), None),
        ];
        let forms = forms.map(|(name, rows, last, code, key)| {
            let dir = carried(&former, name, |_, ledger, handoff| {
                (ledger.lines, handoff.boundary) = (rows.to_vec(), Row::from(&rows[last]));
                read_whole(ledger, handoff);
            });
            (name, dir, code, key)
        });
        let cycle = |of: u64| format!("\"cycle\":{of},");
        let refused = [
            carried(&former, "another-tenure", |_, _, handoff| {
                handoff.of.session += 2;
            }),
            carried(&former, "another-cycle", |open, ledger, _| {
                let own = ledger.header.cycle;
                *open = open.replace(&cycle(own), &cycle(own + 1));
                ledger.header.cycle += 1;
            }),
            carried(&former, "another-session-s-row", |_, ledger, handoff| {
                ledger.lines[end - 1].session += 2;
                read_whole(ledger, handoff);
            }),
            carried(&former, "another-earlier-row", |_, ledger, _| {
                ledger.lines[0].version += 1;
            }),
            carried(&former, "another-store", |_, _, handoff| {
                handoff.left.as_mut().unwrap().store[0].sha256 = "0".repeat(64);
            }),
            carried(&former, "another-workload", |_, _, handoff| {
                handoff.left.as_mut().unwrap().workload_sha256 = "0".repeat(64);
            }),
            carried(&former, "no-end", |_, _, handoff| handoff.left = None),
        ];
        let pattern = former.cycle.dir().join(PATTERN);
        let asks = |exercise: &Exercise| {
            for dir in &refused {
                assert_eq!(checked(exercise, Some(dir)), (2, None), "{dir:?}");
            }
            // The event arm with no peer is no sibling.
            assert_eq!(exercise.arm, Arm::Event);
            assert_eq!(judged(exercise, &remote), (2, None));
            let whole = forms[0].1.clone();
            let results = forms
                .map(|(name, dir, code, key)| (name, code, key, checked(exercise, Some(&dir))));
            let peered = Exercise {
                event: Event::Successor,
                peer: Some((whole.join("cell-open.1"), whole.join(LEDGER))),
                ..exercise.clone()
            };
            // The exact bytes of a hit that the owner judged an error, or under a version that the ledger does not name.
            let turns: [fn(&mut Replied); 2] = [
                |replied| {
                    if let Replied::Hit { judged_error, .. } = replied {
                        *judged_error = true;
                    }
                },
                |replied| {
                    if let Replied::Hit { version, .. } = replied {
                        *version = 99;
                    }
                },
            ];
            for turn in turns {
                let turned: Connect<'_> = &|exercise, pattern, open| {
                    let call = remote(exercise, pattern, open)?;
                    Ok(Box::new(Turned(call, served, turn)))
                };
                let (_, report) = judged(&peered, turned);
                let altered = report.expect("a verdict")["membership"]["altered"].take();
                assert_eq!(altered, serde_json::json!([served]));
            }
            let filling: Connect<'_> = &|exercise, pattern, open| {
                std::fs::write(exercise.base.state.join(LEDGER), "").unwrap();
                remote(exercise, pattern, open)
            };
            assert_eq!(judged(&peered, filling).0, 1, "a fill beside the check");
            // A `fill` that ended leaves this host both records of its own, which the control arm would judge it by.
            std::fs::copy(whole.join(LEDGER), exercise.base.state.join(LEDGER)).unwrap();
            std::fs::copy(&pattern, exercise.base.state.join(PATTERN)).unwrap();
            let control = Exercise {
                arm: Arm::Control,
                ..exercise.clone()
            };
            let (exit, why) = check::judged(&control, own_euid(), &remote).unwrap_err();
            assert_eq!(exit, 2);
            assert!(why.contains("cell-successor.1 stands"), "{why}");
            results
        };
        let of = (&former.cycle, &former.media, threaded);
        let (second, tenured, results) = succeeded(of, &mut doubled, |_| (), asks);
        let of = (tenured.open, &tenured.stopped, tenured.ended.as_deref());
        assert_eq!(of, (Opened::Warm, &Stopped::Clean, None), "{tenured:?}");
        let (open, _) = opening(second.dir(), 1, second.base()).unwrap().unwrap();
        let record = standby::stated(second.base(), 1, &open).unwrap();
        assert_eq!(record.session, Some(session + 4));
        let stated = record.former.unwrap();
        let instance = crate::failover::fresh::tests::local_record();
        assert_eq!(
            (stated.session, stated.instance.as_str()),
            (session, instance.binding().instance.as_str())
        );
        for (name, code, key, (exit, report)) in results {
            let report = report.unwrap_or_else(|| panic!("{name}: exit {exit}"));
            let result = &report["result"];
            assert_eq!(
                (exit, &result["ok"]),
                (0, &code.is_none().into()),
                "{name}: {result}"
            );
            if let Some(code) = code {
                assert_eq!(result["reason_code"], code, "{name}: {result}");
            }
            let read = &report["membership"];
            assert_eq!(result["inherited"]["missed"], read["missed"], "{name}");
            for member in ["kept", "missed", "altered"] {
                let keys: Vec<u64> = key.filter(|_| member == name).into_iter().collect();
                assert_eq!(read[member], serde_json::json!(keys), "{name}: {result}");
            }
            let held = (read["held"].as_u64(), read["gone"].as_u64());
            let whole = (Some(filled.len() as u64), Some(keys - filled.len() as u64));
            assert!(code.is_some() || held == whole, "{name}: {result}");
        }
    }
}

/// The check takes the peer's two records with no word for an event, takes neither of them alone, and refuses a word for an
/// event or for a takeover's boundary. The starts of both hosts refuse a word of another exercise's hold or disk.
#[test]
fn the_commands_refuse_another_exercise_s_words_and_the_check_takes_the_peer_with_no_event() {
    let words = [
        ("RUN", "r"),
        ("CYCLE", "1"),
        ("DEVICE", "/dev/nvme1n1"),
        ("BYTES", "68719476736"),
        ("STATE", "/var/lib/cell/state/r.1"),
        ("LIMIT_S", "300"),
        ("WC_MANIFEST", "/etc/cell/wc.manifest"),
        ("WORKLOAD", "/var/lib/cell/bin/workload"),
        ("SEED", "1"),
        ("ARM", "event"),
        ("KEYS", "48"),
    ];
    let open = ("PEER_OPEN", "/var/lib/cell/peer/r.1/cell-open.1");
    let ledger = ("PEER_LEDGER", "/var/lib/cell/peer/r.1/ledger");
    let with = |more: &[(&str, &str)]| {
        let var = |name: &str| {
            let named = |(short, _): &&(&str, &str)| Reader::name(short) == name;
            words
                .iter()
                .chain(more)
                .find(named)
                .map(|(_, word)| (*word).into())
        };
        let refused = ["TAKEOVER", "INSTANT", "POINT"];
        let armed = more.iter().any(|(short, _)| refused.contains(short));
        assert_eq!(alone(&var).is_err(), armed, "{more:?}");
        worded(&var, Exercise::read).map(|exercise| (exercise.event, exercise.peer))
    };
    assert_eq!(with(&[]), Ok((Event::Plain, None)));
    let peer = Some((open.1.into(), ledger.1.into()));
    assert_eq!(with(&[open, ledger]), Ok((Event::Successor, peer)));
    assert!(with(&[open]).is_err() && with(&[ledger]).is_err());
    for (name, word) in [("EVENT", "successor"), ("BOUNDARY", "/var/lib/b")] {
        let refused = with(&[open, ledger, (name, word)]).unwrap_err();
        assert!(refused.contains(name), "{refused}");
    }
    for name in ["TAKEOVER", "INSTANT", "POINT"] {
        with(&[(name, "any")]).unwrap();
    }
    let unread = unfilled(Path::new("/dev/null"));
    assert_eq!(unread.unwrap_err().0, 2, "a look that fails is no absence");
}

/// A thread with no armed handoff, as every other start's owner runs on: the seams of the tenure give it no intake, no
/// next start and no exception at the close, a serving turn builds nothing for it, and its pass has no hook. A second
/// handoff on an armed thread and a second owner there are refused, and the first handoff stands on.
#[test]
fn a_tenure_with_no_armed_handoff_takes_nothing_from_the_seams() {
    assert!(requests().is_none() && next_start().is_none() && !withdrew());
    turned(|| unreachable!("the turn builds its view for an armed handoff alone"));
    assert!(PASS_HOOK.get().is_none());

    let cycle = Cycle::new();
    let armed = arming(cycle.base(), 1, acts_tests::limits(&cycle));
    let unwinds = |second: fn(&Cycle)| {
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| second(&cycle)));
        assert!(ran.is_err());
    };
    unwinds(|cycle| drop(arming(cycle.base(), 2, acts_tests::limits(cycle))));
    assert_eq!(standing(), Some((1, 0)), "the first tenure stands");
    assert!(PASS_HOOK.get().is_some() && requests().is_some());
    // Between two passes, and behind a Publish of the tenure alone, the hook holds the next one back.
    let holds = PASS_HOOK.get().unwrap();
    let published = NamedCheckpoint {
        slot: 0,
        session: 2,
        capture: 1,
        units: 1,
    };
    let empty = NamedCheckpoint {
        units: 0,
        ..published
    };
    assert!(holds(Some(Point::Idle), Some(published)));
    assert!(!holds(Some(Point::Idle), Some(empty)) && !holds(Some(Point::Idle), None));
    assert!(!holds(Some(Point::WalkDone), Some(published)) && !holds(None, Some(published)));
    unwinds(|_| {
        let _ = requests();
    });
    drop(armed);
    assert!(PASS_HOOK.get().is_none() && requests().is_none());
    let held: PassHook = &|_, _| true;
    PASS_HOOK.set(Some(held));
    unwinds(|cycle| drop(arming(cycle.base(), 1, acts_tests::limits(cycle))));
    let left = PASS_HOOK.take().expect("the hook that stood ahead");
    assert!(left(None, None), "a handoff's hook holds no pass here");
    let told: LaneHook = &|_| ();
    LANE_HOOK.set(Some(told));
    unwinds(|cycle| drop(arming(cycle.base(), 1, acts_tests::limits(cycle))));
    assert!(LANE_HOOK.take().is_some(), "the hook that stood ahead");
    assert_eq!(standing(), None, "nothing armed");
}

/// EXPIRES: an ask whose end has passed names no standby and sends no request. The owner states so in its record, serves on
/// and ends at the requested stop alone.
#[test]
fn an_ask_whose_end_has_passed_sends_no_request_and_the_owner_serves_on() {
    let (cycle, mut doubled) = (Cycle::new(), Doubled::new());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (exercise, base, given) = (&cycle.exercise, cycle.base(), Given::default());
    let asks = |_: &AtomicBool| {
        assert_eq!(fill(exercise, &given), (0, String::new()));
        let rows = ledger(exercise);
        let last = rows.lines.last().unwrap();
        let ask = Ask {
            of: Of::own(base, 1, last.session).unwrap(),
            standby: STANDBY.to_owned(),
            boundary: Row::from(last),
            limit_us: 1_000_000,
            ends_us: clock_us().unwrap(),
            transfer: None,
        };
        state::publish(&base.state, &record_name(ASK, 1), line(&ask).as_bytes()).unwrap();
        let answered = || recorded::<Handoff>(&base.state, HANDOFF, 1, base).unwrap();
        assert!(waits(|| answered().is_some()), "the owner's record");
        (answered().unwrap(), checked(exercise, None))
    };
    let _armed = arming(cycle.base(), 1, acts_tests::limits(&cycle));
    let (rigs, start) = ((&mut rig, &mut doubled), (1, &given));
    let (tenured, (answer, (exit, report)), _) =
        tenure_as(&cycle, rigs, start, untouched(), &Hosting::OWN, asks);
    let refused = answer.refused.expect("no request");
    assert!(refused.contains("end has passed"), "{refused}");
    let report = report.expect("the owner's check");
    assert_eq!((exit, &report["result"]["ok"]), (0, &true.into()));
    assert_eq!((tenured.stopped, tenured.ended), (Stopped::Clean, None));
    let record = shard_record(&cycle.setup);
    assert_eq!((record.owner.get(), record.standby), (1, None));
}

/// The second host refuses a store that still names the first host its owner, as a copy that was taken ahead of the
/// handoff does, and issues no reservation command on the volume. `handoff` takes no clean end of that first host for a
/// landed transfer where the owner sent no request of the ask.
#[test]
fn the_second_host_refuses_a_store_that_names_no_landed_transfer() {
    let (cycle, mut doubled) = (Cycle::new(), Doubled::new());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (exercise, given) = (&cycle.exercise, Given::default());
    let fills = |_: &AtomicBool| assert_eq!(fill(exercise, &given), (0, String::new()));
    let (rigs, start) = ((&mut rig, &mut doubled), (1, &given));
    tenure_as(&cycle, rigs, start, untouched(), &Hosting::OWN, fills);
    let clean = end_record(cycle.base(), 1, Ended::Clean);
    let unread = |_: &Path| panic!("the store is read behind no transfer");
    assert_eq!(again(&cycle, Some(&clean), None, &unread), (1, false));
    let before = doubled.registry().borrow().log.len();
    let of = (&cycle, &rig.media, false);
    let (second, tenured, ()) = succeeded(of, &mut doubled, |_| (), |_| ());
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, successor::CARRIED),
        "{tenured:?}"
    );
    assert_eq!(doubled.registry().borrow().log.len(), before);
    let (open, _) = opening(second.dir(), 1, second.base()).unwrap().unwrap();
    let record = standby::stated(second.base(), 1, &open).unwrap();
    assert_eq!((record.former, record.session), (None, None));
}
