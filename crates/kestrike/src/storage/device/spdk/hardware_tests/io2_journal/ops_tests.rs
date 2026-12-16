//! The journal tenure's operations over the cell's simulated rig: held to the cell's with no log open, and with the log open a record for each acknowledged fill, the exact bytes for each hit, and the volume's own write of each sealed block.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::cell::ops::{Class, Local, Op, Ops, Outcome, Request, Verified, content};
use super::super::cell::owner::{Cut, Opened, Shape, Storages, open as cell_open, stop};
use super::super::cell::sim::Sim;
use super::layout::{Planned, blocks};
use super::ops::Journaled;
use super::tenure::{Logged, Tenure, logged, open, shut, tenured};
use super::tenure_tests::{Dir, RECORDS, plan, shape};
use crate::storage::device::sim::{Capture, Fault, SimControl, Stage};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::Rig;
use crate::storage::{DeviceStatus, EXTENT_PAYLOAD, IO_UNIT, MetadataOutcome};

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

/// Starts `requests` together and steps `ops` until each has ended, each under its own id and once. Returns the outcomes in the requests' order and the steps taken.
fn stepped(ops: &mut impl Ops, requests: &[Request]) -> (Vec<Outcome>, usize) {
    let mut ended: Vec<(u64, Outcome)> = Vec::new();
    for (id, &request) in (0..).zip(requests) {
        ended.extend(ops.start(id, request).map(|outcome| (id, outcome)));
    }
    let mut steps = 0;
    while ended.len() < requests.len() {
        assert!(steps < 65536, "{ended:?} of {requests:?}");
        ops.step(&mut ended);
        steps += 1;
    }
    ended.sort_unstable_by_key(|&(id, _)| id);
    let ids = ended.iter().map(|&(id, _)| id);
    assert!(ids.eq(0..requests.len() as u64), "{ended:?}");
    let outcomes = ended.into_iter().map(|(_, outcome)| outcome);
    (outcomes.collect(), steps)
}

fn sent(ops: &mut impl Ops, requests: &[Request]) -> Vec<Outcome> {
    stepped(ops, requests).0
}

/// The log's reading with `records` appended, `sealed` blocks sealed and `written` of them written.
fn read(records: u64, sealed: u64, written: u64) -> Logged {
    Logged {
        records,
        sealed,
        written,
    }
}

