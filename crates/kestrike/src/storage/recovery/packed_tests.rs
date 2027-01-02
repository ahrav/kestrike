//! Runs of packed records: the reader gives the records that a run's bytes state, a region that mixes blocks with and
//! without runs replays as one without, and a cut, a changed byte or a value the form leaves free refuses the block.

use super::capture::CaptureEntry;
use super::delta::{
    Block, BlockHole, Cause, KINDS_READ, PART_HEADER, Record, Short, UNIT_LEN, identity_of, open,
    room_under, seal_under,
};
use super::delta_replay::{Fate, Hole, Seek};
use super::delta_replay_oracle::{Report, alike};
use super::delta_replay_tests::limits;
use super::delta_tests::{SESSION, TAIL_UNIT, block, placed, shard, wide};
use super::held::{Bound, Table};
use super::load_guard::{LoadCause, LoadLimits};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
use crate::storage::device::BlockWrite;
use crate::storage::record::Crc32c;
use crate::storage::seeded::SplitMix64;

type Unit = Box<[u8; UNIT_LEN]>;

const FORMS: [BlockWrite; 2] = [BlockWrite::Atomic, BlockWrite::Sealed];

/// The bytes ahead of a block's payload.
const HEADER: usize = UNIT_LEN - super::delta::room();

/// The payload bytes of a block's first part header, and of its body.
const PART: usize = 10;
const BODY: usize = PART + PART_HEADER;

/// A run laid out field by field.
#[derive(Debug, Clone)]
struct Laid {
    mask: u8,
    session: u64,
    lifetime_ms: u32,
    tail: u16,
    index: u16,
    extents: u16,
    second: u64,
    records: Vec<Vec<u8>>,
}

impl Laid {
    fn new(records: Vec<Vec<u8>>) -> Self {
        Self {
            mask: 0b0111_1001,
            session: SESSION,
            lifetime_ms: 0,
            tail: 0,
            index: 0,
            extents: 1,
            second: 0,
            records,
        }
    }

    fn part(&self, seq: u64) -> Vec<u8> {
        let mut body = self.session.to_le_bytes().to_vec();
        body.extend(self.lifetime_ms.to_le_bytes());
        for field in [self.tail, self.index, self.extents] {
            body.extend(field.to_le_bytes());
        }
        body.extend(self.second.to_le_bytes());
        body.extend(self.records.concat());
        part((9, self.mask), seq, self.records.len() as u16, &body)
    }

    /// The run that holds `records`, whose entries have one extent each and are of the session of the block.
    fn of(records: &[Record]) -> Self {
        Self::under(SESSION, records)
    }

    /// [`of`](Self::of) for a block of session `own`.
    fn under(own: u64, records: &[Record]) -> Self {
        let mut run = Self {
            session: own,
            ..Self::new(Vec::new())
        };
        if let Some(entry) = records.iter().find_map(|record| halves(record).1) {
            (run.lifetime_ms, run.tail) = (entry.lifetime_ms, entry.tail);
        }
        for record in records {
            let (old, new) = halves(record);
            let (mut tag, mut bytes) = (0, vec![0]);
            if let Some((old, cause)) = old {
                tag = 1 + cause as u8 + if new.is_some() { 3 } else { 0 };
                bytes.extend(old.allocation.to_le_bytes());
                if old.session != own && run.second == 0 {
                    run.second = old.session;
                }
                if old.session == run.second {
                    tag |= 0x08;
                } else if old.session != own {
                    tag |= 0x10;
                    bytes.extend(old.session.to_le_bytes());
                }
            }
            if let Some(new) = new {
                bytes.extend(row(new));
                if (new.lifetime_ms, new.tail) != (run.lifetime_ms, run.tail) {
                    tag |= 0x40;
                    bytes.extend(expiry(new));
                }
            }
            bytes[0] = tag;
            run.records.push(bytes);
        }
        run
    }
}

type Old = (super::delta::Identity, Cause);

fn halves(record: &Record) -> (Option<Old>, Option<&CaptureEntry>) {
    match record {
        Record::Insert(new) => (None, Some(new)),
        Record::Remove { identity, cause } => (Some((*identity, *cause)), None),
        Record::Replace { old, cause, new } => (Some((*old, *cause)), Some(new)),
        Record::Move(_) | Record::Short { .. } => panic!("no run of these cases holds one"),
    }
}

fn row(entry: &CaptureEntry) -> Vec<u8> {
    let words = [
        entry.allocation,
        entry.extents[0],
        entry.version,
        entry.deadline_ns,
    ];
    let words = words.map(u64::to_le_bytes);
    [&entry.key[..], words.as_flattened()].concat()
}

