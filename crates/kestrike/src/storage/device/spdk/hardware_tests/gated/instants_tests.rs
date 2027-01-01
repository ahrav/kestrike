use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant as Reading};

use super::super::cell::commands::{Put, put};
use super::super::cell::exercise::{DISK, fill, record_name, start_record};
use super::super::cell::inputs::Base;
use super::super::cell::measure::Stopped;
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::sim::Sim;
use super::commands_tests::{
    Clocked, FIRST_BOOT, Held, KEYS, Raised, SPAN, acts, asked, based, delta_region, header,
    ledger, opening, remote, unhooked,
};
use super::instants::{
    ASK_PERIOD_US, ASKED, Armed, BETWEEN, Flight, Given, Instant, LISTED, MAX_PACE_MS, Record,
    Reuse, Turn, Watch, ask, crashless, earlier, given_late, ordering, same_stream, turned,
    watching, worked,
};
use super::ops::{Counts, Link, PLANT, Plant};
use super::owner::Tenured;
use super::owner_tests::{Doubled, Paced, PacedTicks, Run, rig, shape, tenured_by};
use super::pass::{Order, Pass, Removal, Stage as PassStage};
use super::reading::launched;
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::failover::records::NamedCheckpoint;
use crate::host::lane::{LANE_HOOK, PASS_HOOK, Point};
use crate::storage::checkpoint::LostTries;
use crate::storage::device::sim::Stage;
use crate::storage::lenses::HeldExtent;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{Storage, VolumeReport, WorkBudget};

fn given(vars: &[(&str, &str)]) -> Result<Given, String> {
    Given::read(&|name| {
        let held = (vars.iter()).find(|(short, _)| format!("KESTRIKE_CELL_{short}") == name);
        held.map(|(_, value)| std::ffi::OsString::from(value))
    })
}

#[test]
fn an_instant_is_one_of_nine_words_an_empty_word_is_none_and_another_word_is_refused() {
    let pass = Instant::Pass;
    let words = [
        ("payload-write-outstanding", Instant::PayloadWrite),
        ("suffix-write-outstanding", Instant::SuffixWrite),
        ("streaming", Instant::Streaming),
        ("walk-done", pass(PassStage::WalkDone)),
        ("unit-written", pass(PassStage::UnitWritten)),
        ("units-verified", pass(PassStage::UnitsVerified)),
        ("publish-submitted", pass(PassStage::PublishSubmitted)),
        ("publish-committed", pass(PassStage::PublishCommitted)),
        ("late", Instant::Late),
    ];
    let text = |stage: PassStage| serde_json::to_string(&stage).unwrap();
    for (word, instant) in words {
        assert_eq!(Instant::parse(word), Some(instant));
        let stated = instant.pass().map(text);
        assert!(stated.is_none_or(|stated| stated == format!("{word:?}")));
        let held = ![Instant::Streaming, Instant::Late].contains(&instant);
        assert_eq!(instant.held(), held);
        let read = given(&[("INSTANT", word)]).unwrap();
        assert_eq!(
            (read.instant, read.rounds, read.pace_ms),
            (Some(instant), 20, 5)
        );
    }
    assert_eq!(given(&[]), Ok(Given::default()));
    let empty = [
        ("INSTANT", ""),
        ("STREAM_ROUNDS", ""),
        ("STREAM_PACE_MS", ""),
    ];
    assert_eq!(given(&empty), Ok(Given::default()));
    let others = ["Streaming", "payload", "suffix-write-outstanding ", "Late"];
    for word in others.into_iter().chain(["idle", ASKED]) {
        let refused = given(&[("INSTANT", word)]).unwrap_err();
        let words = words.map(|(word, _)| word).join(", ");
        assert_eq!(
            refused,
            format!("KESTRIKE_CELL_INSTANT: it admits one of {words}"),
            "{word:?}"
        );
    }
}

#[test]
fn the_leave_word_is_mutation_and_no_start_hands_it_to_its_unit() {
    let left = |word: Option<&str>| {
        Given::default().leaving(&|name| {
            assert_eq!(name, "KESTRIKE_CELL_LEAVE");
            word.map(std::ffi::OsString::from)
        })
    };
    for unset in [None, Some("")] {
        assert_eq!(left(unset), Ok(Given::default()), "{unset:?}");
    }
    let leaving = left(Some("mutation")).unwrap();
    assert!(leaving.leaves && leaving.passed().is_empty());
    let refused = left(Some("mutations")).unwrap_err();
    assert_eq!(refused, "KESTRIKE_CELL_LEAVE: it admits mutation");
    let streaming = given(&[("INSTANT", "streaming")]).unwrap();
    let refused = streaming.leaving(&|_| Some("mutation".into()));
    let text = "KESTRIKE_CELL_LEAVE: it admits no word beside streaming";
    assert_eq!(refused, Err(text.to_owned()));
    // The command reads the host, so its source holds that it takes the word.
    let source = include_str!("crash.rs");
    let from = source.find("\npub(crate) fn fill_command(").unwrap();
    let body = &source[from..source.find("\nfn stopping_short(").unwrap()];
    assert_eq!(body.matches(".leaving(var)").count(), 1);
}

/// The session of [`named_first`] and of a [`still`] turn.
const OWN: u64 = (7 << 32) + 1;

/// The checkpoint of the tenure's first Publish.
fn named_first() -> Option<NamedCheckpoint> {
    Some(NamedCheckpoint {
        slot: 1,
        session: OWN,
        capture: 1,
        units: 2,
    })
}

/// A turn of an owner that serves, over `storage`, that publishes nothing.
fn still(storage: &Storage<TestPlatform>, acts: Counts, held_invalidations: usize) -> Turn<'_> {
    Turn {
        now_us: 0,
        acts,
        report: VolumeReport::default(),
        table_commands: 0,
        capture_lost: (LostTries::default(), 0),
        storage,
        session: OWN,
        held_invalidations,
        ending: false,
        stopped: &|| false,
        publish: &|_, _| unreachable!("a turn that publishes nothing"),
        refused: &|| false,
    }
}

/// A pass that left `idle` and came back to it ended, whether or not it published.
#[test]
fn an_ordered_pass_that_ends_short_of_its_instant_is_the_last_of_its_tenure() {
    let mut pass = Pass::new(PassStage::UnitsVerified);
    pass.plant();
    let hook = PASS_HOOK.get().unwrap();
    let idle = Some(Point::Idle);
    let empty = named_first().map(|named| NamedCheckpoint { units: 0, ..named });
    assert!(!hook(idle, None), "no checkpoint of the tenure is named");
    assert!(!hook(idle, empty), "no Publish names no unit");
    assert!(!pass.ordered(Order::Start, 1), "the order stands");
    assert!(!hook(None, named_first()), "a pass that runs goes on");
    assert!(hook(idle, named_first()), "no pass starts without an order");
    assert!(pass.ordered(Order::Start, 1));
    pass.answered(false);
    assert!(hook(idle, named_first()), "an order whose answer failed");
    assert!(pass.ordered(Order::Start, 2));
    pass.answered(true);
    assert!(!hook(idle, named_first()), "the order lets a pass start");
    assert!(!hook(idle, named_first()), "no pass started yet");
    assert!(!hook(Some(Point::WalkDone), named_first()));
    assert!(!hook(None, None));
    assert!(hook(idle, named_first()), "the pass ended abandoned");
    assert!(pass.ordered(Order::Start, 3));
    pass.answered(true);
    assert!(hook(idle, named_first()), "a tenure takes one order");
    assert_eq!(pass.unrecorded(), None);
    Pass::uproot();
}

/// The lane's hook unwinds where the end came ahead of it, where the pass is dropped while it waits, and where the
/// end came ahead of a release's answer.
#[test]
fn a_lane_at_its_instant_unwinds_at_an_earlier_end_and_at_the_drop_of_the_pass_it_waits_for() {
    for way in ["an earlier end", "a drop", "an end ahead of an answer"] {
        let mut pass = Pass::new(PassStage::PublishSubmitted);
        pass.plant();
        let (hook, lane) = (PASS_HOOK.get().unwrap(), LANE_HOOK.get().unwrap());
        assert!(hook(Some(Point::Idle), named_first()));
        assert!(pass.ordered(Order::Start, 1));
        pass.answered(true);
        assert!(!hook(None, named_first()), "the ordered pass runs");
        if way == "an earlier end" {
            pass.end();
        }
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let reached = std::panic::AssertUnwindSafe(|| lane(Point::PublishSubmitted));
            tell.send(std::panic::catch_unwind(reached).is_err())
        });
        if way != "an earlier end" {
            let begun = Reading::now();
            while pass.unrecorded().is_none() {
                assert!(begun.elapsed() < SPAN, "the lane holds");
                std::thread::yield_now();
            }
            pass.record(true, 0);
            assert!(pass.ordered(Order::Release, 1));
        }
        if way == "a drop" {
            drop(pass);
        } else {
            pass.end();
            pass.answered(true);
            assert!(pass.stated(0).stage.is_some() || way == "an earlier end");
        }
        let unwound = told.recv_timeout(SPAN);
        assert_eq!(unwound, Ok(true), "{way}");
        Pass::uproot();
    }
}

/// The watch of an armed tenure, turned by the case, with the seam's hook asked for the pass at `walk-done`. The
/// word names what comes across the owner's answers. In the row `an end` the duties' word of an end comes
/// between the turn that sampled the answer to a release and the turn that takes the worker's word on that
/// answer: the release ends no hold, as behind a stop. A receipt that looked at the stop alone ended it.
#[test]
fn a_release_ends_a_recorded_hold_once_behind_its_published_answer_and_on_no_ending_turn() {
    for across in [
        "nothing",
        "an earlier failure",
        "a failure",
        "a stop",
        "an end",
    ] {
        let setup = owner_setup();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let storage = crate::storage::owner_fixture::storage(8);
        assert_eq!(storage.with_suffix(opened).ok(), Some(true));
        let instant = Some(Instant::Pass(PassStage::WalkDone));
        let park = Box::new(|| panic!("a hold of the pass parks no owner"));
        let _watching = watching(Watch::of(&dir, &base, (1, KEYS), instant, park).unwrap());
        let hook = PASS_HOOK.get().unwrap();
        let (now, failing, ending) = (Cell::new(0), Cell::new(false), Cell::new(false));
        let (stops, stopping) = (Cell::new(false), Cell::new(false));
        let stopped = || stopping.get();
        let publish = |name: &str, bytes: &[u8]| {
            stopping.set(stops.get());
            match failing.get() {
                true => Err(std::io::Error::other("planted")),
                false => super::super::cell::state::publish(&dir, name, bytes),
            }
        };
        let turn = || Turn {
            now_us: now.get(),
            ending: ending.get(),
            stopped: &stopped,
            publish: &publish,
            ..still(&storage, Counts::default(), 0)
        };
        let read = || Record::read(&dir, &base, 1).unwrap().expect("a record");
        let look = || {
            now.set(now.get() + ASK_PERIOD_US);
            turned(turn);
            // The worker's piece runs on this thread, and its answer is taken, until the worker owes none.
            while worked(turn) {}
            read()
        };
        let order = |order| ordering(&dir, &base, 1, Some(order)).unwrap();
        let held = || hook(Some(Point::WalkDone), named_first());
        assert!(hook(Some(Point::Idle), named_first()));
        let start = order(Order::Start);
        assert_eq!(look().ask, Some(start));
        assert!(!hook(Some(Point::Idle), named_first()));
        if across == "an earlier failure" {
            failing.set(true);
            order(Order::Release);
            look();
            failing.set(false);
            assert!(held());
            look();
            look();
            assert!(held(), "a release that was taken ahead of the hold");
            continue;
        }
        assert!(held());
        ending.set(true);
        assert_eq!(look().ask, Some(start), "no record of a hold");
        ending.set(false);
        let asked = dir.join("cell-ask.1");
        std::fs::write(&asked, b"cut").unwrap();
        assert_eq!(look().ask, Some(start), "no reading of the ask");
        std::fs::remove_file(asked).unwrap();
        let early = order(Order::Release);
        assert_eq!(look().ask, None, "the hold's record");
        assert_eq!(look().ask, Some(early));
        assert!(held(), "a release given ahead of the hold's record");
        let release = order(Order::Release);
        ending.set(true);
        assert_eq!(look().ask, Some(early), "no order is taken");
        assert!(held());
        ending.set(false);
        failing.set(across == "a failure");
        stops.set(across == "a stop");
        let record = match across {
            "an end" => {
                now.set(now.get() + ASK_PERIOD_US);
                turned(turn);
                assert!(worked(turn), "the look's answer: the order is taken");
                ending.set(true);
                assert!(worked(turn), "the answer's publication");
                ending.set(false);
                read()
            }
            _ => look(),
        };
        failing.set(false);
        look();
        let expected = match across {
            "a failure" => (Some(early), Some(PassStage::WalkDone), true),
            _ => (Some(release), None, ["a stop", "an end"].contains(&across)),
        };
        let stage = record.pass.expect("an armed tenure's record").stage;
        assert_eq!((record.ask, stage, held()), expected, "{across}");
    }
}

#[test]
fn the_stream_s_variables_reach_the_unit_beside_streaming_alone_and_no_rounds_are_refused() {
    let stream = [
        ("INSTANT", "streaming"),
        ("STREAM_ROUNDS", "3"),
        ("STREAM_PACE_MS", "0"),
    ];
    let streaming = given(&stream).unwrap();
    assert_eq!((streaming.rounds, streaming.pace_ms), (3, 0));
    // Each variable is read once.
    let reads = RefCell::new(Vec::new());
    let counted = Given::read(&|name: &str| {
        reads.borrow_mut().push(name.to_owned());
        let held = (stream.iter()).find(|(short, _)| format!("KESTRIKE_CELL_{short}") == name);
        held.map(|(_, value)| std::ffi::OsString::from(value))
    });
    assert_eq!(counted, Ok(streaming));
    assert_eq!(
        *reads.borrow(),
        [
            "KESTRIKE_CELL_INSTANT",
            "KESTRIKE_CELL_POINT",
            "KESTRIKE_CELL_STREAM_ROUNDS",
            "KESTRIKE_CELL_STREAM_PACE_MS"
        ]
    );
    let passed = |name: &str, value: &str| (format!("KESTRIKE_CELL_{name}"), value.to_owned());
    assert_eq!(
        streaming.passed(),
        [
            passed("INSTANT", "streaming"),
            passed("STREAM_ROUNDS", "3"),
            passed("STREAM_PACE_MS", "0"),
        ]
    );
    let held = given(&[("INSTANT", "payload-write-outstanding"), stream[1]]).unwrap();
    assert_eq!(
        held.passed(),
        [passed("INSTANT", "payload-write-outstanding")]
    );
    assert!(Given::default().passed().is_empty());
    assert_eq!(Given::names().len(), 5);
    for (name, value) in [
        ("STREAM_ROUNDS", "0"),
        ("STREAM_ROUNDS", "two"),
        ("STREAM_PACE_MS", "-1"),
        ("STREAM_PACE_MS", "60001"),
    ] {
        let refused = given(&[("INSTANT", "streaming"), (name, value)]).unwrap_err();
        let admitted = format!("KESTRIKE_CELL_{name}: it admits a whole number");
        assert!(refused.starts_with(&admitted), "{value}: {refused}");
        for instant in [None, Some(("INSTANT", "suffix-write-outstanding"))] {
            let vars: Vec<_> = instant.into_iter().chain([(name, value)]).collect();
            let unread = given(&vars).unwrap();
            assert_eq!(
                (unread.rounds, unread.pace_ms),
                (20, 5),
                "{vars:?}: a start that streams nothing reads no variable of the stream"
            );
        }
    }
    let acts = acts();
    let longest = given(&[("INSTANT", "streaming"), ("STREAM_PACE_MS", "60000")]).unwrap();
    assert_eq!(longest.pace_ms, 60_000, "the longest pace a stream admits");
    let filled = super::instants::refilled(&acts);
    let last_fills = (0..KEYS).filter(|key| {
        let last = acts.steps().filter(|act| act.key == *key).last().unwrap();
        last.op == Op::Fill
    });
    assert_eq!(filled, last_fills.count() as u64);
    assert_eq!(streaming.refills(&acts), Some(3 * filled));
    assert_eq!(held.refills(&acts), Some(0));
}

/// What the watch's park saw on the owner's thread: how often it ran, the owner's record at its first run, and
/// the start units of the writes the simulated device held unexecuted at that run. `published` counts the
/// publications of the owner's record that the tenure tried, and `decided` the reads of the tenure's live stop,
/// which a hold takes at its decision, on a turn of an armed watch with its instant's operation outstanding.
#[derive(Default)]
struct Parked {
    times: Cell<u32>,
    record: RefCell<Option<Record>>,
    writes: RefCell<Vec<u64>>,
    lengths: RefCell<Vec<u64>>,
    published: Cell<u32>,
    decided: Cell<u32>,
}

impl Parked {
    /// The byte ranges of the held writes in the payload, which follows the delta region. The owner's turns
    /// submit journal and checkpoint writes, so one of them may be held beside a fill's payload write.
    fn payloads(&self) -> Vec<[u64; 2]> {
        let payload = delta_region(&acts()).end;
        let (writes, lengths) = (self.writes.borrow(), self.lengths.borrow());
        let held = writes.iter().zip(lengths.iter());
        held.filter(|(unit, _)| **unit >= payload)
            .map(|(unit, length)| [unit * 4096, unit * 4096 + length])
            .collect()
    }
}

/// How the publications of the owner's record fail, each with an error that carries no conflict of names.
#[derive(Clone, Copy, PartialEq)]
enum Failing {
    /// Every publication fails ahead of its rename, with nothing written.
    Ahead,
    /// Every publication fails behind its rename, with the record at its name.
    Behind,
    /// The first publication fails ahead of its rename, while a file of another writer takes the record's staging
    /// name, and each later one is written.
    Once,
}

/// The bytes of the other writer's file that [`Failing::Once`] leaves at the staging name.
const OTHER: &[u8] = b"another writer's record\n";

