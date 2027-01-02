//! The `following` tests measure simulated read latency in virtual time.
//!
//! [`Scene`] uses [`Memory`] to delay each accepted read according to its length and the previous accepted read's length. Every poll uses the scene's clock.

use super::super::checkpoint::PossiblyNamed;
use super::super::device::identify_fixture::{INSTANCE_MODEL, edited};
use super::super::device::sim::{
    Captured, Fault, Mode, Origin, QuiesceMode, SCRIPT, SimConfig, SimControl, SimDisk, StatusForm,
    Unwind, media, sim_attached,
};
use super::super::device::{
    Admission, AttachFacts, BufferArena, DeviceAcceptance, DeviceStatus, IO_UNIT, Operation,
    PoolKind, QuiesceProgress, Quiesced, ReadShare, Refusal, RefusalReason, SubmitRefusal,
};
use super::super::owner::Storage;
use super::super::record::RecordConfig;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{arena_sized, close_and_release, device_byte, facts_for};
use super::placement_tests::default_prefix_layout;
use super::volume_tests::{
    CAPACITY, CHUNK, DEPTH, Record, SESSION, TICK, TestVolume, UnwindingClock, attach_over, place,
    record, record_at, sized_units, storage_edited, write_set,
};
use super::{ReadEvent, ReadOp, ReadRefusal, ReadStatus};
use crate::bind::DeviceKind;

const SMALL: u32 = 8_192;
const MEDIUM: u32 = 16_384;
const LARGE: u32 = 241_664;
const FOLLOWING: u32 = 262_144;

const PACE: u64 = 30_000;

const BUFFERS: u32 = 12;

/// A sample of the platform's monotonic clock, in nanoseconds.
const SAMPLE: u64 = 7_000_000_000;

#[derive(Clone, Copy)]
struct Memory {
    short_after_short: u64,
    short_after_long: u64,
    long_after_short: u64,
    long_after_long: u64,
}

const MEMORY: Memory = Memory {
    short_after_short: 3_600,
    short_after_long: 550,
    long_after_short: 23_000,
    long_after_long: 7_000,
};

const FLAT: Memory = Memory {
    short_after_short: 1_000,
    short_after_long: 1_000,
    long_after_short: 1_000,
    long_after_long: 1_000,
};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    Ebs,
    EbsKept,
    Nvme,
    DirectHdd,
    NetworkHdd,
}

const EBS_PCI: (u16, u16) = (0x1d0f, 0x8061);

fn facts(row: Row, max_transfer: u32) -> AttachFacts {
    let (kind, pci, instance) = match row {
        Row::Ebs | Row::EbsKept => (DeviceKind::Ebs, EBS_PCI, false),
        Row::Nvme => (DeviceKind::Nvme, (0x1d0f, 0xcd01), true),
        Row::DirectHdd => (DeviceKind::Hdd, (0x1d0f, 0xcd02), true),
        Row::NetworkHdd => (DeviceKind::Hdd, EBS_PCI, false),
    };
    let mut stated = facts_for(CAPACITY, max_transfer);
    if instance {
        stated = edited(stated, |controller, _| {
            controller[24..64].fill(b' ');
            controller[24..24 + INSTANCE_MODEL.len()].copy_from_slice(INSTANCE_MODEL.as_bytes());
        });
    }
    let mut formed =
        DeviceAcceptance::form_over(kind, String::new(), String::new(), pci, stated, true).0;
    if row == Row::EbsKept {
        formed.read_share = ReadShare::Kept;
    }
    formed
}

fn device(row: Row, max_transfer: u32) -> (SimDisk, SimControl) {
    let config = SimConfig {
        seed: 7,
        capacity: CAPACITY,
        queue_depth: u32::from(DEPTH),
        max_transfer,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    sim_attached(config, media(CAPACITY), facts(row, max_transfer))
}

fn storage(read_ops: u32, read_commands: u32) -> Storage<TestPlatform> {
    storage_joining(read_ops, read_commands, 0)
}

fn storage_joining(read_ops: u32, read_commands: u32, write_join: u32) -> Storage<TestPlatform> {
    let chunked = RecordConfig { chunk_len: CHUNK };
    let body_cap = LARGE as usize;
    let bytes = sized_units(chunked, body_cap) * IO_UNIT;
    storage_edited(
        bytes,
        (read_ops, read_commands, 0),
        chunked,
        body_cap,
        |volume| {
            volume.write_join = write_join;
        },
    )
    .expect("a valid storage")
}

/// The body length whose record a read fetches with one command of `command` bytes.
fn body_for(command: u32) -> u32 {
    let chunked = RecordConfig { chunk_len: CHUNK }.validate().expect("valid");
    (0..command)
        .find(|body| {
            chunked.layout(0, *body).record_len().div_ceil(512) * 512 == u64::from(command)
        })
        .expect("a body of that record length")
}

struct Finished {
    op: ReadOp,
    at: u64,
    status: ReadStatus,
    bytes: Vec<u8>,
}

struct Scene<'s, 'a> {
    storage: &'s Storage<TestPlatform>,
    volume: TestVolume<'s, 'a>,
    control: SimControl,
    memory: Memory,
    now: u64,
    /// When `still` is set, the scene continues to tick the device but passes 0 to `poll_storage`.
    still: bool,
    after_long: bool,
    delayed: u64,
    grants: bool,
    events: Vec<ReadEvent<'a>>,
    chunks: Vec<(ReadOp, Vec<u8>)>,
    finished: Vec<Finished>,
}

impl<'s, 'a> Scene<'s, 'a> {
    fn new(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        row: Row,
        memory: Memory,
        max_transfer: u32,
    ) -> Self {
        let authority =
            crate::storage::ServingAuthority::fixture().laid_out(default_prefix_layout());
        let (volume, control) =
            attach_over(storage, arena, TICK, authority, device(row, max_transfer));
        Self {
            storage,
            volume,
            control,
            memory,
            now: 0,
            still: false,
            after_long: false,
            delayed: 0,
            grants: true,
            events: Vec::with_capacity(16),
            chunks: Vec::new(),
            finished: Vec::new(),
        }
    }

    fn delay_accepted(&mut self) {
        for held in self.control.held() {
            if held.ordinal < self.delayed || held.moved {
                continue;
            }
            self.delayed = held.ordinal + 1;
            if held.operation != Operation::Read {
                continue;
            }
            let long = held.len >= 196_608;
            let ticks = match (self.after_long, long) {
                (false, false) => self.memory.short_after_short,
                (true, false) => self.memory.short_after_long,
                (false, true) => self.memory.long_after_short,
                (true, true) => self.memory.long_after_long,
            };
            self.after_long = long;
            self.control.delay(held.token, self.now + ticks);
        }
    }

    fn poll(&mut self) -> super::TickReport {
        self.control.advance_to(self.now);
        self.control.tick(64);
        let clock = if self.still { 0 } else { self.now };
        let report = self.volume.poll_storage(clock, &mut self.events);
        self.collect();
        self.delay_accepted();
        report
    }

    fn collect(&mut self) {
        for event in std::mem::take(&mut self.events) {
            match event {
                ReadEvent::Chunk { op, chunk, .. } => {
                    match self.chunks.iter_mut().find(|(of, _)| *of == op) {
                        Some((_, bytes)) => bytes.extend_from_slice(chunk.bytes()),
                        None => self.chunks.push((op, chunk.bytes().to_vec())),
                    }
                    drop(chunk);
                    if self.grants {
                        let _ = self.volume.grant_read(op);
                    }
                }
                ReadEvent::Done { op, status, .. } => {
                    let at = self.chunks.iter().position(|(of, _)| *of == op);
                    let bytes = at.map_or(Vec::new(), |at| self.chunks.swap_remove(at).1);
                    self.finished.push(Finished {
                        op,
                        at: self.now,
                        status,
                        bytes,
                    });
                }
            }
        }
        self.events = Vec::with_capacity(16);
    }

    fn get(&mut self, record: &Record) -> ReadOp {
        let op = self
            .volume
            .read_raw(&record.read, u64::MAX)
            .expect("an admitted read");
        self.delay_accepted();
        op
    }

    fn run_to(&mut self, until: u64) {
        while let Some(due) = self.control.next_due().filter(|due| *due < until) {
            self.now = due;
            self.poll();
        }
        self.now = until;
        self.poll();
    }

    fn settle(&mut self) {
        for _ in 0..100_000 {
            match self.control.next_due() {
                Some(due) => self.run_to(due.max(self.now)),
                None if self.control.outstanding() > 0 => {
                    self.poll();
                }
                None => return,
            }
        }
        panic!(
            "the scene never settled: {} following reads sent\n{}",
            self.sent(),
            self.control.describe()
        );
    }

    fn sent(&self) -> u64 {
        self.volume.report().following_sent
    }

    fn end_of(&self, op: ReadOp) -> &Finished {
        (self.finished.iter())
            .find(|finished| finished.op == op)
            .expect("the read's Done")
    }

    fn place(&self, start_unit: u64, command: u32, seed: u64) -> Record {
        let placed = record(start_unit, 0, body_for(command), SESSION, seed);
        place(self.storage, &self.control, &placed);
        placed
    }

    fn device_start(&self, record: &Record) -> u64 {
        device_byte(self.storage, record.read.locator) as u64
    }

    fn read_commands(&self) -> Vec<(u64, u32)> {
        let capture = self.control.capture();
        assert!(!capture.overflow, "premise: the capture holds every event");
        (capture.events.iter())
            .filter_map(|event| match event {
                Captured::Submitted {
                    operation: Operation::Read,
                    device,
                    ..
                } => Some((device.start(), device.byte_len())),
                _ => None,
            })
            .collect()
    }
}

struct Stream {
    small: Record,
    medium: Record,
    large: Record,
}

impl Stream {
    fn placed(scene: &Scene<'_, '_>) -> Self {
        Self {
            small: scene.place(0, SMALL, 1),
            medium: scene.place(2, MEDIUM, 2),
            large: scene.place(6, LARGE, 3),
        }
    }

    fn of(&self, index: usize) -> (&Record, u32) {
        [
            (&self.small, SMALL),
            (&self.medium, MEDIUM),
            (&self.small, SMALL),
            (&self.large, LARGE),
        ][index % 4]
    }

    fn paced(&self, scene: &mut Scene<'_, '_>, gets: usize) -> Vec<ReadOp> {
        let ops = (0..gets)
            .map(|index| {
                scene.run_to(index as u64 * PACE);
                scene.get(self.of(index).0)
            })
            .collect();
        scene.settle();
        ops
    }
}

const GETS: usize = 1_000;

/// Each short GET triggers one long following read at the GET's start, so every GET after the first starts behind a long read.
#[test]
fn behind_each_lone_short_read_one_following_read_goes_and_the_next_read_is_fast() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, MEMORY, FOLLOWING);
    let stream = Stream::placed(&scene);
    let ops = stream.paced(&mut scene, GETS);
    let mut commands = Vec::new();
    for (index, op) in ops.iter().enumerate() {
        let (record, len) = stream.of(index);
        let took = match (index, len) {
            (0, _) => MEMORY.short_after_short,
            (_, LARGE) => MEMORY.long_after_long,
            _ => MEMORY.short_after_long,
        };
        let end = scene.end_of(*op);
        assert_eq!(
            (end.at - index as u64 * PACE, end.status),
            (took, ReadStatus::Complete),
            "GET {index}"
        );
        assert_eq!(end.bytes, record.payload, "GET {index}");
        let start = scene.device_start(record);
        commands.push((start, len));
        if len != LARGE {
            commands.push((start, FOLLOWING));
        }
    }
    assert_eq!(commands.len(), 1_750);
    assert_eq!(scene.read_commands(), commands);
    let report = scene.volume.report();
    assert_eq!((report.following_sent, report.following_failed), (750, 0));
    assert_eq!(
        (report.reads_submitted, report.reads_done, report.complete),
        (1_000, 1_000, 1_000)
    );
}