fn expiry(entry: &CaptureEntry) -> Vec<u8> {
    [
        &entry.lifetime_ms.to_le_bytes()[..],
        &entry.tail.to_le_bytes(),
    ]
    .concat()
}

fn part((kind, second): (u8, u8), seq: u64, count: u16, body: &[u8]) -> Vec<u8> {
    let mut part = vec![kind, second];
    part.extend((body.len() as u16).to_le_bytes());
    part.extend(seq.to_le_bytes());
    part.extend([0, 0]);
    part.extend(count.to_le_bytes());
    part.extend(body);
    part
}

fn payload(first: u64, parts: &[Vec<u8>]) -> Vec<u8> {
    let mut payload = first.to_le_bytes().to_vec();
    payload.extend([parts.len() as u8, 0]);
    payload.extend(parts.concat());
    payload
}

fn sealed(write: BlockWrite, block: Block, payload: &[u8]) -> Unit {
    let mut unit = Box::new([0; UNIT_LEN]);
    seal_under(Crc32c::detect(), write, block, payload, &mut unit);
    unit
}

type Read = Vec<(u64, Record, Option<u64>)>;

fn opened(write: BlockWrite, block: Block, unit: &Unit) -> Result<Read, BlockHole> {
    let mut unit = unit.clone();
    let parts = open(
        Crc32c::detect(),
        write,
        block,
        SESSION,
        &mut unit[..],
        Vec::new(),
    )?;
    let read = parts.iter().map(|(head, body)| {
        let read = Record::read(head, body);
        let numbered = read.map(|(record, place)| (head.seq, record, place));
        numbered.ok_or(BlockHole::Content)
    });
    read.collect()
}

fn earlier(entry: CaptureEntry, by: u64) -> CaptureEntry {
    CaptureEntry {
        session: SESSION - by,
        ..entry
    }
}

/// The payload of a block at sequence `0x0A0B_0C0D_0E0F_1011` that holds one run of six records.
const RUN_1: &[u8] = b"\
    \x11\x10\x0F\x0E\x0D\x0C\x0B\x0A\x01\x00\
    \x09\x79\x1C\x01\x11\x10\x0F\x0E\x0D\x0C\x0B\x0A\x00\x00\x06\x00\
    \x04\x00\x00\x00\x03\x00\x00\x00\x1E\x1D\x1C\x1B\x56\x04\x00\x00\x01\x00\
    \x02\x00\x00\x00\x03\x00\x00\x00\
    \x00packed run 1: an INSERT of keys.\
    \x01\x00\x00\x00\x11\x00\x00\x00\x00\x20\x00\x00\x00\x01\x00\x00\
    \x21\x07\x06\x05\x04\x03\x02\x01\x88\x77\x66\x55\x44\x33\x22\x11\
    \x01\x02\x00\x00\x00\x12\x00\x00\x00\
    \x0A\x03\x00\x00\x00\x13\x00\x00\x00\
    \x13\x04\x00\x00\x00\x14\x00\x00\x00\x08\x00\x00\x00\x02\x00\x00\x00\
    \x44\x05\x00\x00\x00\x15\x00\x00\x00packed run 1: a REPLACE's entry.\
    \x06\x00\x00\x00\x16\x00\x00\x00\x10\x20\x00\x00\x00\x01\x00\x00\
    \x22\x07\x06\x05\x04\x03\x02\x01\x99\x88\x77\x66\x55\x44\x33\x22\
    \x2E\x2D\x2C\x2B\x89\x07\
    \x60packed run 1: an INSERT, placed.\
    \x07\x00\x00\x00\x17\x00\x00\x00\x20\x20\x00\x00\x00\x01\x00\x00\
    \x23\x07\x06\x05\x04\x03\x02\x01\xAA\x99\x88\x77\x66\x55\x44\x33\
    \x1E\x1D\x1C\x1B\x58\x10\x84\x03\x00\x00\x00\x00\x00\x00";

