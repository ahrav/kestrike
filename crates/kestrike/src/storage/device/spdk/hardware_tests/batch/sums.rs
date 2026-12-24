//! The bytes a get returned, kept as a checksum in the slot of the request that asked for them.
//!
//! [`Summed`] is a rig that hands every call on to the rig it wraps and, behind each step, folds each read chunk into the running CRC-32C of the chunk's read operation. [`Slotted`] is operations that hand every call on to the operations they wrap, note each request's slot at its start and, at its end, at the start or at a settle, move what the request moved into that slot where the request ended acknowledged or hit with its work in hand. A slot is the request's place among the starts, so its value is the same for every order in which the requests end, and the gets run together up to the batch's concurrency.
//!
//! A hit takes the sum of a complete read of its key at its version. The cell's operations pair a read with its request in private, so the sums know a read by its key and its version alone, and a hit's sum is its own read's on two premises that this module holds in code. The gets of one stretch ask one version: [`Slotted`] ends a get that asks another at its start, in error. And every complete read belongs to a request of the stretch: a request that ends acknowledged or hit with no work for its slot is handed on as an error, which cuts the loop ahead of its next start, and [`Slotted::digest`] gives no digest where a complete sum stands that no request took.

use std::cell::RefCell;

use super::super::cell::ops::{Class, Op, Ops, Outcome, Request, key_bytes};
use super::super::cell::owner::Cut;
use super::requests::{room, work};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::record::RunningCrc;
use crate::storage::warm_cycle::{Captured, Patience, Rig, RigVolume};
use crate::storage::{Crc32c, ReadEvent, ReadOp, ReadStatus, ServingAuthority, Storage};

/// What one ended request adds to the work line: its key, the bytes it moved and, for a get, the CRC-32C of the bytes it returned. A fill's bytes are the record length of its class, the metadata and the body that the acknowledged fill staged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Slot {
    pub(super) key: u64,
    pub(super) bytes: u64,
    pub(super) sum: Option<u32>,
}

struct Sum {
    key: [u8; 32],
    version: u64,
    bytes: u64,
    crc: RunningCrc,
}

/// The checksums of the reads in flight, by read operation, and of the complete reads whose `Done` arrived ahead of their request's settle, in the order of their ends.
pub(super) struct Sums {
    crc: Crc32c,
    running: Vec<(ReadOp, Sum)>,
    ended: Vec<Sum>,
}

impl Sums {
    pub(super) fn new() -> Self {
        Self {
            crc: Crc32c::detect(),
            running: Vec::new(),
            ended: Vec::new(),
        }
    }

    /// Sums with room for `reads` reads in flight together, or the cut `memory` where a reservation is refused.
    fn reserved(reads: usize) -> Result<Self, Cut> {
        let reads = reads as u64;
        Ok(Self {
            crc: Crc32c::detect(),
            running: room(reads)?,
            ended: room(reads)?,
        })
    }

    /// `fed` folds each chunk of `events` into the sum of its read operation, under the key and the version of the chunk's verified header, and ends a read's sum at its `Done`.
    fn fed(&mut self, events: &[ReadEvent<'_>]) {
        for event in events {
            match event {
                ReadEvent::Chunk {
                    op, info, chunk, ..
                } => {
                    let identity = info.identity();
                    self.chunk(*op, (identity.key, identity.version), chunk.bytes());
                }
                ReadEvent::Done { op, status, .. } => self.done(*op, *status),
            }
        }
    }

    /// Folds `bytes` into the running sum of the read `op`, which returns the record of `key` at `version`.
    pub(super) fn chunk(&mut self, op: ReadOp, (key, version): ([u8; 32], u64), bytes: &[u8]) {
        let held = self.running.iter().position(|(read, _)| *read == op);
        let at = held.unwrap_or_else(|| {
            let sum = Sum {
                key,
                version,
                bytes: 0,
                crc: self.crc.start(),
            };
            self.running.push((op, sum));
            self.running.len() - 1
        });
        let sum = &mut self.running[at].1;
        sum.crc.update(bytes);
        sum.bytes += bytes.len() as u64;
    }

    /// Ends the sum of the read `op`. The sum of a read that ended [`ReadStatus::Complete`] is kept for a hit of its key and version. The sum of every other read is dropped with the chunks it returned: the cell's operations call a hit only a complete read.
    pub(super) fn done(&mut self, op: ReadOp, status: ReadStatus) {
        let held = self.running.iter().position(|(read, _)| *read == op);
        let read = held.map(|at| self.running.swap_remove(at).1);
        self.ended
            .extend(read.filter(|_| status == ReadStatus::Complete));
    }

    /// The count and the checksum of the first complete read of `key` at `version` that ended, taken once, whatever the order in which the reads ended. The sums know a read by its key and its version, so the sum is the request's own read's on the two premises [`Slotted`] holds: the gets of a stretch ask one version, and each complete read belongs to a request of the stretch. Under them every complete read of the key in the pool returned the record the request asks, so either read's sum is the request's.
    ///
    /// Where no complete read of `key` stands at `version`, the first complete read of the key at another version is dropped and `None` returned: under the premises that read is the request's own, which returned another record than the request asks, and its sum serves no request.
    pub(super) fn taken(&mut self, key: u64, version: u64) -> Option<(u64, u32)> {
        let key = key_bytes(key);
        let asked = |sum: &Sum| sum.key == key && sum.version == version;
        let own = self.ended.iter().position(asked);
        let at = own.or_else(|| self.ended.iter().position(|sum| sum.key == key))?;
        let sum = self.ended.remove(at);
        own.map(|_| (sum.bytes, sum.crc.finish()))
    }

    /// Whether a complete read's sum stands that no request took.
    pub(super) fn untaken(&self) -> bool {
        !self.ended.is_empty()
    }

    /// The count of the reads whose sums run: each returned a chunk and has not ended. A read's end takes its sum out of them whatever its status.
    pub(super) fn running(&self) -> usize {
        self.running.len()
    }
}

/// A rig that hands every call on to `rig` and feeds the read events of each step to `sums`.
pub(super) struct Summed<'r, R> {
    rig: &'r mut R,
    sums: &'r RefCell<Sums>,
}

