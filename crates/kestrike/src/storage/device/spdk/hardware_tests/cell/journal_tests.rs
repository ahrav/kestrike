super::binding::head_form! {
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::cap::Capped;
use super::clocked::{Clocked, Clocks};
use super::binding::Journal;
use super::journal::{Ended, Refusals};
use super::ops::{Class, Local, Op, Ops, Outcome, Request, key_bytes};
use super::owner::{Shape, Storages, Tenure, clean_stop_journaled, open, stop};
use super::owner_tests::{Scratch, zero};
use super::sim::Sim;
use crate::failover::records::{Layout, ShardRecord, delta_blocks};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::device::sim::{Captured, Fault, SimControl, SimDisk, Stage};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::test_platform::TestPlatform;
use crate::storage::store::Key;
use crate::storage::store::sim::Arm;
use crate::storage::{CacheVersion, CaptureConfig, DeviceStatus, IO_UNIT, Operation, Storage};

pub(super) const SEED: u64 = 9;
const KEYS: u64 = 12;
const REFILLED: u64 = 512;
const TURNS: usize = 4096;

fn shape() -> Shape {
    Shape {
        bytes: 64 << 20,
        keys: 400,
        classes: vec![Class {
            metadata: 64,
            body: 4096,
        }],
        concurrency: 2,
        record: None,
        cpus: None,
    }
}

fn bounds(queue_blocks: usize, uncertified: u64) -> SuffixBounds {
    SuffixBounds {
        limits: SuffixLimits {
            flush_ns: 1,
            rest_ns: 0,
            queue_blocks,
            oldest_ns: 1 << 40,
            uncertified,
        },
        step: 8,
        margin: 5,
    }
}

fn capture(storage: &Storage<TestPlatform>) -> CaptureConfig {
    let slots = storage.pool().records().len();
    CaptureConfig {
        n_max: slots,
        slot_bound: slots,
        byte_trigger: u64::MAX,
        time_ceiling_ns: 60_000_000_000,
        paced_unit_ns: 100_000,
        fast_unit_ns: 100_000,
        decision_ns: 1,
        max_removals_per_second: 1,
        q_cap: slots,
        extent_words: slots,
    }
}

type Ticks = Box<dyn Fn() -> Option<u64>>;

fn ticking(every: u64) -> (Rc<Cell<u64>>, Ticks) {
    let tick = Rc::new(Cell::new(5_000_000_000));
    let (read, calls) = (Rc::clone(&tick), Cell::new(0u64));
    let ticks = move || {
        calls.set(calls.get() + 1);
        if calls.get().is_multiple_of(every) {
            read.set(read.get() + 1_000_000);
        }
        Some(read.get())
    };
    (tick, Box::new(ticks))
}

pub(crate) fn clocks() -> (Rc<Cell<u64>>, Clocks) {
    clocks_stepping(1)
}

pub(super) fn clocks_stepping(every: u64) -> (Rc<Cell<u64>>, Clocks) {
    let (tick, ticks) = ticking(every);
    let open = Box::new(|_: &dyn Fn() -> bool| Ok(ScriptedClock::trusted()));
    (tick, Clocks::over(open, ticks))
}

fn watched(rig: &mut Sim<'_>) -> Rc<RefCell<Option<SimControl>>> {
    let kept = Rc::new(RefCell::new(None));
    let keep = Rc::clone(&kept);
    rig.watch = Some(Box::new(move |control| {
        if let Some(control) = control {
            keep.borrow_mut().get_or_insert_with(|| control.clone());
        }
    }));
    kept
}

pub(super) fn fill(key: u64, version: u64) -> Request {
    Request {
        op: Op::Fill,
        key,
        version,
        class: 0,
    }
}

fn get(key: u64) -> Request {
    Request {
        op: Op::Get,
        ..fill(key, 1)
    }
}

fn sent(ops: &mut impl Ops, id: u64, request: Request, each: &mut dyn FnMut()) -> Option<Outcome> {
    if let Some(outcome) = ops.start(id, request) {
        return Some(outcome);
    }
    let mut ended = Vec::new();
    for _ in 0..TURNS {
        each();
        ops.step(&mut ended);
        if let Some(&(at, outcome)) = ended.first() {
            assert_eq!((at, ended.len()), (id, 1), "{ended:?}");
            return Some(outcome);
        }
        if ops.ended().is_some() {
            return None;
        }
    }
    None
}

fn journal_units(layout: &Layout) -> std::ops::Range<u64> {
    let first = layout.units - delta_blocks(layout);
    first * IO_UNIT as u64..layout.units * IO_UNIT as u64
}

fn journal_writes(control: &SimControl, layout: &Layout) -> Vec<u64> {
    let region = journal_units(layout);
    let capture = control.capture();
    assert!(!capture.overflow, "the capture holds every event");
    let write = |event: &Captured| match *event {
        Captured::Submitted {
            operation: Operation::Write,
            device,
            ..
        } if region.contains(&device.start()) => Some(device.start()),
        _ => None,
    };
    capture.events.iter().filter_map(write).collect()
}

fn held_journal_writes(
    control: &SimControl,
    layout: &Layout,
    held: &mut Vec<crate::storage::CommandToken>,
) {
    let region = journal_units(layout);
    let submitted = control.capture().events;
    for token in control.ready(Stage::Execute) {
        let journal = submitted.iter().any(|event| match *event {
            Captured::Submitted {
                token: at,
                operation: Operation::Write,
                device,
                ..
            } => at == token && region.contains(&device.start()),
            _ => false,
        });
        if journal && !held.contains(&token) {
            control.hold(token);
            held.push(token);
        }
    }
}

type Rigged<'c, 'r, 'a> = Clocked<'c, 'r, Sim<'a>>;
type Opened<'s, 'a> = Tenure<'s, 'a, Capped<SimDisk>>;

fn cold<'s, 'a>(
    rig: &mut Rigged<'_, '_, 'a>,
    dir: &std::path::Path,
    storages: &'s Storages,
) -> Opened<'s, 'a> {
    let (record, tenure) = open(rig, dir, &shape(), storages, &mut || Ok(()));
    tenure.unwrap_or_else(|| panic!("{record:?}"))
}

fn journaled<'a>(
    rig: &mut Rigged<'_, '_, 'a>,
    tenure: &mut Opened<'_, 'a>,
    bounds: SuffixBounds,
    tick: &Rc<Cell<u64>>,
) -> Result<Journal, super::owner::Cut> {
    journaled_at(rig, tenure, bounds, &mut || Some(tick.get()))
}

fn journaled_at<'a>(
    rig: &mut Rigged<'_, '_, 'a>,
    tenure: &mut Opened<'_, 'a>,
    bounds: SuffixBounds,
    now: &mut dyn FnMut() -> Option<u64>,
) -> Result<Journal, super::owner::Cut> {
    let layout = shape().admitted().unwrap();
    let storage = tenure.volume().storage();
    let (volume, _) = tenure.parts();
    Journal::opened(
        rig,
        volume,
        (layout, bounds, capture(storage)),
        (now, &mut || Ok(())),
    )
}

fn idled(ops: &mut impl Ops, turns: usize) {
    let mut ended = Vec::new();
    for _ in 0..turns {
        ops.step(&mut ended);
        assert_eq!(ended, [], "an operation ended with none in flight");
    }
}

