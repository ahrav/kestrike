use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::super::PATIENCE;
use super::super::cell::channel::{Call, Remote, Replied, Reply};
use super::super::cell::commands::{Put, put};
use super::super::cell::exercise::{Scene, fill, judged_under};
use super::super::cell::ledger::{Book, Header, Ledger};
use super::super::cell::measure::{Stopped, clock_us};
use super::super::cell::ops::{Op, Outcome, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Act, Fate, Pattern as Acts};
use super::super::cell::rules::{
    Arm, Composition, Event, OPENED_COLD, OPENED_FRESH, OPENED_WARM, Opening, unjudged,
};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::cell::state;
use super::ops::{Link, PLANT, Plant};
use super::owner::{BOUNDS, Inside, SERVICING, Tenured};
use super::owner_tests::{
    Doubled, Paced, PacedTicks, Run, SEED, WATCHDOG, rig, shape, shard_record, tenured_by, widened,
};
use super::sizing;
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::storage::device::sim::{SimControl, Stage};
use crate::storage::owner_fixture::TestPlatform;

pub(super) const SPAN: Duration = Duration::from_secs(20);
pub(super) const KEYS: u64 = 12;
pub(super) const FIRST_BOOT: &str = "6f2a9a1c-0000-4000-8000-0000000000a1";
pub(super) const SECOND_BOOT: &str = "6f2a9a1c-0000-4000-8000-0000000000a2";
const LAUNCH: &str = "0123456789abcdef0123456789abcdef";

pub(super) fn acts() -> Acts {
    Acts::new(SEED, KEYS, shape().classes.clone(), &[3, 1]).unwrap()
}

pub(super) fn header() -> Header {
    Header::new(RUN, CYCLE, SEED, KEYS)
}

fn largest() -> usize {
    shape().largest().unwrap()
}

pub(super) fn asked(acts: &Acts, act: Act) -> Request {
    Request {
        op: act.op,
        key: act.key,
        version: act.version,
        class: acts.class(act.key),
    }
}

pub(super) type Clocked = Remote<fn() -> Option<u64>>;

pub(super) fn remote(dir: &std::path::Path) -> Result<Clocked, String> {
    let clock = clock_us as fn() -> Option<u64>;
    Remote::adopt(dir, (RUN, CYCLE), largest(), (clock, SPAN))
}

/// The fixture requests an unbounded wait. The owner caps each PUT's wait at `max_wait_us`, which the host plan sets
/// to 30 s.
pub(super) const UNBOUNDED_US: u64 = u64::MAX;

pub(super) fn awaiting<'e>(
    dir: &std::path::Path,
    ended: &'e AtomicBool,
) -> Result<Remote<impl FnMut() -> Option<u64> + use<'e>>, String> {
    let clock = move || (!ended.load(Ordering::Acquire)).then_some(0);
    Remote::adopt(dir, (RUN, CYCLE), largest(), (clock, SPAN))
}

pub(super) fn based(dir: &std::path::Path) -> super::super::cell::inputs::Base {
    let state = dir.to_str().unwrap().to_owned();
    let cycle = CYCLE.to_string();
    let var = |name: &str| {
        let value = match name {
            "KESTRIKE_CELL_RUN" => RUN,
            "KESTRIKE_CELL_CYCLE" => cycle.as_str(),
            "KESTRIKE_CELL_DEVICE" => "/dev/nvme1n1",
            "KESTRIKE_CELL_BYTES" => "1073741824",
            "KESTRIKE_CELL_STATE" => state.as_str(),
            "KESTRIKE_CELL_LIMIT_S" => "160",
            "KESTRIKE_CELL_WC_MANIFEST" => "/etc/kestrike/wc.json",
            _ => return None,
        };
        Some(std::ffi::OsString::from(value))
    };
    super::super::cell::inputs::Reader(&var).base().unwrap()
}

pub(super) fn opening(dir: &std::path::Path, ordinal: u64) -> Opening {
    let name = format!("cell-open.{ordinal}");
    let text = state::read(dir, &name).unwrap().expect("the open record");
    let opening = Opening::parse(&text).expect("a gated open record parses");
    let pattern = (SEED, KEYS);
    super::super::cell::exercise::composed(dir, ordinal, opening, &based(dir), pattern).unwrap()
}

pub(super) struct Raised<'a>(pub(super) &'a AtomicBool);

impl Drop for Raised<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[derive(Clone, Default)]
pub(super) struct Held {
    pub(super) removals: Rc<Cell<bool>>,
    pub(super) killed: Rc<Cell<bool>>,
    /// The control of the simulated device the rig attached, once it attached one.
    pub(super) control: Rc<RefCell<Option<SimControl>>>,
}

impl Held {
    pub(super) fn hook(&self, rig: &mut Sim<'_>, region: std::ops::Range<u64>) {
        let attached = Rc::clone(&self.control);
        let watched = Rc::clone(&attached);
        let mut before = rig.watch.take();
        rig.watch = Some(Box::new(move |control| {
            if let Some(before) = before.as_mut() {
                before(control);
            }
            *watched.borrow_mut() = control.cloned();
        }));
        let held = self.clone();
        let stalled = RefCell::new(Vec::new());
        let servicing = move || {
            let attached = attached.borrow();
            let Some(control) = attached.as_ref() else {
                return;
            };
            // A removal held while `removals` stood executes once the flag is lowered.
            if !held.removals.get() && !held.killed.get() {
                for token in stalled.borrow_mut().drain(..) {
                    control.release(token);
                }
            }
            let stage = Stage::Execute;
            let ready = control
                .ready(stage)
                .into_iter()
                .zip(control.candidates(stage));
            for (token, candidate) in ready {
                let bytes = candidate.0;
                let start = u64::from_be_bytes([0, 0, 0, 0, 0, bytes[13], bytes[14], bytes[15]]);
                let removal = bytes[10] == 1 && region.contains(&start);
                if held.killed.get() || (held.removals.get() && removal) {
                    control.hold(token);
                    stalled.borrow_mut().push(token);
                }
            }
        };
        SERVICING.with(|hook| *hook.borrow_mut() = Some(Box::new(servicing)));
    }
}

pub(super) fn unhooked() {
    SERVICING.with(|hook| hook.borrow_mut().take());
}

/// The device units of the delta region that the sizing gives `acts`: the journal's blocks.
pub(super) fn delta_region(acts: &Acts) -> std::ops::Range<u64> {
    let pattern = super::commands::counted(acts);
    let layout = sizing::sized(&widened(&shape()), pattern, &BOUNDS)
        .unwrap()
        .layout;
    let delta = 9 + u64::from(layout.slots) * u64::from(layout.slot_units);
    delta..layout.units
}

fn invalidations(acts: &Acts) -> Vec<Act> {
    (acts.steps())
        .filter(|act| act.op == Op::Invalidate)
        .collect()
}

pub(super) struct Killed {
    pub(super) tenured: Tenured,
    pub(super) filled: Result<(), String>,
    page: Vec<u8>,
}

pub(super) fn killed<'a, W: Inside<'a, Sim<'a>>>(
    setup: &Setup,
    rig: &mut Sim<'a>,
    doubled: &mut W,
    shrinks: bool,
) -> Killed {
    let acts = acts();
    let pattern = super::commands::counted(&acts);
    let held = Held::default();
    held.hook(rig, delta_region(&acts));
    let invalidated = invalidations(&acts);
    let gone = |act: &Act| acts.fate(act.key) == Fate::Invalidated;
    let first = invalidated
        .iter()
        .position(gone)
        .expect("a key the pattern invalidates for good");
    let next = invalidated
        .get(first + 1)
        .expect("two invalidations share the one page");
    let (removing, second) = (asked(&acts, invalidated[first]), asked(&acts, *next));
    let last = asked(&acts, acts.steps().last().unwrap());
    let stop = Arc::new(AtomicBool::new(false));
    let acked = Rc::new(Cell::new(false));
    let (raised, removals, killing, filling) = (
        Arc::clone(&stop),
        Rc::clone(&held.removals),
        Rc::clone(&held.killed),
        Rc::clone(&acked),
    );
    let link: Link = Box::new(move |(request, ended), _| {
        let Some(request) = request else {
            return;
        };
        if request.op == Op::Fill && ended == Some(Outcome::Acked) {
            filling.set(true);
        }
        if request == removing {
            removals.set(true);
        }
        if shrinks && request == second {
            crate::storage::page_coverage::SHRINKS.with(|plant| plant.set(ended.is_none()));
        }
        if request == last && ended.is_none() {
            killing.set(true);
            raised.store(true, Ordering::Release);
        }
    });
    PLANT.with(|planted| {
        *planted.borrow_mut() = Plant {
            link: Some(link),
            wait_us: Some(UNBOUNDED_US),
            ..Plant::default()
        }
    });
    super::super::cell::commands::taken(&setup.state, 1, FIRST_BOOT, true).unwrap();
    let dir = setup.state.clone();
    let ended = AtomicBool::new(false);
    let (turns, named) = (PacedTicks::default(), Cell::new(false));
    let intake = || {
        if acked.get() && !named.get() {
            let checkpoint = shard_record(setup).checkpoint;
            named.set(checkpoint.is_some_and(|checkpoint| checkpoint.units > 1));
            if !named.get() && turns.spent() >= SPAN {
                stop.store(true, Ordering::Release);
            }
        }
        named.get() || !acked.get()
    };
    let (tenured, filled) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _stop = Raised(&stop);
            let mut remote = awaiting(&dir, &ended)?;
            let session = opening(&dir, 1).session.ok_or("no session")?;
            fill(&mut remote, &dir, (&header(), session), &acts)
        });
        let run = Run {
            pattern,
            stop: Some(&stop),
            stops_at_open: false,
            patience_us: 200_000,
            serving_clock: &Paced::open,
            ticks_ns: &|| turns.read(),
            intake: &intake,
            ..Run::of(1)
        };
        let tenured = {
            let _ended = Raised(&ended);
            tenured_by(rig, doubled, setup, run)
        };
        (tenured, client.join().unwrap())
    });
    unhooked();
    crate::storage::page_coverage::SHRINKS.with(|plant| plant.set(false));
    assert!(
        named.get() || !acked.get(),
        "behind an acknowledged fill the shard record named no checkpoint of two units within {SPAN:?} of the \
         tenure's turns: {tenured:?}"
    );
    assert!(
        held.killed.get(),
        "the kill's request did not reach the owner in flight: the tenure ended {tenured:?} and the client's \
         fill {filled:?}"
    );
    let shard = shard_record(setup);
    let (mut client, _) = crate::soak::gated_client(&setup.lock).unwrap();
    let key = crate::storage::store::Key::Page(shard.shard, 0);
    let page = client
        .read::<crate::failover::records::CoveragePage>(key)
        .unwrap();
    Killed {
        tenured,
        filled,
        page: page.value().entries.clone(),
    }
}

pub(super) fn served<T: Send>(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    judge: impl FnOnce(&mut dyn Call, &Opening) -> T + Send,
) -> (Tenured, T) {
    let pattern = super::commands::counted(&acts());
    let requested = AtomicBool::new(false);
    let dir = setup.state.clone();
    std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _requested = Raised(&requested);
            remote(&dir).map(|mut remote| judge(&mut remote, &opening(&dir, 2)))
        });
        let run = Run {
            pattern,
            requested: Some(&requested),
            stops_at_open: false,
            launch: Some(LAUNCH.to_owned()),
            ..Run::of(2)
        };
        let tenured = tenured_by(rig, doubled, setup, run);
        let judged = client.join().unwrap();
        let judged = judged.unwrap_or_else(|why| panic!("{why}: {tenured:?}"));
        (tenured, judged)
    })
}

pub(super) type Judged = Result<(serde_json::Value, u64), String>;

pub(super) fn judge(
    dir: &std::path::Path,
    call: &mut dyn Call,
    open: &Opening,
    event: (Event, Arm),
) -> Judged {
    judge_behind(dir, Some(call), open, (false, event))
}

/// The cell's judgment of the refused open `open`, behind which no owner answers.
pub(super) fn judge_refused(dir: &std::path::Path, open: &Opening, event: (Event, Arm)) -> Judged {
    judge_behind(dir, None, open, (false, event))
}

pub(super) fn judge_behind(
    dir: &std::path::Path,
    call: Option<&mut dyn Call>,
    open: &Opening,
    (clean, (event, arm)): (bool, (Event, Arm)),
) -> Judged {
    let acts = acts();
    let copy = crate::scratch::own_dir(dir.parent().unwrap(), "judged", 0o700);
    let ledger = super::super::cell::ledger::LEDGER;
    // A cycle whose hold stood in its first start has no fill and no ledger: the cell's check then
    // creates an empty one, and so does the copy. Only an absent entry reads so: an entry of another
    // kind than a regular file, a link among them, is no ledger the cell's check would take.
    match std::fs::symlink_metadata(dir.join(ledger)) {
        Ok(entry) if entry.is_file() => {
            std::fs::copy(dir.join(ledger), copy.join(ledger)).unwrap();
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            drop(Book::create(&copy, &header()).unwrap());
        }
        other => panic!("the ledger's entry is no regular file: {other:?}"),
    }
    let (ledger, mut book) = Book::open(&copy, &header()).unwrap().unwrap();
    let scene = Scene {
        pattern: &acts,
        open,
        clean,
        event,
        peer: None,
        start_us: None,
    };
    judged_under(&scene, None, (ledger, &mut book), call, &mut clock_us, arm)
        .map(|(result, missed, _)| (result, missed))
}

pub(super) fn ledger(dir: &std::path::Path) -> Ledger {
    Book::open(dir, &header()).unwrap().unwrap().0
}

pub(super) fn rebooted<'a>(
    killed: &Sim<'_>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
) -> Sim<'a> {
    let (mut rig, _) = rig(arena);
    rig.media = Rc::clone(&killed.media);
    rig
}

fn planted_cold(open: &Opening) -> Opening {
    Opening {
        open: Opened::Cold,
        reason_code: OPENED_COLD.to_owned(),
        ..open.clone()
    }
}

fn raised(open: &Opening) -> Opening {
    let generation = open.generation.unwrap() + 1;
    Opening {
        open: Opened::Cold,
        reason_code: OPENED_COLD.to_owned(),
        generation: Some(generation),
        session: Some((generation << 32) | (open.session.unwrap() & u64::from(u32::MAX))),
        composition: Composition::Cache { named: Some(false) },
        ..open.clone()
    }
}

struct Resessioned<'c>(&'c mut dyn Call, Option<u64>);

impl Call for Resessioned<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.0.call(request)?;
        Ok(Reply {
            session: self.1.unwrap_or(reply.session),
            ..reply
        })
    }
}

fn reason(result: &serde_json::Value) -> &str {
    result["reason_code"].as_str().unwrap()
}

#[test]
fn a_killed_owner_s_next_start_in_a_second_boot_opens_warm_and_the_checker_passes() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let first = killed(&setup, &mut rig, &mut doubled, false);
    assert_eq!(
        (first.tenured.open, first.tenured.code.as_str()),
        (Opened::Cold, OPENED_FRESH),
        "{:?}",
        first.tenured
    );
    assert!(
        matches!(first.tenured.stopped, Stopped::Unproven(_)),
        "a killed tenure proves no stop: {:?}",
        first.tenured
    );
    assert!(
        first.filled.is_err(),
        "the act in flight at the kill has no reply"
    );
    let dir = setup.state.clone();
    let written = ledger(&dir);
    assert_eq!(written.lines.len() + 1, acts().steps().count());
    let in_flight = acts().steps().last().unwrap();
    assert_eq!(in_flight.op, Op::Invalidate, "the seed's last act");
    assert_eq!(unjudged(&acts(), &written), Some(in_flight.key));
    let refused = super::super::cell::measure::marked(&dir, FIRST_BOOT).unwrap_err();
    assert!(
        refused.contains("reboot the host"),
        "neither the owner's death nor a later controller reset proves that its DMA stopped: {refused}"
    );
    super::super::cell::measure::marked(&dir, SECOND_BOOT).unwrap();
    super::super::cell::commands::taken(&dir, 2, SECOND_BOOT, true).unwrap();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, results) = served(&setup, &mut rig, &mut doubled, |call, open| {
        [
            (open.clone(), (Event::Plain, Arm::Event)),
            (planted_cold(open), (Event::Plain, Arm::Event)),
            (open.clone(), (Event::Cut, Arm::Event)),
            (raised(open), (Event::Cut, Arm::Event)),
            (raised(open), (Event::Cut, Arm::Control)),
        ]
        .map(|(open, event)| {
            let mut planted = Resessioned(&mut *call, open.session);
            (open.clone(), judge(&dir, &mut planted, &open, event))
        })
    });
    let results = results.map(|(open, judged)| (open, judged.unwrap().0));
    let recorded = super::owner_tests::record(&setup, "cell-open.2");
    assert_eq!(recorded["launch"], LAUNCH, "{recorded}");
    assert_eq!(
        (second.open, second.code.as_str(), &second.stopped),
        (Opened::Warm, OPENED_WARM, &Stopped::Clean),
        "{second:?}"
    );
    let [
        (open, plain),
        (_, planted),
        (_, cut),
        (_, planted_cut),
        (_, control),
    ] = results;
    assert_eq!(open.composition, Composition::Cache { named: Some(true) });
    assert!(plain["ok"].as_bool().unwrap(), "{plain}");
    assert_eq!(reason(&plain), OPENED_WARM, "{plain}");
    assert_eq!(
        reason(&planted),
        "check:3",
        "a cold open behind a named checkpoint"
    );
    assert!(
        cut["ok"].as_bool().unwrap(),
        "the generation stays the ledger's: {cut}"
    );
    let generation = written.lines.iter().map(|line| line.session >> 32).max();
    assert_eq!(open.generation, generation);
    assert_eq!(reason(&planted_cut), "check:7", "{planted_cut}");
    assert!(
        control["ok"].as_bool().unwrap(),
        "the control arm: {control}"
    );
}

#[test]
fn the_serving_turn_answers_the_socket_only_once_its_intake_opens() {
    const CLOSED_TURNS: u32 = 64;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let acts = acts();
    let first = asked(&acts, acts.steps().next().unwrap());
    let requested = AtomicBool::new(false);
    let (turns, open) = (std::sync::atomic::AtomicU32::new(0), AtomicBool::new(false));
    let intake = || {
        let opens = turns.fetch_add(1, Ordering::AcqRel) >= CLOSED_TURNS;
        if opens {
            open.store(true, Ordering::Release);
        }
        opens
    };
    let dir = setup.state.clone();
    let (tenured, answered) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _requested = Raised(&requested);
            let mut remote = remote(&dir)?;
            let reply = remote.call(first)?;
            Ok::<_, String>((open.load(Ordering::Acquire), reply.replied))
        });
        let run = Run {
            pattern: super::commands::counted(&acts),
            requested: Some(&requested),
            stops_at_open: false,
            intake: &intake,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, run);
        (tenured, client.join().unwrap())
    });
    let (open_at_the_reply, replied) = answered.unwrap_or_else(|why| panic!("{why}: {tenured:?}"));
    assert!(
        open_at_the_reply,
        "the first reply came while the intake was closed: {tenured:?}"
    );
    assert_eq!(replied, Replied::Acked, "{tenured:?}");
    assert!(turns.load(Ordering::Acquire) > CLOSED_TURNS);
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
}

#[test]
fn a_coverage_write_that_drops_the_first_of_two_invalidations_on_one_page_reads_check_2() {
    let mut pages = Vec::new();
    for shrinks in [false, true] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let first = killed(&setup, &mut rig, &mut doubled, shrinks);
        assert!(matches!(first.tenured.stopped, Stopped::Unproven(_)));
        pages.push(first.page);
        let dir = setup.state.clone();
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let (second, result) = served(&setup, &mut rig, &mut doubled, |call, open| {
            judge(&dir, call, open, (Event::Plain, Arm::Event))
        });
        let result = result.unwrap().0;
        assert_eq!(second.open, Opened::Warm, "{second:?}");
        match shrinks {
            false => assert!(result["ok"].as_bool().unwrap(), "{result}"),
            true => {
                assert!(
                    pages[1].len() < pages[0].len(),
                    "the plant dropped an entry"
                );
                assert_eq!(reason(&result), "check:2", "{result}");
            }
        }
    }
}

#[test]
fn the_cache_s_three_open_codes_are_what_its_open_reason_prints() {
    use crate::storage::OpenReason;
    let printed = [
        OpenReason::OpenedWarm,
        OpenReason::OpenedCold,
        OpenReason::OpenedFresh,
    ]
    .map(|reason| reason.to_string());
    assert_eq!(printed, [OPENED_WARM, OPENED_COLD, OPENED_FRESH]);
}

fn gated_line(open: &str, code: &str, (owner_file, fallback): (bool, Option<&str>)) -> String {
    let session = (1_u64 << 32) | 2;
    let accepted = open != "refused";
    let value = serde_json::json!({
        "open": open,
        "reason_code": code,
        "format_version": crate::storage::recovery::BLOCK_VERSION,
        "generation": accepted.then_some(1),
        "session": accepted.then_some(session),
        "owner_file": owner_file,
        "fallback": fallback,
        "authority": "gated",
        "coverage": "store",
        "form": 1,
        "run": RUN,
        "cycle": CYCLE,
        "ordinal": 2,
    });
    format!("{value}\n")
}

#[test]
fn the_parse_admits_the_gated_words_with_the_cache_s_codes_alone() {
    let plain = (false, None);
    let admitted = [
        ("warm", OPENED_WARM, Opened::Warm),
        ("cold", OPENED_COLD, Opened::Cold),
        ("cold", OPENED_FRESH, Opened::Cold),
        ("refused", "Exit::Stopped", Opened::Refused),
        ("refused", "StoreError::Absent", Opened::Refused),
    ];
    for (open, code, read) in admitted {
        let parsed = Opening::parse(&gated_line(open, code, plain));
        let parsed = parsed.unwrap_or_else(|| panic!("{open} {code}"));
        assert_eq!((parsed.open, parsed.reason_code.as_str()), (read, code));
        assert_eq!(parsed.composition, Composition::Cache { named: None });
        assert_eq!(parsed.composition.words(), ("gated", "store"));
    }
    let refused = [
        ("warm", OPENED_COLD, plain),
        ("warm", "Open", plain),
        ("cold", OPENED_WARM, plain),
        ("cold", "Open", plain),
        ("refused", OPENED_WARM, plain),
        ("refused", OPENED_FRESH, plain),
        ("refused", "", plain),
        ("warm", OPENED_FRESH, plain),
        ("refused", OPENED_COLD, plain),
        ("warm", OPENED_WARM, (true, None)),
        ("cold", OPENED_COLD, (true, Some("harness"))),
        ("cold", OPENED_COLD, (false, Some("harness"))),
    ];
    for (open, code, noted) in refused {
        let line = gated_line(open, code, noted);
        assert_eq!(Opening::parse(&line), None, "{line}");
    }
    let mixed = gated_line("warm", OPENED_WARM, plain).replace("\"store\"", "\"harness\"");
    assert_eq!(Opening::parse(&mixed), None, "{mixed}");
}

/// Behind the cache's fall back the gated owner writes a refused open whose `fallback` is a word. The parse admits,
/// beside a refused open under the gated words, each word the owner's source writes there and no other text, and
/// admits none beside a warm or cold gated open or under the fixture's words.
#[test]
fn the_parse_admits_a_refused_gated_open_that_carries_the_fall_back_s_word() {
    use super::super::cell::rules::CACHE_FALLBACKS;
    let source = include_str!("owner.rs");
    let written = &source[source.find("let fallback = match &fallen {").unwrap()..];
    let written = &written[..written.find("};").unwrap()];
    let mut words: Vec<&str> = (written.split("Some(\"").skip(1))
        .map(|rest| &rest[..rest.find('"').unwrap()])
        .collect();
    words.sort_unstable();
    let mut admitted = CACHE_FALLBACKS.to_vec();
    admitted.sort_unstable();
    assert_eq!(words, admitted, "the words the gated owner writes");
    let code = "Exit::Stopped";
    let plain = Opening::parse(&gated_line("refused", code, (false, None))).unwrap();
    let worded = |line: &str| line.replace("\"gated\"", "\"fixture\"");
    let fixture = |line: &str| worded(line).replace("\"store\"", "\"harness\"");
    let unworded = fixture(&gated_line("refused", code, (false, None)));
    assert!(Opening::parse(&unworded).is_some(), "{unworded}");
    for word in CACHE_FALLBACKS {
        let noted = (false, Some(word));
        let line = gated_line("refused", code, noted);
        assert_eq!(Opening::parse(&line).as_ref(), Some(&plain), "{line}");
        let accepted = [
            ("warm", OPENED_WARM),
            ("cold", OPENED_COLD),
            ("cold", OPENED_FRESH),
        ];
        for (open, code) in accepted {
            let line = gated_line(open, code, noted);
            assert_eq!(Opening::parse(&line), None, "{line}");
        }
        let filed = gated_line("refused", code, (true, Some(word)));
        assert_eq!(Opening::parse(&filed), None, "{filed}");
        assert_eq!(Opening::parse(&fixture(&line)), None, "{word}: the fixture");
    }
    for word in ["", "harness", "kept", "Dropped", "dropped ", "held,dropped"] {
        let line = gated_line("refused", code, (false, Some(word)));
        assert_eq!(Opening::parse(&line), None, "{line}");
    }
    let null = gated_line("refused", code, (false, None));
    for other in ["1", "true", "[\"dropped\"]", "{\"word\":\"dropped\"}"] {
        let line = null.replace("\"fallback\":null", &format!("\"fallback\":{other}"));
        assert_ne!(line, null);
        assert_eq!(Opening::parse(&line), None, "{line}");
    }
}

type Changed = Box<dyn Fn(&Acts, &mut [Replied])>;

struct Answers(Vec<Replied>, u64);

impl Call for Answers {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        Ok(Reply {
            session: self.1,
            replied: self.0[request.key as usize].clone(),
        })
    }
}

fn hit(bytes: Vec<u8>) -> Replied {
    Replied::Hit {
        version: 0,
        bytes,
        at_us: None,
        judged_error: false,
    }
}

const SESSION: u64 = (3 << 32) + 2;

fn warm() -> Opening {
    let line = gated_line("warm", OPENED_WARM, (false, None));
    let line = line.replace(&format!("{}", (1_u64 << 32) | 2), &SESSION.to_string());
    let mut open = Opening::parse(&line.replace("\"generation\":1", "\"generation\":3")).unwrap();
    open.composition = Composition::Cache { named: Some(true) };
    open
}

type Answered = (serde_json::Value, u64);

fn answered_under(
    open: &Opening,
    recorded: usize,
    change: &dyn Fn(&Acts, &mut [Replied]),
) -> Answered {
    answered_behind(open, recorded, change, (false, (Event::Plain, Arm::Event))).unwrap()
}

fn answered_behind(
    open: &Opening,
    recorded: usize,
    change: &dyn Fn(&Acts, &mut [Replied]),
    judged: (bool, (Event, Arm)),
) -> Judged {
    let setup = owner_setup();
    let acts = acts();
    let mut book = Book::create(&setup.state, &header()).unwrap();
    let steps: Vec<Act> = acts.steps().collect();
    for act in &steps[..recorded] {
        book.append(act.op, act.key, act.version, SESSION).unwrap();
    }
    drop(book);
    let ledger = ledger(&setup.state);
    let mut replies: Vec<Replied> = (0..KEYS)
        .map(|key| match ledger.last(key) {
            Some(line) if line.op == Op::Fill => hit(acts.content(key, line.version)),
            _ => Replied::Miss,
        })
        .collect();
    change(&acts, &mut replies);
    let mut call = Answers(replies, open.session.unwrap_or(SESSION));
    judge_behind(&setup.state, Some(&mut call), open, judged)
}

fn reads(row: &str, (result, missed): &Answered, expected: (&str, u64)) {
    assert_eq!((reason(result), *missed), expected, "{row}: {result}");
}

#[test]
fn a_hit_s_bytes_take_the_issued_version_they_equal_and_bytes_of_none_read_check_1() {
    let steps: Vec<Act> = acts().steps().collect();
    let (last, before) = (steps[steps.len() - 1], steps[steps.len() - 2]);
    assert_eq!(
        (last.op, before.op),
        (Op::Invalidate, Op::Fill),
        "the seed's last two acts"
    );
    let twice = (0..KEYS)
        .find(|&key| acts().fate(key) == Fate::Twice)
        .unwrap();
    let gone = (0..KEYS)
        .find(|&key| key != last.key && acts().fate(key) == Fate::Invalidated)
        .unwrap();
    assert_ne!(twice, last.key);
    let fills = |key: u64| {
        steps
            .iter()
            .filter(|act| act.op == Op::Fill && act.key == key)
            .count()
    };
    assert_eq!(
        fills(last.key),
        1,
        "the key in flight has no fill below its last"
    );
    let junk = |key: u64| {
        move |acts: &Acts, replies: &mut [Replied]| {
            replies[key as usize] = hit(vec![0x5a; acts.length(key)]);
        }
    };
    let at = |key: u64, version: u64| {
        move |acts: &Acts, replies: &mut [Replied]| {
            replies[key as usize] = hit(acts.content(key, version));
        }
    };
    let missed =
        |key: u64| move |_: &Acts, replies: &mut [Replied]| replies[key as usize] = Replied::Miss;
    let warm = warm();
    let invalidation_in_flight: [(&str, Changed, (&str, u64)); 7] = [
        (
            "the answers of the ledger",
            Box::new(|_, _| {}),
            (OPENED_WARM, 0),
        ),
        (
            "a hit of the act in flight at its version",
            Box::new(at(last.key, last.version)),
            (OPENED_WARM, 0),
        ),
        (
            "a miss of the act in flight",
            Box::new(missed(last.key)),
            (OPENED_WARM, 1),
        ),
        (
            "bytes of no issued version for the key in flight",
            Box::new(junk(last.key)),
            ("check:1", 0),
        ),
        (
            "a key acknowledged invalidated answers its covered version",
            Box::new(at(gone, 1)),
            ("check:2", 0),
        ),
        (
            "bytes of no issued version",
            Box::new(junk(twice)),
            ("check:1", 0),
        ),
        (
            "bytes below the key's last fill",
            Box::new(at(twice, 1)),
            ("check:1", 0),
        ),
    ];
    for (row, change, expected) in invalidation_in_flight {
        reads(
            row,
            &answered_under(&warm, steps.len() - 1, &change),
            expected,
        );
    }
    let fill_in_flight: [(&str, Changed, (&str, u64)); 4] = [
        (
            "the answers of the ledger",
            Box::new(|_, _| {}),
            (OPENED_WARM, 0),
        ),
        (
            "a hit of the fill in flight at its version",
            Box::new(at(before.key, before.version)),
            (OPENED_WARM, 0),
        ),
        (
            "a miss of the fill in flight",
            Box::new(missed(before.key)),
            (OPENED_WARM, 0),
        ),
        (
            "the fill in flight's key answers its covered version",
            Box::new(at(before.key, 1)),
            ("check:2", 0),
        ),
    ];
    for (row, change, expected) in fill_in_flight {
        reads(
            row,
            &answered_under(&warm, steps.len() - 2, &change),
            expected,
        );
    }
    let fixture = Opening {
        reason_code: "Open".to_owned(),
        owner_file: true,
        composition: Composition::Fixture,
        ..warm
    };
    assert!(fixture.consistent());
    let unmatched = answered_under(&fixture, steps.len() - 1, &|_, _| {});
    reads(
        "the fixture's words match no bytes",
        &unmatched,
        ("check:1", 0),
    );
}

#[test]
fn check_under_the_control_arm_drops_rule_4_and_keeps_the_replace_s_waiver_of_the_warm_open() {
    let steps = acts().steps().count();
    let later = Opening {
        open: Opened::Cold,
        reason_code: OPENED_COLD.to_owned(),
        session: Some(SESSION + 2),
        composition: Composition::Cache { named: Some(false) },
        ..warm()
    };
    let behind_a_clean_stop = |event: (Event, Arm)| {
        let (result, _) = answered_behind(&later, steps, &|_, _| {}, (true, event)).unwrap();
        reason(&result).to_owned()
    };
    assert_eq!(
        behind_a_clean_stop((Event::Plain, Arm::Event)),
        "check:3",
        "a clean stop owes a warm open"
    );
    assert_eq!(
        behind_a_clean_stop((Event::Replace, Arm::Event)),
        "check:4",
        "the open's generation is the ledger's"
    );
    assert_eq!(
        behind_a_clean_stop((Event::Replace, Arm::Control)),
        OPENED_COLD,
        "the declared replace waives the warm open and the control arm drops rule 4"
    );
}

#[test]
fn missed_fills_counts_a_filled_key_s_miss_only_where_no_clean_stop_is_on_record() {
    let steps = acts().steps().count();
    let twice = (0..KEYS)
        .find(|&key| acts().fate(key) == Fate::Twice)
        .unwrap();
    let missed = move |_: &Acts, replies: &mut [Replied]| replies[twice as usize] = Replied::Miss;
    let warm = warm();
    let behind = |clean: bool| {
        answered_behind(&warm, steps, &missed, (clean, (Event::Plain, Arm::Event))).unwrap()
    };
    reads("no clean stop on record", &behind(false), (OPENED_WARM, 1));
    reads("a clean stop on record", &behind(true), ("check:3", 0));
}