/// What the tenure's live stop reads from the turn the wire takes the fixture's act, behind that turn's tick.
#[derive(Clone, Copy, PartialEq)]
enum Live {
    /// The unit's stop is asked.
    Asked,
    /// The unit's stop is not asked, and the first read of it leaves the device gone, so the host loop's exit
    /// predicate names the lost volume.
    Lost,
    /// The unit's stop is not asked, and the read lowers the requested flag behind the latched drain, so the
    /// turn's own word alone states the stop.
    Drained,
}

/// What `first` plants in its tenure: the instant, the act that stalls the journal's writes, how the record's
/// publications fail, the act at which a stop is requested, and the act from which the live stop reads its word.
type Planted = (
    Option<Instant>,
    Option<Request>,
    Option<Failing>,
    Option<Request>,
    Option<(Request, Live)>,
);

/// `first` runs start 1 under the watch of `instant` while a client fills the pattern and then does as `after`
/// says. A park ends the tenure as a kill does: no device command executes from then on, and the stop is raised.
/// From the turn the wire takes `stalled` until it takes a get, no write of a journal block executes. With
/// `failing`, the publications of the owner's record fail as it says. From the turn the wire takes `stopping`,
/// a stop of the tenure is requested. From the turn the wire takes the act of `live`, the tenure's live stop
/// reads as `live` says; the rig's flags stay as they are. Each trigger applies whatever the others name. Where
/// an ask stands ahead of the tenure, the client fills once the owner tried a publication of its record.
fn first<T: Send>(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    planted: Planted,
    after: impl FnOnce(&mut Clocked, Result<(), String>) -> T + Send,
) -> (Tenured, Result<T, String>, Rc<Parked>) {
    first_armed(setup, rig, doubled, (planted, KEYS), after)
}

/// `first_armed` is [`first`] with a watch that arms at half of `keys`.
fn first_armed<T: Send>(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    ((instant, stalled, failing, stopping, live), keys): (Planted, u64),
    after: impl FnOnce(&mut Clocked, Result<(), String>) -> T + Send,
) -> (Tenured, Result<T, String>, Rc<Parked>) {
    let acts = acts();
    let held = Held::default();
    held.hook(rig, delta_region(&acts));
    let stop = Arc::new(AtomicBool::new(false));
    let requested = Arc::new(AtomicBool::new(false));
    let late = Rc::new(Cell::new(false));
    if stalled.is_some() || stopping.is_some() || live.is_some() {
        let (writes, asked) = (Rc::clone(&held.removals), Arc::clone(&requested));
        let reached = Rc::clone(&late);
        let link: Link = Box::new(move |(request, ended), _| {
            let Some(request) = request else {
                return;
            };
            let taken = |at: Option<Request>| ended.is_none() && at == Some(request);
            if taken(stalled) {
                writes.set(true);
            }
            if taken(stopping) {
                asked.store(true, Ordering::Release);
            }
            if taken(live.map(|(at, _)| at)) {
                reached.set(true);
            }
            if request.op == Op::Get {
                writes.set(false);
            }
        });
        PLANT.with(|planted| {
            *planted.borrow_mut() = Plant {
                link: Some(link),
                ..Plant::default()
            }
        });
    }
    let losing = Rc::clone(&held.control);
    let parked = Rc::new(Parked::default());
    let (deciding, lowered) = (Rc::clone(&parked), Arc::clone(&requested));
    let live_stop = move || {
        deciding.decided.set(deciding.decided.get() + 1);
        match live {
            Some((_, Live::Asked)) => late.get(),
            Some((_, Live::Lost)) if late.get() => {
                if let Some(control) = losing.borrow().as_ref() {
                    control.set_gone();
                }
                false
            }
            Some((_, Live::Drained)) if late.get() => {
                lowered.store(false, Ordering::Release);
                false
            }
            _ => false,
        }
    };
    let (seen, killing, raised) = (
        Rc::clone(&parked),
        Rc::clone(&held.killed),
        Arc::clone(&stop),
    );
    let dir = setup.state.clone();
    let recorded = dir.clone();
    let control = Rc::clone(&held.control);
    let park = Box::new(move || {
        seen.times.set(seen.times.get() + 1);
        *seen.record.borrow_mut() = Record::read(&recorded, &based(&recorded), 1).unwrap();
        let unexecuted = (control.borrow().as_ref())
            .map(|control| control.candidates(Stage::Execute))
            .unwrap_or_default();
        let writes = unexecuted.iter().map(|candidate| candidate.0);
        let writes: Vec<_> = writes.filter(|bytes| bytes[10] == 1).collect();
        *seen.writes.borrow_mut() = (writes.iter())
            .map(|bytes| u64::from_be_bytes([0, 0, 0, 0, 0, bytes[13], bytes[14], bytes[15]]))
            .collect();
        *seen.lengths.borrow_mut() = (writes.iter())
            .map(|bytes| 512 * u64::from(u16::from_be_bytes([bytes[11], bytes[12]])))
            .collect();
        killing.set(true);
        raised.store(true, Ordering::Release);
    });
    let tried = Arc::new(AtomicU32::new(0));
    let trying = Arc::clone(&tried);
    let refusing = move |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        if !name.starts_with("cell-instant.") {
            return put(dir, name, bytes, form);
        }
        let attempt = trying.fetch_add(1, Ordering::AcqRel) + 1;
        let full = || Err(std::io::ErrorKind::StorageFull.into());
        match failing {
            Some(Failing::Ahead) => full(),
            Some(Failing::Behind) => put(dir, name, bytes, form).and_then(|()| full()),
            Some(Failing::Once) if attempt == 1 => {
                std::fs::write(dir.join(format!("{name}.tmp")), OTHER)?;
                full()
            }
            Some(Failing::Once) | None => put(dir, name, bytes, form),
        }
    };
    let watch = Watch::of(&dir, &based(&dir), (1, keys), instant, park).unwrap();
    let watching = watching(watch);
    let (asked_ahead, waiting) = (dir.join("cell-ask.1").exists(), Arc::clone(&tried));
    let (tenured, answered) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _requested = Raised(&requested);
            let mut remote = remote(&dir)?;
            let session = opening(&dir, 1).session.ok_or("no session")?;
            let begun = Reading::now();
            while asked_ahead && waiting.load(Ordering::Acquire) == 0 {
                if begun.elapsed() > SPAN {
                    return Err("the owner tried no publication for the ask ahead of it".to_owned());
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let filled = fill(&mut remote, &dir, (&header(), session), &acts);
            Ok(after(&mut remote, filled))
        });
        let turns = PacedTicks::default();
        let run = Run {
            pattern: super::commands::counted(&acts),
            stop: Some(&stop),
            requested: Some(&requested),
            stops_at_open: false,
            publish: &refusing,
            asked: Some(&live_stop),
            patience_us: match instant {
                Some(instant) if instant.held() => 200_000,
                _ => 10_000_000,
            },
            serving_clock: &Paced::open,
            ticks_ns: &|| turns.read(),
            ..Run::of(1)
        };
        let tenured = tenured_by(rig, doubled, setup, run);
        (tenured, client.join().unwrap())
    });
    drop(watching);
    unhooked();
    parked.published.set(tried.load(Ordering::Acquire));
    (tenured, answered, parked)
}

/// A change of a hold's record that leaves it a record no hold writes.
type Change<'c> = Box<dyn Fn(&mut Record) + 'c>;

/// `as_hold` turns `record` into the record that a hold at `payload-write-outstanding` writes: the word with no
/// ask's number, one payload write outstanding, a fill in flight with its one range, and no reuse.
fn as_hold(mut record: Record, range: [u64; 2]) -> Record {
    record.instant = Instant::PayloadWrite.word().to_owned();
    (record.ask, record.reuse, record.ranges) = (None, None, vec![range]);
    record.outstanding.payload_writes = 1;
    record.in_flight = Some(Flight {
        op: Op::Fill.word().to_owned(),
        key: 0,
        version: 1,
        offered: true,
    });
    record
}

/// `answered` waits for the owner's record of start `ordinal` that answers ask `number`.
fn answered(dir: &Path, ordinal: u64, number: u64) -> Result<Record, String> {
    let begun = Reading::now();
    loop {
        match Record::read(dir, &based(dir), ordinal)? {
            Some(record) if record.ask == Some(number) => return Ok(record),
            _ if begun.elapsed() > SPAN => return Err(format!("ask {number} stayed unanswered")),
            _ => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

#[test]
fn each_held_instant_parks_the_owner_behind_a_record_of_its_outstanding_write() {
    for instant in [Instant::PayloadWrite, Instant::SuffixWrite] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let held = (Some(instant), None, None, None, None);
        let (tenured, filled, parked) =
            first(&setup, &mut rig, &mut doubled, held, |_, filled| filled);
        let word = instant.word();
        assert_eq!(parked.times.get(), 1, "{word}: {tenured:?}");
        assert!(
            matches!(tenured.stopped, Stopped::Unproven(_)),
            "{word}: the parked owner ends as a killed one: {tenured:?}"
        );
        assert!(
            filled.unwrap().is_err(),
            "{word}: the act in flight at the hold has no reply"
        );
        let record = parked.record.borrow().clone();
        let record = record.expect("the record stands ahead of the park");
        assert_eq!((record.instant.as_str(), record.ask), (word, None));
        let outstanding = record.outstanding.of_kind(instant).unwrap();
        assert!(outstanding > 0, "{word}: {record:?}");
        let rows = ledger(&setup.state).lines.len() as u64;
        assert_eq!(rows, record.acked, "{word}: a row for each acknowledgment");
        assert!(record.acked >= KEYS / 2, "{word}: {record:?}");
        assert!(record.owed <= record.acked, "{word}: {record:?}");
        assert_eq!(record.session, opening(&setup.state, 1).session.unwrap());
        assert_eq!((record.unlisted_rise, record.reuse), (0, None), "{word}");
        match instant {
            Instant::PayloadWrite => {
                assert_eq!(record.acked, KEYS / 2, "the first fill behind the arming");
                let next = acts().steps().nth(KEYS as usize / 2).unwrap();
                let flight = record.in_flight.as_ref().expect("a fill in flight");
                assert_eq!(
                    (flight.op.as_str(), flight.key, flight.version),
                    ("fill", next.key, next.version)
                );
                assert_eq!(record.ranges.len(), 1, "the fill's one extent: {record:?}");
                let [start, end] = record.ranges[0];
                assert!(start < end && (end - start).is_multiple_of(4096));
                let writes = parked.payloads();
                assert!(
                    writes.len() == 1 && start <= writes[0][0] && writes[0][1] <= end,
                    "the device holds one payload write unexecuted, inside the recorded range: {writes:?}"
                );
            }
            _ => {
                assert!(record.journal.persisted < record.journal.head, "{record:?}");
                let journal = delta_region(&acts());
                let writes = parked.writes.borrow();
                assert!(
                    writes.iter().any(|unit| journal.contains(unit)),
                    "the device holds a journal block's write unexecuted: {writes:?} in {journal:?}"
                );
            }
        }
    }
}

#[test]
fn a_hold_at_a_fill_of_one_transfer_records_the_device_range_of_the_pending_write() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let acts = acts();
    let key = (1..KEYS).find(|key| acts.length(*key) <= 4096 + 64);
    let key = key.expect("a key of the small class");
    let crash = (Some(Instant::PayloadWrite), None, None, None, None);
    let armed = (crash, 2 * key);
    let (tenured, _, parked) =
        first_armed(&setup, &mut rig, &mut doubled, armed, |_, filled| filled);
    assert_eq!(parked.times.get(), 1, "{tenured:?}");
    let record = parked.record.borrow().clone();
    let record = record.expect("the record stands ahead of the park");
    let flight = record.in_flight.as_ref().expect("a fill in flight");
    assert_eq!(
        (record.acked, flight.key),
        (key, key),
        "the hold arms at the small key's first fill"
    );
    let pending = parked.payloads();
    assert_eq!(
        pending.len(),
        1,
        "one payload write is pending: {pending:?}"
    );
    assert_eq!(
        record.ranges, pending,
        "the recorded range is the device range of the pending payload write"
    );
}

#[test]
fn a_hold_parks_the_owner_behind_a_publication_that_failed_ahead_of_its_rename_or_behind_it() {
    for behind in [false, true] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let failing = if behind {
            Failing::Behind
        } else {
            Failing::Ahead
        };
        let held = (Some(Instant::PayloadWrite), None, Some(failing), None, None);
        let (tenured, filled, parked) =
            first(&setup, &mut rig, &mut doubled, held, |_, filled| filled);
        assert_eq!(
            parked.times.get(),
            1,
            "{behind}: the owner parks behind its attempt: {tenured:?}"
        );
        assert!(
            matches!(tenured.stopped, Stopped::Unproven(_)),
            "{behind}: {tenured:?}"
        );
        assert!(
            filled.unwrap().is_err(),
            "{behind}: the act in flight at the hold has no reply"
        );
        assert_eq!(parked.payloads().len(), 1, "{behind}: the write stays held");
        let seen = parked.record.borrow().clone();
        let left = Record::read(&setup.state, &based(&setup.state), 1).unwrap();
        assert_eq!(seen, left, "{behind}: no publication follows the park");
        match behind {
            false => assert_eq!(left, None, "no record stands, and none is relayed"),
            true => {
                let record = left.expect("the record stands behind its rename");
                let word = Instant::PayloadWrite.word();
                assert_eq!((record.instant.as_str(), record.ask), (word, None));
                assert!(record.outstanding.payload_writes > 0, "{record:?}");
            }
        }
    }
}

#[test]
fn a_failed_publication_ends_the_tenure_s_publications_and_another_writer_s_staging_file_stays() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let staging = dir.join("cell-instant.1.tmp");
    let once = (None, None, Some(Failing::Once), None, None);
    let (tenured, asked, parked) = first(&setup, &mut rig, &mut doubled, once, |_, filled| {
        filled?;
        let number = ask(&dir, &base, 1)?;
        let begun = Reading::now();
        while !staging.exists() {
            if begun.elapsed() > SPAN {
                return Err("the owner tried no publication".to_owned());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        // The ask stands above the answered number through twenty more of the owner's looks.
        std::thread::sleep(Duration::from_micros(20 * ASK_PERIOD_US));
        Ok::<_, String>(number)
    });
    assert_eq!(asked.unwrap(), Ok(1), "{tenured:?}");
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(
        std::fs::read(&staging).ok().as_deref(),
        Some(OTHER),
        "the other writer's file stands with its bytes"
    );
    assert_eq!(
        parked.published.get(),
        1,
        "no second publication is tried behind the one that failed"
    );
    assert_eq!(
        Record::read(&dir, &base, 1),
        Ok(None),
        "the ask behind the failed publication gets no answer"
    );
}

#[test]
fn an_ask_behind_an_answer_whose_ask_s_entry_is_gone_is_numbered_above_it_and_answered_afresh() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let unarmed = (None, None, None, None, None);
    let (tenured, asked, _) = first(&setup, &mut rig, &mut doubled, unarmed, |_, filled| {
        filled?;
        let first = ask(&dir, &base, 1)?;
        let answer = answered(&dir, 1, first)?;
        std::fs::remove_file(dir.join("cell-ask.1")).map_err(|error| error.to_string())?;
        let second = ask(&dir, &base, 1)?;
        let afresh = match second > first {
            true => answered(&dir, 1, second)?.ask,
            false => None,
        };
        Ok::<_, String>((first, answer.ask, second, afresh))
    });
    assert_eq!(
        asked.unwrap(),
        Ok((1, Some(1), 2, Some(2))),
        "the ask behind the answered record takes the number above the answer: {tenured:?}"
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
}

#[test]
fn a_start_behind_a_refused_open_alone_stands_behind_no_earlier_start_and_arms_its_hold() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    rig.driver_refused = Some(super::super::cell::owner::Refused::new("driver-start"));
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
    assert_eq!(tenured.open, Opened::Refused, "{tenured:?}");
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let behind = earlier(&dir, &base, 2).map(|found| found.map(|(before, _)| before));
    assert_eq!(behind, Ok(None), "a refused open is no earlier start");
    let held = Some(Instant::PayloadWrite);
    let watch = Watch::of(&dir, &base, (2, KEYS), held, Box::new(|| ())).unwrap();
    assert!(
        watch.armed(KEYS / 2) && !watch.armed(KEYS / 2 - 1),
        "the start behind the refused open arms at half of the first fills"
    );
}

#[test]
fn an_open_record_that_leaves_its_name_between_the_listing_and_its_read_refuses_the_lookup_of_an_earlier_start()
 {
    use super::super::cell::state;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    // The open record of a start 2 that was refused: the first start's record under the second ordinal.
    let first = state::read(&dir, "cell-open.1").unwrap();
    let first = first.expect("the open record of start 1");
    let mut open: serde_json::Value = serde_json::from_str(first.trim_end()).unwrap();
    open["ordinal"] = 2.into();
    (open["open"], open["reason_code"]) = ("refused".into(), "custody".into());
    (open["generation"], open["session"]) = (serde_json::Value::Null, serde_json::Value::Null);
    let refused = format!("{open}\n");
    state::publish(&dir, "cell-open.2", refused.as_bytes()).unwrap();
    let found = || earlier(&dir, &base, 3).map(|found| found.map(|(before, _)| before));
    assert_eq!(
        found(),
        Ok(Some(1)),
        "an open record that stands and reads refused is passed over"
    );
    let listed = Rc::new(Cell::new(0));
    let (counted, gone) = (Rc::clone(&listed), dir.join("cell-open.2"));
    let leaving = move |reader: &str| {
        assert_eq!(reader, "earlier");
        counted.set(counted.get() + 1);
        std::fs::remove_file(&gone).unwrap();
    };
    LISTED.with(|hook| *hook.borrow_mut() = Some(Box::new(leaving)));
    let left = found();
    LISTED.with(|hook| hook.borrow_mut().take());
    assert_eq!(
        listed.get(),
        1,
        "the hook runs once, between the listing and the first read"
    );
    let refusal =
        left.expect_err("an open record that the listing named and the read does not find");
    assert!(
        refusal.contains("cell-open.2 left its name behind the listing"),
        "{refusal}"
    );
    assert_eq!(
        found(),
        Ok(Some(1)),
        "with the record gone ahead of the listing, the lookup names the start whose open stands"
    );
}