#[test]
fn each_acknowledged_fill_has_its_record_and_the_device_holds_the_logs_blocks() {
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let control = watched(&mut sim);
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let layout = shape().admitted().unwrap();
    let storage = tenure.volume().storage();
    let session = tenure.volume().session();
    let mut journal = journaled(&mut rig, &mut tenure, bounds(8, 8), &tick).unwrap();
    let record = *journal.record();
    let named = record
        .checkpoint
        .expect("the opening published a checkpoint");
    assert_eq!((named.session, journal.counts().publications), (session, 1));
    let suffix = record
        .ancestry
        .as_slice()
        .last()
        .expect("the opening reserved a suffix");
    assert_eq!((suffix.session, suffix.start), (session, record.cut));
    let start = storage.with_suffix(|log| (log.is_open(), log.recorded().start));
    assert_eq!(start, Ok((true, record.cut)));

    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    for key in 0..4 {
        let closed = sent(&mut ops, key, fill(key, 1), &mut || {});
        assert_eq!(
            closed,
            Some(Outcome::Error),
            "fill {key} with no journal handed over"
        );
    }
    drop(ops);
    let unhanded = storage.with_suffix(|log| log.next_seq()).unwrap();
    assert_eq!(unhanded, 4, "each publication appended its record");

    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.journal = Some(&mut journal);
    for key in 0..KEYS {
        let acked = sent(&mut ops, KEYS + key, fill(key, 2), &mut || {});
        assert_eq!(acked, Some(Outcome::Acked), "fill {key}");
        let records = storage.with_suffix(|log| log.next_seq()).unwrap();
        assert_eq!(
            records,
            unhanded + key + 1,
            "the record stands at the acknowledgment"
        );
    }
    idled(&mut ops, 64);
    drop(ops);
    assert_eq!(journal.counts().records, KEYS);
    let (head, durable) = storage
        .with_suffix(|log| (log.head(), log.durable()))
        .unwrap();
    assert_eq!(head, durable, "each sealed block is written");
    let control = control.borrow().clone().expect("the rig attached a driver");
    let mut written = journal_writes(&control, &layout);
    written.sort_unstable();
    written.dedup();
    assert_eq!(written.len() as u64, durable - record.cut, "{written:?}");
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn store_before_log_a_load_past_the_uncertified_bound_runs_on_under_ends_the_store_holds() {
    const FILLS: u64 = 20;
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let storage = tenure.volume().storage();
    let mut journal = journaled(&mut rig, &mut tenure, bounds(8, 8), &tick).unwrap();
    let start = journal.record().cut;

    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let uncertified: Vec<_> = (0..FILLS)
        .map(|nth| sent(&mut ops, nth, fill(nth % KEYS, 1 + nth / KEYS), &mut || {}))
        .collect();
    drop(ops);
    let refused = uncertified
        .iter()
        .position(|&outcome| outcome == Some(Outcome::Refused));
    assert_eq!(refused, Some(8), "{uncertified:?}");
    let certified = storage.with_suffix(|log| log.recorded().certified);
    assert_eq!(
        certified,
        Ok(start),
        "no step ran with no journal handed over"
    );

    for nth in 0..FILLS {
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
        ops.journal = Some(&mut journal);
        ops.again = true;
        let request = fill(nth % KEYS, 9 + nth / KEYS);
        let acked = sent(&mut ops, FILLS + nth, request, &mut || {});
        assert_eq!(acked, Some(Outcome::Acked), "fill {nth}");
        assert_eq!(ops.ended(), None);
        drop(ops);
        let log = storage.with_suffix(|log| log.recorded()).unwrap();
        let stored = journal.record().ancestry.as_slice().last().copied();
        let stored = stored.expect("the store holds the tenure's suffix");
        assert!(
            log.certified <= stored.certified && log.end <= stored.end,
            "behind fill {nth} the log reads {log:?} over the store's {stored:?}"
        );
    }
    let sealed = storage.with_suffix(|log| log.head() - start).unwrap();
    assert!(sealed > 8 + 8, "{sealed} blocks sealed");
    let stored = journal
        .record()
        .ancestry
        .as_slice()
        .last()
        .copied()
        .unwrap();
    assert!(stored.certified > start + 8, "{stored:?}");
    assert!(journal.counts().steps > 0, "{:?}", journal.counts());
    stop(&mut rig, tenure).unwrap();
}

fn loaded(ops: &mut impl Ops, each: &mut dyn FnMut()) -> (u64, Option<Outcome>) {
    let keys = shape().keys;
    for key in 0..keys {
        let outcome = sent(ops, key, fill(key, 1), each);
        if outcome != Some(Outcome::Acked) {
            return (key, outcome);
        }
    }
    (keys, Some(Outcome::Acked))
}

#[test]
fn held_journal_writes_refuse_fills_by_the_queue_and_the_load_takes_them_later() {
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let control = watched(&mut sim);
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let layout = shape().admitted().unwrap();
    let storage = tenure.volume().storage();
    let mut journal = journaled(&mut rig, &mut tenure, bounds(4, 8), &tick).unwrap();
    let control = control.borrow().clone().expect("the rig attached a driver");
    let mut held = Vec::new();

    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.journal = Some(&mut journal);
    let mut hold = || held_journal_writes(&control, &layout, &mut held);
    let (acked, refused) = loaded(&mut ops, &mut hold);
    assert_eq!(refused, Some(Outcome::Refused), "behind {acked} fills");
    let waiting = storage.suffix_backlog().expect("the log is open");
    assert_eq!(
        (waiting.blocks, waiting.limit),
        (4, 4),
        "behind {acked} fills"
    );

    ops.again = true;
    assert_eq!(ops.start(900, fill(acked, 1)), None);
    let mut ended = Vec::new();
    for _ in 0..64 {
        hold();
        ops.step(&mut ended);
    }
    assert_eq!(ended, [], "the load keeps the refused fill on offer");
    assert_eq!(held.len(), 1, "the journal cell holds one block's write");
    control.release(held[0]);
    let later = (0..TURNS).find_map(|_| {
        ops.step(&mut ended);
        ended.first().copied()
    });
    assert_eq!(later, Some((900, Outcome::Acked)));
    drop(ops);
    let refusals = journal.counts().refusals;
    assert!(refusals.queue >= 2, "{refusals:?}");
    let others = Refusals {
        queue: 0,
        ..refusals
    };
    assert_eq!(others, Refusals::default());
    let counts = journal.counts();
    assert_eq!(counts.records, acked + 1);
    let object = classes[0].staged() as u64;
    assert_eq!(counts.acked_bytes, counts.records * object);
    let refused = refusals.queue + refusals.unread;
    assert_eq!(counts.staged_bytes, (counts.records + refused) * object);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_fill_past_the_certified_end_is_refused_by_the_certificate() {
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let control = watched(&mut sim);
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let layout = shape().admitted().unwrap();
    let storage = tenure.volume().storage();
    let mut journal = journaled(&mut rig, &mut tenure, bounds(8, 3), &tick).unwrap();
    let control = control.borrow().clone().expect("the rig attached a driver");
    let mut held = Vec::new();

    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.journal = Some(&mut journal);
    let mut hold = || held_journal_writes(&control, &layout, &mut held);
    let (acked, refused) = loaded(&mut ops, &mut hold);
    assert_eq!(refused, Some(Outcome::Refused), "behind {acked} fills");
    drop(ops);
    let ends = storage
        .with_suffix(|log| (log.head(), log.recorded()))
        .unwrap();
    assert_eq!(ends.0 + 1, ends.1.certified + 3, "{ends:?}");
    let counted = Refusals {
        certificate: 1,
        ..Refusals::default()
    };
    assert_eq!(journal.counts().refusals, counted);
    held.iter().for_each(|&token| control.release(token));
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn one_set_a_tenure_a_stop_publishes_beside_the_named_slot_and_a_failed_pass_quarantines_its_own() {
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let control = watched(&mut sim);
    let media = Rc::clone(&sim.media);
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let layout = shape().admitted().unwrap();
    let mut journal = journaled(&mut rig, &mut tenure, bounds(8, 8), &tick).unwrap();
    let control = control.borrow().clone().expect("the rig attached a driver");
    let opening = journal.record().checkpoint.unwrap();
    let slot = |slot: u32| {
        let first = layout.prefix_unit(slot, 0).unwrap() as usize * IO_UNIT;
        first..first + layout.slot_units as usize * IO_UNIT
    };
    let named = media.borrow()[slot(opening.slot)].to_vec();

    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.journal = Some(&mut journal);
    for key in 0..KEYS {
        assert_eq!(
            sent(&mut ops, key, fill(key, 1), &mut || {}),
            Some(Outcome::Acked)
        );
    }
    drop(ops);

    let mut now = || Some(tick.get());
    let (volume, _) = tenure.parts();
    let last = journal.stopped(&mut rig, volume, (&mut now, &mut || Ok(())));
    assert_eq!(
        last,
        Ok(Some(Ended::Published {
            members: KEYS as usize
        }))
    );
    let published = *journal.record();
    let stop_named = published.checkpoint.unwrap();
    assert_ne!(stop_named.slot, opening.slot);
    assert_eq!(
        media.borrow()[slot(opening.slot)],
        named[..],
        "the named slot's units"
    );
    let head = volume.storage().with_suffix(|log| log.head()).unwrap();
    assert_eq!(published.cut, head, "the cut stands behind the last block");

    let others = (0..layout.slots).filter(|&at| at != stop_named.slot);
    let regions: Vec<_> = others.map(slot).collect();
    let mut failing = || {
        regions.iter().for_each(|region| {
            failed_unit_writes(&control, region);
        });
        Some(tick.get())
    };
    let failed = journal.stopped(&mut rig, volume, (&mut failing, &mut || Ok(())));
    assert!(
        matches!(failed, Ok(Some(Ended::Quarantined(_)))),
        "{failed:?}"
    );
    assert_eq!(journal.record().checkpoint, Some(stop_named));
    assert_eq!(
        (
            journal.counts().passes,
            journal.counts().publications,
            journal.counts().quarantined
        ),
        (3, 2, 1)
    );
    let again = journal.stopped(&mut rig, volume, (&mut now, &mut || Ok(())));
    let published = Ok(Some(Ended::Published {
        members: KEYS as usize,
    }));
    assert_eq!(again, published, "the set takes a slot a second time");
    assert_ne!(journal.record().checkpoint, Some(stop_named));
    stop(&mut rig, tenure).unwrap();
}

/// Faults each ready write whose first byte lies in `region`, and returns whether one was.
fn failed_unit_writes(control: &SimControl, region: &std::ops::Range<usize>) -> bool {
    let mut faulted = false;
    let submitted = control.capture().events;
    for token in control.ready(Stage::Execute) {
        let unit = submitted.iter().any(|event| match *event {
            Captured::Submitted {
                token: at,
                operation: Operation::Write,
                device,
                ..
            } => at == token && region.contains(&(device.start() as usize)),
            _ => false,
        });
        if unit {
            let fault = Fault::Status(DeviceStatus::Kernel(-5));
            faulted |= control.try_fault(token, fault).is_ok();
        }
    }
    faulted
}

#[test]
fn publish_before_suffix_an_opening_whose_publication_fails_opens_no_log() {
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let control = watched(&mut sim);
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let layout = shape().admitted().unwrap();
    let storage = tenure.volume().storage();
    let control = control.borrow().clone().expect("the rig attached a driver");
    let first = layout.prefix_unit(0, 0).unwrap() as usize * IO_UNIT;
    let slots = first..first + (layout.slots * layout.slot_units) as usize * IO_UNIT;
    let mut failing = || {
        failed_unit_writes(&control, &slots);
        Some(tick.get())
    };
    let refused = journaled_at(&mut rig, &mut tenure, bounds(8, 8), &mut failing);
    let cut = refused.err().expect("the opening's pass failed").what;
    assert!(cut.starts_with("unit 0: "), "{cut}");
    assert_eq!(storage.with_suffix(|log| log.is_open()), Ok(false));
    let blocks = journal_writes(&control, &layout);
    assert!(blocks.is_empty(), "blocks written at {blocks:?}");
    stop(&mut rig, tenure).unwrap();
}

pub(crate) fn journaled_plan() -> super::phases::Plan {
    let mut plan = super::phases_tests::planned(200_000);
    let record = super::shape::Record::journaled(None, plan.shape.concurrency, "ebs");
    plan.shape.record = Some(record);
    plan
}

pub(crate) fn run_of(plan: &super::phases::Plan, tape: &str) -> (super::phases::Ran, Clocks) {
    use super::phases::{End, gated_pooled};
    let (scratch, tape) = (Scratch::new(), super::tape::Tape::parse(tape).unwrap());
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let (_, clocks) = clocks();
    let now = Cell::new(super::phases_tests::FIRST_US);
    let clock = || {
        now.set(now.get() + 250);
        Some(now.get())
    };
    let taken = (None, End::Refill, Some(&clocks));
    let ran = gated_pooled(&mut rig, scratch.path(), plan, &tape, clock, None, taken);
    (ran, clocks)
}

#[test]
fn a_run_under_the_plan_s_journal_ends_whole_and_its_restart_opens_warm_from_the_store_s_record() {
    let plan = journaled_plan();
    let layout = plan.shape.admitted().unwrap();
    assert_eq!((layout.slots, delta_blocks(&layout) >= 256), (4, true), "{layout:?}");
    let (ran, _) = run_of(&plan, super::phases_tests::WARM_TAPE);
    assert_eq!(ran.cut.as_ref().map(|cut| cut.what.as_str()), None);
    let opens: Vec<_> = ran.opens.iter().map(|open| (open.open, open.reason_code.as_str())).collect();
    let (cold, warm) = (super::owner::Opened::Cold, super::owner::Opened::Warm);
    assert_eq!(opens, [(cold, "Open"), (warm, "Open"), (cold, "Open")]);
    let rows = ran.samples.text();
    for word in ["\"error\"", "\"mismatched\"", "\"refused\""] {
        assert!(!rows.contains(word), "a row reads {word}");
    }
    let opening = ran.journal.opening.expect("the refill's journal opened");
    assert_eq!(opening.region, delta_blocks(&layout));
    assert_eq!((opening.share_bytes, opening.share_interval), (64 << 20, 1_000_000));
    let phases: Vec<&str> = ran.journal.phases.iter().map(|(phase, _)| *phase).collect();
    let listed = ["open", "load", "steady", "saturation", "open", "restart", "open", "refill"];
    assert_eq!(phases, listed);
    let counts = |at: usize| ran.journal.phases[at].1.counts;
    let load = counts(1);
    assert_eq!((load.records, load.publications, load.passes), (plan.population, 1, 1));
    let (resumed, restart) = (counts(4), counts(5));
    assert_eq!((resumed.passes, resumed.publications), (0, 0), "a warm tenure publishes none at its opening");
    assert_eq!(restart.records, 1, "the restart's one fill of a new key");
    assert_eq!(counts(7).records, plan.population);
    let load = ran.journal.phases[1].1.since(&ran.journal.phases[0].1);
    assert_eq!(load["records"], plan.population);
    assert_eq!(load["publications"], 0, "the opening's publication stands ahead of the load");
    assert!(load["store_step_ns"].as_u64() > Some(0), "{load}");
    assert_eq!(load["fill_bytes_acknowledged"], load["fill_bytes_staged"]);
}

pub(super) fn planned_shape(keys: u64) -> Shape {
    let shape = Shape {
        bytes: 512 << 20,
        keys,
        classes: vec![Class {
            metadata: 64,
            body: 2048,
        }],
        concurrency: 2,
        record: None,
        cpus: None,
    };
    let record = super::shape::Record::journaled(None, shape.concurrency, "ebs");
    Shape {
        record: Some(record),
        ..shape
    }
}

fn filled_to_the_end(keys: u64, every: u64) -> (u64, Option<String>, (u64, u64, u64), u64) {
    let shape = planned_shape(keys);
    let scratch = Scratch::new();
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    zero(&mut sim, scratch.path(), &shape).unwrap();
    let (_, clocks) = clocks_stepping(every);
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let layout = shape.admitted().unwrap();
    let storage = tenure.volume().storage();
    let (volume, _) = tenure.parts();
    let mut journal = Journal::begun(&mut rig, volume, (layout, None), &mut || Ok(())).unwrap();
    journal.held = true;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.journal = Some(&mut journal);
    ops.again = true;
    let (mut acked, mut waits) = (0, 0);
    let unended = loop {
        let request = fill(acked % keys, 1 + acked / keys);
        match sent(&mut ops, acked + (waits << 32), request, &mut || {}) {
            Some(Outcome::Acked) => (acked, waits) = (acked + 1, 0),
            Some(Outcome::Refused) if ops.ended().is_none() && waits < 64 => {
                idled(&mut ops, 4);
                waits += 1;
            }
            other => break other,
        }
    };
    assert_eq!(unended, None, "behind {acked} fills");
    let ended = ops.ended();
    drop(ops);
    let ends = storage
        .with_suffix(|log| (log.head(), log.bound(), log.recorded().start))
        .unwrap();
    assert_eq!(journal.counts().records, acked);
    assert_eq!(journal.counts().refusals.capacity, 1, "{:?}", journal.counts());
    stop(&mut rig, tenure).unwrap();
    (acked, ended, ends, journal.region())
}

#[test]
fn a_journal_runs_under_the_bounds_and_the_pace_that_the_host_s_plan_holds_for_its_device_s_kind() {
    use crate::host::plan::{planned_pace, planned_suffix};
    use crate::storage::volume_fixture::facts_for;
    let shape = planned_shape(400);
    let layout = shape.admitted().unwrap();
    let under = |word: Option<&str>| {
        let record = super::shape::Record::journaled(None, shape.concurrency, word.unwrap_or("ebs"));
        let shape = Shape { record: Some(record), ..shape.clone() };
        let (_, config, _) = shape.plan(false).unwrap();
        let storage = shape.storage(false).unwrap();
        let facts = word.map(|word| {
            let mut facts = facts_for(shape.bytes, 131_072);
            (facts.kind, _) = crate::host::plan::planned_shape(word);
            facts
        });
        let (_, bounds, capture) = Journal::planned(layout, &storage, facts.as_ref()).unwrap();
        let io = config.volume().recovery.io;
        let pace = [capture.paced_unit_ns, capture.fast_unit_ns, io.bytes, io.interval];
        (bounds, pace)
    };
    for word in ["ebs", "nvme", "hdd"] {
        assert_eq!(under(Some(word)), (planned_suffix(word), planned_pace(word)), "{word}");
    }
    let (nvme, pace) = under(Some("nvme"));
    let stated = (nvme.limits.uncertified, nvme.step, nvme.margin, nvme.limits.flush_ns);
    assert_eq!((stated, pace[2]), ((256, 256, 128, 250_000), 200_000_000));
    assert_eq!(under(None), under(Some("ebs")));
}

#[test]
fn a_run_that_publishes_no_pass_ends_where_the_region_of_its_journal_ends() {
    let _memory = crate::host::plan::tests::holding_mib(360);
    for (keys, concurrency, blocks) in [(50_000, 64, 16_387), (64, 1, 259)] {
        let (acked, ended, (head, bound, start), region) = filled_to_the_end(keys, concurrency);
        assert_eq!(ended.as_deref(), Some("journal-full: capacity"), "{keys} keys");
        assert_eq!(region, blocks, "{keys} keys");
        let held = head - start;
        assert!(
            held <= blocks && held + 1 >= blocks,
            "the log holds {held} blocks behind {start} in a region of {blocks}, bound {bound}"
        );
        assert!(acked + 59 >= blocks, "{acked} fills over {blocks} blocks");
    }
}

#[test]
fn a_load_s_last_block_is_written_in_its_drain_and_a_steady_phase_of_hits_alone_writes_none() {
    let plan = super::phases::Plan {
        steady_s: 1,
        ..journaled_plan()
    };
    let (ran, _) = run_of(&plan, super::phases_tests::WARM_TAPE);
    assert_eq!(ran.cut.as_ref().map(|cut| cut.what.as_str()), None);
    let reading = |at: usize| ran.journal.phases[at];
    let (opened, load, steady) = (reading(0), reading(1), reading(2));
    assert_eq!((opened.0, load.0, steady.0), ("open", "load", "steady"));
    let (drained, drain) = ran.journal.drains[0];
    assert_eq!(drained, "load");
    assert_eq!(load.1.counts.records, plan.population);
    let written = |reading: super::journal::Reading| reading.blocks.unwrap();
    assert!(
        written(drain.reading) > written(load.1),
        "the block of the load's last fill is written behind the load's end: {load:?} {drain:?}"
    );

    let phases = ran.journal.phased();
    let count = |phase: &str, key: &str| phases[phase][key].as_u64().unwrap();
    let whole = written(steady.1) - written(opened.1);
    assert_eq!(count("load", "blocks") + count("load", "drain_blocks"), whole);
    assert_eq!(count("load", "blocks"), written(load.1) - written(opened.1));
    assert_eq!(phases["load"]["drain"], "whole");
    let ended = ran.samples.spanned("load").unwrap().end_us;
    let begun = ran.samples.spanned("steady").unwrap().begin_us;
    let span = count("load", "drain_us");
    assert!(
        (250..=begun - ended - 500).contains(&span),
        "a drain of {span} us between the load's end {ended} and the steady phase's begin {begun}"
    );

    let none = [
        "blocks",
        "records",
        "fill_bytes_staged",
        "store_steps",
        "store_step_ns",
        "drain_blocks",
        "drain_store_steps",
        "drain_store_step_ns",
    ];
    for key in none {
        assert_eq!(count("steady", key), 0, "the steady phase's three hits: {key}");
    }
    assert_eq!(phases["steady"]["drain"], "whole");
}

#[test]
fn a_drain_that_a_cut_ended_reads_partial_and_one_that_a_cut_left_out_reads_none() {
    use super::journal::{Counts, Drain, Journaled, Reading};
    use serde_json::json;
    let reading = |blocks: u64, steps: u64| Reading {
        blocks: Some(blocks),
        counts: Counts {
            steps,
            ..Counts::default()
        },
    };
    let journaled = Journaled {
        opening: None,
        phases: vec![
            ("open", reading(2, 1)),
            ("load", reading(9, 5)),
            ("steady", reading(15, 8)),
            ("saturation", reading(15, 8)),
        ],
        drains: vec![
            ("load", Drain { us: Some(700), reading: reading(12, 7) }),
            ("steady", Drain { us: None, reading: reading(15, 8) }),
        ],
    };
    let phases = journaled.phased();
    let keys = ["drain", "drain_us", "blocks", "drain_blocks", "store_steps", "drain_store_steps"];
    let read = |phase: &str| keys.map(|key| phases[phase][key].clone());
    let (whole, partial, none) = (json!("whole"), json!("partial"), json!("none"));
    assert_eq!(read("load"), [whole, json!(700), json!(7), json!(3), json!(4), json!(2)]);
    assert_eq!(read("steady"), [partial, json!(null), json!(3), json!(0), json!(1), json!(0)]);
    assert_eq!(read("saturation"), [none, json!(null), json!(0), json!(0), json!(0), json!(0)]);
    assert_eq!(phases.len(), 3, "the opening is no phase");
}

struct Refilling<'r, 'a> {
    sim: &'r mut Sim<'a>,
    refill: Rc<Cell<bool>>,
}

impl<'a> super::phases::Bench<'a> for Refilling<'_, 'a> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut super::phases::Runner<'_, C>,
        stretch: super::phases::Stretch,
    ) -> Result<(), super::owner::Cut> {
        self.refill.set(stretch == super::phases::Stretch::Refill);
        self.sim.over(run, stretch)
    }

    fn draw(&mut self, opens: usize) -> Result<(), super::owner::Cut> {
        self.sim.draw(opens)
    }
}

fn refilled_held(plan: &super::phases::Plan, tape: &str) -> super::phases::Ran {
    use super::phases::{End, gated_pooled};
    let layout = plan.shape.admitted().unwrap();
    let (scratch, tape) = (Scratch::new(), super::tape::Tape::parse(tape).unwrap());
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let latest: Rc<RefCell<Option<SimControl>>> = Rc::new(RefCell::new(None));
    let keep = Rc::clone(&latest);
    sim.watch = Some(Box::new(move |control| *keep.borrow_mut() = control.cloned()));
    let refill = Rc::new(Cell::new(false));
    let mut bench = Refilling {
        sim: &mut sim,
        refill: Rc::clone(&refill),
    };
    let (_, clocks) = clocks();
    let now = Cell::new(super::phases_tests::FIRST_US);
    let held = RefCell::new(Vec::new());
    let payload = layout.units * IO_UNIT as u64;
    let fill = |event: &Captured| match *event {
        Captured::Submitted {
            operation: Operation::Write,
            device,
            ..
        } => device.start() >= payload,
        _ => false,
    };
    let clock = || {
        if refill.get()
            && let Some(control) = latest.borrow().as_ref()
            && control.capture().events.iter().any(fill)
        {
            held_journal_writes(control, &layout, &mut held.borrow_mut());
        }
        now.set(now.get() + 250);
        Some(now.get())
    };
    let taken = (None, End::Refill, Some(&clocks));
    let ran = gated_pooled(&mut bench, scratch.path(), plan, &tape, clock, None, taken);
    assert!(!held.borrow().is_empty(), "the refill's journal writes stand held");
    ran
}

#[test]
fn a_refill_s_drain_that_a_held_block_cuts_reads_partial_with_no_span() {
    let ran = refilled_held(&journaled_plan(), super::phases_tests::WARM_TAPE);
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str()).unwrap_or_default();
    assert!(cut.starts_with("journal: a block stands unwritten"), "{cut}");
    let phases = ran.journal.phased();
    let refill = &phases["refill"];
    assert_eq!(refill["records"], 8, "each fill of the refill is acknowledged ahead of its drain");
    let drain = (&refill["drain"], &refill["drain_us"]);
    assert_eq!(drain, (&"partial".into(), &serde_json::Value::Null), "{refill}");
    for phase in ["load", "steady", "saturation", "restart"] {
        assert_eq!(phases[phase]["drain"], "whole", "{phase}");
        assert!(phases[phase]["drain_us"].as_u64() > Some(0), "{phase}");
    }
}