/// The `ebs`, `nvme` and direct `hdd` rows submit one command per GET, in GET order, even on a disk whose latencies favor a following read.
#[test]
fn the_ebs_nvme_and_direct_hdd_rows_send_the_stream_s_own_commands_alone() {
    for row in [Row::Ebs, Row::Nvme, Row::DirectHdd] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let mut scene = Scene::new(&storage, &arena, row, MEMORY, FOLLOWING);
        assert!(scene.volume.following.is_none(), "{row:?}");
        let stream = Stream::placed(&scene);
        let ops = stream.paced(&mut scene, GETS);
        let mut commands = Vec::new();
        for (index, op) in ops.iter().enumerate() {
            let (record, len) = stream.of(index);
            let took = match (index, index % 4) {
                (0, _) | (_, 1 | 2) => MEMORY.short_after_short,
                (_, 0) => MEMORY.short_after_long,
                _ => MEMORY.long_after_short,
            };
            let end = scene.end_of(*op);
            assert_eq!(
                (end.at - index as u64 * PACE, end.status),
                (took, ReadStatus::Complete),
                "{row:?}: GET {index}"
            );
            assert_eq!(end.bytes, record.payload, "{row:?}: GET {index}");
            commands.push((scene.device_start(record), len));
        }
        assert_eq!(scene.read_commands(), commands, "{row:?}");
        let report = scene.volume.report();
        assert_eq!(
            (report.following_sent, report.reads_submitted),
            (0, 1_000),
            "{row:?}"
        );
    }
}

/// `DeviceKind::Ebs` and `DeviceKind::Hdd` facts can share `ReadShare::Kept` and the EBS model, so `hdd_on_ebs` must distinguish them by `kind`.
#[test]
fn ebs_facts_with_a_kept_read_share_send_the_short_get_alone() {
    for (row, following) in [(Row::EbsKept, None), (Row::NetworkHdd, Some(FOLLOWING))] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let mut scene = Scene::new(&storage, &arena, row, FLAT, FOLLOWING);
        let small = scene.place(0, SMALL, 1);
        scene.get(&small);
        scene.settle();
        let start = scene.device_start(&small);
        let commands: Vec<_> = [Some(SMALL), following]
            .into_iter()
            .flatten()
            .map(|len| (start, len))
            .collect();
        assert_eq!(scene.read_commands(), commands, "{row:?}");
        assert_eq!(
            scene.volume.following.is_some(),
            following.is_some(),
            "{row:?}"
        );
    }
}

/// The driver cuts a read above 32,768 bytes.
#[test]
fn a_following_read_goes_as_one_command_and_a_large_get_behind_it_in_parts_whether_it_was_taken_or_refused()
 {
    const WORD: u32 = 32_768;
    for refused in [false, true] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
        scene.control.set_part(2 * WORD);
        scene.control.set_fine((WORD, WORD));
        let stream = Stream::placed(&scene);
        scene.get(&stream.small);
        if refused {
            let (reason, code) = (RefusalReason::QueueFull, None);
            scene.control.refuse_next(SubmitRefusal { reason, code });
        }
        scene.settle();
        assert_eq!(scene.sent(), u64::from(!refused), "refused: {refused}");
        scene.get(&stream.large);
        scene.settle();
        let lens: Vec<u32> = scene.read_commands().iter().map(|read| read.1).collect();
        let (ahead, get) = lens.split_at(1 + usize::from(!refused));
        assert_eq!(ahead, &[SMALL, FOLLOWING][..ahead.len()], "{lens:?}");
        assert_eq!(get.len(), 8, "refused: {refused}: {lens:?}");
        assert_eq!(get.iter().sum::<u32>(), LARGE, "{lens:?}");
    }
}

fn following_reads_beside_a_client_read(control: &SimControl) -> usize {
    let capture = control.capture();
    assert!(!capture.overflow, "premise: the capture holds every event");
    let (mut out, mut beside) = (Vec::new(), 0);
    for event in &capture.events {
        match event {
            Captured::Submitted { device, .. } if device.byte_len() == FOLLOWING => {
                beside += usize::from(!out.is_empty());
            }
            Captured::Submitted { token, .. } => out.push(*token),
            Captured::Delivered { token, .. } => out.retain(|held| held != token),
        }
    }
    beside
}

/// A client read remains in flight or waiting when each short read ends, so the volume submits its single following read after the loop's last read.
#[test]
fn a_closed_loop_gets_no_following_read_while_a_read_waits_or_is_in_flight() {
    for (depth, waited) in [(2usize, 0), (8, 196)] {
        let storage = storage(8, 4);
        let arena = arena_sized(20, FOLLOWING, 4);
        let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
        let small = scene.place(0, SMALL, 1);
        let mut issued = 0;
        for slot in 0..depth {
            scene.run_to(slot as u64 * 100);
            scene.get(&small);
            issued += 1;
        }
        let mut answered = 0;
        for step in 0.. {
            assert!(
                step < 10_000,
                "depth {depth}: the loop never drained: {} following reads sent",
                scene.sent()
            );
            while answered < scene.finished.len() {
                answered += 1;
                if issued < 200 {
                    scene.get(&small);
                    issued += 1;
                }
            }
            let Some(due) = scene.control.next_due() else {
                break;
            };
            scene.run_to(due);
        }
        let complete = (scene.finished.iter())
            .filter(|end| end.status == ReadStatus::Complete && end.bytes == small.payload)
            .count();
        assert_eq!(complete, 200, "depth {depth}");
        let report = scene.volume.report();
        assert_eq!(report.reads_waited, waited, "depth {depth}");
        assert_eq!(
            following_reads_beside_a_client_read(&scene.control),
            0,
            "depth {depth}"
        );
        assert_eq!(report.following_sent, 1, "depth {depth}");
    }
}

fn join<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    scene: &mut Scene<'s, 'a>,
) -> super::super::ExtentReservation<'s, TestPlatform> {
    let (reservation, set) = write_set(storage, &mut scene.volume, 1);
    let buffer = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("a free buffer");
    let joined = scene
        .volume
        .write_at(set, buffer, 0)
        .map_err(|(_, refusal)| refusal);
    assert_eq!(joined, Ok(()));
    reservation
}

