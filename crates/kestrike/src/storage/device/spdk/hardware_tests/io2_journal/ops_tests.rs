//! The journal tenure's operations over the cell's simulated rig: held to the cell's with no log open, and with the log open a record for each acknowledged fill, the exact bytes for each hit, and the volume's own write of each sealed block.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::super::cell::binding::seal;
use super::super::cell::ops::{
    Class, Drained, Local, Op, Ops, Outcome, Request, Verified, content, key_bytes,
};
use super::super::cell::owner::{Cut, Opened, Shape, Storages, open as cell_open, stop};
use super::super::cell::shape::Record as Stated;
use super::super::cell::sim::Sim;
use super::super::cell::timed::Row;
use super::super::io2::tenure::Counted;
use super::layout::{Planned, blocks};
use super::ops::Journaled;
use super::run::mixed;
use super::tenure::{
    Ended, Holder, Journal, Logged, Tenure, first_pass, journal, logged, open, shut, tenured, zero,
};
use super::tenure_form;
use super::tenure_tests::{Dir, Latching, RECORDS, plan, sealed, shape};
use crate::failover::records::delta_blocks;
use crate::storage::checkpoint::PossiblyNamed;
use crate::storage::device::sim::{Capture, Captured, Fault, SimControl, Stage};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::delta::{Assembler, Block, Record, open as block_open};
use crate::storage::warm_cycle::Rig;
use crate::storage::{
    CaptureError, CommandToken, DeviceStatus, EXTENT_PAYLOAD, IO_UNIT, MetadataOutcome, Operation,
    ReadEvent, RefusalReason, Storage, SubmitRefusal,
};

pub(super) const SEED: u64 = 6;

/// The request of `op` for `key` at `version`, in the class of the key's parity.
fn request(op: Op, key: u64, version: u64) -> Request {
    Request {
        op,
        key,
        version,
        class: (key % 2) as usize,
    }
}

pub(super) fn fill(key: u64, version: u64) -> Request {
    request(Op::Fill, key, version)
}

pub(super) fn get(key: u64) -> Request {
    request(Op::Get, key, 1)
}

/// A get of `key` that asks for `version`, which a hit is held to.
pub(super) fn get_at(key: u64, version: u64) -> Request {
    request(Op::Get, key, version)
}

/// The ids of the batches' requests, each given once in the process, so an end that arrives behind its batch carries the id of no later batch.
static IDS: AtomicU64 = AtomicU64::new(0);

/// Starts `requests` together and steps `ops` until each has ended, each under an id of its own and once: an end under another id, as one of an earlier batch, fails the batch. Returns the outcomes in the requests' order and the steps taken.
fn stepped(ops: &mut impl Ops, requests: &[Request]) -> (Vec<Outcome>, usize) {
    let first = IDS.fetch_add(requests.len() as u64, Ordering::Relaxed);
    let mut ended: Vec<(u64, Outcome)> = Vec::new();
    for (id, &request) in (first..).zip(requests) {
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
    let own = first..first + requests.len() as u64;
    assert!(ids.eq(own), "an end of another batch: {ended:?}");
    let outcomes = ended.into_iter().map(|(_, outcome)| outcome);
    (outcomes.collect(), steps)
}

pub(super) fn sent(ops: &mut impl Ops, requests: &[Request]) -> Vec<Outcome> {
    stepped(ops, requests).0
}

/// Whether `outcomes`, those of one fill at a bound, read `Acked`, where the fill's other reading is `Refused`: any other outcome fails the case.
fn acked(outcomes: &[Outcome]) -> bool {
    match outcomes {
        [Outcome::Acked] => true,
        [Outcome::Refused] => false,
        other => panic!("a fill at a bound reads {other:?}"),
    }
}

/// Steps `ops` once with no operation in flight and holds that the step ended none: an end here arrived behind its batch.
fn idled(ops: &mut impl Ops) {
    let mut late = Vec::new();
    ops.step(&mut late);
    assert!(late.is_empty(), "an end behind its batch: {late:?}");
}

/// The log's reading with `records` appended, `sealed` blocks sealed and `written` of them written.
fn read(records: u64, sealed: u64, written: u64) -> Logged {
    Logged {
        records,
        sealed,
        written,
    }
}

/// Steps `ops`, with no operation in flight, until `reached` holds of the log's reading, 4096 steps at the most, and returns the reading it stopped at. It panics where the log is not open or a step ends an operation.
fn until<'a, R: Rig<'a>>(
    ops: &mut Journaled<'_, '_, 'a, R>,
    reached: impl Fn(Logged) -> bool,
) -> Logged {
    for _ in 0..4096 {
        if ops.logged().is_some_and(&reached) {
            break;
        }
        idled(ops);
    }
    ops.logged().expect("the log is open")
}

/// Starts the fill `request` under `id` over an open log and steps `ops` by the two halves of a settle until the first half has published the fill, which the log shows by one record more. The second half has not run behind that publication: the fill is published and not acknowledged. Returns what ended, which is nothing.
fn published<'a, R: Rig<'a>>(
    ops: &mut Journaled<'_, '_, 'a, R>,
    id: u64,
    request: Request,
) -> Vec<(u64, Outcome)> {
    let before = ops.logged().expect("the log is open").records;
    let mut ended = Vec::new();
    assert_eq!(ops.start(id, request), None);
    for _ in 0..4096 {
        ops.poll();
        ops.published(&mut ended);
        if ops.logged().is_some_and(|log| log.records > before) {
            break;
        }
        ops.acknowledged(&mut ended);
    }
    let records = ops.logged().map(|log| log.records);
    assert_eq!((records, ended.as_slice()), (Some(before + 1), &[][..]));
    ended
}

/// Keeps the control of the rig's first driver beside the count of the drivers the rig handed out, so a case reads the device's capture behind the driver's stop and holds the rig to that one driver.
fn watched(rig: &mut Sim<'_>) -> Rc<RefCell<(Option<SimControl>, usize)>> {
    let kept = Rc::new(RefCell::new((None, 0)));
    let keep = Rc::clone(&kept);
    rig.watch = Some(Box::new(move |control| {
        if let Some(control) = control {
            let mut kept = keep.borrow_mut();
            kept.0.get_or_insert_with(|| control.clone());
            kept.1 += 1;
        }
    }));
    kept
}

/// The capture of the one driver the rig handed out: a rig that handed out none, or a second one, fails the case.
fn captured(kept: &RefCell<(Option<SimControl>, usize)>) -> Capture {
    let kept = kept.borrow();
    assert_eq!(kept.1, 1, "the rig handed out one driver");
    let capture = kept.0.as_ref().map(SimControl::capture);
    let capture = capture.expect("the rig attached a driver");
    assert!(!capture.overflow, "the capture holds every event");
    capture
}

/// The cases' watcher holds a rig to one driver. Behind one driver the reading of the capture passes; once the rig hands out a second, which no stop of the first came ahead of, the reading fails, though the first driver's capture still stands.
#[test]
fn the_watcher_refuses_the_capture_of_a_rig_that_handed_out_two_drivers() {
    use super::super::cell::owner::CellRig;
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let kept = watched(&mut rig);
    let first = rig.driver().unwrap();
    drop(captured(&kept));
    let second = rig.driver().unwrap();
    let read = std::panic::AssertUnwindSafe(|| drop(captured(&kept)));
    let refused = std::panic::catch_unwind(read).expect_err("a second driver");
    let said = refused
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default();
    assert!(said.contains("the rig handed out one driver"), "{said}");
    rig.stop_driver(first).unwrap();
    rig.stop_driver(second).unwrap();
}

/// The byte offset on the device of the journal unit that takes the first block of a log whose store's record cuts at `cut`, under `plan`'s layout.
fn first_block(plan: &Planned, cut: u64) -> u64 {
    let (units, journal) = (plan.layout.units, plan.journal());
    (units - journal + cut % journal) * IO_UNIT as u64
}

/// Seals the open block of `storage`'s log and fails each write of the unit at `unit` at the device, and no other command, through 64 turns of `step`, the caller's step of the tenure, which starts no operation. Returns the writes it failed, in the order of their submission.
fn failed(
    step: &mut dyn FnMut(),
    (control, storage): (&SimControl, &Storage<TestPlatform>),
    unit: u64,
) -> Vec<CommandToken> {
    storage.with_suffix(|log| log.seal_cut()).unwrap();
    let mut failed = Vec::new();
    for _ in 0..64 {
        step();
        let submitted = control.capture().events;
        let writes = |token: CommandToken| {
            let of = |event: &Captured| match *event {
                Captured::Submitted {
                    token: at,
                    operation,
                    device,
                    ..
                } => at == token && operation == Operation::Write && device.start() == unit,
                Captured::Delivered { .. } => false,
            };
            submitted.iter().any(of)
        };
        for token in control.ready(Stage::Execute) {
            if writes(token) && !failed.contains(&token) {
                control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                failed.push(token);
            }
        }
    }
    failed
}

/// Operations for the helpers' own case: each request ends at the second settle behind its start, and that end is reported once more at the settle behind it.
#[derive(Default)]
struct Twice {
    started: Vec<u64>,
    waited: Vec<u64>,
    ended: Vec<u64>,
}

impl Ops for Twice {
    fn start(&mut self, id: u64, _: Request) -> Option<Outcome> {
        self.started.push(id);
        None
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let first = std::mem::replace(&mut self.waited, std::mem::take(&mut self.started));
        let again = std::mem::replace(&mut self.ended, first);
        let ids = again.iter().chain(&self.ended);
        ended.extend(ids.map(|&id| (id, Outcome::Acked)));
    }
}

/// The cases' helpers refuse an end that arrives behind its batch: one that a step with no operation in flight reports, and one of an earlier batch that a later batch's step reports ahead of that batch's own end, where it would stand in for it under ids that each batch counts from zero.
#[test]
fn the_helpers_refuse_an_end_behind_its_batch() {
    let refused = |behind: fn(&mut Twice)| {
        let unwound = std::panic::catch_unwind(|| {
            let mut ops = Twice::default();
            assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
            behind(&mut ops);
        });
        let payload = unwound.expect_err("the helper refuses the second end");
        payload.downcast_ref::<String>().cloned().unwrap()
    };
    assert!(refused(idled).starts_with("an end behind its batch"));
    let later = refused(|ops| drop(sent(ops, &[fill(2, 1)])));
    assert!(later.starts_with("an end of another batch"), "{later}");
}

/// Runs `run` over a tenure of `plan` with its log open, on a rig and in a state directory of its own, and returns what the frame left.
pub(super) fn framed(
    plan: &Planned,
    run: impl for<'s, 'a> FnOnce(&mut Sim<'a>, &mut Tenure<'s, 'a, <Sim<'a> as Rig<'a>>::Disk>),
) -> Ended<()> {
    let dir = Dir::new();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    tenured(
        &mut rig,
        None,
        dir.path(),
        plan,
        &mut || Ok(()),
        |rig, tenure| {
            run(rig, tenure);
            Ok(())
        },
    )
}

/// Runs `run` over a tenure of `plan` as [`framed`] does, and holds the frame to exit 0.
pub(super) fn over(
    plan: &Planned,
    run: impl for<'s, 'a> FnOnce(&mut Sim<'a>, &mut Tenure<'s, 'a, <Sim<'a> as Rig<'a>>::Disk>),
) {
    let ended = framed(plan, run);
    assert_eq!((ended.exit(), ended.cut), (0, None));
}

/// The batches of one sequence: fills of both classes two at a time, a get of each filled key, a get that misses, a replacement of two keys, two gets of the replaced keys at their new version beside a fill, three fills against the shape's two fill slots, and a get of a filled key under the other class and under a class the shape lacks.
fn sequence() -> Vec<Vec<Request>> {
    let mut batches: Vec<Vec<Request>> = (0..3)
        .map(|pair| vec![fill(2 * pair, 1), fill(2 * pair + 1, 1)])
        .collect();
    batches.extend((0..6).map(|key| vec![get(key)]));
    batches.push(vec![get(9)]);
    batches.push(vec![fill(0, 2), fill(1, 2)]);
    let replaced = |key| get_at(key, 2);
    batches.push(vec![replaced(0), replaced(1), fill(6, 1)]);
    batches.push(vec![fill(8, 1), fill(10, 1), fill(12, 1)]);
    let classed = |class| Request {
        class,
        ..replaced(0)
    };
    batches.push(vec![classed(1), classed(2)]);
    batches
}

/// [`shape`] under a record of the cell's values with a read-ahead of two commands, six read commands and a command table of twelve.
fn ahead() -> Shape {
    let record = br#"{"read_ops":2,"read_commands":6,"read_ahead":2,"buffer_bytes":16384,"table_depth":12,"metadata_commands":1}"#;
    Shape {
        record: Some(Stated::parse(record).unwrap()),
        ..shape()
    }
}

/// [`shape`] on a volume whose payload holds two objects of the second class and no third: the cell's prefix and 120 units.
fn tight() -> Shape {
    let prefix = shape().layout().unwrap().units;
    Shape {
        bytes: (prefix + 120) * IO_UNIT as u64,
        ..shape()
    }
}

/// The read commands that stand ready to execute at `control`'s device, in the device's order: the ready commands whose submission the capture records as a read.
pub(super) fn ready_reads(control: &SimControl) -> Vec<CommandToken> {
    let submitted = control.capture().events;
    let read = |token: &CommandToken| {
        let of = |event: &Captured| match *event {
            Captured::Submitted {
                token: at,
                operation,
                ..
            } => at == *token && operation == Operation::Read,
            Captured::Delivered { .. } => false,
        };
        submitted.iter().any(of)
    };
    let ready = control.ready(Stage::Execute).into_iter();
    ready.filter(read).collect()
}

/// Operations whose poll, while `fails`, fails one read at the device, once: the first read command that stands ready to execute. The last other read that stands ready with it is held in the device through four polls more, so the failed command's end arrives while a command of its get is outstanding. Every other call is `ops`'s own.
struct Failing<'c, O> {
    ops: O,
    control: &'c SimControl,
    fails: bool,
    held: Option<(CommandToken, u32)>,
}

impl<O: Ops> Ops for Failing<'_, O> {
    fn prepare(&mut self, request: Request) {
        self.ops.prepare(request);
    }

    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.ops.start(id, request)
    }

    fn poll(&mut self) {
        match self.held.take() {
            Some((token, 0)) => self.control.release(token),
            Some((token, polls)) => self.held = Some((token, polls - 1)),
            None => {}
        }
        if self.fails {
            let mut reads = ready_reads(self.control).into_iter();
            if let Some(first) = reads.next() {
                (self.control).fault(first, Fault::Status(DeviceStatus::Kernel(-5)));
                self.held = reads.next_back().map(|last| (last, 4));
                if let Some((last, _)) = self.held {
                    self.control.hold(last);
                }
                self.fails = false;
            }
        }
        self.ops.poll();
    }

    fn failed(&self) -> Option<String> {
        self.ops.failed()
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.ops.settle(ended);
    }
}