fn tape_of(fills: u64) -> String {
    let header = super::phases_tests::WARM_TAPE.lines().next().unwrap();
    let mut tape = format!("{header}\n{{\"section\":\"load\",\"rows\":{fills}}}\n");
    for key in 0..fills {
        tape.push_str(&format!("[null,\"fill\",{key},0,1]\n"));
    }
    tape.push_str("{\"section\":\"open\",\"rows\":9,\"rate\":3}\n");
    for row in 0..9u64 {
        tape.push_str(&format!("[{},\"get\",{row},0,1]\n", row * 1_000_000 / 3));
    }
    tape.push_str(&format!("{{\"section\":\"saturation\",\"rows\":{fills}}}\n"));
    for key in 0..fills {
        tape.push_str(&format!("[null,\"get\",{key},0,1]\n"));
    }
    tape
}

/// The refused fill is offered again behind a pause. A cut inside the pause finds no fill on offer, so the case takes the
/// first of eight populations whose cut falls on an offer.
#[test]
fn a_refill_cut_with_a_refused_fill_on_offer_names_its_key_and_reads_no_drain() {
    let cut_of = |ran: &super::phases::Ran| {
        let cut = ran.cut.as_ref();
        cut.map(|cut| cut.what.clone()).unwrap_or_default()
    };
    let mut cuts = Vec::new();
    let offered = (REFILLED..).step_by(128).take(8).find_map(|refilled| {
        let mut plan = journaled_plan();
        (plan.population, plan.shape.keys, plan.refill_cap_s) = (refilled, refilled + 9, 1);
        let ran = refilled_held(&plan, &tape_of(refilled));
        let cut = cut_of(&ran);
        let named = cut.strip_prefix("refill-cap; refill: fill of key ");
        let key = named.and_then(|rest| rest.split(' ').next()?.parse::<u64>().ok());
        cuts.push(cut);
        key.map(|key| (ran, key))
    });
    let (ran, key) = offered.unwrap_or_else(|| panic!("no cut names a pending key: {cuts:?}"));
    let cut = cut_of(&ran);
    assert!(cut.contains(&format!("fill of key {key} pending")), "{cut}");
    let rows = ran.samples.text();
    let refill = rows.split("{\"phase\":\"refill\"").nth(1).expect("the refill opened");
    let acked = refill.matches("\"acked\"").count() as u64;
    assert!((1..REFILLED).contains(&acked), "{acked} fills acknowledged ahead of the queue's bound");
    assert!(!refill.contains(&format!("\"fill\",{key},")), "key {key} holds a row");
    let phases = ran.journal.phased();
    let read = &phases["refill"];
    assert_eq!(read["records"], acked);
    assert_eq!((&read["drain"], &read["drain_us"]), (&"none".into(), &serde_json::Value::Null));
    assert!(read["refusals"]["queue"].as_u64() > Some(0), "{read}");
}

