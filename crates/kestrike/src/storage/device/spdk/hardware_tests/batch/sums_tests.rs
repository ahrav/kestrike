//! The slots of [`Slotted`] over operations that end their requests in another order than they started them, the sums a hit takes by its key and version, the failed read step that [`Slotted`] and [`Summed`] hand on, and the events of a step that [`Summed`] folds.

use std::cell::RefCell;
use std::num::NonZeroUsize;

use super::super::cell::ops::{Class, Local, Op, Ops, Outcome, Request, content, key_bytes};
use super::super::cell::owner::{Cut, Storages, open, stop, zero};
use super::super::cell::sim::Sim;
use super::super::cell::timed::{self, Bounds, Ends, Mode, Sample};
use super::requests::{Row, fills, hits, work};
use super::sums::{Room, Slot, Slotted, Summed, Sums};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Captured, Patience, Rig, RigVolume};
use crate::storage::{Crc32c, ReadEvent, ReadOp, ReadStatus, ServingAuthority, Storage};

/// Operations that take every start in flight and end the requests of one settle from the last started to the first. A fill of a key that is 4 above a multiple of 5 ends in error, and every other fill acknowledged.
#[derive(Default)]
struct Reversed {
    flights: Vec<(u64, Request)>,
}

impl Ops for Reversed {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.flights.push((id, request));
        None
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        while let Some((id, request)) = self.flights.pop() {
            let outcome = match request.key % 5 {
                4 => Outcome::Error,
                _ => Outcome::Acked,
            };
            ended.push((id, outcome));
        }
    }
}

const CLASSES: [Class; 2] = [
    Class {
        metadata: 8,
        body: 100,
    },
    Class {
        metadata: 0,
        body: 7,
    },
];

fn fill(key: u64) -> Request {
    Request {
        op: Op::Fill,
        key,
        version: 1,
        class: (key % 2) as usize,
    }
}

fn slot(key: u64) -> Option<Slot> {
    let bytes = CLASSES[(key % 2) as usize].staged() as u64;
    (key % 5 != 4).then_some(Slot {
        key,
        bytes,
        sum: None,
    })
}

/// Operations that end every request at its start: a fill of an even key acknowledged, and of an odd key refused.
struct AtStart;

impl Ops for AtStart {
    fn start(&mut self, _: u64, request: Request) -> Option<Outcome> {
        Some(match request.key % 2 {
            0 => Outcome::Acked,
            _ => Outcome::Refused,
        })
    }

    fn settle(&mut self, _: &mut Vec<(u64, Outcome)>) {}
}

/// A request that ends at its start leaves its slot as one that ends at a settle does: an acknowledged fill its key and record length, and any other end an empty place.
#[test]
fn a_request_that_ends_at_its_start_leaves_its_slot() {
    let sums = RefCell::new(Sums::new());
    let mut ops = Slotted::over(AtStart, &sums, &CLASSES);
    assert_eq!(ops.start(100, fill(0)), Some(Outcome::Acked));
    assert_eq!(ops.start(101, fill(3)), Some(Outcome::Refused));
    assert_eq!(ops.start(102, fill(2)), Some(Outcome::Acked));
    assert_eq!(ops.slots(), [slot(0), None, slot(2)]);
    let mut ended = Vec::new();
    ops.settle(&mut ended);
    assert!(ended.is_empty());
    assert_eq!(ops.slots(), [slot(0), None, slot(2)]);
}

/// A slot is its request's place among the starts: requests that end from the last started to the first leave each acknowledged fill's key and record length at its own place, a request that ended otherwise leaves its place empty, and an entry that an earlier settle left in `ended` stays.
#[test]
fn a_slot_is_its_request_s_place_among_the_starts_whatever_the_order_of_the_ends() {
    let sums = RefCell::new(Sums::new());
    let mut ops = Slotted::over(Reversed::default(), &sums, &CLASSES);
    for key in 0..6 {
        assert_eq!(ops.start(100 + key, fill(key)), None);
    }
    let mut ended = vec![(7, Outcome::Hit)];
    ops.settle(&mut ended);
    let ids: Vec<u64> = ended.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, [7, 105, 104, 103, 102, 101, 100]);
    assert_eq!(ops.slots(), (0..6).map(slot).collect::<Vec<_>>());
    assert_eq!(work(ops.slots()), None, "the fill of key 4 ended in error");
}