/// Steps each batch of `sequence` through `ops`, with one read failed at the device inside the batch `fails` names, and returns each batch's outcomes and steps beside `ops`.
fn ran<O: Ops>(
    ops: O,
    control: &SimControl,
    sequence: &[Vec<Request>],
    fails: Option<usize>,
) -> (Vec<(Vec<Outcome>, usize)>, O) {
    let mut ops = Failing {
        ops,
        control,
        fails: false,
        held: None,
    };
    let batches = sequence.iter().enumerate().map(|(at, batch)| {
        ops.fails |= fails == Some(at);
        let ended = stepped(&mut ops, batch);
        assert!(!ops.fails, "premise: batch {at} reaches the read to fail");
        ended
    });
    let batches = batches.collect();
    assert!(!ops.fails, "premise: the read to fail reached the device");
    assert!(ops.held.is_none(), "premise: the held read was released");
    (batches, ops.ops)
}

/// Runs `sequence` through the cell's cold open and operations and through the module's, with no log open, over the plan of `shape` at the cell's thirty-two delta units, whose layout is the cell's, each on a device and in a state directory of its own; inside the batch that `fails` names, one read fails at each device. The two runs end each batch with the same outcomes in the same count of steps and report the same gets from their drains, and the two devices accept the same commands and deliver the same completions in the same order, from the attach to the driver's stop. Returns the outcomes of each batch and the gets reported from the drains.
fn compared(
    shape: &Shape,
    sequence: &[Vec<Request>],
    fails: Option<usize>,
) -> (Vec<Vec<Outcome>>, Drained) {
    let classes = shape.classes.clone();

    let dir = Dir::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, shape);
    let kept = watched(&mut rig);
    let storages = Storages::default();
    let (record, tenure) = cell_open(&mut rig, dir.path(), shape, &storages, &mut || Ok(()));
    assert_eq!(record.open, Opened::Cold, "{record:?}");
    let mut tenure = tenure.expect("the cell's tenure opened");
    let control = rig.control().expect("the cell's driver").clone();
    let ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let (cell, ops) = ran(ops, &control, sequence, fails);
    let cell_drained = ops.drained();
    drop(ops);
    stop(&mut rig, tenure).unwrap();
    assert_eq!((rig.attached(), rig.stops), (false, 1), "one driver");
    let cell_acts = captured(&kept);

    let dir = Dir::new();
    let plan = Planned::new(shape, 32).unwrap();
    assert_eq!(plan.layout, shape.layout().unwrap());
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, shape);
    let kept = watched(&mut rig);
    let holder = Holder::default();
    let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    let control = rig.control().expect("the tenure's driver").clone();
    let ops = Journaled::new(&mut rig, &mut tenure, SEED).unwrap();
    let (own, ops) = ran(ops, &control, sequence, fails);
    assert_eq!((ops.logged(), ops.drained()), (None, cell_drained));
    drop(ops);
    shut(&mut rig, tenure.volume).unwrap();
    assert_eq!((rig.attached(), rig.stops), (false, 1), "one driver");
    let own_acts = captured(&kept);

    assert_eq!(own, cell, "the outcomes and the steps of each batch");
    let reached = cell_acts.events.len() > 64;
    assert!(reached, "the sequence reached the device");
    assert!(own_acts == cell_acts, "the two devices' captures differ");
    let outcomes = cell.into_iter().map(|(outcomes, _)| outcomes);
    (outcomes.collect(), cell_drained)
}