fn run_1() -> Read {
    let entry = |key: &[u8; 32], at: u64, deadline_ns, (lifetime_ms, tail)| CaptureEntry {
        key: *key,
        allocation: (0x11 + at) << 32 | (1 + at),
        session: 0x0000_0003_0000_0004,
        version: 0,
        deadline_ns,
        lifetime_ms,
        tail,
        extents: Vec::new(),
    };
    let laid = |entry, version, extent| CaptureEntry {
        version,
        extents: vec![extent],
        ..entry
    };
    let gone = |allocation, session| Short {
        allocation,
        session,
    };
    let removed = |old, cause| Record::Short {
        old,
        cause,
        new: None,
    };
    let first = entry(
        b"packed run 1: an INSERT of keys.",
        0,
        0x1122_3344_5566_7788,
        (0x1B1C_1D1E, 0x0456),
    );
    let new = entry(
        b"packed run 1: a REPLACE's entry.",
        5,
        0x2233_4455_6677_8899,
        (0x2B2C_2D2E, 0x0789),
    );
    let last = entry(
        b"packed run 1: an INSERT, placed.",
        6,
        0x3344_5566_7788_99AA,
        (0x1B1C_1D1E, 0x1058),
    );
    let (second, third) = (0x0000_0003_0000_0002, 0x0000_0002_0000_0008);
    let records = [
        Record::Insert(laid(first, 0x0102_0304_0506_0721, 0x0000_0100_0000_2000)),
        removed(gone(0x0000_0012_0000_0002, None), Cause::Evict),
        removed(gone(0x0000_0013_0000_0003, Some(second)), Cause::Invalidate),
        removed(gone(0x0000_0014_0000_0004, Some(third)), Cause::Expire),
        Record::Short {
            old: gone(0x0000_0015_0000_0005, None),
            cause: Cause::Evict,
            new: Some(laid(new, 0x0102_0304_0506_0722, 0x0000_0100_0000_2010)),
        },
        Record::Insert(laid(last, 0x0102_0304_0506_0723, 0x0000_0100_0000_2020)),
    ];
    let places = [None, None, None, None, None, Some(900)];
    let numbered = (0x0A0B_0C0D_0E0F_1011..).zip(records).zip(places);
    numbered
        .map(|((seq, record), place)| (seq, record, place))
        .collect()
}

#[test]
fn a_run_reads_as_the_records_its_fixture_states() {
    assert_eq!(RUN_1.len(), BODY + 0x011C);
    for write in FORMS {
        let unit = sealed(write, block(5), RUN_1);
        assert_eq!(opened(write, block(5), &unit), Ok(run_1()), "{write:?}");
    }
}

/// What a replay of `units`, one suffix from LSN 0 certified to `certified`, leaves of `base` and brings.
fn replayed(
    write: BlockWrite,
    units: &[Unit],
    certified: u64,
    base: &[CaptureEntry],
) -> (Vec<CaptureEntry>, Report) {
    let suffix = Suffix {
        session: SESSION,
        start: 0,
        certified,
        end: units.len() as u64,
    };
    replayed_in(limits(), (write, SESSION), (units, &[suffix]), base)
}

/// What a replay of `units` as the suffixes `chain` under `limits` by a reader of session `reader` leaves of `base` and
/// brings.
fn replayed_in(
    limits: LoadLimits,
    (write, reader): (BlockWrite, u64),
    (units, chain): (&[Unit], &[Suffix]),
    base: &[CaptureEntry],
) -> (Vec<CaptureEntry>, Report) {
    let layout = Layout {
        units: FIRST_SLOT_UNIT + 64,
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
        *unit = *units[lsn as usize];
        true
    };
    let reader = (Crc32c::detect(), shard(), reader);
    let (live, report, patch, _) =
        alike(write, reader, (&layout, &limits, None), 0, chain, read).unwrap();
    let mut seek = Seek::default();
    let kept = |entry: &&CaptureEntry| {
        patch.fate(&mut seek, &identity_of(entry), &entry.extents) == Fate::Kept
    };
    let kept: Vec<CaptureEntry> = base.iter().filter(kept).cloned().collect();
    ([kept, live].concat(), report)
}

/// A pool of 48 slots whose first 32 hold entries of two earlier sessions, and the records that change it.
struct Pool {
    rng: SplitMix64,
    slots: Vec<Option<CaptureEntry>>,
    made: u64,
}

impl Pool {
    fn new(seed: u64) -> Self {
        let held = |slot: usize| {
            let entry = earlier(wide(slot, 8 * slot as u64, 1), 1 + slot as u64 % 2);
            (slot < 32).then_some(entry)
        };
        Self {
            rng: SplitMix64::new(seed),
            slots: (0..48).map(held).collect(),
            made: 0,
        }
    }

    fn fresh(&mut self, slot: usize) -> CaptureEntry {
        self.made += 1;
        let mut entry = wide(slot, 8 * slot as u64, 1);
        entry.key[8..16].copy_from_slice(&self.made.to_le_bytes());
        entry.allocation = (slot as u64) << 32 | (2 + self.made);
        entry.version = 1 + self.made;
        if self.rng.below(2) == 1 {
            entry.lifetime_ms = [60_000, 300_000][self.rng.below(2) as usize];
            entry.deadline_ns = 1 << 50;
        }
        entry.tail = [0, 1_200][self.rng.below(2) as usize];
        entry
    }