/// Operations that take every start in flight and end the gets of one settle in the order `ends` gives their keys, each with the outcome beside its key.
struct Ended {
    flights: Vec<(u64, Request)>,
    ends: Vec<(u64, Outcome)>,
}

impl Ops for Ended {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.flights.push((id, request));
        None
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        for (key, outcome) in self.ends.drain(..) {
            let at = (self.flights.iter()).position(|(_, request)| request.key == key);
            let (id, _) = self.flights.remove(at.expect("a get in flight"));
            ended.push((id, outcome));
        }
    }
}

fn read(slot: u32) -> ReadOp {
    ReadOp {
        slot,
        generation: 1,
    }
}

fn get(key: u64) -> Request {
    Request {
        op: Op::Get,
        key,
        version: 1,
        class: 0,
    }
}

/// The slot of a hit that returned `bytes`.
fn hit(key: u64, bytes: &[u8]) -> Option<Slot> {
    Some(Slot {
        key,
        bytes: bytes.len() as u64,
        sum: Some(Crc32c::detect().checksum(bytes)),
    })
}

/// The slots of gets of `keys`, started in that order over `sums` and settled together with the outcome `ends` gives each key.
fn settled(sums: &RefCell<Sums>, keys: &[u64], ends: &[(u64, Outcome)]) -> Vec<Option<Slot>> {
    let ops = Ended {
        flights: Vec::new(),
        ends: ends.to_vec(),
    };
    let mut ops = Slotted::over(ops, sums, &CLASSES);
    for (id, &key) in keys.iter().enumerate() {
        assert_eq!(ops.start(id as u64, get(key)), None);
    }
    ops.settle(&mut Vec::new());
    ops.slots().to_vec()
}

/// A get's slot holds the count and the checksum of the bytes of a complete read of its key, whatever the order in which the reads end and the gets settle. Four reads of three keys run with their chunks interleaved and end from the last started to the first, and the gets settle in another order than the reads ended: each hit's slot holds its key's bytes, and a get that ends in error leaves its place empty and the sum of its key standing.
#[test]
fn a_get_s_slot_holds_the_sum_of_its_own_read_whatever_the_order_of_the_ends() {
    let sums = RefCell::new(Sums::new());
    {
        let mut fed = sums.borrow_mut();
        fed.chunk(read(0), (key_bytes(3), 1), b"three");
        fed.chunk(read(1), (key_bytes(5), 1), b"fi");
        fed.chunk(read(2), (key_bytes(3), 1), b"three");
        fed.chunk(read(1), (key_bytes(5), 1), b"ve");
        fed.chunk(read(0), (key_bytes(3), 1), b" whole");
        fed.chunk(read(2), (key_bytes(3), 1), b" whole");
        fed.chunk(read(3), (key_bytes(9), 1), b"nine");
        for ended in [4, 3, 2, 1, 0] {
            fed.done(read(ended), ReadStatus::Complete);
        }
    }
    let (asked, error) = (Outcome::Hit, Outcome::Error);
    let ends = [(5, asked), (9, error), (3, asked), (3, asked)];
    let slots = [
        hit(3, b"three whole"),
        hit(5, b"five"),
        None,
        hit(3, b"three whole"),
    ];
    assert_eq!(settled(&sums, &[3, 5, 9, 3], &ends), slots);
    let nine = Crc32c::detect().checksum(b"nine");
    assert_eq!(sums.borrow_mut().taken(9, 1), Some((4, nine)));
    assert_eq!(
        sums.borrow_mut().taken(3, 1),
        None,
        "each sum is taken once"
    );
    assert_eq!(sums.borrow_mut().taken(5, 1), None);
}