/// With no log open, one sequence of gets and fills ends with the same outcomes through the cell's cold open and operations and through the module's, each batch in the same count of steps, and the two devices accept the same commands and deliver the same completions in the same order, from the attach to the driver's stop, as [`compared`] holds them. The sequence runs over the cases' shape under the cell's own values, which read one command at a time, and again under a record with a read-ahead of two commands, where a get asks its grants ahead; its outcomes are the same under both and as written out here. Its last batch gets a filled key under the other class, whose read completes with the split the key was filled under and reads `Mismatched`, and under a class the shape lacks, which starts no read and reads `Error`. A second sequence runs over a payload that two objects of the second class fill: the fill of a third is refused at its reservation, and the two fills of the first class that start behind it in its batch are acknowledged, which they are where the fill slot of the refused fill is taken back ahead of the next fill's start. A third sequence fails one read of a get at the device, under the read-ahead, while another command of that get is held in the device: the get reads `Error` once its read has drained, both runs report it from their drains, and a later get of the key reads `Hit`. A fourth sequence runs over the shape with three fill slots and starts a fill of the first class ahead of two fills of the second class in one batch: all three are acknowledged and a get of each key reads `Hit`. The first fill is published while the other two stage, so the two devices accept the same writes only where both runs keep those two in their start order.
#[test]
fn with_no_log_open_the_operations_give_the_cells_outcomes_and_device_acts() {
    use Outcome::{Acked, Error, Hit, Miss, Refused};
    let mismatched = tenure_form::mismatched();
    let mut expected = vec![vec![Acked; 2]; 3];
    expected.extend(vec![vec![Hit]; 6]);
    expected.extend([vec![Miss], vec![Acked; 2], vec![Hit, Hit, Acked]]);
    expected.extend([vec![Acked, Acked, Refused], vec![mismatched, Error]]);
    assert_eq!(compared(&shape(), &sequence(), None).0, expected);
    assert_eq!(ahead().values().read_ahead, 2, "premise: a read-ahead");
    let ahead = ahead();
    assert_eq!(
        compared(&ahead, &sequence(), None).0,
        expected,
        "read-ahead"
    );

    let pressed = [
        vec![fill(1, 1)],
        vec![fill(3, 1)],
        vec![fill(5, 1), fill(0, 1), fill(2, 1)],
        vec![get(1), get(5)],
    ];
    let mut expected = vec![vec![Acked]; 2];
    expected.extend([vec![Refused, Acked, Acked], vec![Hit, Miss]]);
    let tight = compared(&tight(), &pressed, None);
    assert_eq!(tight.0, expected, "a tight payload");

    let failed = [vec![fill(1, 1)], vec![get(1)], vec![get(1)]];
    let (outcomes, drained) = compared(&ahead, &failed, Some(1));
    assert_eq!(
        outcomes,
        [vec![Acked], vec![Error], vec![Hit]],
        "a failed read"
    );
    let late = Drained { hit: 0, other: 1 };
    assert_eq!(drained, late, "the get was reported from its read's drain");

    let three = Shape {
        concurrency: 3,
        ..shape()
    };
    let mut ordered = vec![vec![fill(0, 1), fill(1, 1), fill(3, 1)]];
    ordered.extend([0, 1, 3].map(|key| vec![get(key)]));
    let mut expected = vec![vec![Acked; 3]];
    expected.extend(vec![vec![Hit]; 3]);
    let slots = compared(&three, &ordered, None);
    assert_eq!(slots.0, expected, "three fill slots");
}

/// With the log open, each acknowledged fill appended one record, a replacement like a fill of a new key, while the record's block is neither sealed nor written. A get and an invalidation append nothing.
#[test]
fn each_acknowledged_fill_appends_one_record_ahead_of_its_blocks_write() {
    let plan = plan(RECORDS);
    over(&plan, |rig, tenure| {
        let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
        let mut appended = 0;
        for request in [fill(0, 1), fill(1, 1), fill(2, 1), fill(0, 2), fill(1, 2)] {
            assert_eq!(sent(&mut ops, &[request]), [Outcome::Acked]);
            appended += 1;
            let unwritten = read(appended, 0, 0);
            assert_eq!(ops.logged(), Some(unwritten), "{request:?}");
        }
        let gets = sent(&mut ops, &[get_at(0, 2), get(9)]);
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
        let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
        assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
        storage.with_suffix(|log| log.seal_cut()).unwrap();
        let write = (0..64).find_map(|_| {
            idled(&mut ops);
            control.ready(Stage::Execute).first().copied()
        });
        control.hold(write.expect("the block's write reaches the device"));
        assert_eq!(sent(&mut ops, &[fill(2, 1)]), [Outcome::Acked]);
        assert_eq!(ops.logged(), Some(read(2, 1, 0)));
        control.release(write.unwrap());
        assert_eq!(until(&mut ops, |log| log.written == 1).written, 1);
    });
}

/// A sealed block whose write fails past its retries ends the volume's metadata behind the acknowledgment of its fill, with no fill in flight to read `Error`. The frame cuts the run that returned, exits 1 with no run value, and shuts the tenure: its driver is stopped once. The run fails the writes of the block's unit of the journal region and no other command, and the unit is counted here from the record's cut and the layout. Behind the fill's acknowledgment the device's capture holds one write of that unit for the first try and for each of the volume's retries, each delivered with the failure ahead of the next one's submission, and no write of the unit more.
#[test]
fn a_block_write_that_fails_past_its_retries_cuts_the_run_that_returned() {
    let (dir, plan) = (Dir::new(), &plan(RECORDS));
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let kept = watched(&mut rig);
    let (mut faulted, mut unit, mut tries) = (Vec::new(), 0, 0);
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        plan,
        &mut || Ok(()),
        |rig, tenure| {
            let (control, storage) = (rig.control().unwrap().clone(), tenure.volume.storage());
            unit = first_block(plan, tenure.record().expect("the store's record").cut);
            tries = storage.metadata_retries as usize + 1;
            let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
            assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
            control.clear_capture();
            faulted = failed(&mut || idled(&mut ops), (&control, storage), unit);
            Ok(())
        },
    );
    let cut = Cut::new("volume lost false, metadata MetadataFailed");
    assert_eq!((ended.exit(), ended.cut, ended.ran), (1, Some(cut), None));
    assert_eq!((rig.attached(), rig.stops), (false, 1));

    assert_eq!(faulted.len(), tries, "the first write and each retry");
    let block = |event: &Captured| match *event {
        Captured::Submitted {
            operation, device, ..
        } => operation == Operation::Write && device.start() == unit,
        Captured::Delivered { token, .. } => faulted.contains(&token),
    };
    let capture = captured(&kept);
    let mut events = capture.events.iter().filter(|event| block(event));
    for &token in &faulted {
        let submitted = events.next().expect("a write of the block's unit");
        assert!(
            matches!(*submitted, Captured::Submitted { token: at, .. } if at == token),
            "{submitted:?} for {token:?}"
        );
        let status = DeviceStatus::Kernel(-5);
        let delivered = Captured::Delivered { token, status };
        assert_eq!(events.next(), Some(&delivered));
    }
    assert_eq!(events.next(), None, "no write of the unit behind the last");
}

/// The check behind a run is one a caller of the open, the log's opening and the shut makes itself. Such a caller reads a fill acknowledged, fails the write of its sealed block past the retries with no fill in flight, and reads from the check the cut of the ended metadata, where the shut behind it returns `Ok`.
#[test]
fn the_check_behind_a_run_names_ended_metadata_that_the_shut_does_not() {
    let (dir, plan) = (Dir::new(), plan(RECORDS));
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let holder = Holder::default();
    let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    let storage = tenure.volume.storage();
    tenure.log(&mut rig, &mut || Ok(())).unwrap();
    assert_eq!(tenure.whole(&mut rig), Ok(()));
    let control = rig.control().unwrap().clone();
    let unit = first_block(&plan, tenure.record().expect("the store's record").cut);
    let mut ops = Journaled::new(&mut rig, &mut tenure, SEED).unwrap();
    assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
    let faulted = failed(&mut || idled(&mut ops), (&control, storage), unit);
    assert_eq!(faulted.len(), storage.metadata_retries as usize + 1);
    drop(ops);
    let ended = Cut::new("volume lost false, metadata MetadataFailed");
    assert_eq!(tenure.whole(&mut rig), Err(ended));
    assert_eq!(shut(&mut rig, tenure.volume), Ok(()));
    assert_eq!((rig.attached(), rig.stops), (false, 1));
}