    fn record(&mut self) -> Record {
        let causes = [Cause::Evict, Cause::Invalidate, Cause::Expire];
        let cause = causes[self.rng.below(3) as usize];
        let slot = self.rng.below(48) as usize;
        let Some(old) = self.slots[slot].take() else {
            let entry = self.fresh(slot);
            self.slots[slot] = Some(entry.clone());
            return Record::Insert(entry);
        };
        let identity = identity_of(&old);
        match self.slots.iter().position(Option::is_none) {
            Some(free) if self.rng.below(2) == 1 && free != slot => {
                let new = self.fresh(free);
                self.slots[free] = Some(new.clone());
                Record::Replace {
                    old: identity,
                    cause: Cause::Evict,
                    new,
                }
            }
            _ => Record::Remove { identity, cause },
        }
    }
}

fn long(seq: u64, record: &Record) -> Vec<u8> {
    let (kind, body) = record.body().unwrap();
    part((kind, 0), seq, 1, &body)
}

fn longs(first: u64, records: &[Record]) -> Vec<Vec<u8>> {
    let numbered = (first..).zip(records);
    numbered.map(|(seq, record)| long(seq, record)).collect()
}

/// Lays records from a first sequence on into the payloads of blocks from a first one on.
type Form<'a> = &'a dyn Fn(usize, u64, &[Record]) -> Vec<Vec<u8>>;

#[test]
fn a_region_of_long_and_packed_blocks_replays_as_the_region_of_long_blocks_with_the_same_records() {
    const EACH: usize = 18;
    for seed in 0..8 {
        let mut pool = Pool::new(seed);
        let base: Vec<CaptureEntry> = pool.slots.iter().flatten().cloned().collect();
        let blocks: Vec<Vec<Record>> = (0..12)
            .map(|_| (0..EACH).map(|_| pool.record()).collect())
            .collect();
        let packed = |first: u64, records: &[Record]| vec![Laid::of(records).part(first)];
        let split = |first: u64, records: &[Record]| {
            let (ahead, rest) = records.split_at(7);
            let (middle, behind) = rest.split_at(1);
            let mut parts = packed(first, ahead);
            parts.extend(longs(first + 7, middle));
            parts.extend(packed(first + 8, behind));
            parts
        };
        for write in FORMS {
            let region = |form: Form| {
                let units = blocks.iter().enumerate().map(|(at, records)| {
                    let first = (at * EACH) as u64;
                    let parts = form(at, first, records);
                    sealed(write, block(at as u64), &payload(first, &parts))
                });
                let units: Vec<Unit> = units.collect();
                let (standing, report) = replayed(write, &units, 12, &base);
                assert!(report.installable(), "{write:?}: {report:?}");
                (standing, report.counted())
            };
            let expected = region(&|_, first, records| longs(first, records));
            let what = format!("{write:?}, seed {seed}");
            let all = region(&|_, first, records| packed(first, records));
            assert_eq!(all, expected, "{what}: runs alone");
            for odd in [0, 1] {
                let mixed = region(&|at, first, records| match at % 2 == odd {
                    true => longs(first, records),
                    false => packed(first, records),
                });
                assert_eq!(mixed, expected, "{what}: long blocks at {odd}");
            }
            let within = region(&|_, first, records| split(first, records));
            assert_eq!(within, expected, "{what}: a long record between two runs");
        }
    }
}