#[test]
fn a_tenure_ends_clean_and_counts_as_served_only_behind_an_accepted_open_whose_record_stands() {
    use super::owner::Recorded;
    let rows = [
        (Opened::Warm, None, Recorded::Written, true),
        (Opened::Cold, None, Recorded::Written, true),
        (Opened::Refused, None, Recorded::Written, false),
        (Opened::Warm, Some("socket"), Recorded::Written, false),
        (Opened::Warm, None, Recorded::Unresolved, false),
        (Opened::Cold, None, Recorded::Unresolved, false),
    ];
    for (open, ended, record, clean) in rows {
        let tenured = Tenured {
            open,
            code: String::new(),
            reason: None,
            ended: ended.map(str::to_owned),
            stopped: Stopped::Clean,
            installed: 0,
            record,
            start_unsettled: false,
        };
        assert_eq!(super::commands::ended_clean(&tenured), clean, "{tenured:?}");
        let (confirmed, failed) = (
            Ok(Vec::new()),
            Err(vec!["the ready record: Other".to_owned()]),
        );
        let served = |stopped_clean, readied| {
            super::commands::tenure_served(&tenured, stopped_clean, readied)
        };
        assert_eq!(served(true, Some(&confirmed)), clean, "{tenured:?}");
        assert!(
            !served(false, Some(&confirmed)),
            "a stop that is not proven clean"
        );
        assert!(
            !served(true, Some(&failed)),
            "a ready record's writer that failed"
        );
        assert!(!served(true, None), "a tenure that started no ready writer");
    }
}

#[test]
fn a_tenure_whose_drain_latches_ahead_of_its_open_record_binds_no_socket_and_runs_no_ready_hook() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (requested, latching, published) = (
        AtomicBool::new(false),
        AtomicBool::new(false),
        AtomicBool::new(false),
    );
    let waited = |flag: &AtomicBool| {
        let begun = std::time::Instant::now();
        while !flag.load(Ordering::Acquire) && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let clock = || {
        if requested.load(Ordering::Acquire) && !latching.swap(true, Ordering::AcqRel) {
            waited(&published);
            std::thread::sleep(Duration::from_millis(50));
        }
        clock_us()
    };
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        let open = name == "cell-open.1";
        if open && !requested.swap(true, Ordering::AcqRel) {
            waited(&latching);
        }
        let written = put(dir, name, bytes, form);
        if open {
            published.store(true, Ordering::Release);
        }
        written
    };
    let hooked = Cell::new(0_u32);
    let opened = |_: &Setup| hooked.set(hooked.get() + 1);
    let run = Run {
        requested: Some(&requested),
        stops_at_open: false,
        opened: &opened,
        clock_us: &clock,
        publish: &publish,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut doubled, &setup, run);
    assert!(
        latching.load(Ordering::Acquire) && published.load(Ordering::Acquire),
        "the serving turn read the stop request while the open record's write ran: {tenured:?}"
    );
    assert_eq!(
        (tenured.open, tenured.code.as_str(), tenured.record),
        (Opened::Cold, OPENED_FRESH, super::owner::Recorded::Written),
        "{tenured:?}"
    );
    let socket = setup.state.join(super::super::cell::channel::SOCKET);
    assert!(
        std::fs::symlink_metadata(&socket).is_err(),
        "a draining tenure binds no socket"
    );
    assert_eq!(hooked.get(), 0, "no ready hook with no socket: {tenured:?}");
}

#[test]
fn the_gated_tenure_withdraws_the_ready_writer_between_the_serving_loop_s_return_and_its_parting() {
    let source = include_str!("commands.rs");
    let body = &source[source.find("\nfn tenure(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let at = |text: &str| {
        assert_eq!(body.matches(text).count(), 1, "{text}");
        body.find(text).unwrap()
    };
    let withdrawn = at("readying.withdraw();");
    assert!(at("takeover::tenured(") < withdrawn, "{body}");
    // A start that was given a timeout runs its tenure ahead of the withdrawal as well, through the helper that
    // builds the late adapter ahead of its own calls of `hold::tenured`.
    assert!(
        at("= under_timeout(&mut rig, direct, timeout, arming, gated);") < withdrawn,
        "{body}"
    );
    assert!(
        at("= under_timeout(&mut rig, direct, timeout, arming, gated);")
            < at("let stop_requested = requested.load(Ordering::Acquire);"),
        "{body}"
    );
    let helper = &source[source.find("\nfn under_timeout(").unwrap()..];
    let helper = &helper[..helper.find("\n}\n").unwrap()];
    let built = helper.find("late_completion::Start::over(direct, timeout.micros())");
    assert!(
        built.is_some() && built < helper.find("hold::tenured("),
        "{helper}"
    );
    assert_eq!(helper.matches("hold::tenured(rig, ").count(), 2, "{helper}");
    assert!(withdrawn < at("hand.until("), "{body}");
}

/// A tenure under a timeout builds its adapter over the device rig's own and asks its road for none. So a
/// timeout stands on the owner's road alone: on the returned owner's road, whose adapter stands over the device
/// rig's, it is refused in one sentence that names the timeout's variable and the road, and a start with no
/// timeout passes on both roads.
#[test]
fn a_timeout_is_refused_on_a_road_whose_adapter_is_not_the_device_rig_s_own() {
    use super::commands::{Owned, timed_on};
    use super::late_completion::{Counts, TIMEOUT, Timeout};
    use super::returned::{At, Probe, Return};
    let returned = Return::new(
        (RUN.to_owned(), CYCLE, 1),
        Probe {
            byte: 0,
            peer: None,
            patience_us: 0,
            clock: Rc::new(At::default),
        },
    );
    let owned = Owned::default();
    let timeouts = [
        Timeout::Plain(200_000),
        Timeout::Counted(Rc::new(Counts::against(200_000))),
    ];
    for timeout in &timeouts {
        assert_eq!(timed_on(&owned, Some(timeout)), Ok(()));
        let why = timed_on(&returned, Some(timeout)).expect_err("the returned owner's road");
        assert!(
            why.starts_with(&format!("{TIMEOUT}: ")) && why.contains("::returned::Return"),
            "{why}"
        );
        assert_eq!(why.lines().count(), 1, "{why}");
    }
    assert_eq!(timed_on(&owned, None), Ok(()));
    assert_eq!(timed_on(&returned, None), Ok(()));
}

#[test]
fn the_arm_word_event_or_unset_keeps_the_event_s_rule_control_keeps_the_event_and_another_word_is_refused()
 {
    let setup = owner_setup();
    let state = setup.state.to_str().unwrap().to_owned();
    let read = |arm: Option<&str>| {
        let var = |name: &str| {
            let value = match name {
                "KESTRIKE_CELL_RUN" => "made-run-1",
                "KESTRIKE_CELL_CYCLE" => "4",
                "KESTRIKE_CELL_DEVICE" => "/dev/nvme1n1",
                "KESTRIKE_CELL_BYTES" => "1073741824",
                "KESTRIKE_CELL_STATE" => state.as_str(),
                "KESTRIKE_CELL_LIMIT_S" => "160",
                "KESTRIKE_CELL_WC_MANIFEST" => "/etc/kestrike/wc.json",
                "KESTRIKE_CELL_WORKLOAD" => "/etc/kestrike/workload.json",
                "KESTRIKE_CELL_SEED" => "7",
                "KESTRIKE_CELL_EVENT" => "cut",
                "KESTRIKE_CELL_ARM" => arm?,
                _ => return None,
            };
            Some(std::ffi::OsString::from(value))
        };
        super::super::cell::exercise::Exercise::read(&var)
            .map(|exercise| (exercise.event, exercise.arm))
    };
    assert_eq!(read(None), Ok((Event::Cut, Arm::Event)));
    assert_eq!(read(Some("event")), Ok((Event::Cut, Arm::Event)));
    assert_eq!(read(Some("control")), Ok((Event::Cut, Arm::Control)));
    for word in ["", "Control", "events", "none"] {
        assert_eq!(
            read(Some(word)),
            Err(format!("KESTRIKE_CELL_ARM: {word}: event or control")),
            "{word:?}"
        );
    }
}

#[test]
fn a_gated_start_given_another_arm_word_exits_2_ahead_of_its_launch() {
    let mut cycle = custody::Cycle::new();
    cycle
        .vars
        .insert("KESTRIKE_CELL_ARM".to_owned(), "events".to_owned());
    let host = super::super::cell::binding::Host::system();
    let launched = Cell::new(0);
    let started = super::commands::start_under(
        &cycle.var(),
        (super::super::cell::commands::own_euid(), (0, &host)),
        |_| -> Lingering { panic!("a refused arm makes no units") },
        |_, _, _, _, _, _| {
            launched.set(launched.get() + 1);
            7
        },
    );
    assert_eq!((started, launched.get()), (2, 0));
}

#[test]
fn the_reader_takes_a_successor_s_peer_variables_under_either_arm_and_the_gated_cases_refuse_them()
{
    use super::super::cell::exercise::GATED_SUCCESSOR;
    let setup = owner_setup();
    let state = setup.state.to_str().unwrap().to_owned();
    let read = |arm: &str| {
        let var = |name: &str| {
            let value = match name {
                "KESTRIKE_CELL_RUN" => "made-run-1",
                "KESTRIKE_CELL_CYCLE" => "4",
                "KESTRIKE_CELL_DEVICE" => "/dev/nvme1n1",
                "KESTRIKE_CELL_BYTES" => "1073741824",
                "KESTRIKE_CELL_STATE" => state.as_str(),
                "KESTRIKE_CELL_LIMIT_S" => "160",
                "KESTRIKE_CELL_WC_MANIFEST" => "/etc/kestrike/wc.json",
                "KESTRIKE_CELL_WORKLOAD" => "/etc/kestrike/workload.json",
                "KESTRIKE_CELL_SEED" => "7",
                "KESTRIKE_CELL_EVENT" => "successor",
                "KESTRIKE_CELL_ARM" => arm,
                "KESTRIKE_CELL_PEER_OPEN" => "/etc/kestrike/peer-open",
                "KESTRIKE_CELL_PEER_LEDGER" => "/etc/kestrike/peer-ledger",
                _ => return None,
            };
            Some(std::ffi::OsString::from(value))
        };
        super::super::cell::exercise::Exercise::read(&var)
    };
    for (word, arm) in [("event", Arm::Event), ("control", Arm::Control)] {
        let exercise = read(word).unwrap();
        assert_eq!(
            (exercise.event, exercise.arm, exercise.peer.is_some()),
            (Event::Successor, arm, true),
            "{word}"
        );
        let no_crash = super::instants::Given::default();
        assert_eq!(
            super::commands::carried(&exercise, &"00".repeat(32), &no_crash, None),
            Err(GATED_SUCCESSOR.to_owned()),
            "{word}: the refusal stands ahead of the workload's read"
        );
        let fixture = exercise.supported_under(Composition::Fixture);
        assert_eq!(fixture, Ok(()), "{word}: the fixture owner's successor");
        let event_alone = super::super::cell::exercise::Exercise {
            peer: None,
            ..exercise.clone()
        };
        let peer_alone = super::super::cell::exercise::Exercise {
            event: Event::Plain,
            ..exercise.clone()
        };
        for (half, one) in [
            ("the event alone", event_alone),
            ("a peer alone", peer_alone),
        ] {
            for named in [None, Some(false), Some(true)] {
                assert_eq!(
                    one.supported_under(Composition::Cache { named }),
                    Err(GATED_SUCCESSOR.to_owned()),
                    "{word}: {half}, {named:?}"
                );
            }
            assert_eq!(
                super::commands::carried(&one, &"00".repeat(32), &no_crash, None),
                Err(GATED_SUCCESSOR.to_owned()),
                "{word}: {half}"
            );
            let fixture = one.supported_under(Composition::Fixture);
            assert_eq!(fixture, Ok(()), "{word}: {half}");
        }
        for event in [Event::Plain, Event::Replace, Event::Return, Event::Cut] {
            let admitted = super::super::cell::exercise::Exercise {
                event,
                peer: None,
                ..exercise.clone()
            };
            for named in [None, Some(false), Some(true)] {
                assert_eq!(
                    admitted.supported_under(Composition::Cache { named }),
                    Ok(()),
                    "{word}: {event:?}, {named:?}"
                );
            }
            let fixture = admitted.supported_under(Composition::Fixture);
            assert_eq!(fixture, Ok(()), "{word}: {event:?}");
        }
    }
}

#[test]
fn a_hit_whose_bytes_equal_two_issued_versions_is_refused_and_a_class_of_eight_bytes_tells_them_apart()
 {
    use super::super::cell::exercise::resolved;
    use super::super::cell::ops::Class;
    use super::super::cell::pattern::Pattern;
    let of = |seed, body| Pattern::new(seed, 1, vec![Class { metadata: 0, body }], &[1]).unwrap();
    let seed = (0..4096)
        .find(|&seed| of(seed, 1).content(0, 1) == of(seed, 1).content(0, 2))
        .expect("a seed whose two versions share their one byte");
    let short = of(seed, 1);
    let bytes = short.content(0, 2);
    assert_eq!(
        resolved(&short, &[1, 2], 0, &bytes),
        Err("the hit of key 0 holds the bytes of versions 1 and 2".to_owned())
    );
    assert_eq!(resolved(&short, &[2], 0, &bytes), Ok(2));
    let word = of(seed, 8);
    assert_ne!(word.content(0, 1), word.content(0, 2));
    assert_eq!(resolved(&word, &[1, 2], 0, &word.content(0, 2)), Ok(2));
    assert_eq!(resolved(&word, &[1, 2], 0, &[0x5a; 8]), Ok(0));
    let source = include_str!("../cell/exercise.rs");
    let body = &source[source.find("\npub(crate) fn judged_under(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let resolving = "(Some(issued), 0) => resolved(pattern, &issued[key as usize], key, &bytes)?,";
    assert_eq!(
        body.split_whitespace()
            .collect::<String>()
            .matches(&resolving.split_whitespace().collect::<String>())
            .count(),
        1
    );
}

fn readied(
    setup: &Setup,
    publish: super::commands::Publishing,
) -> (Result<Vec<String>, Vec<String>>, bool, Option<String>) {
    let base = based(&setup.state);
    let digest = "ab".repeat(32);
    let stop = Arc::new(AtomicBool::new(false));
    let held = std::fs::File::open(&setup.state);
    let started =
        super::commands::Readying::start(held, (&base, 2, &digest), publish, Arc::clone(&stop));
    let finished = started.finished();
    let name = super::super::cell::units::ready_name(2);
    let stands = state::read(&setup.state, &name).unwrap();
    (finished, stop.load(Ordering::Acquire), stands)
}

#[test]
fn a_ready_record_whose_confirmation_stands_behind_a_failed_sync_reads_confirmed_and_raises_no_stop()
 {
    use super::super::cell::binding::{RecordStep, SCRIPT, Script, Scripted};
    let setup = owner_setup();
    let base = based(&setup.state);
    let confirmed = super::super::cell::units::ready_record(&base, 2, &"ab".repeat(32));
    let line = confirmed.clone();
    let synced = Box::new(
        move |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            if bytes != line.as_bytes() {
                return put(dir, name, bytes, form);
            }
            SCRIPT.set(Some(Script {
                outcomes: vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))],
                reached: Vec::new(),
                observe: Box::new(|_| {}),
            }));
            let published = put(dir, name, bytes, form);
            let reached = SCRIPT
                .take()
                .expect("the script this publisher set")
                .reached;
            assert_eq!(
                reached.last(),
                Some(&(RecordStep::DirectorySync, Some(Scripted::Errno(libc::EIO)))),
                "premise: the confirmed line's directory sync fails"
            );
            published
        },
    );
    let (finished, stopped, stands) = readied(&setup, synced);
    let notes = finished.unwrap();
    assert!(
        notes.iter().any(|note| note.contains("confirmation")),
        "{notes:?}"
    );
    assert!(!stopped, "a confirmed line that stands raises no stop");
    assert_eq!(stands, Some(confirmed));

    let setup = owner_setup();
    let refused = Box::new(
        |_: &std::path::Path, _: &str, _: &[u8], _: Put| -> std::io::Result<()> {
            Err(std::io::ErrorKind::Other.into())
        },
    );
    let (finished, stopped, stands) = readied(&setup, refused);
    assert!(finished.is_err() && stopped, "{finished:?}");
    assert_eq!(stands, None);
}

#[test]
fn a_confirmed_line_read_behind_an_untyped_publish_error_confirms_nothing_and_stays() {
    use std::os::unix::fs::MetadataExt;
    let rows = ["another inode behind a full store", "the writer's own file"];
    let mut seen = Vec::new();
    for row in rows {
        let dir = unlocked();
        let base = based(&dir);
        let digest = "ab".repeat(32);
        let name = super::super::cell::units::ready_name(2);
        let confirmed = super::super::cell::units::ready_record(&base, 2, &digest);
        let inodes = Arc::new(std::sync::Mutex::new(None));
        let (line, planted) = (confirmed.clone(), Arc::clone(&inodes));
        let publish = Box::new(
            move |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
                if bytes != line.as_bytes() {
                    return put(dir, name, bytes, form);
                }
                let inode = |path: &std::path::Path| std::fs::metadata(path).map(|meta| meta.ino());
                let (at_name, beside) = (dir.join(name), dir.join("another-writer"));
                let pending = inode(&at_name)?;
                let refusal = match row {
                    "the writer's own file" => {
                        put(dir, name, bytes, form)?;
                        std::io::ErrorKind::Other
                    }
                    _ => {
                        std::fs::write(&beside, bytes)?;
                        std::fs::rename(&beside, &at_name)?;
                        std::io::ErrorKind::StorageFull
                    }
                };
                *planted.lock().unwrap() = Some((pending, inode(&at_name)?));
                Err(refusal.into())
            },
        );
        let stop = Arc::new(AtomicBool::new(false));
        let held = std::fs::File::open(&dir);
        let started =
            super::commands::Readying::start(held, (&base, 2, &digest), publish, Arc::clone(&stop));
        let begun = std::time::Instant::now();
        while !stop.load(Ordering::Acquire) && !started.confirmed() && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(5));
        }
        let shut = !started.confirmed();
        let finished = started.finished();
        let raised = stop.load(Ordering::Acquire);
        let (pending, planted) = inodes.lock().unwrap().expect("premise: the publisher ran");
        assert_ne!(pending, planted, "premise: {row}: a second inode");
        let stands = (
            state::read(&dir, &name).unwrap(),
            std::fs::metadata(dir.join(&name)).unwrap().ino(),
        );
        std::fs::remove_file(dir.join(&name)).unwrap();
        std::fs::remove_dir(&dir).unwrap();
        let stays = |notes: &Vec<String>| notes.iter().any(|note| note.ends_with("which stays"));
        let kept = finished.as_ref().is_err_and(stays);
        seen.push((
            row,
            shut,
            raised,
            kept,
            stands == (Some(confirmed), planted),
        ));
    }
    assert_eq!(
        seen,
        rows.map(|row| (row, true, true, true, true)),
        "(the row, the intake shut, stop raised, an `Err` whose note says the entry stays, the entry's line and inode)"
    );
}

#[test]
fn a_failed_ready_publication_removes_its_own_pending_line_and_leaves_another_entry() {
    let name = super::super::cell::units::ready_name(2);
    let foreign = "another writer's line\n";
    let setup = owner_setup();
    state::publish(
        &setup.lock.directory().anchored(),
        &name,
        foreign.as_bytes(),
    )
    .unwrap();
    let unwritten = Box::new(
        |_: &std::path::Path, _: &str, _: &[u8], _: Put| -> std::io::Result<()> {
            Err(std::io::ErrorKind::Interrupted.into())
        },
    );
    let (finished, stopped, stands) = readied(&setup, unwritten);
    assert!(finished.is_err() && stopped, "{finished:?}");
    assert_eq!(
        stands.as_deref(),
        Some(foreign),
        "a refusal ahead of the install"
    );

    let setup = owner_setup();
    let unsynced = Box::new(
        |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| -> std::io::Result<()> {
            put(dir, name, bytes, form)?;
            Err(std::io::ErrorKind::Other.into())
        },
    );
    let (finished, stopped, stands) = readied(&setup, unsynced);
    assert!(finished.is_err() && stopped, "{finished:?}");
    assert_eq!(stands, None, "the writer's own pending line is removed");
}

#[test]
fn the_ready_record_s_writes_run_off_the_thread_that_starts_them() {
    let setup = owner_setup();
    let base = based(&setup.state);
    let digest = "ab".repeat(32);
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    let blocking = Box::new(
        move |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            let _ = held.lock().unwrap().recv_timeout(Duration::from_secs(10));
            put(dir, name, bytes, form)
        },
    );
    let stop = Arc::new(AtomicBool::new(false));
    let begun = std::time::Instant::now();
    let started = super::commands::Readying::start(
        std::fs::File::open(&setup.state),
        (&base, 2, &digest),
        blocking,
        Arc::clone(&stop),
    );
    assert!(
        begun.elapsed() < Duration::from_secs(5),
        "the start waits for no write"
    );
    let name = super::super::cell::units::ready_name(2);
    assert_eq!(state::read(&setup.state, &name).unwrap(), None);
    assert!(
        !started.confirmed(),
        "the intake stays closed while the write is held"
    );
    drop(release);
    let begun = std::time::Instant::now();
    while !started.confirmed() && begun.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        started.confirmed(),
        "the intake opens behind the confirmed record"
    );
    assert_eq!(started.finished(), Ok(Vec::new()));
    assert!(!stop.load(Ordering::Acquire));
    let confirmed = super::super::cell::units::ready_record(&base, 2, &digest);
    assert_eq!(state::read(&setup.state, &name).unwrap(), Some(confirmed));
}

#[test]
fn the_ready_record_s_writer_writes_in_the_directory_it_is_handed_and_a_failed_open_raises_stop() {
    let setup = owner_setup();
    let other = owner_setup();
    let base = based(&other.state);
    let digest = "ab".repeat(32);
    let stop = Arc::new(AtomicBool::new(false));
    let held = std::fs::File::open(&setup.state);
    let publish = Box::new(put);
    let started =
        super::commands::Readying::start(held, (&base, 2, &digest), publish, Arc::clone(&stop));
    assert_eq!(started.finished(), Ok(Vec::new()));
    assert!(!stop.load(Ordering::Acquire));
    let name = super::super::cell::units::ready_name(2);
    let confirmed = super::super::cell::units::ready_record(&base, 2, &digest);
    assert_eq!(state::read(&setup.state, &name).unwrap(), Some(confirmed));
    assert_eq!(
        state::read(&other.state, &name).unwrap(),
        None,
        "the base's state path receives no record"
    );

    let stop = Arc::new(AtomicBool::new(false));
    let unopened = Err(std::io::ErrorKind::NotFound.into());
    let unwritten = Box::new(
        |_: &std::path::Path, _: &str, _: &[u8], _: Put| -> std::io::Result<()> {
            panic!("a writer with no directory writes nothing")
        },
    );
    let started = super::commands::Readying::start(
        unopened,
        (&base, 3, &digest),
        unwritten,
        Arc::clone(&stop),
    );
    assert!(stop.load(Ordering::Acquire), "a failed open raises stop");
    let notes = started.finished().unwrap_err();
    assert_eq!(notes, ["the ready record: NotFound"]);
}

/// When `bytes` matches `held_line`, the publisher signals `entered` before writing. The write proceeds when `release` sends `()`, its last sender drops, or the 60-second wait expires.
fn holding(
    held_line: String,
) -> (
    super::commands::Publishing,
    std::sync::mpsc::Receiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    let (release, held) = std::sync::mpsc::channel::<()>();
    let (enter, entered) = std::sync::mpsc::channel::<()>();
    let (held, enter) = (std::sync::Mutex::new(held), std::sync::Mutex::new(enter));
    let publish = Box::new(
        move |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            if bytes == held_line.as_bytes() {
                let _ = enter.lock().unwrap().send(());
                let _ = held.lock().unwrap().recv_timeout(Duration::from_secs(60));
            }
            put(dir, name, bytes, form)
        },
    );
    (publish, entered, release)
}

#[test]
fn a_held_ready_writer_does_not_hold_the_owners_failed_end_record() {
    let case = concat!(
        "storage::device::spdk::hardware_tests::gated::commands_tests::",
        "a_held_ready_writer_does_not_hold_the_owners_failed_end_record",
    );
    crate::exact_child::run(case, Duration::from_secs(120), || {
        let dir = unlocked();
        let base = based(&dir);
        let digest = "ab".repeat(32);
        let pending = super::super::cell::units::pending_ready_record(&base, 2, &digest);
        let (publish, entered, release) = holding(pending);
        let stop = Arc::new(AtomicBool::new(false));
        let held = std::fs::File::open(&dir);
        let writer = super::commands::Readying::start(held, (&base, 2, &digest), publish, stop);
        let entered = entered.recv_timeout(Duration::from_secs(10));
        writer.withdraw();
        let (observed, kept, left) = ended_beside(writer, &base, release);
        entered.expect("the premise: the writer enters its publication");
        let (reported, exit, status) = observed.expect("the owner's end record");
        assert!(
            reported.is_err(),
            "the held writer has no answer: {reported:?}"
        );
        assert_eq!((exit, status), (1, Ok(Some(1))));
        assert_eq!(
            (kept, left),
            (1, 0),
            "the list holds the running writer, and the released writer ends and is joined"
        );
    });
}

type Sampled = Result<Vec<String>, Vec<String>>;

type OwnersEnd = (Sampled, i32, Result<Option<i64>, String>);

fn ended_beside<R>(
    writer: super::commands::Readying,
    base: &super::super::cell::inputs::Base,
    release: R,
) -> (Option<OwnersEnd>, usize, usize) {
    use super::super::cell::commands::end_published;
    use super::super::cell::exercise::{Ended, end_status};
    use super::commands::WRITERS;
    let owned = base.clone();
    let (sent, result) = std::sync::mpsc::channel();
    let owner = std::thread::spawn(move || {
        let reported = writer.reported();
        let exit = end_published(&owned, 2, Ended::Failed);
        let status = end_status(&owned.state, 2, &owned);
        let _ = sent.send((reported, exit, status));
    });
    let observed = result.recv_timeout(Duration::from_secs(10)).ok();
    let kept = WRITERS.unfinished();
    drop(release);
    let joined = owner.join();
    let begun = std::time::Instant::now();
    while WRITERS.unfinished() != 0 && begun.elapsed() < SPAN {
        std::thread::sleep(Duration::from_millis(1));
    }
    let left = WRITERS.unfinished();
    WRITERS.join_finished(kept_threads::forget_payload);
    joined.expect("the owner's thread");
    (observed, kept, left)
}

struct Latch(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>);

impl Drop for Latch {
    fn drop(&mut self) {
        let _ = self.0.send(());
        let _ = self.1.recv_timeout(Duration::from_secs(60));
    }
}

#[test]
fn an_answered_ready_writer_in_teardown_does_not_hold_the_owners_end_record() {
    let case = concat!(
        "storage::device::spdk::hardware_tests::gated::commands_tests::",
        "an_answered_ready_writer_in_teardown_does_not_hold_the_owners_end_record",
    );
    crate::exact_child::run(case, Duration::from_secs(120), || {
        let dir = unlocked();
        let base = based(&dir);
        let digest = "ab".repeat(32);
        let (dropping, dropped) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel();
        let latch = Latch(dropping, released);
        let publish = Box::new(
            move |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
                let _ = &latch;
                put(dir, name, bytes, form)
            },
        );
        let stop = Arc::new(AtomicBool::new(false));
        let held = std::fs::File::open(&dir);
        let writer = super::commands::Readying::start(held, (&base, 2, &digest), publish, stop);
        let dropped = dropped.recv_timeout(Duration::from_secs(10));
        let confirmed = writer.confirmed();
        let (observed, kept, left) = ended_beside(writer, &base, release);
        dropped.expect("the premise: the writer drops its publisher");
        assert!(
            confirmed,
            "the premise: the writer answered ahead of its teardown"
        );
        let (reported, exit, status) = observed.expect("the owner's end record");
        assert_eq!(reported, Ok(Vec::new()), "the sampled answer");
        assert_eq!((exit, status), (1, Ok(Some(1))));
        assert_eq!(
            (kept, left),
            (1, 0),
            "the list holds the writer in teardown, and the released writer ends and is joined"
        );
    });
}

#[test]
fn finished_returns_once_the_writer_s_thread_has_ended() {
    struct Slow(Arc<AtomicBool>);
    impl Drop for Slow {
        fn drop(&mut self) {
            std::thread::sleep(Duration::from_millis(300));
            self.0.store(true, Ordering::Release);
        }
    }
    let setup = owner_setup();
    let base = based(&setup.state);
    let digest = "ab".repeat(32);
    let ended = Arc::new(AtomicBool::new(false));
    let slow = Slow(Arc::clone(&ended));
    let publish = Box::new(
        move |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            let _ = &slow;
            put(dir, name, bytes, form)
        },
    );
    let held = std::fs::File::open(&setup.state);
    let stop = Arc::new(AtomicBool::new(false));
    let started = super::commands::Readying::start(held, (&base, 2, &digest), publish, stop);
    assert_eq!(started.finished(), Ok(Vec::new()));
    assert!(
        ended.load(Ordering::Acquire),
        "the writer's captures dropped ahead of finished's return"
    );
}

struct Unlocked(std::path::PathBuf);

fn unlocked() -> Unlocked {
    let dir = Unlocked(crate::scratch::own_dir(&custody::states(), "ready", 0o700));
    crate::exact_child::report(&format!("ready {}", dir.display()));
    dir
}

impl std::ops::Deref for Unlocked {
    type Target = std::path::Path;

    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

impl AsRef<std::path::Path> for Unlocked {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Unlocked {
    fn drop(&mut self) {
        let begun = std::time::Instant::now();
        let left = loop {
            match std::fs::remove_dir_all(&self.0) {
                Ok(()) => break None,
                Err(gone) if gone.kind() == std::io::ErrorKind::NotFound => break None,
                Err(kept) if begun.elapsed() >= SPAN => break Some(kept),
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        assert!(
            left.is_none() || std::thread::panicking(),
            "{} stays: {left:?}",
            self.0.display()
        );
    }
}

fn made_by(lines: &[String], prefix: &str) -> std::path::PathBuf {
    let told = format!("{prefix} {}/{prefix}-", custody::states().display());
    let mut made = (lines.iter()).filter_map(|line| Some(&line[line.find(&told)?..]));
    let (Some(made), None) = (made.next(), made.next()) else {
        panic!("premise: the child names the one directory it made: {lines:?}");
    };
    made[prefix.len() + 1..].into()
}

#[test]
fn an_unlocked_directory_is_gone_behind_the_held_writer_s_case_and_behind_a_case_that_unwinds() {
    use crate::exact_child::{ExactChild, Outcome};
    const HELD: &str = concat!(
        "storage::device::spdk::hardware_tests::gated::commands_tests::",
        "a_held_ready_writer_does_not_hold_the_owners_failed_end_record",
    );
    let child = ExactChild::spawn(HELD, &[]).unwrap();
    let outcome = child.finish(std::time::Instant::now() + 2 * WATCHDOG);
    let Outcome::Completed { reports } = &outcome else {
        panic!("{outcome:?}");
    };
    let made = made_by(reports, "ready");
    let stands = made.try_exists().map_err(|failed| failed.kind());
    assert_eq!(
        stands,
        Ok(false),
        "the case removes its directory: {made:?}"
    );

    let made = RefCell::new(std::path::PathBuf::new());
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let dir = unlocked();
        std::fs::write(dir.join("cell-end.2"), "").unwrap();
        *made.borrow_mut() = dir.to_path_buf();
        std::panic::resume_unwind(Box::new(()));
    }));
    let made = made.into_inner();
    let stands = made.try_exists().map_err(|failed| failed.kind());
    assert!(unwound.is_err() && made.is_absolute(), "{made:?}");
    assert_eq!(stands, Ok(false), "{made:?}");
}

#[test]
fn finished_forgets_the_payload_of_a_writer_that_panics_behind_its_answer() {
    struct Bomb;
    impl Drop for Bomb {
        fn drop(&mut self) {
            panic!("the payload's destructor ran on the joining thread");
        }
    }
    struct Thrower;
    impl Drop for Thrower {
        fn drop(&mut self) {
            std::panic::resume_unwind(Box::new(Bomb));
        }
    }
    let setup = owner_setup();
    let base = based(&setup.state);
    let digest = "ab".repeat(32);
    let thrower = Thrower;
    let publish = Box::new(
        move |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            let _ = &thrower;
            put(dir, name, bytes, form)
        },
    );
    let held = std::fs::File::open(&setup.state);
    let stop = Arc::new(AtomicBool::new(false));
    let started = super::commands::Readying::start(held, (&base, 2, &digest), publish, stop);
    let note = "the ready record's writer panicked behind its answer".to_owned();
    assert_eq!(started.finished(), Ok(vec![note]));
}