/// When a joined write and a staged metadata read fall due in the tick a short read ends, the volume submits both in that tick and skips that short read's following read entirely. A write held back by the turn's allowance also blocks the following read while the device is idle.
#[test]
fn a_write_and_a_metadata_command_due_at_a_short_read_s_end_go_with_no_following_read() {
    let storage = storage_joining(4, 4, 16_384);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
    let small = scene.place(0, SMALL, 1);
    let shard = crate::net::ownership::Shard::new(7).unwrap();
    let possible = PossiblyNamed::new((shard, 2), default_prefix_layout(), None);

    scene.get(&small);
    let first = join(&storage, &arena, &mut scene);
    scene
        .volume
        .stage_unit_read(&possible, (0, 0))
        .expect("staged");
    assert_eq!(
        (scene.volume.open_runs.len(), scene.volume.metadata.staged),
        (1, 1),
        "premise: a joined write and a metadata command wait for the tick"
    );
    scene.run_to(1_000);
    assert_eq!(
        scene.finished.len(),
        1,
        "premise: the tick ended the short read"
    );
    assert_eq!(
        (
            scene.control.accepted(Operation::Write),
            scene.read_commands().len(),
            scene.sent()
        ),
        (1, 2, 0),
        "the tick submitted the write and the metadata read beside the GET's command"
    );
    scene.settle();
    assert_eq!(scene.sent(), 0, "a refused send is dropped");

    scene.run_to(10_000);
    scene.get(&small);
    scene.settle();
    assert_eq!(
        scene.sent(),
        1,
        "premise: a lone short read of this volume is followed"
    );

    scene.run_to(20_000);
    scene.get(&small);
    let second = join(&storage, &arena, &mut scene);
    scene.volume.begin_write_turn(0, 0);
    scene.run_to(21_000);
    assert_eq!(
        (
            scene.finished.len(),
            scene.volume.open_runs.len(),
            scene.control.outstanding()
        ),
        (3, 1, 0),
        "premise: the short read ended on an idle device while the turn's allowance held the write"
    );
    assert_eq!(
        scene.sent(),
        1,
        "a write that waits for its submit holds the send back"
    );
    scene.volume.begin_write_turn(8, 0);
    scene.run_to(22_000);
    scene.settle();
    assert_eq!(
        (scene.control.accepted(Operation::Write), scene.sent()),
        (2, 1)
    );
    drop((first, second));
}

fn offer<'a>(
    arena: &'a BufferArena<TestPlatform>,
    scene: &mut Scene<'_, 'a>,
    set: super::write::WriteSet,
) -> Result<(), Refusal> {
    let buffer = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("a free buffer");
    scene
        .volume
        .write_at(set, buffer, 0)
        .map_err(|(_, refusal)| refusal)
}

#[test]
fn a_segment_longer_than_the_join_that_waits_behind_a_run_holds_the_following_read_back() {
    let storage = storage_joining(4, 4, SMALL);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
    let small = scene.place(0, SMALL, 1);

    scene.get(&small);
    scene.settle();
    assert_eq!(
        scene.sent(),
        1,
        "premise: a lone short read of this volume is followed"
    );

    scene.run_to(10_000);
    scene.get(&small);
    scene.volume.begin_write_turn(0, 0);
    let short = join(&storage, &arena, &mut scene);
    let (long, set) = write_set(&storage, &mut scene.volume, 3);
    assert!(
        matches!(
            offer(&arena, &mut scene, set),
            Err(Refusal::TableFull { .. })
        ),
        "premise: the three-unit segment is refused behind the run that waits"
    );
    scene.run_to(11_000);
    assert_eq!(
        (scene.finished.len(), scene.volume.open_runs.len()),
        (2, 1),
        "premise: the short read ended while the turn's allowance held the run and the segment behind it"
    );
    assert_eq!(
        (scene.sent(), scene.control.outstanding()),
        (1, 0),
        "a segment longer than the join that waits behind a run holds the send back on an idle device"
    );

    scene.volume.begin_write_turn(8, 0);
    assert_eq!(
        offer(&arena, &mut scene, set),
        Ok(()),
        "the segment goes out behind the run its flush submits"
    );
    scene.settle();
    assert_eq!(
        (scene.control.accepted(Operation::Write), scene.sent()),
        (2, 1),
        "the run and the segment are two commands, and the send the gate refused is dropped"
    );
    drop((short, long));
}

#[test]
fn a_refused_segment_goes_out_behind_no_following_read_at_a_join_of_one_buffer_and_behind_one_as_its_own_command()
 {
    for join in [MEDIUM, 0] {
        let storage = storage_joining(4, 4, join);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
        let small = scene.place(0, SMALL, 1);
        let (reservation, set) = write_set(&storage, &mut scene.volume, 1);
        scene.control.clear_capture();

        scene.get(&small);
        if join > 0 {
            assert_eq!(offer(&arena, &mut scene, set), Ok(()));
            assert_eq!(
                scene.volume.open_runs.len(),
                1,
                "premise: the segment joins a run that waits for the tick's flush"
            );
            scene.control.refuse_next(super::volume_tests::queue_full());
        } else {
            scene.control.refuse_next(super::volume_tests::queue_full());
            let refused = offer(&arena, &mut scene, set);
            assert!(
                matches!(
                    refused,
                    Err(Refusal::Device(SubmitRefusal {
                        reason: RefusalReason::QueueFull,
                        ..
                    }))
                ),
                "premise: the device refuses the segment's own command: {refused:?}"
            );
            assert_eq!(
                (
                    scene.volume.open_runs.len(),
                    scene.volume.write_outstanding(set)
                ),
                (0, Some(0)),
                "premise: the refused segment waits with its caller"
            );
        }

        let followed = u64::from(join == 0);
        scene.run_to(1_000);
        assert_eq!(
            (
                scene.finished.len(),
                scene.control.accepted(Operation::Write),
                scene.volume.open_runs.len(),
                scene.sent()
            ),
            (1, 0, usize::from(join > 0), followed),
            "join {join}: the tick that ends the short read and leaves the segment unwritten"
        );
        for turn in 1..=3 {
            scene.run_to(1_000 + turn);
            assert_eq!(
                scene.sent(),
                followed,
                "join {join}, turn {turn}: one short read's end sends at most one following read"
            );
        }
        if join == 0 {
            assert_eq!(
                offer(&arena, &mut scene, set),
                Ok(()),
                "the caller's next offer is accepted beside the following read"
            );
        }
        let capture = scene.control.capture();
        assert!(!capture.overflow, "premise: the capture holds every event");
        let submitted: Vec<(Operation, u32)> = (capture.events.iter())
            .filter_map(|event| match event {
                Captured::Submitted {
                    operation, device, ..
                } => Some((*operation, device.byte_len())),
                _ => None,
            })
            .collect();
        let segment = (Operation::Write, IO_UNIT as u32);
        let order = match join {
            0 => vec![
                (Operation::Read, SMALL),
                (Operation::Read, FOLLOWING),
                segment,
            ],
            _ => vec![(Operation::Read, SMALL), segment],
        };
        assert_eq!(
            submitted, order,
            "join {join}: the commands the device takes, in order"
        );
        scene.settle();
        assert_eq!(
            (scene.sent(), scene.control.accepted(Operation::Write)),
            (followed, 1),
            "join {join}: the following reads that pass the segment"
        );
        let progress = scene.volume.write_progress(set).expect("live");
        assert!(progress.is_ready(), "join {join}: {progress:?}");
        drop(reservation);
    }
}

/// An outstanding following read occupies one of two read-share slots. The volume accepts the first arriving GET's command during its own `read` call, and the GET reads its requested bytes. A second GET waits for a slot.
#[test]
fn a_get_that_arrives_while_a_following_read_is_out_is_submitted_by_its_own_call() {
    for (row, out, second_took, third_took, waited) in [
        (Row::NetworkHdd, 1, 550, 4_150, 1),
        (Row::Ebs, 0, 3_600, 3_600, 0),
    ] {
        let storage = storage(4, 2);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let mut scene = Scene::new(&storage, &arena, row, MEMORY, FOLLOWING);
        let stream = Stream::placed(&scene);
        scene.get(&stream.small);
        scene.run_to(5_000);
        assert_eq!(
            (scene.sent(), scene.control.outstanding()),
            (out, out as usize),
            "{row:?}: premise"
        );
        let accepted = scene.control.accepted(Operation::Read);
        let second = scene.get(&stream.medium);
        assert_eq!(
            scene.control.accepted(Operation::Read),
            accepted + 1,
            "{row:?}: the GET's call submitted its command"
        );
        let third = scene.get(&stream.small);
        assert_eq!(
            scene.volume.report().reads_waited,
            waited,
            "{row:?}: the following read holds one of the two read commands"
        );
        scene.settle();
        for (op, record, took) in [
            (second, &stream.medium, second_took),
            (third, &stream.small, third_took),
        ] {
            let end = scene.end_of(op);
            assert_eq!(
                (end.at - 5_000, end.status),
                (took, ReadStatus::Complete),
                "{row:?}"
            );
            assert_eq!(end.bytes, record.payload, "{row:?}");
        }
        assert_eq!(scene.sent(), out, "{row:?}: one following read at a time");
    }
}

/// With one read-response buffer free at a short read's end the volume skips the following read; with two free it submits one.
#[test]
fn a_following_read_leaves_one_read_buffer_free() {
    for (lent, sent) in [(BUFFERS - 2, 0), (BUFFERS - 3, 1)] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
        let small = scene.place(0, SMALL, 1);
        let held: Vec<_> = (0..lent)
            .map(|_| {
                arena
                    .acquire(PoolKind::ReadResponse)
                    .expect("a free buffer")
            })
            .collect();
        scene.get(&small);
        scene.settle();
        assert_eq!(scene.sent(), sent, "{lent} of {BUFFERS} read buffers lent");
        drop(held);
    }
}