/// The kinds of record that the lookup counts beside the open records, by hand.
const COUNTED: [&str; 7] = [
    "endings",
    "hold",
    "pending",
    "fence",
    "overwrite",
    "readback",
    "late",
];

/// `standing` runs the tenure of a start 1 that opens cold and returns its state directory's setup with the text
/// of an accepted open record of the start `ordinal`: the first start's record under that ordinal.
fn standing() -> (Setup, impl Fn(u64) -> String) {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let first = super::super::cell::state::read(&setup.state, "cell-open.1").unwrap();
    let first = first.expect("the open record of start 1");
    let accepted = move |ordinal: u64| {
        let mut open: serde_json::Value = serde_json::from_str(first.trim_end()).unwrap();
        open["ordinal"] = ordinal.into();
        format!("{open}\n")
    };
    (setup, accepted)
}

/// The refusal of the lookup for the record of `kind` that stands with no open record of the start `start`.
fn unopened<T>(kind: &str, start: u64) -> Result<T, String> {
    let name = record_name(kind, start);
    Err(format!("{name} stands with no open record of its start"))
}

/// An entry of a counted kind shows an accepted open of its start, whatever it holds: the lookup reads its name.
/// With no open record of that start it refuses the lookup where the start lies above the one that would answer,
/// and where no open answers at all. Beside the open record of its own start, and below the start that answers,
/// it refuses nothing. A lookup that left one kind out would answer start 1 above that kind's entry, and one
/// that refused every such entry would refuse the entry below the answering open. Of the entries of two kinds at
/// two lost starts the lookup names the later start's, and of two at one lost start the kind that it lists first.
/// A lookup that kept the first kind's start would answer the open between the two starts, and one that took the
/// later kind on a tie would name the hold entry.
#[test]
fn a_counted_record_with_no_open_of_its_start_refuses_the_lookup_above_the_start_that_would_answer_and_not_below_it()
 {
    use super::super::cell::state;
    let rowed = DISK.iter().all(|kind| COUNTED.contains(kind));
    assert!(rowed, "a kind of the recording disk with no row here");
    let (setup, accepted) = standing();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    // A state directory that holds no open record.
    let bare = owner_setup();
    let none = based(&bare.state);
    let found = |dir: &Path, base, ordinal| {
        earlier(dir, base, ordinal).map(|found| found.map(|(before, _)| before))
    };
    for kind in COUNTED {
        for held in [&b""[..], &b"{}\n"[..]] {
            let row = format!("{kind}, an entry of {} bytes", held.len());
            let lays = |dir: &Path, start: u64| {
                std::fs::write(dir.join(record_name(kind, start)), held).unwrap();
            };
            let leaves = |dir: &Path, name: &str| std::fs::remove_file(dir.join(name)).unwrap();
            lays(&dir, 1);
            assert_eq!(found(&dir, &base, 2), Ok(Some(1)), "{row}: beside its open");
            leaves(&dir, &record_name(kind, 1));
            lays(&dir, 2);
            assert_eq!(found(&dir, &base, 3), unopened(kind, 2), "{row}: above");
            state::publish(&dir, "cell-open.3", accepted(3).as_bytes()).unwrap();
            assert_eq!(found(&dir, &base, 4), Ok(Some(3)), "{row}: below");
            leaves(&dir, "cell-open.3");
            leaves(&dir, &record_name(kind, 2));
            lays(&bare.state, 1);
            let refused = found(&bare.state, &none, 2);
            assert_eq!(refused, unopened(kind, 1), "{row}: with no open at all");
            leaves(&bare.state, &record_name(kind, 1));
        }
    }
    let lays = |kind: &str, start: u64| {
        std::fs::write(dir.join(record_name(kind, start)), b"").unwrap();
    };
    let leaves = |name: String| std::fs::remove_file(dir.join(name)).unwrap();
    state::publish(&dir, "cell-open.3", accepted(3).as_bytes()).unwrap();
    lays("endings", 2);
    lays("fence", 4);
    assert_eq!(
        found(&dir, &base, 5),
        unopened("fence", 4),
        "opens at 1 and 3, an endings entry at 2 and a fence entry at 4"
    );
    leaves(record_name("fence", 4));
    leaves(record_name("open", 3));
    lays("hold", 2);
    assert_eq!(
        found(&dir, &base, 3),
        unopened("endings", 2),
        "an endings entry and a hold entry at the one lost start 2"
    );
    leaves(record_name("endings", 2));
    leaves(record_name("hold", 2));
    assert_eq!(
        (found(&dir, &base, 4), found(&bare.state, &none, 2)),
        (Ok(Some(1)), Ok(None)),
        "with each entry gone both directories answer as before"
    );
}

/// The owner of a start below the asked one publishes its accepted open and then a record of each counted kind,
/// all behind the lookup's listings of those kinds and ahead of its listing of the open records. No record left
/// the directory, so the lookup refuses no entry and answers that start. A lookup that listed the open records
/// first would hold no open of that start beside its entries, and would refuse the first of them. An owner with no
/// recording disk publishes its open and an endings record alone, and that start answers too: a lookup that listed
/// the open records first and once more for an entry of [`DISK`] would refuse the endings entry.
#[test]
fn an_open_and_an_entry_of_each_counted_kind_that_a_start_below_publishes_between_the_lookup_s_listings_answer_it_with_that_start()
 {
    use super::super::cell::state;
    for entries in [&COUNTED[..], &["endings"][..]] {
        let (setup, accepted) = standing();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let found = || earlier(&dir, &base, 3).map(|found| found.map(|(before, _)| before));
        assert_eq!(found(), Ok(Some(1)), "ahead of the owner of start 2");
        let between = Rc::new(Cell::new(0));
        let (counted, held) = (Rc::clone(&between), dir.clone());
        let publishing = move |reader: &str| {
            assert_eq!(reader, "earlier");
            counted.set(counted.get() + 1);
            state::publish(&held, "cell-open.2", accepted(2).as_bytes()).unwrap();
            for kind in entries {
                std::fs::write(held.join(record_name(kind, 2)), b"").unwrap();
            }
        };
        BETWEEN.with(|hook| *hook.borrow_mut() = Some(Box::new(publishing)));
        let answered = found();
        BETWEEN.with(|hook| hook.borrow_mut().take());
        assert_eq!(
            between.get(),
            1,
            "the hook runs once, behind the last listing of a counted kind"
        );
        assert_eq!(
            answered,
            Ok(Some(2)),
            "an open that came between the listings with {entries:?} is no lost record"
        );
        assert_eq!(
            found(),
            Ok(Some(2)),
            "and a lookup behind {entries:?} answers the same"
        );
    }
}

/// A `start` holds its stream to the start it stands behind through the lookup, so the lookup's refusal is the
/// stream check's. Beside the open record of start 1, a gated owner's accepted open, the check reads that
/// start's word, the one record that its owner's entry lodged on its instant, and takes that start's stream
/// alone. A start 1 that left neither record refuses the next start whatever stream it is given: a record
/// that is gone does not read as no stream, so a start with no stream is not admitted behind a start that
/// streamed, and a start with that start's own stream is refused for the missing record and not for another
/// stream. So does a start 1 with both records. Behind the record of a start that was given no instant, a
/// start with no stream is accepted and a stream is refused. Behind the armed record of a stream, that stream
/// is accepted and no stream and another stream are refused.
/// With the open record gone, an entry of a counted kind at start 1 refuses the next start whatever stream it is
/// given. With no such entry the start is passed over and every stream is taken.
///
/// A check that reads an absent armed record as no stream accepts the start with no stream in the first and
/// in the fourth row of the rows below.
#[test]
fn the_stream_check_of_the_next_start_is_refused_where_a_counted_record_stands_with_no_open_record_of_its_start()
 {
    use super::super::cell::state;
    let (setup, _) = standing();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    // Start 1 is the last start of the history, so the check is the one of start 2.
    started(&dir, &base, 1);
    let streams = [
        Given::default(),
        given(&[("INSTANT", "streaming")]).unwrap(),
        given(&[("INSTANT", "streaming"), ("STREAM_ROUNDS", "3")]).unwrap(),
    ];
    let checked = || streams.map(|given| same_stream(&dir, &base, &given));
    let words = ["cell-armed.1", "cell-given.1"].map(|name| dir.join(name));
    let unworded = || {
        for word in &words {
            if word.exists() {
                std::fs::remove_file(word).unwrap();
            }
        }
    };
    let neither: Result<(), String> = Err(
        "start 1 left neither cell-armed.1 nor cell-given.1: its open was accepted, and the owner of a gated \
         start lodges one of the two, where the owner of a returned host's start lodges neither"
            .to_owned(),
    );
    let both: Result<(), String> = Err(
        "cell-armed.1 and cell-given.1 both stand, and a gated start leaves one of the two"
            .to_owned(),
    );
    let refused_for = |checked: &Result<(), String>, armed: &str, given: &str| {
        let why = checked.as_ref().unwrap_err();
        let stated = format!("start 1 of the cycle was armed with {armed}");
        why.contains(&stated) && why.ends_with(&format!("it is given {given}"))
    };
    // The fixture's tenure ran with no owner's entry, so start 1 left no record on its instant.
    assert_eq!(
        checked(),
        [neither.clone(), neither.clone(), neither.clone()],
        "an accepted gated start that left no record on its instant"
    );
    // Start 1 as a start that was given no instant leaves it.
    assert_eq!(Armed::lodged(&dir, &base, 1, &Given::default()), Ok(()));
    let [plain, streaming, _] = checked();
    assert_eq!(plain, Ok(()), "start 1 was given no instant, by its record");
    assert!(
        refused_for(&streaming, "no stream", "stream rounds 20"),
        "{streaming:?}"
    );
    // Start 1 as a start that was given a stream leaves it.
    unworded();
    assert_eq!(Armed::lodged(&dir, &base, 1, &streams[1]), Ok(()));
    let [plain, streaming, other] = checked();
    assert_eq!(streaming, Ok(()), "the stream of start 1");
    assert!(
        refused_for(&plain, "stream rounds 20", "no stream"),
        "{plain:?}"
    );
    assert!(
        refused_for(&other, "stream rounds 20", "stream rounds 3"),
        "{other:?}"
    );
    // The armed record of the start that streamed is gone.
    unworded();
    assert_eq!(
        checked(),
        [neither.clone(), neither.clone(), neither.clone()],
        "a start with no stream, with the lost stream and with another behind a start whose record is gone"
    );
    // Both records at one start.
    assert_eq!(Armed::lodged(&dir, &base, 1, &streams[1]), Ok(()));
    let armed = state::read(&dir, "cell-armed.1").unwrap().unwrap();
    unworded();
    assert_eq!(Armed::lodged(&dir, &base, 1, &Given::default()), Ok(()));
    state::publish(&dir, "cell-armed.1", armed.as_bytes()).unwrap();
    assert_eq!(checked(), [both.clone(), both.clone(), both]);
    unworded();
    std::fs::remove_file(dir.join("cell-open.1")).unwrap();
    let passed = [Ok(()), Ok(()), Ok(())];
    assert_eq!(checked(), passed, "no record of start 1's open");
    for kind in COUNTED {
        std::fs::write(dir.join(record_name(kind, 1)), b"").unwrap();
        let refused = [unopened(kind, 1), unopened(kind, 1), unopened(kind, 1)];
        assert_eq!(checked(), refused);
        std::fs::remove_file(dir.join(record_name(kind, 1))).unwrap();
    }
}

/// The check of a plain cycle looks twice: it lists the kinds of a crash exercise's records, and then asks
/// each accepted start for the record on its instant. Start 1 was given a payload's instant and its armed
/// record is gone at the listing, which so names nothing. The record comes to stand between the two looks,
/// and the look at start 1 reads it: the check refuses the cycle with that record's name, as its listing
/// would have. A look that asked the start and dropped its answer passed the cycle as one of plain starts.
/// The controls: with no record on the start's instant the cycle is refused for that start, and with the
/// record of a start that was given no instant it passes.
#[test]
fn the_check_of_a_plain_cycle_refuses_an_armed_record_that_comes_to_stand_between_its_listing_and_its_look_at_the_start()
 {
    let (setup, _) = standing();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    started(&dir, &base, 1);
    let payload = given(&[("INSTANT", Instant::PayloadWrite.word())]).unwrap();
    let unworded = crashless(&dir, Some(&base)).unwrap_err();
    assert!(
        unworded.starts_with("start 1 left neither cell-armed.1 nor cell-given.1"),
        "{unworded}"
    );
    let looks = Rc::new(Cell::new(0));
    let (counted, held, cycle) = (Rc::clone(&looks), dir.clone(), base.clone());
    let returning = move |reader: &str| {
        if reader == "crashless" {
            counted.set(counted.get() + 1);
            assert_eq!(Armed::lodged(&held, &cycle, 1, &payload), Ok(()));
        }
    };
    LISTED.with(|hook| *hook.borrow_mut() = Some(Box::new(returning)));
    let between = crashless(&dir, Some(&base));
    LISTED.with(|hook| hook.borrow_mut().take());
    assert_eq!(looks.get(), 1, "the hook runs once, behind the listing");
    let refused = between.unwrap_err();
    assert!(
        refused.starts_with("cell-armed.1 stands: "),
        "the record that came to stand behind the listing: {refused}"
    );
    assert_eq!(
        crashless(&dir, Some(&base)),
        Err(refused),
        "the listing of a later check names the same record in the same words"
    );
    std::fs::remove_file(dir.join("cell-armed.1")).unwrap();
    assert_eq!(Armed::lodged(&dir, &base, 1, &Given::default()), Ok(()));
    assert_eq!(
        crashless(&dir, Some(&base)),
        Ok(()),
        "a start that was given no instant, by its record"
    );
}

/// An owner's watch reads the start it stands behind through the lookup, so the lookup's refusal is the watch's.
/// Behind the open record of start 1 the watch of start 2 arms no hold. With that record gone, an entry of a
/// counted kind at start 1 gives the owner of start 2 no watch. With no such entry the start is passed over, and
/// the watch arms as a first start's does.
#[test]
fn an_owner_s_watch_is_refused_where_a_counted_record_stands_with_no_open_record_of_its_start() {
    let (setup, _) = standing();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let held = Some(Instant::PayloadWrite);
    let watched = || {
        let watch = Watch::of(&dir, &base, (2, KEYS), held, Box::new(|| ()));
        watch.map(|watch| watch.armed(KEYS / 2))
    };
    assert_eq!(watched(), Ok(false), "behind the open record of start 1");
    std::fs::remove_file(dir.join("cell-open.1")).unwrap();
    assert_eq!(watched(), Ok(true), "no record of start 1's open");
    for kind in COUNTED {
        std::fs::write(dir.join(record_name(kind, 1)), b"").unwrap();
        assert_eq!(watched(), unopened(kind, 1));
        std::fs::remove_file(dir.join(record_name(kind, 1))).unwrap();
    }
}

#[test]
fn a_tenure_that_is_stopping_holds_at_no_instant() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let acts = acts();
    let armed = acts.steps().nth(KEYS as usize / 2).unwrap();
    let stopping = (
        Some(Instant::PayloadWrite),
        None,
        None,
        Some(asked(&acts, armed)),
        None,
    );
    let (tenured, _, parked) = first(&setup, &mut rig, &mut doubled, stopping, |_, _| ());
    assert_eq!(
        parked.times.get(),
        0,
        "the stop was requested on the turn the wire took the first fill behind the arming: {tenured:?}"
    );
    let left = Record::read(&setup.state, &based(&setup.state), 1);
    assert_eq!(left, Ok(None), "{tenured:?}");
    let rows = ledger(&setup.state).lines.len() as u64;
    assert!(
        rows >= KEYS / 2,
        "the tenure was armed when its stop was requested: {rows} rows"
    );
    assert!(
        parked.decided.get() >= 1,
        "a hold of the stopping tenure read the stop with a payload write outstanding"
    );
}

#[test]
fn a_stop_behind_the_turn_s_tick_that_the_hold_s_own_read_sees_parks_no_owner() {
    for live in [Live::Asked, Live::Lost, Live::Drained] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let acts = acts();
        let armed = acts.steps().nth(KEYS as usize / 2).unwrap();
        // The drain's row requests the stop on the turn of the armed fill, which latches the drain there.
        let requested = (live == Live::Drained).then(|| asked(&acts, armed));
        let behind_tick = (
            Some(Instant::PayloadWrite),
            None,
            None,
            requested,
            Some((asked(&acts, armed), live)),
        );
        let (tenured, filled, parked) =
            first(&setup, &mut rig, &mut doubled, behind_tick, |_, filled| {
                filled
            });
        assert_eq!(
            parked.times.get(),
            0,
            "the hold reads the stop that neither flag of the tick holds: {tenured:?}"
        );
        assert!(parked.decided.get() >= 1, "a hold reached its decision");
        let left = Record::read(&setup.state, &based(&setup.state), 1);
        assert_eq!(left, Ok(None), "{tenured:?}");
        let rows = ledger(&setup.state).lines.len() as u64;
        assert!(rows >= KEYS / 2, "the tenure was armed: {rows} rows");
        match live {
            // The unit's stop is only asked here, so the tenure serves the pattern to its end.
            Live::Asked => {
                assert_eq!(filled.unwrap(), Ok(()), "{tenured:?}");
                assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
            }
            Live::Lost => assert!(
                filled.unwrap().is_err(),
                "the host loop ends the tenure of the lost volume: {tenured:?}"
            ),
            // The requested flag is lowered at the hold's read, so the latched drain alone held the hold.
            Live::Drained => {}
        }
    }
}