/// Steps `ops` until `reached` holds of the log's reading, 4096 steps at the most, and returns the reading it stopped at. It panics where the log is not open.
fn until<'a, R: Rig<'a>>(
    ops: &mut Journaled<'_, '_, 'a, R>,
    reached: impl Fn(Logged) -> bool,
) -> Logged {
    for _ in 0..4096 {
        if ops.logged().is_some_and(&reached) {
            break;
        }
        ops.step(&mut Vec::new());
    }
    ops.logged().expect("the log is open")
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

/// Runs `run` over a tenure of `plan` with its log open, on a rig and in a state directory of its own, and holds the frame to exit 0.
fn over(
    plan: &Planned,
    run: impl for<'s, 'a> FnOnce(&mut Sim<'a>, &mut Tenure<'s, 'a, <Sim<'a> as Rig<'a>>::Disk>),
) {
    let dir = Dir::new();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        plan,
        &mut || Ok(()),
        |rig, tenure| {
            run(rig, tenure);
            Ok(())
        },
    );
    assert_eq!((ended.exit(), ended.cut), (0, None));
}

/// The batches of one sequence: fills of both classes two at a time, a get of each filled key, a get that misses, a replacement of two keys, two gets beside a fill, three fills against the shape's two fill slots, and a get of a filled key under the other class and under a class the shape lacks.
fn sequence() -> Vec<Vec<Request>> {
    let mut batches: Vec<Vec<Request>> = (0..3)
        .map(|pair| vec![fill(2 * pair, 1), fill(2 * pair + 1, 1)])
        .collect();
    batches.extend((0..6).map(|key| vec![get(key)]));
    batches.push(vec![get(9)]);
    batches.push(vec![fill(0, 2), fill(1, 2)]);
    batches.push(vec![get(0), get(1), fill(6, 1)]);
    batches.push(vec![fill(8, 1), fill(10, 1), fill(12, 1)]);
    let classed = |class| Request { class, ..get(0) };
    batches.push(vec![classed(1), classed(2)]);
    batches
}

/// With no log open, one sequence of gets and fills ends with the same outcomes through the cell's cold open and operations and through the module's, each batch in the same count of steps, and the two devices accept the same commands and deliver the same completions in the same order, from the attach to the driver's stop. The plan of the cell's thirty-two delta units is the cell's layout.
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
    let cell: Vec<_> = (sequence.iter())
        .map(|batch| stepped(&mut ops, batch))
        .collect();
    let cell_drained = ops.drained();
    drop(ops);
    stop(&mut rig, tenure).unwrap();
    let cell_acts = captured(&kept);

    let dir = Dir::new();
    let plan = Planned::new(&shape, 32).unwrap();
    assert_eq!(plan.layout, shape.layout().unwrap());
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape.bytes);
    let kept = watched(&mut rig);
    let storage = plan.storage().unwrap();
    let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &storage, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    let mut ops = Journaled::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let own: Vec<_> = (sequence.iter())
        .map(|batch| stepped(&mut ops, batch))
        .collect();
    assert_eq!((ops.logged(), ops.drained()), (None, cell_drained));
    drop(ops);
    shut(&mut rig, tenure.volume).unwrap();
    let own_acts = captured(&kept);

    use Outcome::{Acked, Error, Hit, Miss, Refused};
    let mut expected = vec![vec![Acked; 2]; 3];
    expected.extend(vec![vec![Hit]; 6]);
    expected.extend([vec![Miss], vec![Acked; 2], vec![Hit, Hit, Acked]]);
    expected.extend([vec![Acked, Acked, Refused], vec![Error; 2]]);
    let outcomes: Vec<_> = cell.iter().map(|(outcomes, _)| outcomes.clone()).collect();
    assert_eq!(outcomes, expected);
    assert_eq!(own, cell, "the outcomes and the steps of each batch");
    let reached = cell_acts.events.len() > 64;
    assert!(reached, "the sequence reached the device");
    assert!(own_acts == cell_acts, "the two devices' captures differ");
}

/// With the log open, each acknowledged fill appended one record, a replacement like a fill of a new key, while the record's block is neither sealed nor written. A get and an invalidation append nothing.
#[test]
fn each_acknowledged_fill_appends_one_record_ahead_of_its_blocks_write() {
    let plan = plan(RECORDS);
    over(&plan, |rig, tenure| {
        let mut ops = Journaled::new(rig, tenure, SEED, &plan.shape.classes).unwrap();
        let mut appended = 0;
        for request in [fill(0, 1), fill(1, 1), fill(2, 1), fill(0, 2), fill(1, 2)] {
            assert_eq!(sent(&mut ops, &[request]), [Outcome::Acked]);
            appended += 1;
            let unwritten = read(appended, 0, 0);
            assert_eq!(ops.logged(), Some(unwritten), "{request:?}");
        }
        let gets = sent(&mut ops, &[get(0), get(9)]);
        assert_eq!(gets, [Outcome::Hit, Outcome::Miss]);
        assert_eq!(ops.logged().map(|log| log.records), Some(appended));
        let together = sent(&mut ops, &[fill(3, 1), fill(4, 1)]);
        assert_eq!(together, [Outcome::Acked; 2]);
        assert_eq!(ops.logged().map(|log| log.records), Some(appended + 2));
        let ended = sent(&mut ops, &[request(Op::Invalidate, 0, 1)]);
        assert_eq!(ended, [Outcome::Error]);
        assert_eq!(ops.logged().map(|log| log.records), Some(appended + 2));
    });
}

/// With the log open a fill is acknowledged while the journal cell holds the write of an earlier block: the settle that published the fill waits for no block.
#[test]
fn a_fill_is_acknowledged_while_an_earlier_blocks_write_is_outstanding() {
    let plan = plan(RECORDS);
    over(&plan, |rig, tenure| {
        let control = rig.control().expect("the tenure's driver").clone();
        let storage = tenure.volume.storage();
        let mut ops = Journaled::new(rig, tenure, SEED, &plan.shape.classes).unwrap();
        assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
        storage.with_suffix(|log| log.seal_cut()).unwrap();
        let write = (0..64).find_map(|_| {
            ops.step(&mut Vec::new());
            control.ready(Stage::Execute).first().copied()
        });
        control.hold(write.expect("the block's write reaches the device"));
        assert_eq!(sent(&mut ops, &[fill(2, 1)]), [Outcome::Acked]);
        assert_eq!(ops.logged(), Some(read(2, 1, 0)));
        control.release(write.unwrap());
        assert_eq!(until(&mut ops, |log| log.written == 1).written, 1);
    });
}