impl<'r, R> Summed<'r, R> {
    pub(super) fn over(rig: &'r mut R, sums: &'r RefCell<Sums>) -> Self {
        Self { rig, sums }
    }
}

impl<'a, R: Rig<'a>> Rig<'a> for Summed<'_, R> {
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
        self.sums.borrow_mut().fed(&out[from..]);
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

/// A request in flight: its id, its slot and the request.
pub(super) type Flight = (u64, usize, Request);

/// Why a request that [`Slotted`] handed on as an error left its place empty. A place is also empty for a request in flight and for one that ended otherwise than acknowledged or hit; those the loop's own cut names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unworked {
    /// A get ended hit and no complete read of its key at its version left a sum.
    Sum,
    /// A fill was acknowledged in a class that the stretch's classes do not hold.
    Class,
    /// A get asks another version than the stretch's first get, and was not started.
    Version,
}

impl Unworked {
    /// The words of the cause, which the runner's cut holds behind the request's operation and key.
    pub(super) fn words(self) -> &'static str {
        match self {
            Self::Sum => "hit with no sum of a complete read at its version",
            Self::Class => "acknowledged in a class the stretch does not hold",
            Self::Version => "asks another version than the stretch's first get",
        }
    }
}

/// The room of one stretch's requests: the sums of its reads, the slots of its starts and its flights. A run reserves it ahead of the stretch's open, so a reservation that is refused cuts the run with no tenure standing, and the requests allocate none of it as they start and end.
pub(super) struct Room {
    pub(super) sums: RefCell<Sums>,
    pub(super) slots: Vec<Option<Slot>>,
    pub(super) flights: Vec<Flight>,
}

impl Room {
    /// Room for `starts` requests, of which `flights` are in flight together, and for their reads' sums, or the cut `memory` where a reservation is refused.
    pub(super) fn reserved(starts: usize, flights: usize) -> Result<Self, Cut> {
        Ok(Self {
            sums: RefCell::new(Sums::reserved(flights)?),
            slots: room(starts as u64)?,
            flights: room(flights as u64)?,
        })
    }
}

/// Operations that hand every call on to `ops`. `slots` holds one place for each start, in the order of the starts. A place holds `Some` once its request ended with its work in hand: an acknowledged fill whose class `classes` holds, or a hit with the sum of a complete read of its key at its version. Every other place holds `None`: a request in flight, a request that ended otherwise, and an acknowledged fill or a hit whose work is missing.
///
/// A get that ends hit, or a fill that ends acknowledged, with no work for its place is handed on as [`Outcome::Error`], from `start` and from `settle`, so the loop's taker cuts the stretch ahead of the next start. `asked` is the version of the stretch's first get: a get that asks another version ends at its start in error, with its place empty and `ops` not called for it. `unworked` keeps the first request that was handed on so, with its cause, which the loop's outcome has no word for.
pub(super) struct Slotted<'o, O> {
    ops: O,
    sums: &'o RefCell<Sums>,
    classes: &'o [Class],
    flights: Vec<Flight>,
    slots: Vec<Option<Slot>>,
    asked: Option<u64>,
    unworked: Option<(Request, Unworked)>,
}