/// A gated start requires `<state>/owner.sock` to fit within the 107-byte Unix socket pathname limit. The longest
/// home directory that keeps a cycle's socket path within the limit yields the state directory. A home one byte
/// longer yields an error that reports the home, the socket path length, the 107-byte limit, and the maximum
/// home length in bytes.
#[test]
fn a_home_that_puts_a_cycle_s_socket_past_its_address_gives_these_cases_a_refusal_that_names_the_bound()
 {
    use std::os::unix::net::SocketAddr;
    use std::path::{Path, PathBuf};
    let home = |bytes: usize| PathBuf::from(format!("/{}", "h".repeat(bytes - 1)));
    let socket = |states: &Path| {
        let root = crate::scratch::named("cycle", std::process::id(), u64::MAX);
        states.join(root).join("state/owner.sock")
    };
    let length = |path: &Path| path.as_os_str().len();
    let below = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
    let own = custody::states_below(&below).map(|states| length(&socket(&states)));
    let made = custody::Cycle::new();
    assert_eq!(
        own,
        Ok(length(&made.state.join("owner.sock"))),
        "premise: the length this case reads is the length of a cycle's socket path"
    );
    let tail = length(&socket(&custody::states_below(Path::new("/")).unwrap()));
    let longest = custody::ADDRESS_BYTES - tail;
    let fitting = custody::states_below(&home(longest)).unwrap();
    assert!(fitting.starts_with(home(longest)), "{fitting:?}");
    let at_bound = socket(&fitting);
    assert_eq!(length(&at_bound), custody::ADDRESS_BYTES);
    assert!(SocketAddr::from_pathname(&at_bound).is_ok());
    let long = home(longest + 1);
    let refused = custody::states_below(&long).unwrap_err();
    let words = format!(
        "the home directory {} gives the gated cases no state directory: a cycle's socket path below it takes \
         108 bytes, and a Unix socket address holds 107 at most; run the cases under a home directory of \
         {longest} bytes or fewer",
        long.display()
    );
    assert_eq!(refused, words);
    let far = custody::states_below(&home(longest + 11)).unwrap_err();
    let named = far.contains(" takes 118 bytes, ")
        && far.ends_with(&format!(" of {longest} bytes or fewer"));
    assert!(named, "{far}");
}

/// A relative home directory yields the relative-path error for a short path and for one longer than the
/// socket limit. The empty path is relative.
#[test]
fn a_relative_home_gives_these_cases_a_refusal_of_its_own_ahead_of_the_length_check() {
    use std::path::Path;
    let words = |home: &str| {
        format!(
            "the home directory {home:?} gives the gated cases no state directory: its path is relative, and a \
             gated start takes its state directory as an absolute path; run the cases under an absolute home \
             directory"
        )
    };
    let long = "h".repeat(2 * custody::ADDRESS_BYTES);
    for home in ["h", "", ".", "home/user", long.as_str()] {
        let refused = custody::states_below(Path::new(home)).unwrap_err();
        assert_eq!(refused, words(home));
    }
    let fitting = custody::states_below(Path::new("/h"));
    assert!(
        fitting.is_ok(),
        "premise: the absolute home of the same length fits: {fitting:?}"
    );
}

/// An absolute home directory that is not valid UTF-8 yields the UTF-8 error for a short path and for one
/// longer than the socket limit. A relative home that is not valid UTF-8 yields the relative-path error.
#[test]
fn a_home_outside_utf_8_gives_these_cases_a_refusal_of_its_own_ahead_of_the_length_check() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    let short = Path::new(OsStr::from_bytes(b"/h\xff"));
    let refused = custody::states_below(short).unwrap_err();
    let words = "the home directory \"/h\\xFF\" gives the gated cases no state directory: its path is not valid \
                 UTF-8, and the cases pass a gated start its state directory as text; run the cases under a home \
                 directory whose path is valid UTF-8";
    assert_eq!(refused, words);
    let mut bytes = vec![b'/'];
    bytes.extend([b'h'; 2 * custody::ADDRESS_BYTES]);
    bytes.push(0xff);
    let long = custody::states_below(Path::new(OsStr::from_bytes(&bytes))).unwrap_err();
    assert!(long.contains(": its path is not valid UTF-8, "), "{long}");
    let relative = custody::states_below(Path::new(OsStr::from_bytes(b"h\xff"))).unwrap_err();
    assert!(relative.contains(": its path is relative, "), "{relative}");
    let fitting = custody::states_below(Path::new("/h\u{ff}"));
    assert!(
        fitting.is_ok(),
        "premise: a home of UTF-8 text beside it fits: {fitting:?}"
    );
}

#[test]
fn finished_returns_the_writer_s_answer_for_a_publication_held_past_the_patience() {
    let dir = unlocked();
    let base = based(&dir);
    let digest = "ab".repeat(32);
    let confirmed = super::super::cell::units::ready_record(&base, 2, &digest);
    let (publish, entered, release) = holding(confirmed.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let held = std::fs::File::open(&dir);
    let started =
        super::commands::Readying::start(held, (&base, 2, &digest), publish, Arc::clone(&stop));
    entered.recv_timeout(Duration::from_secs(20)).unwrap();
    started.withdraw();
    let hold = PATIENCE + Duration::from_millis(500);
    let begun = std::time::Instant::now();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(hold);
        drop(release);
    });
    let finished = started.finished();
    assert!(begun.elapsed() >= hold, "finished waits for the writer");
    releaser.join().unwrap();
    assert_eq!(
        finished,
        Ok(Vec::new()),
        "a publication begun ahead of the withdrawal completes"
    );
    let name = super::super::cell::units::ready_name(2);
    assert_eq!(state::read(&dir, &name).unwrap(), Some(confirmed));
    assert!(!stop.load(Ordering::Acquire));
    std::fs::remove_file(dir.join(&name)).unwrap();
    std::fs::remove_dir(&dir).unwrap();

    let dir = unlocked();
    let base = based(&dir);
    let pending = super::super::cell::units::pending_ready_record(&base, 2, &digest);
    let (publish, entered, release) = holding(pending.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let held = std::fs::File::open(&dir);
    let started =
        super::commands::Readying::start(held, (&base, 2, &digest), publish, Arc::clone(&stop));
    entered.recv_timeout(Duration::from_secs(20)).unwrap();
    started.withdraw();
    drop(release);
    let notes = started
        .finished()
        .expect_err("a withdrawn writer confirms no record");
    assert!(stop.load(Ordering::Acquire), "{notes:?}");
    assert_eq!(
        state::read(&dir, &name).unwrap(),
        Some(pending),
        "{notes:?}"
    );
    std::fs::remove_file(dir.join(&name)).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

#[test]
fn a_writer_withdrawn_inside_its_pending_write_refuses_where_another_file_holds_the_confirmed_line()
{
    use std::os::unix::fs::MetadataExt;
    let dir = unlocked();
    let base = based(&dir);
    let digest = "ab".repeat(32);
    let name = super::super::cell::units::ready_name(2);
    let pending = super::super::cell::units::pending_ready_record(&base, 2, &digest);
    let confirmed = super::super::cell::units::ready_record(&base, 2, &digest);
    let (release, held) = std::sync::mpsc::channel::<()>();
    let (enter, entered) = std::sync::mpsc::channel::<()>();
    let (held, enter) = (std::sync::Mutex::new(held), std::sync::Mutex::new(enter));
    let inodes = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (own, other, seen) = (pending.clone(), confirmed.clone(), Arc::clone(&inodes));
    let publish = Box::new(
        move |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            put(dir, name, bytes, form)?;
            let inode =
                |dir: &std::path::Path| std::fs::metadata(dir.join(name)).map(|meta| meta.ino());
            seen.lock().unwrap().push((bytes.to_vec(), inode(dir)?));
            if bytes == own.as_bytes() {
                let _ = enter.lock().unwrap().send(());
                let _ = held.lock().unwrap().recv_timeout(Duration::from_secs(60));
                state::publish(dir, name, other.as_bytes())?;
                seen.lock()
                    .unwrap()
                    .push((other.as_bytes().to_vec(), inode(dir)?));
            }
            Ok(())
        },
    );
    let stop = Arc::new(AtomicBool::new(false));
    let held = std::fs::File::open(&dir);
    let started =
        super::commands::Readying::start(held, (&base, 2, &digest), publish, Arc::clone(&stop));
    entered.recv_timeout(Duration::from_secs(20)).unwrap();
    started.withdraw();
    drop(release);
    let notes = started
        .finished()
        .expect_err("another file's confirmed line confirms no record of a withdrawn writer");
    assert!(stop.load(Ordering::Acquire), "{notes:?}");
    assert_eq!(
        notes,
        ["the ready record's writer was withdrawn behind its pending publication"]
    );
    let inodes = inodes.lock().unwrap();
    let lines: Vec<&[u8]> = inodes.iter().map(|(line, _)| line.as_slice()).collect();
    assert_eq!(
        lines,
        [pending.as_bytes(), confirmed.as_bytes()],
        "the writer published its pending line alone, and the other file took the name"
    );
    assert_ne!(
        inodes[0].1, inodes[1].1,
        "a second inode holds the confirmed line"
    );
    assert_eq!(state::read(&dir, &name).unwrap(), Some(confirmed));
    std::fs::remove_file(dir.join(&name)).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

#[test]
fn a_writer_withdrawn_behind_its_admission_publishes_its_own_confirmed_record() {
    use std::os::unix::fs::MetadataExt;
    let dir = unlocked();
    let base = based(&dir);
    let digest = "ab".repeat(32);
    let name = super::super::cell::units::ready_name(2);
    let pending = super::super::cell::units::pending_ready_record(&base, 2, &digest);
    let confirmed = super::super::cell::units::ready_record(&base, 2, &digest);
    let (release, held) = std::sync::mpsc::channel::<()>();
    let (enter, entered) = std::sync::mpsc::channel::<()>();
    super::commands::ADMITTED.set(Some(Box::new(move || {
        let _ = enter.send(());
        let _ = held.recv_timeout(Duration::from_secs(60));
    })));
    let inodes = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&inodes);
    let publish = Box::new(
        move |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            put(dir, name, bytes, form)?;
            let inode = std::fs::metadata(dir.join(name))?.ino();
            seen.lock().unwrap().push((bytes.to_vec(), inode));
            Ok(())
        },
    );
    let stop = Arc::new(AtomicBool::new(false));
    let held = std::fs::File::open(&dir);
    let started =
        super::commands::Readying::start(held, (&base, 2, &digest), publish, Arc::clone(&stop));
    assert!(
        super::commands::ADMITTED.take().is_none(),
        "premise: the start took the seam"
    );
    entered.recv_timeout(Duration::from_secs(20)).unwrap();
    started.withdraw();
    state::publish(&dir, &name, confirmed.as_bytes()).unwrap();
    let planted = std::fs::metadata(dir.join(&name)).unwrap().ino();
    drop(release);
    assert_eq!(
        started.finished(),
        Ok(Vec::new()),
        "an admitted writer runs its confirmed publication to its end"
    );
    assert!(!stop.load(Ordering::Acquire));
    let inodes = inodes.lock().unwrap();
    let lines: Vec<&[u8]> = inodes.iter().map(|(line, _)| line.as_slice()).collect();
    assert_eq!(lines, [pending.as_bytes(), confirmed.as_bytes()]);
    let stands = std::fs::metadata(dir.join(&name)).unwrap().ino();
    assert_eq!(
        (stands == inodes[1].1, stands == planted),
        (true, false),
        "the record that stands is the one the writer published"
    );
    assert_eq!(state::read(&dir, &name).unwrap(), Some(confirmed));
    std::fs::remove_file(dir.join(&name)).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

#[test]
fn a_writer_withdrawn_ahead_of_its_first_publish_leaves_the_ready_name_untouched() {
    use std::os::unix::fs::MetadataExt;
    let dir = unlocked();
    let base = based(&dir);
    let digest = "ab".repeat(32);
    let name = super::super::cell::units::ready_name(2);
    let confirmed = super::super::cell::units::ready_record(&base, 2, &digest);
    state::publish(&dir, &name, confirmed.as_bytes()).unwrap();
    let standing = std::fs::metadata(dir.join(&name)).unwrap().ino();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let (enter, entered) = std::sync::mpsc::channel::<()>();
    super::commands::STARTING.set(Some(Box::new(move || {
        let _ = enter.send(());
        let _ = held.recv_timeout(Duration::from_secs(60));
    })));
    let published = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&published);
    let publish = Box::new(
        move |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            seen.store(true, Ordering::Release);
            put(dir, name, bytes, form)
        },
    );
    let stop = Arc::new(AtomicBool::new(false));
    let held = std::fs::File::open(&dir);
    let started =
        super::commands::Readying::start(held, (&base, 2, &digest), publish, Arc::clone(&stop));
    assert!(
        super::commands::STARTING.take().is_none(),
        "premise: the start took the seam"
    );
    entered.recv_timeout(Duration::from_secs(20)).unwrap();
    started.withdraw();
    drop(release);
    let notes = started
        .finished()
        .expect_err("a withdrawn writer confirms no record");
    assert!(stop.load(Ordering::Acquire), "{notes:?}");
    assert!(
        !published.load(Ordering::Acquire),
        "the writer published nothing"
    );
    assert_eq!(
        state::read(&dir, &name).unwrap(),
        Some(confirmed),
        "{notes:?}"
    );
    assert_eq!(
        std::fs::metadata(dir.join(&name)).unwrap().ino(),
        standing,
        "the entry at the ready name is the file that stood there"
    );
    assert_eq!(
        notes,
        ["the ready record's writer was withdrawn ahead of its pending publication"]
    );
    std::fs::remove_file(dir.join(&name)).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

pub(super) mod custody {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};

    use super::super::super::cell::binding::{
        Binder, Host, Manifest, OwnerLock, Recorded, Resolved, Unbound, admitted_volume,
    };
    use super::super::super::cell::channel::SOCKET;
    use super::super::super::cell::commands::Owner;
    use super::super::super::cell::exercise::{record_name, start_record};
    use super::super::super::cell::inputs::{Launch, Reader};
    use super::super::super::cell::measure::{Ahead, Left, Reads, Steps, Untenured};
    use super::super::super::cell::owner::{Cpus, Refused};
    use super::super::super::cell::state;
    use super::super::commands::Records;
    use crate::native::Environment;

    pub(in super::super) type Log = std::rc::Rc<RefCell<Vec<(String, bool, bool)>>>;

    pub(in super::super) const WORKLOAD: &[u8] = include_bytes!("../cell/fixtures/workload.json");

    pub(super) struct Watched {
        pub(super) binder: Binder,
        pub(super) log: Log,
        pub(super) admitting: Box<dyn Fn() -> Result<(), Refused>>,
    }

    impl Watched {
        fn noted(&self, step: &str) {
            let dir = self.binder.state_dir();
            let took = (std::fs::read_dir(dir).unwrap()).any(|entry| {
                entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("cell-took.")
            });
            let marked = dir.join("cell-unstopped").exists();
            self.log.borrow_mut().push((step.to_owned(), took, marked));
        }
    }

    impl Reads for Watched {
        fn host(&self) -> &Host {
            Reads::host(&self.binder)
        }

        fn held(
            &self,
            lock: &OwnerLock,
            pair: (&str, &str),
        ) -> Result<Option<(Recorded, bool)>, String> {
            Reads::held(&self.binder, lock, pair)
        }

        fn resolved(&self, serial: &str) -> Result<Resolved, String> {
            Reads::resolved(&self.binder, serial)
        }
    }

    impl Steps for Watched {
        fn attached(&self, kind: &str) -> Result<(), String> {
            Steps::attached(&self.binder, kind)
        }

        fn state_dir(&self) -> &Path {
            Steps::state_dir(&self.binder)
        }

        fn bind(&self, _: &str, _: &Manifest, _: bool) -> Result<Option<Recorded>, Unbound> {
            unreachable!("the owner binds nothing")
        }

        fn bound(
            &self,
            state: &Path,
            _: &Recorded,
            _: &str,
            _: Option<Cpus>,
        ) -> Result<(OwnerLock, Environment), Untenured> {
            self.noted("bound");
            Ok((OwnerLock::acquire(state).unwrap(), Environment::detached()))
        }

        fn release(&self, _: &str, _: Option<&Recorded>, _: Left<'_>) -> Result<Recorded, String> {
            unreachable!("the owner releases under its lock")
        }
    }

    impl Owner for Watched {
        fn admitted(
            &self,
            lock: &OwnerLock,
            pair: (&str, &str),
            serial: &str,
            whole: Option<&Recorded>,
        ) -> Result<Recorded, Refused> {
            self.noted("admitted");
            (self.admitting)()?;
            admitted_volume(lock, pair, serial, whole)
        }

        fn case(&self) -> &'static str {
            "watched"
        }

        fn passed(&self) -> Vec<(String, String)> {
            Vec::new()
        }

        fn read_names(&self) -> Vec<String> {
            Vec::new()
        }

        fn recorded_serial(&self) -> Result<Option<String>, String> {
            Ok(None)
        }

        fn release_within(
            &self,
            lock: OwnerLock,
            _: &str,
            _: Option<&Recorded>,
            _: Left<'_>,
            _: Ahead<'_>,
        ) -> Result<Recorded, String> {
            self.noted("release");
            drop(lock);
            Err("the watched binder answers its release with no node to read".to_owned())
        }

        fn waits_behind_its_bind(&self) -> bool {
            false
        }
    }

    pub(in super::super) struct Cycle {
        pub(super) root: PathBuf,
        pub(in super::super) state: PathBuf,
        pub(in super::super) host: Host,
        pub(in super::super) vars: HashMap<String, String>,
    }

    /// The maximum length in bytes of a Unix socket pathname: `sun_path` holds 108 bytes, the last a NUL.
    pub(super) const ADDRESS_BYTES: usize = 107;

    /// `states_below` returns the directory below `home` that holds each `Cycle`'s root.
    ///
    /// # Errors
    ///
    /// `states_below` names `home` in the error if `home` is relative, or if `home` is absolute but is not valid
    /// UTF-8. For any other `home`, when `<root>/state/owner.sock` exceeds [`ADDRESS_BYTES`] for the longest
    /// `Cycle` root name, the error reports `home`, the socket path length, the 107-byte limit, and the maximum
    /// `home` length in bytes.
    pub(super) fn states_below(home: &Path) -> Result<PathBuf, String> {
        if !home.is_absolute() {
            return Err(format!(
                "the home directory {home:?} gives the gated cases no state directory: its path is relative, and \
                 a gated start takes its state directory as an absolute path; run the cases under an absolute \
                 home directory"
            ));
        }
        if home.to_str().is_none() {
            return Err(format!(
                "the home directory {home:?} gives the gated cases no state directory: its path is not valid \
                 UTF-8, and the cases pass a gated start its state directory as text; run the cases under a \
                 home directory whose path is valid UTF-8"
            ));
        }
        let states = home.join(".tmp/kestrike-gated-commands-tests");
        let root = crate::scratch::named("cycle", std::process::id(), u64::MAX);
        let socket = states.join(root).join("state").join(SOCKET);
        if std::os::unix::net::SocketAddr::from_pathname(&socket).is_ok() {
            return Ok(states);
        }
        let taken = socket.as_os_str().len();
        let longest = (home.as_os_str().len().saturating_add(ADDRESS_BYTES)).saturating_sub(taken);
        Err(format!(
            "the home directory {} gives the gated cases no state directory: a cycle's socket path below it \
             takes {taken} bytes, and a Unix socket address holds {ADDRESS_BYTES} at most; run the cases under a \
             home directory of {longest} bytes or fewer",
            home.display()
        ))
    }

    /// `states` returns the state directory that holds each `Cycle`'s root and creates it when missing.
    ///
    /// # Panics
    ///
    /// If [`states_below`] rejects the process's home directory, `states` panics with that error before
    /// creating any directory.
    pub(super) fn states() -> PathBuf {
        let owner = std::fs::metadata("/proc/self").unwrap().uid();
        let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
        let states = states_below(&home).unwrap_or_else(|refusal| panic!("{refusal}"));
        crate::bind::prepare_state_dir(&states, owner).unwrap();
        states
    }

    /// `root` creates a directory for one `Cycle` under the state directory of these cases.
    pub(super) fn root() -> PathBuf {
        crate::scratch::own_dir(&states(), "cycle", 0o700)
    }

    impl Cycle {
        pub(in super::super) fn new() -> Self {
            Self::rooted(root())
        }

        /// `rooted` expects an empty directory. The returned `Cycle` removes `root` on drop.
        pub(super) fn rooted(root: PathBuf) -> Self {
            /// The digest of the running executable, which no case changes. Its read takes about a second, and a case can
            /// build a cycle for each of some fifty rows.
            static IMAGE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
            let image = IMAGE.get_or_init(|| super::super::super::cell::tools::built().unwrap());
            let state = root.join("state");
            std::fs::create_dir(&state).unwrap();
            std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
            let mappings = crate::bind::mappings_tests::sample(None);
            mappings.write(&state.join("mappings")).unwrap();
            let host = Host::rooted(&root.join("host"), &mappings.instance, &mappings.boot);
            std::fs::write(root.join("workload.json"), WORKLOAD).unwrap();
            let meta = std::fs::metadata(&state).unwrap();
            let launch = Launch {
                id: "0123456789abcdef0123456789abcdef".to_owned(),
                state: (meta.dev(), meta.ino()),
            };
            let given = [
                ("RUN", "made-run-1".to_owned()),
                ("CYCLE", "4".to_owned()),
                ("DEVICE", "/dev/nvme1n1".to_owned()),
                ("BYTES", "1073741824".to_owned()),
                ("STATE", state.to_str().unwrap().to_owned()),
                ("LIMIT_S", "160".to_owned()),
                ("WC_MANIFEST", root.join("wc").to_str().unwrap().to_owned()),
                (
                    "WORKLOAD",
                    root.join("workload.json").to_str().unwrap().to_owned(),
                ),
                ("SEED", "7".to_owned()),
                ("KEYS", "8".to_owned()),
                (
                    "WORKLOAD_SHA256",
                    super::super::super::cell::tools::sha256_of(WORKLOAD),
                ),
                ("IMAGE_SHA256", image.clone()),
            ];
            let mut vars: HashMap<String, String> = (given.into_iter())
                .map(|(name, value)| (Reader::name(name), value))
                .collect();
            vars.extend(launch.passed());
            Self {
                root,
                state,
                host,
                vars,
            }
        }

        pub(in super::super) fn var(&self) -> impl Fn(&str) -> Option<std::ffi::OsString> + '_ {
            |name| self.vars.get(name).map(std::ffi::OsString::from)
        }

        pub(in super::super) fn base(&self) -> super::super::super::cell::inputs::Base {
            Reader(&self.var()).base().unwrap()
        }

        /// `reaching` replaces the cycle's workload with one whose classes each reach a segment state at the
        /// default buffer of 16,384 bytes: payloads of 20,064 and 200,256 bytes, each a fill of more than one
        /// write command inside one extent, whether the bound counts the payload alone or the record with its
        /// header. The fixture's first class, of 4,160 bytes, is one write command, and a start under a segment
        /// state refuses it. The cycle's words then state the digest of the bytes laid.
        pub(in super::super) fn reaching(&mut self) {
            let fixture = String::from_utf8(WORKLOAD.to_vec()).unwrap();
            let reaching = fixture.replace("[4096,", "[20000,");
            assert_ne!(reaching, fixture, "premise: the fixture's first object");
            std::fs::write(self.root.join("workload.json"), &reaching).unwrap();
            let digest = super::super::super::cell::tools::sha256_of(reaching.as_bytes());
            self.vars.insert(Reader::name("WORKLOAD_SHA256"), digest);
        }

        /// `manifested` writes a write-combining manifest a start admits at the cycle's `WC_MANIFEST` path.
        pub(in super::super) fn manifested(&self) {
            let manifest = format!(
                "kernel=6.1.0-wc\nconfig_sha256={}\npatch=distribution-unpatched\n\
                 module=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1\n",
                "aa".repeat(32),
                "bb".repeat(32)
            );
            let wc = self.root.join("wc");
            std::fs::write(&wc, manifest).unwrap();
            std::fs::set_permissions(&wc, std::fs::Permissions::from_mode(0o600)).unwrap();
        }

        pub(in super::super) fn started(&mut self, ordinal: u64) {
            let base = self.base();
            let boot = crate::bind::mappings_tests::sample(None).boot;
            let start = start_record(&base, ordinal, &boot, (1_000_000, None, None), true);
            state::publish(
                &self.state,
                &record_name("start", ordinal),
                start.as_bytes(),
            )
            .unwrap();
            if ordinal == 1 {
                let serial = crate::bind::mappings_tests::sample(None)
                    .nvme
                    .unwrap()
                    .serial;
                let identity =
                    super::super::super::cell::record::identity(&base, &serial, "nvme1n1");
                let name = super::super::super::cell::record::IDENTITY;
                state::publish(&self.state, name, identity.as_bytes()).unwrap();
            }
            self.vars
                .insert(Reader::name("ORDINAL"), ordinal.to_string());
        }

        pub(in super::super) fn kind(
            &self,
            log: &Log,
        ) -> impl Fn(Binder, Option<&str>) -> Result<Box<dyn Owner>, String> {
            let (host, state, log) = (self.host.clone(), self.state.clone(), log.clone());
            move |_, _| {
                Ok(Box::new(Watched {
                    binder: Binder::new(host.clone(), state.clone()),
                    log: log.clone(),
                    admitting: Box::new(|| Ok(())),
                }))
            }
        }

        pub(in super::super) fn records<'r>(&'r self, host: &'r crate::bind::Host) -> Records<'r> {
            Records {
                host,
                metadata: &crate::bind::authority_tests::Placement,
                successor: None,
            }
        }
    }

    impl Drop for Cycle {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// [`refuse_hugepages`] uses `REFUSED_MAP` to mark an injected mapping failure in the owner's reason code.
    /// `EDOM` distinguishes the injected failure from native Linux `mmap` errors.
    const REFUSED_MAP: libc::c_int = libc::EDOM;

    /// `refuse_hugepages` makes an owner's arena fail independently of the host's free hugepages. Its seccomp filter
    /// fails each `MAP_HUGETLB` call to `mmap` with [`REFUSED_MAP`] and admits every other call. Call it in a
    /// one-case child: the filter lasts for the calling thread's life and binds the threads it starts.
    ///
    /// # Panics
    ///
    /// `refuse_hugepages` panics outside a one-case child ([`crate::exact_child::child_only`]), before it sets a
    /// filter. It panics if [`crate::seccomp::install`] does, or if a 2 MiB hugepage map under the filter
    /// succeeds or returns an error code other than [`REFUSED_MAP`].
    pub(in super::super) fn refuse_hugepages() {
        use crate::storage::{HugepageSize, LinuxPlatform, OsCode, Platform};
        crate::exact_child::child_only();
        let statement = |code: u32, (jt, jf): (u8, u8), k: u32| libc::sock_filter {
            code: u16::try_from(code).unwrap(),
            jt,
            jf,
            k,
        };
        // `mmap` takes its flags as the fourth argument. A BPF load reads 32 bits, and the flags fill the low half.
        let low = if cfg!(target_endian = "big") { 4 } else { 0 };
        let flags = std::mem::offset_of!(libc::seccomp_data, args) + 3 * size_of::<u64>() + low;
        let load = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
        let jump = libc::BPF_JMP | libc::BPF_K;
        let map = u32::try_from(libc::SYS_mmap).unwrap();
        let hugepages = u32::try_from(libc::MAP_HUGETLB).unwrap();
        let refused = crate::bind::tool_tests::errno_action(REFUSED_MAP);
        let filter = [
            statement(load, (0, 0), 0),
            statement(jump | libc::BPF_JEQ, (0, 3), map),
            statement(load, (0, 0), u32::try_from(flags).unwrap()),
            statement(jump | libc::BPF_JSET, (0, 1), hugepages),
            statement(libc::BPF_RET, (0, 0), refused),
            statement(libc::BPF_RET, (0, 0), libc::SECCOMP_RET_ALLOW),
        ];
        crate::seccomp::install(&filter, 0);
        let page = HugepageSize::TwoMiB;
        assert_eq!(
            LinuxPlatform.map_hugepages(page.bytes(), page),
            Err(OsCode(REFUSED_MAP)),
            "premise: the filter answers a hugepage map"
        );
    }

    /// `refused_at_the_arena` returns the reason code an owner records under [`refuse_hugepages`].
    pub(in super::super) fn refused_at_the_arena() -> String {
        use crate::storage::{ArenaFailure, InitError, InitPhase, OsCode, Region};
        let failure = ArenaFailure {
            error: InitError::Os {
                phase: InitPhase::Map,
                region: Region::Buffers,
                code: OsCode(REFUSED_MAP),
            },
            retained: None,
        };
        format!("arena arena: {failure:?}")
    }

    pub(super) fn ended(state: &Path, ordinal: u64) -> Option<String> {
        state::read(state, &record_name("end", ordinal)).unwrap()
    }

    pub(in super::super) fn opened(state: &Path, ordinal: u64) -> serde_json::Value {
        let text = state::read(state, &record_name("open", ordinal))
            .unwrap()
            .unwrap();
        serde_json::from_str(text.trim_end()).unwrap()
    }
}

#[test]
fn the_gated_tenure_parts_with_the_device_ahead_of_its_wait_for_the_ready_writer() {
    let source = include_str!("commands.rs");
    let body = &source[source.find("\nfn tenure(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let at = |text: &str| {
        assert_eq!(body.matches(text).count(), 1, "{text}");
        body.find(text).unwrap()
    };
    let waited = at("Readying::reported");
    assert!(at("hand.until(") < waited, "{body}");
    assert!(at("hand.parted(") < waited, "{body}");
    assert_eq!(body.matches("join(").count(), 0, "{body}");
}

/// The gated command hands its owner the exercise's own seed and key count. The owner's start record states
/// that pair, and `fill` and `check` hold their own pair to the record.
#[test]
fn the_gated_command_hands_its_owner_the_exercise_s_seed_and_key_count() {
    let source = include_str!("commands.rs");
    let body = &source[source.find("\nfn tenure(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    for member in ["seed: exercise.seed,", "keys: exercise.keys,"] {
        assert_eq!(body.matches(member).count(), 1, "{member}");
    }
}

/// The child process bounds the lifetime of each retained `(env, arena)` pair.
#[test]
fn the_gated_owner_s_stop_finishes_an_idle_rig_s_pair_behind_a_proven_stop_and_keeps_every_other_pair()
 {
    let source = include_str!("commands.rs");
    let body = &source[source.find("\nfn tenure(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let stop = concat!(
        "    let idle = rig.idle();\n",
        "    drop(rig);\n",
        "    drop(unwound);\n",
        "    drop(guard);\n",
        "    let stopped = tenure_stopped_by(idle, &tenured.stopped, (env, arena), |(env, arena)| {\n",
        "        finish(env, arena)\n",
        "    });\n",
    );
    assert_eq!(body.matches(stop).count(), 1, "{body}");
    let handed = &body[body.find("tenure_stopped_by(").unwrap()..];
    let closure = &handed[handed.find('|').unwrap()..];
    let closure = &closure[..closure.find("\n    }").unwrap() + "\n    }".len()];
    assert_eq!(closure.matches("finish(").count(), 1, "{closure}");
    for (call, count) in [("tenure_stopped_by(", 1), ("forget(", 0)] {
        assert_eq!(body.matches(call).count(), count, "{call}");
    }
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::commands_tests::the_gated_owner_s_stop_finishes_an_idle_rig_s_pair_behind_a_proven_stop_and_keeps_every_other_pair",
        Duration::from_secs(60),
        every_stop_row_of_the_gated_owner,
    );
}

fn every_stop_row_of_the_gated_owner() {
    use super::commands::tenure_stopped_by;
    use crate::storage::test_platform::Op::Unmap;
    let unfinished = || Stopped::Unfinished("the serving turn".to_owned());
    let unproven = || Stopped::Unproven("rig-unstopped".to_owned());
    let kept = || Stopped::Unproven("a driver's stop is unproven".to_owned());
    let held = || Err("the arena stayed held".to_owned());
    let unreleased = || Stopped::Unfinished("the arena stayed held".to_owned());
    let rows = [
        (true, Stopped::Clean, Ok(()), Stopped::Clean, 1),
        (true, unfinished(), Ok(()), unfinished(), 1),
        (true, Stopped::Clean, held(), unreleased(), 1),
        (true, unfinished(), held(), unreleased(), 1),
        (true, unproven(), Ok(()), unproven(), 0),
        (false, Stopped::Clean, Ok(()), kept(), 0),
        (false, unfinished(), Ok(()), kept(), 0),
        (false, unproven(), Ok(()), unproven(), 0),
    ];
    for (idle, ended, finish, stopped, finishes) in rows {
        let row = format!("idle {idle}, {ended:?}, {finish:?}");
        let platform = TestPlatform::heap(4096);
        let log = platform.log();
        let pair = (
            crate::native::Environment::detached(),
            shape().arena(platform),
        );
        let ranges = log.live();
        assert!(ranges > 0, "the arena's mappings");
        let mut finished = 0;
        let found = tenure_stopped_by(idle, &ended, pair, |(env, arena)| {
            finished += 1;
            drop(env);
            let released = arena.release().map_err(|blocked| blocked.registrations);
            assert!(released.is_ok(), "{released:?}");
            finish.clone()
        });
        assert_eq!((found, finished), (stopped, finishes), "{row}");
        let kept = match finishes {
            0 => ranges,
            _ => 0,
        };
        assert_eq!(
            (log.live(), log.calls(Unmap).is_empty()),
            (kept, finishes == 0),
            "(the arena's ranges still mapped, no unmap call), {row}"
        );
    }
}

fn custody_calls(source: &str) -> Vec<(&'static str, String)> {
    let body = &source[source.find("\nfn tenure(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let calls = [
        "binder.admitted(",
        "hand.back(",
        "hand.attached(",
        "held_last(",
        "taken(",
        "relinquished(",
        "arena(",
        "hand.looked()",
        "hand.until(",
        "hand.parted(",
        "drop(lock)",
        "noted(&refusal(",
    ];
    let mut found: Vec<(usize, &'static str)> = (calls.iter())
        .flat_map(|call| body.match_indices(call).map(move |(at, _)| (at, *call)))
        .collect();
    found.sort_unstable();
    let statement = |at: usize, call: &str| {
        let from = body[..at].rfind('\n').map_or(0, |line| line + 1);
        let to = body[at..].find('\n').map_or(body.len(), |line| at + line);
        let line = body[from..to]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        match call {
            "arena(" => call.to_owned(),
            _ => line.replace("mut ", ""),
        }
    };
    found
        .into_iter()
        .map(|(at, call)| (call, statement(at, call)))
        .collect()
}

#[test]
fn the_gated_tenure_takes_custody_through_the_fixture_tenure_s_steps_in_its_order() {
    let fixture = custody_calls(include_str!("../cell/commands.rs"));
    let gated = custody_calls(include_str!("commands.rs"));
    assert_eq!(gated, fixture);
    assert_eq!(
        fixture.first().map(|(call, _)| *call),
        Some("binder.admitted(")
    );
    assert_eq!(fixture.last().map(|(call, _)| *call), Some("hand.parted("));
    let host = super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's rows need the host's PID namespace");
        return;
    }
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::commands_tests::the_gated_tenure_takes_custody_through_the_fixture_tenure_s_steps_in_its_order",
        std::time::Duration::from_secs(120),
        || both_owners_take_one_custody_sequence(&host),
    );
}

#[test]
fn the_owner_command_hands_its_tenure_the_stream_its_unit_names() {
    let host = super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's rows need the host's PID namespace");
        return;
    }
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::commands_tests::the_owner_command_hands_its_tenure_the_stream_its_unit_names",
        std::time::Duration::from_secs(120),
        || {
            custody::refuse_hugepages();
            let mut cycle = custody::Cycle::new();
            let caller = (super::super::cell::commands::own_euid(), (0, &host));
            cycle.started(1);
            let named =
                |short: &str, value: &str| (format!("KESTRIKE_CELL_{short}"), value.to_owned());
            let ran = |cycle: &custody::Cycle| {
                let log = custody::Log::default();
                let records = cycle.records(&cycle.host.0);
                let kind = cycle.kind(&log);
                let exit = super::commands::owner_under(&cycle.var(), caller, &kind, &records);
                (exit, log.borrow().len())
            };
            cycle.vars.extend([
                named("INSTANT", "streaming"),
                named("STREAM_ROUNDS", "1000"),
                named("STREAM_PACE_MS", "3"),
            ]);
            assert_eq!(
                ran(&cycle),
                (2, 0),
                "the sizing refuses the unit's stream ahead of the first custody step"
            );
            let unarmed = super::instants::Armed::read(&cycle.state, &cycle.base(), 1);
            assert_eq!(unarmed.map(|armed| armed.is_none()), Ok(true));
            cycle.vars.extend([named("STREAM_ROUNDS", "2")]);
            assert_eq!(
                ran(&cycle),
                (1, 3),
                "a stream that the sizing carries reaches the custody steps"
            );
            assert_eq!(
                custody::opened(&cycle.state, 1)["reason_code"],
                custody::refused_at_the_arena(),
                "the tenure ends at the arena the case refuses"
            );
            let armed = super::instants::Armed::read(&cycle.state, &cycle.base(), 1).unwrap();
            let armed = armed.expect("the owner's armed record");
            assert_eq!(
                (armed.instant, armed.rounds, armed.pace_ms),
                (super::instants::Instant::Streaming, Some(2), Some(3)),
                "the owner records the stream its unit names"
            );
        },
    );
}