/// The sum of a read that ended otherwise than complete is dropped, so a hit of its key takes the sum of a complete read. Two reads of key 3 run: the first returns a prefix of the record and fails at the device, and the second returns the record whole. Whichever of the two gets ends in error, its place is empty, and the hit's slot holds the count and the checksum of the whole record.
#[test]
fn a_read_that_fails_behind_a_prefix_leaves_its_sum_to_no_hit_of_its_key() {
    for ends in [
        [Outcome::Error, Outcome::Hit],
        [Outcome::Hit, Outcome::Error],
    ] {
        let sums = RefCell::new(Sums::new());
        {
            let mut fed = sums.borrow_mut();
            fed.chunk(read(0), (key_bytes(3), 1), b"thr");
            fed.chunk(read(1), (key_bytes(3), 1), b"three");
            fed.done(read(0), ReadStatus::DeviceError);
            fed.chunk(read(1), (key_bytes(3), 1), b" whole");
            fed.done(read(1), ReadStatus::Complete);
        }
        let whole = hit(3, b"three whole");
        let slots = ends.map(|outcome| whole.filter(|_| outcome == Outcome::Hit));
        let ends = ends.map(|outcome| (3, outcome));
        assert_eq!(settled(&sums, &[3, 3], &ends), slots, "{ends:?}");
        let left = sums.borrow_mut().taken(3, 1);
        assert_eq!(left, None, "{ends:?}: the prefix's sum is dropped");
    }
}

/// A hit takes the sum of a read at its own version alone. A complete read of key 3 returned the record of version 2: the slot of a get of version 1 that ends hit stays empty, so its batch has no digest, and the sum stands for a get of version 2.
#[test]
fn a_hit_takes_the_sum_of_a_read_at_its_own_version_alone() {
    let sums = RefCell::new(Sums::new());
    {
        let mut fed = sums.borrow_mut();
        fed.chunk(read(0), (key_bytes(3), 2), b"second");
        fed.done(read(0), ReadStatus::Complete);
    }
    let slots = settled(&sums, &[3], &[(3, Outcome::Hit)]);
    assert_eq!(slots, [None]);
    assert_eq!(work(&slots), None);
    let second = Crc32c::detect().checksum(b"second");
    assert_eq!(sums.borrow_mut().taken(3, 2), Some((6, second)));
}

/// Runs `rows` over `ops` in the timed loop's closed mode with `slots` requests in flight, under a clock that ticks at each reading, and hands each ended request's key to `ended`.
fn looped(
    ops: &mut impl Ops,
    rows: &[timed::Row],
    slots: usize,
    ended: &mut Vec<u64>,
) -> Result<u64, Cut> {
    looped_in(ops, (rows, CLASSES.as_slice()), slots, ended)
}

/// [`looped`] over rows whose requests name their classes in `classes`.
fn looped_in(
    ops: &mut impl Ops,
    rows: (&[timed::Row], &[Class]),
    slots: usize,
    ended: &mut Vec<u64>,
) -> Result<u64, Cut> {
    let bounds = Bounds {
        concurrency: NonZeroUsize::new(slots).unwrap(),
        cut_us: u64::MAX,
        cut: "limit",
        phase: "fill",
        filling: false,
        ends: Ends::AtPoll,
    };
    let mut now = 0u64;
    let mut clock = || {
        now += 1;
        Some(now)
    };
    let mut take = |sample: Sample| {
        ended.push(sample.key);
        Ok(())
    };
    timed::run(ops, &mut clock, rows, Mode::Closed, bounds, &mut take)
}

fn rows_of(keys: &[u64]) -> Vec<timed::Row> {
    let row = |&key| timed::Row {
        offset_us: None,
        request: fill(key),
    };
    keys.iter().map(row).collect()
}