#[test]
fn a_tenure_with_no_instant_holds_at_none_and_writes_its_record_only_behind_an_ask() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let unarmed = (None, None, None, None, None);
    let (tenured, asked, parked) = first(&setup, &mut rig, &mut doubled, unarmed, |_, filled| {
        filled?;
        let unasked = Record::read(&dir, &base, 1)?;
        let mut answers = Vec::new();
        for number in 1..=200 {
            assert_eq!(
                ask(&dir, &base, 1),
                Ok(number),
                "an ask is numbered above the standing one"
            );
            let record = answered(&dir, 1, number)?;
            let owed = record.owed == record.acked;
            answers.push(record);
            if owed {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok::<_, String>((unasked, answers))
    });
    let (unasked, answers) = asked.unwrap().unwrap();
    assert_eq!(unasked, None, "no record stands ahead of an ask");
    assert_eq!(parked.times.get(), 0, "no instant, no hold: {tenured:?}");
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let numbered = (answers.iter().zip(1..)).all(|(record, number)| record.ask == Some(number));
    assert!(numbered, "each answer states its ask: {answers:?}");
    let acts = acts().steps().count() as u64;
    let last = answers.last().unwrap();
    assert_eq!(
        (last.instant.as_str(), last.acked, last.owed),
        (ASKED, acts, acts),
        "every acknowledged act is owed once its journal block is written: {answers:?}"
    );
    assert_eq!(
        (&last.in_flight, last.ranges.len(), last.reuse),
        (&None, 0, None)
    );
    assert_eq!(
        Armed::read(&dir, &base, 1),
        Ok(None),
        "a start with no instant"
    );
    let behind = |ordinal| {
        earlier(&dir, &base, ordinal)
            .unwrap()
            .map(|(before, _)| before)
    };
    assert_eq!((behind(1), behind(2), behind(3)), (None, Some(1), Some(1)));
    let armed = |ordinal: u64, instant: Instant| {
        let of = (ordinal, KEYS);
        let watch = Watch::of(&dir, &base, of, Some(instant), Box::new(|| ())).unwrap();
        [KEYS / 2 - 1, KEYS / 2, u64::MAX].map(|acked| watch.armed(acked))
    };
    assert_eq!(
        armed(1, Instant::PayloadWrite),
        [false, true, true],
        "half of the first fills arms a held instant"
    );
    assert_eq!(
        armed(2, Instant::PayloadWrite),
        [false; 3],
        "a start behind an earlier accepted open arms no hold"
    );
    assert_eq!(armed(1, Instant::Streaming), [false; 3]);
    let point = Instant::Point(super::instant::Instant::SegmentWrite);
    assert_eq!(armed(1, point), [false; 3], "a point arms no watch");
    // The owner's record pairs its word with its ask: the word of an answer beside a number above 0, and a held
    // instant's word beside none.
    let read = |record: &Record| {
        let text = super::instants::line(record);
        super::super::cell::state::publish(&dir, "cell-instant.1", text.as_bytes()).unwrap();
        Record::read(&dir, &base, 1).map(|record| record.is_some())
    };
    let paired = |mut record: Record, word: &str, ask: Option<u64>| {
        (record.instant, record.ask) = (word.to_owned(), ask);
        read(&record)
    };
    let held_word = Instant::PayloadWrite.word();
    let hold = as_hold(last.clone(), [4096, 8192]);
    assert_eq!(paired(last.clone(), ASKED, Some(1)), Ok(true));
    assert_eq!(read(&hold), Ok(true));
    for (record, word, ask) in [
        (last, ASKED, Some(0)),
        (last, ASKED, None),
        (&hold, held_word, Some(1)),
        (&hold, Instant::Streaming.word(), None),
    ] {
        let refused = paired(record.clone(), word, ask).unwrap_err();
        assert!(
            refused.starts_with("cell-instant.1 states a word"),
            "{word} beside {ask:?}: {refused}"
        );
    }
    // A record with a held word and no ask's number states what a hold writes: no reuse, an operation of the
    // instant's kind outstanding, an unwritten journal block beside the suffix's word, and no range without a
    // fill in flight. The reader refuses each other record, and so does the watch of the start behind it.
    let mut suffix = hold.clone();
    suffix.instant = Instant::SuffixWrite.word().to_owned();
    (suffix.outstanding.metadata_commands, suffix.ranges) = (1, Vec::new());
    suffix.journal.head = suffix.journal.persisted + 1;
    assert_eq!(read(&suffix), Ok(true));
    let reusing = Reuse {
        earlier: 1,
        ranges: 0,
        covered: 0,
    };
    let invalidating = Flight {
        op: Op::Invalidate.word().to_owned(),
        key: 0,
        version: 1,
        offered: true,
    };
    let unheld: [(&str, Change<'_>); 6] = [
        (
            "a reuse statement",
            Box::new(|record| record.reuse = Some(reusing)),
        ),
        (
            "no payload write outstanding",
            Box::new(|record| record.outstanding.payload_writes = 0),
        ),
        (
            "a range with no act in flight",
            Box::new(|record| record.in_flight = None),
        ),
        (
            "a range beside an invalidation in flight",
            Box::new(|record| record.in_flight = Some(invalidating.clone())),
        ),
        (
            "the suffix's word with no metadata command outstanding",
            Box::new(|record| {
                *record = suffix.clone();
                record.outstanding.metadata_commands = 0;
            }),
        ),
        (
            "the suffix's word with every journal block written",
            Box::new(|record| {
                *record = suffix.clone();
                record.journal.head = record.journal.persisted;
            }),
        ),
    ];
    for (row, change) in unheld {
        let mut record = hold.clone();
        change(&mut record);
        let refused = read(&record).unwrap_err();
        assert_eq!(
            refused, "cell-instant.1 states a hold that no hold writes",
            "{row}"
        );
        let behind = Watch::of(&dir, &base, (2, KEYS), None, Box::new(|| ()));
        assert_eq!(behind.err(), Some(refused), "{row}: the later watch");
    }
    // The owner counts its owed acts among its acknowledged ones: the reader takes an answer and a hold's record
    // that count every acknowledged act as owed, and refuses each with one owed act more.
    for record in [last, &hold] {
        let mut counted = record.clone();
        counted.owed = counted.acked;
        assert_eq!(read(&counted), Ok(true), "{counted:?}");
        counted.owed = counted.acked + 1;
        assert_eq!(
            read(&counted),
            Err("cell-instant.1 counts more owed acts than acknowledged ones".to_owned()),
            "{counted:?}"
        );
    }
    // The record of start 1 as a hold wrote it, in turn with another session, with a reversed range and with an
    // empty one: the watch of the start behind it takes the first and refuses each other.
    let held = |session: u64, range: [u64; 2]| {
        let mut record = as_hold(last.clone(), range);
        record.session = session;
        let text = super::instants::line(&record);
        super::super::cell::state::publish(&dir, "cell-instant.1", text.as_bytes()).unwrap();
        let behind = Watch::of(&dir, &base, (2, KEYS), None, Box::new(|| ()));
        behind.map(drop)
    };
    assert_eq!(held(last.session, [4096, 8192]), Ok(()));
    for (session, range, why) in [
        (last.session + 1, [4096, 8192], "another session"),
        (last.session, [8192, 4096], "empty or reversed"),
        (last.session, [4096, 4096], "empty or reversed"),
    ] {
        let refused = held(session, range).unwrap_err();
        assert!(
            refused.starts_with("cell-instant.1 ") && refused.contains(why),
            "{refused}"
        );
    }
    // An answer's ranges are held to the same shape, though the watch behind it takes none of them.
    let answer = |range: [u64; 2]| {
        let mut record = last.clone();
        record.ranges = vec![range];
        let text = super::instants::line(&record);
        super::super::cell::state::publish(&dir, "cell-instant.1", text.as_bytes()).unwrap();
        Watch::of(&dir, &base, (2, KEYS), None, Box::new(|| ())).map(drop)
    };
    assert_eq!(answer([4096, 8192]), Ok(()));
    let refused = answer([8192, 4096]).unwrap_err();
    assert!(
        refused.starts_with("cell-instant.1 ") && refused.contains("empty or reversed"),
        "{refused}"
    );
}

/// `behind` runs start `ordinal` on the rig of the starts before it, under a watch with no instant, while a
/// client asks the owner once. It returns the tenure and the owner's answer.
fn behind(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    ordinal: u64,
) -> (Tenured, Result<Record, String>) {
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let requested = AtomicBool::new(false);
    let watch = Watch::of(&dir, &base, (ordinal, KEYS), None, Box::new(|| ())).unwrap();
    let watching = watching(watch);
    let ran = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _requested = Raised(&requested);
            let (open, begun) = (dir.join(format!("cell-open.{ordinal}")), Reading::now());
            while !open.exists() {
                if begun.elapsed() > SPAN {
                    return Err(format!("start {ordinal} wrote no open record"));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            answered(&dir, ordinal, ask(&dir, &base, ordinal)?)
        });
        let run = Run {
            pattern: super::commands::counted(&acts()),
            requested: Some(&requested),
            stops_at_open: false,
            ..Run::of(ordinal)
        };
        let tenured = tenured_by(rig, doubled, setup, run);
        (tenured, client.join().unwrap())
    });
    drop(watching);
    ran
}

#[test]
fn a_tenure_behind_an_earlier_start_states_the_ranges_of_a_hold_s_record_and_none_of_an_answer_s() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let unarmed = (None, None, None, None, None);
    let (tenured, asked, _) = first(&setup, &mut rig, &mut doubled, unarmed, |_, filled| {
        filled?;
        answered(&dir, 1, ask(&dir, &base, 1)?)
    });
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let publish = |ordinal: u64, record: &Record| {
        let (name, text) = (
            format!("cell-instant.{ordinal}"),
            super::instants::line(record),
        );
        super::super::cell::state::publish(&dir, &name, text.as_bytes()).unwrap();
    };
    // Start 1's record is an answer that names a range: the watch of start 2 takes none from it.
    let mut answer = asked.unwrap().unwrap();
    assert_eq!(answer.ask, Some(1));
    answer.ranges = vec![[4096, 8192]];
    publish(1, &answer);
    let (second, stated) = behind(&setup, &mut rig, &mut doubled, 2);
    assert_ne!(second.open, Opened::Refused, "{second:?}");
    let stated = stated.unwrap_or_else(|why| panic!("{why}: {second:?}"));
    let reuse = stated.reuse.expect("a tenure behind an earlier start");
    assert_eq!(
        (reuse.earlier, reuse.ranges),
        (1, 0),
        "an answer's ranges are none of the later tenure's: {stated:?}"
    );
    // Start 2's record as a hold wrote it, with the same range: the watch of start 3 takes it.
    let hold = as_hold(stated, [4096, 8192]);
    publish(2, &hold);
    let (third, stated) = behind(&setup, &mut rig, &mut doubled, 3);
    assert_ne!(third.open, Opened::Refused, "{third:?}");
    let stated = stated.unwrap_or_else(|why| panic!("{why}: {third:?}"));
    let reuse = stated.reuse.expect("a tenure behind an earlier start");
    assert_eq!(
        (reuse.earlier, reuse.ranges),
        (2, 1),
        "a hold's ranges are the later tenure's: {stated:?}"
    );
    assert!(reuse.covered <= reuse.ranges, "{stated:?}");
}

#[test]
fn the_lookup_of_an_earlier_start_at_the_last_ordinal_reads_the_open_records_that_stand() {
    // The child's limit ends a lookup that counts down from the ordinal, so such a lookup fails here.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instants_tests::the_lookup_of_an_earlier_start_at_the_last_ordinal_reads_the_open_records_that_stand",
        Duration::from_secs(120),
        || {
            let setup = owner_setup();
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
            assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
            let (dir, base) = (setup.state.clone(), based(&setup.state));
            let behind =
                earlier(&dir, &base, u64::MAX).map(|found| found.map(|(before, _)| before));
            assert_eq!(
                behind,
                Ok(Some(1)),
                "the lookup reads the open records that stand, whatever the ordinal"
            );
        },
    );
}

/// `captured` runs `body` under a deferral of the calling thread's lines and returns it with what the process
/// wrote to its standard error meanwhile, read before the deferred lines are written. Its caller is a child that
/// writes the cell's lines to its own descriptors.
fn captured<T>(body: impl FnOnce() -> T) -> (Option<T>, String) {
    let deferred = super::super::cell::said::Deferred::begin();
    let captured = captured_undeferred(body);
    drop(deferred);
    captured
}

/// `captured_undeferred` is [`captured`] with no deferral, so what the calling thread tells is in the text too.
pub(super) fn captured_undeferred<T>(body: impl FnOnce() -> T) -> (Option<T>, String) {
    use std::io::{Read, Seek};
    use std::os::fd::AsFd;
    let mut sink = super::instant_tests::unnamed_sink();
    let ran = crate::exact_child::on_standard_error(sink.as_fd(), body);
    let mut written = String::new();
    sink.rewind().unwrap();
    sink.read_to_string(&mut written).unwrap();
    (ran.ok(), written)
}

#[test]
fn a_failed_hold_publication_s_refusal_is_written_at_once_past_the_owner_s_deferred_lines() {
    // The child writes the cell's lines to its own descriptors, so its standard error holds what was written.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instants_tests::a_failed_hold_publication_s_refusal_is_written_at_once_past_the_owner_s_deferred_lines",
        Duration::from_secs(120),
        || {
            let setup = owner_setup();
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let mut doubled = Doubled::new();
            let failing = (
                Some(Instant::PayloadWrite),
                None,
                Some(Failing::Ahead),
                None,
                None,
            );
            let (ran, written) = captured(|| {
                let (_, _, parked) =
                    first(&setup, &mut rig, &mut doubled, failing, |_, filled| filled);
                parked.times.get()
            });
            assert_eq!(ran, Some(1), "the owner parked behind its attempt");
            assert!(
                written.contains("cell: cell-instant.1: StorageFull\n"),
                "the refusal stands on the error stream while the owner's lines are deferred: {written:?}"
            );
        },
    );
}

#[test]
fn a_hold_behind_an_earlier_failed_answer_writes_at_once_that_its_record_is_not_written() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::instants_tests::a_hold_behind_an_earlier_failed_answer_writes_at_once_that_its_record_is_not_written",
        Duration::from_secs(120),
        || {
            let setup = owner_setup();
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let mut doubled = Doubled::new();
            let (dir, base) = (setup.state.clone(), based(&setup.state));
            // The ask stands ahead of the tenure, so the owner's first publication is its answer.
            assert_eq!(ask(&dir, &base, 1), Ok(1));
            let failing = (
                Some(Instant::PayloadWrite),
                None,
                Some(Failing::Ahead),
                None,
                None,
            );
            let (ran, written) = captured(|| {
                let (_, _, parked) =
                    first(&setup, &mut rig, &mut doubled, failing, |_, filled| filled);
                (parked.times.get(), parked.published.get())
            });
            assert_eq!(
                ran,
                Some((1, 1)),
                "the answer's publication failed and the hold tried none"
            );
            assert!(
                written.contains(
                    "cell: cell-instant.1 is not written behind an earlier failed publication\n"
                ),
                "the hold's line stands on the error stream: {written:?}"
            );
            assert!(
                !written.contains("StorageFull"),
                "the answer's refusal stays with the owner's deferred lines: {written:?}"
            );
            assert_eq!(Record::read(&dir, &base, 1), Ok(None), "no record stands");
        },
    );
}

#[test]
fn an_answer_whose_publication_fails_behind_its_rename_stands_as_the_tenure_s_last() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let behind = (None, None, Some(Failing::Behind), None, None);
    let (tenured, asked, parked) = first(&setup, &mut rig, &mut doubled, behind, |_, filled| {
        filled?;
        let first = ask(&dir, &base, 1)?;
        let answer = answered(&dir, 1, first)?;
        let second = ask(&dir, &base, 1)?;
        // The second ask stands above the answered number through twenty of the owner's looks.
        std::thread::sleep(Duration::from_micros(20 * ASK_PERIOD_US));
        let left = Record::read(&dir, &base, 1)?.and_then(|record| record.ask);
        Ok::<_, String>((first, answer.ask, second, left))
    });
    assert_eq!(
        asked.unwrap(),
        Ok((1, Some(1), 2, Some(1))),
        "the answer stands behind its rename, and the ask behind it gets none: {tenured:?}"
    );
    assert_eq!(
        parked.published.get(),
        1,
        "no publication is tried behind the one that failed behind its rename"
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
}

#[test]
fn a_range_is_under_resident_ranges_that_cover_its_every_byte() {
    use super::instants::under;
    let range = 8..16;
    let rows: [(&[(u64, u64)], bool); 11] = [
        (&[(8, 16)], true),
        (&[(0, 32)], true),
        (&[(0, 12), (12, 16)], true),
        (&[(0, 10), (9, 20)], true),
        (&[(0, 4), (8, 12), (12, 14), (14, 24)], true),
        (&[], false),
        (&[(0, 8), (16, 24)], false),
        (&[(8, 11), (12, 16)], false),
        (&[(9, 16)], false),
        (&[(8, 15)], false),
        (&[(0, 15), (16, 32)], false),
    ];
    for (resident, covered) in rows {
        let sorted: Vec<_> = resident.iter().map(|&(start, end)| start..end).collect();
        assert_eq!(under(&range, &sorted), covered, "{resident:?}");
    }
}

/// `started` publishes the record of start `ordinal` in `dir`, as a start of the first boot writes it, and
/// returns its digest, which the records on that start's instant state.
fn started(dir: &Path, base: &Base, ordinal: u64) -> String {
    let record = start_record(base, ordinal, FIRST_BOOT, (1_000_000, None, None), true);
    let name = record_name("start", ordinal);
    super::super::cell::state::publish(dir, &name, record.as_bytes()).unwrap();
    launched(dir, ordinal).expect("the start record")
}