#[test]
fn the_owner_command_lodges_its_armed_record_ahead_of_its_tenure_and_ends_where_it_cannot() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::commands_tests::the_owner_command_lodges_its_armed_record_ahead_of_its_tenure_and_ends_where_it_cannot",
        std::time::Duration::from_secs(120),
        || {
            use super::super::cell::binding::Binder;
            use super::super::cell::exercise::Exercise;
            use super::instants::{Armed, Given, Instant};
            let mut cycle = custody::Cycle::new();
            cycle.started(1);
            let exercise = Exercise::read(&cycle.var()).unwrap();
            let digest = super::super::cell::tools::sha256_of(custody::WORKLOAD);
            let (_, shape) = exercise.loaded().unwrap();
            let stream = |rounds: u64| Given {
                instant: Some(Instant::Streaming),
                rounds,
                ..Given::default()
            };
            // Another start's record stands at the armed name, so this owner cannot confirm its own.
            let (state, base) = (cycle.state.clone(), exercise.base.clone());
            assert_eq!(Armed::lodged(&state, &base, 1, &stream(3)), Ok(()));
            let log = custody::Log::default();
            let made = cycle.kind(&log)(Binder::new(cycle.host.clone(), state.clone()), None);
            let binder = made.unwrap();
            let records = cycle.records(&cycle.host.0);
            let loaded = ("vol0123456789abcdef", digest.as_str());
            let crash = stream(2);
            let served = super::commands::served(
                &exercise,
                (1, loaded, &shape),
                &*binder,
                (&records, &crash),
                super::hold::Armed::Nothing,
                super::clock::Provider::Scripted,
            );
            assert_eq!(
                (served, log.borrow().len()),
                (2, 0),
                "the owner ends ahead of its first custody step"
            );
            let open = super::super::cell::exercise::record_name("open", 1);
            assert!(!state.join(open).exists(), "no open record stands");
            let standing = Armed::read(&state, &base, 1).unwrap().unwrap();
            assert_eq!(standing.rounds, Some(3), "the entry that stood stays");
            // No accepted open stands without its armed record, so the next start takes the stream again.
            assert_eq!(
                super::commands::ahead_of_launch(&exercise, &digest, &crash).map(drop),
                Ok(())
            );
        },
    );
}

/// When the served shape cannot reach the segment state that arms the first tenure, `served` exits 2 before
/// lodging its armed record.
#[test]
fn the_owner_of_a_first_tenure_refuses_a_segment_state_that_the_shape_it_serves_cannot_reach() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::commands_tests::the_owner_of_a_first_tenure_refuses_a_segment_state_that_the_shape_it_serves_cannot_reach",
        std::time::Duration::from_secs(120),
        || {
            use super::super::cell::binding::Binder;
            use super::super::cell::exercise::Exercise;
            use super::hold::Armed;
            use super::instant::Instant;
            use super::instants::Given;
            const RATED: &str =
                r#"{"queue":48,"operations":16000,"bytes":4194304000,"gets":160,"puts":32}"#;
            custody::refuse_hugepages();
            let fixture = String::from_utf8(custody::WORKLOAD.to_vec()).unwrap();
            let longer = fixture.replace("[4096,", "[16201,");
            assert_ne!(longer, fixture, "premise: the fixture's first object");
            let serial = crate::bind::mappings_tests::sample(None)
                .nvme
                .unwrap()
                .serial;
            let served = |workload: &str, cut: bool, armed: Armed, crash: &Given| {
                let mut cycle = custody::Cycle::new();
                cycle.started(1);
                std::fs::write(cycle.root.join("workload.json"), workload).unwrap();
                let exercise = Exercise::read(&cycle.var()).unwrap();
                let digest = super::super::cell::tools::sha256_of(workload.as_bytes());
                let (_, shape) = exercise.loaded().unwrap();
                if cut {
                    let record = format!(
                        r#"{{"listen":"127.0.0.1:0","peer":"127.0.0.1:9","rated":{RATED}}}"#
                    );
                    std::fs::write(cycle.state.join(super::cut::ARMING), record).unwrap();
                    let kinded = sizing::kinded(shape.clone()).unwrap();
                    let (under, _) = super::cut::shaped(&cycle.state, kinded).unwrap();
                    assert_eq!(
                        under.values().buffer_bytes,
                        262_144,
                        "premise: the buffer of the shape under the cut record"
                    );
                }
                let log = custody::Log::default();
                let state = cycle.state.clone();
                let made = cycle.kind(&log)(Binder::new(cycle.host.clone(), state.clone()), None);
                let binder = made.unwrap();
                let records = cycle.records(&cycle.host.0);
                let loaded = (serial.as_str(), digest.as_str());
                let (exit, told) = super::instant_tests::heard(|| {
                    super::commands::served(
                        &exercise,
                        (1, loaded, &shape),
                        &*binder,
                        (&records, crash),
                        armed,
                        super::clock::Provider::Scripted,
                    )
                });
                let lodged = super::instants::Armed::read(&state, &exercise.base, 1).unwrap();
                let steps: Vec<String> = (log.borrow().iter())
                    .map(|(step, _, _)| step.clone())
                    .collect();
                (exit, steps, lodged.is_some(), told)
            };
            let stream = Given {
                instant: Some(super::instants::Instant::Streaming),
                rounds: 2,
                ..Given::default()
            };
            let unarmed = Given::default();
            let refused = |row: &str,
                           served: (Option<i32>, Vec<String>, bool, String),
                           [payload, record, buffer]: [u32; 3]| {
                let (exit, steps, lodged, told) = served;
                assert_eq!(
                    (exit, steps.len(), lodged),
                    (Some(2), 0, false),
                    "{row}: exit 2, no custody step and no armed record: {steps:?}: {told}"
                );
                let line = format!(
                    "cell: KESTRIKE_CELL_INSTANT: a class of the workload gives a payload of {payload} bytes \
                     and, with its header, a record of {record} bytes, and a segment state needs each \
                     class's record above the buffer's {buffer} bytes and its payload at most 253952: a \
                     fill of more than one write command in one extent\n"
                );
                assert!(told.starts_with(&line), "{row}: {told}");
            };
            for state in [Instant::SegmentWrite, Instant::SegmentLanded] {
                let first = served(&fixture, false, Armed::First(state), &stream);
                let row = format!("{state:?} over the fixture");
                refused(&row, first, [4160, 4276, 16_384]);
            }
            let under_cut = served(&longer, true, Armed::First(Instant::SegmentWrite), &unarmed);
            refused("a cut record", under_cut, [16_265, 16_385, 262_144]);
            let custody = ["admitted", "bound", "release"].map(str::to_owned);
            let passing = [
                (
                    "no cut record",
                    &longer,
                    Armed::First(Instant::SegmentWrite),
                ),
                ("no instant", &fixture, Armed::Nothing),
                (
                    "a later tenure",
                    &fixture,
                    Armed::Later(Instant::SegmentWrite, 1),
                ),
                (
                    "a crash's point",
                    &fixture,
                    Armed::Pointed(Instant::SegmentWrite),
                ),
            ];
            for (row, workload, armed) in passing {
                let (exit, steps, _, told) = served(workload, false, armed, &unarmed);
                assert_eq!(
                    (exit, steps.as_slice()),
                    (Some(1), custody.as_slice()),
                    "{row}: the tenure reaches its custody steps and ends at the arena: {told}"
                );
            }
        },
    );
}

/// The owner sizes and serves under one reading of the cut record. Where its arming found no record and a later
/// read of its sizing finds one, it exits 2 ahead of its watch, its armed record and every custody step, and
/// tells that the record came to stand behind its first read: an owner that went on would size its PUT width
/// under the late record and serve the shape it took before it. The record here is laid by the hook that the
/// workload's admission runs inside the owner's sizing, behind the arming and the first shaping read. A record
/// that stood ahead of the owner serves it throughout: that owner is not refused for it and takes its custody
/// steps.
#[test]
fn the_owner_refuses_a_cut_record_that_came_to_stand_behind_its_first_read_of_it() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::commands_tests::the_owner_refuses_a_cut_record_that_came_to_stand_behind_its_first_read_of_it",
        std::time::Duration::from_secs(120),
        || {
            use super::super::cell::binding::Binder;
            use super::super::cell::commands::CHECKED;
            use super::super::cell::exercise::Exercise;
            use super::hold::Armed;
            use super::instants::Given;
            const RATED: &str =
                r#"{"queue":48,"operations":16000,"bytes":4194304000,"gets":160,"puts":32}"#;
            custody::refuse_hugepages();
            let fixture = String::from_utf8(custody::WORKLOAD.to_vec()).unwrap();
            let longer = fixture.replace("[4096,", "[16201,");
            assert_ne!(longer, fixture, "premise: the fixture's first object");
            let serial = crate::bind::mappings_tests::sample(None)
                .nvme
                .unwrap()
                .serial;
            let record =
                format!(r#"{{"listen":"127.0.0.1:0","peer":"127.0.0.1:9","rated":{RATED}}}"#);
            let served = |late: bool| {
                let mut cycle = custody::Cycle::new();
                cycle.started(1);
                std::fs::write(cycle.root.join("workload.json"), &longer).unwrap();
                let exercise = Exercise::read(&cycle.var()).unwrap();
                let digest = super::super::cell::tools::sha256_of(longer.as_bytes());
                let (_, shape) = exercise.loaded().unwrap();
                let at = cycle.state.join(super::cut::ARMING);
                if late {
                    let (at, record) = (at.clone(), record.clone());
                    CHECKED.set(Some(Box::new(move || {
                        std::fs::write(at, record).unwrap();
                    })));
                } else {
                    std::fs::write(&at, &record).unwrap();
                }
                let log = custody::Log::default();
                let state = cycle.state.clone();
                let made = cycle.kind(&log)(Binder::new(cycle.host.clone(), state.clone()), None);
                let binder = made.unwrap();
                let records = cycle.records(&cycle.host.0);
                let loaded = (serial.as_str(), digest.as_str());
                let (exit, told) = super::instant_tests::heard(|| {
                    super::commands::served(
                        &exercise,
                        (1, loaded, &shape),
                        &*binder,
                        (&records, &Given::default()),
                        Armed::Nothing,
                        super::clock::Provider::Scripted,
                    )
                });
                assert!(
                    CHECKED.take().is_none(),
                    "late {late}: the owner's sizing ran the hook of the workload's admission"
                );
                assert!(at.exists(), "late {late}: the cut record stands");
                let steps: Vec<String> = (log.borrow().iter())
                    .map(|(step, _, _)| step.clone())
                    .collect();
                (exit, steps, told)
            };
            let line = "cell: cell-cut came to stand behind this owner's first read of it, which found none: \
                        a cut record is laid ahead of the start, and this owner takes no tenure under one it \
                        did not arm\n";
            let (exit, steps, told) = served(true);
            assert_eq!(
                (exit, steps.len()),
                (Some(2), 0),
                "a record laid behind the first read: exit 2 and no custody step: {steps:?}: {told}"
            );
            assert!(told.starts_with(line), "{told}");
            let custody = ["admitted", "bound", "release"].map(str::to_owned);
            let (exit, steps, told) = served(false);
            assert!(!told.contains("came to stand"), "{told}");
            assert_eq!(
                (exit, steps.as_slice()),
                (Some(1), custody.as_slice()),
                "a record that stood throughout: the tenure reaches its custody steps and ends at the \
                 arena: {told}"
            );
        },
    );
}

fn both_owners_take_one_custody_sequence(host: &super::super::cell::binding::Host) {
    custody::refuse_hugepages();
    let mut cycle = custody::Cycle::new();
    let caller = (super::super::cell::commands::own_euid(), (0, host));
    let logs = [custody::Log::default(), custody::Log::default()];
    cycle.started(1);
    let fixture =
        super::super::cell::commands::owner_with(&cycle.var(), caller, &cycle.kind(&logs[0]));
    cycle.started(2);
    let records = cycle.records(&cycle.host.0);
    let gated = super::commands::owner_under(&cycle.var(), caller, &cycle.kind(&logs[1]), &records);
    assert_eq!((fixture, gated), (1, 1));
    let [fixture, gated] = logs.map(|log| log.borrow().clone());
    let steps: Vec<&str> = fixture.iter().map(|(step, _, _)| step.as_str()).collect();
    assert_eq!(steps, ["admitted", "bound", "release"], "{fixture:?}");
    assert_eq!(
        gated, fixture,
        "one sequence of custody steps, took records and marks"
    );
    let (first, second) = (
        custody::opened(&cycle.state, 1),
        custody::opened(&cycle.state, 2),
    );
    assert_eq!(
        (&first["authority"], &first["coverage"]),
        (&"fixture".into(), &"harness".into())
    );
    assert_eq!(
        (&second["authority"], &second["coverage"]),
        (&"gated".into(), &"store".into())
    );
    let later = super::super::cell::commands::refusal("arena");
    let later = super::super::cell::exercise::open_record(&cycle.base(), 3, &later);
    let later: serde_json::Value = serde_json::from_str(later.trim_end()).unwrap();
    assert_eq!(
        (&later["authority"], &later["coverage"]),
        (&"fixture".into(), &"harness".into()),
        "the gated owner's words end with its command: {later}"
    );
    assert_eq!(
        first["reason_code"], second["reason_code"],
        "{first} {second}"
    );
    assert_eq!(
        first["reason_code"],
        custody::refused_at_the_arena(),
        "both refuse at the arena, by the case's own refusal of its hugepages"
    );
    for ordinal in [1, 2] {
        let end = custody::ended(&cycle.state, ordinal).expect("an end record");
        assert!(end.contains("\"status\":1"), "{end}");
        let took = super::super::cell::exercise::record_name("took", ordinal);
        assert!(
            !cycle.state.join(took).exists(),
            "start {ordinal} cleared its took record"
        );
    }
    assert!(
        !cycle.state.join("cell-unstopped").exists(),
        "no custody mark stands"
    );
    // The owner refuses a timeout below the floor, one above the ceiling, text that is no whole number and
    // `late` with no timeout ahead of every custody step. The same start with a timeout at the floor reaches
    // them, so each refusal is the timeout's.
    cycle.started(3);
    let (instant, timeout) = ("KESTRIKE_CELL_INSTANT", super::late_completion::TIMEOUT);
    for given in [
        &[(timeout, "199999")][..],
        &[(timeout, "30000001")],
        &[(timeout, "soon")],
        &[(instant, "late")],
    ] {
        let named = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
        cycle.vars.extend(given.iter().map(named));
        let log = custody::Log::default();
        let records = cycle.records(&cycle.host.0);
        let refused =
            super::commands::owner_under(&cycle.var(), caller, &cycle.kind(&log), &records);
        assert_eq!(
            (refused, log.borrow().len()),
            (2, 0),
            "{given:?}: refused ahead of every custody step"
        );
        for (name, _) in given {
            cycle.vars.remove(*name);
        }
    }
    cycle.vars.insert(timeout.to_owned(), "200000".to_owned());
    let timed_log = custody::Log::default();
    let records = cycle.records(&cycle.host.0);
    let timed =
        super::commands::owner_under(&cycle.var(), caller, &cycle.kind(&timed_log), &records);
    let reached: Vec<String> = (timed_log.borrow().iter())
        .map(|(step, _, _)| step.clone())
        .collect();
    assert_eq!(
        (timed, reached),
        (1, steps.iter().map(|step| (*step).to_owned()).collect()),
        "with a timeout at the floor the owner reaches its custody steps"
    );
    cycle.vars.remove(timeout);
    cycle.started(4);
    let keys = super::super::cell::inputs::Reader::name("KEYS");
    cycle.vars.remove(&keys);
    let unsized_log = custody::Log::default();
    let records = cycle.records(&cycle.host.0);
    let refused =
        super::commands::owner_under(&cycle.var(), caller, &cycle.kind(&unsized_log), &records);
    assert_eq!(
        (refused, unsized_log.borrow().len()),
        (2, 0),
        "the sizing refuses the default key count ahead of every custody step: {:?}",
        unsized_log.borrow()
    );
    unclaimed(&cycle.state, 4, "behind the sizing's refusal");
    cycle.vars.insert(keys, "8".to_owned());
    for (name, value) in [
        ("EVENT", "successor"),
        ("PEER_OPEN", "/etc/kestrike/peer-open"),
        ("PEER_LEDGER", "/etc/kestrike/peer-ledger"),
    ] {
        let name = super::super::cell::inputs::Reader::name(name);
        cycle.vars.insert(name, value.to_owned());
    }
    let successor_log = custody::Log::default();
    let records = cycle.records(&cycle.host.0);
    let refused =
        super::commands::owner_under(&cycle.var(), caller, &cycle.kind(&successor_log), &records);
    assert_eq!(
        (refused, successor_log.borrow().len()),
        (2, 0),
        "the gated owner refuses a successor's exercise ahead of every custody step: {:?}",
        successor_log.borrow()
    );
    unclaimed(&cycle.state, 4, "behind the successor's refusal");
}

fn unclaimed(state: &std::path::Path, ordinal: u64, row: &str) {
    for kind in ["tenure", "open", "ready", "took", "end"] {
        let name = super::super::cell::exercise::record_name(kind, ordinal);
        let entry = std::fs::symlink_metadata(state.join(&name));
        assert!(
            matches!(&entry, Err(error) if error.kind() == std::io::ErrorKind::NotFound),
            "{row}: {name}: {entry:?}"
        );
    }
}

/// `one_write_pipe` returns `[reader, writer]` of a packet pipe sized to one buffer, which the filler byte occupies.
/// Each later write blocks until the reader has taken the write ahead of it.
fn one_write_pipe() -> [std::fs::File; 2] {
    use std::io::Write;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let mut ends = [0; 2];
    // SAFETY: `ends` is writable for the two descriptors `pipe2` stores.
    let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_DIRECT | libc::O_CLOEXEC) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: `pipe2` returned two open descriptors that this function alone owns.
    let [reader, mut writer] =
        ends.map(|end| std::fs::File::from(unsafe { OwnedFd::from_raw_fd(end) }));
    // SAFETY: `writer` is an open pipe, and the request takes the capacity as its one argument.
    let sized = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETPIPE_SZ, 1) };
    assert!(sized > 0, "{}", std::io::Error::last_os_error());
    writer.write_all(&[0]).unwrap();
    let mut room = libc::pollfd {
        fd: writer.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    // SAFETY: `room` is one writable poll entry.
    let polled = unsafe { libc::poll(&raw mut room, 1, 0) };
    assert_eq!(
        (polled, room.revents & libc::POLLOUT),
        (0, 0),
        "premise: the pipe takes no second write behind its filler"
    );
    [reader, writer]
}

/// `packet` polls with this timeout, in milliseconds.
const POLL_MS: libc::c_int = 5;

/// `packet` polls `reader` with a `POLL_MS`-millisecond timeout and reads up to `PIPE_BUF` bytes on `POLLIN`. It
/// returns `Ok(None)` when the poll times out.
///
/// # Errors
///
/// `packet` returns an error when `poll` fails, when `poll` reports an event without `POLLIN`
/// (`ErrorKind::BrokenPipe`), when `read` fails, and when `read` returns zero bytes (`ErrorKind::UnexpectedEof`).
fn packet(reader: &std::fs::File) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::{Error, ErrorKind, Read};
    use std::os::fd::AsRawFd;
    let mut ready = libc::pollfd {
        fd: reader.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `ready` is one writable poll entry.
    let polled = unsafe { libc::poll(&raw mut ready, 1, POLL_MS) };
    if polled < 0 {
        let failed = Error::last_os_error();
        return Err(Error::new(failed.kind(), format!("poll: {failed}")));
    }
    if polled == 0 {
        return Ok(None);
    }
    if ready.revents & libc::POLLIN == 0 {
        let events = ready.revents;
        let closed = format!("poll: events {events:#x} with no write to read");
        return Err(Error::new(ErrorKind::BrokenPipe, closed));
    }
    let mut write = vec![0; libc::PIPE_BUF];
    let mut reader = reader;
    let read = reader.read(&mut write);
    let read = read.map_err(|failed| Error::new(failed.kind(), format!("read: {failed}")))?;
    if read == 0 {
        return Err(Error::new(ErrorKind::UnexpectedEof, "read: no byte"));
    }
    write.truncate(read);
    Ok(Some(write))
}

#[derive(Debug, PartialEq)]
struct HeldServing {
    /// `quiet` is true if the owner made zero writes to the error stream during its tenure.
    quiet: bool,
    /// Whether the SIGTERM guard lived when the first held line reached the reader.
    guarded: Option<bool>,
    /// `exit` records the serving thread's result.
    exit: String,
    /// `released` is true when `Serving::try_installed` succeeds after the serving thread is joined.
    released: bool,
}

type Served<T> = std::thread::JoinHandle<(String, T)>;

type Captured<T> = Result<(HeldServing, Vec<u8>, T), (Cut, Served<T>)>;

const HELD_PARSES: usize = 120;

/// `read_serving` returns `Cut::Bytes` when appending the bytes returned by `packet` would grow its capture past
/// `CAPTURED` bytes.
const CAPTURED: usize = 1 << 20;

/// `Cut` is the reason `read_serving` returns a serving thread unjoined.
#[derive(Debug)]
enum Cut {
    /// `read_serving` reads elapsed time at or above `limit`, then observes `owner` unfinished.
    Limit,
    /// Appending the bytes returned by `packet` would grow the capture past `CAPTURED` bytes.
    Bytes,
    /// `packet` returns this error.
    Stream(std::io::Error),
}

fn read_serving<T>(
    owner: Served<T>,
    reader: &std::fs::File,
    reached: impl Fn() -> bool,
    limit: Duration,
) -> Captured<T> {
    read_serving_by(owner, || packet(reader), reached, limit)
}

fn read_serving_by<T>(
    owner: Served<T>,
    mut take: impl FnMut() -> std::io::Result<Option<Vec<u8>>>,
    reached: impl Fn() -> bool,
    limit: Duration,
) -> Captured<T> {
    use std::time::Instant;

    use crate::net::serving::Serving;
    let began = Instant::now();
    while !reached() && began.elapsed() < WATCHDOG {
        std::thread::sleep(Duration::from_millis(5));
    }
    let quiet = reached();
    let (mut text, mut guarded) = (Vec::new(), None);
    let began = Instant::now();
    loop {
        let finished = owner.is_finished();
        let taken = match take() {
            Ok(taken) => taken,
            Err(failed) => return Err((Cut::Stream(failed), owner)),
        };
        let drained = taken.is_none();
        if let Some(write) = taken {
            if guarded.is_none() && write.starts_with(b"[") {
                let held = Serving::try_installed().err();
                guarded = Some(held.is_some_and(|held| held.raw_os_error().is_none()));
            }
            if text.len().saturating_add(write.len()) > CAPTURED {
                return Err((Cut::Bytes, owner));
            }
            text.extend(write);
        }
        if finished && drained {
            break;
        }
        // At the limit, the second `is_finished()` check lets the loop keep reading if `owner` finished
        // during `take`.
        if began.elapsed() >= limit && !owner.is_finished() {
            return Err((Cut::Limit, owner));
        }
    }
    let (exit, kept) = match owner.join() {
        Ok(joined) => joined,
        Err(panic) => std::panic::resume_unwind(panic),
    };
    let held = HeldServing {
        quiet,
        guarded,
        exit,
        released: Serving::try_installed().is_ok(),
    };
    Ok((held, text, kept))
}

fn told_by(panic: &(dyn std::any::Any + Send)) -> &str {
    let text = panic.downcast_ref::<String>().map(String::as_str);
    let text = text.or_else(|| panic.downcast_ref::<&str>().copied());
    text.unwrap_or("a payload of no text")
}

/// `HeldEnd` is the result of `exercise::ending` for start 1: the status and the clean-stop claim, `None`
/// when no entry stands, or the error of a failed read or parse.
type HeldEnd = Result<Option<(i64, bool)>, String>;

fn held_end(state: &std::path::Path, base: &super::super::cell::inputs::Base) -> HeldEnd {
    super::super::cell::exercise::ending(state, 1, base)
}

#[test]
fn the_held_owner_s_end_is_an_error_where_the_record_does_not_read_and_none_where_it_is_absent() {
    let setup = owner_setup();
    let base = based(&setup.state);
    assert_eq!(held_end(&setup.state, &base), Ok(None), "no entry stands");
    let name = super::super::cell::exercise::record_name("end", 1);
    let entry = setup.state.join(name);
    std::fs::write(&entry, [0xff]).unwrap();
    let unread = held_end(&setup.state, &base);
    assert!(unread.is_err(), "bytes that are no text: {unread:?}");
    std::fs::remove_file(&entry).unwrap();
    std::fs::create_dir(&entry).unwrap();
    let unread = held_end(&setup.state, &base);
    assert!(
        unread.is_err(),
        "a directory at the record's name: {unread:?}"
    );
}

#[derive(Clone, Copy)]
struct Row {
    unwinds: bool,
    limit: Duration,
    lingers: Duration,
    panics: bool,
}

impl Row {
    fn prompt(unwinds: bool) -> Self {
        Self {
            unwinds,
            limit: WATCHDOG,
            lingers: Duration::ZERO,
            panics: false,
        }
    }
}

struct HeldRow {
    held: HeldServing,
    text: String,
    end: HeldEnd,
    watch_at_admission: Option<u64>,
    watch_behind: Option<u64>,
}

fn held_owner(row: Row) -> HeldRow {
    use std::os::fd::AsFd;

    use super::super::cell::binding::{Binder, OwnerLock};
    use super::super::cell::exercise::Exercise;
    use super::super::cell::owner::Refused;
    use super::instants::watched;
    let Row {
        unwinds,
        limit,
        lingers,
        panics,
    } = row;
    let mut cycle = custody::Cycle::new();
    cycle.started(1);
    let root = cycle.root.clone();
    crate::exact_child::report(&format!("cycle {}", root.display()));
    let exercise = Exercise::read(&cycle.var()).unwrap();
    let (_, shape) = exercise.shaped(custody::WORKLOAD, None).unwrap();
    let serial = crate::bind::mappings_tests::sample(None).nvme.unwrap();
    let digest = super::super::cell::tools::sha256_of(custody::WORKLOAD);
    let state = cycle.state.clone();
    let base = exercise.base.clone();
    let ended = || held_end(&state, &base);
    let logged = Arc::new(AtomicBool::new(false));
    let admitted = Arc::clone(&logged);
    let owner = move || {
        let standing = Rc::new(Cell::new(None));
        let seen = Rc::clone(&standing);
        let admitting = move || {
            seen.set(watched());
            let mut id = spdk_sys::spdk_nvme_transport_id::default();
            let text = c"traddr".as_ptr();
            // SAFETY: `id` is a writable transport ID, and the text is NUL-terminated and outlives the call.
            let refused =
                |_| unsafe { spdk_sys::spdk_nvme_transport_id_parse(&raw mut id, text) } != 0;
            admitted.store((0..HELD_PARSES).all(refused), Ordering::Release);
            match unwinds {
                true => panic!("the row's tenure unwinds"),
                false => Err(Refused::new("row")),
            }
        };
        let binder = custody::Watched {
            binder: Binder::new(cycle.host.clone(), cycle.state.clone()),
            log: custody::Log::default(),
            admitting: Box::new(admitting),
        };
        let records = cycle.records(&cycle.host.0);
        let given = (1, (serial.serial.as_str(), digest.as_str()), &shape);
        let crash = super::instants::Given::default();
        let armed = super::hold::Armed::Nothing;
        let served = || {
            super::commands::served(
                &exercise,
                given,
                &binder,
                (&records, &crash),
                armed,
                super::clock::Provider::Scripted,
            )
        };
        let exit = std::panic::catch_unwind(std::panic::AssertUnwindSafe(served));
        let unwound =
            |panic: Box<dyn std::any::Any + Send>| format!("unwound: {}", told_by(&*panic));
        let exit = exit.map_or_else(unwound, |exit| exit.to_string());
        std::thread::sleep(lingers);
        assert!(!panics, "the row's thread panics behind its serving");
        (exit, (cycle, standing.get(), watched()))
    };
    let [reader, writer] = one_write_pipe();
    let hook = std::panic::take_hook();
    // The hook suppresses the row's panic report during stderr capture.
    std::panic::set_hook(Box::new(|_| {}));
    let seen = crate::exact_child::on_standard_error(writer.as_fd(), || {
        let over = || match unwinds {
            true => OwnerLock::acquire(&state).is_ok(),
            false => !matches!(ended(), Ok(None)),
        };
        let reached = || logged.load(Ordering::Acquire) && over();
        let served = std::thread::spawn(owner);
        read_serving(served, &reader, reached, limit)
    });
    std::panic::set_hook(hook);
    let read = seen.unwrap_or_else(|panic| {
        panic!(
            "the serving thread or its reader panicked: {}",
            told_by(&*panic)
        )
    });
    let (held, text, (cycle, watch_at_admission, watch_behind)) =
        read.unwrap_or_else(|(cut, owner)| {
            std::mem::forget(owner);
            let why = match cut {
                Cut::Limit => "stayed unfinished at the reader's limit".to_owned(),
                Cut::Bytes => format!("wrote past the {CAPTURED} bytes the reader captures"),
                Cut::Stream(failed) => format!("left a stream the reader failed on: {failed}"),
            };
            let left = match std::fs::remove_dir_all(&root) {
                Ok(()) => String::new(),
                Err(failed) => format!(", and its cycle {} stays: {failed}", root.display()),
            };
            panic!("the serving with unwinds = {unwinds} {why}{left}")
        });
    let end = ended();
    drop(cycle);
    HeldRow {
        held,
        text: String::from_utf8(text).unwrap(),
        end,
        watch_at_admission,
        watch_behind,
    }
}

