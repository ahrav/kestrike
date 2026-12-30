//! SIDE-BY-SIDE: on a volume whose row joins adjoining commands, a waiting read's commands leave one behind another.
//!
//! The records span four commands of 16,384 bytes, the shortest command that ends the volume's joining, so every
//! command of another read between two of one read's counts. The cases drive the volume as an owner's turn does:
//! terminals, new reads, grants up to four commands a read, then the tick.

use super::super::volume_fixture::OfKind;
use super::attach::Bound;
use super::volume_tests::{
    BUFFER, CHUNK, Record, SESSION, TICK, TestVolume, arena_with_reads, attach_shaped,
    device_granting, place, record, storage_edited,
};
use super::{Grant, ReadEvent, ReadOp, ReadStatus, TickConfig};
use crate::bind::DeviceKind;
use crate::storage::device::sim::SimControl;
use crate::storage::record::RecordConfig;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{AttachShape, BufferArena, IO_UNIT, PoolKind, Storage};

/// The commands of one long record, and the ones a read may hold.
const PARTS: u32 = 4;
/// The device units of one long record.
const UNITS: u64 = (PARTS * BUFFER) as u64 / IO_UNIT as u64;
const FORMAT: RecordConfig = RecordConfig { chunk_len: CHUNK };

/// The `at`-th record of [`PARTS`] commands, each of [`BUFFER`] bytes.
fn long(at: u64) -> Record {
    let bytes = PARTS * BUFFER;
    let format = FORMAT.validate().expect("valid");
    let header = format.layout(0, bytes - IO_UNIT as u32).header_bytes() as u32;
    let long = record(at * UNITS, 0, bytes - header, SESSION, at + 1);
    assert_eq!(
        long.layout.record_len(),
        u64::from(bytes),
        "premise: four whole commands"
    );
    long
}

/// The `at`-th record of one command, behind the room of 24 long ones.
fn short(at: u64) -> Record {
    record(24 * UNITS + at * 4, 0, CHUNK, SESSION, 100 + at)
}

fn storage(read_ops: u32, read_commands: u32) -> Storage<TestPlatform> {
    storage_edited(
        640 * IO_UNIT,
        (read_ops, read_commands, PARTS as u8 - 1),
        FORMAT,
        12 * CHUNK as usize,
        |_| {},
    )
    .expect("valid")
}

/// A volume over `storage` with `tick`'s bounds and a table of eight slots beside the read share.
fn attached<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    tick: TickConfig,
) -> (TestVolume<'s, 'a>, SimControl) {
    let shape = AttachShape {
        table_depth: storage.read_commands as u16 + 8,
        ..AttachShape::EBS
    };
    let device = device_granting(&shape, BUFFER);
    let (mut volume, control) = attach_shaped(storage, arena, &shape, device).expect("attaches");
    volume.tick = tick;
    volume.clear_bound();
    (volume, control)
}

/// Bounds under which one tick submits every command of a case.
const WIDE: TickConfig = TickConfig {
    submit_burst: 96,
    ..TICK
};

/// The reads an owner holds and the commands each has out or granted.
struct Owner {
    live: Vec<(ReadOp, u32)>,
    ended: Vec<ReadStatus>,
    /// The slot of each accepted read command, in the order of the queue.
    queue: Vec<ReadOp>,
}

impl Owner {
    fn new() -> Self {
        Self {
            live: Vec::new(),
            ended: Vec::new(),
            queue: Vec::new(),
        }
    }

    fn read(&mut self, volume: &mut TestVolume<'_, '_>, record: &Record) -> ReadOp {
        let op = volume.read_raw(&record.read, u64::MAX).expect("admitted");
        self.live.push((op, 1));
        op
    }

    /// Asks a command for each part a live read has neither out nor granted.
    fn grant(&mut self, volume: &mut TestVolume<'_, '_>) {
        for (op, asked) in &mut self.live {
            while *asked < PARTS && volume.grant_read(*op) == Ok(Grant::Added) {
                *asked += 1;
            }
        }
    }