/// Two tenures over a checkpoint that holds as many entries as the load admits. The first removes each of them by name
/// alone, as densely as blocks hold them, then fills every slot and replaces each fill; the second replaces each of
/// those, objects of the session before it. Every name that the charge admits stands at once behind the first
/// removals, and the removals behind them name objects that the replay holds.
#[test]
fn runs_that_remove_every_entry_of_a_full_checkpoint_and_each_fill_behind_them_stay_within_the_charge()
 {
    const SLOTS: usize = 872;
    let limits = LoadLimits {
        slot_count: SLOTS,
        n_max: SLOTS,
        extents: 1,
        ..limits()
    };
    let entry = |session: u64, round: u64| {
        move |slot: usize| {
            let mut entry = wide(slot, 8 * slot as u64, 1);
            entry.key[24..].copy_from_slice(&round.to_le_bytes());
            (entry.allocation, entry.session) = ((slot as u64) << 32 | (2 + round), session);
            entry
        }
    };
    let round = |session, round| (0..SLOTS).map(entry(session, round)).collect::<Vec<_>>();
    let (base, fills) = (round(SESSION - 2, 0), round(SESSION, 1));
    let (again, last) = (round(SESSION, 2), round(SESSION + 2, 3));
    let remove = |old: &CaptureEntry| Record::Remove {
        identity: identity_of(old),
        cause: Cause::Evict,
    };
    let replace = |(old, new): (&CaptureEntry, &CaptureEntry)| Record::Replace {
        old: identity_of(old),
        cause: Cause::Evict,
        new: new.clone(),
    };
    for write in FORMS {
        let room = room_under(write) - BODY - super::packed::STATED;
        let mut first: Vec<(usize, Record)> = base.iter().map(|old| (9, remove(old))).collect();
        first.extend(fills.iter().map(|new| (65, Record::Insert(new.clone()))));
        first.extend(fills.iter().zip(&again).map(|pair| (73, replace(pair))));
        let second = again.iter().zip(&last).map(|pair| (73, replace(pair)));
        let (mut units, mut chain): (Vec<Unit>, Vec<Suffix>) = (Vec::new(), Vec::new());
        for (own, records) in [(SESSION, first), (SESSION + 2, second.collect())] {
            let (start, mut seq) = (units.len() as u64, 0);
            let mut rest = &records[..];
            while !rest.is_empty() {
                let ends = rest.iter().scan(0, |sum, (len, _)| {
                    *sum += len;
                    Some(*sum)
                });
                let (taken, behind) = rest.split_at(ends.take_while(|&end| end <= room).count());
                let records: Vec<Record> = taken.iter().map(|(_, record)| record.clone()).collect();
                let at = Block {
                    session: own,
                    ..block(units.len() as u64)
                };
                let run = Laid::under(own, &records).part(seq);
                units.push(sealed(write, at, &payload(seq, &[run])));
                (seq, rest) = (seq + records.len() as u64, behind);
            }
            let end = units.len() as u64;
            chain.push(Suffix {
                session: own,
                start,
                certified: end,
                end,
            });
        }
        let reader = (write, SESSION + 2);
        let (standing, report) = replayed_in(limits, reader, (&units, &chain), &base);
        assert!(report.installable(), "{write:?}: {report:?}");
        assert_eq!(standing, last, "{write:?}");
        let bound = |blocks: u64| Bound {
            blocks,
            levels: 1,
            slots: SLOTS,
            entries: SLOTS,
            extents: 1,
            tails: false,
        };
        let blocks = (SLOTS * 9).div_ceil(room) as u64;
        assert!(
            Table::admits(&bound(blocks), 0, SLOTS),
            "{write:?}: each name"
        );
        let whole = bound(units.len() as u64);
        assert!(
            Table::admits(&whole, SLOTS, SLOTS),
            "{write:?}: names and fills"
        );
    }
}

/// A removal in one tenure's block names an object that the next tenure's suffix brings. No tenure can remove what a
/// later one wrote, so the block is refused ahead of the name, and the load installs nothing.
#[test]
fn a_run_that_names_an_object_of_a_later_session_is_refused_and_takes_nothing_away() {
    let (later, new) = (
        SESSION + 2,
        CaptureEntry {
            session: SESSION + 2,
            ..wide(2, 16, 1)
        },
    );
    let named =
        |tag: u8, session: &[u8]| [&[tag][..], &new.allocation.to_le_bytes(), session].concat();
    let stated = Laid {
        second: later,
        ..Laid::new(vec![named(0x09, &[])])
    };
    let in_record = Laid {
        second: SESSION - 2,
        ..Laid::new(vec![named(0x09, &[]), named(0x11, &later.to_le_bytes())])
    };
    for write in FORMS {
        for (what, run) in [("stated", &stated), ("in a record", &in_record)] {
            let removal = sealed(write, block(0), &payload(0, &[run.part(0)]));
            let read = opened(write, block(0), &removal);
            assert_eq!(read, Err(BlockHole::Content), "{write:?}: {what}");
            let next = Block {
                session: later,
                ..block(1)
            };
            let brings = Laid::under(later, &[Record::Insert(new.clone())]).part(0);
            let brings = sealed(write, next, &payload(0, &[brings]));
            let chain = [(SESSION, 0), (later, 1)].map(|(session, start)| Suffix {
                session,
                start,
                certified: start + 1,
                end: start + 1,
            });
            let (_, report) =
                replayed_in(limits(), (write, later), (&[removal, brings], &chain), &[]);
            assert!(!report.installable(), "{write:?}: {what}: {report:?}");
        }
    }
}

/// An entry whose lifetime, deadline and tail end in bytes other than zero, so a run that ends with it ends in one.
fn newer() -> CaptureEntry {
    CaptureEntry {
        deadline_ns: 0x1122_3344_5566_7788,
        lifetime_ms: 60_000,
        tail: 1_200,
        ..wide(2, 16, 1)
    }
}