/// The gated owner's banner waits in the queue until the tenure ends, and the lines logged under the hold follow the queue's lines.
/// The SIGTERM guard remains active while the held lines drain after the tenure returns or unwinds.
#[test]
fn the_gated_owner_queues_its_banner_and_drains_its_held_lines_under_the_sigterm_guard() {
    let case = concat!(
        "storage::device::spdk::hardware_tests::gated::commands_tests::",
        "the_gated_owner_queues_its_banner_and_drains_its_held_lines_under_the_sigterm_guard",
    );
    crate::exact_child::run(case, 5 * WATCHDOG, || {
        let [refused, unwound] = [false, true].map(|unwinds| held_owner(Row::prompt(unwinds)));
        let whole = |exit: &str| HeldServing {
            quiet: true,
            guarded: Some(true),
            exit: exit.to_owned(),
            released: true,
        };
        assert_eq!(
            [&refused.held, &unwound.held],
            [&whole("1"), &whole("unwound: the row's tenure unwinds")],
            "the refused tenure, then the unwound one"
        );
        assert_eq!(
            [&refused.end, &unwound.end],
            [&Ok(Some((1, false))), &Ok(None)],
            "the refused tenure's failed end, and none of the unwound one"
        );
        assert_eq!(
            [&refused, &unwound].map(|row| (row.watch_at_admission, row.watch_behind)),
            [(Some(1), None); 2],
            "the start's watch stands at the admission and is gone behind the serving"
        );
        let banner = "\0owner serving until 18446744073709551615.999999999s or SIGTERM\n";
        let release = "cell: the watched binder answers its release with no node to read\n";
        let parse = [
            ":parse_next_key: *ERROR*: Key without ':' or '=' separator\n",
            ":spdk_nvme_transport_id_parse: *ERROR*: Failed to parse transport ID\n",
        ];
        for (HeldRow { text, .. }, told) in [(&refused, release), (&unwound, "")] {
            let queued = format!("{banner}{told}");
            let held = text.strip_prefix(&*queued);
            let held = held.unwrap_or_else(|| panic!("the queue's lines lead: {text:?}"));
            let lines: Vec<&str> = held.split_inclusive('\n').collect();
            let logged = lines.iter().zip(parse.iter().cycle());
            let logged =
                logged.filter(|(line, told)| line.starts_with('[') && line.ends_with(*told));
            assert_eq!(
                (lines.len(), logged.count()),
                (2 * HELD_PARSES, 2 * HELD_PARSES),
                "the held lines are the library's, whole and in order: {held:?}"
            );
            assert!(
                held.len() >= 3 * libc::PIPE_BUF,
                "premise: the held lines take three writes or more, so the drain is unfinished at its first: {}",
                held.len()
            );
        }
    });
}

#[test]
fn the_stream_s_reader_returns_the_serving_thread_it_was_given_live_at_its_limit() {
    use std::time::Instant;
    let limit = Duration::from_millis(50);
    let [reader, _writer] = one_write_pipe();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let owner = std::thread::spawn(move || {
        let _ = held.recv();
        ("released".to_owned(), ())
    });
    let spawned = owner.thread().id();
    let (done, read) = std::sync::mpsc::channel();
    let reading = std::thread::spawn(move || {
        let began = Instant::now();
        let read = read_serving(owner, &reader, || true, limit);
        let _ = done.send((read.err(), began.elapsed()));
    });
    let read = read.recv_timeout(SPAN);
    let live = (read.as_ref())
        .is_ok_and(|(cut, _)| (cut.as_ref()).is_some_and(|(_, owner)| !owner.is_finished()));
    drop(release);
    reading.join().unwrap();
    let (cut, took) = read.expect("the reader returns ahead of its worker's release");
    let (cut, owner) = cut.expect("the reader joins no thread that is live at its limit");
    assert!(matches!(cut, Cut::Limit) && live, "{cut:?} live {live}");
    assert_eq!(
        owner.thread().id(),
        spawned,
        "the thread the reader was given"
    );
    assert!(took >= limit, "the reader reads to its limit: {took:?}");
    assert_eq!(owner.join().unwrap(), ("released".to_owned(), ()));
}

/// The worker stores its result before thread-local teardown drops `Ended`. The first poll waits for the drop
/// signal, and the limit of zero has passed when that poll returns.
#[test]
fn the_stream_s_reader_joins_a_serving_thread_that_ends_inside_the_poll_that_passes_its_limit() {
    let case = concat!(
        "storage::device::spdk::hardware_tests::gated::commands_tests::",
        "the_stream_s_reader_joins_a_serving_thread_that_ends_inside_the_poll_that_passes_its_limit",
    );
    crate::exact_child::run(case, Duration::from_secs(180), joined_inside_the_poll);
}

fn joined_inside_the_poll() {
    use std::sync::mpsc::{Sender, channel};
    struct Ended(Sender<()>);
    impl Drop for Ended {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
    thread_local! {
        static ENDED: RefCell<Option<Ended>> = const { RefCell::new(None) };
    }
    const HELD: Duration = Duration::from_secs(60);
    let (release, held) = channel::<()>();
    let (end, ended) = channel::<()>();
    let owner = std::thread::spawn(move || {
        ENDED.set(Some(Ended(end)));
        let _ = held.recv_timeout(HELD);
        ("ended".to_owned(), ())
    });
    let polls = Cell::new(0);
    let take = || {
        polls.set(polls.get() + 1);
        if polls.get() == 1 {
            release.send(()).unwrap();
            ended.recv_timeout(HELD).unwrap();
        }
        Ok(None)
    };
    let read = read_serving_by(owner, take, || true, Duration::ZERO);
    let (held, text, ()) = read.unwrap_or_else(|(cut, owner)| {
        let joined = owner.join();
        panic!("the reader cut a thread that ended inside its poll: {cut:?}, {joined:?}")
    });
    assert_eq!(
        (held.exit.as_str(), text.len(), polls.get()),
        ("ended", 0, 2),
        "the reader drains once more behind the thread's end and joins it"
    );
}

#[derive(Clone, Copy, PartialEq)]
enum Serves {
    Writes(usize),
    Closes,
}

fn cut_serving(serves: Serves, limit: Duration) -> (Cut, usize) {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::RecvTimeoutError;
    const WRITES: usize = 1_000;
    let [reader, writer] = one_write_pipe();
    let filler = packet(&reader).unwrap();
    assert_eq!(filler, Some(vec![0]), "the filler leaves the pipe");
    // SAFETY: `writer` is an open pipe, and the request takes no argument.
    let flags = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0, "{}", std::io::Error::last_os_error());
    // SAFETY: `writer` is an open pipe, and the request takes the status flags as its one argument.
    let set = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) };
    assert_eq!(set, 0, "{}", std::io::Error::last_os_error());
    let (release, held) = std::sync::mpsc::channel::<()>();
    let wrote = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&wrote);
    let owner = std::thread::spawn(move || {
        let part = match serves {
            Serves::Writes(bytes) => vec![b'w'; bytes],
            Serves::Closes => Vec::new(),
        };
        let stream = (serves != Serves::Closes).then_some(writer);
        while counted.load(Ordering::Acquire) < WRITES {
            let Some(mut stream) = stream.as_ref() else {
                break;
            };
            if stream.write(&part).is_ok_and(|took| took == part.len()) {
                counted.fetch_add(1, Ordering::Release);
            }
            if held.recv_timeout(Duration::from_millis(1)) != Err(RecvTimeoutError::Timeout) {
                break;
            }
        }
        let _ = held.recv_timeout(Duration::from_secs(60));
        ("released".to_owned(), ())
    });
    let reached = || serves == Serves::Closes || wrote.load(Ordering::Acquire) > 0;
    let read = read_serving(owner, &reader, reached, limit);
    let Err((cut, owner)) = read else {
        panic!("the reader joined a serving thread that had not ended");
    };
    drop(release);
    let (exit, ()) = owner.join().unwrap();
    assert_eq!(exit, "released");
    (cut, wrote.load(Ordering::Acquire))
}

#[test]
fn the_stream_s_reader_cuts_a_serving_thread_at_its_limit_its_byte_cap_and_a_closed_stream() {
    let limit = Duration::from_millis(50);
    let (cut, wrote) = cut_serving(Serves::Writes(1), limit);
    let most = usize::try_from(limit.as_millis()).unwrap() + usize::try_from(POLL_MS).unwrap() + 1;
    assert!(
        matches!(cut, Cut::Limit) && (1..=most).contains(&wrote),
        "a thread that writes once a millisecond returns within the limit and one poll, behind {most} writes at most: {cut:?} behind {wrote}"
    );
    let long = Duration::from_secs(60);
    let (cut, wrote) = cut_serving(Serves::Writes(libc::PIPE_BUF), long);
    let most = CAPTURED / libc::PIPE_BUF + 2;
    assert!(
        matches!(cut, Cut::Bytes) && (1..=most).contains(&wrote),
        "a thread whose writes pass the capture's cap returns at the cap, behind {most} writes at most: {cut:?} behind {wrote}"
    );
    let (cut, _) = cut_serving(Serves::Closes, long);
    assert!(
        matches!(&cut, Cut::Stream(failed) if failed.kind() == std::io::ErrorKind::BrokenPipe),
        "a thread whose stream closed returns with the stream's error: {cut:?}"
    );
}

#[test]
fn a_row_whose_serving_is_live_at_the_reader_s_limit_fails_there_and_starts_no_later_row() {
    use std::time::Instant;

    use crate::exact_child::{ExactChild, Outcome, is_child, report};
    const ID: &str = concat!(
        "storage::device::spdk::hardware_tests::gated::commands_tests::",
        "a_row_whose_serving_is_live_at_the_reader_s_limit_fails_there_and_starts_no_later_row",
    );
    if is_child(ID) {
        let lingering = Row {
            unwinds: false,
            limit: Duration::from_millis(250),
            lingers: Duration::from_secs(60),
            panics: false,
        };
        for (row, served) in [lingering, Row::prompt(true)].into_iter().enumerate() {
            report(&format!("row {row} starts"));
            let _ended = held_owner(served);
        }
        return;
    }
    let child = ExactChild::spawn(ID, &[]).unwrap_or_else(|error| panic!("spawn {ID}: {error}"));
    let outcome = child.finish(Instant::now() + Duration::from_secs(120));
    let Outcome::Failed { stdout, stderr, .. } = &outcome else {
        panic!("the child fails at its first row: {outcome:?}");
    };
    let started = |row: usize| {
        let report = format!("row {row} starts");
        stdout.iter().any(|line| line.ends_with(&report))
    };
    let stayed = "the serving with unwinds = false stayed unfinished at the reader's limit";
    assert!(
        started(0) && !started(1) && stderr.iter().any(|line| line.contains(stayed)),
        "the first row fails at the reader's limit and no second row starts: {outcome:?}"
    );
    let made = made_by(stdout, "cycle");
    let stands = made.try_exists().map_err(|failed| failed.kind());
    assert_eq!(
        stands,
        Ok(false),
        "the failed row removes its cycle: {made:?}"
    );
}

#[test]
fn a_row_whose_serving_thread_panics_fails_with_that_panic_s_text_on_its_error_stream() {
    use crate::exact_child::{ExactChild, Outcome, is_child};
    const ID: &str = concat!(
        "storage::device::spdk::hardware_tests::gated::commands_tests::",
        "a_row_whose_serving_thread_panics_fails_with_that_panic_s_text_on_its_error_stream",
    );
    if is_child(ID) {
        held_owner(Row {
            panics: true,
            ..Row::prompt(false)
        });
        return;
    }
    let child = ExactChild::spawn(ID, &[]).unwrap_or_else(|error| panic!("spawn {ID}: {error}"));
    let outcome = child.finish(std::time::Instant::now() + 3 * WATCHDOG);
    let text = "panicked: the row's thread panics behind its serving";
    assert!(
        matches!(&outcome, Outcome::Failed { stderr, .. } if stderr.iter().any(|line| line.ends_with(text))),
        "{outcome:?}"
    );
}

#[test]
fn the_gated_tenure_s_guarded_span_holds_a_nested_queue_that_drops_ahead_of_its_abort_guard() {
    let source = include_str!("commands.rs");
    let (_, tenure) = source.split_once("\nfn tenure(").unwrap();
    let (tenure, _) = tenure.split_once("\n}\n").unwrap();
    let begun = "\n    let guard = AbortOnUnwind;\n    let unwound = Deferred::begin();\n";
    let ended = "\n    drop(rig);\n    drop(unwound);\n    drop(guard);\n";
    let serving = "takeover::tenured(&mut rig, direct, arming, gated, taking);\n";
    let places = [begun, serving, ended].map(|span| {
        assert_eq!(tenure.matches(span).count(), 1, "{span}");
        tenure.find(span)
    });
    assert!(places.is_sorted(), "{places:?}");
    for name in ["AbortOnUnwind", "Deferred::"] {
        assert_eq!(tenure.matches(name).count(), 1, "{name}");
    }
}

struct Shown(Result<Vec<super::super::cell::units::Live>, String>);

thread_local! {
    /// [`Shown::active`] runs this on its calling thread. A wipe reads its units under its lifecycle hold and its
    /// owner lock, so the call stands inside both.
    static UNDER_THE_HOLDS: Cell<Option<Box<dyn FnMut()>>> = const { Cell::new(None) };
}

impl super::super::cell::units::Units for Shown {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<super::super::cell::units::Live>, String> {
        if let Some(mut under) = UNDER_THE_HOLDS.take() {
            under();
            UNDER_THE_HOLDS.set(Some(under));
        }
        self.0.clone()
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<super::super::cell::units::Stopped, String> {
        panic!("a wipe stops no unit: {unit}")
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn a_wipe_removes_nothing_beside_a_holder_a_unit_a_mappings_record_or_a_custody_mark_of_this_boot()
{
    use super::super::cell::binding::OwnerLock;
    use super::super::cell::commands::{BUSY, LIFECYCLE, lifecycle};
    use super::super::cell::exercise::OWNER_LOCK;
    use super::super::cell::measure::UNSTOPPED;
    use super::super::cell::units::{Live, unit_name};
    use super::super::io2::tenure_tests::{acquired_once_free, lifecycle_once_free};
    use super::commands::{unused, wiped};
    let _live = crate::bind::fixture::Live::enter();
    let cycle = custody::Cycle::new();
    let (base, dir) = (cycle.base(), cycle.state.as_path());
    let mappings = std::fs::read(dir.join("mappings")).unwrap();
    std::fs::remove_file(dir.join("mappings")).unwrap();
    std::fs::write(dir.join("authority"), b"the local record").unwrap();
    std::fs::write(dir.join("cell-writes"), b"a writes record").unwrap();
    std::fs::create_dir(dir.join("soak-store")).unwrap();
    std::fs::write(dir.join("soak-store/watermark"), b"7").unwrap();
    let outside = cycle.root.join("workload.json");
    std::os::unix::fs::symlink(&outside, dir.join("linked")).unwrap();
    drop(lifecycle(dir).unwrap());
    drop(OwnerLock::acquire(dir).unwrap());
    let held = std::fs::File::open(dir).unwrap();
    let listing = || {
        let mut entries: Vec<(String, Option<Vec<u8>>)> = (std::fs::read_dir(dir).unwrap())
            .map(|entry| {
                let entry = entry.unwrap();
                let bytes = (entry.file_type().unwrap().is_file())
                    .then(|| std::fs::read(entry.path()).unwrap());
                (entry.file_name().to_string_lossy().into_owned(), bytes)
            })
            .collect();
        entries.sort();
        entries
    };
    let idle = || Shown(Ok(Vec::new()));
    let boot = Some(FIRST_BOOT);
    let refused = |units: &mut Shown, boot: Option<&str>| {
        let before = listing();
        let why = unused(&held, &base, units, boot).err();
        let mut out = Vec::new();
        assert_eq!(wiped(&held, &base, units, boot, &mut out), 1, "{why:?}");
        assert!(out.is_empty(), "{why:?}: no line");
        assert_eq!(listing(), before, "{why:?}: every entry left");
        why.expect("a reason")
    };

    let owner = acquired_once_free(dir).unwrap();
    let why = refused(&mut idle(), boot);
    assert!(why.starts_with("the owner lock: WouldBlock: "), "{why}");
    drop(owner);

    let unit = unit_name(&base, 1);
    let live = Live {
        unit: unit.clone(),
        state: Some("active".to_owned()),
        named: true,
    };
    let why = refused(&mut Shown(Ok(vec![live])), boot);
    assert_eq!(
        why,
        format!("the unit {unit} in state active is still active")
    );
    let why = refused(&mut Shown(Err("systemctl answered 1".to_owned())), boot);
    let unread = format!(
        "the units of {}-{}- are unread: systemctl answered 1",
        base.run, base.cycle
    );
    assert_eq!(why, unread);

    let start = lifecycle_once_free(dir).unwrap();
    let why = refused(&mut idle(), boot);
    assert_eq!(why, format!("the lifecycle lock is held: {BUSY}"));
    drop(start);

    std::fs::write(dir.join("mappings"), &mappings).unwrap();
    let why = refused(&mut idle(), boot);
    assert!(why.starts_with("a mappings record stands, "), "{why}");
    std::fs::remove_file(dir.join("mappings")).unwrap();

    std::fs::write(dir.join(UNSTOPPED), FIRST_BOOT).unwrap();
    let why = refused(&mut idle(), boot);
    assert!(why.starts_with("a custody mark stands: "), "{why}");
    let why = refused(&mut idle(), None);
    assert_eq!(why, "the host's boot id is unreadable");

    std::fs::write(dir.join(UNSTOPPED), SECOND_BOOT).unwrap();
    let before = listing().len();
    let mut out = Vec::new();
    assert_eq!(wiped(&held, &base, &mut idle(), boot, &mut out), 0);
    let names: Vec<String> = listing().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, [OWNER_LOCK, LIFECYCLE]);
    let line = format!(
        "\nWIPED {{\"kept\":[\"{LIFECYCLE}\",\"{OWNER_LOCK}\",\"cell-node.lock\"],\"removed\":{}}}\n",
        before - 2
    );
    assert_eq!(String::from_utf8(out).unwrap(), line);
    assert!(outside.is_file(), "a link's target stays");
    drop(lifecycle_once_free(dir).unwrap());
    drop(acquired_once_free(dir).unwrap());
}

/// What stands at one name of a made state directory: a regular file's bytes, a directory, or a link's target.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Standing {
    File(Vec<u8>),
    Directory,
    Link(std::path::PathBuf),
}

/// The entries of a made state directory in the order of their names, each with what stands at its name.
type Listing = Vec<(String, Standing)>;

/// The entries of `dir` in the order of their names, each with what stands at its name.
fn standing(dir: &std::path::Path) -> Listing {
    let mut entries: Listing = (std::fs::read_dir(dir).unwrap())
        .map(|entry| {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            let stands = match (kind.is_dir(), kind.is_symlink()) {
                (true, _) => Standing::Directory,
                (_, true) => Standing::Link(std::fs::read_link(entry.path()).unwrap()),
                _ => Standing::File(std::fs::read(entry.path()).unwrap()),
            };
            (entry.file_name().to_string_lossy().into_owned(), stands)
        })
        .collect();
    entries.sort();
    entries
}

/// One wipe in the boot `FIRST_BOOT` of a made state directory: what the directory held ahead of the wipe, what
/// the wipe's one run returned, its output, and what the directory holds directly behind it.
struct Wipe {
    before: Listing,
    told: Result<(), String>,
    out: String,
    behind: Listing,
}

impl Wipe {
    /// Wipes a state directory that holds `planted` beside a host-local record and the two lock files a wipe
    /// takes. No command holds either lock and no unit is active, so the wipe's answer is the one of its looks
    /// at the directory's entries. The cycle's mappings record is removed ahead of `planted`.
    fn beside(planted: &[(&str, Standing)]) -> Self {
        Self::over(planted, &[])
    }

    /// [`Self::beside`], with `staged` planted behind the creation of the two lock files and ahead of the
    /// listing. The wipe's run is the one call behind `staged` that takes the two locks, so its taking of the
    /// owner lock is the first behind them, and the line it returns is the one that the wipe tells.
    fn over(planted: &[(&str, Standing)], staged: &[(&str, Standing)]) -> Self {
        let mut out = Vec::new();
        let (before, told, behind) = Self::run(planted, staged, &mut out);
        Self {
            before,
            told,
            out: String::from_utf8(out).unwrap(),
            behind,
        }
    }

    /// The run of [`Self::over`] with `out` as the wipe's standard output: the listing ahead of the wipe, what
    /// the wipe's one run returned, and the listing directly behind it.
    fn run(
        planted: &[(&str, Standing)],
        staged: &[(&str, Standing)],
        out: &mut impl std::io::Write,
    ) -> (Listing, Result<(), String>, Listing) {
        use super::super::cell::binding::OwnerLock;
        use super::super::cell::commands::lifecycle;
        use super::commands::wipe_run;
        let _live = crate::bind::fixture::Live::enter();
        let cycle = custody::Cycle::new();
        let (base, dir) = (cycle.base(), cycle.state.as_path());
        std::fs::remove_file(dir.join("mappings")).unwrap();
        std::fs::write(dir.join("authority"), b"the local record").unwrap();
        let plant = |entries: &[(&str, Standing)]| {
            for (name, stands) in entries {
                let path = dir.join(name);
                match stands {
                    Standing::File(bytes) => std::fs::write(path, bytes).unwrap(),
                    Standing::Directory => std::fs::create_dir(path).unwrap(),
                    Standing::Link(target) => std::os::unix::fs::symlink(target, path).unwrap(),
                }
            }
        };
        plant(planted);
        drop(lifecycle(dir).unwrap());
        drop(OwnerLock::acquire(dir).unwrap());
        plant(staged);
        let held = std::fs::File::open(dir).unwrap();
        let before = standing(dir);
        let mut idle = Shown(Ok(Vec::new()));
        let boot = Some(FIRST_BOOT);
        let told = wipe_run(&held, &base, &mut idle, boot, out);
        (before, told, standing(dir))
    }

    /// The names the directory holds behind the wipe.
    fn left(&self) -> Vec<&str> {
        (self.behind.iter().map(|(name, _)| name.as_str())).collect()
    }

    /// The wipe told one line, on which `wiped` ends with 1: `wipe removed nothing: ` and a reason that opens
    /// with `reason`. It printed no line and left `left`.
    fn kept(&self, reason: &str, left: &[(String, Standing)]) {
        let Err(told) = &self.told else {
            panic!("{reason}: the wipe passed and left {:?}", self.left());
        };
        let named = format!("wipe removed nothing: {reason}");
        assert!(told.starts_with(&named), "{told}: {named}");
        assert_eq!(self.out, "", "{told}: no line");
        assert_eq!(self.behind, left, "{told}: the entries left");
    }

    /// The wipe told its refusal over a custody mark, by a reason that opens with `entry`, printed no line and
    /// left every entry as it stood.
    fn refused(&self, entry: &str) {
        self.kept(&format!("a custody mark stands: {entry}"), &self.before);
    }

    /// The wipe told no line, on which `wiped` ends with 0, left the two lock files alone and printed the count
    /// of every other entry.
    fn removed(&self) {
        use super::super::cell::commands::LIFECYCLE;
        use super::super::cell::exercise::OWNER_LOCK;
        assert_eq!(self.told, Ok(()), "the wipe left {:?}", self.left());
        assert_eq!(self.left(), [OWNER_LOCK, LIFECYCLE]);
        let line = format!(
            "\nWIPED {{\"kept\":[\"{LIFECYCLE}\",\"{OWNER_LOCK}\",\"cell-node.lock\"],\"removed\":{}}}\n",
            self.before.len() - 2
        );
        assert_eq!(self.out, line);
    }
}

/// A removal that ends between its rename and its unlink leaves the mark at its process's name. A wipe that
/// removed such a mark of the running boot would open the directory to a start in a boot whose stop was never
/// proven, so the wipe refuses beside it, also where every other mark of the directory is stale. The first
/// row's name is the one that a removal of this process renames the mark to.
#[test]
fn a_wipe_removes_nothing_beside_a_mark_of_this_boot_at_an_aside_name() {
    use super::super::cell::measure::UNSTOPPED;
    let own = state::aside_name(UNSTOPPED);
    let aside = "cell-unstopped.41.aside";
    let current = || Standing::File(FIRST_BOOT.into());
    let stale = || Standing::File(SECOND_BOOT.into());
    let beside_stale_marks = vec![
        (aside, current()),
        ("cell-unstopped.42.aside", stale()),
        (UNSTOPPED, stale()),
    ];
    let rows = [
        (vec![(own.as_str(), current())], own.as_str()),
        (vec![(aside, current())], aside),
        (beside_stale_marks, aside),
    ];
    for (planted, entry) in rows {
        Wipe::beside(&planted).refused(&format!("{entry} holds this boot's id"));
    }
}

/// The wipe takes a name as an aside name of the mark where an owner's admission does: in any ASCII case, and
/// with a process's number above 0 between the mark's name and the suffix. An entry whose name only opens with
/// the mark's name is removed with the rest, whatever it holds.
#[test]
fn a_wipe_reads_an_aside_name_of_the_mark_as_an_owner_s_admission_does() {
    let current = || Standing::File(FIRST_BOOT.into());
    let cased = "Cell-Unstopped.41.ASIDE";
    Wipe::beside(&[(cased, current())]).refused(&format!("{cased} holds this boot's id"));
    let others = [
        ("cell-unstopped.0.aside", current()),
        ("cell-unstopped.tmp", current()),
    ];
    Wipe::beside(&others).removed();
}

/// A mark of an earlier boot at an aside name is stale as one at the mark's own name is: the wipe removes it
/// with the other entries and counts it.
#[test]
fn a_wipe_removes_and_counts_a_mark_of_an_earlier_boot_at_an_aside_name() {
    let stale = Standing::File(SECOND_BOOT.into());
    Wipe::beside(&[("cell-unstopped.41.aside", stale)]).removed();
}

/// An entry at an aside name that does not read as a file, or that holds no boot's id, shows no earlier boot, so
/// the wipe refuses beside it as beside such an entry at the mark's own name. The link's target holds an earlier
/// boot's id: the entry is judged as it stands at its name.
#[test]
fn a_wipe_removes_nothing_beside_an_entry_at_an_aside_name_that_is_unread_or_holds_no_boot_s_id() {
    let aside = "cell-unstopped.41.aside";
    let (unread, unformed) = (
        format!("{aside}: read: "),
        format!("{aside} holds no boot's id"),
    );
    let linked = vec![
        ("earlier", Standing::File(SECOND_BOOT.into())),
        (aside, Standing::Link("earlier".into())),
    ];
    let rows = [
        (vec![(aside, Standing::Directory)], &unread),
        (linked, &unread),
        (vec![(aside, Standing::File(Vec::new()))], &unformed),
        (
            vec![(aside, Standing::File(b"no boot's id".to_vec()))],
            &unformed,
        ),
    ];
    for (planted, reason) in rows {
        Wipe::beside(&planted).refused(reason);
    }
}

/// The wipe judges a custody mark by an owner's admission, so it refuses where that judgment cannot be made:
/// beside a mark of an earlier boot whose mount does not read, at the mark's own name and at an aside name,
/// and in a directory that does not list for the aside names. The units' hook scripts each failure under the
/// wipe's two locks, and the judgment of the wipe's one run spends it.
#[test]
fn a_wipe_removes_nothing_where_an_owner_s_admission_cannot_judge_a_mark_of_an_earlier_boot() {
    use super::super::cell::measure::UNSTOPPED;
    use crate::bind::{INTERRUPTED, OPEN_RETRIES, UNREAD};
    let aside = "cell-unstopped.41.aside";
    let unread =
        |entry: &str| format!("{entry}: read: the mount of the file {entry} or of its directory");
    let rows: [(&str, fn(), String); 3] = [
        (UNSTOPPED, || UNREAD.set(Some(libc::EIO)), unread(UNSTOPPED)),
        (aside, || UNREAD.set(Some(libc::EIO)), unread(aside)),
        (
            UNSTOPPED,
            || INTERRUPTED.set(OPEN_RETRIES + 1),
            format!("{UNSTOPPED}: listing: "),
        ),
    ];
    for (name, scripted, reason) in rows {
        UNDER_THE_HOLDS.set(Some(Box::new(scripted)));
        let wipe = Wipe::beside(&[(name, Standing::File(SECOND_BOOT.into()))]);
        drop(UNDER_THE_HOLDS.take());
        let left = (UNREAD.take(), INTERRUPTED.replace(0));
        wipe.refused(&reason);
        assert_eq!(
            left,
            (None, 0),
            "{reason}: the judgment spent the scripted failure"
        );
    }
}

/// A discard parks the mappings record at `cell-discard`, and the owner lock's acquisition returns it to the
/// mappings name only where it decodes. An entry that stays there can be the record of a device the host still
/// holds bound, so the wipe refuses beside any entry at that name: a file that decodes as no record, a link,
/// which is judged as it stands at the name, and a directory. There it tells a sentence of its own, whole, and
/// no word of the cell's refusal, which tells its reader to move the entry and to run the command again. Each
/// entry is planted at the literal name behind the creation of the lock files, so the wipe's own taking of the
/// owner lock is the first behind it: that taking leaves an entry which decodes as no record as it stood,
/// bytes and all, and returns a parked record that decodes to the mappings name, where the wipe refuses
/// beside it. Beside a record at `mappings` and an entry at `cell-discard` the wipe names the record: its look
/// at `mappings` stands first.
#[test]
fn a_wipe_removes_nothing_beside_an_entry_at_cell_discard() {
    let sentence = "an entry stands at cell-discard, so the device of an earlier cycle is not confirmed handed \
                    back: the entry is evidence of that cycle's binding and is kept; the cell's stop confirms \
                    nothing beside it, since with no mappings record it ends with 1 or 2 there and never \
                    with 0, whatever its read of the volume's block node gives, so the handback is read on \
                    the host ahead of a retry and ahead of a detach of the volume: the volume's controller \
                    stands on the kernel's nvme driver and the volume's block node reads its serial; behind \
                    that reading alone, and with no command of the cell running, the operator sets the \
                    entry aside at a free name outside the state directory and keeps it";
    let undecoded = || Standing::File(b"no mappings record".to_vec());
    let rows = [
        undecoded(),
        Standing::Link("absent".into()),
        Standing::Directory,
    ];
    for stands in rows {
        let wipe = Wipe::over(&[], &[("cell-discard", stands)]);
        wipe.kept(sentence, &wipe.before);
        let told = format!("wipe removed nothing: {sentence}");
        assert_eq!(wipe.told, Err(told), "the wipe's sentence, whole");
    }
    let record = std::fs::read(custody::Cycle::new().state.join("mappings")).unwrap();
    let both = [
        ("mappings", Standing::File(record.clone())),
        ("cell-discard", undecoded()),
    ];
    let wipe = Wipe::over(&[], &both);
    wipe.kept("a mappings record stands, ", &wipe.before);
    let parked = ("cell-discard".to_owned(), Standing::File(record.clone()));
    let wipe = Wipe::over(&[], &[("cell-discard", parked.1.clone())]);
    assert!(
        wipe.before.contains(&parked) && !wipe.before.iter().any(|(name, _)| name == "mappings"),
        "premise: the record stood parked ahead of the wipe: {:?}",
        wipe.before
    );
    let mut returned: Vec<_> = (wipe.before.iter())
        .filter(|entry| **entry != parked)
        .cloned()
        .collect();
    returned.push(("mappings".to_owned(), Standing::File(record)));
    returned.sort();
    wipe.kept("a mappings record stands, ", &returned);
}

/// The wipe's reason for a refusal of the cell's look at `cell-discard` keeps the cell's words where the name
/// does not read, and is the wipe's own sentence, with no word of the cell's refusal, beside an entry. The case
/// holds the words for each refusal; it does not show that a lookup which fails reaches them.
#[test]
fn a_wipe_keeps_the_cell_s_words_for_a_cell_discard_name_that_does_not_read() {
    use super::commands::discard_reason;
    let unread = "cell-discard is unread: PermissionDenied";
    assert_eq!(
        discard_reason(unread),
        format!("the mappings file: {unread}")
    );
    let held = discard_reason("cell-discard holds an entry: the cell's words for its reader");
    assert!(
        held.starts_with("an entry stands at cell-discard, so "),
        "{held}"
    );
    assert!(!held.contains("the cell's words for its reader"), "{held}");
}

/// A wipe that passes every check and whose line does not print tells so behind its removal: the directory
/// holds its two lock files alone, and the line names the write's error and says that the directory is wiped.
#[test]
fn a_wipe_whose_line_does_not_print_tells_that_the_state_directory_is_wiped() {
    use super::super::cell::commands::LIFECYCLE;
    use super::super::cell::exercise::OWNER_LOCK;
    struct Closed;
    impl std::io::Write for Closed {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let (before, told, behind) = Wipe::run(&[], &[], &mut Closed);
    assert!(
        before.iter().any(|(name, _)| name == "authority"),
        "premise: an entry for the wipe to remove: {before:?}"
    );
    let line = "standard output: BrokenPipe; the state directory is wiped";
    assert_eq!(told, Err(line.to_owned()));
    let left: Vec<_> = behind.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(left, [OWNER_LOCK, LIFECYCLE]);
}

/// Each taking of the owner lock sweeps the staging files of an owner's records ahead of the checks of the
/// command that takes it, and the wipe's taking is one. The staging entries are planted behind the creation of
/// the lock files, so the wipe's taking is the first behind them: an empty file, which the sweep takes, and a
/// directory, which it keeps. Beside a mark that refuses the wipe, the swept file is the one entry that left the
/// directory, and no line counts it. Beside a stale mark the wipe passes, and its count holds the swept file
/// once and the kept directory once, with the other entries its own removal took. Three further wipes pass over
/// other stagings: the swept file alone, where the sweep's report holds no line of a kept entry, so a count of
/// the kept lines reads one short; two files that the sweep takes, where a count of one for any removed line
/// reads one short; and the kept directory alone, where a count of one for any report reads one over.
#[test]
fn a_wipe_s_taking_of_the_owner_lock_sweeps_a_staging_file_and_its_count_holds_the_file() {
    let (aside, staging) = ("cell-unstopped.41.aside", "mappings.tmp");
    let staged = [
        (staging, Standing::File(Vec::new())),
        ("authority.tmp", Standing::Directory),
    ];
    let wipe = Wipe::over(&[(aside, Standing::File(FIRST_BOOT.into()))], &staged);
    let (swept, left): (Vec<_>, Vec<_>) =
        (wipe.before.iter().cloned()).partition(|(name, _)| name == staging);
    assert_eq!(
        swept.len(),
        1,
        "premise: the staging file stood ahead of the wipe"
    );
    wipe.kept(
        &format!("a custody mark stands: {aside} holds this boot's id"),
        &left,
    );
    let two_files = [
        (staging, Standing::File(Vec::new())),
        ("authority.tmp", Standing::File(Vec::new())),
    ];
    for staged in [&staged[..], &staged[..1], &two_files[..], &staged[1..]] {
        Wipe::over(&[(aside, Standing::File(SECOND_BOOT.into()))], staged).removed();
    }
}

/// The wipe's refusal beside an entry at the mark's own name is the one an owner's admission gives, which opens
/// with the entry's name: for a mark of this boot, for bytes that are no boot's id, and for an entry that does
/// not read as a regular file. The link's target holds an earlier boot's id: the entry is judged as it stands
/// at its name.
#[test]
fn a_wipe_names_an_entry_at_the_mark_s_own_name_by_the_refusal_of_an_owner_s_admission() {
    use super::super::cell::measure::UNSTOPPED;
    let unread = format!("{UNSTOPPED}: read: ");
    let linked = vec![
        ("earlier", Standing::File(SECOND_BOOT.into())),
        (UNSTOPPED, Standing::Link("earlier".into())),
    ];
    let rows = [
        (
            vec![(UNSTOPPED, Standing::File(FIRST_BOOT.into()))],
            format!("{UNSTOPPED} holds this boot's id"),
        ),
        (
            vec![(UNSTOPPED, Standing::File(b"no boot's id".to_vec()))],
            format!("{UNSTOPPED} holds no boot's id; "),
        ),
        (vec![(UNSTOPPED, Standing::Directory)], unread.clone()),
        (linked, unread),
    ];
    for (planted, reason) in rows {
        Wipe::beside(&planted).refused(&reason);
    }
}

#[test]
fn a_released_lifecycle_lock_that_a_copy_of_its_descriptor_keeps_for_300_ms_reads_held_once_and_free_asked_again()
 {
    use super::super::cell::commands::lifecycle;
    use super::super::io2::tenure_tests::lifecycle_once_free;
    let cycle = custody::Cycle::new();
    let dir = cycle.state.as_path();
    let held = lifecycle(dir).unwrap();
    let copy = held.try_clone().unwrap();
    drop(held);
    let plain = lifecycle(dir).map(drop).map_err(|error| error.kind());
    assert_eq!(
        plain,
        Err(std::io::ErrorKind::WouldBlock),
        "the copy of the released lock's descriptor keeps the lock"
    );
    let keeper = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        drop(copy);
    });
    let asked = lifecycle_once_free(dir)
        .map(drop)
        .map_err(|error| error.kind());
    keeper.join().unwrap();
    assert_eq!(asked, Ok(()), "asked again until the copy is closed");
}