    /// The turn's tick; each chunk's buffer returns at once.
    fn tick(&mut self, volume: &mut TestVolume<'_, '_>) {
        let mut out = Vec::with_capacity(64);
        volume.poll_storage_prepared(0, &mut out);
        for event in out {
            match event {
                ReadEvent::Chunk { op, .. } => {
                    let read = self.live.iter_mut().find(|(live, _)| *live == op);
                    read.expect("a live read").1 -= 1;
                }
                ReadEvent::Done { op, status, .. } => {
                    self.live.retain(|(live, _)| *live != op);
                    self.ended.push(status);
                }
            }
        }
        self.take_queue(volume);
    }

    fn take_queue(&mut self, volume: &mut TestVolume<'_, '_>) {
        let (bound, overflow) = volume.bound_tokens();
        assert!(!overflow, "the record of accepted commands has room");
        self.queue
            .extend(bound.iter().filter_map(|(_, owner)| match *owner {
                Bound::Read { slot, generation } => Some(ReadOp { slot, generation }),
                _ => None,
            }));
        volume.clear_bound();
    }

    /// The commands of other reads that stand between the first and the last command of `op`.
    fn between(&self, op: ReadOp) -> usize {
        let own = |queued: &ReadOp| *queued == op;
        let first = self.queue.iter().position(own).expect("a command");
        let last = self.queue.iter().rposition(own).expect("a command");
        (self.queue[first..=last].iter())
            .filter(|queued| !own(queued))
            .count()
    }

    fn commands(&self, op: ReadOp) -> usize {
        self.queue.iter().filter(|queued| **queued == op).count()
    }
}

/// One turn: the device ends the `ends` oldest commands, the owner takes their terminals, `admitted` start, every
/// live read asks for its further commands, and the tick runs.
fn turn(
    owner: &mut Owner,
    (volume, control): (&mut TestVolume<'_, '_>, &SimControl),
    ends: u32,
    admitted: &[&Record],
) -> Vec<ReadOp> {
    control.tick(ends);
    volume.poll_terminals(0, &Vec::with_capacity(64));
    let ops = (admitted.iter()).map(|record| owner.read(volume, record));
    let ops = ops.collect();
    owner.grant(volume);
    owner.tick(volume);
    ops
}

/// Runs turns that end one command each until no read is live.
fn drain(owner: &mut Owner, volume: &mut TestVolume<'_, '_>, control: &SimControl) {
    for _ in 0..1_000 {
        if owner.live.is_empty() {
            return;
        }
        turn(owner, (volume, control), 1, &[]);
    }
    panic!("a read is still live\n{}", control.describe());
}

/// Sixteen long reads that find the share full, with the device ending one command a turn: the order of the queue
/// and, for each read, the commands of other reads between its first and its last.
fn sixteen_behind_a_full_share() -> (Vec<ReadOp>, Vec<usize>) {
    let storage = storage(20, 16);
    let arena = arena_with_reads(80, BUFFER);
    let (mut volume, control) = attached(&storage, &arena, WIDE);
    let records: Vec<Record> = (0..20).map(long).collect();
    for record in &records {
        place(&storage, &control, record);
    }
    let mut owner = Owner::new();
    let standing: Vec<&Record> = records[..4].iter().collect();
    turn(&mut owner, (&mut volume, &control), 0, &standing);
    assert!(volume.share_full(), "premise: four reads hold the share");
    let hits: Vec<&Record> = records[4..].iter().collect();
    let ops = turn(&mut owner, (&mut volume, &control), 0, &hits);
    assert_eq!(volume.waiting.members(), 16, "premise: each hit waits");
    drain(&mut owner, &mut volume, &control);
    assert_eq!(owner.ended, vec![ReadStatus::Complete; 20]);
    assert!(ops.iter().all(|op| owner.commands(*op) == PARTS as usize));
    let between = ops.iter().map(|op| owner.between(*op)).collect();
    (owner.queue.split_off(16), between)
}

/// A waiting pass that gives each slot one command a round puts a part of every other waiting read between two parts
/// of one read, and the volume then charges each part as an operation.
#[test]
fn sixteen_long_reads_behind_a_full_share_each_leave_with_no_other_read_s_command_between_theirs() {
    let (queue, between) = sixteen_behind_a_full_share();
    assert_eq!(between, vec![0; 16], "{queue:?}");
}

