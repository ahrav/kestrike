super::binding::head_form! {
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::cap::Capped;
use super::clocked::{Clocked, Clocks};
use super::binding::Journal;
use super::journal::{Ended, Refusals};
use super::ops::{Class, Local, Op, Ops, Outcome, Request};
use super::owner::{Shape, Storages, Tenure, open, stop};
use super::owner_tests::{Scratch, zero};
use super::sim::Sim;
use crate::failover::records::{Layout, delta_blocks};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::device::sim::{Captured, Fault, SimControl, SimDisk, Stage};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{CaptureConfig, DeviceStatus, IO_UNIT, Operation, Storage};

const SEED: u64 = 9;
const KEYS: u64 = 12;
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

fn ticking() -> (Rc<Cell<u64>>, Ticks) {
    let tick = Rc::new(Cell::new(5_000_000_000));
    let read = Rc::clone(&tick);
    let ticks = move || {
        read.set(read.get() + 1_000_000);
        Some(read.get())
    };
    (tick, Box::new(ticks))
}

fn clocks() -> (Rc<Cell<u64>>, Clocks) {
    let (tick, ticks) = ticking();
    let open = Box::new(|| Ok(ScriptedClock::trusted()));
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

fn fill(key: u64, version: u64) -> Request {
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
    assert_eq!(journal.counts().records, acked + 1);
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
fn a_load_that_fills_the_region_ends_journal_full_with_its_acknowledged_fills() {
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
    let region = delta_blocks(&shape().admitted().unwrap());
    let storage = tenure.volume().storage();
    let mut journal = journaled(&mut rig, &mut tenure, bounds(8, 8), &tick).unwrap();

    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.journal = Some(&mut journal);
    ops.again = true;
    let (acked, unended) = loaded(&mut ops, &mut || {});
    assert_eq!(unended, None, "behind {acked} fills");
    assert_eq!(ops.ended().as_deref(), Some("journal-full: region"));
    drop(ops);
    let (head, bound, start) = storage
        .with_suffix(|log| (log.head(), log.bound(), log.recorded().start))
        .unwrap();
    assert_eq!(
        (bound - start, head + 1 >= bound),
        (region, true),
        "head {head}"
    );
    assert_eq!(journal.counts().records, acked);
    assert_eq!(journal.counts().refusals.full, 1, "{:?}", journal.counts());
    assert_eq!(storage.with_suffix(|log| log.next_seq()), Ok(acked));

    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    for key in 0..acked {
        assert_eq!(
            sent(&mut ops, key, get(key), &mut || {}),
            Some(Outcome::Hit),
            "key {key}"
        );
    }
    drop(ops);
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

    let free = (0..layout.slots).find(|at| ![opening.slot, stop_named.slot].contains(at));
    let region = slot(free.expect("a third slot"));
    let mut failing = || {
        failed_unit_writes(&control, &region);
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
    let unslotted = journal.stopped(&mut rig, volume, (&mut now, &mut || Ok(())));
    assert_eq!(unslotted, Ok(None), "every slot is named or quarantined");
    assert_eq!(journal.record().checkpoint, Some(stop_named));
    stop(&mut rig, tenure).unwrap();
}

fn failed_unit_writes(control: &SimControl, region: &std::ops::Range<usize>) {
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
            let _ = control.try_fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
        }
    }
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
}