/// A sealed block whose write fails past its retries ends the volume's metadata behind the acknowledgment of its fill, with no fill in flight to read `Error`. The frame cuts the run that returned and exits 1.
#[test]
fn a_block_write_that_fails_past_its_retries_cuts_the_run_that_returned() {
    let (dir, plan) = (Dir::new(), &plan(RECORDS));
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        plan,
        &mut || Ok(()),
        |rig, tenure| {
            let (control, storage) = (rig.control().unwrap().clone(), tenure.volume.storage());
            let mut ops = Journaled::new(rig, tenure, SEED, &plan.shape.classes).unwrap();
            assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
            storage.with_suffix(|log| log.seal_cut()).unwrap();
            let fail = |write| control.fault(write, Fault::Status(DeviceStatus::Kernel(-5)));
            for _ in 0..64 {
                ops.step(&mut Vec::new());
                control.ready(Stage::Execute).into_iter().for_each(&fail);
            }
            Ok(ops.logged())
        },
    );
    let cut = Cut::new("volume lost false, metadata MetadataFailed");
    assert_eq!((ended.exit(), ended.cut, ended.ran), (1, Some(cut), None));
}

/// Behind a run that returned, the frame reads the volume only once each sealed block's write has ended and the volume's writer has counted that end. A run returns on the poll that delivers the end of its last block's write, with the capture mutex held over that poll so the writer does not count the end: the log still reads the block unwritten and the metadata open. Where that write was the one whose failure passes the retries, the frame's steps count it, the metadata ends and the frame exits 1 with no run value; where the write succeeded, the frame's steps count it written and the frame exits 0 with the run's value.
#[test]
fn the_frame_reads_the_volume_behind_the_end_of_the_last_block_write() {
    let plan = &plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    // Fails each write of the one sealed block, the first `counted` of them with the writer free to count the failure, and returns on the poll that delivers the end of the next write, failed where `fails` and uncounted. With no such next write the run returns once the metadata has ended. Returns the frame's exit and cut, the log as the run last read it, and the writes failed.
    let failing = |counted: u32, fails: bool| {
        let dir = Dir::new();
        let mut rig = Sim::new(&arena, plan.shape.bytes);
        let mut failed = 0;
        let ended = tenured(
            &mut rig,
            None,
            dir.path(),
            plan,
            &mut || Ok(()),
            |rig, tenure| {
                let (control, storage) = (rig.control().unwrap().clone(), tenure.volume.storage());
                let mut ops = Journaled::new(rig, tenure, SEED, &plan.shape.classes).unwrap();
                assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
                drop(ops);
                storage.with_suffix(|log| log.seal_cut()).unwrap();
                let mut out = Vec::with_capacity(16);
                for _ in 0..4096 {
                    if tenure.volume.metadata_outcome() != MetadataOutcome::Open {
                        break;
                    }
                    if let Some(&write) = control.ready(Stage::Execute).first() {
                        let last = failed == counted;
                        if fails || !last {
                            failed += 1;
                            control.fault(write, Fault::Status(DeviceStatus::Kernel(-5)));
                        }
                        if last {
                            let capture = storage.pool().capture_membership_lock().unwrap();
                            for _ in 0..64 {
                                rig.step(&mut tenure.volume, &mut out);
                                out.clear();
                                if tenure.volume.journal_settled() {
                                    break;
                                }
                            }
                            drop(capture);
                            assert!(tenure.volume.journal_settled(), "the write ended");
                            break;
                        }
                    }
                    rig.step(&mut tenure.volume, &mut out);
                    out.clear();
                }
                Ok(logged(storage))
            },
        );
        let exit = ended.exit();
        (exit, ended.cut.map(|cut| cut.what), ended.ran, failed)
    };
    let ended_metadata = Some("volume lost false, metadata MetadataFailed".to_owned());
    let (exit, cut, ran, failures) = failing(u32::MAX, true);
    assert_eq!((exit, cut, ran), (1, ended_metadata.clone(), None));
    assert!(failures >= 1, "{failures}");

    let (exit, cut, ran, again) = failing(failures - 1, true);
    assert_eq!((exit, cut, ran), (1, ended_metadata, None));
    assert_eq!(again, failures, "the last failure stood uncounted");

    let (exit, cut, ran, none) = failing(0, false);
    let unwritten = Some(Some(read(1, 1, 0)));
    assert_eq!((exit, cut, ran, none), (0, None, unwritten, 0));
}