#[test]
fn the_journal_s_word_is_closed_unset_and_plan_beside_the_scripted_clock_is_refused_by_name() {
    use super::journal::Word;
    let named = |word: Option<&'static str>| {
        Word::named(&|name| {
            assert_eq!(name, "KESTRIKE_CELL_JOURNAL");
            word.map(Into::into)
        })
    };
    assert_eq!(named(None), Ok(Word::Closed));
    assert_eq!(named(Some("closed")), Ok(Word::Closed));
    assert_eq!(named(Some("plan")), Ok(Word::Plan));
    for word in ["open", "", "Plan", "plan "] {
        let refused = named(Some(word)).expect_err(word);
        assert!(refused.starts_with("KESTRIKE_CELL_JOURNAL: "), "{refused}");
        assert!(refused.ends_with(": plan or closed"), "{refused}");
    }
    assert_eq!((Word::Closed.word(), Word::Plan.word()), ("closed", "open"));
    assert_eq!(Word::Plan.beside(true), Ok(Word::Plan));
    assert_eq!(Word::Closed.beside(false), Ok(Word::Closed));
    let refused = Word::Plan.beside(false).expect_err("plan beside the scripted clock");
    assert!(refused.starts_with("KESTRIKE_CELL_JOURNAL: plan: "), "{refused}");
    assert!(refused.contains("KESTRIKE_CELL_CLOCK=segment"), "{refused}");
}

#[test]
fn the_restart_span_of_an_open_journal_is_twice_the_checkpoint_over_the_share() {
    use super::journal::restart_floor_s;
    let plan_share = (64 << 20, 1_000_000);
    assert_eq!(restart_floor_s(600_000, plan_share), Some(2));
    assert_eq!(restart_floor_s(8, plan_share), Some(1));
    assert_eq!(restart_floor_s(41 * 8192, (64 << 20, 1_000_000)), Some(1));
    assert_eq!(restart_floor_s(41 * 8192 + 1, (64 << 20, 1_000_000)), Some(2));
    assert_eq!(restart_floor_s(600_000, (1 << 20, 1_000_000)), Some(115));
    assert_eq!(restart_floor_s(600_000, (0, 1_000_000)), None);
}

fn invalidate(key: u64, version: u64) -> Request {
    Request {
        op: Op::Invalidate,
        ..fill(key, version)
    }
}

fn page_commits(store: &crate::storage::store::sim::Shared, record: &ShardRecord) -> usize {
    let store = store.0.borrow();
    let commits = |page| store.commit_count(&Key::Page(record.shard, page));
    (0..record.pages.get()).map(commits).sum()
}

/// Rejects a cell that acknowledges a removal on its record in memory, and one whose next open reads no coverage from the store: the first acknowledges with the page's write unanswered, and the second restores key 0 from the checkpoint, since the removal's block was never written.
#[test]
fn a_removal_is_acknowledged_behind_its_page_s_commit_and_a_cut_behind_it_finds_the_key_absent() {
    a_cut_behind_a_removal_finds_the_key_absent(1, None);
}

/// The checkpoint names key 0 at version 2 and the removal asks for version 1. The page covers versions 1 to 2, so the next open leaves key 0 out at its checkpointed version.
#[test]
fn a_removal_covers_the_version_the_resident_held_above_the_one_it_asks() {
    a_cut_behind_a_removal_finds_the_key_absent(2, None);
}

/// The checkpoint names key 0 at version 1, and the replacement at version 2 and its removal stand in the unwritten block. The page covers versions 1 to 2, so the next open leaves key 0 out at its checkpointed version.
#[test]
fn a_removal_covers_each_version_from_the_one_it_asks_to_the_one_the_resident_held() {
    a_cut_behind_a_removal_finds_the_key_absent(1, Some(2));
}