#[test]
fn a_record_is_read_only_as_its_writer_s_one_line_of_its_own_start() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let publish = |name: &str, text: &str| {
        super::super::cell::state::publish(&dir, name, text.as_bytes()).unwrap();
    };
    let stream = [("INSTANT", "streaming"), ("STREAM_ROUNDS", "3")];
    let launch = started(&dir, &base, 1);
    let streaming = Armed::of((&base, 1), &launch, &given(&stream).unwrap()).unwrap();
    let whole = super::instants::line(&streaming);
    publish("cell-armed.1", &whole);
    assert_eq!(Armed::read(&dir, &base, 1), Ok(Some(streaming)));
    assert_eq!(Armed::of((&base, 1), &launch, &Given::default()), None);
    let run = format!("\"run\":\"{}\"", base.run);
    let cycle = format!("\"cycle\":{}", base.cycle);
    // The record of the former form stated no start and the cell's form number.
    let stated = format!("\"started\":\"{launch}\",");
    let former = whole
        .replace(&stated, "")
        .replace("\"form\":2", "\"form\":1");
    assert_eq!(
        former.len() + stated.len(),
        whole.len(),
        "premise: the former record is this one with the form 1 and no start: {former}"
    );
    publish("cell-armed.1", &former);
    assert_eq!(
        Armed::read(&dir, &base, 1),
        Err("cell-armed.1 is of another form, run, cycle or ordinal".to_owned()),
        "a record of the former form is refused as one of another form"
    );
    // The record of another start at the same ordinal: the digest of another start record.
    let another = super::super::cell::tools::sha256_of(b"the start record of another launch");
    publish("cell-armed.1", &whole.replace(&launch, &another));
    assert_eq!(
        Armed::read(&dir, &base, 1),
        Err(
            "cell-armed.1 states another start record than the one that stands at its ordinal"
                .to_owned()
        ),
        "a record that another launch left under the ordinal"
    );
    for (member, other) in [
        ("\"form\":2", "\"form\":1".to_owned()),
        ("\"form\":2", "\"form\":3".to_owned()),
        (run.as_str(), "\"run\":\"another\"".to_owned()),
        (cycle.as_str(), format!("\"cycle\":{}", base.cycle + 1)),
        ("\"ordinal\":1", "\"ordinal\":2".to_owned()),
        (
            "\"instant\":\"streaming\"",
            "\"instant\":\"asked\"".to_owned(),
        ),
        ("\"rounds\":3", "\"rounds\":0".to_owned()),
        ("\"rounds\":3", "\"rounds\":null".to_owned()),
        ("\"pace_ms\":5", "\"pace_ms\":null".to_owned()),
        ("\"pace_ms\":5", "\"pace_ms\":5,\"pace_ms\":5".to_owned()),
        ("\"pace_ms\":5", "\"pace_ms\":5,\"more\":1".to_owned()),
        (",\"pace_ms\":5", String::new()),
        ("\"pace_ms\":5", "\"pace_ms\": 5".to_owned()),
        ("}\n", "}".to_owned()),
        ("}\n", "}\n\n".to_owned()),
        (
            "\"instant\":\"streaming\"",
            "\"instant\":\"payload-write-outstanding\"".to_owned(),
        ),
    ] {
        assert!(whole.contains(member), "{member}");
        publish("cell-armed.1", &whole.replace(member, &other));
        let refused = Armed::read(&dir, &base, 1).unwrap_err();
        assert!(
            refused.starts_with("cell-armed.1 ") && !refused.contains("more"),
            "{other}: {refused}"
        );
    }
    // The reader takes a record of at most the text limit's bytes. The record padded to that limit is read
    // whole and is another text than its writer's one line; one byte more is an entry that it cannot read.
    let limit = super::super::cell::state::TEXT_LIMIT;
    let padded = |bytes: usize| {
        let spaces = " ".repeat(bytes - whole.len());
        format!("{}{spaces}\n", whole.trim_end())
    };
    publish("cell-armed.1", &padded(limit));
    let refused = Armed::read(&dir, &base, 1).unwrap_err();
    assert_eq!(refused, "cell-armed.1 is no record", "{limit} bytes");
    publish("cell-armed.1", &padded(limit + 1));
    let refused = Armed::read(&dir, &base, 1).unwrap_err();
    assert_eq!(refused, "cell-armed.1: InvalidData", "one byte more");
    // A stream is read as armed inside the domain the variables' reader admits: rounds above 0 and a pace of at
    // most the longest.
    let longest = format!("\"pace_ms\":{MAX_PACE_MS}");
    let longer = format!("\"pace_ms\":{}", MAX_PACE_MS + 1);
    for (member, other, armed) in [
        ("\"rounds\":3", "\"rounds\":1", true),
        ("\"rounds\":3", "\"rounds\":0", false),
        ("\"pace_ms\":5", longest.as_str(), true),
        ("\"pace_ms\":5", longer.as_str(), false),
    ] {
        publish("cell-armed.1", &whole.replace(member, other));
        let read = Armed::read(&dir, &base, 1).map(|armed| armed.is_some());
        match armed {
            true => assert_eq!(read, Ok(true), "{other}"),
            false => assert!(
                read.is_err_and(|refused| refused.starts_with("cell-armed.1 ")),
                "{other}"
            ),
        }
    }
    // An ask is numbered above the ask that stands and above the ask that the owner's record answers, and no
    // ask is numbered above the last number.
    assert_eq!(ask(&dir, &base, 1), Ok(1));
    let numbered = |number: u64| format!("\"ask\":{number}");
    let standing = super::super::cell::state::read(&dir, "cell-ask.1").unwrap();
    let standing = standing.unwrap();
    publish("cell-ask.1", &standing.replace(&numbered(1), &numbered(0)));
    assert_eq!(
        ask(&dir, &base, 1),
        Err("cell-ask.1 states a number that no ask takes".to_owned()),
        "an ask is numbered from 1"
    );
    publish(
        "cell-ask.1",
        &standing.replace(&numbered(1), &numbered(u64::MAX - 1)),
    );
    assert_eq!(ask(&dir, &base, 1), Ok(u64::MAX));
    let refused = ask(&dir, &base, 1).unwrap_err();
    assert!(refused.starts_with("cell-ask.1: no ask"), "{refused}");
    let last = super::super::cell::state::read(&dir, "cell-ask.1").unwrap();
    assert_eq!(
        last,
        Some(standing.replace(&numbered(1), &numbered(u64::MAX)))
    );
}

#[test]
fn an_act_acknowledged_ahead_of_its_journal_block_s_write_is_owed_once_the_block_is_written() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let acts = acts();
    let last = acts.steps().last().unwrap();
    let stalled = (None, Some(asked(&acts, last)), None, None, None);
    let (tenured, records, _) = first(&setup, &mut rig, &mut doubled, stalled, |remote, filled| {
        use super::super::cell::channel::Call;
        filled?;
        let unwritten = answered(&dir, 1, ask(&dir, &base, 1)?)?;
        let read = Request {
            op: Op::Get,
            ..asked(&acts, last)
        };
        remote.call(read)?;
        for _ in 0..200 {
            let record = answered(&dir, 1, ask(&dir, &base, 1)?)?;
            if record.owed == record.acked {
                return Ok((unwritten, record));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Err("the journal's blocks stayed unwritten behind the get".to_owned())
    });
    let (unwritten, written) = records.unwrap().unwrap();
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let sent = acts.steps().count() as u64;
    assert_eq!(unwritten.acked, sent, "{unwritten:?}");
    assert!(
        unwritten.journal.persisted < unwritten.journal.head && unwritten.owed < sent,
        "the last act is acknowledged and its journal block is unwritten: {unwritten:?}"
    );
    assert!(
        unwritten.owed >= 1,
        "the acts whose blocks were written ahead of the stall are owed: {unwritten:?}"
    );
    assert_eq!((written.acked, written.owed), (sent, sent), "{written:?}");
    assert_eq!(written.journal.persisted, written.journal.head);
}

#[test]
fn a_turn_with_no_watch_builds_no_view_and_the_serving_turn_reads_the_watch_once() {
    super::instants::turned(|| unreachable!("no watch is installed on this thread"));
    let source = include_str!("owner.rs");
    let call = "super::instants::turned(";
    assert_eq!(source.matches(call).count(), 1);
    let (ahead, behind) = source.split_once(call).unwrap();
    let turn = ahead.rfind("serving.turn(&gated, storage, now)").unwrap();
    assert!(
        ahead[turn..].lines().count() <= 5,
        "the watch is read directly behind the serving turn"
    );
    assert!(behind.contains("report: owner.volume_report(),"));
    // The unit wires the tenure's live stop to the serving's own stop request.
    let unit = include_str!("commands.rs");
    let (_, gated) = unit.split_once("    let gated = Gated {\n").unwrap();
    let (gated, _) = gated.split_once("\n    };\n").unwrap();
    assert!(
        gated.contains("\n        stop_asked: &Serving::requested,\n"),
        "{gated}"
    );
}

#[test]
fn the_thread_s_watch_tells_a_tenure_that_was_given_late_and_no_other() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    assert!(!given_late(), "no watch is installed on this thread");
    let instants = [
        None,
        Some(Instant::PayloadWrite),
        Some(Instant::SuffixWrite),
        Some(Instant::Streaming),
        Some(Instant::Late),
    ];
    for instant in instants {
        let watch = Watch::of(&dir, &base, (1, KEYS), instant, Box::new(|| ())).unwrap();
        let watching = watching(watch);
        assert_eq!(given_late(), instant == Some(Instant::Late), "{instant:?}");
        drop(watching);
        assert!(!given_late(), "the watch leaves the thread with its guard");
    }
}

#[test]
fn a_guard_dropped_inside_a_turn_leaves_the_late_watch_installed_and_the_tenure_given_late() {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    // The case runs on a thread of its own, and the watch that the refused drop leaves installed ends with it.
    let case = std::thread::spawn(move || {
        let late = Some(Instant::Late);
        let watch = Watch::of(&dir, &base, (1, KEYS), late, Box::new(|| ())).unwrap();
        let guard = Cell::new(Some(watching(watch)));
        let inside = Cell::new(None);
        // The turn's closure runs while the turn borrows the watch, and it ends in an unwind of its own, so
        // that it builds no turn.
        let turn = catch_unwind(AssertUnwindSafe(|| {
            super::instants::turned(|| {
                let dropped = catch_unwind(AssertUnwindSafe(|| drop(guard.take())));
                inside.set(Some((dropped.is_err(), given_late())));
                resume_unwind(Box::new("the case builds no turn"))
            });
        }));
        let installed = Cell::new(false);
        let again = catch_unwind(AssertUnwindSafe(|| {
            super::instants::turned(|| {
                installed.set(true);
                resume_unwind(Box::new("the case builds no turn"))
            });
        }));
        let ended = (turn.is_err(), again.is_err());
        (ended, inside.get(), installed.get(), given_late())
    });
    let (ended, inside, installed, late) = case.join().unwrap();
    assert_eq!(ended, (true, true));
    assert_eq!(
        inside,
        Some((true, true)),
        "the drop inside the turn panics at its take of the watch, ahead of the flag"
    );
    assert!(
        installed && late,
        "behind the caught panic the late watch is installed and the tenure reads as given late"
    );
}

#[test]
fn a_capture_that_unwinds_at_the_removed_watch_s_drop_leaves_no_watch_and_the_tenure_not_given_late()
 {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    struct Unwinding;
    impl Drop for Unwinding {
        fn drop(&mut self) {
            resume_unwind(Box::new("the capture unwinds at its drop"));
        }
    }
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let case = std::thread::spawn(move || {
        let capture = Unwinding;
        let park = Box::new(move || {
            let _held = &capture;
        });
        let late = Some(Instant::Late);
        let watch = Watch::of(&dir, &base, (1, KEYS), late, park).unwrap();
        let guard = watching(watch);
        let given = given_late();
        let dropped = catch_unwind(AssertUnwindSafe(|| drop(guard)));
        let payload = dropped
            .err()
            .and_then(|payload| payload.downcast_ref::<&str>().copied());
        let installed = Cell::new(false);
        let turn = catch_unwind(AssertUnwindSafe(|| {
            turned(|| {
                installed.set(true);
                resume_unwind(Box::new("the case builds no turn"))
            });
        }));
        (given, payload, turn.is_ok(), installed.get(), given_late())
    });
    let (given, payload, turn, installed, late) = case.join().unwrap();
    assert!(given, "the late watch is installed ahead of the drop");
    assert_eq!(
        payload,
        Some("the capture unwinds at its drop"),
        "the guard's drop unwinds with the capture's payload"
    );
    assert!(
        turn && !installed,
        "the slot is empty behind the caught unwind: a turn returns and calls no closure"
    );
    assert!(
        !late,
        "with no watch installed the tenure reads as not given late"
    );
}

#[test]
fn an_install_refused_inside_a_turn_leaves_the_standing_watch_installed_and_the_flag_as_it_stood() {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let marked = |instant: Option<Instant>, mark: &Rc<()>| {
        let mark = Rc::clone(mark);
        let park = Box::new(move || {
            let _held = &mark;
        });
        Watch::of(&dir, &base, (1, KEYS), instant, park).unwrap()
    };
    let late = Some(Instant::Late);
    for (standing, offered, given) in [(None, late, false), (late, None, true)] {
        let (stands, offers) = (Rc::new(()), Rc::new(()));
        let guard = watching(marked(standing, &stands));
        let offer = Cell::new(Some(marked(offered, &offers)));
        let refused = Cell::new(false);
        let turn = catch_unwind(AssertUnwindSafe(|| {
            turned(|| {
                let offer = offer.take().expect("the turn runs once");
                let install = catch_unwind(AssertUnwindSafe(|| watching(offer)));
                refused.set(install.is_err());
                resume_unwind(Box::new("the case builds no turn"))
            });
        }));
        assert!(
            turn.is_err() && refused.get(),
            "the install inside the turn panics at its borrow of the watch"
        );
        assert_eq!(
            (Rc::strong_count(&stands), Rc::strong_count(&offers)),
            (2, 1),
            "the standing watch holds its mark and the offered one is dropped"
        );
        assert_eq!(
            given_late(),
            given,
            "the flag reads the standing watch, {standing:?}, and not the offered one, {offered:?}"
        );
        drop(guard);
        assert_eq!(Rc::strong_count(&stands), 1, "the guard removes it");
    }
}

#[test]
fn an_act_is_owed_once_every_block_below_its_journal_end_is_written() {
    use super::instants::{end, owed};
    use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::{SESSION, shard, wide};
    use crate::storage::recovery::suffix::{SuffixLimits, SuffixLog};
    use crate::storage::recovery::suffix_tests::take;
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 64,
        rest_ns: 50_000_000,
    };
    let layout = Layout {
        units: FIRST_SLOT_UNIT + 16,
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let suffix = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: 16,
    };
    let mut log = SuffixLog::default();
    let identity = (crate::storage::record::Crc32c::detect(), shard());
    assert!(log.open(identity, (limits, &layout), suffix, 0));
    log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
    let first = end(&log);
    assert_eq!((log.head(), first, log.durable()), (0, 1, 0));
    assert_eq!(
        owed(&[first], log.durable()),
        0,
        "the record's block is open"
    );
    log.seal_cut();
    assert_eq!((log.head(), end(&log), log.durable()), (1, 1, 0));
    assert!(log.pending(), "the sealed block waits to be taken");
    assert_eq!(
        owed(&[first], log.durable()),
        0,
        "the record's block is sealed and no write of it is submitted"
    );
    let (taken, _) = take(&mut log).expect("a sealed block");
    assert!(!log.pending(), "the block's write is outstanding");
    assert_eq!(
        owed(&[first], log.durable()),
        0,
        "the record's block is taken and its write is outstanding"
    );
    log.written(taken);
    assert_eq!(owed(&[first], log.durable()), 1, "the block is written");
    let written = |log: &mut SuffixLog| {
        let (lsn, _) = take(log).expect("a sealed block");
        log.written(lsn);
    };
    let rest = end(&log);
    assert_eq!((log.head(), rest, log.durable()), (1, 1, 1));
    assert_eq!(
        owed(&[rest], log.durable()),
        1,
        "a sealed and written block behind an empty open block"
    );
    log.append(2, &Change::Insert(wide(1, 8, 1))).unwrap();
    let late = end(&log);
    assert_eq!((late, owed(&[late], log.durable())), (2, 0));
    assert_eq!(
        owed(&[first, late], log.durable()),
        1,
        "the prefix lies between two samples: the earlier act is owed and the later is not"
    );
    log.seal_cut();
    written(&mut log);
    assert_eq!(
        owed(&[first, late], log.durable()),
        2,
        "a sample behind a further record is owed once that record's block is written"
    );
}

/// Tests use `Handed` to drive tenure turns manually against owner-fixture storage.
struct Handed<'h> {
    storage: &'h Storage<TestPlatform>,
    dir: &'h Path,
    of: (u64, u64),
    published: Cell<u32>,
}

impl Handed<'_> {
    /// The tenure's publisher, which counts its calls.
    fn counting(&self) -> impl Fn(&str, &[u8]) -> std::io::Result<()> + '_ {
        move |name: &str, bytes: &[u8]| {
            self.published.set(self.published.get() + 1);
            super::super::cell::state::publish(self.dir, name, bytes)
        }
    }

    /// The turn at `now_us` with `acts` and `report`, which publishes through `publish`.
    fn shown<'t>(
        &'t self,
        (now_us, acts, report): (u64, Counts, VolumeReport),
        publish: &'t dyn Fn(&str, &[u8]) -> std::io::Result<()>,
    ) -> Turn<'t> {
        Turn {
            now_us,
            acts,
            report,
            table_commands: 0,
            capture_lost: (LostTries::default(), 0),
            storage: self.storage,
            session: self.of.1,
            held_invalidations: 0,
            ending: false,
            stopped: &|| false,
            publish,
            refused: &|| false,
        }
    }

    /// One call of the owner's hook, with no step of the worker.
    fn hook(&self, now_us: u64, acts: Counts, report: VolumeReport) {
        let publish = self.counting();
        turned(|| self.shown((now_us, acts, report), &publish));
    }

    /// The worker's piece that waits, run on this thread, with its answer taken on a turn of the same
    /// reading; whether a piece ran.
    fn work(&self, now_us: u64, acts: Counts, report: VolumeReport) -> bool {
        let publish = self.counting();
        worked(|| self.shown((now_us, acts, report), &publish))
    }

    /// One call of the hook, and the worker's pieces behind it until the worker owes none.
    fn turn(&self, now_us: u64, acts: Counts, report: VolumeReport) {
        self.hook(now_us, acts, report);
        while self.work(now_us, acts, report) {}
    }

    fn record(&self) -> Option<Record> {
        Record::read(self.dir, &based(self.dir), self.of.0).unwrap()
    }
}