/// What a case makes of a tenure ahead of the check behind a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ends {
    /// A read failure that the rig reports at one reading and at none behind it.
    Once,
    /// A read failure that the rig latched.
    Latched,
    /// The device refuses its next submit as a device that is gone.
    Lost,
    /// Each write of the sealed block fails at the device, past the volume's retries.
    Metadata,
    /// The volume is closed.
    Closed,
    /// The capture mutex is poisoned by its holder, which closes the log there.
    Poisoned,
    /// Nothing: the tenure stands whole.
    Whole,
    /// Another holder has the capture mutex until the drain's third step.
    Freed,
    /// Another holder has the capture mutex through every step.
    Held,
}

/// The check behind a run, [`Tenure::whole`], over a tenure of `plan` with its log open and one sealed block that no poll staged, with `ends` made ahead of it, over a rig with a patience of `POLLS` polls, or the simulated rig's where `POLLS` is 0: what the check returned, the steps it took and the log behind it.
pub(super) fn drain_under<const POLLS: usize>(
    plan: &Planned,
    ends: Ends,
) -> (Result<(), Cut>, usize, Option<Logged>) {
    let dir = Dir::new();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::new(&arena, plan.shape.bytes);
    let holder = Holder::default();
    let (_, tenure) = open(&mut sim, None, dir.path(), plan, &holder, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    tenure.log(&mut sim, &mut || Ok(())).unwrap();
    let storage = tenure.volume.storage();
    let control = sim.control().unwrap().clone();
    let unit = first_block(plan, tenure.record().expect("the store's record").cut);
    sealed(&mut sim, &mut tenure);
    match ends {
        Ends::Lost => control.refuse_next(SubmitRefusal {
            reason: RefusalReason::DeviceGone,
            code: None,
        }),
        Ends::Metadata => {
            let mut ops = Journaled::new(&mut sim, &mut tenure, SEED).unwrap();
            let faulted = failed(&mut || idled(&mut ops), (&control, storage), unit);
            assert_eq!(faulted.len(), storage.metadata_retries as usize + 1);
        }
        Ends::Closed => drop(tenure.volume.close()),
        Ends::Poisoned => {
            let mut capture = tenure_form::membership(storage.pool()).unwrap();
            capture.poison();
        }
        _ => {}
    }
    let taken = || tenure_form::membership(storage.pool()).unwrap();
    let held = (ends == Ends::Held).then(taken);
    let mut freed = (ends == Ends::Freed).then(taken);
    let mut frees = |step: usize| {
        if step == 3 {
            freed.take();
        }
    };
    let mut rig = Latching::<POLLS>::over(&mut sim);
    rig.each = Some(&mut frees);
    match ends {
        Ends::Once => rig.once.set(Some("once".to_owned())),
        Ends::Latched => rig.failed = Some("made".to_owned()),
        _ => {}
    }
    let ended = tenure.whole(&mut rig);
    assert_eq!(
        rig.read_failure(),
        rig.failed,
        "no failure but a latched one"
    );
    let steps = rig.steps;
    drop((rig, held));
    let log = logged(storage);
    shut(&mut sim, tenure.volume).unwrap();
    (ended, steps, log)
}

/// A drain that failed is an error with the cut of what ended it, and a drain that is done is `Ok`. Over a tenure with its log open and one sealed block that no poll staged, each of these ends the check behind a run with its cut: a read failure that the rig reports at one reading and at none behind it, with no step taken, a read failure that the rig latched, a volume that the device's refusal of the block's submit lost, metadata that the block's write ended by failing past its retries, a volume that was closed, and a log that a poisoned capture mutex closed. Over a tenure whose log never opened the cut is the log's, with no step taken. The steps over a whole tenure end `Ok` behind the step that counted the block written and the two steps of the check's one read behind it. A capture mutex that another holds through the drain's first two steps ends nothing, and the drain ends `Ok` behind it with the block read written; one that another holds through every step of a patience of eight polls fails the drain behind the eighth, as a log that was not read, and the block stands unwritten.
#[test]
fn a_drain_that_failed_is_an_error_with_the_cut_of_what_ended_it() {
    let plan = plan(RECORDS);
    let unread = "suffix: the log does not read open behind the run";
    let failed = [
        (Ends::Once, "read-step once", 0),
        (Ends::Latched, "read-step made", 0),
        (Ends::Lost, "volume lost true, metadata Open", 1),
        (
            Ends::Metadata,
            "volume lost false, metadata MetadataFailed",
            0,
        ),
        (Ends::Closed, "volume readiness Closed", 0),
        (Ends::Poisoned, unread, 0),
    ];
    for (ends, cut, taken) in failed {
        let (ended, steps, _) = drain_under::<0>(&plan, ends);
        assert_eq!((ended, steps), (Err(Cut::new(cut)), taken), "{ends:?}");
    }
    let (ended, steps, log) = drain_under::<0>(&plan, Ends::Whole);
    assert_eq!((ended, steps, log), (Ok(()), 4, Some(read(1, 1, 1))));
    let (ended, steps, log) = drain_under::<0>(&plan, Ends::Freed);
    assert_eq!((ended, steps > 3, log), (Ok(()), true, Some(read(1, 1, 1))));
    let (ended, steps, log) = drain_under::<8>(&plan, Ends::Held);
    let unwritten = Some(read(1, 1, 0));
    assert_eq!((ended, steps, log), (Err(Cut::new(unread)), 8, unwritten));

    // A tenure whose log never opened: the drain's first reading fails it.
    let dir = Dir::new();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::new(&arena, plan.shape.bytes);
    let holder = Holder::default();
    let (_, tenure) = open(&mut sim, None, dir.path(), &plan, &holder, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    let mut rig = Latching::<0>::over(&mut sim);
    let ended = tenure.whole(&mut rig);
    assert_eq!((ended, rig.steps), (Err(Cut::new(unread)), 0), "unopened");
    shut(&mut sim, tenure.volume).unwrap();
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
                let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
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
                            let capture = tenure_form::membership(storage.pool()).unwrap();
                            for _ in 0..64 {
                                rig.step(&mut tenure.volume, &mut out);
                                out.clear();
                                if tenure.volume.journal_settled() {
                                    break;
                                }
                            }
                            drop(capture);
                            assert!(tenure.volume.journal_settled(), "the write ended");
                            let open = tenure.volume.metadata_outcome() == MetadataOutcome::Open;
                            let uncounted = (open, logged(tenure.volume.storage()));
                            assert_eq!(uncounted, (true, Some(read(1, 1, 0))), "not yet counted");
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

/// The frame's steps behind a run count each sealed block, also one whose write the run left unstaged. A run seals a first block and holds its write in the device, seals a second, which waits behind the first for the journal cell, releases the first write and returns with no poll more, both blocks unwritten. The frame exits 0 with the run's value, and the log read at the last step ahead of the close, which the rig keeps, reads both blocks written.
#[test]
fn the_frame_counts_each_sealed_block_ahead_of_the_close() {
    let (dir, plan) = (Dir::new(), &plan(RECORDS));
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::new(&arena, plan.shape.bytes);
    let mut rig = Latching::<0>::over(&mut sim);
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        plan,
        &mut || Ok(()),
        |rig, tenure| {
            let control = rig.sim.control().unwrap().clone();
            let storage = tenure.volume.storage();
            let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
            assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
            storage.with_suffix(|log| log.seal_cut()).unwrap();
            let write = (0..64).find_map(|_| {
                idled(&mut ops);
                control.ready(Stage::Execute).first().copied()
            });
            let write = write.expect("the first block's write reaches the device");
            control.hold(write);
            assert_eq!(sent(&mut ops, &[fill(2, 1)]), [Outcome::Acked]);
            storage.with_suffix(|log| log.seal_cut()).unwrap();
            control.release(write);
            Ok(ops.logged())
        },
    );
    let handed = Some(Some(read(2, 2, 0)));
    assert_eq!((ended.exit(), ended.cut, ended.ran), (0, None, handed));
    assert_eq!(rig.seen, Some(read(2, 2, 2)), "ahead of the close");
    assert_eq!((sim.attached(), sim.stops), (false, 1));
}

/// A log that was opened and reads closed ends a published fill with `Error`, refuses the fills behind it, and cuts the frame behind a run that returned. A fill is published in the first half of a settle. While a holder that did not poison it has the capture mutex, the second half of a settle leaves the fill pending. The capture mutex is then poisoned, which closes the log and drops its open block with the fill's record, and the second half of a settle reads the fill `Error` where the cell's rule would acknowledge it on a settled journal cell.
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
            let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
            assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
            let own = IDS.fetch_add(1, Ordering::Relaxed);
            let mut ended = published(&mut ops, own, fill(2, 1));
            assert_eq!(ops.logged(), Some(read(2, 0, 0)));
            let mut capture = tenure_form::membership(storage.pool()).unwrap();
            ops.acknowledged(&mut ended);
            assert!(ended.is_empty(), "under a held capture mutex: {ended:?}");
            capture.poison();
            drop(capture);
            ops.acknowledged(&mut ended);
            assert_eq!(ended, [(own, Outcome::Error)]);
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

/// A fill that stands published when the volume's metadata ends reads `Error`. The fill is published in the first half of a settle and its record's block is sealed; each write of the block's unit fails at the device, through the volume's retries, with no settle between them. The metadata's end leaves the log open and withholds the volume's readiness, and the second half of a settle reads the fill `Error`. The frame ends with the cut of the ended metadata.
#[test]
fn a_fill_published_ahead_of_the_metadatas_end_reads_error() {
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
            let unit = first_block(plan, tenure.record().expect("the store's record").cut);
            let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
            let mut ended = published(&mut ops, 7, fill(0, 1));
            let faulted = failed(&mut || ops.poll(), (&control, storage), unit);
            assert_eq!(faulted.len(), storage.metadata_retries as usize + 1);
            assert_eq!(
                journal(storage),
                Some(Journal::Open),
                "premise: an open log"
            );
            ops.acknowledged(&mut ended);
            assert_eq!(ended, [(7, Outcome::Error)]);
            Ok(())
        },
    );
    let cut = Cut::new("volume lost false, metadata MetadataFailed");
    assert_eq!((ended.exit(), ended.cut, ended.ran), (1, Some(cut), None));
}

