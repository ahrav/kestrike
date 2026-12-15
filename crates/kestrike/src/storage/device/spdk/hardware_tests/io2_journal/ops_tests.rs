//! The journal tenure's operations over the cell's simulated rig: held to the cell's with no log open, and with the log open a record for each acknowledged fill, the exact bytes for each hit, and the volume's own write of each sealed block.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::cell::ops::{Class, Local, Op, Ops, Outcome, Request, Verified, content};
use super::super::cell::owner::{Opened, Shape, Storages, open as cell_open, stop};
use super::super::cell::sim::Sim;
use super::layout::{Planned, blocks};
use super::ops::Journaled;
use super::tenure::{Logged, logged, open, shut, tenured};
use super::tenure_tests::{Dir, plan, shape};
use crate::storage::IO_UNIT;
use crate::storage::device::sim::{Capture, SimControl};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::Rig;

const SEED: u64 = 6;

/// The request of `op` for `key` at `version`, in the class of the key's parity.
fn request(op: Op, key: u64, version: u64) -> Request {
    Request {
        op,
        key,
        version,
        class: (key % 2) as usize,
    }
}

fn fill(key: u64, version: u64) -> Request {
    request(Op::Fill, key, version)
}

fn get(key: u64) -> Request {
    request(Op::Get, key, 1)
}

/// The operations in flight, which the cell's operations and the module's each count.
trait Flying: Ops {
    fn flying(&self) -> usize;
}

impl<'a, R: Rig<'a>> Flying for Local<'_, '_, 'a, R> {
    fn flying(&self) -> usize {
        self.in_flight()
    }
}

impl<'a, R: Rig<'a>> Flying for Journaled<'_, '_, 'a, R> {
    fn flying(&self) -> usize {
        self.in_flight()
    }
}

/// Starts `requests` together and steps `ops` until none is in flight. Returns the outcomes in the requests' order.
fn sent(ops: &mut impl Flying, requests: &[Request]) -> Vec<Outcome> {
    let mut ended: Vec<(u64, Outcome)> = Vec::new();
    for (id, &request) in (0..).zip(requests) {
        if let Some(outcome) = ops.start(id, request) {
            ended.push((id, outcome));
        }
    }
    let mut stepped = Vec::new();
    for _ in 0..65536 {
        if ops.flying() == 0 {
            break;
        }
        ops.step(&mut stepped);
        ended.append(&mut stepped);
    }
    assert_eq!(ops.flying(), 0, "{ended:?}");
    ended.sort_unstable_by_key(|&(id, _)| id);
    ended.into_iter().map(|(_, outcome)| outcome).collect()
}

/// Keeps the control of the rig's last driver, so a case reads the device's capture behind the driver's stop.
fn watched(rig: &mut Sim<'_>) -> Rc<RefCell<Option<SimControl>>> {
    let kept = Rc::new(RefCell::new(None));
    let keep = Rc::clone(&kept);
    rig.watch = Some(Box::new(move |control| {
        if let Some(control) = control {
            *keep.borrow_mut() = Some(control.clone());
        }
    }));
    kept
}

fn captured(kept: &RefCell<Option<SimControl>>) -> Capture {
    let capture = (kept.borrow().as_ref()).map(SimControl::capture);
    let capture = capture.expect("the rig attached a driver");
    assert!(!capture.overflow, "the capture holds every event");
    capture
}

/// The batches of one sequence: fills of both classes two at a time, a get of each filled key, a get that misses, a replacement of two keys and a get of each.
fn sequence() -> Vec<Vec<Request>> {
    let mut batches: Vec<Vec<Request>> = (0..3)
        .map(|pair| vec![fill(2 * pair, 1), fill(2 * pair + 1, 1)])
        .collect();
    batches.extend((0..6).map(|key| vec![get(key)]));
    batches.push(vec![get(9)]);
    batches.push(vec![fill(0, 2), fill(1, 2)]);
    batches.extend((0..2).map(|key| vec![get(key)]));
    batches
}