/// A block at LSN 0 whose last record replaces `old` by `new`, behind an INSERT and a REMOVE, and the offset of each
/// record's end in its payload.
fn replacing(old: &CaptureEntry, new: &CaptureEntry) -> (Vec<u8>, [usize; 4]) {
    let (insert, gone) = (wide(5, 40, 1), earlier(wide(6, 48, 1), 2));
    let run = Laid::of(&[
        Record::Insert(insert),
        Record::Remove {
            identity: identity_of(&gone),
            cause: Cause::Evict,
        },
        Record::Replace {
            old: identity_of(old),
            cause: Cause::Evict,
            new: new.clone(),
        },
    ]);
    let mut ends = [BODY + super::packed::STATED; 4];
    for at in 0..3 {
        ends[at + 1] = ends[at] + run.records[at].len();
    }
    (payload(0, &[run.part(0)]), ends)
}

#[test]
fn a_packed_block_cut_at_any_byte_is_refused_by_its_checksum() {
    let (old, new) = (earlier(wide(0, 0, 1), 2), newer());
    let (payload, ends) = replacing(&old, &new);
    assert_eq!(payload.len(), ends[3], "the last record ends the payload");
    for write in FORMS {
        let whole = sealed(write, block(0), &payload);
        assert!(opened(write, block(0), &whole).is_ok(), "{write:?}");
        for fill in [0, 0xA5] {
            let mut cuts = 0;
            for at in HEADER..UNIT_LEN {
                let mut unit = whole.clone();
                unit[at..].fill(fill);
                if unit == whole {
                    continue;
                }
                let read = opened(write, block(0), &unit);
                assert_eq!(read, Err(BlockHole::Chunk), "{write:?}: cut at {at}");
                cuts += 1;
            }
            assert!(cuts >= ends[3], "{write:?}: {cuts} cuts, one a byte");
        }
    }
}

#[test]
fn a_whole_header_over_an_older_payload_is_refused() {
    let (old, new) = (earlier(wide(0, 0, 1), 2), newer());
    let (newer, _) = replacing(&old, &new);
    let (older, _) = replacing(&new, &old);
    for write in FORMS {
        let mut unit = sealed(write, block(0), &newer);
        let older = sealed(write, block(0), &older);
        unit[HEADER..].copy_from_slice(&older[HEADER..]);
        let read = opened(write, block(0), &unit);
        assert_eq!(read, Err(BlockHole::Chunk), "{write:?}");
    }
}

#[test]
fn a_run_of_another_length_or_count_is_refused_by_its_parse() {
    let (old, new) = (earlier(wide(0, 0, 1), 2), newer());
    let (whole, ends) = replacing(&old, &new);
    let content = Err(BlockHole::Content);
    let len = ends[3] - BODY;
    for write in FORMS {
        let read = |payload: &[u8]| opened(write, block(0), &sealed(write, block(0), payload));
        for cut in 0..len {
            let mut payload = whole[..BODY + cut].to_vec();
            payload[PART + 2..PART + 4].copy_from_slice(&(cut as u16).to_le_bytes());
            assert_eq!(read(&payload), content, "{write:?}: {cut} body bytes");
        }
        for (at, longer) in [(PART + 2, len as u16 + 1), (PART + 2, u16::MAX)] {
            let mut payload = whole.clone();
            payload[at..at + 2].copy_from_slice(&longer.to_le_bytes());
            assert_eq!(read(&payload), content, "{write:?}: {longer} body bytes");
        }
        for count in [0, 1, 2, 4, 436, u16::MAX] {
            let mut payload = whole.clone();
            payload[PART + 14..PART + 16].copy_from_slice(&count.to_le_bytes());
            assert_eq!(read(&payload), content, "{write:?}: {count} records");
        }
    }
}

#[test]
fn a_damaged_byte_of_a_replacement_applies_neither_half() {
    let (old, new) = (earlier(wide(0, 0, 1), 2), newer());
    let (payload, ends) = replacing(&old, &new);
    let base = std::slice::from_ref(&old);
    for write in FORMS {
        let whole = sealed(write, block(0), &payload);
        let (standing, _) = replayed(write, std::slice::from_ref(&whole), 0, base);
        assert_eq!(standing, [wide(5, 40, 1), new.clone()], "{write:?}: whole");
        for at in ends[2]..ends[3] {
            // The records lie in the first sector, ahead of every sector tag.
            let mut unit = whole.clone();
            unit[HEADER + at] ^= 0x10;
            let (standing, report) = replayed(write, &[unit], 0, base);
            assert_eq!(standing, base, "{write:?}: byte {at}");
            assert_eq!(report.tails.len(), 1, "{write:?}: byte {at}");
        }
    }
}

