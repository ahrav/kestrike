//! Cases over the armed owner's own turn: the worker is held ahead of a piece, and the owner serves on.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::super::super::cell::commands::readied;
use super::super::super::cell::exercise::{Exercise, opening, record_name};
use super::super::super::cell::inputs::Base;
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::owner::Opened;
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::commands::counted;
use super::super::commands_tests::{Raised, unhooked};
use super::super::crash_tests::{Cycle, fill, tenure_over, untouched};
use super::super::hold::Arming;
use super::super::instants::{self, Watch, watching};
use super::super::owner::{SERVICING, Tenured};
use super::super::owner_tests::{Doubled, Run, shape};
use super::super::reading_tests::By;
use super::desk::Armed;
use super::disk_tests::{OWN, asks_as, own, roomy};
use super::form::{EXTENTS, Form, shortened};
use super::form_tests::enters;
use super::records::Act;
use super::worker::{AHEAD, Piece};
use crate::storage::device::sim::{Fault, SimControl};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{CommandToken, DeviceStatus, ServingClock};

/// How long a barrier holds the worker for an owner that does not serve on.
const LIMIT: Duration = Duration::from_secs(20);
/// What each reading of the turn clock moves the case's clock by. The double's Report deadline is one second of it.
const STEP_US: u64 = 20;
const DEADLINE_US: u64 = 1_000_000;
/// The raw NVMe status of a Reservation Conflict: the code 0x83 above the phase bit.
const CONFLICT: u16 = 0x83 << 1;

/// The case's own clock, in microseconds, which the owner's thread alone moves and reads.
struct Moved(Rc<Cell<u64>>);

impl ServingClock for Moved {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.get())
    }
}

/// The barrier of one tenure's worker. `held` is set once the worker stands at it, `freed` once the case let it go and
/// `expired` where [`LIMIT`] did. `lines` are the records that were handed over, in their order.
#[derive(Default)]
pub(super) struct Barrier {
    held: AtomicBool,
    freed: AtomicBool,
    expired: AtomicBool,
    pub(super) lines: Mutex<Vec<Value>>,
}

impl Barrier {
    /// Holds the worker of this thread's next armed tenure ahead of the first piece that `which` picks, until the
    /// returned sender sends.
    pub(super) fn ahead_of(
        which: impl Fn(&Piece) -> bool + Send + 'static,
    ) -> (Arc<Self>, Sender<()>) {
        let (free, freed) = channel();
        let barrier = Arc::<Self>::default();
        let at = Arc::clone(&barrier);
        AHEAD.set(Some(Box::new(move |piece| {
            if let Piece::Record { line, .. } = piece {
                let record = serde_json::from_str(line).unwrap();
                at.lines.lock().unwrap().push(record);
            }
            if which(piece) && !at.held.swap(true, Ordering::AcqRel) {
                let expired = freed.recv_timeout(LIMIT).is_err();
                at.expired.store(expired, Ordering::Release);
            }
        })));
        (barrier, free)
    }

    /// The same for the worker of the watch that this thread builds next, which serves the asks for the owner's
    /// record: it is held ahead of the first piece of its own that `which` picks, and `lines` are the answers that
    /// it was handed.
    fn ahead_of_the_watch(
        which: impl Fn(&instants::Piece) -> bool + Send + 'static,
    ) -> (Arc<Self>, Sender<()>) {
        let (free, freed) = channel();
        let barrier = Arc::<Self>::default();
        let at = Arc::clone(&barrier);
        instants::AHEAD.set(Some(Box::new(move |piece| {
            if let instants::Piece::Answer { line } = piece {
                let record = serde_json::from_str(line).unwrap();
                at.lines.lock().unwrap().push(record);
            }
            if which(piece) && !at.held.swap(true, Ordering::AcqRel) {
                let expired = freed.recv_timeout(LIMIT).is_err();
                at.expired.store(expired, Ordering::Release);
            }
        })));
        (barrier, free)
    }
}