/// With no log open, one sequence of gets and fills ends with the same outcomes through the cell's cold open and operations and through the module's, with the same count of gets reported from the draining state, and the two devices accept the same commands and deliver the same completions in the same order, from the attach to the driver's stop.
#[test]
fn with_no_log_open_the_operations_give_the_cells_outcomes_and_device_acts() {
    let shape = shape();
    let classes = shape.classes.clone();
    let sequence = sequence();

    let dir = Dir::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape.bytes);
    let kept = watched(&mut rig);
    let storages = Storages::default();
    let (record, tenure) = cell_open(&mut rig, dir.path(), &shape, &storages, &mut || Ok(()));
    assert_eq!(record.open, Opened::Cold, "{record:?}");
    let mut tenure = tenure.expect("the cell's tenure opened");
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let cell: Vec<Vec<Outcome>> = (sequence.iter())
        .map(|batch| sent(&mut ops, batch))
        .collect();
    let cell_drained = ops.drained();
    drop(ops);
    stop(&mut rig, tenure).unwrap();
    let cell_acts = captured(&kept);

    let dir = Dir::new();
    // The cell's layout holds thirty-two delta units ahead of its rounding, and the plan of as many journal blocks is that layout.
    let plan = Planned::new(&shape, 32).unwrap();
    assert_eq!(plan.layout, shape.layout().unwrap());
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape.bytes);
    let kept = watched(&mut rig);
    let storage = plan.storage().unwrap();
    let mut tenure = open(&mut rig, dir.path(), &plan, &storage, &mut || Ok(())).unwrap();
    let mut ops = Journaled::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let own: Vec<Vec<Outcome>> = (sequence.iter())
        .map(|batch| sent(&mut ops, batch))
        .collect();
    assert_eq!(ops.logged(), None, "no log is open");
    assert_eq!(ops.drained(), cell_drained);
    drop(ops);
    shut(&mut rig, tenure.volume).unwrap();
    let own_acts = captured(&kept);

    let fills = vec![Outcome::Acked; 2];
    let mut expected = vec![fills.clone(); 3];
    expected.extend(vec![vec![Outcome::Hit]; 6]);
    expected.push(vec![Outcome::Miss]);
    expected.push(fills);
    expected.extend(vec![vec![Outcome::Hit]; 2]);
    assert_eq!(cell, expected);
    assert_eq!(own, expected);
    assert!(
        cell_acts.events.len() > 64,
        "the sequence reached the device"
    );
    assert!(own_acts == cell_acts, "the two devices' captures differ");
}

/// With the log open, a fill reads `Acked` in the settle that published it, and each acknowledged fill appended one record, a replacement like a fill of a new key, while the record's block is neither sealed nor written. A get appends nothing.
#[test]
fn each_acknowledged_fill_appends_one_record_ahead_of_its_blocks_write() {
    let dir = Dir::new();
    let plan = plan(64);
    let classes = plan.shape.classes.clone();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ended = tenured(
        &mut rig,
        dir.path(),
        &plan,
        &mut || Ok(()),
        |rig, tenure| {
            let mut ops = Journaled::new(rig, tenure, SEED, &classes).unwrap();
            let mut appended = 0;
            for request in [fill(0, 1), fill(1, 1), fill(2, 1), fill(0, 2), fill(1, 2)] {
                assert_eq!(sent(&mut ops, &[request]), [Outcome::Acked]);
                appended += 1;
                let unwritten = Logged {
                    records: appended,
                    sealed: 0,
                    written: 0,
                };
                assert_eq!(ops.logged(), Some(unwritten), "{request:?}");
            }
            let read = sent(&mut ops, &[get(0), get(9)]);
            assert_eq!(read, [Outcome::Hit, Outcome::Miss]);
            assert_eq!(ops.logged().map(|log| log.records), Some(appended));
            let together = sent(&mut ops, &[fill(3, 1), fill(4, 1)]);
            assert_eq!(together, [Outcome::Acked; 2]);
            assert_eq!(ops.logged().map(|log| log.records), Some(appended + 2));
            assert_eq!(
                sent(&mut ops, &[request(Op::Invalidate, 0, 1)]),
                [Outcome::Error]
            );
            assert_eq!(ops.logged().map(|log| log.records), Some(appended + 2));
            Ok(())
        },
    );
    assert_eq!((ended.exit(), ended.cut), (0, None));
}