/// A volume that the device's refusal of a submit loses ends a published fill with `Error` and cuts the frame. A fill is published in the first half of a settle. The device then refuses its next submit as a device that is gone, which is the write of the block the case seals, and the volume reads lost with its metadata and its log open. The second half of a settle reads the fill `Error`, and the frame ends behind the run that returned with the loss as its cut, exit 1, no run value and its driver stopped once.
#[test]
fn a_volume_lost_at_a_refused_submit_ends_a_published_fill_and_the_frame() {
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
            let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
            let mut ended = published(&mut ops, 7, fill(0, 1));
            control.refuse_next(SubmitRefusal {
                reason: RefusalReason::DeviceGone,
                code: None,
            });
            storage.with_suffix(|log| log.seal_cut()).unwrap();
            (0..8).for_each(|_| ops.poll());
            assert_eq!(
                journal(storage),
                Some(Journal::Open),
                "premise: an open log"
            );
            ops.acknowledged(&mut ended);
            assert_eq!(ended, [(7, Outcome::Error)]);
            Ok(())
        },
    );
    let cut = Cut::new("volume lost true, metadata Open");
    assert_eq!((ended.exit(), ended.cut, ended.ran), (1, Some(cut), None));
    assert_eq!((rig.attached(), rig.stops), (false, 1));
}

/// An idle device loss takes precedence over the run's `Ok(())`: `tenured` reports a loss cut and discards the run value.
#[test]
fn a_loss_the_driver_latched_while_idle_cuts_the_frame_behind_its_run() {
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
            assert!(!tenure.volume.is_lost(), "premise: a present device");
            rig.control().unwrap().set_gone();
            Ok(())
        },
    );
    let cut = Cut::new("volume lost true, metadata Open");
    assert_eq!((ended.exit(), ended.cut, ended.ran), (1, Some(cut), None));
    assert_eq!((rig.attached(), rig.stops), (false, 1));
}

/// A device that takes no command again, and shows it to a submit alone, cuts the frame at the check's one read. The run sends nothing and returns `Ok` over a whole tenure, with the device set to refuse its next submit as a device that is gone and no loss for a reading of the volume to find: the drain reads done with no step. The check's read of the first checkpoint unit is that next submit: it is refused, the volume reads lost from then on, and the frame ends with the loss as its cut, exit 1, no run value and its driver stopped once. So a loss that a driver latched while idle cuts the frame also where the volume's reading does not reach that latch, as under the cell of the kind's start commit. A check with no read ends such a frame with exit 0.
#[test]
fn a_device_that_refuses_the_frame_s_one_read_cuts_the_frame_behind_its_run() {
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
            assert!(!tenure.volume.is_lost(), "premise: a present device");
            rig.control().unwrap().refuse_next(SubmitRefusal {
                reason: RefusalReason::DeviceGone,
                code: None,
            });
            assert!(!tenure.volume.is_lost(), "premise: no loss to read");
            Ok(())
        },
    );
    let cut = Cut::new("volume lost true, metadata Open");
    assert_eq!((ended.exit(), ended.cut, ended.ran), (1, Some(cut), None));
    assert_eq!((rig.attached(), rig.stops), (false, 1));
}

/// A read of the frame's check that comes back with success and other bytes cuts the frame. The run sends nothing and returns `Ok` over a whole tenure, behind the Publish of the log's opening, which took the units of the stage it named. The device then answers each read it is sent with success and every byte changed, and the check's one command is the read-back of the first checkpoint unit: the frame ends with the unit's other bytes as its cut, exit 1, no run value and its driver stopped once. With the device left as it is the same frame ends with exit 0. A check that held the read to the published stage, which holds no unit behind its Publish, compares nothing and ends the frame of the changed bytes with exit 0 as well.
#[test]
fn a_read_of_the_frame_s_check_that_returns_other_bytes_cuts_the_frame() {
    let plan = &plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    for changed in [false, true] {
        let dir = Dir::new();
        let mut sim = Sim::new(&arena, plan.shape.bytes);
        let device: RefCell<Option<SimControl>> = RefCell::new(None);
        let (returned, reads) = (Cell::new(false), Cell::new(0));
        let mut change = |_| {
            let device = device.borrow();
            let Some(control) = device.as_ref().filter(|_| returned.get()) else {
                return;
            };
            for read in control.ready(Stage::Execute) {
                reads.set(reads.get() + 1);
                if changed {
                    control.fault(read, Fault::CorruptSuccess);
                }
            }
        };
        let mut rig = Latching::<0>::over(&mut sim);
        rig.each = Some(&mut change);
        let admit = &mut || Ok(());
        let ended = tenured(&mut rig, None, dir.path(), plan, admit, |rig, tenure| {
            let named = tenure.record().map(|record| record.checkpoint.is_some());
            assert_eq!(named, Some(true), "behind the Publish");
            *device.borrow_mut() = rig.sim.control().cloned();
            returned.set(true);
            Ok(())
        });
        drop(rig);
        assert_eq!(reads.get(), 1, "the check's one command");
        let cut = changed.then(|| Cut::new("checkpoint-unit 0: read other bytes"));
        assert_eq!((ended.exit(), ended.cut), (i32::from(changed), cut));
        assert_eq!((ended.ran.is_some(), sim.stops), (!changed, 1));
    }
}

/// A tenure opens on a medium whose earlier tenure sealed journal blocks past the cell's prefix, with the session of that earlier tenure. Two runs go over one retained medium, each the zeroing of the plan and one tenure of it, and the rig is set back between them so that the second draws the first's session, as a fresh store does. The first fills new keys until the volume wrote a journal block past the blocks that the cell's own prefix of the shape holds. The second opens, its log opens, and it ends with exit 0: the zeroing took the plan's whole prefix. A zeroing of the cell's prefix alone leaves the first run's blocks past it, and the second tenure's cold open then waits in its bootstrap until the rig's patience ends it.
#[test]
fn a_tenure_opens_on_a_medium_whose_earlier_tenure_sealed_blocks_past_the_cell_s_prefix() {
    const KEYS: u64 = 3_200;
    let shape = Shape {
        keys: KEYS,
        ..shape()
    };
    let plan = Planned::new(&shape, blocks(&shape, KEYS).unwrap() + 1).unwrap();
    let inside = delta_blocks(&shape.layout().unwrap());
    assert!(
        plan.journal() > inside + 8,
        "premise: journal blocks past the cell's prefix: {} of {inside}",
        plan.journal()
    );
    let dir = Dir::new();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let drawn = rig.attempts;
    let run = |rig: &mut Sim<'_>| {
        zero(rig, dir.path(), &plan, &mut || Ok(())).expect("the zeroing");
        let admit = &mut || Ok(());
        tenured(rig, None, dir.path(), &plan, admit, |rig, tenure| {
            let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
            let mut key = 0;
            while ops.logged().expect("the log is open").written <= inside + 1 {
                assert!(key < KEYS, "premise: the blocks seal inside the count");
                assert_eq!(sent(&mut ops, &[fill(2 * key, 1)]), [Outcome::Acked]);
                key += 1;
            }
            Ok(ops.logged().map(|log| log.written))
        })
    };
    let first = run(&mut rig);
    assert_eq!((first.exit(), &first.cut), (0, &None));
    let past = first.ran.flatten().expect("the first run's blocks");
    assert!(
        past > inside + 1,
        "{past} blocks written of {inside} inside"
    );
    rig.attempts = drawn;
    let second = run(&mut rig);
    assert_eq!(second.session, first.session, "the first session again");
    assert_eq!((second.exit(), &second.cut), (0, &None));
}