fn object(n: u8) -> [u8; 32] {
    let mut key = [0; 32];
    key[0] = n;
    key
}

fn extents(storage: &Storage<TestPlatform>) -> Vec<(HeldExtent, bool)> {
    let (mut held, mut facts) = (Vec::new(), Vec::new());
    storage.held_extents_into(&mut held).expect("a live pool");
    storage.slot_facts_into(&mut facts).expect("a live pool");
    let resident = |extent: &HeldExtent| facts[extent.holder.slot_index()].resident;
    held.iter()
        .map(|extent| (extent.clone(), resident(extent)))
        .collect()
}

#[test]
fn the_ranges_of_a_fill_in_flight_leave_out_an_extent_held_when_it_was_taken_and_a_resident_one() {
    use crate::storage::owner_fixture::{Device, arena, invalidate, publish, storage_filling};
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = storage_filling(4, 3);
    let arena = arena(4);
    let mut device = Device::new(&storage, &arena);
    publish(&storage, &mut device, &object(1), 16, &[7; 4096]);
    publish(&storage, &mut device, &object(2), 16, &[8; 4096]);
    invalidate(&storage, &object(2)).expect("the invalidation");
    let stood = extents(&storage);
    let retired: Vec<_> = stood.iter().filter(|(_, resident)| !resident).collect();
    assert_eq!(
        (stood.len(), retired.len()),
        (2, 1),
        "a resident extent and a retired one stand: {stood:?}"
    );
    let retired = retired[0].0.clone();
    let parks = Rc::new(Cell::new(0));
    let parking = Rc::clone(&parks);
    let park = Box::new(move || parking.set(parking.get() + 1));
    let held = Some(Instant::PayloadWrite);
    let watch = Watch::of(&dir, &base, (1, 2), held, park).unwrap();
    let _watching = watching(watch);
    let tenure = Handed {
        storage: &storage,
        dir: &dir,
        of: (1, (7 << 32) + 1),
        published: Cell::new(0),
    };
    let refill = Request {
        op: Op::Fill,
        key: 1,
        version: 2,
        class: 0,
    };
    let taken = Counts {
        taken: 4,
        acked: 3,
        flight: Some(refill),
        offered: true,
    };
    let idle = VolumeReport::default();
    tenure.turn(ASK_PERIOD_US, taken, idle);
    assert_eq!(
        (tenure.published.get(), parks.get()),
        (0, 0),
        "no payload write is outstanding and no ask stands"
    );
    let filling = storage
        .reserve(Some(0), Some(64), &mut WorkBudget::new(1 << 16))
        .expect("an extent");
    let listed = extents(&storage);
    let fresh = listed
        .iter()
        .find(|(extent, _)| extent.holder == filling.id());
    let (fresh, resident) = fresh.expect("the lens lists the filling slot").clone();
    assert!(!resident, "the fill in flight is not published");
    assert!(
        listed.contains(&(retired.clone(), false)),
        "the retired extent stays held beside the fill: {listed:?}"
    );
    let only = vec![[fresh.bytes.start, fresh.bytes.end]];
    assert_eq!(ask(&dir, &base, 1), Ok(1));
    tenure.turn(2 * ASK_PERIOD_US, taken, idle);
    let answer = tenure.record().expect("the answer to the first ask");
    assert_eq!(
        (answer.ask, &answer.ranges),
        (Some(1), &only),
        "the retired extent was held when the fill was taken: {retired:?}"
    );
    publish(&storage, &mut device, &object(3), 16, &[9; 4096]);
    let listed = extents(&storage);
    let known = [&retired.holder, &fresh.holder];
    let later = |(extent, resident): &&(HeldExtent, bool)| {
        *resident && !stood.iter().any(|(held, _)| held.holder == extent.holder)
    };
    let later: Vec<_> = listed.iter().filter(later).collect();
    assert_eq!(later.len(), 1, "one resident extent more: {listed:?}");
    assert!(!known.contains(&&later[0].0.holder), "{listed:?}");
    assert!(
        listed.contains(&(retired.clone(), false)) && listed.contains(&(fresh.clone(), false)),
        "the retired extent and the filling one stand as they stood: {listed:?}"
    );
    assert_eq!(ask(&dir, &base, 1), Ok(2));
    tenure.turn(3 * ASK_PERIOD_US, taken, idle);
    let answer = tenure.record().expect("the answer to the second ask");
    assert_eq!(
        (answer.ask, &answer.ranges),
        (Some(2), &only),
        "a resident slot's extent is no range of the fill in flight: {later:?}"
    );
    let writing = VolumeReport {
        writes_submitted: 1,
        ..idle
    };
    tenure.turn(3 * ASK_PERIOD_US + 1, taken, writing);
    assert_eq!(parks.get(), 1, "the fill's payload write is outstanding");
    let hold = tenure.record().expect("the record of the hold");
    let word = Instant::PayloadWrite.word();
    assert_eq!((hold.instant.as_str(), hold.ask), (word, None));
    assert_eq!(
        (hold.outstanding.payload_writes, hold.acked, &hold.ranges),
        (1, 3, &only),
        "the hold behind the invalidation names the fill's extent alone: {hold:?}"
    );
    let flight = hold.in_flight.as_ref().expect("the refill in flight");
    assert_eq!(
        (flight.op.as_str(), flight.key, flight.version),
        ("fill", 1, 2)
    );
    assert_eq!((hold.unlisted_rise, hold.reuse), (0, None));
    tenure.turn(5 * ASK_PERIOD_US, taken, writing);
    assert_eq!(
        (tenure.published.get(), parks.get()),
        (3, 1),
        "a parked watch publishes nothing more"
    );
    drop(filling);
}

/// The hold's record of a turn whose wire counts `acts`, in a tenure that is armed at a payload write and
/// whose report reads one outstanding: what the record states of the act in flight, the record's text, and
/// the setup whose state directory holds it.
fn held_over(acts: Counts) -> (Option<Flight>, String, Setup) {
    use crate::storage::owner_fixture::storage_filling;
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = storage_filling(4, 3);
    let parks = Rc::new(Cell::new(0));
    let parking = Rc::clone(&parks);
    let park = Box::new(move || parking.set(parking.get() + 1));
    let held = Some(Instant::PayloadWrite);
    let watch = Watch::of(&dir, &base, (1, 0), held, park).unwrap();
    let _watching = watching(watch);
    let tenure = Handed {
        storage: &storage,
        dir: &dir,
        of: (1, (7 << 32) + 1),
        published: Cell::new(0),
    };
    let writing = VolumeReport {
        writes_submitted: 1,
        ..VolumeReport::default()
    };
    tenure.turn(ASK_PERIOD_US, acts, writing);
    assert_eq!(
        parks.get(),
        1,
        "a payload write is outstanding: the owner parks"
    );
    let hold = tenure.record().expect("the record of the hold");
    assert_eq!(
        (hold.instant.as_str(), hold.ask),
        (Instant::PayloadWrite.word(), None)
    );
    let text = std::fs::read_to_string(dir.join("cell-instant.1")).unwrap();
    (hold.in_flight.clone(), text, setup)
}

/// An invalidation of key 1 at version 2, and the wire's counts of a turn that took it as its first act.
fn taking(offered: bool) -> (Request, Counts) {
    let gone = Request {
        op: Op::Invalidate,
        key: 1,
        version: 2,
        class: 0,
    };
    let counts = Counts {
        taken: 1,
        acked: 0,
        flight: Some(gone),
        offered,
    };
    (gone, counts)
}

/// The record of a turn that took an invalidation and parked ahead of the wire's next poll states that no
/// frame of the act was offered. The owner's turn polls its wire and lets the channel hand the wire a new act
/// behind that poll (`Serving::settled`), so the wire's counts of that turn name the act in flight with no
/// frame sent. The case runs the wire's own calls in that order, over a wire of the owner's kind, and hands the
/// counts to a watch that is armed at a payload write: the hold's record names the invalidation with `offered`
/// false. The record of a turn whose counts state the frame offered, as the wire states it one poll later
/// over a session, states true; the pass's case of an invalidation that the owner took holds that statement
/// to an owner's own record. A wire that counts each act in flight as offered, and a record that drops the
/// count's word, fail the first row.
#[test]
fn the_record_of_a_turn_that_took_an_invalidation_and_parked_ahead_of_the_wire_s_next_poll_states_no_frame_offered()
 {
    use super::super::cell::ops::Ops;
    let memory = super::ops::Memory::new().unwrap();
    let pool = memory.pool().unwrap();
    let faults = [crate::net::link::Faults::default(); 2];
    let (near, _far, net) = crate::net::link::network(64, 8400, 21, faults);
    let shard = crate::net::ownership::Shard::new(1).unwrap();
    let classes = shape().classes;
    let seeded = (super::owner_tests::SEED, &classes[..]);
    let mut wire = super::ops::Wire::new((&memory, &pool), (near, net), shard, seeded).unwrap();
    let (gone, unsent) = taking(false);
    // The turn's order: the wire's poll, and behind it the channel's start of the act that it read.
    wire.at(ASK_PERIOD_US);
    wire.poll();
    assert_eq!(wire.start(1, gone), None, "the wire takes the act");
    let taken = wire.counts();
    let flight = |offered: bool| {
        Some(Flight {
            op: Op::Invalidate.word().to_owned(),
            key: gone.key,
            version: gone.version,
            offered,
        })
    };
    assert_eq!(
        taken, unsent,
        "the wire counts the act as taken and in flight, with no frame offered ahead of its next poll"
    );
    assert_eq!(
        held_over(taken).0,
        flight(false),
        "the record of the turn that took the invalidation states no frame offered"
    );
    assert_eq!(
        held_over(taking(true).1).0,
        flight(true),
        "the record of a turn whose wire had handed the act's first frame on states it offered"
    );
}

/// The owner's record of the former form, which stated the cell's form number and no `offered` of its act in
/// flight, is refused as one of another form, with an act in flight and with none. A reader with no form
/// number of the record's own takes the former record with no act in flight for a record of today.
#[test]
fn an_owner_s_record_of_the_former_form_is_refused_as_one_of_another_form() {
    let (_, text, setup) = held_over(taking(true).1);
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    assert_eq!(
        Record::read(&dir, &base, 1).map(|record| record.is_some()),
        Ok(true),
        "premise: the record as its owner wrote it reads"
    );
    // The former record: the same text with the cell's form number and no such member.
    let former = text.replacen("{\"form\":2,", "{\"form\":1,", 1);
    let former = former.replacen(",\"offered\":true}", "}", 1);
    assert!(
        former != text && !former.contains("offered") && former.contains("\"in_flight\":{"),
        "premise: the text of the former form with its act in flight: {former}"
    );
    let idle = {
        let (start, end) = (
            former.find("\"in_flight\":{").unwrap(),
            former.find("},\"ranges\"").unwrap(),
        );
        format!(
            "{}\"in_flight\":null{}",
            &former[..start],
            &former[end + 1..]
        )
    };
    for (row, text) in [("an act in flight", &former), ("no act in flight", &idle)] {
        super::super::cell::state::publish(&dir, "cell-instant.1", text.as_bytes()).unwrap();
        assert_eq!(
            Record::read(&dir, &base, 1),
            Err("cell-instant.1 is of another form, run, cycle or ordinal".to_owned()),
            "a record of the former form with {row}: {text}"
        );
    }
}

#[test]
fn an_answer_of_a_tenure_with_no_held_instant_armed_names_no_range_of_the_fill_in_flight() {
    use crate::storage::owner_fixture::{Device, arena, publish, storage_filling};
    let refill = Request {
        op: Op::Fill,
        key: 1,
        version: 2,
        class: 0,
    };
    let taken = Counts {
        taken: 4,
        acked: 3,
        flight: Some(refill),
        offered: true,
    };
    // The instant the tenure was given, its pattern's count of keys, and whether three acknowledged acts arm
    // its watch: they arm a held instant over two keys and none over eight.
    let rows = [
        ("no instant", None, 2, false),
        ("streaming", Some(Instant::Streaming), 2, false),
        (
            "a held instant below half of the first fills",
            Some(Instant::PayloadWrite),
            8,
            false,
        ),
        ("a held instant armed", Some(Instant::PayloadWrite), 2, true),
    ];
    for (row, instant, keys, armed) in rows {
        let setup = owner_setup();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let storage = storage_filling(4, 3);
        let arena = arena(4);
        let mut device = Device::new(&storage, &arena);
        publish(&storage, &mut device, &object(1), 16, &[7; 4096]);
        let watch = Watch::of(&dir, &base, (1, keys), instant, Box::new(|| ())).unwrap();
        let _watching = watching(watch);
        let tenure = Handed {
            storage: &storage,
            dir: &dir,
            of: (1, (7 << 32) + 1),
            published: Cell::new(0),
        };
        let idle = VolumeReport::default();
        // The wire takes the refill on this turn, beside one resident extent.
        tenure.turn(ASK_PERIOD_US, taken, idle);
        assert_eq!(
            tenure.published.get(),
            0,
            "{row}: no ask stands and no payload write is outstanding"
        );
        let filling = storage
            .reserve(Some(0), Some(64), &mut WorkBudget::new(1 << 16))
            .expect("an extent");
        let listed = extents(&storage);
        let fresh = listed
            .iter()
            .find(|(extent, _)| extent.holder == filling.id());
        let (fresh, resident) = fresh.expect("the lens lists the filling slot").clone();
        assert!(
            !resident,
            "{row}: premise: the fill in flight holds an extent that is not published"
        );
        assert_eq!(ask(&dir, &base, 1), Ok(1));
        tenure.turn(2 * ASK_PERIOD_US, taken, idle);
        let answer = tenure.record().expect("the answer to the ask");
        let flight = answer.in_flight.as_ref();
        assert_eq!(
            (
                answer.ask,
                flight.map(|flight| (flight.op.as_str(), flight.key))
            ),
            (Some(1), Some(("fill", 1))),
            "{row}: the answer names the fill in flight"
        );
        let ranges = match armed {
            true => vec![[fresh.bytes.start, fresh.bytes.end]],
            false => Vec::new(),
        };
        assert_eq!(
            (&answer.ranges, answer.unlisted_rise),
            (&ranges, 0),
            "{row}: an armed watch alone copied the holders when the fill was taken, so its answer alone \
             names the fill's extent: {fresh:?}"
        );
        drop(filling);
    }
}

#[test]
fn an_armed_hold_reads_the_tenure_s_stop_once_on_the_turn_that_parks_and_on_no_turn_before_it() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    let parks = Rc::new(Cell::new(0));
    let parking = Rc::clone(&parks);
    let park = Box::new(move || parking.set(parking.get() + 1));
    let held = Some(Instant::PayloadWrite);
    let watch = Watch::of(&dir, &base, (1, 2), held, park).unwrap();
    let _watching = watching(watch);
    let (reads, published) = (Cell::new(0), Cell::new(0));
    let stopped = || {
        reads.set(reads.get() + 1);
        false
    };
    let publish = |name: &str, bytes: &[u8]| {
        published.set(published.get() + 1);
        super::super::cell::state::publish(&dir, name, bytes)
    };
    // One turn of the watch, and behind it the reads of the stop, the parks and the publications so far.
    let turn = |now_us: u64, acked: u64, report: VolumeReport| {
        let acts = Counts {
            taken: acked,
            acked,
            flight: None,
            offered: false,
        };
        let turn = || Turn {
            now_us,
            acts,
            report,
            table_commands: 0,
            capture_lost: (LostTries::default(), 0),
            storage: &storage,
            session: (7 << 32) + 1,
            held_invalidations: 0,
            ending: false,
            stopped: &stopped,
            publish: &publish,
            refused: &|| false,
        };
        turned(turn);
        // The worker's piece runs on this thread, and its answer is taken, until the worker owes none.
        while worked(turn) {}
        (reads.get(), parks.get(), published.get())
    };
    let idle = VolumeReport::default();
    let writing = VolumeReport {
        writes_submitted: 1,
        ..idle
    };
    assert_eq!(
        turn(1, 0, writing),
        (0, 0, 0),
        "a watch that is not armed reads no stop"
    );
    for now_us in [2, 3] {
        assert_eq!(
            turn(now_us, 3, idle),
            (0, 0, 0),
            "an armed hold reads no stop on a turn with no payload write outstanding"
        );
    }
    assert_eq!(
        turn(4, 3, writing),
        (1, 1, 1),
        "the turn that parks reads the stop once, as its last read ahead of the record"
    );
    let hold = Record::read(&dir, &base, 1).unwrap();
    let hold = hold.expect("the record of the hold");
    assert_eq!(
        (hold.instant.as_str(), hold.outstanding.payload_writes),
        (Instant::PayloadWrite.word(), 1)
    );
    assert_eq!(
        turn(5, 3, writing),
        (1, 1, 1),
        "a parked watch reads no stop"
    );
}

#[test]
fn the_watch_looks_for_an_ask_once_in_the_ask_period_of_the_turn_clock() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    let watch = Watch::of(&dir, &base, (1, KEYS), None, Box::new(|| ())).unwrap();
    let _watching = watching(watch);
    let tenure = Handed {
        storage: &storage,
        dir: &dir,
        of: (1, (7 << 32) + 1),
        published: Cell::new(0),
    };
    let answered = |now_us: u64| {
        tenure.turn(now_us, Counts::default(), VolumeReport::default());
        let answer = tenure.record().and_then(|record| record.ask);
        (tenure.published.get(), answer)
    };
    assert_eq!(ask(&dir, &base, 1), Ok(1));
    assert_eq!(
        answered(ASK_PERIOD_US - 1),
        (0, None),
        "a turn inside the first period reads no ask"
    );
    assert_eq!(
        answered(ASK_PERIOD_US),
        (1, Some(1)),
        "the turn at the period answers"
    );
    assert_eq!(ask(&dir, &base, 1), Ok(2));
    for inside in [ASK_PERIOD_US, 2 * ASK_PERIOD_US - 1] {
        assert_eq!(
            answered(inside),
            (1, Some(1)),
            "{inside}: the second ask stands unread inside the period of the look that answered"
        );
    }
    assert_eq!(answered(2 * ASK_PERIOD_US), (2, Some(2)));
    assert_eq!(
        answered(3 * ASK_PERIOD_US),
        (2, Some(2)),
        "a look that finds no ask above the answered one publishes nothing"
    );
    assert_eq!(ask(&dir, &base, 1), Ok(3));
    assert_eq!(
        answered(4 * ASK_PERIOD_US - 1),
        (2, Some(2)),
        "a look that found no ask begins a period too"
    );
    assert_eq!(answered(4 * ASK_PERIOD_US), (3, Some(3)));
}