/// While a read waits in the waiting set at a short read's end, the volume skips that short read's following read.
#[test]
fn no_following_read_goes_while_a_read_waits_for_room() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, 196_608);
    scene.grants = false;
    let small = scene.place(0, SMALL, 1);
    let large = scene.place(2, LARGE, 2);
    let long = scene.get(&large);
    scene.run_to(1_000);
    let short = scene.get(&small);
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    };
    scene.control.refuse_next(full);
    scene.volume.grant_read(long).expect("a live read");
    scene.control.refuse_next(full);
    scene.run_to(2_000);
    assert_eq!(
        (
            scene.end_of(short).status,
            scene.volume.report().reads_refused
        ),
        (ReadStatus::Complete, 2),
        "premise: the short read ended in the tick that left the long read waiting for the device queue"
    );
    assert_eq!(
        (scene.sent(), scene.control.outstanding()),
        (0, 0),
        "no following read went, and the long read's command still waits"
    );
    scene.grants = true;
    scene.run_to(2_100);
    scene.settle();
    assert_eq!(
        (scene.end_of(long).status, &scene.end_of(long).bytes),
        (ReadStatus::Complete, &large.payload)
    );
    assert_eq!(scene.sent(), 0);
    scene.run_to(10_000);
    scene.get(&small);
    scene.settle();
    assert_eq!(
        scene.sent(),
        1,
        "premise: a lone short read of this volume is followed"
    );
}

/// A volume with one read-share slot skips every following read, which leaves the slot for the next GET.
#[test]
fn a_read_share_of_one_command_stays_with_the_gets() {
    let storage = storage(4, 1);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
    let small = scene.place(0, SMALL, 1);
    for index in 0..4 {
        scene.run_to(index * PACE);
        scene.get(&small);
    }
    scene.settle();
    assert_eq!((scene.finished.len(), scene.sent()), (4, 0));
}

fn free_read_buffers(arena: &BufferArena<TestPlatform>) -> (u32, u32) {
    let pool = arena.report(PoolKind::ReadResponse);
    (pool.free, pool.quarantined)
}

const CHAIN: [u64; 3] = [0, 5_000, 7_000];

fn three_out<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
) -> (Scene<'s, 'a>, Stream) {
    let mut scene = Scene::new(storage, arena, Row::NetworkHdd, MEMORY, FOLLOWING);
    let stream = Stream::placed(&scene);
    for at in CHAIN {
        scene.run_to(at);
        scene.get(&stream.small);
    }
    scene.run_to(8_000);
    assert_eq!(
        (
            scene.sent(),
            scene.control.outstanding(),
            scene.finished.len()
        ),
        (3, 3, 3),
        "premise: three following reads are the commands outstanding"
    );
    (scene, stream)
}

#[test]
fn up_to_three_following_reads_are_out_and_a_fourth_short_read_is_not_followed() {
    let storage = storage(8, 6);
    let arena = arena_sized(20, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, MEMORY, FOLLOWING);
    let small = scene.place(0, SMALL, 1);
    let start = scene.device_start(&small);
    let at = [0, 5_000, 7_000, 9_000, 11_000];
    let ops = at.map(|at| {
        scene.run_to(at);
        scene.get(&small)
    });
    scene.run_to(15_000);
    let took: Vec<u64> = (ops.iter().zip(at))
        .map(|(op, at)| scene.end_of(*op).at - at)
        .collect();
    assert_eq!(took, [3_600, 550, 550, 550, 3_600]);
    let (get, following) = ((start, SMALL), (start, FOLLOWING));
    assert_eq!(
        scene.read_commands(),
        [get, following, get, following, get, following, get, get],
        "the fourth and the fifth short read end beside three following reads"
    );
    assert_eq!(
        (
            scene.sent(),
            scene.control.outstanding(),
            scene.volume.read_free
        ),
        (3, 3, 3)
    );
    scene.settle();
    assert_eq!((scene.sent(), scene.volume.read_free), (3, 6));
    scene.run_to(2 * PACE);
    scene.get(&small);
    scene.settle();
    assert_eq!(scene.sent(), 4, "a lone short read is followed again");
}

#[test]
fn a_client_read_in_flight_beside_a_following_read_holds_the_next_one_back() {
    let storage = storage(8, 6);
    let arena = arena_sized(20, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, MEMORY, FOLLOWING);
    let stream = Stream::placed(&scene);
    scene.get(&stream.small);
    scene.run_to(5_000);
    let short = scene.get(&stream.small);
    let long = scene.get(&stream.large);
    scene.run_to(6_000);
    assert_eq!(
        (
            scene.end_of(short).at,
            scene.control.outstanding(),
            scene.sent()
        ),
        (5_550, 2, 1),
        "the short read ended beside one following read and the large GET"
    );
    scene.settle();
    assert_eq!(
        (scene.end_of(long).status, &scene.end_of(long).bytes),
        (ReadStatus::Complete, &stream.large.payload)
    );
    assert_eq!(scene.sent(), 1);
}

#[test]
fn a_short_read_and_a_following_read_that_end_in_one_tick_are_followed_in_either_order() {
    for get_first in [true, false] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, MEMORY, FOLLOWING);
        let small = scene.place(0, SMALL, 1);
        scene.get(&small);
        scene.run_to(26_050);
        let op = scene.get(&small);
        let held = scene.control.held();
        let token = |len: u32| {
            let found = held.iter().find(|held| held.len == len);
            found.expect("a held command of that length").token
        };
        let order = match get_first {
            true => [token(SMALL), token(FOLLOWING)],
            false => [token(FOLLOWING), token(SMALL)],
        };
        scene.now = 26_600;
        scene.control.advance_to(26_600);
        for token in order {
            scene.control.post(token);
        }
        let report = scene.volume.poll_storage(26_600, &mut scene.events);
        scene.collect();
        scene.delay_accepted();
        assert_eq!(
            (report.terminals, report.submitted, scene.sent()),
            (2, 1, 2),
            "the GET's terminal posted first: {get_first}"
        );
        assert_eq!(scene.end_of(op).status, ReadStatus::Complete);
        scene.settle();
        assert_eq!(scene.volume.read_free, 4);
    }
}

#[test]
fn a_short_and_a_long_get_that_end_in_one_tick_are_followed_once_in_either_order() {
    for short_first in [true, false] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
        let stream = Stream::placed(&scene);
        let short = scene.get(&stream.small);
        let long = scene.get(&stream.large);
        let held = scene.control.held();
        let order = match short_first {
            true => [held[0].token, held[1].token],
            false => [held[1].token, held[0].token],
        };
        scene.now = 1_000;
        scene.control.advance_to(1_000);
        for token in order {
            scene.control.post(token);
        }
        let report = scene.volume.poll_storage(1_000, &mut scene.events);
        scene.collect();
        scene.delay_accepted();
        assert_eq!(
            (report.terminals, report.submitted),
            (2, 1),
            "the short GET's terminal posted first: {short_first}"
        );
        let start = scene.device_start(&stream.small);
        assert_eq!(scene.read_commands().last(), Some(&(start, FOLLOWING)));
        for (op, record) in [(short, &stream.small), (long, &stream.large)] {
            let end = scene.end_of(op);
            assert_eq!(
                (end.status, &end.bytes),
                (ReadStatus::Complete, &record.payload)
            );
        }
    }
}

#[test]
fn a_cancelled_short_get_whose_command_ends_later_is_not_followed() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
    let small = scene.place(0, SMALL, 1);
    let op = scene.get(&small);
    scene.volume.cancel_read(op).expect("a live read");
    scene.run_to(100);
    assert_eq!(
        (scene.end_of(op).status, scene.control.outstanding()),
        (ReadStatus::Cancelled, 1),
        "premise: the GET ended while its command is at the device"
    );
    scene.now = 1_000;
    scene.control.advance_to(1_000);
    scene.control.tick(64);
    scene.volume.poll_terminals(1_000, &scene.events);
    scene.volume.poll_storage_prepared(1_000, &mut scene.events);
    let mut full = Vec::with_capacity(1);
    scene.volume.poll_storage(1_500, &mut full);
    assert_eq!(
        (
            scene.volume.table_report().abandoned,
            scene.control.accepted(Operation::Read),
            scene.sent()
        ),
        (0, 1, 0),
        "the command's terminal applied and no later work step sent a following read"
    );
}

#[test]
fn a_cancelled_command_still_at_the_device_holds_the_send_back() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, MEMORY, FOLLOWING);
    let stream = Stream::placed(&scene);
    let long = scene.get(&stream.large);
    let short = scene.get(&stream.small);
    scene.volume.cancel_read(long).expect("a live read");
    scene.run_to(550);
    let table = scene.volume.table_report();
    assert_eq!(
        (scene.end_of(short).status, table.pending, table.abandoned),
        (ReadStatus::Complete, 0, 1),
        "premise: the short GET ended beside the cancelled command alone"
    );
    assert_eq!(scene.sent(), 0);
    scene.settle();
    assert_eq!(
        (scene.sent(), scene.control.accepted(Operation::Read)),
        (0, 2),
        "the cancelled large command's terminal arms nothing"
    );
}