#[test]
fn each_value_the_form_leaves_free_is_refused() {
    type Edit = fn(&mut Laid);
    let (old, new) = (earlier(wide(0, 0, 1), 2), wide(2, 16, 1));
    let replace = |old: &CaptureEntry| Record::Replace {
        old: identity_of(old),
        cause: Cause::Evict,
        new: new.clone(),
    };
    let remove = |old: &CaptureEntry| Record::Remove {
        identity: identity_of(old),
        cause: Cause::Evict,
    };
    let base = Laid::of(&[replace(&old)]);
    let removal = Laid::of(&[remove(&wide(3, 24, 1))]);
    let sessions = Laid::of(&[remove(&old), remove(&earlier(wide(4, 32, 1), 1))]);
    let expiries = Laid::of(&[Record::Insert(wide(5, 40, 1)), Record::Insert(newer())]);
    let edits: [(&str, &Laid, Edit); 25] = [
        ("the session apart from the rows", &base, |run| {
            run.mask ^= 1
        }),
        ("the version once", &base, |run| run.mask |= 1 << 1),
        ("the deadline once", &base, |run| run.mask |= 1 << 2),
        ("the lifetime in each row", &base, |run| run.mask ^= 1 << 3),
        ("the tail in each row", &base, |run| run.mask ^= 1 << 4),
        ("no session", &base, |run| run.session = 0),
        ("the session of an earlier tenure", &removal, |run| {
            run.session = SESSION - 2;
        }),
        ("the session of a later tenure", &expiries, |run| {
            run.session = SESSION + 2;
        }),
        ("a second extent", &base, |run| run.index = 1),
        ("two extents", &base, |run| run.extents = 2),
        ("no extent", &base, |run| run.extents = 0),
        ("the second session of the run's own", &base, |run| {
            run.second = SESSION;
        }),
        ("a second session named and not stated", &base, |run| {
            run.second = 0;
        }),
        ("a second session stated and not named", &removal, |run| {
            run.second = SESSION - 2;
        }),
        ("an expiry that no record takes", &removal, |run| {
            run.lifetime_ms = 1;
        }),
        ("a tail that no record takes", &removal, |run| run.tail = 1),
        ("kind 7", &removal, |run| run.records[0][0] |= 7),
        ("session code 3", &base, |run| run.records[0][0] |= 0x18),
        ("a session behind an INSERT's tag", &base, |run| {
            run.records[0] = [&[0x08][..], &run.records[0][9..]].concat();
        }),
        ("a place behind a REMOVE", &removal, |run| {
            run.records[0][0] |= 0x20;
            run.records[0].extend(TAIL_UNIT.to_le_bytes());
        }),
        ("the run's expiry stated again", &base, |run| {
            run.records[0][0] |= 0x40;
            let stated = [&run.lifetime_ms.to_le_bytes()[..], &run.tail.to_le_bytes()];
            run.records[0].extend(stated.concat());
            run.records.push(run.records[0].clone());
            run.records[1][0] ^= 0x40;
            run.records[1].truncate(73);
        }),
        ("the second session stated again", &sessions, |run| {
            let second = run.second.to_le_bytes();
            run.records[1][9..].copy_from_slice(&second);
        }),
        (
            "a session in a record ahead of the second one",
            &sessions,
            |run| {
                run.records.swap(0, 1);
            },
        ),
        ("session 0 in a record", &sessions, |run| {
            run.records[1][9..].fill(0);
        }),
        (
            "an expiry in a record ahead of the run's",
            &expiries,
            |run| {
                run.records.swap(0, 1);
            },
        ),
    ];
    for write in FORMS {
        let read = |run: &Laid| {
            let payload = payload(0, &[run.part(0)]);
            opened(write, block(0), &sealed(write, block(0), &payload))
        };
        for run in [&base, &removal, &sessions, &expiries] {
            assert!(read(run).is_ok(), "{write:?}: {run:?}");
        }
        for (what, run, edit) in &edits {
            let mut run = (*run).clone();
            edit(&mut run);
            assert_eq!(read(&run), Err(BlockHole::Content), "{write:?}: {what}");
        }
        for (what, at) in [("a byte behind the run", 0), ("the last byte", usize::MAX)] {
            let mut payload = payload(0, &[base.part(0)]);
            let at = at.saturating_add(payload.len()).min(room_under(write) - 1);
            payload.resize(room_under(write), 0);
            payload[at] = 1;
            let read = opened(write, block(0), &sealed(write, block(0), &payload));
            assert_eq!(read, Err(BlockHole::Content), "{write:?}: {what}");
        }
    }
}

/// The payload of a block at LSN 0 whose one run states `0x0000_0003_0000_0002` for its session, removes one object of
/// it by name alone and stands whole in every other field.
const FOREIGN: &[u8] = b"\
    \x00\x00\x00\x00\x00\x00\x00\x00\x01\x00\
    \x09\x79\x23\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x01\x00\
    \x02\x00\x00\x00\x03\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x01\x00\
    \x00\x00\x00\x00\x00\x00\x00\x00\
    \x01\x02\x00\x00\x00\x07\x00\x00\x00";