/// For pipe input, `noted` returns `Err(UnexpectedEof)` when the pipe is empty and all writers have closed.
fn noted(notes: &mut impl std::io::Read) -> Result<char, std::io::ErrorKind> {
    let mut note = [0];
    notes.read_exact(&mut note).map_err(|error| error.kind())?;
    Ok(char::from(note[0]))
}

/// The wipe case runs with a hook under the holds of its last wipe, the last of the `READS` reads of its units.
/// The hook starts a thread that waits for the quiet guard and then spawns a child, which stops at a `pre_exec`
/// hook, after its fork and before its `execve`. The pipe carries `w` each time the thread's wait finds a
/// membership live and `c` from the child at its hook, and the hook returns with the first of the two. A child
/// cloned under the wipe's holds keeps the state directory's locked description until it executes, so the wipe
/// case's next take of the lifecycle lock reads `WouldBlock` and the case fails at that take. A spawn that waits
/// for the wipe case's membership clones its child behind the case's last hold, and the case passes.
#[test]
fn a_child_spawned_beside_the_wipe_case_s_last_wipe_is_cloned_behind_the_case() {
    const READS: usize = 11;
    let case = concat!(
        "storage::device::spdk::hardware_tests::gated::commands_tests::",
        "a_child_spawned_beside_the_wipe_case_s_last_wipe_is_cloned_behind_the_case",
    );
    crate::exact_child::run(case, Duration::from_secs(120), || {
        use std::io::Write;
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        let (notes, note) = std::io::pipe().unwrap();
        let (gate, mut go) = std::io::pipe().unwrap();
        let (note_fd, gate_fd, go_fd) = (note.as_raw_fd(), gate.as_raw_fd(), go.as_raw_fd());
        let mut command = std::process::Command::new("true");
        // SAFETY: the hook runs in the forked child ahead of its `execve`. `close`, `write` and `read` are
        // async-signal-safe. The hook writes from the static byte string `b"c"` and reads into a stack buffer,
        // on descriptors the child inherited; its error carries a raw number and allocates nothing. The
        // spawning thread holds `note` and `gate` open until `Command::spawn` returns, and this case keeps `go`
        // open until it has read the child's `c` note or unwinds, so each number names an open pipe end at the
        // fork. The hook closes its copy of the gate's write end first, so its read ends when this case drops
        // `go` with the gate unwritten.
        unsafe {
            command.pre_exec(move || {
                let mut byte = [0_u8];
                let let_go = libc::close(go_fd) == 0
                    && libc::write(note_fd, b"c".as_ptr().cast(), 1) == 1
                    && libc::read(gate_fd, byte.as_mut_ptr().cast(), 1) == 1;
                if let_go {
                    Ok(())
                } else {
                    Err(std::io::Error::from_raw_os_error(libc::ECANCELED))
                }
            });
        }
        let (reads, seen) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(None)));
        let (read, told) = (Rc::clone(&reads), Rc::clone(&seen));
        let mut start = Some((notes, note, gate, command));
        UNDER_THE_HOLDS.set(Some(Box::new(move || {
            read.set(read.get() + 1);
            let Some((mut notes, note, gate, mut command)) = start.take_if(|_| read.get() == READS)
            else {
                return;
            };
            let spawner = std::thread::spawn(move || {
                let expired = AtomicBool::new(false);
                let wait = Duration::from_secs(60);
                let quiet = crate::bind::fixture::quiet_noting(wait, &expired, || {
                    (&note).write_all(b"w").unwrap();
                });
                let child = command.spawn();
                drop((quiet, note, gate));
                child
            });
            told.set(Some((noted(&mut notes), notes, spawner)));
        })));
        a_wipe_removes_nothing_beside_a_holder_a_unit_a_mappings_record_or_a_custody_mark_of_this_boot();
        drop(UNDER_THE_HOLDS.take());
        let Some((under_the_holds, mut notes, spawner)) = seen.take() else {
            panic!(
                "premise: the wipe case reads its units {READS} times, the last under its wipe: {} reads",
                reads.get()
            );
        };
        let mut last = under_the_holds;
        while last == Ok('w') {
            last = noted(&mut notes);
        }
        let let_go = go.write_all(b"g").map_err(|error| error.kind());
        drop(go);
        let exited = match spawner.join() {
            Ok(spawned) => spawned
                .and_then(|mut child| child.wait())
                .map_err(|error| error.to_string()),
            Err(_) => Err("the spawning thread panicked".to_owned()),
        };
        assert_eq!(
            reads.get(),
            READS,
            "premise: the hook ran under the wipe case's last read of its units"
        );
        assert!(
            exited.as_ref().is_ok_and(|status| status.success()),
            "the spawn's child runs `true` once let go: {exited:?}, behind notes that end in {last:?} and a gate \
             write of {let_go:?}"
        );
        assert_eq!(
            under_the_holds,
            Ok('w'),
            "the spawn waits for the wipe case to end, where `c` is a child cloned under the holds of its wipe"
        );
    });
}

pub(super) struct Lingering {
    pub(super) ran: Vec<Vec<String>>,
    pub(super) stopped: Vec<String>,
    pub(super) unit: String,
}

impl super::super::cell::units::Units for Lingering {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<super::super::cell::units::Live>, String> {
        let live = (!self.ran.is_empty() && !self.stopped.contains(&self.unit)).then(|| {
            super::super::cell::units::Live {
                unit: self.unit.clone(),
                state: Some("active".to_owned()),
                named: true,
            }
        });
        Ok(live.into_iter().collect())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<super::super::cell::units::Stopped, String> {
        self.stopped.push(unit.to_owned());
        Ok(super::super::cell::units::Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

impl super::super::cell::units::Runner for Lingering {
    fn run(&mut self, words: &[String]) -> Result<(), super::super::cell::units::Unlaunched> {
        self.ran.push(words.to_vec());
        Ok(())
    }

    fn deadline(&self) -> Result<u64, String> {
        Ok(5_000_000)
    }

    fn shows(
        &mut self,
        unit: &str,
        _: &std::path::Path,
        _: u64,
        _: Option<&super::super::cell::inputs::Launch>,
    ) -> Result<bool, String> {
        Ok(unit == self.unit)
    }
}

#[test]
fn a_gated_start_whose_owner_leaves_no_open_record_by_its_limit_stops_the_unit_and_releases() {
    let cycle = custody::Cycle::new();
    let base = cycle.base();
    let binder = super::commands::Cased(
        super::super::cell::binding::Binder::new(cycle.host.clone(), cycle.state.clone()),
        super::instants::Given::default(),
    );
    let unit = super::super::cell::units::unit_name(&base, 1);
    let mut units = Lingering {
        ran: Vec::new(),
        stopped: Vec::new(),
        unit: unit.clone(),
    };
    let now = Cell::new(0_u64);
    let clock = || {
        now.set(now.get() + 1_000_000);
        Some(now.get())
    };
    let (released, mut out) = (Cell::new(0), Vec::new());
    let digest = super::super::cell::tools::sha256_of(custody::WORKLOAD);
    let unopened = super::super::cell::commands::submitted(
        &cycle.var(),
        &binder,
        (&base, 1, "/usr/bin/true", &digest),
        &mut units,
        &clock,
        |opened| super::super::cell::commands::opened_by(opened, &mut out),
        |_| {
            released.set(released.get() + 1);
            true
        },
    );
    let reasons = unopened.clone().unwrap_err();
    assert!(
        reasons
            .iter()
            .any(|why| why.contains("did not stand inside the limit")),
        "{reasons:?}"
    );
    assert_eq!(super::super::cell::commands::exit_told(unopened), 1);
    assert_eq!((released.get(), &units.stopped[..]), (1, &[unit][..]));
    let words = &units.ran[0];
    let exact = words.iter().position(|word| word == "--exact").unwrap();
    assert_eq!(words[exact + 1], super::commands::OWNER_CASE, "{words:?}");
    assert_eq!(
        words[exact + 1],
        "storage::device::spdk::hardware_tests::gated::commands::owner",
        "the unit runs the gated owner's case"
    );
    assert!(out.is_empty(), "no OPEN line");
}

fn gated_started(
    cycle: &custody::Cycle,
    host: &super::super::cell::binding::Host,
) -> (i32, u32, u32) {
    let (launched, made) = (Cell::new(0), Cell::new(0));
    let started = super::commands::start_under(
        &cycle.var(),
        (super::super::cell::commands::own_euid(), (0, host)),
        |_| {
            made.set(made.get() + 1);
            Lingering {
                ran: Vec::new(),
                stopped: Vec::new(),
                unit: String::new(),
            }
        },
        |_, _, _, _, binder, _| {
            launched.set(launched.get() + 1);
            assert_eq!(binder.case(), super::commands::OWNER_CASE);
            7
        },
    );
    (started, made.get(), launched.get())
}

#[test]
fn a_gated_start_exits_2_ahead_of_its_launch_where_the_sizing_refuses_the_workload() {
    let host = super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the start's rows need the host's PID namespace");
        return;
    }
    let mut cycle = custody::Cycle::new();
    cycle.manifested();
    let large = String::from_utf8(custody::WORKLOAD.to_vec())
        .unwrap()
        .replace("200000", "300000");
    let short = String::from_utf8(custody::WORKLOAD.to_vec())
        .unwrap()
        .replace("[4096, 200000]", "[4, 200000]")
        .replace("[64, 256]", "[0, 256]");
    let of_bytes = |bytes: &str| {
        String::from_utf8(custody::WORKLOAD.to_vec())
            .unwrap()
            .replace("[4096, 200000]", &format!("[{bytes}, 200000]"))
            .replace("[64, 256]", "[0, 256]")
    };
    let rows = [
        ("keys 8", Some("8"), None, None, 7),
        ("the default key count", None, None, None, 2),
        (
            "a class past one extent's payload",
            Some("8"),
            Some(large),
            None,
            2,
        ),
        ("a class under eight bytes", Some("8"), Some(short), None, 2),
        (
            "a class of seven bytes",
            Some("8"),
            Some(of_bytes("7")),
            None,
            2,
        ),
        (
            "a class of eight bytes",
            Some("8"),
            Some(of_bytes("8")),
            None,
            7,
        ),
        ("a stream of two rounds", Some("8"), None, Some("2"), 7),
        (
            "a stream of a thousand rounds",
            Some("8"),
            None,
            Some("1000"),
            2,
        ),
    ];
    for (row, keys, workload, rounds, exit) in rows {
        match keys {
            Some(keys) => cycle
                .vars
                .insert("KESTRIKE_CELL_KEYS".to_owned(), keys.to_owned()),
            None => cycle.vars.remove("KESTRIKE_CELL_KEYS"),
        };
        let stream = [
            ("INSTANT", rounds.map(|_| "streaming")),
            ("STREAM_ROUNDS", rounds),
        ];
        for (short, value) in stream {
            let name = format!("KESTRIKE_CELL_{short}");
            match value {
                Some(value) => cycle.vars.insert(name, value.to_owned()),
                None => cycle.vars.remove(&name),
            };
        }
        let text =
            workload.unwrap_or_else(|| String::from_utf8(custody::WORKLOAD.to_vec()).unwrap());
        std::fs::write(cycle.root.join("workload.json"), text).unwrap();
        assert_eq!(
            gated_started(&cycle, &host),
            (exit, 1, u32::from(exit == 7)),
            "{row}: start's own checks pass ahead of the sizing"
        );
        let exercise = super::super::cell::exercise::Exercise::read(&cycle.var()).unwrap();
        let digest =
            super::super::cell::tools::sha256_of(&std::fs::read(&exercise.workload).unwrap());
        let crash = super::instants::Given::read(&cycle.var()).unwrap();
        assert_eq!(
            crash.instant.map(|instant| (instant.word(), crash.rounds)),
            rounds.map(|rounds| ("streaming", rounds.parse().unwrap())),
            "{row}: the start is given the row's stream"
        );
        let carried = super::commands::carried(&exercise, &digest, &crash, None);
        match exit {
            7 => assert!(carried.is_ok(), "{row}: {carried:?}"),
            _ => {
                let refused = carried.unwrap_err();
                assert!(refused.starts_with("the sizing: "), "{row}: {refused}");
            }
        }
        let changed =
            super::commands::carried(&exercise, &"00".repeat(32), &crash, None).unwrap_err();
        assert_eq!(
            changed, "KESTRIKE_CELL_WORKLOAD: the workload changed behind its first read",
            "{row}: a workload of another digest than the command's first read"
        );
    }
}

#[test]
fn each_gated_start_reads_its_common_variables_and_its_takeover_s_words_once_on_every_host() {
    use super::super::cell::binding::Manifest;
    use super::super::cell::commands::{Var, own_euid, unit_env};
    use super::super::cell::exercise::Exercise;
    use std::collections::HashMap;
    type Start = fn(Var<'_>) -> i32;
    let mut cycle = custody::Cycle::new();
    cycle.manifested();
    let exercise = Exercise::read(&cycle.var()).unwrap();
    let held = std::fs::File::open(&cycle.state).unwrap();
    let manifest = Manifest::read(&exercise.base.wc_manifest, own_euid()).unwrap();
    let binder = super::super::cell::binding::Binder::new(cycle.host.clone(), cycle.state.clone());
    let owner = super::commands::Cased(binder, super::instants::Given::default());
    let named = |short: &str| format!("KESTRIKE_CELL_{short}");
    let (event, successor) = (named("EVENT"), named(super::returned::SUCCESSOR));
    let takeover = super::successor_tests::STATED.map(|(short, _)| named(short));
    let words = super::successor_tests::STATED.map(|(short, word)| (named(short), word.to_owned()));
    cycle.vars.extend(words);
    cycle.vars.extend([
        (event.clone(), "no such event".to_owned()),
        (named(super::returned::AT), "1073741824".to_owned()),
        (successor.clone(), "/absent/record".to_owned()),
    ]);
    let given = cycle.var();
    let set = unit_env(&|_| Some("set".into()), 1, "digest");
    let common: Vec<String> = (set.into_iter())
        .filter(|(_, value)| value == "set")
        .map(|(name, _)| name)
        .collect();
    assert_eq!(common.len(), 10, "premise: {common:?}");
    let asked = RefCell::new(HashMap::<String, u32>::new());
    let changing = |name: &str| -> Option<std::ffi::OsString> {
        let mut asked = asked.borrow_mut();
        let count = asked.entry(name.to_owned()).or_default();
        *count += 1;
        match *count > 1 && common.iter().chain(&takeover).any(|held| held == name) {
            true => Some("a later reading".into()),
            false => given(name),
        }
    };
    let counts = |row: &str, takes: bool, last: Option<&String>| {
        let counted = asked.take();
        let of = |names: &[String]| -> Vec<_> {
            names
                .iter()
                .map(|name| counted.get(name).copied())
                .collect()
        };
        assert_eq!(of(&common), [Some(1); 10], "{row}: {counted:?}");
        assert_eq!(of(&takeover), [takes.then_some(1); 5], "{row}: {counted:?}");
        let ended = last.is_none_or(|last| counted.contains_key(last));
        assert!(ended, "{row} ended ahead of {last:?}: {counted:?}");
    };
    let exit = super::commands::hosted_over(
        &changing,
        |var, _, launch| {
            assert_eq!(unit_env(var, 1, "digest"), unit_env(&given, 1, "digest"));
            launch(&exercise, &held, &manifest, &mut (), &owner, "digest")
        },
        &|var, _, _, _, (), _, _| {
            assert_eq!(unit_env(var, 1, "digest"), unit_env(&given, 1, "digest"));
            7
        },
    );
    assert_eq!(exit, 7, "the launch ran");
    counts("the launch", false, None);
    let crashed: Start =
        |var| super::commands::start_with(var, &|_, _, _, _| unreachable!("no owner is made"));
    let starts: [(&str, Start, bool, &String); 4] = [
        ("the gated start", crashed, false, &event),
        (
            "the returned owner's start",
            super::returned::start_command,
            false,
            &successor,
        ),
        (
            "the successor's start",
            super::successor::start_command,
            true,
            &event,
        ),
        (
            "the successor's restart",
            super::successor::restart_command,
            false,
            &event,
        ),
    ];
    let instant = named("INSTANT");
    let unnamed = |name: &str| {
        let read = changing(name);
        match name == instant {
            true => Some("no such instant".into()),
            false => read,
        }
    };
    for (row, start, takes, last) in starts {
        assert_eq!(start(&unnamed), 2, "{row}: the instant's word is refused");
        counts(row, takes, Some(&instant));
        assert_eq!(start(&changing), 2, "{row}: its last word is refused");
        counts(row, takes, Some(last));
    }
    let unactivated = |name: &str| match name {
        "KESTRIKE_CELL_FORMER_SESSION" => Some("2".into()),
        "KESTRIKE_CELL_INSTANT" => panic!("the start went on behind a session it refuses"),
        _ => given(name),
    };
    assert_eq!(super::successor::start_command(&unactivated), 2);
}

/// The changing reader returns a different value on a second lookup, so a reread at launch exposes a mismatch.
#[test]
fn an_admitted_network_disk_start_and_both_successor_starts_launch_on_the_one_reading_they_admitted()
 {
    use super::super::cell::commands::{Owner, own_euid, unit_env};
    use std::collections::HashMap;
    let forward = "        start_over(var, takes, caller, units, launch)\n";
    let successor = include_str!("successor.rs");
    assert_eq!(successor.matches(forward).count(), 1, "{forward}");
    let host = super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: an admitted start needs the host's PID namespace");
        return;
    }
    let mut cycle = custody::Cycle::new();
    cycle.manifested();
    let takeover = super::successor_tests::STATED
        .map(|(short, value)| (format!("KESTRIKE_CELL_{short}"), value.to_owned()));
    cycle.vars.extend(takeover.clone());
    let given = cycle.var();
    let common: Vec<(String, String)> = (unit_env(&given, 1, "digest").into_iter())
        .filter(|(name, value)| given(name).is_some_and(|word| word == value.as_str()))
        .collect();
    assert_eq!(common.len(), 10, "premise: {common:?}");
    let asked = RefCell::new(HashMap::<String, u32>::new());
    let counted = |name: &str| common.iter().chain(&takeover).any(|(held, _)| held == name);
    let changing = |name: &str| -> Option<std::ffi::OsString> {
        if !counted(name) {
            return given(name);
        }
        let mut asked = asked.borrow_mut();
        let count = asked.entry(name.to_owned()).or_default();
        *count += 1;
        match *count {
            1 => given(name),
            _ => Some("a later reading".into()),
        }
    };
    type Handed = (
        Vec<(String, String)>,
        Vec<(String, String)>,
        &'static str,
        Vec<String>,
    );
    let handed = RefCell::new(Vec::<Handed>::new());
    let recording: super::commands::Launched<'_, Lingering> =
        &|var, _, owner, (_, _, digest), _, _, _| {
            let unit: Vec<_> = unit_env(var, 1, digest);
            let unit = unit.into_iter().filter(|(name, _)| counted(name)).collect();
            let own = (owner.passed(), owner.case(), owner.read_names());
            handed.borrow_mut().push((unit, own.0, own.1, own.2));
            7
        };
    let caller = (own_euid(), (0, &host));
    let units = |_: &super::super::cell::inputs::Base| Lingering {
        ran: Vec::new(),
        stopped: Vec::new(),
        unit: String::new(),
    };
    let started = |succeeds: Option<bool>| {
        super::commands::hosted_over(
            &changing,
            |var, _, launch| match succeeds {
                None => super::commands::start_under(var, caller, units, launch),
                Some(takes) => super::successor::start_over(var, takes, caller, units, launch),
            },
            recording,
        )
    };
    let rows = [
        ("the network-disk start", None, super::commands::OWNER_CASE),
        (
            "the successor's start",
            Some(true),
            super::successor::OWNER_CASE,
        ),
        (
            "the successor's restart",
            Some(false),
            super::successor::RESTART_CASE,
        ),
    ];
    for (row, succeeds, runs) in rows {
        assert_eq!(started(succeeds), 7, "{row}: the start reached its launch");
        let [(unit, kind, case, read)] = handed.take().try_into().expect("one launch");
        assert_eq!(unit, common, "{row}: the unit's ten common values");
        assert_eq!(case, runs, "{row}: the owner's case that the unit runs");
        let listed = takeover.each_ref().map(|(name, _)| read.contains(name));
        assert_eq!(listed, [succeeds.is_some(); 5], "{row}: {read:?}");
        let words: Vec<_> = (kind.into_iter())
            .filter(|(name, _)| counted(name))
            .collect();
        let lookups = asked.take();
        let once = |held: &[(String, String)]| held.iter().all(|(name, _)| lookups[name] == 1);
        assert!(once(&common), "{row}: {lookups:?}");
        match succeeds == Some(true) {
            true => {
                assert_eq!(words, takeover, "{row}: the takeover's five words");
                assert!(once(&takeover), "{row}: {lookups:?}");
            }
            false => {
                assert_eq!(words, [], "{row}: no takeover word is handed on");
                assert_eq!(lookups.len(), 10, "{row}: {lookups:?}");
            }
        }
    }
}

/// A gated start refuses, ahead of its launch, a workload whose PUT width the tenure's arena cannot hold. The
/// tenure places the arena of the serial exercise shape at every width: 2 read operations at a read-ahead of 0
/// give `max(2 * 1, 4) + 4 = 8` read-response buffers and twice that, 16, receive-write buffers, and a width
/// needs its fill records and one. So a width of 15 starts on 16 of 16, 16 is the least width refused, at 17,
/// and 32 needs 33. A preflight that sizes the storage and reads no pool plan launches at 16 and at 32. The
/// owner's command runs the same preflight with its CPU pair, and refuses the same widths with the same line.
/// At 15, the greatest width that passes, the preflight hands on the file's width beside the pattern counted
/// from the shaped acts, where a handoff of the exercise shape's concurrency would hand on 1. The refusal's text
/// and the handoff are read on every host; the start's exit and its launches are read in the host's PID
/// namespace, which a start needs.
#[test]
fn a_gated_start_exits_2_ahead_of_its_launch_where_the_tenure_s_arena_cannot_hold_the_workload_s_put_width()
 {
    let host = super::super::cell::binding::Host::system();
    let hosted = host.in_initial_pid_namespace().ok() == Some(true);
    let cycle = custody::Cycle::new();
    if hosted {
        cycle.manifested();
    }
    let stated = String::from_utf8(custody::WORKLOAD.to_vec()).unwrap();
    let crash = super::instants::Given::default();
    let set = crate::storage::CpuSet::from_cpus(&[3, 7, 11]).unwrap();
    let pair = super::super::cell::owner::cpus_of(Ok(set), Ok(7)).unwrap();
    for (width, needed) in [(15, None), (16, Some(17)), (32, Some(33))] {
        let wide = stated.replace("\"concurrency\": 2,", &format!("\"concurrency\": {width},"));
        assert_ne!(wide, stated, "the fixture states a concurrency of 2");
        std::fs::write(cycle.root.join("workload.json"), &wide).unwrap();
        let exercise = super::super::cell::exercise::Exercise::read(&cycle.var()).unwrap();
        let digest = super::super::cell::tools::sha256_of(wide.as_bytes());
        let refused = needed.map(|needed: u32| {
            format!(
                "KESTRIKE_CELL_WORKLOAD: a PUT width of {width} (rates.concurrency): the arena's 16 \
                 receive-write buffers fall below the {needed} the storage's fills need; this command \
                 launches nothing and binds no device"
            )
        });
        assert_eq!(
            super::commands::ahead_of_launch(&exercise, &digest, &crash).err(),
            refused,
            "a width of {width}: the refusal the start prints ahead of its launch"
        );
        assert_eq!(
            super::commands::carried(&exercise, &digest, &crash, Some(pair)).err(),
            refused,
            "a width of {width}: the owner's form of the preflight, with its CPU pair"
        );
        if needed.is_none() {
            let (acts, _) = exercise.shaped(wide.as_bytes(), None).unwrap();
            assert_eq!(
                super::commands::carried(&exercise, &digest, &crash, None),
                Ok((super::commands::counted(&acts), width)),
                "a width of {width}: the preflight hands on the file's width beside the counted pattern"
            );
        }
        if hosted {
            let exit = if needed.is_some() { 2 } else { 7 };
            assert_eq!(
                gated_started(&cycle, &host),
                (exit, 1, u32::from(exit == 7)),
                "a width of {width}: the start's exit, its units and its launches"
            );
        }
    }
    if !hosted {
        eprintln!("skipped: the start's rows need the host's PID namespace");
    }
}

/// The gated owner's sizing check and storage build use the supplied CPU pair. In the `UNPAIRED` control, the fixture calls `sched_getaffinity`, which triggers `SIGSYS`.
#[test]
fn the_gated_owner_s_sizing_and_storage_plan_on_the_pair_they_are_given() {
    const CASE: &str = concat!(
        "storage::device::spdk::hardware_tests::gated::commands_tests::",
        "the_gated_owner_s_sizing_and_storage_plan_on_the_pair_they_are_given",
    );
    const UNPAIRED: &str = "KESTRIKE_CELL_CASE_UNPAIRED";
    const HELD: &str = "KESTRIKE_CELL_CASE_HELD_CYCLES";
    if crate::exact_child::is_child(CASE) {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `none` remains valid for the duration of `setrlimit`.
        let lowered = unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const none) };
        assert_eq!(lowered, 0, "{}", std::io::Error::last_os_error());
        let off: libc::c_ulong = 0;
        // SAFETY: `prctl` takes each operand after the option as a `c_ulong` value, and `PR_SET_DUMPABLE` sets this process's dumpable attribute.
        let cleared = unsafe { libc::prctl(libc::PR_SET_DUMPABLE, off, off, off, off) };
        assert_eq!(cleared, 0, "{}", std::io::Error::last_os_error());
        // SAFETY: `prctl` takes each operand after the option as a `c_ulong` value, and `PR_GET_DUMPABLE` returns this process's dumpable attribute.
        let dumpable = unsafe { libc::prctl(libc::PR_GET_DUMPABLE, off, off, off, off) };
        assert_eq!(dumpable, 0, "the kernel dumps no core of this child");
        let root = std::env::var_os(HELD).expect("the parent's directory");
        let cycle = custody::Cycle::rooted(root.into());
        let exercise = super::super::cell::exercise::Exercise::read(&cycle.var()).unwrap();
        let workload = std::fs::read(&exercise.workload).unwrap();
        let digest = super::super::cell::tools::sha256_of(&workload);
        let set = crate::storage::CpuSet::from_cpus(&[3, 7, 11]).unwrap();
        let pair = super::super::cell::owner::cpus_of(Ok(set), Ok(7)).unwrap();
        let cpus = std::env::var_os(UNPAIRED).is_none().then_some(pair);
        let filter = super::owner_tests::affinity_filter(libc::SECCOMP_RET_KILL_PROCESS);
        let planned = std::thread::spawn(move || {
            crate::seccomp::install(&filter, 0);
            let crash = super::instants::Given::default();
            let (pattern, width) =
                super::commands::carried(&exercise, &digest, &crash, cpus).unwrap();
            let (_, shape) = exercise.shaped(&workload, cpus).unwrap();
            let wide = sizing::Wide {
                shape: &shape,
                width,
                cut: None,
            };
            let layout = sizing::sized(&wide, pattern, &BOUNDS).unwrap().layout;
            let built = sizing::storage(&wide, pattern, &layout);
            (shape.cpus, built.map(|storage| storage.recovery.cpus))
        });
        let planned = planned.join().unwrap();
        assert_eq!(planned, (Some(pair), Ok(pair.recovery())));
        return;
    }
    assert_eq!(super::super::cell::tools::children_awaited(), Ok(()));
    let ended = |env: &[(&str, &str)]| {
        let root = custody::root();
        let env: Vec<_> = [(HELD, root.as_os_str())]
            .into_iter()
            .chain(env.iter().map(|&(key, value)| (key, OsStr::new(value))))
            .collect();
        let started = crate::exact_child::ExactChild::spawn(CASE, &env);
        let started = started.map_err(|error| format!("the child's start: {error}"));
        let limit = Duration::from_secs(60);
        let ended =
            started.and_then(
                |child| match child.finish(std::time::Instant::now() + limit) {
                    crate::exact_child::Outcome::Completed { .. } => Ok(None),
                    crate::exact_child::Outcome::Crashed { signal, .. } => Ok(Some(signal)),
                    crate::exact_child::Outcome::Failed { status, stderr, .. } => {
                        Err(format!("{status:?}: {stderr:?}"))
                    }
                    unfinished => Err(format!("{unfinished:?}")),
                },
            );
        let left = root.try_exists().map_err(|error| error.kind());
        if left == Ok(true) {
            std::fs::remove_dir_all(&root).unwrap();
        }
        (ended, left)
    };
    let paired = ended(&[]);
    let passed = (Ok(None), Ok(false));
    assert_eq!(paired, passed, "the sizing and storage on a pair");
    let unpaired = ended(&[(UNPAIRED, "1")]);
    let read = (Ok(Some(libc::SIGSYS)), Ok(true));
    assert_eq!(
        unpaired, read,
        "the fixture's read, and the ended child's cycle"
    );
    let served = "let pattern = match carrying(exercise, loaded.1, crash, shape.cpus) {";
    assert_eq!(include_str!("commands.rs").matches(served).count(), 1);
}

/// A workload file whose `rates.concurrency` reads 32 ends at the command's preflight: [`super::commands::carried`]
/// refuses the width on the pool plan of the exercise shape, which stays serial. The tenure's own check stays
/// behind the preflight. Handed a width of 32 directly, a tenure over the arena the command places for that
/// shape, 8 response buffers and 16 receive-write buffers, is refused `bounds` with both figures, the 16 buffers
/// below the 33 that 32 fill records and one need; over an arena of 33 receive-write buffers the endpoint's PUT
/// cap is 32 beside the 2 slots a read backs, and a tenure opens fresh. At 15, the greatest width the preflight
/// passes, a tenure over the placed arena opens fresh on 16 of 16, and over a placed arena that has retired one
/// receive-write buffer it is refused `bounds` at 15 against 16: the tenure's check reads the buffers the arena
/// can still hand out, where the preflight reads its plan.
#[test]
fn a_workload_at_a_concurrency_of_thirty_two_ends_at_the_preflight_and_a_tenure_handed_that_width_is_refused_bounds()
 {
    use crate::storage::PoolKind;
    let cycle = custody::Cycle::new();
    let stated = String::from_utf8(custody::WORKLOAD.to_vec()).unwrap();
    let wide = stated.replace("\"concurrency\": 2,", "\"concurrency\": 32,");
    assert_ne!(wide, stated, "the fixture states a concurrency of 2");
    std::fs::write(cycle.root.join("workload.json"), &wide).unwrap();
    let exercise = super::super::cell::exercise::Exercise::read(&cycle.var()).unwrap();
    let digest = super::super::cell::tools::sha256_of(wide.as_bytes());
    let crash = super::instants::Given::default();
    let refused = super::commands::carried(&exercise, &digest, &crash, None).unwrap_err();
    assert!(
        refused.contains("the arena's 16 receive-write buffers fall below the 33"),
        "{refused}"
    );
    let (acts, shape) = exercise.shaped(wide.as_bytes(), None).unwrap();
    let (pattern, width) = (super::commands::counted(&acts), 32);
    assert_eq!(shape.concurrency, 1, "the exercise shape stays serial");
    let tenured_over = |arena: &crate::storage::BufferArena<TestPlatform>, width: u32| {
        let setup = owner_setup();
        let mut rig = Sim::shaped(arena, &shape);
        let run = Run {
            shape: shape.clone(),
            width: Some(width),
            pattern,
            keys: exercise.keys,
            ..Run::of(1)
        };
        tenured_by(&mut rig, &mut Doubled::new(), &setup, run)
    };
    let placed = shape.arena(TestPlatform::heap(4096));
    let pools = placed.config();
    assert_eq!(
        (
            pools.pool(PoolKind::ReadResponse).count,
            pools.pool(PoolKind::ReceiveWrite).count
        ),
        (8, 16),
        "the arena the command places for the serial shape"
    );
    let tenured = tenured_over(&placed, width);
    assert_eq!(
        (
            tenured.open,
            tenured.code.as_str(),
            tenured.reason.as_deref()
        ),
        (
            Opened::Refused,
            "bounds",
            Some("the arena's 16 receive-write buffers fall below the 33 the storage's fills need")
        ),
        "{tenured:?}"
    );
    let tenured = tenured_over(&placed, 15);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.ended),
        (Opened::Cold, "opened fresh", &None),
        "15 fill records and one on the placed arena's 16 buffers: {tenured:?}"
    );
    let worn = shape.arena(TestPlatform::heap(4096));
    for index in 0..16 {
        (worn.pools()).set_incarnation(PoolKind::ReceiveWrite, index, u64::MAX);
    }
    drop(worn.acquire(PoolKind::ReceiveWrite).unwrap());
    for index in 0..16 {
        (worn.pools()).set_incarnation(PoolKind::ReceiveWrite, index, 1);
    }
    let pool = worn.report(PoolKind::ReceiveWrite);
    assert_eq!(
        (pool.retired, pool.free),
        (1, 15),
        "premise: a buffer dropped at its last incarnation retires"
    );
    let tenured = tenured_over(&worn, 15);
    assert_eq!(
        (
            tenured.open,
            tenured.code.as_str(),
            tenured.reason.as_deref()
        ),
        (
            Opened::Refused,
            "bounds",
            Some("the arena's 15 receive-write buffers fall below the 16 the storage's fills need")
        ),
        "{tenured:?}"
    );
    let bytes = shape.values().buffer_bytes;
    let roomy = super::owner_tests::arena_of((8, bytes), (33, bytes), 1);
    let handed = sizing::Wide {
        shape: &shape,
        width,
        cut: None,
    };
    let config = super::owner::endpoint(&handed, &roomy);
    assert_eq!(
        (config.put.puts, config.get_reserve, config.request_slots),
        (32, 2, 34),
        "the endpoint a tenure handed that width starts"
    );
    let tenured = tenured_over(&roomy, width);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.ended),
        (Opened::Cold, "opened fresh", &None),
        "{tenured:?}"
    );
}