/// With the log open, a hit hands back the bytes of the pattern of the version last filled, in both classes, and a get whose bytes are another seed's pattern reads `Error`.
#[test]
fn a_hit_returns_the_exact_bytes_of_the_version_last_filled() {
    let dir = Dir::new();
    let plan = plan(64);
    let classes = plan.shape.classes.clone();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ended = tenured(
        &mut rig,
        dir.path(),
        &plan,
        &mut || Ok(()),
        |rig, tenure| {
            let mut ops = Journaled::new(rig, tenure, SEED, &classes).unwrap();
            ops.keep_hits = true;
            assert_eq!(
                sent(&mut ops, &[fill(0, 1), fill(1, 1)]),
                [Outcome::Acked; 2]
            );
            assert_eq!(sent(&mut ops, &[fill(1, 2)]), [Outcome::Acked]);
            for (key, version) in [(0, 1), (1, 2)] {
                assert_eq!(sent(&mut ops, &[get(key)]), [Outcome::Hit]);
                let class: Class = classes[(key % 2) as usize];
                let bytes = content(SEED, key, version, class.staged());
                assert!(ops.verified.take() == Some(Verified { version, bytes }));
            }
            drop(ops);
            let mut other = Journaled::new(rig, tenure, SEED + 1, &classes).unwrap();
            assert_eq!(sent(&mut other, &[get(0)]), [Outcome::Error]);
            Ok(())
        },
    );
    assert_eq!((ended.exit(), ended.cut), (0, None));
}

/// [`shape`] with a pool of two hundred keys, for the cases that fill more new keys than its twenty-four.
fn wide() -> Shape {
    Shape {
        keys: 200,
        ..shape()
    }
}

/// The fill of the `nth` new key of the small class, at version 1.
fn fresh(nth: u64) -> Request {
    fill(2 * nth, 1)
}

/// A tenure planned for a count of fill records acknowledges that many fills of new keys, and the volume's own writer writes each block the log seals to the block's unit of the layout's journal region. The log's open block is not written, and a shut writes nothing more.
#[test]
fn the_volumes_writer_writes_each_block_the_log_seals() {
    const FILLS: u64 = 120;
    let dir = Dir::new();
    let shape = wide();
    let plan = Planned::new(&shape, blocks(&shape, FILLS).unwrap()).unwrap();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape.bytes);
    let media = Rc::clone(&rig.media);
    let storage = plan.storage().unwrap();
    let mut tenure = open(&mut rig, dir.path(), &plan, &storage, &mut || Ok(())).unwrap();
    tenure.log(&mut rig, plan.bounds, &mut || Ok(())).unwrap();
    let start = tenure.record().expect("the store's record").cut;
    let (units, journal) = (plan.layout.units, plan.journal());
    let unit = |lsn: u64| {
        let at = (units - journal + (start + lsn) % journal) as usize * IO_UNIT;
        media.borrow()[at..at + IO_UNIT].to_vec()
    };

    let mut ops = Journaled::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    for nth in 0..FILLS {
        assert_eq!(
            sent(&mut ops, &[fresh(nth)]),
            [Outcome::Acked],
            "fill {nth}"
        );
    }
    let sealed = ops.logged().expect("the log is open").sealed;
    assert!((2..journal).contains(&sealed), "{sealed} of {journal}");
    for _ in 0..4096 {
        if ops.logged().is_some_and(|log| log.written == sealed) {
            break;
        }
        ops.step(&mut Vec::new());
    }
    let settled = Logged {
        records: FILLS,
        sealed,
        written: sealed,
    };
    assert_eq!(ops.logged(), Some(settled));
    drop(ops);
    for lsn in 0..sealed {
        assert!(unit(lsn).iter().any(|&byte| byte != 0), "block {lsn}");
    }
    assert!(unit(sealed).iter().all(|&byte| byte == 0), "the open block");
    shut(&mut rig, tenure.volume).unwrap();
    assert_eq!(logged(&storage), Some(settled));
    assert!(
        unit(sealed).iter().all(|&byte| byte == 0),
        "behind the shut"
    );
}