impl<'o, O: Ops> Slotted<'o, O> {
    /// `sums` is the value that the rig under `ops` feeds, and `classes` the classes `ops` reads a request's class in.
    pub(super) fn over(ops: O, sums: &'o RefCell<Sums>, classes: &'o [Class]) -> Self {
        Self::roomed(ops, sums, classes, (Vec::new(), Vec::new()))
    }

    /// [`Slotted::over`] with the slots and the flights of a [`Room`], whose `sums` the rig under `ops` feeds.
    pub(super) fn roomed(
        ops: O,
        sums: &'o RefCell<Sums>,
        classes: &'o [Class],
        (slots, flights): (Vec<Option<Slot>>, Vec<Flight>),
    ) -> Self {
        Self {
            ops,
            sums,
            classes,
            flights,
            slots,
            asked: None,
            unworked: None,
        }
    }

    /// The first request that was handed on as an error with its place empty, and why its place is empty. It is `None` where every error the loop took was the wrapped operations' own.
    pub(super) fn unworked(&self) -> Option<(Request, Unworked)> {
        self.unworked
    }

    /// The slots of every request started so far, in the order of the starts.
    pub(super) fn slots(&self) -> &[Option<Slot>] {
        &self.slots
    }

    /// The digest of a stretch of `count` requests, by [`work`] over their slots in the order of the starts. It is `None` where another count of requests started, where a place is empty, and where a complete read's sum stands that no request took: such a read belongs to no request of the stretch, so the stretch's sums are not known to be its requests' own.
    pub(super) fn digest(&self, count: usize) -> Option<u32> {
        let whole = self.slots.len() == count && !self.sums.borrow().untaken();
        whole.then(|| work(&self.slots)).flatten()
    }

    /// Where the slots and the flights stand in memory, for a case that holds both to the room they were given.
    pub(super) fn stands(&self) -> (*const Option<Slot>, *const Flight) {
        (self.slots.as_ptr(), self.flights.as_ptr())
    }

    fn moved(&mut self, request: Request, outcome: Outcome) -> Option<Slot> {
        let key = request.key;
        match (request.op, outcome) {
            (Op::Get, Outcome::Hit) => {
                let (bytes, sum) = self.sums.borrow_mut().taken(key, request.version)?;
                Some(Slot {
                    key,
                    bytes,
                    sum: Some(sum),
                })
            }
            (Op::Fill, Outcome::Acked) => {
                let bytes = self.classes.get(request.class)?.staged() as u64;
                Some(Slot {
                    key,
                    bytes,
                    sum: None,
                })
            }
            _ => None,
        }
    }

    /// Moves what `request` moved into `slot` at its end `outcome`, and returns the outcome to hand on: [`Outcome::Error`] where a get ended hit or a fill acknowledged and left its place empty, and else `outcome`, which the loop's taker reads by its own words. The first request handed on so is kept with its cause: a hit with no sum, or a fill in no class of the stretch.
    fn ended(&mut self, slot: usize, request: Request, outcome: Outcome) -> Outcome {
        self.slots[slot] = self.moved(request, outcome);
        let cause = match (request.op, outcome) {
            (Op::Get, Outcome::Hit) => Unworked::Sum,
            (Op::Fill, Outcome::Acked) => Unworked::Class,
            _ => return outcome,
        };
        if self.slots[slot].is_some() {
            return outcome;
        }
        self.unworked.get_or_insert((request, cause));
        Outcome::Error
    }
}

impl<O: Ops> Ops for Slotted<'_, O> {
    const COMPOSED: bool = O::COMPOSED;

    fn prepare(&mut self, request: Request) {
        self.ops.prepare(request);
    }

    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        let slot = self.slots.len();
        self.slots.push(None);
        if request.op == Op::Get && *self.asked.get_or_insert(request.version) != request.version {
            self.unworked.get_or_insert((request, Unworked::Version));
            return Some(Outcome::Error);
        }
        let ended = self.ops.start(id, request);
        match ended {
            Some(outcome) => Some(self.ended(slot, request, outcome)),
            None => {
                self.flights.push((id, slot, request));
                None
            }
        }
    }

    fn poll(&mut self) {
        self.ops.poll();
    }

    fn maintain(&mut self) {
        self.ops.maintain();
    }

    fn failed(&self) -> Option<String> {
        self.ops.failed()
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let from = ended.len();
        self.ops.settle(ended);
        for end in &mut ended[from..] {
            let (id, outcome) = *end;
            let Some(flight) = self.flights.iter().position(|(flight, ..)| *flight == id) else {
                continue;
            };
            let (_, slot, request) = self.flights.swap_remove(flight);
            end.1 = self.ended(slot, request, outcome);
        }
    }
}