/// The frame's steps behind a run count as many sealed blocks as the log holds unwritten at once. A run seals a first block and holds its write in the device, then fills a new key and seals its block until the log refuses a fill for its queue, with as many blocks sealed as the queue's bound and none written, releases the held write and returns with no poll more. The frame exits 0 with the run's value, and the log read at the last step ahead of the close reads every block written.
#[test]
fn the_frame_counts_every_block_the_logs_queue_holds() {
    let shape = wide();
    let plan = &Planned::new(&shape, 80).unwrap();
    let queue = plan.bounds.limits.queue_blocks as u64;
    assert!(queue < plan.journal(), "premise: the queue bounds the log");
    let (dir, arena) = (Dir::new(), shape.arena(TestPlatform::heap(4096)));
    let mut sim = Sim::new(&arena, shape.bytes);
    let mut rig = Latching::<0>::over(&mut sim);
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        plan,
        &mut || Ok(()),
        |rig, tenure| {
            let control = rig.sim.control().unwrap().clone();
            let storage = tenure.volume.storage();
            let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
            assert_eq!(sent(&mut ops, &[fresh(0)]), [Outcome::Acked]);
            storage.with_suffix(|log| log.seal_cut()).unwrap();
            let write = (0..64).find_map(|_| {
                idled(&mut ops);
                control.ready(Stage::Execute).first().copied()
            });
            let write = write.expect("the first block's write reaches the device");
            control.hold(write);
            let refused = (1..shape.keys).find(|&nth| {
                let acked = acked(&sent(&mut ops, &[fresh(nth)]));
                storage.with_suffix(|log| log.seal_cut()).unwrap();
                !acked
            });
            control.release(write);
            Ok((refused, ops.logged()))
        },
    );
    let handed = Some((Some(queue), Some(read(queue, queue, 0))));
    assert_eq!((ended.exit(), ended.cut, ended.ran), (0, None, handed));
    assert_eq!(
        rig.seen,
        Some(read(queue, queue, queue)),
        "ahead of the close"
    );
    assert_eq!((sim.attached(), sim.stops), (false, 1));
}

/// With no log opened a published fill waits for the journal cell, as the cell's fills do. A checkpoint unit's read is staged and held in the device, so the journal cell holds a command; a fill is then published, which a get of its key shows by its hit, and stays pending through 64 settles. Once the read is released the fill reads `Acked`, once.
#[test]
fn with_no_log_a_published_fill_waits_for_the_journal_cell() {
    let (dir, plan) = (Dir::new(), plan(RECORDS));
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let holder = Holder::default();
    let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    let storage = tenure.volume.storage();
    let control = rig.control().expect("the tenure's driver").clone();
    let pair = (tenure.volume.tenure().shard(), tenure.volume.session());
    let set = PossiblyNamed::new(pair, plan.layout, None);
    let slot = set.free_slot().expect("a free checkpoint slot");
    tenure.volume.stage_unit_read(&set, (slot, 0)).unwrap();
    let mut out = Vec::with_capacity(16);
    let read = (0..64).find_map(|_| {
        rig.step(&mut tenure.volume, &mut out);
        out.clear();
        control.ready(Stage::Execute).first().copied()
    });
    let read = read.expect("the unit's read reaches the device");
    control.hold(read);
    assert!(!tenure.volume.journal_settled(), "premise: a held command");
    assert_eq!(journal(storage), Some(Journal::Unopened));

    let mut ops = Journaled::new(&mut rig, &mut tenure, SEED).unwrap();
    let mut ended = Vec::new();
    assert_eq!(ops.start(7, fill(0, 1)), None);
    (0..64).for_each(|_| ops.step(&mut ended));
    assert_eq!(ops.start(8, get(0)), None, "the fill is published");
    (0..64).for_each(|_| ops.step(&mut ended));
    assert_eq!(ended, [(8, Outcome::Hit)], "the fill is pending");
    control.release(read);
    (0..64).for_each(|_| ops.step(&mut ended));
    assert_eq!(ended, [(8, Outcome::Hit), (7, Outcome::Acked)]);
    drop(ops);
    shut(&mut rig, tenure.volume).unwrap();
}

/// With no log opened a fill is settled by the cell's rule, also under a capture pass that holds the log required for its own length. A fill is published inside a first pass, which its unrecorded publication releases, and that pass ends; a second pass starts and holds the log required, with the log never opened. The fill's settle under that pass reads `Acked`. A fill started under the hold is refused, and one started behind the pass's end is acknowledged.
#[test]
fn with_no_log_a_fill_published_in_one_pass_is_acknowledged_under_the_next() {
    let (dir, plan) = (Dir::new(), plan(RECORDS));
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let holder = Holder::default();
    let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    let storage = tenure.volume.storage();
    let mut ops = Journaled::new(&mut rig, &mut tenure, SEED).unwrap();
    // Starts a capture pass as the log's opening starts its first, and returns its policy and counter.
    let started = || {
        let mut policy = first_pass(storage, plan.layout).unwrap();
        let pass = storage.try_start_capture(&mut policy, 0, false, false, true);
        (policy, pass.unwrap().expect("a pass is due").counter)
    };
    let allowed = || storage.pool().capture_lock().unwrap().submission_allowed();
    let required = || storage.pool().capture_lock().unwrap().suffix.required();

    let (mut policy, first) = started();
    assert_eq!((allowed(), required()), (Ok(()), false));
    let mut ended = Vec::new();
    let own = IDS.fetch_add(1, Ordering::Relaxed);
    assert_eq!(ops.start(own, fill(0, 1)), None);
    for _ in 0..4096 {
        if allowed().is_err() {
            break;
        }
        ops.poll();
        ops.published(&mut ended);
    }
    assert_eq!(allowed(), Err(CaptureError::Released), "the fill published");
    assert!(ended.is_empty(), "the fill is not yet settled: {ended:?}");
    storage.finish_capture(&mut policy, first).unwrap();

    let (mut policy, second) = started();
    assert_eq!((allowed(), required()), (Ok(()), true));
    ops.acknowledged(&mut ended);
    assert_eq!(ended, [(own, Outcome::Acked)], "under the second pass");
    assert_eq!(journal(storage), Some(Journal::Unopened));
    assert_eq!(sent(&mut ops, &[fill(2, 1)]), [Outcome::Refused]);
    storage.finish_capture(&mut policy, second).unwrap();
    assert_eq!(sent(&mut ops, &[fill(2, 1)]), [Outcome::Acked]);
    drop(ops);
    shut(&mut rig, tenure.volume).unwrap();
}

/// With the log open, a hit hands back the bytes of the pattern of the version that its get asked for, in both classes, and a get whose bytes are another seed's pattern reads `Mismatched`. A get is held to the version it asks for and not to the one the object states: with key 0 filled at version 1 alone, a get that asks for version 2 reads the older version's whole bytes, which follow that version's pattern, and reads `Mismatched`; with key 1 filled at version 1 and then at 2, a get that asks for version 1 reads `Mismatched` as well. Each such get counts with its span's failed gets, and a span that counts one is cut as rows that ended as another mix than its tape's. Operations that took the version to compare with from the read's first chunk would read both as hits, and a span would print a row for a hit that it did not check.
#[test]
fn a_hit_returns_the_exact_bytes_of_the_version_that_its_get_asked_for() {
    let plan = plan(RECORDS);
    let classes = &plan.shape.classes;
    over(&plan, |rig, tenure| {
        let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
        assert!(ops.keeping(true));
        let both = sent(&mut ops, &[fill(0, 1), fill(1, 1)]);
        assert_eq!(both, [Outcome::Acked; 2]);
        assert_eq!(sent(&mut ops, &[fill(1, 2)]), [Outcome::Acked]);
        for (key, version) in [(0, 1), (1, 2)] {
            let asked = get_at(key, version);
            assert_eq!(sent(&mut ops, &[asked]), [Outcome::Hit]);
            let class: Class = classes[(key % 2) as usize];
            let bytes = content(SEED, key, version, class.staged());
            assert!(ops.verified.take() == Some(Verified { version, bytes }));
        }
        let mismatched = tenure_form::mismatched();
        for (key, version) in [(0, 2), (1, 1)] {
            let asked = get_at(key, version);
            let ended = sent(&mut ops, &[asked]);
            assert_eq!(ended, [mismatched], "key {key} asked at {version}");
            let mut counted = Counted::default();
            counted.row(Op::Get, ended[0]);
            assert_eq!((counted.hits, counted.failed), (0, 1));
            let row = Row {
                offset_us: Some(0),
                request: asked,
            };
            let cut = mixed("journal", &[row], 2, (counted, 0)).expect_err("a cut");
            assert!(
                cut.what.starts_with("journal: its rows ended as"),
                "{cut:?}"
            );
        }
        drop(ops);
        let mut other = Journaled::new(rig, tenure, SEED + 1).unwrap();
        assert_eq!(sent(&mut other, &[get(0)]), [mismatched]);
    });
}