/// Runs until `met` holds or [`LIMIT`] has passed, and returns which.
pub(super) fn waits(met: impl Fn() -> bool) -> bool {
    let begun = Instant::now();
    loop {
        if met() {
            return true;
        }
        if begun.elapsed() >= LIMIT {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// What the owner's thread saw at its clock's readings while the worker was held. `ready` holds the cache's commands
/// that the service behind the last reading executes and posts, `handed` counts those that the pick behind it took, and
/// `late` those that it left. `submitted` is the count of the tenure's Reports, and `reports` holds the clock's reading
/// behind the submit of each one that went out meanwhile.
#[derive(Default)]
struct Seen {
    ready: Vec<CommandToken>,
    handed: usize,
    late: usize,
    submitted: Option<usize>,
    reports: Vec<u64>,
}

impl Seen {
    fn read(&mut self, control: &SimControl, reports: usize, now_us: u64) {
        let held = control.held().into_iter().map(|held| held.token);
        let held: Vec<_> = held.filter(|token| !own(*token)).collect();
        let ready = std::mem::replace(&mut self.ready, held);
        let left = ready.iter().filter(|token| self.ready.contains(token));
        let left = left.count();
        self.late += left;
        self.handed += ready.len() - left;
        if (self.submitted.replace(reports)).is_some_and(|had| had < reports) {
            self.reports.push(now_us);
        }
    }

    /// Whether a terminal of the cache was handed on, and that of a Report was taken: the owner submits the next Report
    /// behind the last one's terminal, or behind its deadline.
    fn served(&self) -> bool {
        self.handed > 0 && self.reports.len() > 1
    }
}

/// `beside` runs the armed owner of start 1 on the case's own clock, with `commands` on a thread of its own behind the
/// accepted open. It lets the worker go once the owner served beside it and `ended` reads true of the device.
fn beside(
    cycle: &Cycle,
    (barrier, free): (&Arc<Barrier>, Sender<()>),
    mut ended: impl FnMut(&SimControl) -> bool + 'static,
    commands: impl FnOnce(&Path) + Send,
) -> (Tenured, Seen) {
    let (base, dir) = (cycle.base(), cycle.dir());
    enters(base, 1, OWN.takeover);
    readied(base, 1, &sha256_of(&cycle.exercise.snapshot().unwrap())).unwrap();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, doubled) = (roomy(&arena), Doubled::new());
    let attached = Rc::new(RefCell::new(None::<SimControl>));
    let watched = Rc::clone(&attached);
    rig.watch = Some(Box::new(move |control| {
        if let (None, Some(ended)) = (control, watched.replace(control.cloned())) {
            ended.drop_pending();
        }
    }));
    let (now, seen) = (
        Rc::new(Cell::new(1_000_000)),
        Rc::<RefCell<Seen>>::default(),
    );
    let (at, sees) = (Rc::clone(&now), Rc::clone(&seen));
    let (registry, held_up) = (Rc::clone(doubled.registry()), Arc::clone(barrier));
    SERVICING.set(Some(Box::new(move || {
        at.set(at.get() + STEP_US);
        let attached = attached.borrow();
        let held = held_up.held.load(Ordering::Acquire);
        let freed = held_up.freed.load(Ordering::Acquire);
        let Some(control) = attached.as_ref().filter(|_| held && !freed) else {
            return;
        };
        let mut sees = sees.borrow_mut();
        sees.read(control, registry.borrow().reports(), at.get());
        if ended(control) && sees.served() {
            held_up.freed.store(true, Ordering::Release);
            let _ = free.send(());
        }
    })));
    let (requested, open) = (AtomicBool::new(false), dir.join(record_name("open", 1)));
    let of = (1, cycle.exercise.keys);
    let watch = Watch::of(dir, base, of, OWN.instant, Box::new(|| {})).unwrap();
    let stated = watching(watch);
    let tenured = std::thread::scope(|threads| {
        threads.spawn(|| {
            let _requested = Raised(&requested);
            waits(|| open.exists());
            commands(dir);
        });
        let clock = || Box::new(Moved(Rc::clone(&now))) as Box<dyn ServingClock>;
        let shape = shortened(shape(), OWN.takeover).unwrap();
        let armed = Armed {
            dir: dir.to_path_buf(),
            base: base.clone(),
            form: Form::Own,
            former: true,
            ordinal: 1,
            ends: shape.bytes,
            clock: clock_us,
            patience_us: 0,
        };
        let run = Run {
            pattern: counted(&cycle.exercise.loaded().unwrap().0),
            keys: cycle.exercise.keys,
            requested: Some(&requested),
            stops_at_open: false,
            patience_us: 200_000,
            serving_clock: &clock,
            ticks_ns: &|| Some(now.get() * 1_000),
            shape,
            ..Run::of(1)
        };
        let by = By(&cycle.setup, run);
        super::tenured(&mut rig, doubled, Arming::Plain, by, Some(armed)).0
    });
    drop(stated);
    unhooked();
    (tenured, seen.take())
}

/// The owner served beside the held worker: the case let the worker go and not the barrier's limit, each terminal of
/// the cache that a service made ready was gone at the next reading, and a Report's was taken inside its deadline.
fn serves(tenured: &Tenured, barrier: &Barrier, seen: &Seen) {
    assert!(barrier.held.load(Ordering::Acquire), "{tenured:?}");
    let expired = barrier.expired.load(Ordering::Acquire);
    assert!(!expired, "the owner waited for the worker: {tenured:?}");
    assert_eq!(seen.late, 0, "ready terminals that the next pick left");
    assert!(seen.served(), "{} terminals handed on", seen.handed);
    let within = seen.reports[1] - seen.reports[0];
    assert!(within < DEADLINE_US, "the next Report behind {within} us");
    assert_eq!(
        (tenured.open, &tenured.stopped, tenured.ended.as_deref()),
        (Opened::Cold, &Stopped::Clean, None),
        "{tenured:?}"
    );
}

pub(super) fn standing(dir: &Path) -> Option<Value> {
    let text = state::read(dir, &record_name("pending", 1)).unwrap();
    text.map(|text| serde_json::from_str(&text).unwrap())
}

/// Leaves the ask 1 of the start's accepted open in the directory.
pub(super) fn asked(cycle: &Exercise, dir: &Path) {
    let (open, _) = opening(dir, 1, &cycle.base).unwrap().unwrap();
    asks_as(dir, 1, open.session.unwrap(), Act::Pending);
}

/// While the worker is held ahead of a look that is due, with an ask in the directory, the owner picks what the device
/// has ready and takes a Report that is in time. An owner that made the look inside its turn would stand there with it,
/// and one that waited for the look's answer as well. Behind the barrier the ask gets its record.
#[test]
fn a_look_that_the_directory_holds_up_holds_up_no_pick_and_no_report() {
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let due = Arc::new(AtomicBool::new(false));
    let looks = Arc::clone(&due);
    let (barrier, free) = Barrier::ahead_of(move |piece| {
        matches!(piece, Piece::Look { .. }) && looks.load(Ordering::Acquire)
    });
    let at = &barrier;
    let (tenured, seen) = beside(
        &cycle,
        (at, free),
        |_| true,
        |dir| {
            asked(exercise, dir);
            due.store(true, Ordering::Release);
            waits(|| at.held.load(Ordering::Acquire));
            assert_eq!(fill(exercise, &OWN), (0, String::new()));
            waits(|| at.freed.load(Ordering::Acquire));
            waits(|| standing(dir).is_some());
        },
    );
    serves(&tenured, &barrier, &seen);
    let record = standing(cycle.dir()).expect("the record of the ask 1");
    assert_eq!(record["ask"], json!(1));
}

/// The same while the worker is held ahead of the record that answers the ask, so the exchange is full: an owner that
/// published inside its turn, or that waited for the exchange's place, would stand there. The stream ends meanwhile, by
/// a conflict on one of the disk's four writes, and states that end on the desk, and once more behind the terminals of
/// the other three. Neither has a place, so the second takes the first one's. Behind the barrier the worker publishes
/// the running stream's record and then the closing one, which stays.
#[test]
fn a_record_that_the_directory_holds_up_holds_up_no_pick_and_no_report_and_the_stream_s_end_stays_the_last()
 {
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let (barrier, free) = Barrier::ahead_of(|piece| matches!(piece, Piece::Record { .. }));
    let at = &barrier;
    let mut conflicts = None;
    let ends = move |control: &SimControl| {
        let held = control.held().into_iter().map(|held| held.token);
        let out: Vec<_> = held.filter(|token| own(*token)).collect();
        let Some(begun) = conflicts else {
            assert_eq!(out.len(), EXTENTS, "the four writes of the running stream");
            control.fault(out[0], Fault::Status(DeviceStatus::Nvme(CONFLICT)));
            out[1..].iter().for_each(|token| control.hold(*token));
            conflicts = Some(out[0]);
            return false;
        };
        if !out.contains(&begun) {
            out.iter().for_each(|token| control.release(*token));
        }
        out.is_empty()
    };
    let (tenured, seen) = beside(&cycle, (at, free), ends, |dir| {
        asked(exercise, dir);
        waits(|| at.held.load(Ordering::Acquire));
        assert_eq!(fill(exercise, &OWN), (0, String::new()));
        waits(|| at.freed.load(Ordering::Acquire));
    });
    serves(&tenured, &barrier, &seen);
    let lines = barrier.lines.lock().unwrap();
    let [running, closing] = &lines[..] else {
        panic!("a running stream's record and its closing one: {lines:?}");
    };
    assert_eq!(
        (&running["ask"], &running["ended"]),
        (&json!(1), &Value::Null)
    );
    let ended = &closing["ended"];
    let submitted = ended["submitted"].as_u64().unwrap();
    let landed = json!([
        {"status": {"nvme": CONFLICT}, "count": 1},
        {"status": {"kernel": 4096}, "count": submitted - 1},
    ]);
    assert_eq!(
        (&ended["terminals"], &ended["outstanding"]),
        (&landed, &json!(0))
    );
    assert_eq!(standing(cycle.dir()).as_ref(), Some(closing));
}

/// A worker that is gone confirms no record, so its tenure ends with the disk's cause and no clean end. The owner
/// serves on without it. A tenure that read the disk's end from the answers alone would end clean here.
#[test]
fn a_tenure_whose_worker_unwound_ends_with_the_cause_of_an_unconfirmed_record() {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    AHEAD.set(Some(Box::new(|_| panic!("the worker unwinds"))));
    let commands = |_: &AtomicBool| fill(&cycle.exercise, &OWN);
    let rigs = (&mut rig, &mut doubled);
    let (tenured, filled, _) = tenure_over(&cycle, rigs, (1, &OWN), untouched(), commands);
    assert_eq!(filled, (0, String::new()), "{tenured:?}");
    assert_eq!(
        (&tenured.stopped, tenured.ended.as_deref()),
        (&Stopped::Clean, Some("takeover-record")),
        "{tenured:?}"
    );
}

/// The answer to an ask for the owner's record, where one stands.
fn answered(dir: &Path, base: &Base) -> Option<instants::Record> {
    let read = instants::Record::read(dir, base, 1);
    read.unwrap().filter(|record| record.ask.is_some())
}

/// The same for the watch's own worker, which looks for the asks for the owner's record. While it is held ahead
/// of a look that is due, with an ask in the directory, the owner picks what the device has ready and takes a
/// Report that is in time. A hook that read the state directory inside the serving turn would stand there with
/// the read, and one that waited for the look's answer as well. Behind the barrier an ask gets its answer: the
/// fill asks for the owner's record itself, so the answer that stands can be that of its ask.
#[test]
fn a_look_of_the_watch_that_the_directory_holds_up_holds_up_no_pick_and_no_report() {
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let due = Arc::new(AtomicBool::new(false));
    let looks = Arc::clone(&due);
    let (barrier, free) = Barrier::ahead_of_the_watch(move |piece| {
        matches!(piece, instants::Piece::Look { .. }) && looks.load(Ordering::Acquire)
    });
    let (at, base) = (&barrier, cycle.base());
    let (tenured, seen) = beside(
        &cycle,
        (at, free),
        |_| true,
        |dir| {
            due.store(true, Ordering::Release);
            waits(|| at.held.load(Ordering::Acquire));
            // The ask comes while the look is held, so no earlier look found it.
            assert_eq!(instants::ask(dir, base, 1), Ok(1));
            assert!(
                answered(dir, base).is_none(),
                "no answer stands while the look is held"
            );
            assert_eq!(fill(exercise, &OWN), (0, String::new()));
            waits(|| at.freed.load(Ordering::Acquire));
            waits(|| answered(dir, base).is_some());
        },
    );
    serves(&tenured, &barrier, &seen);
    let record = answered(cycle.dir(), base).expect("the answer to an ask");
    assert_eq!(record.instant, instants::ASKED, "{tenured:?}");
}

/// The same while the watch's worker is held ahead of the publication of an ask's answer, so the exchange is
/// full: a hook that wrote and synced the record inside the serving turn, or that waited for the exchange's
/// place, would stand there. Behind the barrier the worker publishes the answer as the owner's thread made it:
/// the line that it was handed states the ask 1 and the turn that took the look's answer, ahead of the fill
/// that ran while the worker was held.
#[test]
fn an_answer_of_the_watch_that_the_directory_holds_up_holds_up_no_pick_and_no_report() {
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let (barrier, free) =
        Barrier::ahead_of_the_watch(|piece| matches!(piece, instants::Piece::Answer { .. }));
    let (at, base) = (&barrier, cycle.base());
    let (tenured, seen) = beside(
        &cycle,
        (at, free),
        |_| true,
        |dir| {
            assert_eq!(instants::ask(dir, base, 1), Ok(1));
            waits(|| at.held.load(Ordering::Acquire));
            assert!(
                answered(dir, base).is_none(),
                "the answer is not written while its worker is held"
            );
            assert_eq!(fill(exercise, &OWN), (0, String::new()));
            waits(|| at.freed.load(Ordering::Acquire));
            waits(|| answered(dir, base).is_some());
        },
    );
    serves(&tenured, &barrier, &seen);
    let lines = barrier.lines.lock().unwrap();
    let first = lines
        .first()
        .expect("the answer that the worker was handed");
    assert_eq!(
        (
            &first["ask"],
            &first["instant"],
            &first["acked"],
            &first["in_flight"]
        ),
        (&json!(1), &json!(instants::ASKED), &json!(0), &Value::Null),
        "the answer states the turn that made it, ahead of the fill that ran while it was held: {first}"
    );
    let record = answered(cycle.dir(), base).expect("the answer to an ask");
    assert_eq!(record.instant, instants::ASKED, "{tenured:?}");
}