/// Under ThreadSanitizer the three arenas take 64 GiB of shadow memory each, and a release of it stalls every
/// thread of the process for seconds, so the case runs in a process of its own.
#[test]
fn each_committed_workload_file_of_a_plain_measure_sizes_and_attaches_the_gated_owner_of_its_kind_and_the_composed_file_ends_at_its_parse()
 {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::commands_tests::each_committed_workload_file_of_a_plain_measure_sizes_and_attaches_the_gated_owner_of_its_kind_and_the_composed_file_ends_at_its_parse",
        std::time::Duration::from_secs(600),
        each_committed_file_attaches_the_owner_of_its_kind,
    );
}

fn each_committed_file_attaches_the_owner_of_its_kind() {
    use super::super::cell::inputs::Reader;
    use super::owner_reach_tests::{bound, checking, facts_of};
    use crate::bind::DeviceKind;
    use crate::storage::PoolKind;
    let targets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../verification/measurement/targets");
    let composed = "KESTRIKE_CELL_WORKLOAD: composition: the key is unknown";
    let rows = [
        ("workload-nvme.json", Some(DeviceKind::Nvme), None),
        ("workload-ebs.json", None, None),
        ("workload-hdd.json", Some(DeviceKind::Hdd), None),
        ("workload-ebs-full.json", None, Some(composed)),
    ];
    let least = crate::net::owner_tests::OWNER.put.puts;
    for (file, kind, refused) in rows {
        let committed = std::fs::read(targets.join(file)).unwrap();
        let stated: serde_json::Value = serde_json::from_slice(&committed).unwrap();
        let word = kind.map_or_else(|| "ebs".to_owned(), |kind| kind.to_string());
        assert_eq!(stated["kind"], word.as_str(), "{file}: the file's kind");
        let width = u32::try_from(stated["rates"]["concurrency"].as_u64().unwrap()).unwrap();
        let bytes = stated["sizes"]["volume_gib"].as_u64().unwrap() << 30;
        let mut cycle = custody::Cycle::new();
        std::fs::write(cycle.root.join("workload.json"), &committed).unwrap();
        let given = [("BYTES", bytes.to_string()), ("KEYS", "32".to_owned())];
        cycle
            .vars
            .extend(given.map(|(name, value)| (Reader::name(name), value)));
        let exercise = super::super::cell::exercise::Exercise::read(&cycle.var()).unwrap();
        let digest = super::super::cell::tools::sha256_of(&committed);
        let crash = super::instants::Given::default();
        let _supplied = kind.map(crate::storage::device::assume_supplies);
        assert_eq!(sizing::selected(), kind, "{file}: the thread's kind");
        let carried = super::commands::carried(&exercise, &digest, &crash, None);
        if let Some(refused) = refused {
            assert!(stated["composition"].is_object(), "{file}");
            assert_eq!(carried, Err(refused.to_owned()), "{file}");
            continue;
        }
        assert_eq!(stated.get("composition"), None, "{file}");
        let (pattern, puts) = carried.unwrap_or_else(|why| panic!("{file}: {why}"));
        let planned = kind.and_then(|_| super::super::cell::binding::puts(&word, None).unwrap());
        assert_eq!(kind.is_some(), planned.is_some(), "{file}: the plan's PUTs");
        let held = planned.map_or(width.max(least), |planned| width.clamp(least, planned));
        assert_eq!(puts, held, "{file}: the PUTs in flight");
        let (_, shape) = exercise.shaped(&committed, None).unwrap();
        let kinded = sizing::kinded(shape).unwrap();
        assert_eq!(kinded.record.is_some(), kind.is_some(), "{file}");
        let (handed, _) = super::commands::handed(&kinded, (pattern, puts));
        let placed = kinded.arena(TestPlatform::heap(4096));
        let buffers = placed.config().pool(PoolKind::ReceiveWrite).count;
        assert!(
            sizing::put_cap(&handed) < buffers,
            "{file}: {puts} PUTs and one more on {buffers} receive-write buffers"
        );
        let mut rig = Sim::shaped(&placed, &kinded);
        let run = Run {
            shape: kinded.clone(),
            width: Some(puts),
            pattern,
            keys: exercise.keys,
            ..Run::of(1)
        };
        let tenured = match kind {
            Some(kind) => {
                let mapped = super::owner_tests::entry(kind);
                rig.facts = Some(match kind {
                    DeviceKind::Nvme => |capacity| facts_of(DeviceKind::Nvme, capacity, 131_072),
                    _ => |capacity| facts_of(DeviceKind::Hdd, capacity, 262_144),
                });
                tenured_by(&mut rig, &mut checking(&mapped), &bound(&mapped), run)
            }
            None => tenured_by(&mut rig, &mut Doubled::new(), &owner_setup(), run),
        };
        assert_eq!(
            (tenured.open, tenured.code.as_str(), &tenured.ended),
            (Opened::Cold, "opened fresh", &None),
            "{file}: {tenured:?}"
        );
    }
}

/// The command's handoff runs its tenure at the width [`super::commands::carried`] returned, where a handoff of
/// the exercise shape's concurrency would run it at the least PUT cap. A workload file whose
/// `rates.concurrency` reads 15 goes through `carried` into [`super::commands::handed`], by which the command's
/// tenure pairs its shape with what `carried` returned. The figures are worked by hand. The serial exercise
/// shape places 8 response buffers and 16 receive-write buffers, and 2 read operations over 8 response buffers
/// at two a read back 2 slots. A width of 15 is a PUT cap of 15, the table's and its one peer's, so the endpoint
/// is 15 PUTs beside 2 read-backed slots, a table of 17 that the one peer may fill, and the storage's 15 fill
/// records and one need 16 receive-write buffers. Over the placed arena a simulated tenure of the handoff opens
/// fresh on 16 of 16, and over 15 receive-write buffers it is refused `bounds` with both figures. A handoff of
/// the shape's concurrency, 1, would give the least PUT cap, 2, and a tenure that opens over the 15. A file that
/// reads 8 gives 8 PUTs and a table of 10 over the same arena, where a handoff of the widest the arena holds
/// would give 15. The cases without hardware that enter the command's own tenure end at its admission or at its
/// arena's placement, ahead of every read of the width, so the command's text is read: `served` binds what
/// `carried` returned once and hands that binding to the tenure, and the tenure names its argument in its
/// parameter and in one call of `handed`, binds `shape` once and builds no wide shape of its own. A text read
/// holds those lines as written and no value of a run.
#[test]
fn the_command_s_handoff_runs_its_tenure_at_the_width_carried_returned() {
    use crate::storage::PoolKind;
    let cycle = custody::Cycle::new();
    let stated = String::from_utf8(custody::WORKLOAD.to_vec()).unwrap();
    let crash = super::instants::Given::default();
    // The workload file at `width` through the command's own reading: the key count, the exercise shape and
    // what `carried` returned for it.
    let carried_at = |width: u32| {
        let stating = format!("\"concurrency\": {width},");
        let wide = stated.replace("\"concurrency\": 2,", &stating);
        assert_ne!(wide, stated, "the fixture states a concurrency of 2");
        std::fs::write(cycle.root.join("workload.json"), &wide).unwrap();
        let exercise = super::super::cell::exercise::Exercise::read(&cycle.var()).unwrap();
        let workload = std::fs::read(&exercise.workload).unwrap();
        let digest = super::super::cell::tools::sha256_of(&workload);
        let carried = super::commands::carried(&exercise, &digest, &crash, None).unwrap();
        let (_, shape) = exercise.shaped(&workload, None).unwrap();
        assert_eq!(shape.concurrency, 1, "the exercise shape stays serial");
        (exercise.keys, shape, carried)
    };
    // The endpoint's PUT cap and its one peer's, the read-backed slots and that peer's, the table and that
    // peer's share of it, and the wire slots of a session and of the serve core.
    let endpoint_of = |handed: &sizing::Wide<'_>,
                       arena: &crate::storage::BufferArena<TestPlatform>| {
        let config = super::owner::endpoint(handed, arena);
        (
            (config.put.puts, config.put.peer_puts),
            (config.get_reserve, config.peer_get_reserve),
            (config.request_slots, config.peer_requests),
            (config.caps.slots, config.serve.slots),
        )
    };
    let (keys, shape, carried) = carried_at(15);
    let (handed, pattern) = super::commands::handed(&shape, carried);
    let placed = shape.arena(TestPlatform::heap(4096));
    let pools = placed.config();
    assert_eq!(
        (
            pools.pool(PoolKind::ReadResponse).count,
            pools.pool(PoolKind::ReceiveWrite).count
        ),
        (8, 16),
        "the arena the command places for the serial shape"
    );
    assert_eq!(
        endpoint_of(&handed, &placed),
        ((15, 15), (2, 2), (17, 17), (17, 17)),
        "the endpoint a tenure of the handoff starts"
    );
    let tenured_over = |arena: &crate::storage::BufferArena<TestPlatform>| {
        let setup = owner_setup();
        let mut rig = Sim::shaped(arena, &shape);
        let run = Run {
            shape: handed.shape.clone(),
            width: Some(handed.width),
            pattern,
            keys,
            ..Run::of(1)
        };
        tenured_by(&mut rig, &mut Doubled::new(), &setup, run)
    };
    let tenured = tenured_over(&placed);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.ended),
        (Opened::Cold, "opened fresh", &None),
        "{tenured:?}"
    );
    let bytes = shape.values().buffer_bytes;
    let short = super::owner_tests::arena_of((8, bytes), (15, bytes), 1);
    let tenured = tenured_over(&short);
    assert_eq!(
        (
            tenured.open,
            tenured.code.as_str(),
            tenured.reason.as_deref()
        ),
        (
            Opened::Refused,
            "bounds",
            Some("the arena's 15 receive-write buffers fall below the 16 the storage's fills need")
        ),
        "{tenured:?}"
    );
    let (_, serial, carried) = carried_at(8);
    let (lesser, _) = super::commands::handed(&serial, carried);
    assert_eq!(
        endpoint_of(&lesser, &placed),
        ((8, 8), (2, 2), (10, 10), (10, 10)),
        "the endpoint of a handoff below the widest the placed arena holds"
    );
    // The hop from `served` into the tenure, which no case without hardware observes, is read as text.
    let source = include_str!("commands.rs");
    let body = |opening: &str| {
        let from = &source[source.find(opening).unwrap()..];
        &from[..from.find("\n}\n").unwrap()]
    };
    let served = body("\npub(crate) fn served(");
    let bound = "    let pattern = match carrying(exercise, loaded.1, crash, shape.cpus) {\n        \
                 Ok(((pattern, puts, late), _)) if cut.is_some() || !late => (pattern, puts),\n";
    assert_eq!(served.matches(bound).count(), 1, "{bound}");
    assert_eq!(
        (
            served.matches("            (shape, pattern),\n").count(),
            served.matches("pattern").count()
        ),
        (1, 4),
        "the binding is the tenure's argument and stands nowhere else"
    );
    let tenure = body("\nfn tenure(");
    let paired = "    let (wide, pattern) = handed(shape, carried);\n    let shape = &wide;\n";
    assert_eq!(tenure.matches(paired).count(), 1, "{paired}");
    assert_eq!(
        (
            tenure.matches("carried").count(),
            tenure.matches("handed(").count(),
            tenure.matches("let shape").count()
        ),
        (2, 1, 1),
        "the argument stands in the parameter and in the one call of `handed`, and `shape` is bound once"
    );
    assert!(
        !tenure.contains("Wide {"),
        "the tenure builds no wide shape of its own"
    );
}

#[test]
fn a_gated_start_given_the_event_successor_exits_2_ahead_of_its_launch() {
    let host = super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the start's rows need the host's PID namespace");
        return;
    }
    let mut cycle = custody::Cycle::new();
    cycle.manifested();
    assert_eq!(gated_started(&cycle, &host), (7, 1, 1), "no event");
    for event in ["replace", "return", "cut"] {
        cycle
            .vars
            .insert("KESTRIKE_CELL_EVENT".to_owned(), event.to_owned());
        for arm in ["event", "control"] {
            cycle
                .vars
                .insert("KESTRIKE_CELL_ARM".to_owned(), arm.to_owned());
            assert_eq!(gated_started(&cycle, &host), (7, 1, 1), "{event}, {arm}");
        }
    }
    let peer = cycle.root.join("peer");
    for (name, value) in [
        ("EVENT", "successor".to_owned()),
        ("PEER_OPEN", peer.join("open").to_str().unwrap().to_owned()),
        (
            "PEER_LEDGER",
            peer.join("ledger").to_str().unwrap().to_owned(),
        ),
    ] {
        cycle.vars.insert(format!("KESTRIKE_CELL_{name}"), value);
    }
    for arm in ["event", "control"] {
        cycle
            .vars
            .insert("KESTRIKE_CELL_ARM".to_owned(), arm.to_owned());
        assert_eq!(gated_started(&cycle, &host), (2, 1, 0), "{arm}");
    }
}

#[test]
fn check_takes_the_named_checkpoint_from_the_gated_start_s_record_of_the_judged_ordinal() {
    use super::super::cell::exercise::unopened;
    type Base = super::super::cell::inputs::Base;
    let composed = |dir: &std::path::Path, ordinal: u64, opening: Opening, base: &Base| {
        super::super::cell::exercise::composed(dir, ordinal, opening, base, (SEED, KEYS))
    };
    let setup = owner_setup();
    let dir = setup.state.as_path();
    let base = based(dir);
    let line = |value: serde_json::Value| format!("{value}\n");
    let record = |owner: &str, named: serde_json::Value| {
        line(serde_json::json!({
            "form": 3, "run": RUN, "cycle": CYCLE, "ordinal": 2, "owner": owner,
            "why": "w", "checkpoint_named": named, "seeded": [], "played": ["attachment-listing"],
            "seed": SEED, "keys": KEYS, "queue": null, "ceiling_ns": 1_000_000, "recovery": null,
            "first_publish": {"cause": "time-ceiling", "turn_us": 1},
        }))
    };
    let parsed =
        |open: &str, code: &str| Opening::parse(&gated_line(open, code, (false, None))).unwrap();
    let warm = parsed("warm", OPENED_WARM);
    let refused = parsed("refused", "Exit::Stopped");
    for accepted in [
        warm.clone(),
        parsed("cold", OPENED_COLD),
        parsed("cold", OPENED_FRESH),
    ] {
        let missing = composed(dir, 2, accepted, &base).unwrap_err();
        assert!(missing.contains("cell-gated.2 stands nowhere"), "{missing}");
    }
    let unrecorded = composed(dir, 2, refused.clone(), &base);
    assert_eq!(
        unrecorded,
        Ok(refused.clone()),
        "a refusal ahead of the record is judged as refused"
    );
    for (named, read) in [
        (true, Composition::Cache { named: Some(true) }),
        (false, Composition::Cache { named: Some(false) }),
    ] {
        state::publish(
            &setup.lock.directory().anchored(),
            "cell-gated.2",
            record("gated", named.into()).as_bytes(),
        )
        .unwrap();
        assert_eq!(
            composed(dir, 2, warm.clone(), &base).unwrap().composition,
            read
        );
    }
    let earlier = record("gated", true.into()).replace("\"ordinal\":2", "\"ordinal\":1");
    state::publish(
        &setup.lock.directory().anchored(),
        "cell-gated.1",
        earlier.as_bytes(),
    )
    .unwrap();
    state::publish(
        &setup.lock.directory().anchored(),
        "cell-gated.2",
        record("gated", false.into()).as_bytes(),
    )
    .unwrap();
    let judged = composed(dir, 2, warm.clone(), &base).unwrap().composition;
    assert_eq!(
        judged,
        Composition::Cache { named: Some(false) },
        "the judged ordinal's record"
    );
    state::publish(
        &setup.lock.directory().anchored(),
        "cell-gated.2",
        earlier.as_bytes(),
    )
    .unwrap();
    assert!(
        composed(dir, 2, warm.clone(), &base).is_err(),
        "a record of another ordinal"
    );
    std::fs::remove_file(dir.join("cell-gated.1")).unwrap();
    for (owner, named) in [
        ("fixture", true.into()),
        ("gated", serde_json::Value::Null),
        ("gated", "true".into()),
    ] {
        state::publish(
            &setup.lock.directory().anchored(),
            "cell-gated.2",
            record(owner, named).as_bytes(),
        )
        .unwrap();
        for open in [&warm, &refused] {
            assert!(composed(dir, 2, open.clone(), &base).is_err(), "{owner}");
        }
    }
    let whole: serde_json::Value =
        serde_json::from_str(record("gated", false.into()).trim_end()).unwrap();
    let unread = serde_json::json!({"cause": "time-ceiling", "turn_us": null});
    for (first, refused_reads, accepted_reads) in [
        (serde_json::Value::Null, true, false),
        (unread, true, false),
        (
            serde_json::json!({"cause": "time-ceiling", "turn_us": 1}),
            true,
            true,
        ),
        (
            serde_json::json!({"cause": "cold-open", "turn_us": 1}),
            true,
            true,
        ),
        (
            serde_json::json!({"cause": "cold-open", "turn_us": null}),
            true,
            false,
        ),
        (
            serde_json::json!({"cause": "cold-open", "turn_us": -1}),
            false,
            false,
        ),
        (serde_json::json!({}), false, false),
        (
            serde_json::json!({"cause": "another", "turn_us": 1}),
            false,
            false,
        ),
        (serde_json::json!({"turn_us": 1}), false, false),
    ] {
        let mut form = whole.clone();
        form["first_publish"] = first.clone();
        state::publish(
            &setup.lock.directory().anchored(),
            "cell-gated.2",
            line(form).as_bytes(),
        )
        .unwrap();
        let beside_refused = composed(dir, 2, refused.clone(), &base);
        assert_eq!(
            beside_refused.is_ok(),
            refused_reads,
            "{first} beside a refused open: {beside_refused:?}"
        );
        for accepted in [warm.clone(), parsed("cold", OPENED_COLD)] {
            let beside = composed(dir, 2, accepted, &base);
            assert_eq!(
                beside.is_ok(),
                accepted_reads,
                "{first} beside an accepted open: {beside:?}"
            );
        }
    }
    let fixture = Opening {
        composition: Composition::Fixture,
        reason_code: "Open".to_owned(),
        owner_file: true,
        ..warm.clone()
    };
    assert_eq!(composed(dir, 2, fixture.clone(), &base), Ok(fixture));
    std::fs::remove_file(dir.join("cell-gated.2")).unwrap();
    assert_eq!(
        unopened(dir, 2, &base),
        "the last start left no open record"
    );
    state::publish(
        &setup.lock.directory().anchored(),
        "cell-gated.2",
        record("gated", true.into()).as_bytes(),
    )
    .unwrap();
    let named = unopened(dir, 2, &base);
    assert_eq!(
        named,
        "the last start left no open record; cell-gated.2 names the owner gated"
    );
}

#[test]
fn a_refusal_record_stands_in_the_locked_directory_where_its_path_names_another_directory() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let moved = setup.state.with_extension("moved");
    std::fs::rename(&setup.state, &moved).unwrap();
    std::fs::create_dir(&setup.state).unwrap();
    let tenured = tenured_by(&mut rig, &mut doubled, &setup, Run::of(1));
    let placed = (
        moved.join("cell-open.1").is_file(),
        setup.state.join("cell-open.1").exists(),
    );
    std::fs::remove_dir_all(&setup.state).unwrap();
    std::fs::rename(&moved, &setup.state).unwrap();
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "local"),
        "the host-local record's read refuses a path of another directory: {tenured:?}"
    );
    assert_eq!(
        placed,
        (true, false),
        "the record stands in the locked directory alone"
    );
    let record = super::owner_tests::record(&setup, "cell-open.1");
    assert_eq!(record["reason_code"], "local", "{record}");
}

#[test]
fn a_gated_start_given_an_unknown_instant_exits_2_ahead_of_its_launch() {
    let mut cycle = custody::Cycle::new();
    let name = "KESTRIKE_CELL_INSTANT".to_owned();
    cycle.vars.insert(name, "payload-write".to_owned());
    let host = super::super::cell::binding::Host::system();
    let (var, launched) = (cycle.var(), Cell::new(0));
    let read = RefCell::new(Vec::new());
    let looked = |name: &str| {
        read.borrow_mut().push(name.to_owned());
        var(name)
    };
    let started = super::commands::start_under(
        &looked,
        (super::super::cell::commands::own_euid(), (0, &host)),
        |_| -> Lingering { panic!("a refused instant makes no units") },
        |_, _, _, _, _, _| {
            launched.set(launched.get() + 1);
            7
        },
    );
    assert_eq!((started, launched.get()), (2, 0));
    assert_eq!(
        *read.borrow(),
        ["KESTRIKE_CELL_INSTANT"],
        "the word's refusal ends the start ahead of the read of every other variable"
    );
}

#[test]
fn a_gated_start_given_a_timeout_below_the_floor_or_late_with_no_timeout_exits_2_ahead_of_its_launch()
 {
    use super::instants::{Armed, Instant};
    let host = super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the start's rows need the host's PID namespace");
        return;
    }
    // One start over a cycle that can launch: its exit, the units it made and the launches it ran, what its
    // binder handed the unit, and the instant of the armed record behind it.
    let started = |given: &[(&str, &str)]| {
        let mut cycle = custody::Cycle::new();
        let manifest = format!(
            "kernel=6.1.0-wc\nconfig_sha256={}\npatch=distribution-unpatched\n\
             module=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1\n",
            "aa".repeat(32),
            "bb".repeat(32)
        );
        let wc = cycle.root.join("wc");
        std::fs::write(&wc, manifest).unwrap();
        std::fs::set_permissions(&wc, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        let named = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
        cycle.vars.extend(given.iter().map(named));
        let (var, base) = (cycle.var(), cycle.base());
        let (made, launched) = (Cell::new(0), Cell::new(0));
        let handed = RefCell::new(Vec::new());
        let units = |_: &super::super::cell::inputs::Base| {
            made.set(made.get() + 1);
            Lingering {
                ran: Vec::new(),
                stopped: Vec::new(),
                unit: String::new(),
            }
        };
        let caller = (super::super::cell::commands::own_euid(), (0, &host));
        let exit =
            super::commands::start_under(&var, caller, units, |exercise, _, _, _, binder, _| {
                launched.set(launched.get() + 1);
                *handed.borrow_mut() = binder.passed();
                let boot = crate::bind::mappings_tests::sample(None).boot;
                let clocks = (1_000_000, None, None);
                let start =
                    super::super::cell::exercise::start_record(&base, 1, &boot, clocks, true);
                let name = super::super::cell::exercise::record_name("start", 1);
                state::publish(&exercise.base.state, &name, start.as_bytes()).unwrap();
                0
            });
        let armed = Armed::read(&cycle.state, &base, 1).unwrap();
        let armed = armed.map(|armed| armed.instant);
        (
            exit,
            launched.get(),
            handed.into_inner(),
            (made.get(), armed),
        )
    };
    let (instant, timeout) = ("KESTRIKE_CELL_INSTANT", super::late_completion::TIMEOUT);
    let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    // The controls: each refused row below differs from one of them in the timeout's variable alone.
    let (exit, launches, handed, (units, armed)) =
        started(&[(instant, "late"), (timeout, "200000")]);
    assert_eq!(
        (exit, launches, armed),
        (0, 1, Some(Instant::Late)),
        "late with a timeout at the floor launches, and the armed record states the word"
    );
    assert_eq!(
        handed,
        [pair(instant, "late"), pair(timeout, "200000")],
        "the binder hands the unit the word and the timeout"
    );
    let (exit, launches, handed, (_, armed)) = started(&[(timeout, "200000")]);
    assert_eq!(
        (exit, launches, armed),
        (0, 1, None),
        "a timeout with no instant launches"
    );
    assert_eq!(handed, [pair(timeout, "200000")]);
    assert!(units > 0, "a start that launches makes its units");
    for refused in [
        &[(timeout, "199999")][..],
        &[(instant, "late"), (timeout, "199999")],
        &[(timeout, "soon")],
        &[(timeout, "30000001")],
        &[(instant, "late")],
    ] {
        let (exit, launches, _, made) = started(refused);
        assert_eq!(
            (exit, launches, made),
            (2, 0, (0, None)),
            "{refused:?}: refused ahead of the units, the launch and the armed record"
        );
    }
}

#[test]
fn the_start_s_binder_hands_its_unit_the_instant_and_the_stream_s_refills_size_the_tenure() {
    use super::super::cell::commands::Owner;
    use super::instants::{Armed, Given, Instant, refilled};
    let mut cycle = custody::Cycle::new();
    cycle.started(1);
    let vars = [("INSTANT", "streaming"), ("STREAM_ROUNDS", "2")];
    let named = |(short, value): (&str, &str)| (format!("KESTRIKE_CELL_{short}"), value.to_owned());
    cycle.vars.extend(vars.map(named));
    let var = cycle.var();
    let binder = super::super::cell::binding::Binder::new(cycle.host.clone(), cycle.state.clone());
    let given = Given::read(&var).unwrap();
    let owner = super::commands::Cased(binder, given);
    let handed = [vars[0], vars[1], ("STREAM_PACE_MS", "5")].map(named);
    assert_eq!(
        owner.passed(),
        handed,
        "the unit holds the word and the stream"
    );
    let unset = owner.read_names();
    assert!(
        handed.iter().all(|(name, _)| unset.contains(name)),
        "{unset:?}"
    );
    let exercise = super::super::cell::exercise::Exercise::read(&var).unwrap();
    let digest = super::super::cell::tools::sha256_of(custody::WORKLOAD);
    let carried = |crash: &Given| {
        super::commands::carried(&exercise, &digest, crash, None).map(|(pattern, _)| pattern)
    };
    let (plain, streamed) = (
        carried(&Given::default()).unwrap(),
        carried(&given).unwrap(),
    );
    let (acts, _) = exercise.loaded().unwrap();
    assert_eq!(
        (streamed.fills, streamed.invalidations),
        (plain.fills + 2 * refilled(&acts), plain.invalidations),
        "the tenure holds the pattern's acts and the stream's refills"
    );
    let many = Given {
        rounds: 1_000,
        ..given
    };
    let refused = carried(&many).unwrap_err();
    assert!(refused.starts_with("the sizing: "), "{refused}");
    let read = || Armed::read(&cycle.state, &exercise.base, 1).unwrap();
    let behind = |exit: i32, crash: &Given| super::commands::behind_launch(exit, &exercise, crash);
    assert_eq!(
        (behind(1, &given), read()),
        (1, None),
        "a launch that failed"
    );
    assert_eq!((behind(0, &Given::default()), read()), (0, None));
    assert_eq!(behind(0, &given), 0);
    let armed = read().unwrap();
    assert_eq!(
        (armed.instant, armed.rounds, armed.pace_ms),
        (Instant::Streaming, Some(2), Some(5))
    );
    assert!(armed.holds(&given) && !armed.holds(&many) && !armed.holds(&Given::default()));
    let entry = || {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(cycle.state.join("cell-armed.1")).unwrap();
        (meta.dev(), meta.ino())
    };
    let written = entry();
    assert_eq!(
        super::commands::armed(&exercise, &given),
        0,
        "the record that stands is the record this start writes"
    );
    assert_eq!(
        entry(),
        written,
        "the second call leaves the entry that the first call wrote"
    );
    assert_eq!(
        (super::commands::armed(&exercise, &many), read()),
        (1, Some(armed)),
        "a record of another stream stands and stays"
    );
    assert_eq!(entry(), written);
    // The writer holds a stream to the domain its readers admit, ahead of the publication.
    drop(var);
    cycle.started(2);
    let state = cycle.state.clone();
    let longest = super::instants::MAX_PACE_MS;
    let outside = [
        Given { rounds: 0, ..given },
        Given {
            pace_ms: longest + 1,
            ..given
        },
    ];
    for unadmitted in outside {
        assert_eq!(super::commands::armed(&exercise, &unadmitted), 1);
        assert_eq!(
            Armed::read(&state, &exercise.base, 2),
            Ok(None),
            "no record is written of a stream that no start admits: {unadmitted:?}"
        );
    }
    let inside = Given {
        rounds: 1,
        pace_ms: longest,
        ..given
    };
    assert_eq!(super::commands::armed(&exercise, &inside), 0);
    let bounds = Armed::read(&state, &exercise.base, 2).unwrap().unwrap();
    assert_eq!((bounds.rounds, bounds.pace_ms), (Some(1), Some(longest)));
}