/// Sixteen long reads of one turn that find a free share, in slots of their own with a short read behind each: the queue
/// and, for each long read, the commands of other long reads between its first and its last.
fn sixteen_of_one_turn() -> (Vec<ReadOp>, Vec<usize>) {
    let storage = storage(32, 80);
    let arena = arena_with_reads(96, BUFFER);
    let (mut volume, control) = attached(&storage, &arena, WIDE);
    let hits: Vec<Record> = (0..16).map(long).collect();
    let shorts: Vec<Record> = (0..16).map(short).collect();
    for record in hits.iter().chain(&shorts) {
        place(&storage, &control, record);
    }
    let mut owner = Owner::new();
    let batch: Vec<&Record> = hits.iter().zip(&shorts).flat_map(|(a, b)| [a, b]).collect();
    let ops = turn(&mut owner, (&mut volume, &control), 0, &batch);
    assert_eq!(owner.queue.len(), 80, "every command leaves in the turn");
    let long: Vec<ReadOp> = ops.iter().copied().step_by(2).collect();
    owner.queue.retain(|op| long.contains(op));
    let between = long.iter().map(|op| owner.between(*op)).collect();
    let queue = owner.queue.clone();
    drain(&mut owner, &mut volume, &control);
    assert_eq!(owner.ended, vec![ReadStatus::Complete; 32]);
    (queue, between)
}

/// First commands that left as each read of a batch came would stand together, ahead of every read's further ones.
#[test]
fn sixteen_long_reads_of_one_turn_each_leave_with_no_other_long_read_s_command_between_theirs() {
    let (queue, between) = sixteen_of_one_turn();
    assert_eq!(between, vec![0; 16], "{queue:?}");
}

/// A long read that comes to a share with three slots free leaves none of its commands there: it waits for the fourth.
#[test]
fn a_new_long_read_that_finds_three_slots_free_leaves_no_part_ahead_of_the_others() {
    let storage = storage(8, 6);
    let arena = arena_with_reads(80, BUFFER);
    let (mut volume, control) = attached(&storage, &arena, TICK);
    let (hit, shorts) = (long(0), (0..3).map(short).collect::<Vec<_>>());
    for record in shorts.iter().chain([&hit]) {
        place(&storage, &control, record);
    }
    let mut owner = Owner::new();
    let standing: Vec<&Record> = shorts.iter().collect();
    turn(&mut owner, (&mut volume, &control), 0, &standing);
    let op = turn(&mut owner, (&mut volume, &control), 0, &[&hit])[0];
    assert_eq!(owner.commands(op), 0);
    turn(&mut owner, (&mut volume, &control), 1, &[]);
    assert_eq!((owner.commands(op), owner.between(op)), (4, 0));
    drain(&mut owner, &mut volume, &control);
    assert_eq!(owner.ended, vec![ReadStatus::Complete; 4]);
}

/// A local NVMe drive joins nothing, and its waiting reads take one command each in turn.
#[test]
fn on_a_local_nvme_drive_the_waiting_reads_take_their_commands_by_turns() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (queue, between) = sixteen_behind_a_full_share();
    assert!(between.iter().all(|foreign| *foreign > 0), "{between:?}");
    let first: Vec<u32> = queue[..16].iter().map(|op| op.slot).collect();
    assert_eq!(first, (4..20).collect::<Vec<u32>>(), "one command a slot");
}

/// A long read waits until four slots of the share are free, and takes them while a new short read asks for a slot in
/// every turn. A pass that sent the three commands that fit would break the read in two, and one that let the short
/// reads pass would leave it with fewer than four free slots for ever.
#[test]
fn a_long_read_that_finds_three_slots_free_waits_for_the_fourth_and_no_new_read_passes_it() {
    let storage = storage(40, 6);
    let arena = arena_with_reads(80, BUFFER);
    let (mut volume, control) = attached(&storage, &arena, TICK);
    let (hit, shorts) = (long(0), (0..30).map(short).collect::<Vec<_>>());
    for record in shorts.iter().chain([&hit]) {
        place(&storage, &control, record);
    }
    let mut owner = Owner::new();
    let standing: Vec<&Record> = shorts[..6].iter().collect();
    turn(&mut owner, (&mut volume, &control), 0, &standing);
    let op = turn(&mut owner, (&mut volume, &control), 0, &[&hit])[0];
    let mut taken = Vec::new();
    for short in &shorts[6..12] {
        turn(&mut owner, (&mut volume, &control), 1, &[short]);
        taken.push((owner.commands(op), owner.queue.len()));
    }
    assert_eq!(
        taken,
        [(0, 6), (0, 6), (0, 6), (4, 10), (4, 11), (4, 12)],
        "nothing leaves at one, two and three free slots; at four the long read's commands leave together, and \
         behind them the short reads that came meanwhile, one for each slot that comes free"
    );
    assert_eq!(owner.between(op), 0);
    drain(&mut owner, &mut volume, &control);
    assert_eq!(owner.ended, vec![ReadStatus::Complete; 13]);
}