#[test]
fn a_short_get_whose_command_fails_is_followed_and_the_following_reads_go_on() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
    let small = scene.place(0, SMALL, 1);
    let failed = scene.get(&small);
    let held = scene.control.held();
    let failure = Fault::Status(DeviceStatus::Kernel(-libc::EIO));
    scene.control.fault(held[0].token, failure);
    scene.settle();
    let report = scene.volume.report();
    assert_eq!(
        (
            scene.end_of(failed).status,
            report.reads_failed,
            report.following_sent,
            report.following_failed
        ),
        (ReadStatus::DeviceError, 1, 1, 0)
    );
    scene.run_to(PACE);
    let op = scene.get(&small);
    scene.settle();
    assert_eq!(
        (scene.end_of(op).status, scene.sent()),
        (ReadStatus::Complete, 2)
    );
}

#[test]
fn a_burst_of_gets_beside_three_following_reads_takes_the_free_read_command_and_the_rest_in_turn() {
    let storage = storage(8, 4);
    let arena = arena_sized(20, FOLLOWING, 4);
    let (mut scene, stream) = three_out(&storage, &arena);
    scene.run_to(10_000);
    let accepted = scene.control.accepted(Operation::Read);
    let burst = [&stream.small, &stream.medium, &stream.small];
    let ops = burst.map(|record| scene.get(record));
    assert_eq!(
        (
            scene.control.accepted(Operation::Read) - accepted,
            scene.volume.report().reads_waited
        ),
        (1, 2),
        "the first GET takes the read command the following reads left"
    );
    scene.run_to(20_000);
    for ((op, record), at) in ops.iter().zip(burst).zip([10_550, 14_150, 17_750]) {
        let end = scene.end_of(*op);
        assert_eq!((end.at, end.status), (at, ReadStatus::Complete));
        assert_eq!(end.bytes, record.payload);
    }
    let commands = scene.read_commands();
    let expected = burst.map(|record| scene.device_start(record));
    assert_eq!(
        commands[6..]
            .iter()
            .map(|(start, _)| *start)
            .collect::<Vec<_>>(),
        expected
    );
    assert_eq!(scene.sent(), 3);
}

fn one_out<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
) -> (Scene<'s, 'a>, Stream) {
    one_out_under(storage, arena, false)
}

fn one_out_under<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    still: bool,
) -> (Scene<'s, 'a>, Stream) {
    let mut scene = Scene::new(storage, arena, Row::NetworkHdd, MEMORY, FOLLOWING);
    scene.still = still;
    let stream = Stream::placed(&scene);
    scene.get(&stream.small);
    scene.run_to(4_000);
    assert_eq!(
        (
            scene.sent(),
            scene.control.outstanding(),
            scene.finished.len()
        ),
        (1, 1, 1),
        "premise: one following read is the command outstanding"
    );
    (scene, stream)
}

#[test]
fn a_close_waits_for_the_following_reads_alone_and_asks_no_driver_stop() {
    for out in [1, 3] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let (scene, _stream) = match out {
            1 => one_out(&storage, &arena),
            _ => three_out(&storage, &arena),
        };
        assert_eq!(scene.volume.read_free, 4 - out, "premise: {out} out");
        storage.platform.ticks(&[Some(SAMPLE)]);
        scene.control.set_quiesce(QuiesceMode::Reset);
        let Scene {
            volume,
            control,
            mut events,
            mut now,
            ..
        } = scene;
        let (volume, progress) = match volume.release() {
            Ok(proof) => panic!("{out} out: released {proof:?}"),
            Err(kept) => *kept,
        };
        assert_eq!(
            progress,
            QuiesceProgress::Draining { outstanding: out },
            "a release beside {out} following reads asks no stop of the driver"
        );
        assert_eq!(free_read_buffers(&arena), (BUFFERS - out, 0));
        let (proof, _disk) = close_and_release(
            volume,
            |polls| polls < 8,
            |volume| {
                if let Some(due) = control.next_due() {
                    now = due;
                    control.advance_to(due);
                    control.tick(64);
                }
                volume.poll_storage(now, &mut events);
            },
        );
        assert_eq!(proof, Quiesced::AllReturned, "{out} out");
        assert!(events.is_empty(), "{out} out: {events:?}");
        assert_eq!(free_read_buffers(&arena), (BUFFERS, 0), "{out} out");
    }
}

#[test]
fn a_following_read_that_never_returns_meets_the_driver_s_stop_250_ms_behind_the_first_close() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let (mut scene, _stream) = one_out_under(&storage, &arena, true);
    let held = scene.control.held();
    scene.control.hold(held[0].token);
    scene.control.set_quiesce(QuiesceMode::Reset);
    let waiting = QuiesceProgress::Draining { outstanding: 1 };
    for behind in [0, 100_000_000, 249_999_999] {
        storage.platform.ticks(&[Some(SAMPLE + behind)]);
        assert_eq!(
            scene.volume.close(),
            waiting,
            "under a poll clock of 0, {behind} ns behind the first close by the platform's clock"
        );
        scene.volume.poll_storage(0, &mut scene.events);
    }
    storage.platform.ticks(&[Some(SAMPLE + 250_000_000)]);
    assert_eq!(
        scene.volume.close(),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
        "250,000,000 ns behind the first close"
    );
    scene.volume.poll_storage(0, &mut scene.events);
    assert!(scene.events.is_empty(), "{:?}", scene.events);
    assert_eq!(
        (
            scene.volume.report().following_failed,
            scene.volume.read_free
        ),
        (0, 4)
    );
    assert_eq!(scene.volume.release().ok(), Some(Quiesced::DeviceStopped));
    assert_eq!(free_read_buffers(&arena), (BUFFERS, 0));
}

#[test]
fn a_close_with_no_platform_sample_asks_the_driver_s_stop_at_once() {
    for waited in [false, true] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let (mut scene, _stream) = one_out(&storage, &arena);
        let held = scene.control.held();
        scene.control.hold(held[0].token);
        scene.control.set_quiesce(QuiesceMode::Reset);
        if waited {
            storage.platform.ticks(&[Some(SAMPLE)]);
            let waiting = QuiesceProgress::Draining { outstanding: 1 };
            assert_eq!(scene.volume.close(), waiting, "premise: a close that waits");
        }
        storage.platform.ticks(&[None]);
        assert_eq!(
            scene.volume.close(),
            QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
            "a close with no sample, behind a close that waited: {waited}"
        );
    }
}

#[test]
fn a_close_behind_the_first_driver_s_stop_goes_on_with_the_stop() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let (mut scene, stream) = one_out(&storage, &arena);
    storage.platform.ticks(&[Some(SAMPLE)]);
    scene.get(&stream.large);
    assert_eq!(scene.control.outstanding(), 2, "premise: two commands out");
    scene.control.advance_to(11_000);
    scene.control.tick(64);
    scene.control.set_quiesce(QuiesceMode::AllReturned);
    assert_eq!(
        scene.volume.close(),
        QuiesceProgress::Draining { outstanding: 1 },
        "the first close takes the client's read and the driver's stop answers Pending"
    );
    scene.now = 11_000;
    scene.poll();
    assert_eq!(
        (scene.finished.len(), scene.volume.read_free),
        (2, 3),
        "premise: the client's read ended and the following read is the one command out"
    );
    scene
        .control
        .set_quiesce(QuiesceMode::Failed(Some(-libc::EIO)));
    assert_eq!(
        scene.volume.close(),
        QuiesceProgress::Unproven {
            outstanding: 1,
            code: Some(-libc::EIO)
        },
        "the second close asks the driver's stop again"
    );
    scene.poll();
    scene.control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        scene.volume.close(),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
        "the third close asks it once more, behind Unproven"
    );
    scene.volume.poll_storage(11_000, &mut scene.events);
    assert_eq!(scene.volume.release().ok(), Some(Quiesced::DeviceStopped));
    assert_eq!(free_read_buffers(&arena), (BUFFERS, 0));
}

#[test]
fn a_close_behind_one_failed_following_read_waits_for_the_two_others() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let (mut scene, _stream) = three_out(&storage, &arena);
    let out: Vec<_> = (scene.control.held().into_iter())
        .filter(|held| held.len == FOLLOWING)
        .collect();
    let failure = Fault::Status(DeviceStatus::Kernel(-libc::EIO));
    scene.control.fault(out[1].token, failure);
    scene.control.hold(out[0].token);
    scene.control.hold(out[2].token);
    scene.run_to(60_000);
    let report = scene.volume.report();
    assert_eq!(
        (
            report.following_failed,
            report.following_ended,
            scene.control.outstanding(),
            scene.volume.read_free
        ),
        (1, 1, 2, 2),
        "premise: one following read failed and two are out"
    );
    storage.platform.ticks(&[Some(SAMPLE)]);
    scene.control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        scene.volume.close(),
        QuiesceProgress::Draining { outstanding: 2 },
        "the close waits for the two following reads still out"
    );
    scene.control.release(out[0].token);
    scene.control.release(out[2].token);
    let Scene {
        volume,
        control,
        mut events,
        now,
        ..
    } = scene;
    let (proof, _disk) = close_and_release(
        volume,
        |polls| polls < 8,
        |volume| {
            control.tick(64);
            volume.poll_storage(now, &mut events);
        },
    );
    assert_eq!(proof, Quiesced::AllReturned);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(free_read_buffers(&arena), (BUFFERS, 0));
}