/// Fills an object of the second class under a record with a read-ahead of two commands and gets it twice. The first get is unchanged and must read `Hit`. For the second, the rig hands `pass(whole)` chunks on in their places and the chunk behind them on behind its follower, where `whole` counts the chunks the first get was handed. Returns that count, the second get's outcome, and whether the rig made its change: it counted every passed chunk off, handed the kept chunk on, and was given as many chunks as for the first get.
fn swapped_behind(pass: impl FnOnce(usize) -> usize) -> (usize, Outcome, bool) {
    let shape = ahead();
    let plan = Planned::new(&shape, blocks(&shape, RECORDS).unwrap()).unwrap();
    let (dir, arena) = (Dir::new(), shape.arena(TestPlatform::heap(4096)));
    let mut sim = Sim::shaped(&arena, &shape);
    let mut rig = Latching::<0>::over(&mut sim);
    let chunks = Rc::clone(&rig.chunks);
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        &plan,
        &mut || Ok(()),
        |rig, tenure| {
            let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
            assert_eq!(sent(&mut ops, &[fill(1, 1)]), [Outcome::Acked]);
            let before = chunks.get();
            assert_eq!(sent(&mut ops, &[get(1)]), [Outcome::Hit]);
            let whole = chunks.get() - before;
            drop(ops);
            (rig.swaps, rig.pass) = (true, pass(whole));
            let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
            let changed = sent(&mut ops, &[get(1)])[0];
            drop(ops);
            let again = chunks.get() - before - whole;
            let made = !rig.swaps && rig.pass == 0 && again == whole;
            Ok((whole, changed, made))
        },
    );
    assert_eq!((ended.exit(), ended.cut), (0, None));
    ended.ran.expect("the run's value")
}

/// A hit is compared with the pattern in the order of its bytes. Under a record with a read-ahead of two commands, a get of an object of the second class, which arrives in more than three chunks, reads `Hit`. A second get of it, whose first chunk the rig hands on behind its second, reads `Mismatched`: the get was handed as many chunks as the first, and each chunk behind those two is the pattern's at its place, the last among them.
#[test]
fn a_get_whose_first_two_chunks_change_places_reads_mismatched() {
    let (whole, changed, made) = swapped_behind(|_| 0);
    assert!(whole > 3, "premise: the object arrives in {whole} chunks");
    assert_eq!((changed, made), (tenure_form::mismatched(), true));
}

/// A hit is compared with the pattern past its first chunk, and to its last. A get of the same object whose first chunk the rig hands on in its place and whose second chunk the rig hands on behind its third reads `Mismatched`: the first chunk is the pattern's at its place, as is each chunk behind the third. A get whose last two chunks change places, with every chunk ahead of them in its place, reads `Mismatched` as well. Each of the two was handed as many chunks as the get that read `Hit`. A comparison that held the first chunk alone to the pattern would read both `Hit`, and one that held every chunk but the last two would read the second `Hit`.
#[test]
fn a_get_whose_second_and_third_chunks_change_places_reads_mismatched() {
    let (whole, changed, made) = swapped_behind(|_| 1);
    assert!(whole > 3, "premise: the object arrives in {whole} chunks");
    assert_eq!(
        (changed, made),
        (tenure_form::mismatched(), true),
        "behind the first"
    );
    let (again, changed, made) = swapped_behind(|whole| whole - 2);
    assert_eq!(again, whole, "premise: as many chunks in each run");
    assert_eq!(
        (changed, made),
        (tenure_form::mismatched(), true),
        "the last two"
    );
}

/// One tenure over the shape with a read-ahead of two commands: fills key 1 at version 1 under the class `class`, gets it with no change, which must read `Hit`, and gets it again with each event of the rig's steps handed to `turn`. Returns the chunks that the first get was handed and the second get's outcome.
fn turned_get(class: usize, turn: &mut dyn for<'e> FnMut(&mut ReadEvent<'e>)) -> (usize, Outcome) {
    let shape = ahead();
    let plan = Planned::new(&shape, blocks(&shape, RECORDS).unwrap()).unwrap();
    let (dir, arena) = (Dir::new(), shape.arena(TestPlatform::heap(4096)));
    let mut sim = Sim::shaped(&arena, &shape);
    let mut rig = Latching::<0>::over(&mut sim);
    let chunks = Rc::clone(&rig.chunks);
    let of = |op: Op| Request {
        op,
        key: 1,
        version: 1,
        class,
    };
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        &plan,
        &mut || Ok(()),
        |rig, tenure| {
            let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
            assert_eq!(sent(&mut ops, &[of(Op::Fill)]), [Outcome::Acked]);
            let before = chunks.get();
            assert_eq!(sent(&mut ops, &[of(Op::Get)]), [Outcome::Hit]);
            let whole = chunks.get() - before;
            drop(ops);
            rig.turn = Some(turn);
            let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
            let changed = sent(&mut ops, &[of(Op::Get)])[0];
            drop(ops);
            rig.turn = None;
            Ok((whole, changed))
        },
    );
    assert_eq!((ended.exit(), ended.cut), (0, None));
    ended.ran.expect("the run's value")
}

/// A hit's chunks are held to contiguous ranges and to one response, as the ordinary arm of the cell's operations holds them. A get of an object of the second class, which arrives in more than three chunks, reads `Hit` where the rig changes nothing. Each of the next gets is handed the same bytes in the same order, with a read's end that states the object as it is, and reads `Mismatched`: one whose first, second or last chunk states a range one byte on, one whose second chunk states a range that ends a byte short, and one whose second chunk states another response's information, that of an object of the first class under the same key and version in a tenure of its own, which differs in its split. The range's bound refuses that chunk as well, since it ends past the lent response's length, so the case lends a response the other way round too: the chunk of an object of the first class states the information of the second class's object, whose length it ends inside, and that get reads `Mismatched` by the response alone, the first chunk's against the read's end. Operations that held a chunk to the key and the version alone, and the split to the read's end, would read each of them `Hit`, and a span would print a row for a hit whose parts were not shown to be one object's.
#[test]
fn a_get_whose_chunk_states_another_range_or_another_response_reads_mismatched() {
    let (whole, unchanged) = turned_get(1, &mut |_| ());
    assert!(whole > 3, "premise: the object arrives in {whole} chunks");
    assert_eq!(unchanged, Outcome::Hit, "no change");
    let mismatched = tenure_form::mismatched();

    for (nth, on, short) in [(0, 1, 0), (1, 1, 0), (whole - 1, 1, 0), (1, 0, 1)] {
        let mut seen = 0;
        let mut moved = |event: &mut ReadEvent<'_>| {
            if let ReadEvent::Chunk { range, .. } = event {
                if seen == nth {
                    *range = range.start + on..range.end + on - short;
                }
                seen += 1;
            }
        };
        let ranged = turned_get(1, &mut moved);
        assert_eq!(
            ranged,
            (whole, mismatched),
            "chunk {nth}: {on} on, {short} short"
        );
    }

    let mut other = None;
    let mut kept = |event: &mut ReadEvent<'_>| {
        if let ReadEvent::Chunk { info, .. } = event {
            other.get_or_insert(*info);
        }
    };
    assert_eq!(turned_get(0, &mut kept).1, Outcome::Hit, "the first class");
    let other = other.expect("a chunk of the first class's object");
    let mut seen = 0;
    let mut relabeled = |event: &mut ReadEvent<'_>| {
        if let ReadEvent::Chunk { info, .. } = event {
            if seen == 1 {
                let (own, lent) = (info.identity(), other.identity());
                assert_eq!((own.key, own.version), (lent.key, lent.version), "premise");
                assert_ne!(info.body_len(), other.body_len(), "premise: another split");
                *info = other;
            }
            seen += 1;
        }
    };
    assert_eq!(
        turned_get(1, &mut relabeled),
        (whole, mismatched),
        "the split"
    );

    // The other way round the range's bound admits the lent response: a chunk of the first class's object ends inside the length that the second class's response states, so the response alone shows that the chunk is no part of it.
    let mut larger = None;
    let mut kept = |event: &mut ReadEvent<'_>| {
        if let ReadEvent::Chunk { info, .. } = event {
            larger.get_or_insert(*info);
        }
    };
    assert_eq!(turned_get(1, &mut kept).1, Outcome::Hit, "the second class");
    let larger = larger.expect("a chunk of the second class's object");
    let mut ended = 0;
    let mut lent = |event: &mut ReadEvent<'_>| {
        if let ReadEvent::Chunk { info, range, .. } = event {
            assert!(range.end <= larger.payload_len(), "premise: inside it");
            assert_ne!(info.body_len(), larger.body_len(), "premise: another split");
            *info = larger;
            ended += 1;
        }
    };
    let (chunks, relabelled) = turned_get(0, &mut lent);
    assert_eq!(relabelled, mismatched, "a lent response");
    assert_eq!(ended, chunks, "premise: each chunk was relabelled");
}