/// The response pool bounds a read as the share does: sent one for each buffer, its commands would leave turns apart.
#[test]
fn a_long_read_that_finds_three_buffers_free_waits_for_the_fourth() {
    let storage = storage(8, 8);
    let arena = arena_with_reads(5, BUFFER);
    let (mut volume, control) = attached(&storage, &arena, TICK);
    let records: Vec<Record> = (0..2).map(long).collect();
    for record in &records {
        place(&storage, &control, record);
    }
    let mut owner = Owner::new();
    turn(&mut owner, (&mut volume, &control), 0, &[&records[0]]);
    let op = turn(&mut owner, (&mut volume, &control), 0, &[&records[1]])[0];
    let mut short = Vec::new();
    while owner.commands(op) == 0 {
        let free = arena.report(PoolKind::ReadResponse).free;
        turn(&mut owner, (&mut volume, &control), 1, &[]);
        short.push((free, owner.commands(op)));
    }
    let last = short.pop();
    assert_eq!(last, Some((4, 4)), "{short:?}");
    assert!(short.contains(&(3, 0)), "{short:?}");
    drain(&mut owner, &mut volume, &control);
    assert_eq!(owner.ended, vec![ReadStatus::Complete; 2]);
}

/// A share, a pool or a burst that holds fewer commands than a long read asks delays the read and does not stop it.
#[test]
fn a_long_read_completes_where_the_share_the_pool_or_the_burst_never_holds_its_four_commands() {
    let burst = |submit_burst| TickConfig {
        submit_burst,
        ..TICK
    };
    for (share, buffers, burst) in [
        (2, 80, TICK),
        (8, 3, TICK),
        (8, 80, burst(3)),
        (1, 80, TICK),
    ] {
        let storage = storage(8, share);
        let arena = arena_with_reads(buffers, BUFFER);
        let (mut volume, control) = attached(&storage, &arena, burst);
        let (hit, first) = (long(0), short(0));
        place(&storage, &control, &hit);
        place(&storage, &control, &first);
        let mut owner = Owner::new();
        turn(&mut owner, (&mut volume, &control), 0, &[&first]);
        turn(&mut owner, (&mut volume, &control), 0, &[&hit]);
        drain(&mut owner, &mut volume, &control);
        assert_eq!(
            owner.ended,
            vec![ReadStatus::Complete; 2],
            "a share of {share}, {buffers} buffers, a burst of {}",
            burst.submit_burst
        );
    }
}

/// A burst with room for one long read and two commands of the next sends the first whole and leaves the second to
/// the next tick.
#[test]
fn a_burst_that_ends_inside_a_long_read_leaves_it_whole_to_the_next_tick() {
    let storage = storage(8, 8);
    let arena = arena_with_reads(80, BUFFER);
    let burst = TickConfig {
        submit_burst: 6,
        ..TICK
    };
    let (mut volume, control) = attached(&storage, &arena, burst);
    let records: Vec<Record> = (0..4).map(long).collect();
    for record in &records {
        place(&storage, &control, record);
    }
    let mut owner = Owner::new();
    let standing: Vec<&Record> = records[..2].iter().collect();
    turn(&mut owner, (&mut volume, &control), 0, &standing);
    let hits = [&records[2], &records[3]];
    let ops = turn(&mut owner, (&mut volume, &control), 0, &hits);
    let count = |owner: &Owner| ops.iter().map(|op| owner.commands(*op)).collect::<Vec<_>>();
    turn(&mut owner, (&mut volume, &control), 8, &[]);
    assert_eq!(count(&owner), [4, 0]);
    turn(&mut owner, (&mut volume, &control), 0, &[]);
    assert_eq!(count(&owner), [4, 4]);
    drain(&mut owner, &mut volume, &control);
    assert_eq!(owner.ended, vec![ReadStatus::Complete; 4]);
}