#[test]
fn the_report_counts_a_following_read_as_ended_from_its_terminal_on() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let (mut scene, _stream) = one_out(&storage, &arena);
    let counts = |scene: &Scene<'_, '_>| {
        let report = scene.volume.report();
        let table = scene.volume.table.report();
        (report.following_sent, report.following_ended, table.pending)
    };
    assert_eq!(counts(&scene), (1, 0, 1), "one following read out");
    scene.settle();
    assert_eq!(counts(&scene), (1, 1, 0), "behind its end");
}

#[test]
fn a_close_beside_a_client_s_read_or_a_write_asks_the_driver_s_stop_at_once() {
    for write in [false, true] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let (mut scene, stream) = one_out(&storage, &arena);
        storage.platform.ticks(&[Some(SAMPLE)]);
        let reservation = write.then(|| {
            let (reservation, set) = write_set(&storage, &mut scene.volume, 1);
            let buffer = arena
                .acquire(PoolKind::ReceiveWrite)
                .expect("a free buffer");
            let written = scene.volume.write_at(set, buffer, 0);
            assert_eq!(written.map_err(|(_, refusal)| refusal), Ok(()));
            reservation
        });
        if !write {
            scene.get(&stream.large);
        }
        assert_eq!(scene.control.outstanding(), 2, "premise, write: {write}");
        scene.control.set_quiesce(QuiesceMode::Reset);
        assert_eq!(
            scene.volume.close(),
            QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
            "write: {write}"
        );
        scene.volume.poll_storage(4_000, &mut scene.events);
        assert_eq!(
            scene.volume.release().ok(),
            Some(Quiesced::DeviceStopped),
            "write: {write}"
        );
        drop(reservation);
    }
}

#[test]
fn a_lost_device_is_read_at_the_next_poll_with_three_following_reads_outstanding() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let (mut scene, stream) = three_out(&storage, &arena);
    scene.control.set_gone();
    scene.now = 8_100;
    scene.poll();
    assert!(scene.volume.is_lost());
    let refused = scene.volume.read_raw(&stream.small.read, u64::MAX);
    assert_eq!(refused, Err(ReadRefusal::Lost));
    assert_eq!(scene.volume.read_free, 1, "the loss frees no read command");
    storage.platform.ticks(&[Some(SAMPLE)]);
    scene.control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        scene.volume.close(),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    scene.volume.poll_storage(8_200, &mut scene.events);
    assert!(scene.events.is_empty(), "{:?}", scene.events);
    assert_eq!(
        (
            scene.volume.report().following_failed,
            scene.volume.read_free
        ),
        (0, 4)
    );
    assert_eq!(scene.volume.release().ok(), Some(Quiesced::DeviceStopped));
    assert_eq!(free_read_buffers(&arena), (BUFFERS, 0));
}

/// When the device fails a following read, the volume increments `following_failed` and ends following reads for the rest of the tenure.
#[test]
fn a_failed_following_read_is_counted_and_ends_the_following_reads_of_the_tenure() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let (mut scene, stream) = three_out(&storage, &arena);
    let out: Vec<_> = (scene.control.held().into_iter())
        .filter(|held| held.len == FOLLOWING)
        .collect();
    let failure = Fault::Status(DeviceStatus::Kernel(-libc::EIO));
    scene.control.fault(out[1].token, failure);
    scene.settle();
    assert_eq!(
        scene.volume.read_free, 4,
        "the three commands left the share"
    );
    for (index, took) in [(2, 550), (3, 3_600), (4, 3_600)] {
        scene.run_to(index * PACE);
        let op = scene.get(&stream.small);
        scene.settle();
        let end = scene.end_of(op);
        assert_eq!(
            (end.at - index * PACE, end.status, &end.bytes),
            (took, ReadStatus::Complete, &stream.small.payload),
            "GET {index}"
        );
    }
    let report = scene.volume.report();
    assert_eq!(
        (
            report.following_sent,
            report.following_failed,
            report.following_ended
        ),
        (3, 1, 3)
    );
    assert_eq!((report.reads_submitted, report.reads_failed), (6, 0));
    assert_eq!(free_read_buffers(&arena), (BUFFERS, 0));
}

/// If the driver's submit unwinds, the GET has already completed, and the lost volume retains the following read's command in the table.
#[test]
fn a_following_read_whose_submit_unwinds_loses_the_volume_and_holds_its_buffer_to_the_stop() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
    let small = scene.place(0, SMALL, 1);
    let op = scene.get(&small);
    scene.now = 1_000;
    scene.control.advance_to(1_000);
    scene.control.tick(64);
    scene.control.unwind_next(Some(Unwind::Submit));
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scene.volume.poll_storage(1_000, &mut scene.events)
    }));
    scene.control.unwind_next(None);
    assert!(
        unwound.is_err(),
        "premise: the following read's submit unwound"
    );
    scene.collect();
    assert_eq!(
        (scene.end_of(op).status, &scene.end_of(op).bytes),
        (ReadStatus::Complete, &small.payload),
        "the GET's answer was delivered ahead of the submit"
    );
    assert!(scene.volume.is_lost());
    assert_eq!(
        (
            scene.sent(),
            scene.volume.table_report().pending,
            scene.volume.read_free
        ),
        (0, 1, 4),
        "the table keeps the command the volume never mapped"
    );
    assert_eq!(free_read_buffers(&arena), (BUFFERS - 1, 0));
    scene.control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        scene.volume.close(),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    let stale = scene.volume.report().stale;
    scene.volume.poll_storage(1_100, &mut scene.events);
    assert!(scene.events.is_empty(), "{:?}", scene.events);
    assert_eq!(
        (scene.volume.report().stale, scene.volume.read_free),
        (stale + 1, 4)
    );
    assert_eq!(scene.volume.release().ok(), Some(Quiesced::DeviceStopped));
    assert_eq!(free_read_buffers(&arena), (BUFFERS, 0));
}

#[test]
fn a_volume_lost_by_an_unwound_poll_or_withdrawn_by_its_serving_machine_sends_no_following_read() {
    use crate::failover::serving::{Cause, Event, Operation as Admitted};
    for withdrawn in [false, true] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
        let small = scene.place(0, SMALL, 1);
        let unwinds = std::rc::Rc::new(std::cell::Cell::new(false));
        scene.volume.authority.clock = Box::new(UnwindingClock(std::rc::Rc::clone(&unwinds)));
        let op = scene.get(&small);
        let status = if withdrawn {
            scene
                .volume
                .authority_event(Event::Withdraw(Cause::Planned));
            ReadStatus::Quiesced
        } else {
            unwinds.set(true);
            let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                scene.volume.poll_storage(500, &mut scene.events)
            }));
            assert!(unwound.is_err(), "premise: the poll unwound");
            let token = scene.volume.serving_token();
            assert!(
                scene.volume.is_lost()
                    && scene.volume.table_report().admission == Admission::Open
                    && scene.volume.admit_authority(Admitted::Read, token).is_ok(),
                "premise: the volume is lost on an open table under an authority that admits a read"
            );
            ReadStatus::Lost
        };
        scene.run_to(1_000);
        assert_eq!(
            (scene.end_of(op).status, scene.volume.table_report().pending),
            (status, 0),
            "premise: the short read's command ended on an idle table"
        );
        assert_eq!(
            (scene.sent(), scene.control.accepted(Operation::Read)),
            (0, 1),
            "withdrawn: {withdrawn}"
        );
    }
}

/// The volume sends the short GET alone when the smaller of the read-response buffer length and the largest transfer, rounded down to whole units, is below 196,608 bytes.
#[test]
fn a_following_read_below_196_608_bytes_is_never_sent() {
    for (buffer, transfer, following) in [
        (131_072, FOLLOWING, None),
        (FOLLOWING, 192_512, None),
        (FOLLOWING, 196_608, Some(196_608)),
        (524_288, 524_288, Some(FOLLOWING)),
    ] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, buffer, 4);
        let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, transfer);
        let small = scene.place(0, SMALL, 1);
        scene.get(&small);
        scene.settle();
        let start = scene.device_start(&small);
        let commands: Vec<_> = [Some(SMALL), following]
            .into_iter()
            .flatten()
            .map(|len| (start, len))
            .collect();
        let shape = format!("buffers of {buffer} bytes, transfers of {transfer}");
        assert_eq!(scene.read_commands(), commands, "{shape}");
        assert_eq!(
            scene.volume.following.is_some(),
            following.is_some(),
            "{shape}"
        );
    }
}

#[test]
fn a_read_is_short_below_three_quarters_of_the_following_read() {
    for (transfer, command, following) in [
        (FOLLOWING, 196_096, Some(FOLLOWING)),
        (FOLLOWING, 196_608, None),
        (196_608, 146_944, Some(196_608)),
        (196_608, 147_456, None),
    ] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, transfer);
        let record = scene.place(0, command, 1);
        scene.get(&record);
        scene.settle();
        let start = scene.device_start(&record);
        let commands: Vec<_> = [Some(command), following]
            .into_iter()
            .flatten()
            .map(|len| (start, len))
            .collect();
        assert_eq!(
            scene.read_commands(),
            commands,
            "a GET of {command} bytes under transfers of {transfer}"
        );
    }
}