/// The retention of a hit's bytes is set between gets alone. A get of an object of the second class starts with the retention off. Its read has handed a chunk on, with more to come, when the case asks for the retention: the change is refused, and the get reads `Hit` and leaves nothing for `verified`, where a change taken there would hand back the object's tail as the verified bytes of a hit. Asked ahead of a second get of that object, the retention is taken, and that get hands back the version and every byte of the pattern.
#[test]
fn the_kept_hits_are_set_between_gets_alone() {
    let plan = plan(RECORDS);
    let classes = &plan.shape.classes;
    let (dir, arena) = (Dir::new(), plan.shape.arena(TestPlatform::heap(4096)));
    let mut sim = Sim::new(&arena, plan.shape.bytes);
    let mut rig = Latching::<0>::over(&mut sim);
    let chunks = Rc::clone(&rig.chunks);
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        &plan,
        &mut || Ok(()),
        |rig, tenure| {
            let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
            assert_eq!(sent(&mut ops, &[fill(1, 1)]), [Outcome::Acked]);
            let (id, before) = (IDS.fetch_add(1, Ordering::Relaxed), chunks.get());
            let mut ended = Vec::new();
            assert_eq!(ops.start(id, get(1)), None);
            for _ in 0..4096 {
                if chunks.get() > before {
                    break;
                }
                ops.step(&mut ended);
            }
            let handed = chunks.get() - before;
            assert!(handed > 0 && ended.is_empty(), "premise: {ended:?}");
            let taken = ops.keeping(true);
            for _ in 0..4096 {
                if !ended.is_empty() {
                    break;
                }
                ops.step(&mut ended);
            }
            let later = chunks.get() - before - handed;
            assert!(
                later > 0,
                "premise: a chunk behind the change the case asked"
            );
            assert_eq!(ended, [(id, Outcome::Hit)]);
            let kept = ops.verified.take().map(|verified| verified.bytes.len());
            assert_eq!((taken, kept), (false, None), "a change while the get reads");
            assert!(ops.keeping(true), "between gets");
            assert_eq!(sent(&mut ops, &[get(1)]), [Outcome::Hit]);
            let bytes = content(SEED, 1, 1, classes[1].staged());
            assert!(ops.verified.take() == Some(Verified { version: 1, bytes }));
            drop(ops);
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

/// A class above one extent takes its sequence arena from the plan's payload: in a tenure whose plan asks one journal block its fill is acknowledged on a volume where the cell's layout leaves under one extent of payload and the cell counts no arena.
#[test]
fn a_class_above_one_extent_is_filled_where_the_cells_layout_counts_no_arena() {
    let mut shape = shape();
    (shape.bytes, shape.classes[1].body) = (100 * IO_UNIT as u64, EXTENT_PAYLOAD as usize);
    assert_eq!(shape.roots(), Ok(0));
    over(&Planned::new(&shape, 1).unwrap(), |rig, tenure| {
        let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
        assert_eq!(sent(&mut ops, &[fill(1, 1)]), [Outcome::Acked]);
    });
}

/// In a tenure planned for 120 fill records, over a pool that holds as many new keys and with a writer that keeps up, each of 120 fills of new keys is acknowledged, and the volume's own writer writes each block the log seals to the block's unit of the layout's journal region, whose block count is the layout's and at or above the count the plan asked. Each of those units passes the product's own reading of a block: it holds the block of this tenure's session at its place in the suffix, under the header check, the chunk checksum and the block encoding the volume was attached with, and its parts decode to the fills' records in the order of the fills, each an INSERT of its fill's key at version 1, with no record left out between the first block and the last sealed one. The log's open block is not written: behind the shut the log's reading is as it stood and the open block's unit still reads unwritten.
#[test]
fn the_volumes_writer_writes_each_block_the_log_seals() {
    const FILLS: u64 = 120;
    let dir = Dir::new();
    let shape = wide();
    let plan = Planned::new(&shape, blocks(&shape, FILLS).unwrap()).unwrap();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape.bytes);
    let media = Rc::clone(&rig.media);
    let holder = Holder::default();
    let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    let storage = tenure.volume.storage();
    tenure.log(&mut rig, &mut || Ok(())).unwrap();
    let start = tenure.record().expect("the store's record").cut;
    let (crc, write) = seal(storage).expect("the attached volume's block encoding");
    let (shard, session) = (tenure.volume.tenure().shard(), tenure.volume.session());
    let (units, journal) = (plan.layout.units, plan.journal());
    let unit = |lsn: u64| {
        let at = (units - journal + (start + lsn) % journal) as usize * IO_UNIT;
        media.borrow()[at..at + IO_UNIT].to_vec()
    };

    let mut ops = Journaled::new(&mut rig, &mut tenure, SEED).unwrap();
    for nth in 0..FILLS {
        let acked = sent(&mut ops, &[fresh(nth)]);
        assert_eq!(acked, [Outcome::Acked], "fill {nth}");
    }
    let sealed = ops.logged().expect("the log is open").sealed;
    assert!((2..journal).contains(&sealed), "{sealed} of {journal}");
    let settled = read(FILLS, sealed, sealed);
    assert_eq!(until(&mut ops, |log| log.written == sealed), settled);
    drop(ops);
    let (mut records, mut whole) = (0, Assembler::default());
    for lsn in 0..sealed {
        let mut bytes = unit(lsn);
        assert!(bytes.iter().any(|&byte| byte != 0), "block {lsn}");
        let block = Block {
            shard,
            session,
            lsn: start + lsn,
        };
        let parts = block_open(crc, write, block, session, &mut bytes, Vec::new());
        let parts = parts.unwrap_or_else(|hole| panic!("block {lsn}: {hole:?}"));
        assert_eq!(whole.admit(&parts), Ok(()), "block {lsn}");
        for (head, body) in parts {
            let Some(body) = whole.feed((head, body)).unwrap() else {
                continue;
            };
            let Some(Record::Insert(entry)) = Record::decode(head.kind, &body) else {
                panic!("record {records} of block {lsn} is no INSERT");
            };
            assert_eq!(
                (head.seq, entry.key, entry.version),
                (records, key_bytes(2 * records), 1)
            );
            records += 1;
        }
    }
    assert!((1..=FILLS).contains(&records), "{records} records");
    assert!(unit(sealed).iter().all(|&byte| byte == 0), "the open block");
    shut(&mut rig, tenure.volume).unwrap();
    assert_eq!(logged(storage), Some(settled));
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
        let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
        assert!(ops.keeping(true));
        let refused = (0..shape.keys).find(|&nth| !acked(&sent(&mut ops, &[fresh(nth)])));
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

/// On the tenure's clock the log's open block seals when it is full or at a capture pass's start, and at no age. A replacement's record holds the slot it replaced until the record's block is written, so replacements past the pool's spare slots are refused while their records wait in the open block, through 256 polls of the volume, are refused still once the block is sealed, as a pass's start seals it, while the device holds the block's write, through 256 polls more, and are acknowledged again once the device is let end that write and the volume counted it.
#[test]
fn a_replaced_slot_waits_for_the_write_of_its_records_block() {
    let plan = plan(RECORDS);
    over(&plan, |rig, tenure| {
        let control = rig.control().expect("the tenure's driver").clone();
        let storage = tenure.volume.storage();
        let mut ops = Journaled::new(rig, tenure, SEED).unwrap();
        for nth in 0..12 {
            assert_eq!(sent(&mut ops, &[fresh(nth)]), [Outcome::Acked]);
        }
        let replacements = (2..).flat_map(|version| (0..12).map(move |nth| fill(2 * nth, version)));
        let mut replacements = replacements.take(64);
        let held = replacements.find(|&request| !acked(&sent(&mut ops, &[request])));
        let held = held.expect("the replaced slots run the pool out");
        let waiting = ops.logged().expect("the log is open");
        assert_eq!((waiting.sealed, waiting.written), (0, 0), "{waiting:?}");
        for _ in 0..256 {
            idled(&mut ops);
        }
        assert_eq!(sent(&mut ops, &[held]), [Outcome::Refused]);
        assert_eq!(ops.logged(), Some(waiting));

        storage.with_suffix(|log| log.seal_cut()).unwrap();
        let write = (0..64).find_map(|_| {
            idled(&mut ops);
            control.ready(Stage::Execute).first().copied()
        });
        let write = write.expect("the block's write reaches the device");
        control.hold(write);
        for _ in 0..256 {
            idled(&mut ops);
        }
        let unwritten = read(waiting.records, 1, 0);
        assert_eq!(ops.logged(), Some(unwritten), "the write the device holds");
        let refused = sent(&mut ops, &[held]);
        assert_eq!(refused, [Outcome::Refused], "sealed and not yet written");
        assert_eq!(ops.logged(), Some(unwritten));

        control.release(write);
        let written = until(&mut ops, |log| log.written == 1);
        assert_eq!((written.sealed, written.written), (1, 1));
        assert_eq!(until(&mut ops, |_| false), written);
        assert_eq!(sent(&mut ops, &[held]), [Outcome::Acked]);
    });
}