#[test]
fn a_run_of_another_session_than_its_block_s_takes_no_object_of_that_session_away_and_brings_none()
{
    let held = CaptureEntry {
        allocation: 7 << 32 | 2,
        ..earlier(wide(7, 56, 1), 2)
    };
    assert_eq!(held.session, 0x0000_0003_0000_0002);
    let base = std::slice::from_ref(&held);
    let brought = Laid {
        session: held.session,
        ..Laid::of(&[Record::Insert(wide(2, 16, 1))])
    };
    let brought = payload(0, &[brought.part(0)]);
    for write in FORMS {
        for (what, foreign) in [("a removal", FOREIGN), ("an insert", &brought[..])] {
            let unit = sealed(write, block(0), foreign);
            let read = opened(write, block(0), &unit);
            assert_eq!(read, Err(BlockHole::Content), "{write:?}: {what}");
            for certified in [0, 1] {
                let case = format!("{write:?}: {what}, certified to {certified}");
                let (standing, report) =
                    replayed(write, std::slice::from_ref(&unit), certified, base);
                assert_eq!(standing, base, "{case}");
                assert!(!report.installable(), "{case}: {report:?}");
            }
            let mut own = foreign.to_vec();
            own[BODY..BODY + 8].copy_from_slice(&SESSION.to_le_bytes());
            let unit = sealed(write, block(0), &own);
            assert!(opened(write, block(0), &unit).is_ok(), "{write:?}: {what}");
        }
    }
}

#[test]
fn a_run_with_a_check_of_a_page_is_refused_by_a_reader_that_serves_no_page_without_a_header() {
    let new = wide(2, 16, 1);
    let bare = Laid::of(&[Record::Insert(new)]);
    let mut checked = bare.clone();
    checked.mask |= 0x80;
    checked.records[0][0] |= 0x80;
    checked.records[0].extend([0xC5; 8]);
    let mut marked = bare.clone();
    marked.mask |= 0x80;
    let mut tagged = checked.clone();
    tagged.mask ^= 0x80;
    for write in FORMS {
        for (what, run) in [
            ("a check in its record", &checked),
            ("the mask alone", &marked),
            ("the tag alone", &tagged),
        ] {
            let unit = sealed(write, block(0), &payload(0, &[run.part(0)]));
            let read = opened(write, block(0), &unit);
            assert_eq!(read, Err(BlockHole::Content), "{write:?}: {what}");
        }
    }
}

#[test]
fn a_reader_of_the_kinds_up_to_a_short_removal_takes_a_block_with_a_run_for_damage_of_cause_saved()
{
    let (old, new) = (earlier(wide(0, 0, 1), 2), newer());
    let (payload, _) = replacing(&old, &new);
    let base = std::slice::from_ref(&old);
    for write in FORMS {
        let unit = sealed(write, block(0), &payload);
        KINDS_READ.with(|kinds| kinds.set(8));
        let (standing, report) = replayed(write, &[unit], 0, base);
        KINDS_READ.with(|kinds| kinds.set(9));
        let hole = Hole {
            lsn: 0,
            cause: BlockHole::Content,
        };
        assert_eq!(report.damage, [hole], "{write:?}");
        assert_eq!(report.damage_cause(), Some(LoadCause::Saved), "{write:?}");
        assert!(!report.installable(), "{write:?}");
        assert_eq!(standing, base, "{write:?}");
    }
}

#[test]
fn an_entry_with_a_place_takes_a_tail_of_a_shared_page_and_a_place_outside_its_extent() {
    let entry = placed(3, 24);
    let run = |place: u64, tail: u16| {
        let mut run = Laid::new(vec![row(&entry)]);
        run.tail = tail;
        run.records[0].insert(0, 0x20);
        run.records[0].extend(place.to_le_bytes());
        run
    };
    for write in FORMS {
        let read = |run: Laid| {
            let unit = sealed(write, block(0), &payload(0, &[run.part(0)]));
            opened(write, block(0), &unit)
        };
        let whole = (0, Record::Insert(entry.clone()), Some(TAIL_UNIT));
        assert_eq!(read(run(TAIL_UNIT, entry.tail)), Ok(vec![whole]));
        for (place, tail) in [(0, entry.tail), (24, entry.tail), (TAIL_UNIT, 88)] {
            let read = read(run(place, tail));
            assert_eq!(read, Err(BlockHole::Content), "{write:?}: {place}, {tail}");
        }
    }
}