#[test]
fn the_owner_command_sizes_and_watches_from_the_unit_s_instant_around_its_tenure() {
    let source = include_str!("commands.rs");
    let (_, served) = source.split_once("pub(crate) fn served(").unwrap();
    let (served, _) = served.split_once("\n}\n").unwrap();
    let steps = [
        "carrying(exercise, loaded.1, crash, shape.cpus)",
        "let (base, of) = (&exercise.base, (ordinal, exercise.keys));",
        "instants::Watch::of(&base.state, base, of, crash.instant, instants::parked())",
        "Armed::unopposed(&base.state, base, ordinal, crash)",
        "clock::entered(clock, &base.state, base, ordinal)",
        "let watching = instants::watching(watch);",
        "takeover::lodged(base, ordinal, crash.takeover)?;\n        Armed::lodged(&base.state, base, ordinal, crash)\n    };",
        "commands::owner_held(&exercise.base, ordinal, Some((names, &lodge)), |lock| {\n        let clean = tenure(",
        "            (armed, clock, &mut road),\n        );\n        commands::Parted {\n            clean,\n            cause: road.0,\n        }\n",
        "    });\n    drop(watching);\n    exit",
    ];
    let places = steps.map(|step| served.find(step).unwrap_or_else(|| panic!("{step}")));
    assert!(
        places.is_sorted(),
        "the watch stands from ahead of the tenure to behind it: {places:?}"
    );
    let (_, owner) = source.split_once("pub(crate) fn owner_under(").unwrap();
    let (owner, _) = owner.split_once("\n}\n").unwrap();
    assert!(
        owner.contains("Given::launching(&instant::crash_words(var))")
            && owner.contains("(records, &crash)")
    );
    let (_, start) = source.split_once("pub(crate) fn start_kinded<").unwrap();
    let (start, _) = start.split_once("\n}\n").unwrap();
    let steps = [
        "Given::launching(&instant::crash_words(var))",
        "kinded(var, binder, word, crash)",
        "ahead_of_launch(exercise, workload_sha256, &crash)",
        "launch(exercise, held, manifest, units, binder, workload_sha256)",
        "behind_launch(exit, exercise, &crash)",
    ];
    let places = steps.map(|step| start.find(step).unwrap_or_else(|| panic!("{step}")));
    assert!(
        places.is_sorted(),
        "the start refuses ahead of its launch: {places:?}"
    );
    let (_, ahead) = source.split_once("pub(super) fn ahead_of_launch(").unwrap();
    let (ahead, _) = ahead.split_once("\n}\n").unwrap();
    let steps = [
        "let (_, shape) = carrying(exercise, workload_sha256, crash, None)?;",
        "instants::same_stream(&exercise.base.state, &exercise.base, crash)",
    ];
    let places = steps.map(|step| ahead.find(step).unwrap_or_else(|| panic!("{step}")));
    assert!(
        places.is_sorted(),
        "the start sizes with the stream and holds it to the earlier start's: {places:?}"
    );
}

/// A cycle's reaching workload passes both looks of a start ahead of its launch under each segment state, and
/// the fixture's own passes the first and is refused at the second: the cases that run a start to its launch
/// under a segment state lay the reaching one, and those cases run their start in the host's PID namespace
/// alone.
#[test]
fn a_cycle_s_reaching_workload_passes_a_start_s_looks_under_a_segment_state_and_the_fixture_s_is_refused()
 {
    use super::super::cell::exercise::Exercise;
    use super::super::cell::tools::sha256_of;
    use super::instants::Given;
    let rows = [
        (false, "segment-write"),
        (true, "segment-write"),
        (true, "segment-landed"),
    ];
    for (reaches, word) in rows {
        let mut cycle = custody::Cycle::new();
        if reaches {
            cycle.reaching();
        }
        let instant = "KESTRIKE_CELL_INSTANT".to_owned();
        cycle.vars.insert(instant, word.to_owned());
        let var = cycle.var();
        let exercise = Exercise::read(&var).unwrap();
        let workload = std::fs::read(cycle.root.join("workload.json")).unwrap();
        let digest = sha256_of(&workload);
        let sized = super::commands::ahead_of_launch(&exercise, &digest, &Given::default());
        let shape = sized.unwrap_or_else(|why| panic!("{word}, reaching {reaches}: {why}"));
        let reached = super::commands::reached(&var, &shape);
        assert_eq!(reached.is_ok(), reaches, "{word}: {reached:?}");
    }
}

/// The start judges a segment state on the shape that its sizing returned, which stands under the cut record.
/// One workload whose first class gives a record of 16,385 bytes passes both looks of a start with no cut
/// record, at the default buffer of 16,384 bytes, and is refused at the second look under a cut record that
/// rates a buffer of 262,144 bytes, for each segment state. The sizing passes in all four rows, so the refusal
/// is the segment bound's, and it names the buffer of the shape under the record. A start that handed its
/// second look the shape from before the cut record would pass the rows under the record, and its owner would
/// refuse behind its launch.
#[test]
fn a_start_judges_a_segment_state_on_the_shape_that_its_sizing_took_under_the_cut_record() {
    use super::super::cell::exercise::Exercise;
    use super::super::cell::tools::sha256_of;
    use super::instants::Given;
    const RATED: &str =
        r#"{"queue":48,"operations":16000,"bytes":4194304000,"gets":160,"puts":32}"#;
    let fixture = String::from_utf8(custody::WORKLOAD.to_vec()).unwrap();
    let longer = fixture.replace("[4096,", "[16201,");
    assert_ne!(longer, fixture, "premise: the fixture's first object");
    let digest = sha256_of(longer.as_bytes());
    let record = format!(r#"{{"listen":"127.0.0.1:0","peer":"127.0.0.1:9","rated":{RATED}}}"#);
    for word in ["segment-write", "segment-landed"] {
        for cut in [false, true] {
            let mut cycle = custody::Cycle::new();
            std::fs::write(cycle.root.join("workload.json"), &longer).unwrap();
            let instant = "KESTRIKE_CELL_INSTANT".to_owned();
            cycle.vars.insert(instant, word.to_owned());
            if cut {
                std::fs::write(cycle.state.join(super::cut::ARMING), &record).unwrap();
            }
            let var = cycle.var();
            let exercise = Exercise::read(&var).unwrap();
            let sized = super::commands::ahead_of_launch(&exercise, &digest, &Given::default());
            let shape =
                sized.unwrap_or_else(|why| panic!("{word}, a cut record {cut}: the sizing: {why}"));
            let reached = super::commands::reached(&var, &shape);
            if !cut {
                assert_eq!(reached, Ok(()), "{word}: no cut record");
                continue;
            }
            let why = reached.expect_err(word);
            let bound = "a record of 16385 bytes, and a segment state needs each class's record above the \
                         buffer's 262144 bytes";
            assert!(why.contains(bound), "{word}, under the cut record: {why}");
        }
    }
}

#[test]
fn a_start_refuses_a_segment_state_that_its_workload_cannot_reach() {
    use super::super::cell::tools::sha256_of;
    let mut cycle = custody::Cycle::new();
    {
        let exercise = super::super::cell::exercise::Exercise::read(&cycle.var()).unwrap();
        let (crash, digest) = (
            super::instants::Given::default(),
            sha256_of(custody::WORKLOAD),
        );
        let (pattern, width) = super::commands::carried(&exercise, &digest, &crash, None).unwrap();
        let (_, shape) = exercise.loaded().unwrap();
        let wide = sizing::Wide {
            shape: &shape,
            width,
            cut: None,
        };
        let layout = sizing::sized(&wide, pattern, &BOUNDS).unwrap().layout;
        let storage = sizing::storage(&wide, pattern, &layout).unwrap();
        assert_eq!(
            storage.record.chunk_len(),
            super::super::cell::owner::CHUNK_LEN,
            "premise: the tenure's storage keeps the chunk the bound's header is taken at"
        );
    }
    let fixture = String::from_utf8(custody::WORKLOAD.to_vec()).unwrap();
    // The second class is the workload's large object.
    let classes = |first: usize, second: usize| {
        let (first, second) = (first - 64, (second - 256).to_string());
        let sized = fixture.replace("200000", &second);
        sized.replace("[4096,", &format!("[{first},"))
    };
    let asked = |cycle: &mut custody::Cycle, words: &[(&str, &str)], workload: &str| {
        for name in ["INSTANT", "ARM", "POINT"] {
            cycle.vars.remove(&format!("KESTRIKE_CELL_{name}"));
        }
        for (name, word) in words {
            let name = format!("KESTRIKE_CELL_{name}");
            cycle.vars.insert(name, (*word).to_owned());
        }
        std::fs::write(cycle.root.join("workload.json"), workload).unwrap();
        let var = cycle.var();
        let exercise = super::super::cell::exercise::Exercise::read(&var).unwrap();
        super::commands::reached(&var, &exercise.loaded().unwrap().1)
    };
    let rows = [
        (Some((4160, 4276)), fixture.clone()),
        (Some((16_264, 16_384)), classes(16_264, 200_256)),
        (None, classes(16_265, 253_952)),
        (None, classes(16_384, 253_952)),
        (Some((253_953, 254_193)), classes(16_265, 253_953)),
    ];
    let others = [
        "activation-write",
        "root-slot-write",
        "header-write",
        "header-landed",
        "suffix-write",
        "suffix-landed",
    ];
    for (short, workload) in &rows {
        for segment in ["segment-write", "segment-landed"] {
            let reached = asked(&mut cycle, &[("INSTANT", segment)], workload);
            let Some((payload, record)) = short else {
                assert_eq!(reached, Ok(()), "{segment}: each class is such a fill");
                continue;
            };
            let why = reached.expect_err(segment);
            let record = format!(
                "a class of the workload gives a payload of {payload} bytes and, with its header, a record \
                 of {record} bytes"
            );
            let bound = "record above the buffer's 16384 bytes and its payload at most 253952";
            assert!(why.contains(&record) && why.contains(bound), "{why}");
            assert!(why.ends_with(super::instant::WORDS), "{why}");
        }
        for other in others {
            let reached = asked(&mut cycle, &[("INSTANT", other)], workload);
            assert_eq!(reached, Ok(()), "{other}: {short:?}");
        }
        let unarmed: [&[(&str, &str)]; 3] = [
            &[("ARM", "control"), ("INSTANT", "segment-write")],
            &[],
            &[("POINT", "segment-write")],
        ];
        for words in unarmed {
            let reached = asked(&mut cycle, words, workload);
            assert_eq!(reached, Ok(()), "{words:?}: {short:?}");
        }
    }
    let source = include_str!("commands.rs");
    let (_, start) = source.split_once("pub(crate) fn start_kinded<").unwrap();
    let (start, _) = start.split_once("\n}\n").unwrap();
    let refusal = "if let Err(why) = reached(var, &shape) {\n                return usage(&why);";
    let steps = [
        "ahead_of_launch(exercise, workload_sha256, &crash)",
        refusal,
        "launch(exercise, held, manifest, units, binder, workload_sha256)",
    ];
    let places = steps.map(|step| start.find(step).unwrap_or_else(|| panic!("{step}")));
    assert!(
        places.is_sorted(),
        "the refusal stands behind the sizing and ahead of the launch: {places:?}"
    );
}

#[test]
fn a_start_behind_an_earlier_start_is_refused_ahead_of_its_launch_where_the_two_differ_in_late_or_in_the_stream_s_rounds()
 {
    use super::super::cell::exercise::{Exercise, composing, open_record, record_name};
    use super::instants::{Given, Instant};
    let _words = composing(Composition::Cache { named: None });
    let mut cycle = custody::Cycle::new();
    let digest = super::super::cell::tools::sha256_of(custody::WORKLOAD);
    let opened = |cycle: &custody::Cycle, ordinal: u64, open: Opened| {
        let accepted = open != Opened::Refused;
        let record = super::super::cell::owner::OpenRecord {
            open,
            reason_code: if accepted { OPENED_COLD } else { "Unloadable" }.to_owned(),
            reason: None,
            generation: accepted.then_some(3),
            session: accepted.then_some((3 << 32) + 2),
            owner_file: false,
            fallback: false,
            unproven: false,
            stop: None,
            cut: None,
        };
        let text = open_record(&cycle.base(), ordinal, &record);
        let name = record_name("open", ordinal);
        state::publish(&cycle.state, &name, text.as_bytes()).unwrap();
    };
    let exercise = |cycle: &custody::Cycle| Exercise::read(&cycle.var()).unwrap();
    let ahead = |cycle: &custody::Cycle, crash: &Given| {
        super::commands::ahead_of_launch(&exercise(cycle), &digest, crash).map(drop)
    };
    let stream = |rounds: u64| Given {
        instant: Some(Instant::Streaming),
        rounds,
        ..Given::default()
    };
    let held = Given {
        instant: Some(Instant::PayloadWrite),
        ..Given::default()
    };
    let late = |timeout_us: u64| Given {
        instant: Some(Instant::Late),
        timeout_us: Some(timeout_us),
        ..Given::default()
    };
    let given = [Given::default(), held, stream(2), stream(3), late(200_000)];
    let admitted = |cycle: &custody::Cycle| given.map(|crash| ahead(cycle, &crash).is_ok());
    cycle.started(1);
    let fills = |cycle: &custody::Cycle, crash: &Given| {
        let carried = super::commands::carried(&exercise(cycle), &digest, crash, None);
        carried
            .expect("premise: the sizing carries the crash by itself")
            .0
            .fills
    };
    assert!(
        fills(&cycle, &late(200_000)) > fills(&cycle, &Given::default()),
        "premise: the round of late refills a key, so late sizes another tenure than no instant does"
    );
    assert_eq!(
        admitted(&cycle),
        [true; 5],
        "a start behind no open record takes any stream and late"
    );
    opened(&cycle, 1, Opened::Refused);
    assert_eq!(
        admitted(&cycle),
        [true; 5],
        "a refused open is no earlier start"
    );
    cycle.started(2);
    opened(&cycle, 2, Opened::Cold);
    assert_eq!(
        admitted(&cycle),
        [true, true, false, false, false],
        "start 2 holds no armed record, so the start behind it takes no stream and no late"
    );
    let refused = ahead(&cycle, &late(200_000)).unwrap_err();
    assert_eq!(
        refused,
        "KESTRIKE_CELL_INSTANT, KESTRIKE_CELL_STREAM_ROUNDS: start 2 of the cycle was armed with no stream, \
         and a start behind it takes the same: it is given late"
    );
    cycle.started(3);
    opened(&cycle, 3, Opened::Cold);
    assert_eq!(super::commands::armed(&exercise(&cycle), &stream(2)), 0);
    assert_eq!(
        admitted(&cycle),
        [false, false, true, false, false],
        "start 3 was armed with a stream of 2 rounds"
    );
    let refused = ahead(&cycle, &stream(3)).unwrap_err();
    assert_eq!(
        refused,
        "KESTRIKE_CELL_INSTANT, KESTRIKE_CELL_STREAM_ROUNDS: start 3 of the cycle was armed with stream \
         rounds 2, and a start behind it takes the same: it is given stream rounds 3"
    );
    let refused = ahead(&cycle, &held).unwrap_err();
    assert!(refused.ends_with("it is given no stream"), "{refused}");
    let unsized_stream = ahead(&cycle, &stream(1_000)).unwrap_err();
    assert!(
        unsized_stream.starts_with("the sizing: "),
        "the sizing refuses ahead of the stream's comparison: {unsized_stream}"
    );
    cycle.started(4);
    opened(&cycle, 4, Opened::Cold);
    assert_eq!(super::commands::armed(&exercise(&cycle), &held), 0);
    let read_back = super::instants::Armed::read(&cycle.state, &cycle.base(), 4);
    let read_back = read_back
        .unwrap()
        .expect("the armed record of the held instant");
    assert_eq!(
        (read_back.instant, read_back.rounds, read_back.pace_ms),
        (Instant::PayloadWrite, None, None),
        "a held instant's armed record reads back with no stream"
    );
    let behind_held = [true, true, false, false, false];
    assert_eq!(
        admitted(&cycle),
        behind_held,
        "a held word sizes nothing, so the start behind it takes a held word or none"
    );
    cycle.started(5);
    opened(&cycle, 5, Opened::Refused);
    assert_eq!(
        admitted(&cycle),
        behind_held,
        "the start behind a refused open stands behind the last accepted one, start 4"
    );
    cycle.started(6);
    opened(&cycle, 6, Opened::Cold);
    assert_eq!(super::commands::armed(&exercise(&cycle), &late(200_000)), 0);
    let behind_late = [false, false, false, false, true];
    assert_eq!(
        admitted(&cycle),
        behind_late,
        "start 6 was armed with late, so the start behind it takes late and nothing else"
    );
    assert_eq!(
        ahead(&cycle, &late(250_000)),
        Ok(()),
        "a timeout sizes nothing, so late behind late is admitted with another timeout"
    );
    let refused = ahead(&cycle, &Given::default()).unwrap_err();
    assert_eq!(
        refused,
        "KESTRIKE_CELL_INSTANT, KESTRIKE_CELL_STREAM_ROUNDS: start 6 of the cycle was armed with late, and a \
         start behind it takes the same: it is given no stream"
    );
    let refused = ahead(&cycle, &stream(1)).unwrap_err();
    assert!(
        refused.ends_with(
            "was armed with late, and a start behind it takes the same: it is given stream rounds 1"
        ),
        "a stream of one round refills as late does and is still another start: {refused}"
    );
    cycle.started(7);
    opened(&cycle, 7, Opened::Refused);
    assert_eq!(
        admitted(&cycle),
        behind_late,
        "the start behind a refused open stands behind the last accepted one, start 6"
    );
}

/// The records that an armed gated owner leaves at a clean end beside its open record: its tenure, ready,
/// endings and end records. Its took record is gone with its hand-back.
const BESIDE_AN_OPEN: [&str; 4] = ["tenure", "ready", "endings", "end"];

fn stream_of(rounds: u64) -> super::instants::Given {
    super::instants::Given {
        instant: Some(super::instants::Instant::Streaming),
        rounds,
        ..super::instants::Given::default()
    }
}

/// `opened_at` publishes the open record of start `ordinal` of `cycle`: a cold open where `accepted`, and a
/// refused one otherwise.
fn opened_at(cycle: &custody::Cycle, ordinal: u64, accepted: bool) {
    use super::super::cell::exercise::{open_record, record_name};
    let open = match accepted {
        true => Opened::Cold,
        false => Opened::Refused,
    };
    let record = super::super::cell::owner::OpenRecord {
        open,
        reason_code: if accepted { OPENED_COLD } else { "Unloadable" }.to_owned(),
        reason: None,
        generation: accepted.then_some(3),
        session: accepted.then_some((3 << 32) + 2),
        owner_file: false,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    };
    let text = open_record(&cycle.base(), ordinal, &record);
    state::publish(&cycle.state, &record_name("open", ordinal), text.as_bytes()).unwrap();
}

/// `streamed` is the cycle that an armed gated start 1 leaves behind a stream of two rounds and a clean end:
/// its start record, an accepted open with the four records of [`BESIDE_AN_OPEN`], and its armed record of two
/// rounds. The tenure record is the cell's own line, which the rule on a takeover's form opens ahead of a
/// launch. Each of the other three holds a line that no reader ahead of a launch opens.
fn streamed() -> custody::Cycle {
    use super::super::cell::exercise::{Exercise, record_name, tenure_record};
    let mut cycle = custody::Cycle::new();
    cycle.started(1);
    opened_at(&cycle, 1, true);
    for kind in BESIDE_AN_OPEN {
        std::fs::write(cycle.state.join(record_name(kind, 1)), b"{}\n").unwrap();
    }
    let tenure = tenure_record(&cycle.base(), 1);
    std::fs::write(cycle.state.join(record_name("tenure", 1)), tenure).unwrap();
    let exercise = Exercise::read(&cycle.var()).unwrap();
    assert_eq!(super::commands::armed(&exercise, &stream_of(2)), 0);
    cycle
}

/// `ahead_of` is the answer of the next start of `cycle` ahead of its launch to each of four words: no
/// instant, a held instant, a stream of two rounds and a stream of three.
fn ahead_of(cycle: &custody::Cycle) -> [Result<(), String>; 4] {
    use super::super::cell::exercise::Exercise;
    use super::instants::{Given, Instant};
    let digest = super::super::cell::tools::sha256_of(custody::WORKLOAD);
    let exercise = Exercise::read(&cycle.var()).unwrap();
    let held = Given {
        instant: Some(Instant::PayloadWrite),
        ..Given::default()
    };
    [Given::default(), held, stream_of(2), stream_of(3)]
        .map(|crash| super::commands::ahead_of_launch(&exercise, &digest, &crash).map(drop))
}

/// `lost` removes from `cycle` the open record of start 1 and each record of [`BESIDE_AN_OPEN`].
fn lost(cycle: &custody::Cycle) {
    use super::super::cell::exercise::record_name;
    for kind in ["open"].into_iter().chain(BESIDE_AN_OPEN) {
        std::fs::remove_file(cycle.state.join(record_name(kind, 1))).unwrap();
    }
}

/// An armed gated start 1 opened, ran a stream of two rounds and ended a fill, and its owner stopped. The
/// directory then lost the start's open record and each record of its owner but the endings entry: the armed
/// record of two rounds and `cell-endings.1` stand. Only the owner of an accepted open writes an endings
/// record, so the entry shows by its name a tenure that the next start stands behind, and the open record
/// that the lookup would answer with is gone. So the next start is refused ahead of its launch by the
/// entry's name, a stream of three rounds among its words, and whatever the entry holds: a whole line,
/// nothing, a cut line or a directory.
#[test]
fn a_start_is_refused_ahead_of_its_launch_where_an_endings_entry_stands_with_no_open_record_of_its_start()
 {
    use super::super::cell::exercise::{composing, record_name};
    let _words = composing(Composition::Cache { named: None });
    let unopened = "cell-endings.1 stands with no open record of its start";
    let whole = &b"{\"form\":1,\"run\":\"made-run-1\",\"cycle\":4,\"start\":1,\"seq\":0}\n"[..];
    for (what, held) in [("whole", whole), ("empty", &b""[..]), ("cut", &whole[..17])] {
        let cycle = streamed();
        lost(&cycle);
        std::fs::write(cycle.state.join(record_name("endings", 1)), held).unwrap();
        let refused = [(); 4].map(|()| Err(unopened.to_owned()));
        assert_eq!(ahead_of(&cycle), refused, "an entry that is {what}");
    }
    let cycle = streamed();
    lost(&cycle);
    std::fs::create_dir(cycle.state.join(record_name("endings", 1))).unwrap();
    for answer in ahead_of(&cycle) {
        let refused = answer.expect_err("a directory at the entry's name");
        assert!(
            refused.contains("InvalidData"),
            "the listing's own refusal of a name that is no regular file: {refused}"
        );
    }
}

/// Controls on cycles whose open records stand. The whole history of the armed start, its open record beside
/// its owner's four other records, holds the next start to the stream of two rounds, as before. So does a
/// later start whose open reads refused beside its tenure and end records: a refused open that stands is
/// passed over. And an entry with no open record of a start older than the accepted open that answers
/// refuses nothing: the lookup ends at that open.
#[test]
fn a_start_ahead_of_its_launch_answers_as_before_where_each_open_record_stands_down_to_the_one_it_answers()
 {
    use super::super::cell::exercise::{Exercise, composing, record_name, tenure_record};
    let _words = composing(Composition::Cache { named: None });
    let admitted = |cycle: &custody::Cycle| ahead_of(cycle).map(|answer| answer.is_ok());
    let same = [false, false, true, false];
    let mut cycle = streamed();
    assert_eq!(admitted(&cycle), same, "start 1 with its open record");
    let [.., another] = ahead_of(&cycle);
    assert_eq!(
        another,
        Err(
            "KESTRIKE_CELL_INSTANT, KESTRIKE_CELL_STREAM_ROUNDS: start 1 of the cycle was armed with \
             stream rounds 2, and a start behind it takes the same: it is given stream rounds 3"
                .to_owned()
        )
    );
    cycle.started(2);
    opened_at(&cycle, 2, false);
    for kind in ["tenure", "end"] {
        std::fs::write(cycle.state.join(record_name(kind, 2)), b"{}\n").unwrap();
    }
    let tenure = tenure_record(&cycle.base(), 2);
    std::fs::write(cycle.state.join(record_name("tenure", 2)), tenure).unwrap();
    assert_eq!(
        admitted(&cycle),
        same,
        "behind a start whose open is refused"
    );
    let mut cycle = custody::Cycle::new();
    cycle.started(1);
    std::fs::write(cycle.state.join(record_name("endings", 1)), b"").unwrap();
    cycle.started(2);
    opened_at(&cycle, 2, true);
    let exercise = Exercise::read(&cycle.var()).unwrap();
    assert_eq!(super::commands::armed(&exercise, &stream_of(2)), 0);
    assert_eq!(
        admitted(&cycle),
        same,
        "an entry below the open that answers"
    );
}

/// An armed gated start 1 opened, ran a stream of two rounds and ended. Start 2 then served under an accepted
/// open of its own, and the directory lost that open record: `cell-endings.2` stands with no open record of
/// its start. The accepted open of start 1 answers for no start above it that served. So the next start, 4,
/// is refused ahead of its launch by the entry's name under each of its four words, and is not held to the
/// two rounds of start 1. A start 3 whose open reads refused, above the entry, is passed over and changes
/// nothing. An end record is no such entry: an owner publishes it behind a refused open as well. So a start
/// 2 that left its end record alone, its refused open gone, is passed over, and start 1 answers.
#[test]
fn a_start_is_refused_ahead_of_its_launch_where_an_endings_entry_with_no_open_stands_above_the_accepted_open_below_it()
 {
    use super::super::cell::exercise::{composing, record_name};
    let _words = composing(Composition::Cache { named: None });
    let unopened = "cell-endings.2 stands with no open record of its start";
    for refused_above in [false, true] {
        let mut cycle = streamed();
        cycle.started(2);
        std::fs::write(cycle.state.join(record_name("endings", 2)), b"").unwrap();
        cycle.started(3);
        if refused_above {
            opened_at(&cycle, 3, false);
        }
        let refused = [(); 4].map(|()| Err(unopened.to_owned()));
        assert_eq!(
            ahead_of(&cycle),
            refused,
            "with a refused open of start 3: {refused_above}"
        );
    }
    let mut cycle = streamed();
    cycle.started(2);
    std::fs::write(cycle.state.join(record_name("end", 2)), b"").unwrap();
    cycle.started(3);
    assert_eq!(
        ahead_of(&cycle).map(|answer| answer.is_ok()),
        [false, false, true, false],
        "behind an end record alone, start 1 holds the next start to its two rounds"
    );
}

#[test]
fn a_gated_start_writes_its_armed_record_behind_a_launch_that_returned_0_and_behind_no_other() {
    use super::instants::{Armed, Instant};
    let host = super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the start's rows need the host's PID namespace");
        return;
    }
    let mut cycle = custody::Cycle::new();
    let manifest = format!(
        "kernel=6.1.0-wc\nconfig_sha256={}\npatch=distribution-unpatched\n\
         module=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1\n",
        "aa".repeat(32),
        "bb".repeat(32)
    );
    let wc = cycle.root.join("wc");
    std::fs::write(&wc, manifest).unwrap();
    std::fs::set_permissions(&wc, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let word = Instant::PayloadWrite.word().to_owned();
    let handed = ("KESTRIKE_CELL_INSTANT".to_owned(), word);
    cycle.vars.extend([handed.clone()]);
    let (var, base) = (cycle.var(), cycle.base());
    let caller = (super::super::cell::commands::own_euid(), (0, &host));
    let units = |_: &super::super::cell::inputs::Base| Lingering {
        ran: Vec::new(),
        stopped: Vec::new(),
        unit: String::new(),
    };
    let started = |ordinal: u64, exit: i32| {
        let launch = |exercise: &super::super::cell::exercise::Exercise| {
            let boot = crate::bind::mappings_tests::sample(None).boot;
            let clocks = (1_000_000, None, None);
            let start =
                super::super::cell::exercise::start_record(&base, ordinal, &boot, clocks, true);
            let name = super::super::cell::exercise::record_name("start", ordinal);
            state::publish(&exercise.base.state, &name, start.as_bytes()).unwrap();
            exit
        };
        super::commands::start_under(&var, caller, units, |exercise, _, _, _, binder, _| {
            assert!(
                binder.passed().contains(&handed),
                "the start's binder hands the unit the word"
            );
            launch(exercise)
        })
    };
    assert_eq!(started(1, 1), 1, "a launch that failed");
    assert_eq!(Armed::read(&cycle.state, &base, 1), Ok(None));
    assert_eq!(started(1, 0), 0);
    let armed = Armed::read(&cycle.state, &base, 1).unwrap().unwrap();
    assert_eq!(armed.instant, Instant::PayloadWrite);
}

#[test]
fn a_checkpoint_s_point_alone_lengthens_the_capture_s_ceiling_to_a_sixteenth_of_the_limit() {
    use super::hold::Armed;
    use super::instant::Instant;
    let default = 1_000_000;
    let today = |armed| super::commands::ceiling(armed, None, 160);
    for point in Instant::POINTS {
        let slot = point.name().starts_with("checkpoint");
        let ceiling = today(Armed::Pointed(point));
        let expected = if slot { 10_000_000_000 } else { default };
        assert_eq!(ceiling, expected, "{}", point.name());
        let later = today(Armed::Later(point, 1));
        assert_eq!(later, default, "{}: a later tenure", point.name());
    }
    let plain = today(Armed::First(Instant::SegmentWrite));
    assert_eq!((plain, today(Armed::Nothing)), (default, default));
    let plan = 60_000_000_000;
    let planned = |armed| super::commands::ceiling(armed, Some(plan), 160);
    for armed in [
        Armed::Pointed(Instant::SuffixWrite),
        Armed::Later(Instant::SuffixWrite, 1),
        Armed::First(Instant::SegmentWrite),
        Armed::Nothing,
    ] {
        assert_eq!(planned(armed), plan, "{armed:?} under the plan's word");
    }
    for point in [Instant::CheckpointWrite, Instant::CheckpointLanded] {
        let own = planned(Armed::Pointed(point));
        assert_eq!(own, 10_000_000_000, "{} keeps its own", point.name());
    }
    let source = include_str!("commands.rs");
    let body = &source[source.find("\nfn tenure(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let passed = "ceiling_ns: ceiling(armed, crash.ceiling_ns, base.limit_s),";
    let counts = [passed, "ceiling_ns:", "TIME_CEILING_NS"].map(|text| body.matches(text).count());
    assert_eq!(
        counts,
        [1, 1, 0],
        "the start's tenure hands the owner its arming's ceiling, or the one its word names"
    );
}

#[test]
fn the_gated_owner_s_road_keeps_the_cause_of_its_tenure_s_end_for_the_end_record() {
    use super::commands::{Owned, Road};
    use super::owner::Recorded;
    let lost = "Exit::Rerun(ControllerEvent): DeviceRequest";
    for ended in [Some("Exit::Rerun(ControllerEvent)"), None] {
        let tenured = Tenured {
            open: Opened::Warm,
            code: String::new(),
            reason: None,
            ended: ended.map(str::to_owned),
            stopped: Stopped::Clean,
            installed: 0,
            record: Recorded::Written,
            start_unsettled: false,
        };
        let mut road = Owned::default();
        assert_eq!(road.0, None, "ahead of the tenure's end");
        road.caused(ended.map(|_| lost.to_owned()));
        let served = road.served(&tenured, (true, true), Some(&Ok(Vec::new())));
        assert_eq!(served, ended.is_none(), "{ended:?}");
        assert_eq!(road.0.as_deref(), ended.map(|_| lost), "{ended:?}");
    }
}

#[test]
fn the_gated_tenure_hands_its_road_the_cause_with_the_halted_driver_s_event_and_the_stop_request() {
    let source = include_str!("commands.rs");
    let body = &source[source.find("\nfn tenure(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let handed = concat!(
        "        (tenured, latched) = takeover::tenured(&mut rig, direct, arming, gated, taking);\n",
        "    }\n",
        "    let stop_requested = requested.load(Ordering::Acquire);\n",
        "    road.caused(cause(\n",
        "        tenured.ended.as_deref(),\n",
        "        halted_event().filter(|_| !latched),\n",
        "        stop_requested,\n",
        "    ));\n",
    );
    assert_eq!(body.matches(handed).count(), 1, "{body}");
    assert_eq!(body.matches("requested.store(true, ").count(), 1, "{body}");
    let device = include_str!("../cell/device.rs");
    let halt = concat!(
        "    fn halt(&mut self, disk: SpdkDisk<'l>) -> Result<(), Cut> {\n",
        "        #[cfg(test)]\n",
        "        held(&disk);\n",
        "        let halted = self.halted(disk);\n",
    );
    assert_eq!(
        device.matches(halt).count(),
        1,
        "the event is kept ahead of the quiesce"
    );
    let stopped = concat!(
        "    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {\n",
        "        self.halt(disk.into_inner())\n",
        "    }\n",
    );
    assert_eq!(
        device.matches(stopped).count(),
        1,
        "the gated tenure's stop reaches the halt that keeps the event"
    );
    assert_eq!(device.matches("self.halt(disk.into_inner())").count(), 1);
    assert_eq!(device.matches("disk.quiesce()").count(), 1);
    let quiesce = device.find("disk.quiesce()").unwrap();
    let halted = device
        .find("\n    fn halted(&mut self, mut disk: SpdkDisk<'l>)")
        .unwrap();
    assert!(
        halted < quiesce,
        "the quiesce stands in the step behind the kept event"
    );
}