/// `opened` opens `log` over a delta region of sixteen blocks and returns whether its admission opened.
fn opened(log: &mut crate::storage::recovery::suffix::SuffixLog) -> bool {
    use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
    use crate::storage::recovery::delta_tests::{SESSION, shard};
    use crate::storage::recovery::suffix::SuffixLimits;
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 64,
        rest_ns: 50_000_000,
    };
    let layout = Layout {
        units: FIRST_SLOT_UNIT + 16,
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let suffix = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: 16,
    };
    let identity = (crate::storage::record::Crc32c::detect(), shard());
    log.open(identity, (limits, &layout), suffix, 0)
}

/// The owner took the invalidation where its count of held INVALIDATEs rose over the flight, or behind a flight that
/// ended with no answer. The removal's record is persisted once the prefix reaches the journal's end at that turn,
/// and a take that appended none has none persisted.
#[test]
fn a_removal_is_persisted_from_the_prefix_that_covers_the_journal_as_the_owner_took_it() {
    use crate::storage::recovery::delta::{Cause, Record as Change};
    use crate::storage::recovery::delta_tests::{remove, wide};
    let storage = crate::storage::owner_fixture::storage(8);
    let logged = storage.with_suffix(|log| {
        let opened = opened(log);
        log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
        log.seal_cut();
        log.append(1, &Change::Insert(wide(1, 1, 1))).unwrap();
        (opened, log.head())
    });
    assert_eq!(logged.ok(), Some((true, 1)), "one block is sealed");
    let (fills, removes) = (Some(Op::Fill), Some(Op::Invalidate));
    let stated = |persisted: [bool; 3]| {
        persisted.map(|persisted| {
            Some(Removal {
                key: 3,
                version: 1,
                persisted,
            })
        })
    };
    let (taken, bare) = (stated([false, false, true]), stated([false; 3]));
    let tenures = [
        vec![
            (fills, 0, 0, false, [None; 3], "a fill removes nothing"),
            (removes, 1, 1, false, [None; 3], "another one is held"),
            (removes, 1, 2, true, taken, "its block is open"),
            (None, 1, 2, false, taken, "its flight ended unanswered"),
            (fills, 1, 2, false, taken, "another act flies"),
            (None, 2, 2, false, taken, "that act's acknowledgment"),
            (removes, 2, 2, false, taken, "the act is sent again"),
            (None, 3, 1, false, [None; 3], "its own acknowledgment"),
        ],
        vec![
            (removes, 0, 0, false, [None; 3], "the act is sent"),
            (None, 0, 1, true, taken, "taken as its flight ended"),
        ],
        vec![
            (removes, 0, 0, false, [None; 3], "the act is sent"),
            (None, 0, 0, false, [None; 3], "its flight ends untaken"),
            (None, 0, 1, true, taken, "a frame of it is taken later"),
        ],
        vec![
            (removes, 0, 0, false, [None; 3], "the act is sent"),
            (removes, 0, 1, false, bare, "unread: a take of no resident"),
            (removes, 0, 1, true, bare, "a later record of another act"),
        ],
        vec![
            (removes, 0, 0, false, [None; 3], "the act is sent"),
            (removes, 0, 1, false, bare, "a take of no resident"),
        ],
    ];
    for rows in tenures {
        let mut pass = Pass::new(PassStage::PublishSubmitted);
        for (flight, acked, held, appends, removal, what) in rows {
            if appends {
                let removed = remove(&wide(0, 0, 1), Cause::Invalidate);
                let appended = storage.with_suffix(|log| log.append(1, &removed).is_ok());
                assert_eq!(appended.ok(), Some(true), "{what}");
            }
            let flight = flight.map(|op| Request {
                op,
                key: 3,
                version: 1,
                class: 0,
            });
            let acts = Counts {
                taken: 1,
                acked,
                flight,
                offered: flight.is_some(),
            };
            let mut note = || pass.note_removal(&still(&storage, acts, held));
            match what.starts_with("unread") {
                true => storage.with_suffix(|_| note()).unwrap(),
                false => note(),
            }
            let stated = [0, 1, 2].map(|persisted| pass.stated(persisted).removal);
            assert_eq!(stated, removal, "{what}");
        }
    }
}

#[test]
fn a_suffix_hold_waits_while_the_sealed_block_is_queued_beside_another_metadata_command() {
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::wide;
    use crate::storage::recovery::suffix_tests::take;
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    let sealed = storage.with_suffix(|log| {
        let opened = opened(log);
        log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
        log.seal_cut();
        (opened, log.durable(), log.head(), log.pending())
    });
    assert_eq!(
        sealed.ok(),
        Some((true, 0, 1, true)),
        "the sealed block waits for its write"
    );
    let parks = Rc::new(Cell::new(0));
    let parking = Rc::clone(&parks);
    let park = Box::new(move || parking.set(parking.get() + 1));
    let held = Some(Instant::SuffixWrite);
    let watch = Watch::of(&dir, &base, (1, 2), held, park).unwrap();
    let _watching = watching(watch);
    let tenure = Handed {
        storage: &storage,
        dir: &dir,
        of: (1, (7 << 32) + 1),
        published: Cell::new(0),
    };
    let armed = Counts {
        taken: 1,
        acked: 1,
        flight: None,
        offered: false,
    };
    let other = VolumeReport {
        metadata_submitted: 1,
        ..VolumeReport::default()
    };
    tenure.turn(ASK_PERIOD_US, armed, other);
    assert_eq!(
        (parks.get(), tenure.published.get(), tenure.record()),
        (0, 0, None),
        "the outstanding metadata command is no write of the queued block"
    );
    let taken = storage.with_suffix(|log| (take(log).map(|(lsn, _)| lsn), log.pending()));
    assert_eq!(
        taken.ok(),
        Some((Some(0), false)),
        "the block's write is issued"
    );
    let written = VolumeReport {
        metadata_submitted: 2,
        metadata_done: 1,
        ..VolumeReport::default()
    };
    tenure.turn(ASK_PERIOD_US + 1, armed, written);
    assert_eq!((parks.get(), tenure.published.get()), (1, 1));
    let hold = tenure.record().expect("the record of the hold");
    let word = Instant::SuffixWrite.word();
    assert_eq!((hold.instant.as_str(), hold.ask), (word, None));
    assert_eq!(
        (
            hold.outstanding.metadata_commands,
            hold.journal.persisted,
            hold.journal.head
        ),
        (1, 0, 1),
        "the same count of metadata commands parks once the block is taken: {hold:?}"
    );
    assert_eq!(
        (&hold.in_flight, hold.ranges.len()),
        (&None, 0),
        "no fill is in flight, so the record names no range"
    );
}

/// The two held instants at their bounds. A payload write that failed has ended: the hold counts it among the
/// writes that are done. A metadata command outstanding below a journal whose persisted prefix stands at its
/// head is no write of a journal block: the suffix's hold waits for a block above the prefix.
#[test]
fn a_failed_payload_write_is_none_outstanding_and_a_suffix_hold_waits_for_a_block_above_the_persisted_prefix()
 {
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::wide;
    use crate::storage::recovery::suffix_tests::take;
    let armed = Counts {
        taken: 1,
        acked: 1,
        flight: None,
        offered: false,
    };
    let run = |instant: Instant, reports: [VolumeReport; 2], written: bool| {
        let setup = owner_setup();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let storage = crate::storage::owner_fixture::storage(8);
        let words = storage.with_suffix(|log| {
            let opened = opened(log);
            (opened, log.durable(), log.head(), log.pending())
        });
        assert_eq!(
            words.ok(),
            Some((true, 0, 0, false)),
            "the journal holds no block: its persisted prefix stands at its head"
        );
        let parks = Rc::new(Cell::new(0));
        let parking = Rc::clone(&parks);
        let park = Box::new(move || parking.set(parking.get() + 1));
        let watch = Watch::of(&dir, &base, (1, 2), Some(instant), park).unwrap();
        let _watching = watching(watch);
        let tenure = Handed {
            storage: &storage,
            dir: &dir,
            of: (1, (7 << 32) + 1),
            published: Cell::new(0),
        };
        let [ended, outstanding] = reports;
        tenure.turn(ASK_PERIOD_US, armed, ended);
        let waited = (parks.get(), tenure.published.get(), tenure.record());
        if written {
            let taken = storage.with_suffix(|log| {
                log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
                log.seal_cut();
                (take(log).map(|(lsn, _)| lsn), log.durable(), log.head())
            });
            assert_eq!(
                taken.ok(),
                Some((Some(0), 0, 1)),
                "a block above the persisted prefix, with its write issued"
            );
        }
        tenure.turn(ASK_PERIOD_US + 1, armed, outstanding);
        (waited, parks.get(), tenure.record())
    };
    let failed = VolumeReport {
        writes_submitted: 1,
        writes_failed: 1,
        ..VolumeReport::default()
    };
    let pending = VolumeReport {
        writes_submitted: 2,
        writes_failed: 1,
        ..VolumeReport::default()
    };
    let (waited, parks, hold) = run(Instant::PayloadWrite, [failed, pending], false);
    assert_eq!(
        waited,
        (0, 0, None),
        "one payload write submitted and failed: none is outstanding, and the owner serves on"
    );
    let hold = hold.expect("the record of the hold behind the second write");
    assert_eq!(
        (
            parks,
            hold.instant.as_str(),
            hold.outstanding.payload_writes
        ),
        (1, Instant::PayloadWrite.word(), 1),
        "a second write neither done nor failed parks the owner, and the record counts it alone"
    );
    let command = VolumeReport {
        metadata_submitted: 1,
        ..VolumeReport::default()
    };
    let (waited, parks, hold) = run(Instant::SuffixWrite, [command, command], true);
    assert_eq!(
        waited,
        (0, 0, None),
        "a metadata command outstanding while the persisted prefix stands at the head parks no owner"
    );
    let hold = hold.expect("the record of the hold behind the block's write");
    assert_eq!(
        (parks, hold.journal.persisted, hold.journal.head),
        (1, 0, 1),
        "the same count of metadata commands parks once a block stands above the prefix: {hold:?}"
    );
}

#[test]
fn a_tenure_behind_an_earlier_start_counts_the_recorded_ranges_under_its_own_resident_slots() {
    use crate::storage::owner_fixture::{Device, arena, invalidate, publish, storage_filling};
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let owned = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&owned);
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let first = opening(&dir, 1).session.expect("the session of start 1");
    let storage = storage_filling(4, 3);
    let arena = arena(4);
    let mut device = Device::new(&storage, &arena);
    for n in 1..=3 {
        publish(&storage, &mut device, &object(n), 16, &[n; 4096]);
    }
    let mut slots = extents(&storage);
    slots.sort_by_key(|(extent, _)| extent.bytes.start);
    let [one, two, three] = [0, 1, 2].map(|at| slots[at].0.clone());
    assert_eq!(slots.len(), 3, "{slots:?}");
    assert_eq!(
        two.bytes.end, three.bytes.start,
        "two extents lie side by side: {slots:?}"
    );
    let sessions = storage.live_pool().expect("a live pool").generations();
    let own = first + (1 << 32);
    let moved = |extent: &HeldExtent, session: u64| {
        sessions[extent.holder.slot_index()].store(session, Ordering::Relaxed);
    };
    // The two ranges distinguish coverage of a single extent from coverage spanning two adjacent extents.
    let ranges = vec![
        [one.bytes.start, one.bytes.end],
        [two.bytes.start, three.bytes.end],
    ];
    {
        let watch = Watch::of(&dir, &base, (1, KEYS), None, Box::new(|| ())).unwrap();
        let _watching = watching(watch);
        let tenure = Handed {
            storage: &storage,
            dir: &dir,
            of: (1, first),
            published: Cell::new(0),
        };
        assert_eq!(ask(&dir, &base, 1), Ok(1));
        tenure.turn(ASK_PERIOD_US, Counts::default(), VolumeReport::default());
        let record = tenure.record().expect("the answer of start 1");
        assert_eq!((record.session, record.reuse), (first, None));
        let mut record = as_hold(record, ranges[0]);
        record.ranges = ranges.clone();
        let text = super::instants::line(&record);
        super::super::cell::state::publish(&dir, "cell-instant.1", text.as_bytes()).unwrap();
    }
    for extent in [&one, &two, &three] {
        moved(extent, first);
    }
    let parks = Rc::new(Cell::new(0));
    let parking = Rc::clone(&parks);
    let park = Box::new(move || parking.set(parking.get() + 1));
    let held = Some(Instant::PayloadWrite);
    let watch = Watch::of(&dir, &base, (2, KEYS), held, park).unwrap();
    let _watching = watching(watch);
    let tenure = Handed {
        storage: &storage,
        dir: &dir,
        of: (2, own),
        published: Cell::new(0),
    };
    let writing = VolumeReport {
        writes_submitted: 1,
        ..VolumeReport::default()
    };
    let refilling = Counts {
        taken: KEYS + 1,
        acked: KEYS,
        flight: None,
        offered: false,
    };
    let covered = |number: u64| {
        assert_eq!(ask(&dir, &base, 2), Ok(number));
        tenure.turn(number * ASK_PERIOD_US, refilling, writing);
        let record = tenure.record().expect("the answer of start 2");
        assert_eq!((record.ask, record.session), (Some(number), own));
        let reuse = record
            .reuse
            .expect("a tenure behind start 1 states its reuse");
        assert_eq!((reuse.earlier, reuse.ranges), (1, 2), "{record:?}");
        reuse.covered
    };
    assert_eq!(
        covered(1),
        0,
        "resident slots of the earlier session lie over both ranges and cover none"
    );
    moved(&one, own);
    assert_eq!(
        covered(2),
        1,
        "the first range lies under a slot of this tenure"
    );
    moved(&two, own);
    assert_eq!(
        covered(3),
        1,
        "the second range's tail lies under a slot of the earlier session"
    );
    moved(&three, own);
    assert_eq!(
        covered(4),
        2,
        "two slots of this tenure cover the second range"
    );
    invalidate(&storage, &object(1)).expect("the invalidation");
    let retired: Vec<_> = extents(&storage)
        .into_iter()
        .filter(|(_, resident)| !resident)
        .collect();
    assert_eq!(retired.len(), 1, "{retired:?}");
    assert_eq!(
        covered(5),
        1,
        "a slot of this tenure that is retired covers nothing: {retired:?}"
    );
    assert_eq!(
        parks.get(),
        0,
        "a start behind an earlier start holds at no payload write"
    );
}

#[test]
fn a_publisher_s_sample_gives_each_acknowledgment_with_no_end_yet_the_journal_end_of_its_own_try() {
    use super::instants::{late, owed, sampled};
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::wide;
    use crate::storage::recovery::suffix_tests::take;
    let storage = crate::storage::owner_fixture::storage(8);
    let appended = storage.with_suffix(|log| {
        let opened = opened(log);
        log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
        opened
    });
    assert_eq!(appended.ok(), Some(true));
    // Two acts are acknowledged and neither has an end yet: each acknowledgment's own try found the mutex held.
    // The open block holds a record, so the sample states the journal's end one block past the head: a sample that
    // stated the head there would show a reader of the record an idle journal over an unwritten record.
    let mut ends = Vec::new();
    let (unwritten, pending) = sampled(&storage, &mut ends, 2).expect("the try succeeds");
    assert_eq!(
        (
            unwritten.persisted,
            unwritten.head,
            unwritten.end,
            pending,
            ends.as_slice()
        ),
        (0, 0, Some(1), false, &[1, 1][..]),
        "each late acknowledgment takes the end of the publisher's own try, one block past the head"
    );
    assert_eq!(
        owed(&ends, unwritten.persisted),
        0,
        "the open block is unwritten"
    );
    let written = storage.with_suffix(|log| {
        log.seal_cut();
        let (lsn, _) = take(log).expect("a sealed block");
        log.written(lsn);
    });
    assert_eq!(written.ok(), Some(()));
    // One act took its end on its own turn, and two more were acknowledged behind it with no end.
    let mut ends = vec![1];
    let (journal, _) = sampled(&storage, &mut ends, 3).expect("the try succeeds");
    assert_eq!(
        (
            journal.persisted,
            journal.head,
            journal.end,
            ends.as_slice()
        ),
        (1, 1, Some(1), &[1, 1, 1][..])
    );
    assert_eq!(
        owed(&ends, journal.persisted),
        3,
        "the record counts every act its turn counts as acknowledged, as the sample of a loss does"
    );
    // A sample whose try finds the mutex held reads nothing and gives no acknowledgment an end.
    let mut short = vec![1];
    let held = storage.with_suffix(|_| sampled(&storage, &mut short, 3));
    assert_eq!((held.ok(), short.as_slice()), (Some(None), &[1][..]));
    // An end that stands is kept as it is, and no end is taken away.
    let mut kept = vec![0, 0, 0];
    late(&mut kept, 2, 9);
    assert_eq!(kept, [0, 0, 0]);
    late(&mut kept, 4, 9);
    assert_eq!(kept, [0, 0, 0, 9]);
}