/// A fill that the log refuses for want of a journal block reads `Refused`, appends no record and changes no membership: a new key still misses, and a member keeps the version it held. Every later fill is refused as well, and the tenure still shuts.
#[test]
fn a_fill_the_log_refuses_reads_refused_and_changes_no_membership() {
    let dir = Dir::new();
    let shape = wide();
    let plan = Planned::new(&shape, 1).unwrap();
    let journal = plan.journal();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape.bytes);
    let ended = tenured(
        &mut rig,
        dir.path(),
        &plan,
        &mut || Ok(()),
        |rig, tenure| {
            let mut ops = Journaled::new(rig, tenure, SEED, &shape.classes).unwrap();
            ops.keep_hits = true;
            let refused =
                (0..shape.keys).find(|&nth| sent(&mut ops, &[fresh(nth)]) != [Outcome::Acked]);
            let refused = refused.expect("the log's blocks run out ahead of the pool's slots");
            let full = ops.logged().expect("the log is open");
            // The log holds its last block open or sealed it, so the refusal is the log's and no refusal of the pool's.
            assert!(full.sealed + 1 >= journal, "{full:?} of {journal} blocks");
            assert_eq!(full.records, refused, "a record for each acknowledged fill");

            assert_eq!(sent(&mut ops, &[fresh(refused)]), [Outcome::Refused]);
            assert_eq!(sent(&mut ops, &[get(2 * refused)]), [Outcome::Miss]);
            assert_eq!(sent(&mut ops, &[fill(0, 2)]), [Outcome::Refused]);
            assert_eq!(sent(&mut ops, &[get(0)]), [Outcome::Hit]);
            assert_eq!(ops.verified.take().map(|read| read.version), Some(1));
            assert_eq!(ops.logged().map(|log| log.records), Some(refused));
            Ok(())
        },
    );
    assert_eq!((ended.exit(), ended.cut), (0, None));
}

/// On the tenure's clock the log's open block seals when it is full or at a capture pass's start, and at no age. A replacement's record holds the slot it replaced until the record's block is written, so replacements past the pool's spare slots are refused while their records wait in the open block, however often the volume is polled, and are acknowledged again once the block is sealed, as a pass's start seals it, and the volume wrote it.
#[test]
fn a_replaced_slot_waits_for_the_write_of_its_records_block() {
    let dir = Dir::new();
    let plan = plan(64);
    let classes = plan.shape.classes.clone();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ended = tenured(
        &mut rig,
        dir.path(),
        &plan,
        &mut || Ok(()),
        |rig, tenure| {
            let storage = tenure.volume().storage();
            let mut ops = Journaled::new(rig, tenure, SEED, &classes).unwrap();
            for nth in 0..12 {
                assert_eq!(sent(&mut ops, &[fresh(nth)]), [Outcome::Acked]);
            }
            let replacements =
                (2..).flat_map(|version| (0..12).map(move |nth| fill(2 * nth, version)));
            let mut replacements = replacements.take(64);
            let held = replacements.find(|&request| sent(&mut ops, &[request]) != [Outcome::Acked]);
            let held = held.expect("the replaced slots run the pool out");
            let waiting = ops.logged().expect("the log is open");
            assert_eq!((waiting.sealed, waiting.written), (0, 0), "{waiting:?}");
            for _ in 0..256 {
                ops.step(&mut Vec::new());
            }
            assert_eq!(sent(&mut ops, &[held]), [Outcome::Refused]);
            assert_eq!(ops.logged(), Some(waiting));

            storage.with_suffix(|log| log.seal_cut()).unwrap();
            for _ in 0..256 {
                ops.step(&mut Vec::new());
            }
            let written = ops.logged().expect("the log is open");
            assert_eq!((written.sealed, written.written), (1, 1));
            assert_eq!(sent(&mut ops, &[held]), [Outcome::Acked]);
            Ok(())
        },
    );
    assert_eq!((ended.exit(), ended.cut), (0, None));
}