/// Through the timed loop's closed mode, four requests are in flight together and each turn's four end from the last started to the first, and the digest is the digest of the rows in their own order. The slots and the flights stand in a room reserved for the ten starts and the four flights, and neither moves from it nor passes it: both vectors stand behind the loop where they were reserved, with every slot inside the room's count.
#[test]
fn the_digest_of_requests_that_end_out_of_order_is_the_digest_of_the_rows_in_order() {
    let keys = [0u64, 1, 2, 3, 5, 6, 7, 8, 10, 11];
    let Ok(room) = Room::reserved(keys.len(), 4) else {
        panic!("room for ten starts");
    };
    let Room {
        sums,
        slots,
        flights,
    } = room;
    let (held, room) = (
        (slots.as_ptr(), flights.as_ptr()),
        (slots.capacity(), flights.capacity()),
    );
    assert!(room.0 >= keys.len() && room.1 >= 4, "{room:?}");
    let mut ops = Slotted::roomed(Reversed::default(), &sums, &CLASSES, (slots, flights));
    let mut ended = Vec::new();
    let ran = looped(&mut ops, &rows_of(&keys), 4, &mut ended);
    assert!(ran.is_ok(), "{ran:?}");
    assert_eq!(ops.stands(), held, "both stand where they were reserved");
    assert!(ops.slots().len() <= room.0, "the slots pass their room");
    assert_eq!(
        ended,
        [3, 2, 1, 0, 8, 7, 6, 5, 11, 10],
        "four in flight, ended in reverse"
    );
    let in_order: Vec<Option<Slot>> = keys.iter().map(|&key| slot(key)).collect();
    assert_eq!(ops.slots(), in_order);
    assert_eq!(work(ops.slots()), work(&in_order));
    assert!(work(&in_order).is_some());
    let mut swapped = in_order.clone();
    swapped.swap(0, 1);
    assert_ne!(
        work(&swapped),
        work(&in_order),
        "the digest holds the order of the rows"
    );
}

/// Operations whose read step failed. A start stays in flight until the next settle, which ends it acknowledged.
#[derive(Default)]
struct Unread {
    flights: Vec<u64>,
}

impl Ops for Unread {
    fn start(&mut self, id: u64, _: Request) -> Option<Outcome> {
        self.flights.push(id);
        None
    }

    fn failed(&self) -> Option<String> {
        Some("the window closed".to_owned())
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let acked = self.flights.drain(..).map(|id| (id, Outcome::Acked));
        ended.extend(acked);
    }
}

/// [`Slotted`] hands the failure of a read step of its operations on, so the timed loop cuts the stretch with it ahead of the settle that would end the request in flight, whose place stays empty.
#[test]
fn a_failed_read_step_of_the_operations_cuts_the_loop_through_the_slots() {
    let sums = RefCell::new(Sums::new());
    let mut ops = Slotted::over(Unread::default(), &sums, &CLASSES);
    let ran = looped(&mut ops, &rows_of(&[0]), 1, &mut Vec::new());
    assert_eq!(ran, Err(Cut::new("read-step the window closed")));
    assert_eq!(ops.slots(), [None]);
}

/// The simulated rig with a read step that failed: every other call goes on to the rig.
struct Failed<'a>(Sim<'a>);

impl<'a> Rig<'a> for Failed<'a> {
    type Disk = <Sim<'a> as Rig<'a>>::Disk;

    const PATIENCE: Patience = <Sim<'a> as Rig<'a>>::PATIENCE;

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.0.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        self.0.step(volume, out);
    }

    fn read_failure(&self) -> Option<String> {
        Some("the window closed".to_owned())
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Captured) {
        self.0.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.0.close(volume);
    }
}