/// A log that was opened and reads closed ends a published fill with `Error`, refuses the fills behind it, and cuts the frame behind a run that returned. A fill is published in the first half of a settle; the capture mutex is then poisoned, which closes the log and drops its open block with the fill's record; the second half of that settle reads the fill `Error` where the cell's rule would acknowledge it on a settled journal cell.
#[test]
fn a_log_that_closes_behind_a_fills_publication_ends_the_fill_and_the_frame() {
    let (dir, plan) = (Dir::new(), &plan(RECORDS));
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        plan,
        &mut || Ok(()),
        |rig, tenure| {
            let storage = tenure.volume.storage();
            let mut ops = Journaled::new(rig, tenure, SEED, &plan.shape.classes).unwrap();
            assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
            let mut ended = Vec::new();
            assert_eq!(ops.start(7, fill(2, 1)), None);
            for _ in 0..4096 {
                ops.poll();
                ops.published(&mut ended);
                if ops.logged().is_some_and(|log| log.records == 2) {
                    break;
                }
                ops.acknowledged(&mut ended);
            }
            assert_eq!(
                (ops.logged(), ended.as_slice()),
                (Some(read(2, 0, 0)), &[][..])
            );
            storage.pool().capture_membership_lock().unwrap().poison();
            ops.acknowledged(&mut ended);
            assert_eq!(ended, [(7, Outcome::Error)]);
            assert_eq!(sent(&mut ops, &[fill(4, 1)]), [Outcome::Refused]);
            assert_eq!(
                sent(&mut ops, &[get(0), get(4)]),
                [Outcome::Hit, Outcome::Miss]
            );
            Ok(())
        },
    );
    let closed = Cut::new("suffix: the log does not read open behind the run");
    assert_eq!(
        (ended.exit(), ended.cut, ended.ran),
        (1, Some(closed), None)
    );
}

