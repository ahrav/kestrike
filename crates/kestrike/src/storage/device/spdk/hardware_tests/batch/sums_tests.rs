//! The slots of [`Slotted`] over operations that end their requests in another order than they started them.

use std::cell::RefCell;
use std::num::NonZeroUsize;

use super::super::cell::ops::{Class, Op, Ops, Outcome, Request, key_bytes};
use super::super::cell::timed::{self, Bounds, Ends, Mode};
use super::requests::work;
use super::sums::{Slot, Slotted, Sums};
use crate::storage::{Crc32c, ReadOp};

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

/// Operations that take every start in flight and end the gets of one settle in the order `ends` gives their keys, each a hit but the get of key 9, which ends in error.
struct Ended {
    flights: Vec<(u64, Request)>,
    ends: Vec<u64>,
}

impl Ops for Ended {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.flights.push((id, request));
        None
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        for key in self.ends.drain(..) {
            let at = (self.flights.iter()).position(|(_, request)| request.key == key);
            let (id, _) = self.flights.remove(at.expect("a get in flight"));
            ended.push((id, [Outcome::Hit, Outcome::Error][usize::from(key == 9)]));
        }
    }
}

/// A get's slot holds the count and the checksum of the bytes of a read of its key, whatever the order in which the reads end and the gets settle. Four reads of three keys run with their chunks interleaved and end from the last started to the first, and the gets settle in another order than the reads ended: each hit's slot holds its key's bytes, and a get that ends in error leaves its place empty and takes no sum, its own key's among them.
#[test]
fn a_get_s_slot_holds_the_sum_of_its_own_read_whatever_the_order_of_the_ends() {
    let crc = Crc32c::detect();
    let read = |slot| ReadOp {
        slot,
        generation: 1,
    };
    let sums = RefCell::new(Sums::new());
    {
        let mut fed = sums.borrow_mut();
        fed.chunk(read(0), key_bytes(3), b"three");
        fed.chunk(read(1), key_bytes(5), b"fi");
        fed.chunk(read(2), key_bytes(3), b"three");
        fed.chunk(read(1), key_bytes(5), b"ve");
        fed.chunk(read(0), key_bytes(3), b" whole");
        fed.chunk(read(2), key_bytes(3), b" whole");
        fed.chunk(read(3), key_bytes(9), b"nine");
        fed.done(read(4));
        fed.done(read(3));
        fed.done(read(2));
        fed.done(read(1));
        fed.done(read(0));
    }
    let get = |key| Request {
        op: Op::Get,
        key,
        version: 1,
        class: 0,
    };
    let ops = Ended {
        flights: Vec::new(),
        ends: vec![5, 9, 3, 3],
    };
    let mut ops = Slotted::over(ops, &sums, &CLASSES);
    for (id, key) in [3, 5, 9, 3].into_iter().enumerate() {
        assert_eq!(ops.start(id as u64, get(key)), None);
    }
    ops.settle(&mut Vec::new());
    let hit = |key, bytes: &[u8]| {
        Some(Slot {
            key,
            bytes: bytes.len() as u64,
            sum: Some(crc.checksum(bytes)),
        })
    };
    let slots = [
        hit(3, b"three whole"),
        hit(5, b"five"),
        None,
        hit(3, b"three whole"),
    ];
    assert_eq!(ops.slots(), slots);
    let crc_of_nine = crc.checksum(b"nine");
    assert_eq!(sums.borrow_mut().taken(9), Some((4, crc_of_nine)));
    assert_eq!(sums.borrow_mut().taken(3), None, "each sum is taken once");
    assert_eq!(sums.borrow_mut().taken(5), None);
}

/// Through the timed loop's closed mode at four requests in flight, operations that end each turn's requests in reverse leave the digest of the rows in their own order.
#[test]
fn the_digest_of_requests_that_end_out_of_order_is_the_digest_of_the_rows_in_order() {
    let keys = [0u64, 1, 2, 3, 5, 6, 7, 8, 10, 11];
    let rows: Vec<timed::Row> = keys
        .iter()
        .map(|&key| timed::Row {
            offset_us: None,
            request: fill(key),
        })
        .collect();
    let sums = RefCell::new(Sums::new());
    let mut ops = Slotted::over(Reversed::default(), &sums, &CLASSES);
    let bounds = Bounds {
        concurrency: NonZeroUsize::new(4).unwrap(),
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
    let ran = timed::run(
        &mut ops,
        &mut clock,
        (&rows, &CLASSES),
        Mode::Closed,
        bounds,
        &mut |_| Ok(()),
    );
    assert!(ran.is_ok(), "{ran:?}");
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