#[test]
fn the_commands_of_a_read_of_several_commands_are_followed_by_none() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, 196_608);
    let small = scene.place(0, SMALL, 1);
    let large = scene.place(2, LARGE, 2);
    let long = scene.get(&large);
    scene.settle();
    assert_eq!(
        (scene.end_of(long).status, &scene.end_of(long).bytes),
        (ReadStatus::Complete, &large.payload)
    );
    scene.run_to(PACE);
    scene.get(&small);
    scene.settle();
    let (first, second) = (scene.device_start(&large), scene.device_start(&small));
    assert_eq!(
        scene.read_commands(),
        [
            (first, 196_608),
            (first + 196_608, LARGE - 196_608),
            (second, SMALL),
            (second, 196_608),
        ]
    );
}

#[test]
fn a_following_read_near_the_payload_s_end_starts_where_its_length_fits() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
    let units = storage.pool().descriptor().geometry.payload_units();
    let last = record_at(units - 2, 0, body_for(SMALL), SESSION, 1);
    place(&storage, &scene.control, &last);
    scene.get(&last);
    scene.settle();
    let start = scene.device_start(&last);
    assert_eq!(
        scene.read_commands(),
        [(start, SMALL), (start - 62 * IO_UNIT as u64, FOLLOWING)],
        "the 64 units of the following read end at the payload's last unit"
    );
}

#[test]
fn the_owner_s_two_calls_of_one_turn_send_the_following_read_in_the_second() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
    let small = scene.place(0, SMALL, 1);
    let op = scene.get(&small);
    scene.now = 1_000;
    scene.control.advance_to(1_000);
    scene.control.tick(64);
    scene.volume.poll_terminals(1_000, &scene.events);
    assert_eq!(scene.sent(), 0, "the terminals call submits nothing");
    let report = scene.volume.poll_storage_prepared(1_000, &mut scene.events);
    scene.collect();
    scene.delay_accepted();
    assert_eq!(
        (report.submitted, scene.sent(), scene.end_of(op).status),
        (1, 1, ReadStatus::Complete)
    );
}

#[test]
fn a_following_read_the_device_refuses_is_dropped_and_a_gone_device_loses_the_volume() {
    for gone in [false, true] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let mut scene = Scene::new(&storage, &arena, Row::NetworkHdd, FLAT, FOLLOWING);
        let small = scene.place(0, SMALL, 1);
        let op = scene.get(&small);
        let reason = match gone {
            true => RefusalReason::DeviceGone,
            false => RefusalReason::QueueFull,
        };
        scene
            .control
            .refuse_next(SubmitRefusal { reason, code: None });
        scene.run_to(1_000);
        assert_eq!(
            scene.end_of(op).status,
            ReadStatus::Complete,
            "gone: {gone}"
        );
        assert_eq!(
            (
                scene.sent(),
                scene.control.refused(Origin::Script),
                scene.volume.report().reads_refused,
                scene.volume.read_free,
                scene.volume.lost
            ),
            (0, 1, 0, 4, gone),
            "gone: {gone}: the following read's submit took the refusal"
        );
        assert_eq!(free_read_buffers(&arena), (BUFFERS, 0), "gone: {gone}");
        if gone {
            continue;
        }
        let mut full = Vec::with_capacity(1);
        scene.volume.poll_storage(1_500, &mut full);
        assert_eq!(
            scene.control.accepted(Operation::Read),
            1,
            "a work step with no read terminal sends nothing"
        );
        scene.run_to(PACE);
        scene.get(&small);
        scene.settle();
        assert_eq!(scene.sent(), 1, "the next lone short read is followed");
    }
}

/// A scene over an `ebs` volume, which sends no following read, with `writes` write commands of one set at the
/// device, and the set's reservation. The volume is armed to take its terminals at its close for 500 ms.
fn writes_out<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    writes: u32,
) -> (Scene<'s, 'a>, impl Sized + use<'s, 'a>) {
    let mut scene = Scene::new(storage, arena, Row::Ebs, FLAT, FOLLOWING);
    scene.volume.take_terminals_at_close(500_000);
    let (reservation, set) = write_set(storage, &mut scene.volume, writes);
    for index in 0..writes {
        let buffer = arena
            .acquire(PoolKind::ReceiveWrite)
            .expect("a free buffer");
        let written = scene.volume.write_at(set, buffer, index);
        assert_eq!(written.map_err(|(_, refusal)| refusal), Ok(()));
    }
    assert_eq!(
        scene.control.outstanding(),
        writes as usize,
        "premise: the writes are the commands outstanding"
    );
    (scene, reservation)
}

/// A close for the terminals of `scene`'s volume, with the platform's clock at `us` microseconds.
fn close_at(
    storage: &Storage<TestPlatform>,
    scene: &mut Scene<'_, '_>,
    us: u64,
) -> QuiesceProgress {
    storage.platform.ticks(&[Some(us * 1_000)]);
    scene.volume.close_for_terminals()
}

/// CLOSE-TAKES-TERMINALS: a close for the terminals leaves the driver running for the terminal of
/// a write the device still holds. The device ends the write behind the first close; the second close takes its
/// terminal, finds the table empty and answers `AllReturned`, and the driver was asked no stop. A close that
/// asked the driver's stop at once would stop the device with the write open and answer `DeviceStopped`.
#[test]
fn a_close_for_terminals_takes_the_terminal_of_an_open_write_and_asks_no_driver_stop() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let (mut scene, reservation) = writes_out(&storage, &arena, 1);
    scene.control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        close_at(&storage, &mut scene, 1_000),
        QuiesceProgress::Draining { outstanding: 1 }
    );
    assert!(!scene.control.stopped(), "the first close asks no stop");
    scene.control.tick(64);
    assert_eq!(
        close_at(&storage, &mut scene, 2_000),
        QuiesceProgress::Quiesced(Quiesced::AllReturned),
        "the write's terminal is taken 1 ms behind the first close"
    );
    assert!(
        !scene.control.stopped(),
        "the table emptied with no stop asked"
    );
    scene.volume.poll_storage(2_000, &mut scene.events);
    assert_eq!(scene.volume.release().ok(), Some(Quiesced::AllReturned));
    drop(reservation);
}

/// The wait of CLOSE-TAKES-TERMINALS is counted once, from the first close, whoever asks again. Of two writes
/// one ends 200 ms behind the first close and one never ends. Each close up to 499,999 microseconds behind the
/// first waits, the one at 200 ms taking the first write's terminal, and the close at 500,000 asks the
/// driver's stop with the second write open. A wait counted anew from the terminal taken at 200 ms would still
/// wait there.
#[test]
fn a_write_that_never_ends_meets_the_driver_s_stop_500_ms_behind_the_first_close() {
    const FIRST: u64 = 9_000_000;
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let (mut scene, reservation) = writes_out(&storage, &arena, 2);
    let held = scene.control.held();
    scene.control.hold(held[1].token);
    scene.control.set_quiesce(QuiesceMode::Reset);
    for (behind, outstanding) in [(0, 2), (100_000, 2), (200_000, 1), (499_999, 1)] {
        if behind == 200_000 {
            scene.control.tick(64);
        }
        assert_eq!(
            close_at(&storage, &mut scene, FIRST + behind),
            QuiesceProgress::Draining { outstanding },
            "{behind} microseconds behind the first close"
        );
        assert!(!scene.control.stopped(), "{behind}");
        scene.volume.poll_storage(FIRST + behind, &mut scene.events);
    }
    assert_eq!(
        close_at(&storage, &mut scene, FIRST + 500_000),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
        "500,000 microseconds behind the first close"
    );
    assert!(scene.control.stopped());
    scene
        .volume
        .poll_storage(FIRST + 500_000, &mut scene.events);
    assert_eq!(scene.volume.release().ok(), Some(Quiesced::DeviceStopped));
    drop(reservation);
}

/// A lost volume skips the wait of CLOSE-TAKES-TERMINALS: its device ends no command, so the first close asks
/// the driver's stop at once.
#[test]
fn a_close_for_terminals_of_a_lost_volume_asks_the_driver_s_stop_at_once() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let (mut scene, reservation) = writes_out(&storage, &arena, 1);
    let held = scene.control.held();
    scene.control.hold(held[0].token);
    scene.control.set_gone();
    scene.now = 100;
    scene.poll();
    assert!(scene.volume.is_lost(), "premise: the volume read its loss");
    assert_eq!(scene.control.outstanding(), 1, "premise: the write is out");
    scene.control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        close_at(&storage, &mut scene, 1_000),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    scene.volume.poll_storage(1_000, &mut scene.events);
    assert_eq!(scene.volume.release().ok(), Some(Quiesced::DeviceStopped));
    drop(reservation);
}