/// At the cut, the checkpoint still names key 0. The committed coverage page records its acknowledged removal, so recovery skips key 0 and restores every other key.
fn a_cut_behind_a_removal_finds_the_key_absent(loaded: u64, replaced: Option<u64>) {
    let shape = planned_shape(400);
    let scratch = Scratch::new();
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    zero(&mut sim, scratch.path(), &shape).unwrap();
    let (tick, clocks) = clocks();
    clocks.draw(2).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let layout = shape.admitted().unwrap();

    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let storage = tenure.volume().storage();
    let (volume, _) = tenure.parts();
    // The open block is sealed by a pass's cut alone, so the removal's block stays in memory.
    let unsealed = SuffixBounds {
        limits: SuffixLimits {
            flush_ns: u32::MAX,
            ..crate::host::plan::SUFFIX.limits
        },
        ..crate::host::plan::SUFFIX
    };
    let planned = (layout, unsealed, capture(storage));
    let mut now = || Some(tick.get());
    let opened = Journal::opened(&mut rig, volume, planned, (&mut now, &mut || Ok(())));
    let mut journal = opened.unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.journal = Some(&mut journal);
    for key in 0..KEYS {
        let version = if key == 0 { loaded } else { 1 };
        let acked = sent(&mut ops, key, fill(key, version), &mut || {});
        assert_eq!(acked, Some(Outcome::Acked), "fill {key}");
    }
    drop(ops);
    let (volume, _) = tenure.parts();
    let published = journal.stopped(&mut rig, volume, (&mut now, &mut || Ok(())));
    let members = KEYS as usize;
    assert_eq!(published, Ok(Some(Ended::Published { members })));
    let named = journal.stored();
    let empty = |page: &crate::failover::records::CoveragePage| page.entries.is_empty();
    assert!(named.pages.iter().all(empty), "no removal yet: {:?}", named.pages);

    let store = journal.store();
    let before = page_commits(&store, &named.record);
    let durable = storage.with_suffix(|log| log.durable()).unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.journal = Some(&mut journal);
    idled(&mut ops, 8);
    if let Some(version) = replaced {
        let acked = sent(&mut ops, 800, fill(0, version), &mut || {});
        assert_eq!(acked, Some(Outcome::Acked), "the replacement at {version}");
    }
    store.schedule(Arm::Unavailable);
    assert_eq!(ops.start(900, invalidate(0, 1)), None);
    let mut ended = Vec::new();
    ops.step(&mut ended);
    assert_eq!(
        (ended.as_slice(), page_commits(&store, &named.record)),
        (&[][..], before),
        "a cut here leaves the removal unacknowledged: the store answered no commit of its page"
    );
    ops.step(&mut ended);
    assert_eq!(ended, [(900, Outcome::Acked)]);
    assert_eq!(page_commits(&store, &named.record), before + 1);
    drop(ops);
    assert_eq!(journal.counts().page_commits, 1);
    let unwritten = storage.with_suffix(|log| (log.durable(), log.idle()));
    assert_eq!(unwritten, Ok((durable, false)), "the removal's block stands in memory");

    journal.cut = Some(members - 1);
    clean_stop_journaled(&mut rig, tenure, &mut journal, &mut || Ok(())).unwrap();
    let cut = journal.stored();
    assert_eq!(cut.record.checkpoint, named.record.checkpoint);
    let held = replaced.unwrap_or(loaded);
    let covers = |version| cut.coverage().covers(&key_bytes(0), CacheVersion(version));
    let covered: Vec<u64> = (0..=held + 1).filter(|&version| covers(version)).collect();
    let asked_to_held: Vec<u64> = (1..=held).collect();
    assert_eq!(covered, asked_to_held, "the versions of key 0 that the page covers");

    let storages = Storages::behind(Some(cut));
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    assert_eq!(record.open, super::owner::Opened::Warm, "{record:?}");
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    assert_eq!(sent(&mut ops, 0, get(0), &mut || {}), Some(Outcome::Miss));
    for key in 1..KEYS {
        assert_eq!(sent(&mut ops, key, get(key), &mut || {}), Some(Outcome::Hit), "key {key}");
    }
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

/// Rejects a certificate step that returns where the log's stamp stands: a publication moves the floor and none of the ends the stamp holds, so that form runs no store step behind it and the log's capacity keeps the earlier floor.
#[test]
fn a_store_step_runs_behind_a_publication_with_no_block_sealed_since() {
    let shape = planned_shape(400);
    let scratch = Scratch::new();
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    zero(&mut sim, scratch.path(), &shape).unwrap();
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let layout = shape.admitted().unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let storage = tenure.volume().storage();
    let (volume, _) = tenure.parts();
    let mut journal = Journal::begun(&mut rig, volume, (layout, None), &mut || Ok(())).unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.journal = Some(&mut journal);
    for key in 0..KEYS {
        assert_eq!(sent(&mut ops, key, fill(key, 1), &mut || {}), Some(Outcome::Acked));
    }
    drop(ops);
    let (volume, _) = tenure.parts();
    journal.drained(&mut rig, volume, &mut || Ok(())).unwrap();
    let head = storage.with_suffix(|log| log.head());

    let mut now = || Some(tick.get());
    let published = journal.stopped(&mut rig, volume, (&mut now, &mut || Ok(())));
    let members = KEYS as usize;
    assert_eq!(published, Ok(Some(Ended::Published { members })));
    let behind = storage.with_suffix(|log| log.head());
    assert_eq!(behind, head, "premise: the pass sealed no block");
    let steps = journal.counts().steps;
    journal.certify(storage).unwrap();
    assert_eq!(journal.counts().steps, steps + 1);
    stop(&mut rig, tenure).unwrap();
}

/// Rejects a pass whose policy takes the volume's write join for its run: over a shape that joins no writes that pass writes each unit in a command of its own, six commands here.
#[test]
fn a_pass_writes_as_many_units_a_command_as_a_buffer_of_the_shape_holds() {
    // The shape's maintenance buffers hold 16,384 bytes, four units.
    const RUN: u32 = 4;
    const FILLED: u64 = 200;
    let shape = planned_shape(400);
    let scratch = Scratch::new();
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    zero(&mut sim, scratch.path(), &shape).unwrap();
    let control = watched(&mut sim);
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let layout = shape.admitted().unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let (volume, _) = tenure.parts();
    let mut journal = Journal::begun(&mut rig, volume, (layout, None), &mut || Ok(())).unwrap();
    let copy = journal.copy_bytes();
    assert!(
        copy >= 65_536 + 24,
        "the journal opens with its pass's copy laid, a chunk of 744 entries at the least: {copy}"
    );
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.journal = Some(&mut journal);
    for key in 0..FILLED {
        assert_eq!(sent(&mut ops, key, fill(key, 1), &mut || {}), Some(Outcome::Acked));
    }
    drop(ops);
    let (volume, _) = tenure.parts();
    journal.drained(&mut rig, volume, &mut || Ok(())).unwrap();
    let control = control.borrow().clone().expect("the rig attached a driver");
    control.clear_capture();

    let mut now = || Some(tick.get());
    let published = journal.stopped(&mut rig, volume, (&mut now, &mut || Ok(())));
    let members = FILLED as usize;
    assert_eq!(published, Ok(Some(Ended::Published { members })));
    assert_eq!(
        journal.copy_bytes(),
        copy,
        "the first pass over the filled table reserves no chunk"
    );
    let named = journal.record().checkpoint.unwrap();
    // 200 entries at 41 a unit take five units, and the checkpoint's root one more.
    assert_eq!(named.units, 6);
    let first = layout.prefix_unit(named.slot, 0).unwrap() * IO_UNIT as u64;
    let slot = first..first + u64::from(layout.slot_units) * IO_UNIT as u64;
    let capture = control.capture();
    assert!(!capture.overflow, "the capture holds every event");
    let write = |event: &Captured| match *event {
        Captured::Submitted {
            operation: Operation::Write,
            device,
            ..
        } if slot.contains(&device.start()) => Some(device.byte_len() / IO_UNIT as u32),
        _ => None,
    };
    let runs: Vec<u32> = capture.events.iter().filter_map(write).collect();
    assert_eq!(runs, [RUN, 2], "the units of each write command of the pass");
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn an_invalidation_takes_its_key_s_fill_off_the_offer_list_and_the_key_misses() {
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let control = watched(&mut sim);
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let layout = shape().admitted().unwrap();
    let mut journal = journaled(&mut rig, &mut tenure, bounds(4, 8), &tick).unwrap();
    let control = control.borrow().clone().expect("the rig attached a driver");
    let mut held = Vec::new();

    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.journal = Some(&mut journal);
    let mut hold = || held_journal_writes(&control, &layout, &mut held);
    let (absent, refused) = loaded(&mut ops, &mut hold);
    assert_eq!(refused, Some(Outcome::Refused), "behind {absent} fills");
    ops.again = true;
    assert_eq!(ops.start(900, fill(absent, 1)), None);
    assert_eq!(ops.start(902, fill(absent + 1, 1)), None);
    let mut ended = Vec::new();
    for _ in 0..64 {
        hold();
        ops.step(&mut ended);
    }
    assert_eq!(ended, [], "the load keeps both refused fills on offer");
    assert_eq!(ops.start(901, invalidate(absent, 1)), None);
    held.iter().for_each(|&token| control.release(token));
    let mut outcomes = Vec::new();
    for _ in 0..TURNS {
        ops.step(&mut ended);
        outcomes.append(&mut ended);
        if outcomes.len() >= 3 {
            break;
        }
    }
    idled(&mut ops, 64);
    outcomes.sort_by_key(|&(id, _)| id);
    let expected = [
        (900, Outcome::Error),
        (901, Outcome::Acked),
        (902, Outcome::Acked),
    ];
    assert_eq!(outcomes, expected, "each operation ends once, and the invalidated key's fill alone as an error");
    assert_eq!(sent(&mut ops, 903, get(absent), &mut || {}), Some(Outcome::Miss));
    assert_eq!(sent(&mut ops, 904, get(absent + 1), &mut || {}), Some(Outcome::Hit));
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_refused_fill_whose_next_offer_the_start_refuses_stays_on_offer_until_it_is_acknowledged() {
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let control = watched(&mut sim);
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let layout = shape().admitted().unwrap();
    let mut journal = journaled(&mut rig, &mut tenure, bounds(4, 8), &tick).unwrap();
    let control = control.borrow().clone().expect("the rig attached a driver");
    let mut held = Vec::new();

    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.journal = Some(&mut journal);
    let (absent, refused) = loaded(&mut ops, &mut || held_journal_writes(&control, &layout, &mut held));
    assert_eq!(refused, Some(Outcome::Refused), "behind {absent} fills");
    ops.again = true;
    assert_eq!(ops.start(900, fill(absent, 1)), None);
    let mut ended = Vec::new();
    for _ in 0..64 {
        held_journal_writes(&control, &layout, &mut held);
        ops.step(&mut ended);
    }
    assert_eq!((ended.as_slice(), ops.pending()), (&[][..], Some(absent)));
    let limit = std::mem::replace(&mut ops.staged_limit, 0);
    for _ in 0..64 {
        held_journal_writes(&control, &layout, &mut held);
        ops.step(&mut ended);
    }
    let kept = (ended.as_slice(), ops.pending());
    assert_eq!(kept, (&[][..], Some(absent)), "an offer that the start refuses stays pending");
    ops.staged_limit = limit;
    held.iter().for_each(|&token| control.release(token));
    for _ in 0..TURNS {
        ops.step(&mut ended);
        if !ended.is_empty() {
            break;
        }
    }
    assert_eq!((ended.as_slice(), ops.pending()), (&[(900, Outcome::Acked)][..], None));
    assert_eq!(sent(&mut ops, 901, get(absent), &mut || {}), Some(Outcome::Hit));
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn the_record_count_follows_the_log_s_for_a_removal_an_absent_key_and_a_repeat() {
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let storage = tenure.volume().storage();
    let mut journal = journaled(&mut rig, &mut tenure, bounds(8, 8), &tick).unwrap();
    let logged = || storage.with_suffix(|log| log.next_seq()).unwrap();

    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.journal = Some(&mut journal);
    assert_eq!(sent(&mut ops, 0, fill(0, 1), &mut || {}), Some(Outcome::Acked));
    let acked = Some(Outcome::Acked);
    let steps = [(invalidate(0, 1), 1), (invalidate(0, 1), 0), (invalidate(7, 1), 0)];
    let mut counted = 1;
    for (id, (request, records)) in steps.into_iter().enumerate() {
        let before = logged();
        assert_eq!(sent(&mut ops, 1 + id as u64, request, &mut || {}), acked, "step {id}");
        assert_eq!(logged() - before, records, "the log's records of step {id}");
        counted += records;
    }
    drop(ops);
    assert_eq!((journal.counts().records, logged()), (counted, counted));
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_store_step_follows_a_publication_whose_log_stands_still() {
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let storage = tenure.volume().storage();
    let mut journal = journaled(&mut rig, &mut tenure, bounds(8, 8), &tick).unwrap();

    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.journal = Some(&mut journal);
    for key in 0..KEYS {
        assert_eq!(sent(&mut ops, key, fill(key, 1), &mut || {}), Some(Outcome::Acked));
    }
    idled(&mut ops, 64);
    drop(ops);
    journal.certify(storage).unwrap();
    let settled = journal.counts().steps;
    journal.certify(storage).unwrap();
    assert_eq!(journal.counts().steps, settled, "a log that stands still asks no step");

    let (volume, _) = tenure.parts();
    let mut now = || Some(tick.get());
    let last = journal.stopped(&mut rig, volume, (&mut now, &mut || Ok(())));
    assert!(matches!(last, Ok(Some(Ended::Published { .. }))), "{last:?}");
    let stamp = storage.suffix_stamp();
    let mut out = Vec::new();
    for _ in 0..64 {
        super::owner::idle(&mut rig, volume, &mut out);
    }
    let lost = storage.with_suffix(|_| journal.certify(storage).map_err(|cut| cut.what));
    assert_eq!(lost, Ok(Ok(())), "a step whose try of the log is lost returns with no cut");
    assert_eq!(journal.counts().steps, settled, "a lost try counts no step");
    assert_eq!(storage.suffix_stamp(), stamp, "the log's ends moved");
    journal.certify(storage).unwrap();
    let behind = journal.counts().steps;
    assert!(behind > settled, "a step runs behind the publication and the lost try");
    let stored = *journal.record().ancestry.as_slice().last().unwrap();
    let logged = storage.with_suffix(|log| log.recorded()).unwrap();
    assert_eq!((logged.certified, logged.end), (stored.certified, stored.end));
    journal.certify(storage).unwrap();
    assert_eq!(journal.counts().steps, behind, "one step behind one publication");
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_store_step_whose_timer_read_fails_leaves_its_phase_s_time_null_and_the_next_phase_s_stands() {
    use super::journal::Reading;
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let storage = tenure.volume().storage();
    let mut journal = journaled(&mut rig, &mut tenure, bounds(8, 8), &tick).unwrap();
    let read = |journal: &Journal| Reading {
        blocks: journal.blocks(storage),
        counts: journal.counts(),
    };
    let opened = read(&journal);
    let timer = std::mem::replace(&mut journal.timer, || None);
    let mut readings = Vec::new();
    for phase in 0..2u64 {
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
        ops.journal = Some(&mut journal);
        for key in 0..4 {
            let key = 4 * phase + key;
            assert_eq!(sent(&mut ops, key, fill(key, 1), &mut || {}), Some(Outcome::Acked));
        }
        idled(&mut ops, 64);
        drop(ops);
        readings.push(read(&journal));
        journal.timer = timer;
    }
    let (failed, timed) = (readings[0].since(&opened), readings[1].since(&readings[0]));
    assert!(failed["store_steps"].as_u64() > Some(0), "{failed}");
    assert_eq!(failed["store_step_ns"], serde_json::Value::Null, "{failed}");
    assert!(timed["store_steps"].as_u64() > Some(0), "{timed}");
    assert!(timed["store_step_ns"].is_u64(), "{timed}");
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_phase_s_step_time_and_blocks_are_null_where_a_reading_of_theirs_failed() {
    use super::journal::{Counts, Reading};
    let reading = |blocks: Option<u64>, step_ns: u64, step_unread: u64| Reading {
        blocks,
        counts: Counts {
            step_ns,
            step_unread,
            ..Counts::default()
        },
    };
    let readings = [
        reading(Some(0), 0, 0),
        reading(None, 40, 1),
        reading(Some(15), 100, 1),
        reading(Some(17), 130, 2),
    ];
    let phases: Vec<_> = (readings.windows(2))
        .map(|pair| pair[1].since(&pair[0]))
        .collect();
    let null = serde_json::Value::Null;
    assert_eq!((&phases[0]["blocks"], &phases[0]["store_step_ns"]), (&null, &null));
    assert_eq!((&phases[1]["blocks"], &phases[1]["store_step_ns"]), (&null, &60.into()));
    assert_eq!((&phases[2]["blocks"], &phases[2]["store_step_ns"]), (&2.into(), &null));
}

#[test]
fn a_resumed_journal_whose_capacity_stands_below_its_region_ends_by_capacity() {
    let shape = planned_shape(400);
    let scratch = Scratch::new();
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    zero(&mut sim, scratch.path(), &shape).unwrap();
    let (_, clocks) = clocks();
    clocks.draw(2).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let layout = shape.admitted().unwrap();

    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let (volume, _) = tenure.parts();
    let mut journal = Journal::begun(&mut rig, volume, (layout, None), &mut || Ok(())).unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.journal = Some(&mut journal);
    for key in 0..KEYS {
        assert_eq!(sent(&mut ops, key, fill(key, 1), &mut || {}), Some(Outcome::Acked));
    }
    drop(ops);
    super::owner::clean_stop_journaled(&mut rig, tenure, &mut journal, &mut || Ok(())).unwrap();
    let stored = journal.stored();
    let reserved = stored.record.ancestry.as_slice().last().expect("the tenure's suffix").end;
    let cut = stored.record.cut;
    assert!(cut < reserved, "the stop's cut {cut} below the reserved end");
    drop(storages);

    let storages = Storages::behind(Some(stored.clone()));
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    assert_eq!(record.open, super::owner::Opened::Warm, "{record:?}");
    let mut tenure = tenure.unwrap();
    let storage = tenure.volume().storage();
    let (volume, _) = tenure.parts();
    let resumed = (layout, Some(&stored));
    let mut journal = Journal::begun(&mut rig, volume, resumed, &mut || Ok(())).unwrap();
    journal.held = true;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    for key in 0..KEYS {
        assert_eq!(sent(&mut ops, key, get(key), &mut || {}), Some(Outcome::Hit), "key {key}");
    }
    ops.journal = Some(&mut journal);
    ops.again = true;
    let (mut acked, mut waits) = (0, 0);
    let unended = loop {
        let request = fill(KEYS + acked % 300, 1 + acked / 300);
        match sent(&mut ops, acked + (waits << 32), request, &mut || {}) {
            Some(Outcome::Acked) => (acked, waits) = (acked + 1, 0),
            Some(Outcome::Refused) if ops.ended().is_none() && waits < 64 => {
                idled(&mut ops, 4);
                waits += 1;
            }
            other => break other,
        }
    };
    assert_eq!(unended, None, "behind {acked} fills");
    assert_eq!(ops.ended().as_deref(), Some("journal-full: capacity"));
    drop(ops);
    let (head, bound) = storage.with_suffix(|log| (log.head(), log.bound())).unwrap();
    assert!(head + 8 < bound, "the head {head} stands below the region's end {bound}");
    assert_eq!(journal.counts().refusals.capacity, 1, "{:?}", journal.counts());
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_journaled_shape_takes_records_of_one_extent_and_a_zero_buffer_reaches_the_pools_refusal() {
    let extent = crate::storage::EXTENT_PAYLOAD as usize;
    let sized = |body: usize, journaled: bool| {
        let shape = Shape {
            classes: vec![Class { metadata: 64, body }],
            keys: 24,
            ..planned_shape(24)
        };
        match journaled {
            true => shape,
            false => Shape {
                record: None,
                ..shape
            },
        }
    };
    assert!(sized(extent - 64, true).plan(false).is_ok());
    let refused = sized(extent - 63, true).plan(false).expect_err("a record above one extent");
    assert!(refused.starts_with("classes: a record of 253953 bytes"), "{refused}");
    assert!(sized(extent - 63, false).plan(false).is_ok(), "a closed shape takes two extents");

    let text = br#"{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":0,"table_depth":8,"metadata_commands":1}"#;
    let record = super::shape::Record::parse(text).expect("the record's members read");
    let shape = Shape {
        record: Some(super::shape::Record::journaled(Some(record), 2, "ebs")),
        ..planned_shape(24)
    };
    let planned = shape.plan(false);
    assert!(planned.is_ok(), "{:?}", planned.err());
    let pools = shape.cell_pools().expect_err("the pools refuse a buffer of no byte");
    assert!(pools.contains("ZeroBufferLen"), "{pools}");
}

type Failing = Rc<RefCell<Option<std::ops::Range<usize>>>>;

fn clocks_failing(control: &Rc<RefCell<Option<SimControl>>>) -> (Failing, Clocks) {
    let (_, ticks) = ticking(1);
    let failing = Failing::default();
    let (armed, control) = (Rc::clone(&failing), Rc::clone(control));
    let ticks = move || {
        if let (Some(region), Some(control)) = (&*armed.borrow(), &*control.borrow()) {
            failed_unit_writes(control, region);
        }
        ticks()
    };
    let open = Box::new(|_: &dyn Fn() -> bool| Ok(ScriptedClock::trusted()));
    (failing, Clocks::over(open, Box::new(ticks)))
}

fn slots(layout: &Layout) -> std::ops::Range<usize> {
    let first = layout.prefix_unit(0, 0).unwrap() as usize * IO_UNIT;
    first..first + (layout.slots * layout.slot_units) as usize * IO_UNIT
}

#[test]
fn a_resumed_tenure_s_stop_whose_pass_fails_is_cut_and_writes_no_owner_file() {
    let shape = planned_shape(400);
    let scratch = Scratch::new();
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    zero(&mut sim, scratch.path(), &shape).unwrap();
    let control = Rc::new(RefCell::new(None));
    let latest = Rc::clone(&control);
    sim.watch = Some(Box::new(move |control| {
        if let Some(control) = control {
            *latest.borrow_mut() = Some(control.clone());
        }
    }));
    let (failing, clocks) = clocks_failing(&control);
    clocks.draw(3).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let layout = shape.admitted().unwrap();

    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let (volume, _) = tenure.parts();
    let mut journal = Journal::begun(&mut rig, volume, (layout, None), &mut || Ok(())).unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.journal = Some(&mut journal);
    for key in 0..KEYS {
        assert_eq!(sent(&mut ops, key, fill(key, 1), &mut || {}), Some(Outcome::Acked));
    }
    drop(ops);
    super::owner::clean_stop_journaled(&mut rig, tenure, &mut journal, &mut || Ok(())).unwrap();
    let stored = journal.stored();
    drop(storages);

    let storages = Storages::behind(Some(stored.clone()));
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    assert_eq!(record.open, super::owner::Opened::Warm, "{record:?}");
    let mut tenure = tenure.unwrap();
    let (volume, _) = tenure.parts();
    let resumed = (layout, Some(&stored));
    let mut journal = Journal::begun(&mut rig, volume, resumed, &mut || Ok(())).unwrap();
    journal.held = true;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.journal = Some(&mut journal);
    for key in KEYS..2 * KEYS {
        assert_eq!(sent(&mut ops, key, fill(key, 1), &mut || {}), Some(Outcome::Acked));
    }
    drop(ops);
    *failing.borrow_mut() = Some(slots(&layout));
    let ended = super::owner::clean_stop_journaled(&mut rig, tenure, &mut journal, &mut || Ok(()));
    *failing.borrow_mut() = None;
    let cut = ended.expect_err("the stop's pass published nothing").what;
    assert!(
        cut.starts_with("journal-stop: the last pass ended Some(Quarantined("),
        "{cut}"
    );
    assert_eq!(journal.record().checkpoint, stored.record.checkpoint);
    drop(storages);

    let storages = Storages::behind(Some(journal.stored()));
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let read = (record.open, record.owner_file);
    assert_eq!(read, (super::owner::Opened::Cold, false), "{record:?}");
    stop(&mut rig, tenure.unwrap()).unwrap();
}

#[test]
fn a_stop_whose_pass_fails_over_a_full_region_is_cut_by_the_pass_s_outcome() {
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let control = watched(&mut sim);
    let (failing, clocks) = clocks_failing(&control);
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let layout = shape().admitted().unwrap();
    let tick = Rc::new(Cell::new(5_000_000_000));
    let mut journal = journaled(&mut rig, &mut tenure, bounds(8, 8), &tick).unwrap();
    journal.held = true;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.journal = Some(&mut journal);
    ops.again = true;
    let (acked, unended) = loaded(&mut ops, &mut || {});
    assert_eq!(unended, None, "behind {acked} fills");
    assert_eq!(ops.ended().as_deref(), Some("journal-full: capacity"));
    drop(ops);

    *failing.borrow_mut() = Some(slots(&layout));
    let ended = super::owner::clean_stop_journaled(&mut rig, tenure, &mut journal, &mut || Ok(()));
    let cut = ended.expect_err("the stop's pass published nothing").what;
    assert!(
        cut.starts_with("journal-stop: the last pass ended Some(Quarantined("),
        "{cut}"
    );
}

struct Loaded {
    acked: u64,
    ended: Option<String>,
    counts: super::journal::Counts,
    blocks: u64,
    region: u64,
    /// Whether a unit write of a pass failed.
    faulted: bool,
    pages: u64,
    /// The open of the restart, the counts behind the clean stop, and the hits among the loaded keys.
    restarted: Option<(super::owner::Opened, super::journal::Counts, u64)>,
}

/// What [`loaded_beside`] loads: `fills` fills over `keys` keys on a device of `kind`. `held` keeps the journal's passes to its opening and its stop. `fails` faults the first unit write of a pass beside the load. `restart` ends the load at its first pass in flight and opens a second tenure behind the clean stop.
#[derive(Clone, Copy)]
struct Load {
    kind: &'static str,
    keys: u64,
    fills: u64,
    held: bool,
    fails: bool,
    restart: bool,
    shares: bool,
}

fn loaded_beside(load: Load) -> Loaded {
    let Load { kind, keys, fills, held, fails, restart, shares } = load;
    let mut shape = planned_shape(keys);
    let mut record = super::shape::Record::journaled(None, shape.concurrency, kind);
    if shares {
        record = record.sharing_tails();
        shape.classes = vec![Class { metadata: 0, body: 4_096 }];
    }
    shape.record = Some(record);
    let scratch = Scratch::new();
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    if kind == "nvme" {
        sim.facts = Some(|capacity| {
            let mut facts = crate::storage::volume_fixture::facts_for(capacity, 16_384);
            (facts.kind, _) = crate::host::plan::planned_shape("nvme");
            Some(facts)
        });
    }
    zero(&mut sim, scratch.path(), &shape).unwrap();
    let control = watched(&mut sim);
    let failing = Failing::default();
    let (armed, driver) = (Rc::clone(&failing), Rc::clone(&control));
    let (_, ticks) = ticking(64);
    let ticks = move || {
        let region = armed.borrow().clone();
        if let (Some(region), Some(control)) = (region, &*driver.borrow())
            && failed_unit_writes(control, &region)
        {
            *armed.borrow_mut() = None;
        }
        ticks()
    };
    let open_clock = Box::new(|_: &dyn Fn() -> bool| Ok(ScriptedClock::trusted()));
    let clocks = Clocks::over(open_clock, Box::new(ticks));
    clocks.draw(2).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let layout = shape.admitted().unwrap();
    let storage = tenure.volume().storage();
    let (volume, _) = tenure.parts();
    if shares {
        storage.pool().tail_units().permit();
    }
    let mut journal = Journal::begun(&mut rig, volume, (layout, None), &mut || Ok(())).unwrap();
    journal.held = held;
    if fails {
        control.borrow().as_ref().unwrap().clear_capture();
        *failing.borrow_mut() = Some(slots(&layout));
    }
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.journal = Some(&mut journal);
    ops.again = true;
    let request = |at: u64| fill(at % keys, 1 + at / keys);
    let (mut acked, mut turns, mut ended) = (0, 0u64, Vec::new());
    // A pass takes more turns of the scripted clock than `sent` waits.
    'load: while acked < fills {
        let counts = ops.journal.as_deref().unwrap().counts();
        let flying = counts.passes > counts.publications + counts.quarantined;
        if restart && flying {
            break;
        }
        // A replacement waits for the slot that an earlier one retired.
        while ops.start(acked, request(acked)).is_some() {
            ops.step(&mut ended);
            turns += 1;
            if turns > 4_000_000 {
                break 'load;
            }
        }
        while ended.is_empty() {
            ops.step(&mut ended);
            turns += 1;
            if (ended.is_empty() && ops.ended().is_some()) || turns > 4_000_000 {
                break 'load;
            }
        }
        match ended.pop() {
            Some((_, Outcome::Acked)) => acked += 1,
            _ => break,
        }
    }
    let ended = ops.ended();
    drop(ops);
    let (counts, region) = (journal.counts(), journal.region());
    let blocks = journal.blocks(storage).expect("the log reads");
    let mut pages = 0;
    storage.pool().tail_units().for_each(|_, _| pages += 1);
    let mut restarted = None;
    if restart {
        clean_stop_journaled(&mut rig, tenure, &mut journal, &mut || Ok(())).unwrap();
        let stopped = journal.counts();
        let storages = Storages::behind(Some(journal.stored()));
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
        let hit = |key: &u64| sent(&mut ops, *key, get(*key), &mut || {}) == Some(Outcome::Hit);
        let hits = (0..keys.min(acked)).filter(hit).count() as u64;
        drop(ops);
        stop(&mut rig, tenure).unwrap();
        restarted = Some((record.open, stopped, hits));
    } else {
        stop(&mut rig, tenure).unwrap();
    }
    let faulted = fails && failing.borrow().is_none();
    Loaded { acked, ended, counts, blocks, region, faulted, pages, restarted }
}

const LOAD: Load = Load {
    kind: "nvme",
    keys: 64,
    fills: 6_000,
    held: false,
    fails: false,
    restart: false,
    shares: false,
};

/// Rejects a journal whose pass runs at its opening and its stop alone, and one whose log turns on no kind of device: each ends this load inside its first region.
#[test]
fn a_load_of_several_regions_runs_whole_in_one_tenure_where_one_host_alone_reaches_the_device() {
    let whole = loaded_beside(LOAD);
    assert_eq!((whole.acked, whole.ended.as_deref()), (LOAD.fills, None));
    let (blocks, region) = (whole.blocks, whole.region);
    assert!(blocks > 4 * region, "{blocks} blocks over a region of {region}");
    let counts = whole.counts;
    assert_eq!(counts.quarantined, 0, "{counts:?}");
    assert!(counts.publications > 4, "{counts:?}");
    assert!(counts.pass_read_bytes > 0, "{counts:?}");

    let held = loaded_beside(Load { held: true, ..LOAD });
    assert_eq!(held.ended.as_deref(), Some("journal-full: capacity"));
    assert_eq!((held.counts.passes, held.counts.refusals.capacity), (1, 1));
    assert!(held.acked < whole.acked && held.blocks <= held.region);

    let ebs = loaded_beside(Load { kind: "ebs", ..LOAD });
    assert_eq!((ebs.acked, ebs.ended.as_deref()), (LOAD.fills, None));
    assert!(ebs.counts.publications > 4 && ebs.blocks > ebs.region, "{:?}", ebs.counts);
}

/// Rejects a tenure that ends with its failed pass: the load then stops with no second publication. A failed unit write may land later, so behind it no block of the log is written twice, and the tenure serves on to the end of its region.
#[test]
fn a_pass_beside_the_load_that_fails_leaves_its_slot_quarantined_and_the_tenure_serving() {
    let served = loaded_beside(Load { fails: true, ..LOAD });
    assert!(served.faulted, "premise: one unit write of a pass failed");
    let counts = served.counts;
    assert_eq!(served.ended.as_deref(), Some("journal-full: region"), "{counts:?}");
    assert_eq!((counts.publications, counts.quarantined), (2, 1), "{counts:?}");
    let (blocks, region) = (served.blocks, served.region);
    assert!(blocks + 1 >= region, "{blocks} blocks over a region of {region}");
}

/// Rejects a drain that leaves a pass in flight: the clean stop then starts no last pass, and the tenure ends with one publication.
#[test]
fn the_clean_stop_ends_a_pass_in_flight_publishes_its_last_and_the_restart_hits_every_key() {
    let loaded = loaded_beside(Load { restart: true, ..LOAD });
    assert_eq!(loaded.ended, None);
    let counts = loaded.counts;
    assert_eq!((counts.passes, counts.publications), (2, 1), "premise: a pass is in flight");
    let (open, stopped, hits) = loaded.restarted.expect("the load restarted");
    assert_eq!((stopped.passes, stopped.publications, stopped.quarantined), (3, 3, 0));
    assert_eq!((open, hits), (super::owner::Opened::Warm, LOAD.keys));
}

#[test]
fn a_restart_behind_the_passes_of_a_load_with_shared_pages_opens_warm_and_hits_every_key() {
    use crate::storage::{device::BlockWrite, volume_fixture::OneBlock};
    for sealed in [false, true] {
        let _form = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
        let loaded = loaded_beside(Load { restart: true, shares: true, ..LOAD });
        assert_eq!(loaded.ended, None);
        let (open, stopped, hits) = loaded.restarted.expect("the load restarted");
        assert_eq!(stopped.quarantined, 0, "{stopped:?}");
        assert!(loaded.pages > 0, "premise: a pass met members of a shared page");
        assert_eq!((open, hits), (super::owner::Opened::Warm, LOAD.keys));
    }
}

#[test]
fn a_removal_acknowledged_ahead_of_a_clean_stop_misses_behind_the_warm_restart() {
    let shape = planned_shape(400);
    let scratch = Scratch::new();
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    zero(&mut sim, scratch.path(), &shape).unwrap();
    let (_, clocks) = clocks();
    clocks.draw(2).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let layout = shape.admitted().unwrap();
    let removed = [3, KEYS - 1];

    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let (volume, _) = tenure.parts();
    let mut journal = Journal::begun(&mut rig, volume, (layout, None), &mut || Ok(())).unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.journal = Some(&mut journal);
    for key in 0..KEYS {
        assert_eq!(sent(&mut ops, key, fill(key, 1), &mut || {}), Some(Outcome::Acked));
    }
    for key in removed {
        let acked = sent(&mut ops, KEYS + key, invalidate(key, 1), &mut || {});
        assert_eq!(acked, Some(Outcome::Acked), "the removal of key {key}");
    }
    drop(ops);
    super::owner::clean_stop_journaled(&mut rig, tenure, &mut journal, &mut || Ok(())).unwrap();
    let stored = journal.stored();
    drop(storages);

    let storages = Storages::behind(Some(stored));
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    assert_eq!(record.open, super::owner::Opened::Warm, "{record:?}");
    let mut tenure = tenure.unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    for key in 0..KEYS {
        let held = match removed.contains(&key) {
            true => Outcome::Miss,
            false => Outcome::Hit,
        };
        assert_eq!(sent(&mut ops, key, get(key), &mut || {}), Some(held), "key {key}");
    }
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_step_s_answer_hands_the_volume_its_certified_end_and_a_fill_behind_removals_sends_ahead() {
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let session = tenure.volume().session();
    let mut journal = journaled(&mut rig, &mut tenure, bounds(8, 8), &tick).unwrap();
    let opened = crate::storage::checkpoint::certain_end(journal.record(), session);
    journal.lends(tenure.parts().0);
    assert_eq!(tenure.volume().certified_to(), opened);

    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.journal = Some(&mut journal);
    for version in 1..=2 {
        for key in 0..KEYS {
            let id = version * KEYS + key;
            let acked = sent(&mut ops, id, fill(key, version), &mut || {});
            assert_eq!(acked, Some(Outcome::Acked), "fill {key} at {version}");
        }
    }
    idled(&mut ops, 64);
    drop(ops);
    let certified = crate::storage::checkpoint::certain_end(journal.record(), session);
    assert!(
        certified > opened,
        "the steps certified the removals' records"
    );
    let (volume, _) = tenure.parts();
    assert_eq!(volume.certified_to(), certified);
    assert!(volume.certain(), "no returned removal stands above the end");
    assert!(volume.sends_ahead());
    assert_eq!(volume.report().lends_checked, 0);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn the_steps_that_adopt_an_encode_and_publish_free_less_than_an_eighth_of_the_stage() {
    const FILLS: u64 = 80_000;
    let _ = Journal::step_freed();
    let whole = loaded_beside(Load {
        kind: "ebs",
        keys: 30_000,
        fills: FILLS,
        ..LOAD
    });
    let counts = whole.counts;
    assert!(
        counts.publications >= 2,
        "premise: a pass beside the load published: {counts:?}"
    );
    // The opening's pass stages one unit, so a pass beside the load staged more than this mean.
    let stage = counts.pass_written_bytes as usize / counts.passes as usize;
    assert!(
        stage >= 256 * IO_UNIT,
        "premise: the passes of the load staged 256 units or more a pass: {stage}"
    );
    let freed = Journal::step_freed();
    let (adopted, published) = (freed[1], freed[3]);
    assert!(
        adopted < stage / 8 && published < stage / 8,
        "one step freed {adopted} bytes behind the encode and {published} at the proof, beside a stage of {stage}"
    );
}

fn turn(
    ops: &mut impl Ops,
    at_us: u64,
    start: Option<(u64, Request)>,
    ended: &mut Vec<(u64, Outcome)>,
) -> Option<Outcome> {
    let started = start.and_then(|(id, request)| ops.start(id, request));
    ops.turn(at_us);
    ops.tend();
    ops.poll();
    ops.settle(ended);
    started
}

/// A turn that starts or ends a request skips the stage if fewer than `MAINTAIN_PASS_TURNS` consecutive turns have skipped it and fewer than `MAINTAIN_PASS_US` microseconds have elapsed since the stage last ran. Every other turn runs the stage.
#[test]
fn the_log_s_stage_passes_at_most_four_turns_that_start_or_end_a_request_and_less_than_15_us() {
    let scratch = Scratch::new();
    let arena = shape().cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape());
    zero(&mut sim, scratch.path(), &shape()).unwrap();
    let (tick, clocks) = clocks();
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let mut tenure = cold(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let mut journal = journaled(&mut rig, &mut tenure, bounds(8, 8), &tick).unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.journal = Some(&mut journal);
    for key in 0..3 {
        let acked = sent(&mut ops, key, fill(key, 1), &mut || {});
        assert_eq!(acked, Some(Outcome::Acked), "fill {key}");
    }
    idled(&mut ops, 64);
    let mut ended = Vec::new();
    let miss = Some((9, get(300)));
    assert_eq!(turn(&mut ops, 1_000, None, &mut ended), None);
    let removal = Some((10, invalidate(0, 1)));
    assert_eq!(turn(&mut ops, 1_001, removal, &mut ended), None);
    for at_us in 1_002..=1_004 {
        let missed = turn(&mut ops, at_us, miss, &mut ended);
        assert_eq!(missed, Some(Outcome::Miss));
    }
    assert_eq!(
        ended,
        [],
        "four turns in a row that start a request pass the stage, 4 us behind the last"
    );
    assert_eq!(turn(&mut ops, 1_005, miss, &mut ended), Some(Outcome::Miss));
    assert_eq!(
        ended,
        [(10, Outcome::Acked)],
        "the fifth turn runs the stage, 5 us behind the last"
    );
    let removal = Some((11, invalidate(1, 1)));
    assert_eq!(turn(&mut ops, 1_006, removal, &mut ended), None);
    assert_eq!(turn(&mut ops, 1_019, miss, &mut ended), Some(Outcome::Miss));
    assert_eq!(
        ended.len(),
        1,
        "two turns pass the stage, the second 14 us behind the last"
    );
    assert_eq!(turn(&mut ops, 1_020, miss, &mut ended), Some(Outcome::Miss));
    assert_eq!(
        ended,
        [(10, Outcome::Acked), (11, Outcome::Acked)],
        "the third turn runs the stage, 15 us behind the last"
    );
    let removal = Some((12, invalidate(2, 1)));
    assert_eq!(turn(&mut ops, 1_021, removal, &mut ended), None);
    assert_eq!(ended.len(), 2, "no stage in the turn that started it");
    assert_eq!(turn(&mut ops, 1_022, None, &mut ended), None);
    assert_eq!(
        ended,
        [
            (10, Outcome::Acked),
            (11, Outcome::Acked),
            (12, Outcome::Acked)
        ],
        "the stage in a turn that started and ended nothing, 2 us behind the last"
    );
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}
}