/// [`Summed`] hands the failure of a read step of its rig on, which the cell's operations read at each poll.
#[test]
fn a_failed_read_step_of_the_rig_reads_through_the_sums() {
    let shape = super::run_tests::shape(8);
    let arena = shape.arena(TestPlatform::heap(4096));
    let sums = RefCell::new(Sums::new());
    let mut whole = Sim::shaped(&arena, &shape);
    assert_eq!(Summed::over(&mut whole, &sums).read_failure(), None);
    let mut failed = Failed(whole);
    let summed = Summed::over(&mut failed, &sums);
    assert_eq!(summed.read_failure().as_deref(), Some("the window closed"));
}

/// A rig whose step is two steps of the rig it wraps into one output, so the second step finds the first step's events there. Every other call goes on to the rig.
struct Twice<R>(R);

impl<'a, R: Rig<'a>> Rig<'a> for Twice<R> {
    type Disk = R::Disk;

    const PATIENCE: Patience = R::PATIENCE;

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.0.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        self.0.step(volume, out);
        self.0.step(volume, out);
    }

    fn read_failure(&self) -> Option<String> {
        self.0.read_failure()
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Captured) {
        self.0.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.0.close(volume);
    }
}

/// [`Summed`] folds the events of its own step alone where the output holds the events of an earlier step. Each poll of the cell's operations is two steps of the summed rig into one output here, and the chunks of a long record arrive over many steps. Each fill's slot still holds the record length of its class, and each get's slot the count and the checksum of the pattern's bytes.
#[test]
fn a_step_folds_its_own_events_alone_where_the_output_holds_an_earlier_step_s() {
    let batch = super::run_tests::batch(Row::Hit, 7, (6, 12), 2);
    let (shape, pattern) = (&batch.shape, &batch.pattern);
    let (seed, classes) = (pattern.seed, shape.classes.as_slice());
    let scratch = super::run_tests::Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, shape);
    let mut admit = || -> Result<(), Cut> { Ok(()) };
    zero(&mut sim, scratch.path(), shape, &mut admit).unwrap();
    let storages = Storages::default();
    let (_, tenure) = open(&mut sim, scratch.path(), shape, &storages, &mut admit);
    let mut tenure = tenure.expect("a cold open");
    let mut rows = fills(pattern, batch.fills).unwrap();
    rows.extend(hits(pattern, batch.fills, batch.hits).unwrap());
    let sums = RefCell::new(Sums::new());
    let mut twice = Twice(Summed::over(&mut sim, &sums));
    let local = Local::new(&mut twice, &mut tenure, seed, classes).expect("a reader");
    let mut ops = Slotted::over(local, &sums, classes);
    let mut ended = Vec::new();
    let ran = looped_in(&mut ops, (&rows, classes), 2, &mut ended);
    assert!(ran.is_ok(), "{ran:?}");
    let crc = Crc32c::detect();
    let moved = |row: &timed::Row| {
        let (key, class) = (row.request.key, classes[row.request.class]);
        let bytes = content(seed, key, 1, class.metadata + class.body);
        let sum = (row.request.op == Op::Get).then(|| crc.checksum(&bytes));
        Some(Slot {
            key,
            bytes: bytes.len() as u64,
            sum,
        })
    };
    let asked: Vec<Option<Slot>> = rows.iter().map(moved).collect();
    assert_eq!(ops.slots(), asked);
    assert!(
        rows.iter()
            .any(|row| classes[row.request.class].body > 100_000)
    );
    drop(ops);
    stop(&mut sim, tenure).unwrap();
}

/// A rig over the rig `R` in which the first read to return a chunk ends in a device error behind that chunk, as a read does whose later command fails at the device. It hands that chunk on, keeps each later chunk of the read from its caller, and hands the read's end on with the status [`ReadStatus::DeviceError`]. The read itself runs whole on the volume, so the volume serves the reads behind it. Every other event and every other call goes on as `R` gives it.
struct Severed<R> {
    rig: R,
    /// The read that fails, and the count of the bytes of its one chunk that went on.
    failed: Option<(ReadOp, u64)>,
    /// Whether the failed read's end went on.
    ended: bool,
}