/// A volume that no caller armed asks the driver's stop at its first close, for the terminals as plainly: the
/// stop of a harness's own driver keeps its act.
#[test]
fn a_close_for_terminals_of_a_volume_no_caller_armed_asks_the_driver_s_stop_at_once() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let (mut scene, reservation) = writes_out(&storage, &arena, 1);
    scene.volume.take_terminals_at_close(0);
    scene.control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        close_at(&storage, &mut scene, 1_000),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    assert!(scene.control.stopped());
    scene.volume.poll_storage(1_000, &mut scene.events);
    assert_eq!(scene.volume.release().ok(), Some(Quiesced::DeviceStopped));
    drop(reservation);
}

/// A tenure whose withdrawal named a successor is fenced by another host, so its close asks the driver's stop in
/// its first call and takes no terminal ahead of it. A withdrawal that names no successor keeps the wait: its
/// open write was submitted under the tenure's own reservation. A wait that every withdrawn tenure kept would
/// answer `Draining` for the deposed one too.
#[test]
fn a_deposed_tenure_s_close_asks_the_driver_s_stop_in_its_first_call() {
    use crate::failover::serving::{Cause, Event};
    for (cause, waits) in [(Cause::LaterTenure, false), (Cause::Planned, true)] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let (mut scene, reservation) = writes_out(&storage, &arena, 1);
        let _ = scene.volume.authority_event(Event::Withdraw(cause));
        scene.control.set_quiesce(QuiesceMode::Reset);
        let first = close_at(&storage, &mut scene, 1_000);
        let expected = match waits {
            true => QuiesceProgress::Draining { outstanding: 1 },
            false => QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
        };
        assert_eq!(first, expected, "{cause:?}");
        assert_eq!(scene.control.stopped(), !waits, "{cause:?}");
        drop(reservation);
    }
}

/// A plain close asks the driver's stop, and a close for the terminals behind it does not wait: the
/// driver's stop was asked once and every later close goes on with it. A volume that kept no mark of the asked
/// stop would answer `Draining` again and leave the stop unasked.
#[test]
fn a_close_for_terminals_behind_a_close_that_asked_the_stop_does_not_wait() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let (mut scene, reservation) = writes_out(&storage, &arena, 1);
    let held = scene.control.held();
    scene.control.hold(held[0].token);
    scene
        .control
        .set_quiesce(QuiesceMode::Failed(Some(-libc::EIO)));
    let unproven = QuiesceProgress::Unproven {
        outstanding: 1,
        code: Some(-libc::EIO),
    };
    assert_eq!(
        scene.volume.close(),
        unproven,
        "the plain close asks the stop"
    );
    assert_eq!(
        close_at(&storage, &mut scene, 1_000),
        unproven,
        "the close for the terminals asks it again and does not wait"
    );
    scene.control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        close_at(&storage, &mut scene, 2_000),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    scene.volume.poll_storage(2_000, &mut scene.events);
    assert_eq!(scene.volume.release().ok(), Some(Quiesced::DeviceStopped));
    drop(reservation);
}

/// On an armed volume the wait behind following reads and the wait for the open commands' terminals run side
/// by side, counted from the first close: a following read that never returns meets the driver's stop 500 ms
/// behind that close, by the platform's clock. Two waits one behind the other would ask the stop 750 ms behind
/// the first close.
#[test]
fn an_armed_volume_s_two_waits_run_from_its_first_close_and_end_500_ms_behind_it() {
    let storage = storage(4, 4);
    let arena = arena_sized(BUFFERS, FOLLOWING, 4);
    let (mut scene, _stream) = one_out_under(&storage, &arena, true);
    scene.volume.take_terminals_at_close(500_000);
    let held = scene.control.held();
    scene.control.hold(held[0].token);
    scene.control.set_quiesce(QuiesceMode::Reset);
    let waiting = QuiesceProgress::Draining { outstanding: 1 };
    for behind_us in [0, 249_999, 250_000, 499_999] {
        storage.platform.ticks(&[Some(SAMPLE + behind_us * 1_000)]);
        assert_eq!(
            scene.volume.close_for_terminals(),
            waiting,
            "{behind_us} microseconds behind the first close"
        );
        assert!(!scene.control.stopped(), "{behind_us}");
        scene.volume.poll_storage(0, &mut scene.events);
    }
    storage.platform.ticks(&[Some(SAMPLE + 500_000_000)]);
    assert_eq!(
        scene.volume.close_for_terminals(),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
        "500,000 microseconds behind the first close"
    );
    scene.volume.poll_storage(0, &mut scene.events);
    assert_eq!(scene.volume.release().ok(), Some(Quiesced::DeviceStopped));
}

/// The wait behind following reads reads the successor as the wait for the terminals does: on an armed volume
/// whose one open command is a following read, the close of a tenure whose withdrawal named a successor asks the
/// driver's stop in its first call, and a planned withdrawal's waits. A volume that asked the successor below
/// the following reads' wait alone would answer `Draining` for the deposed tenure.
#[test]
fn a_deposed_tenure_s_close_behind_a_following_read_alone_asks_the_driver_s_stop_in_its_first_call()
{
    use crate::failover::serving::{Cause, Event};
    for (cause, waits) in [(Cause::LaterTenure, false), (Cause::Planned, true)] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let (mut scene, _stream) = one_out_under(&storage, &arena, true);
        scene.volume.take_terminals_at_close(500_000);
        let held = scene.control.held();
        scene.control.hold(held[0].token);
        let _ = scene.volume.authority_event(Event::Withdraw(cause));
        scene.control.set_quiesce(QuiesceMode::Reset);
        storage.platform.ticks(&[Some(SAMPLE)]);
        let first = scene.volume.close_for_terminals();
        let expected = match waits {
            true => QuiesceProgress::Draining { outstanding: 1 },
            false => QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
        };
        assert_eq!(first, expected, "{cause:?}");
        assert_eq!(scene.control.stopped(), !waits, "{cause:?}");
    }
}

/// ONE-DEADLINE: the armed bound counts from the volume's first close that waited, whichever kind it was and
/// wherever the platform's clock stands. Behind a plain close that waited behind a following read, a close
/// for the terminals 249 ms later waits, and the close 500 ms behind the first asks the driver's stop. The
/// case runs with the platform's clock at 7 s and at 0 at the first close. A bound counted from the first
/// close for the terminals would wait until 749 ms behind the first close.
#[test]
fn an_armed_volume_s_bound_counts_from_a_plain_close_that_waited_behind_a_following_read() {
    for epoch in [SAMPLE, 0] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let (mut scene, _stream) = one_out_under(&storage, &arena, true);
        scene.volume.take_terminals_at_close(500_000);
        let held = scene.control.held();
        scene.control.hold(held[0].token);
        scene.control.set_quiesce(QuiesceMode::Reset);
        let waiting = QuiesceProgress::Draining { outstanding: 1 };
        storage.platform.ticks(&[Some(epoch)]);
        assert_eq!(scene.volume.close(), waiting, "the plain close at {epoch}");
        scene.volume.poll_storage(0, &mut scene.events);
        for behind_us in [249_000, 250_000, 499_999] {
            storage.platform.ticks(&[Some(epoch + behind_us * 1_000)]);
            assert_eq!(
                scene.volume.close_for_terminals(),
                waiting,
                "{behind_us} microseconds behind the first close at {epoch}"
            );
            assert!(!scene.control.stopped(), "{behind_us} at {epoch}");
            scene.volume.poll_storage(0, &mut scene.events);
        }
        storage.platform.ticks(&[Some(epoch + 500_000_000)]);
        assert_eq!(
            scene.volume.close_for_terminals(),
            QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
            "500,000 microseconds behind the first close at {epoch}"
        );
        scene.volume.poll_storage(0, &mut scene.events);
        assert_eq!(scene.volume.release().ok(), Some(Quiesced::DeviceStopped));
    }
}

/// ONE-DEADLINE asks the successor at every close of an armed volume. A close for the terminals waits behind a
/// following read that never returns. The tenure's withdrawal then names a successor, and the next close asks
/// the driver's stop in its call, a plain close as a close for the terminals. A plain close that read no
/// successor would answer `Draining` for the 250 ms of its own wait.
#[test]
fn a_successor_named_between_two_closes_ends_the_wait_at_the_next_close_of_either_kind() {
    use crate::failover::serving::{Cause, Event};
    for plain in [true, false] {
        let storage = storage(4, 4);
        let arena = arena_sized(BUFFERS, FOLLOWING, 4);
        let (mut scene, _stream) = one_out_under(&storage, &arena, true);
        scene.volume.take_terminals_at_close(500_000);
        let held = scene.control.held();
        scene.control.hold(held[0].token);
        scene.control.set_quiesce(QuiesceMode::Reset);
        storage.platform.ticks(&[Some(SAMPLE)]);
        assert_eq!(
            scene.volume.close_for_terminals(),
            QuiesceProgress::Draining { outstanding: 1 },
            "the first close waits"
        );
        assert!(!scene.control.stopped(), "plain {plain}");
        scene.volume.poll_storage(0, &mut scene.events);
        let _ = scene
            .volume
            .authority_event(Event::Withdraw(Cause::LaterTenure));
        storage.platform.ticks(&[Some(SAMPLE + 1_000_000)]);
        let second = match plain {
            true => scene.volume.close(),
            false => scene.volume.close_for_terminals(),
        };
        assert_eq!(
            second,
            QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
            "plain {plain}"
        );
        assert!(scene.control.stopped(), "plain {plain}");
    }
}