#[test]
fn a_hold_and_an_answer_count_as_owed_an_act_whose_acknowledgment_s_own_try_found_the_mutex_held() {
    use crate::storage::recovery::delta::Record as Change;
    use crate::storage::recovery::delta_tests::wide;
    use crate::storage::recovery::suffix_tests::take;
    for held in [None, Some(Instant::PayloadWrite)] {
        let setup = owner_setup();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let storage = crate::storage::owner_fixture::storage(8);
        let written = storage.with_suffix(|log| {
            let opened = opened(log);
            log.append(1, &Change::Insert(wide(0, 0, 1))).unwrap();
            log.seal_cut();
            let (lsn, _) = take(log).expect("a sealed block");
            log.written(lsn);
            (opened, log.durable(), log.head())
        });
        assert_eq!(written.ok(), Some((true, 1, 1)), "the journal is written");
        let parks = Rc::new(Cell::new(0));
        let parking = Rc::clone(&parks);
        let park = Box::new(move || parking.set(parking.get() + 1));
        let mut watch = Watch::of(&dir, &base, (1, 2), held, park).unwrap();
        let publish =
            |name: &str, bytes: &[u8]| super::super::cell::state::publish(&dir, name, bytes);
        let turn = Turn {
            now_us: ASK_PERIOD_US,
            acts: Counts {
                taken: 2,
                acked: 2,
                flight: None,
                offered: false,
            },
            report: VolumeReport {
                writes_submitted: 1,
                ..VolumeReport::default()
            },
            table_commands: 0,
            capture_lost: (LostTries::default(), 0),
            storage: &storage,
            session: (7 << 32) + 1,
            held_invalidations: 0,
            ending: false,
            stopped: &|| false,
            publish: &publish,
            refused: &|| false,
        };
        // The acknowledgment's own try runs while the capture mutex is held, so neither act takes an end.
        let contended = storage.with_suffix(|_| watch.acknowledged(&turn));
        assert_eq!(contended.ok(), Some(()));
        // The publisher's try of the same turn finds the mutex free.
        let record = match held {
            None => {
                assert_eq!(ask(&dir, &base, 1), Ok(1));
                watch.asked(&turn);
                while watch.worked(&turn) {}
                Record::read(&dir, &base, 1).unwrap().expect("the answer")
            }
            Some(_) => {
                assert!(watch.hold(&turn), "the watch holds at the payload write");
                Record::read(&dir, &base, 1).unwrap().expect("the hold")
            }
        };
        assert_eq!(
            (record.ask, parks.get()),
            (held.is_none().then_some(1), u32::from(held.is_some())),
            "{record:?}"
        );
        assert_eq!(
            (record.acked, record.owed, record.journal.persisted),
            (2, 2, 1),
            "the record counts both acts, whose journal block is written, as owed: {record:?}"
        );
    }
}

#[test]
fn a_second_watch_on_a_thread_is_refused_and_the_standing_watch_stays() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let watch_of = |mark: &Rc<()>| {
        let mark = Rc::clone(mark);
        let park = Box::new(move || drop(Rc::clone(&mark)));
        Watch::of(&dir, &base, (1, 2), None, park).unwrap()
    };
    let (standing, second) = (Rc::new(()), Rc::new(()));
    let _watching = watching(watch_of(&standing));
    let other = watch_of(&second);
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| watching(other)));
    assert!(refused.is_err(), "a second watch on the thread is refused");
    assert_eq!(
        (Rc::strong_count(&standing), Rc::strong_count(&second)),
        (2, 1),
        "the standing watch holds its park hook and the refused watch is dropped"
    );
}

#[test]
fn a_refused_watch_that_owns_the_standing_watch_s_guard_drops_with_the_slot_free() {
    let case = concat!(
        "storage::device::spdk::hardware_tests::gated::instants_tests::",
        "a_refused_watch_that_owns_the_standing_watch_s_guard_drops_with_the_slot_free",
    );
    crate::exact_child::run(case, Duration::from_secs(60), || {
        let setup = owner_setup();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let plain = || Watch::of(&dir, &base, (1, 2), None, Box::new(|| {})).unwrap();
        let standing = watching(plain());
        let park = Box::new(move || {
            let _ = &standing;
        });
        let owning = Watch::of(&dir, &base, (1, 2), None, park).unwrap();
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| watching(owning)));
        assert!(refused.is_err(), "a second watch on the thread is refused");
        let _third = watching(plain());
    });
}

/// An answer states the counts of the storage's locks as they read at its turn: the pool gate's failed tries and
/// the sum of the shard gates', read from the storage with no lock, so the answer is written while the case holds
/// the pool gate, and the capture mutex's lost tries of both ends as the turn hands them from the owner's report,
/// the owner thread's and the store lane's by kind. The record read is the answer to the case's ask.
#[test]
fn an_answer_states_the_gates_failed_tries_and_the_capture_mutex_s_lost_tries_of_both_ends() {
    use super::instants::Tries;
    use crate::storage::attempt_tests::shard_control;
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    assert_eq!(storage.with_suffix(opened), Ok(true), "the journal is open");
    // The two gates' counts are written where they stand, as two distinct values, so a record that crossed them
    // or read another counter fails the case.
    let pool = storage.pool().telemetry();
    pool.failed_tries.store(3, Ordering::Relaxed);
    (shard_control(&storage).failed_tries).store(5, Ordering::Relaxed);
    let mut watch = Watch::of(&dir, &base, (1, 2), None, Box::new(|| ())).unwrap();
    let publish = |name: &str, bytes: &[u8]| super::super::cell::state::publish(&dir, name, bytes);
    let lane = LostTries {
        sample: 1,
        continuation: 2,
        certification: 3,
        extension: 4,
        placement: 5,
        open: 6,
    };
    let turn = Turn {
        now_us: ASK_PERIOD_US,
        acts: Counts {
            taken: 0,
            acked: 0,
            flight: None,
            offered: false,
        },
        report: VolumeReport::default(),
        table_commands: 0,
        capture_lost: (lane, 7),
        storage: &storage,
        session: (7 << 32) + 1,
        held_invalidations: 0,
        ending: false,
        stopped: &|| false,
        refused: &|| false,
        publish: &publish,
    };
    assert_eq!(ask(&dir, &base, 1), Ok(1));
    // The answer is written while the case holds the pool gate: a read of the gate's count that waited on the
    // gate, as the pool's report does for its ledger, would not return.
    let gate = storage.pool().try_lock_quiet().expect("a free pool gate");
    watch.asked(&turn);
    while watch.worked(&turn) {}
    gate.release();
    let record = Record::read(&dir, &base, 1).unwrap().expect("the answer");
    let stated = Tries {
        pool_gate: 3,
        shard_gates: 5,
        capture_owner: 7,
        capture_lane: LostTries {
            sample: 1,
            continuation: 2,
            certification: 3,
            extension: 4,
            placement: 5,
            open: 6,
        },
    };
    assert_eq!(
        (record.ask, record.tries),
        (Some(1), stated),
        "the answer to the case's ask and its counts: {record:?}"
    );
}

#[test]
fn the_point_s_variable_names_one_of_ten_points_and_stands_beside_no_instant() {
    let names = [
        "segment-write",
        "segment-landed",
        "header-write",
        "header-landed",
        "suffix-write",
        "suffix-landed",
        "checkpoint-write",
        "checkpoint-landed",
        "invalidation-write",
        "invalidation-landed",
    ];
    let listed = names.join(", ");
    for name in names {
        let read = given(&[("POINT", name)]).unwrap();
        let instant = read.instant.expect(name);
        let point = instant.point().expect(name);
        assert_eq!(
            (point.name(), instant.word(), instant.held()),
            (name, name, true)
        );
        assert_eq!(point.keeps(), name.ends_with("-write"), "{name}");
        let passed = [("KESTRIKE_CELL_POINT".to_owned(), name.to_owned())];
        assert_eq!(read.passed(), passed, "{name}");
        let word = serde_json::to_string(&instant).unwrap();
        assert_eq!(word, format!("\"{name}\""));
        assert_eq!(serde_json::from_str::<Instant>(&word).ok(), Some(instant));
        assert_eq!(
            Instant::parse(name),
            None,
            "{name}: no word of the instant's variable"
        );
        let beside = given(&[("INSTANT", "streaming"), ("POINT", name)]).unwrap_err();
        assert!(
            beside.starts_with("KESTRIKE_CELL_POINT: it admits no word beside"),
            "{beside}"
        );
    }
    assert_eq!(given(&[("POINT", "")]), Ok(Given::default()));
    let others = [
        "root-slot-write",
        "root-slot-landed",
        "activation-write",
        "streaming",
        "payload-write-outstanding",
        "Segment-write",
        "segment",
    ];
    for word in others {
        let refused = given(&[("POINT", word)]).unwrap_err();
        let admits = format!("KESTRIKE_CELL_POINT: it admits one of {listed}");
        assert_eq!(refused, admits, "{word:?}");
    }
}

/// The record on a start's instant is bound to the start record that stands at its ordinal. A start behind a
/// wipe that left the record draws the same ordinal again: two start records of one run, cycle and ordinal
/// differ, and the record that was lodged for the first stands at the second. The owner of the second start
/// finds an entry that is not its own and lodges nothing over it, and a reader refuses the record as another
/// start's; the record that is lodged for the second start is accepted and read. The rows are the armed
/// record and the record of a start that was given no instant. A record that stated its run, cycle and
/// ordinal alone is taken as the second start's own in each row.
#[test]
fn a_record_on_the_instant_of_another_launch_at_the_same_ordinal_is_refused_by_its_start_and_by_its_readers()
 {
    use super::super::cell::state;
    let held = given(&[("INSTANT", "payload-write-outstanding")]).unwrap();
    for (kind, crash) in [("armed", held), ("given", Given::default())] {
        let setup = owner_setup();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let name = record_name(kind, 1);
        let first = started(&dir, &base, 1);
        assert_eq!(Armed::lodged(&dir, &base, 1, &crash), Ok(()), "{kind}");
        let lodged = state::read(&dir, &name).unwrap().expect("the record");
        assert!(
            lodged.contains(&first),
            "{kind}: the record states its start"
        );
        // The same ordinal on the same boot, launched at another reading of the clock.
        let again = start_record(&base, 1, FIRST_BOOT, (2_000_000, None, None), true);
        state::publish(&dir, "cell-start.1", again.as_bytes()).unwrap();
        let second = launched(&dir, 1).expect("the second start record");
        assert_ne!(second, first, "premise: two start records of one ordinal");
        let foreign = Err(format!("{name} holds another record than this start's"));
        assert_eq!(Armed::unopposed(&dir, &base, 1, &crash), foreign, "{kind}");
        assert_eq!(Armed::lodged(&dir, &base, 1, &crash), foreign, "{kind}");
        let kept = state::read(&dir, &name).unwrap();
        assert_eq!(
            kept.as_deref(),
            Some(lodged.as_str()),
            "{kind}: the entry stays"
        );
        let another =
            format!("{name} states another start record than the one that stands at its ordinal");
        assert_eq!(Armed::worded(&dir, &base, 1), Err(another), "{kind}");
        // The control: the record that the second start lodges.
        std::fs::remove_file(dir.join(&name)).unwrap();
        assert_eq!(Armed::lodged(&dir, &base, 1, &crash), Ok(()), "{kind}");
        assert_eq!(Armed::unopposed(&dir, &base, 1, &crash), Ok(()), "{kind}");
        let word = Armed::worded(&dir, &base, 1).map(|armed| armed.map(|armed| armed.instant));
        assert_eq!(
            word,
            Ok(crash.instant),
            "{kind}: the second start's own record"
        );
    }
}

/// One writer of the record's name at a time: a hold takes no turn on which the worker owes the word on a
/// record. The watch is armed at a payload write. An ask stands, a look finds it, and the turn that takes the
/// look's answer makes the ask's answer and hands it over; the worker stands ahead of its write, as at a
/// barrier. The payload write is outstanding and the owner turns: it parks nobody and writes nothing. Behind
/// the worker's publication the owner parks at the next turn whose write is outstanding, and the record that
/// stands is the hold's. A hold that publishes beside the worker parks on the first of those turns, with the
/// answer's write still to come at the same staging name.
#[test]
fn a_hold_takes_no_turn_on_which_the_worker_owes_an_answer_and_parks_at_the_next_write_behind_it() {
    use crate::storage::owner_fixture::storage_filling;
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = storage_filling(4, 3);
    let parks = Rc::new(Cell::new(0));
    let parking = Rc::clone(&parks);
    let park = Box::new(move || parking.set(parking.get() + 1));
    let held = Some(Instant::PayloadWrite);
    let watch = Watch::of(&dir, &base, (1, 0), held, park).unwrap();
    let _watching = watching(watch);
    let tenure = Handed {
        storage: &storage,
        dir: &dir,
        of: (1, (7 << 32) + 1),
        published: Cell::new(0),
    };
    let acts = Counts::default();
    let idle = VolumeReport::default();
    let writing = VolumeReport {
        writes_submitted: 1,
        ..idle
    };
    assert_eq!(ask(&dir, &base, 1), Ok(1));
    tenure.hook(ASK_PERIOD_US, acts, idle);
    assert!(
        tenure.work(ASK_PERIOD_US, acts, idle),
        "the look ran, and the turn that took its answer handed the ask's answer over"
    );
    assert_eq!(
        (tenure.published.get(), parks.get()),
        (0, 0),
        "the answer waits for its worker"
    );
    for turn in 1..=2 {
        tenure.hook(ASK_PERIOD_US + turn, acts, writing);
        assert_eq!(
            (tenure.published.get(), parks.get(), tenure.record()),
            (0, 0, None),
            "turn {turn} with the payload write outstanding and the answer owed: no park and no write"
        );
    }
    assert!(
        tenure.work(ASK_PERIOD_US + 3, acts, writing),
        "the worker publishes the answer"
    );
    let answer = tenure.record().expect("the answer to the ask 1");
    assert_eq!(
        (answer.instant.as_str(), answer.ask, parks.get()),
        (ASKED, Some(1), 0)
    );
    assert_eq!(
        answer.outstanding.payload_writes, 0,
        "the answer states the turn that made it, which read no write outstanding: {answer:?}"
    );
    tenure.hook(ASK_PERIOD_US + 4, acts, writing);
    assert_eq!(
        (tenure.published.get(), parks.get()),
        (2, 1),
        "the owner parks at the next turn whose write is outstanding, behind its own record"
    );
    let hold = tenure.record().expect("the record of the hold");
    assert_eq!(
        (hold.instant.as_str(), hold.ask),
        (Instant::PayloadWrite.word(), None),
        "the record that stands is the hold's"
    );
}

/// A tenure starts a worker for the watch of its thread, and none where no watch is installed: the hook of such
/// a tenure stays one read of a thread-local, and no thread reads the state directory for it.
#[test]
fn a_tenure_starts_a_worker_for_the_watch_of_its_thread_and_none_where_no_watch_is_installed() {
    use super::owner::WATCH_WORKERS;
    assert!(
        super::instants::staffed().is_none(),
        "no watch stands on this thread, and nothing hands out a worker's side"
    );
    let ran = |watched: bool| {
        let setup = owner_setup();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let watch = || Watch::of(&dir, &base, (1, KEYS), None, Box::new(|| ())).unwrap();
        let watching = watched.then(|| watching(watch()));
        WATCH_WORKERS.set(0);
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
        let taken = super::instants::staffed().is_none();
        drop(watching);
        assert_eq!(
            (tenured.open, &tenured.stopped),
            (Opened::Cold, &Stopped::Clean),
            "{tenured:?}"
        );
        (WATCH_WORKERS.get(), taken)
    };
    assert_eq!(
        ran(false),
        (0, true),
        "a tenure with no watch starts no worker"
    );
    assert_eq!(
        ran(true),
        (1, true),
        "a tenure with a watch starts one worker, which took the watch's side of the exchange"
    );
}

/// The end of a tenure with an ask outstanding returns, and waits for one piece at the most. The watch's worker
/// stands at a barrier ahead of the look that finds the ask, and the tenure is asked to stop. The barrier opens
/// when the rig's device is gone, so the volume was given back while the worker still stood there: the join of
/// the worker comes behind the volume's release and waits for that one look. The ask that the end overtook has
/// no answer. A scope that left the watch's exchange open would wait for a worker that waits for its next
/// piece, and the tenure would not return.
#[test]
fn the_end_of_a_tenure_with_an_ask_outstanding_returns_behind_the_one_piece_that_its_worker_has() {
    use super::instants::{AHEAD, Piece};
    use std::sync::mpsc::channel;
    const LIMIT: Duration = Duration::from_secs(20);
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (free, freed) = channel::<()>();
    let (held, expired) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (stands, late) = (Arc::clone(&held), Arc::clone(&expired));
    AHEAD.set(Some(Box::new(move |piece| {
        if matches!(piece, Piece::Look { .. }) && !stands.swap(true, Ordering::AcqRel) {
            late.store(freed.recv_timeout(LIMIT).is_err(), Ordering::Release);
        }
    })));
    rig.watch = Some(Box::new(move |control| {
        if control.is_none() {
            let _ = free.send(());
        }
    }));
    let watch = Watch::of(&dir, &base, (1, KEYS), None, Box::new(|| ())).unwrap();
    let watching = watching(watch);
    let requested = AtomicBool::new(false);
    let (tenured, asked) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _requested = Raised(&requested);
            let (open, begun) = (dir.join("cell-open.1"), Reading::now());
            while !(open.exists() && held.load(Ordering::Acquire)) {
                if begun.elapsed() > SPAN {
                    return Err("the worker came to no look behind the open".to_owned());
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            // The worker stands ahead of its look. The ask is written behind that, and the stop is raised as
            // this thread ends: the look that is out finds the ask, and no turn takes its answer.
            ask(&dir, &base, 1)
        });
        let run = Run {
            requested: Some(&requested),
            stops_at_open: false,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        (tenured, client.join().unwrap())
    });
    drop(watching);
    assert_eq!(asked, Ok(1), "{tenured:?}");
    assert!(
        held.load(Ordering::Acquire) && !expired.load(Ordering::Acquire),
        "the volume was given back while the worker stood at its look, and the end waited for no limit: \
         {tenured:?}"
    );
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Cold, &Stopped::Clean),
        "{tenured:?}"
    );
    assert_eq!(
        Record::read(&dir, &base, 1),
        Ok(None),
        "the ask that the end overtook has no answer"
    );
}