/// With the log open, a hit hands back the bytes of the pattern of the version last filled, in both classes, and a get whose bytes are another seed's pattern reads `Error`.
#[test]
fn a_hit_returns_the_exact_bytes_of_the_version_last_filled() {
    let plan = plan(RECORDS);
    let classes = &plan.shape.classes;
    over(&plan, |rig, tenure| {
        let mut ops = Journaled::new(rig, tenure, SEED, classes).unwrap();
        ops.keep_hits = true;
        let both = sent(&mut ops, &[fill(0, 1), fill(1, 1)]);
        assert_eq!(both, [Outcome::Acked; 2]);
        assert_eq!(sent(&mut ops, &[fill(1, 2)]), [Outcome::Acked]);
        for (key, version) in [(0, 1), (1, 2)] {
            assert_eq!(sent(&mut ops, &[get(key)]), [Outcome::Hit]);
            let class: Class = classes[(key % 2) as usize];
            let bytes = content(SEED, key, version, class.staged());
            assert!(ops.verified.take() == Some(Verified { version, bytes }));
        }
        drop(ops);
        let mut other = Journaled::new(rig, tenure, SEED + 1, classes).unwrap();
        assert_eq!(sent(&mut other, &[get(0)]), [Outcome::Error]);
    });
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

/// A class above one extent takes its sequence arena from the plan's payload: in a tenure whose plan asks one journal block its fill is acknowledged on a volume where the cell's layout leaves under one extent of payload and the cell counts no arena.
#[test]
fn a_class_above_one_extent_is_filled_where_the_cells_layout_counts_no_arena() {
    let mut shape = shape();
    (shape.bytes, shape.classes[1].body) = (100 * IO_UNIT as u64, EXTENT_PAYLOAD as usize);
    assert_eq!(shape.roots(), Ok(0));
    over(&Planned::new(&shape, 1).unwrap(), |rig, tenure| {
        let mut ops = Journaled::new(rig, tenure, SEED, &shape.classes).unwrap();
        assert_eq!(sent(&mut ops, &[fill(1, 1)]), [Outcome::Acked]);
    });
}

/// A tenure planned for a count of fill records acknowledges that many fills of new keys, and the volume's own writer writes each block the log seals to the block's unit of the layout's journal region, whose block count is the layout's and at or above the count the plan asked. The log's open block is not written, and a shut writes nothing more.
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
    let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &storage, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    tenure.log(&mut rig, plan.bounds, &mut || Ok(())).unwrap();
    let start = tenure.record().expect("the store's record").cut;
    let (units, journal) = (plan.layout.units, plan.journal());
    let unit = |lsn: u64| {
        let at = (units - journal + (start + lsn) % journal) as usize * IO_UNIT;
        media.borrow()[at..at + IO_UNIT].to_vec()
    };

    let mut ops = Journaled::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    for nth in 0..FILLS {
        let acked = sent(&mut ops, &[fresh(nth)]);
        assert_eq!(acked, [Outcome::Acked], "fill {nth}");
    }
    let sealed = ops.logged().expect("the log is open").sealed;
    assert!((2..journal).contains(&sealed), "{sealed} of {journal}");
    let settled = read(FILLS, sealed, sealed);
    assert_eq!(until(&mut ops, |log| log.written == sealed), settled);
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

/// A fill that the log refuses once its journal is used reads `Refused`, appends no record and changes no membership: a new key still misses, and a member keeps the version it held. The plan asks one journal block and the layout's rounding gives the journal [`Planned::journal`] blocks, the count the case holds the refusal to. The tenure still shuts.
#[test]
fn a_fill_the_log_refuses_reads_refused_and_changes_no_membership() {
    let shape = wide();
    let plan = Planned::new(&shape, 1).unwrap();
    over(&plan, |rig, tenure| {
        let mut ops = Journaled::new(rig, tenure, SEED, &shape.classes).unwrap();
        ops.keep_hits = true;
        let refused =
            (0..shape.keys).find(|&nth| sent(&mut ops, &[fresh(nth)]) != [Outcome::Acked]);
        let refused = refused.expect("the log's blocks run out ahead of the pool's slots");
        let full = ops.logged().expect("the log is open");
        // The log holds the last of the journal's blocks open or sealed it, so the refusal is the log's and no refusal of the pool's.
        assert!(full.sealed + 1 >= plan.journal(), "{full:?}");
        assert_eq!(full.records, refused, "a record for each acknowledged fill");

        assert_eq!(sent(&mut ops, &[fresh(refused)]), [Outcome::Refused]);
        assert_eq!(sent(&mut ops, &[get(2 * refused)]), [Outcome::Miss]);
        assert_eq!(sent(&mut ops, &[fill(0, 2)]), [Outcome::Refused]);
        assert_eq!(sent(&mut ops, &[get(0)]), [Outcome::Hit]);
        assert_eq!(ops.verified.take().map(|read| read.version), Some(1));
        assert_eq!(ops.logged().map(|log| log.records), Some(refused));
    });
}

/// On the tenure's clock the log's open block seals when it is full or at a capture pass's start, and at no age. A replacement's record holds the slot it replaced until the record's block is written, so replacements past the pool's spare slots are refused while their records wait in the open block, through 256 polls of the volume, and are acknowledged again once the block is sealed, as a pass's start seals it, and the volume wrote it.
#[test]
fn a_replaced_slot_waits_for_the_write_of_its_records_block() {
    let plan = plan(RECORDS);
    over(&plan, |rig, tenure| {
        let storage = tenure.volume.storage();
        let mut ops = Journaled::new(rig, tenure, SEED, &plan.shape.classes).unwrap();
        for nth in 0..12 {
            assert_eq!(sent(&mut ops, &[fresh(nth)]), [Outcome::Acked]);
        }
        let replacements = (2..).flat_map(|version| (0..12).map(move |nth| fill(2 * nth, version)));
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
        let written = until(&mut ops, |log| log.written == 1);
        assert_eq!((written.sealed, written.written), (1, 1));
        assert_eq!(until(&mut ops, |_| false), written);
        assert_eq!(sent(&mut ops, &[held]), [Outcome::Acked]);
    });
}