impl<'a, R: Rig<'a>> Rig<'a> for Severed<R> {
    type Disk = R::Disk;

    const PATIENCE: Patience = R::PATIENCE;

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.rig.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        let from = out.len();
        self.rig.step(volume, out);
        for event in out.split_off(from) {
            let failed = self.failed.map(|(op, _)| op);
            match event {
                ReadEvent::Chunk { op, chunk, .. } if failed == Some(op) => {
                    drop(chunk);
                    // The operations grant a read one command for each chunk they see, so this rig grants in their place for a chunk it keeps from them.
                    let _ = volume.grant_read(op);
                }
                ReadEvent::Done { op, info, .. } if failed == Some(op) => {
                    self.ended = true;
                    out.push(ReadEvent::Done {
                        op,
                        info,
                        status: ReadStatus::DeviceError,
                    });
                }
                event => {
                    if let (ReadEvent::Chunk { op, chunk, .. }, None) = (&event, failed) {
                        self.failed = Some((*op, chunk.bytes().len() as u64));
                    }
                    out.push(event);
                }
            }
        }
    }

    fn read_failure(&self) -> Option<String> {
        self.rig.read_failure()
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Captured) {
        self.rig.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.rig.close(volume);
    }
}

/// [`Summed`] hands the status of a read's end on to the sums with the read's chunks, so a read that a step ends otherwise than complete leaves its sum to no hit of its key. Over the simulated rig, two gets of the key of a long record run one behind the other: the first get's read returns one chunk and ends in a device error, and the second's returns the record whole. The first get's place stays empty, the second's slot holds the count and the checksum of the whole record, and no sum of the key is left.
#[test]
fn a_read_that_a_step_ends_in_a_device_error_leaves_its_chunk_to_no_hit_of_its_key() {
    let batch = super::run_tests::batch(Row::Hit, 7, (6, 12), 1);
    let (shape, pattern) = (&batch.shape, &batch.pattern);
    let (seed, classes) = (pattern.seed, shape.classes.as_slice());
    let long = |key: &u64| classes[pattern.class(*key)].body > 100_000;
    let key = (0..batch.fills)
        .find(long)
        .expect("a key of the long class");
    let scratch = super::run_tests::Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, shape);
    let mut admit = || -> Result<(), Cut> { Ok(()) };
    zero(&mut sim, scratch.path(), shape, &mut admit).unwrap();
    let storages = Storages::default();
    let (_, tenure) = open(&mut sim, scratch.path(), shape, &storages, &mut admit);
    let mut tenure = tenure.expect("a cold open");
    let mut rows = fills(pattern, batch.fills).unwrap();
    let request = Request {
        class: pattern.class(key),
        ..get(key)
    };
    let row = timed::Row {
        offset_us: None,
        request,
    };
    rows.extend([row, row]);
    let sums = RefCell::new(Sums::new());
    let mut severed = Severed {
        rig: sim,
        failed: None,
        ended: false,
    };
    let mut summed = Summed::over(&mut severed, &sums);
    let local = Local::new(&mut summed, &mut tenure, seed, classes).expect("a reader");
    let mut ops = Slotted::over(local, &sums, classes);
    let ran = looped_in(&mut ops, (&rows, classes), 1, &mut Vec::new());
    assert!(ran.is_ok(), "{ran:?}");
    let class = classes[pattern.class(key)];
    let whole = content(seed, key, 1, class.metadata + class.body);
    let gets = &ops.slots()[batch.fills as usize..];
    assert_eq!(gets, [None, hit(key, &whole)]);
    let left = sums.borrow_mut().taken(key, 1);
    assert_eq!(left, None, "the chunk's sum is dropped");
    drop(ops);
    let (_, chunk) = severed.failed.expect("a read that failed");
    assert!(severed.ended, "the failed read's end went on");
    assert!(0 < chunk && chunk < whole.len() as u64, "{chunk}");
    stop(&mut severed.rig, tenure).unwrap();
}
