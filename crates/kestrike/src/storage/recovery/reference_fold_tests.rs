use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use super::LoadLimits;
use super::capture::{CaptureEntry, Captured};
use super::checkpoint::{
    Checkpoint, Cut, Done, Reread, SlotDecode, UNIT_LEN, Units, encode_counted, run,
};
use super::checkpoint_tests::{no_suffix, routing, settle};
use super::delta::{Block, Cause, Packer, Record, identity_of, name, seal_under};
use super::delta_tests::{Joins, move_body, placed_body, push, remove, shard, short_body};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
use crate::storage::checkpoint::READ_LEN;
use crate::storage::device::BlockWrite;
use crate::storage::extent::ExtentLocator;
use crate::storage::geometry::EXTENT_LIMIT;
use crate::storage::ledger::EngineBudget;
use crate::storage::record::Crc32c;
use crate::storage::seeded::SplitMix64;
use crate::storage::tail_page::{ReadPlaces, TailPlace, member_tail, tail_len};

type Key = [u8; 32];
type Name = (Key, [u64; 3]);
type Gone = ([u64; 2], Option<(Key, u64)>);
type Image = Box<[u8; UNIT_LEN]>;

const LOGS: u64 = 3_000;
const OWN: u64 = READ_LEN / UNIT_LEN as u64;
const LENGTHS: [u64; 4] = [1, 2, 7, OWN];
const PAYLOAD: u64 = 1 << 20;
const WIDE: u64 = 1 << 16;
const TAIL_PAGES: Range<u64> = PAYLOAD - 24..PAYLOAD;
const REGION: u64 = 1 << 20;
const GENERATION: u64 = 3 << 32;

#[derive(Debug, Clone)]
struct Entry {
    row: CaptureEntry,
    place: Option<u64>,
    visited: bool,
}

impl Entry {
    fn name(&self) -> Name {
        let row = &self.row;
        (row.key, [row.allocation, row.session, row.version])
    }

    fn bytes(&self) -> Vec<u8> {
        let row = &self.row;
        let times = [row.deadline_ns, u64::from(row.lifetime_ms)];
        let ends = [u64::from(row.tail), u64::from(self.visited)];
        let place = [self.place.unwrap_or(0), row.extents.len() as u64];
        let words = [&self.name().1[..], &times, &ends, &place, &row.extents].concat();
        let words = words.iter().flat_map(|word| word.to_le_bytes());
        row.key.into_iter().chain(words).collect()
    }

    fn takes_from(&self, earlier: &Self) -> bool {
        let meets = |&bits: &u64| {
            let (start, end) = units(bits);
            let mut held = earlier.row.extents.iter().map(|&bits| units(bits));
            held.any(|held| held.0 < end && start < held.1)
        };
        self.row.slot() == earlier.row.slot() || self.row.extents.iter().any(meets)
    }
}

struct Log {
    write: BlockWrite,
    slots: usize,
    tails: bool,
    rows: Vec<Entry>,
    saved: usize,
    units: Units,
    cut: u64,
    chain: Vec<Suffix>,
    landed: BTreeMap<u64, Vec<u8>>,
    medium: BTreeMap<u64, Image>,
    seen: Vec<&'static str>,
}

#[derive(Debug, Clone)]
struct Said {
    level: usize,
    lsn: u64,
    gone: Option<Gone>,
    new: Option<Entry>,
    moved: Option<(Name, u64, u64)>,
}

fn takes(gone: &Gone, entry: &Name) -> bool {
    let (key, [allocation, session, version]) = *entry;
    gone.0 == [allocation, session] && gone.1.is_none_or(|rest| rest == (key, version))
}

fn units(word: u64) -> (u64, u64) {
    let start = word & ((1 << 37) - 1);
    (start, start + (word >> 40))
}

fn le(bytes: &[u8]) -> u64 {
    (bytes.iter().rev()).fold(0, |word, &byte| word << 8 | u64::from(byte))
}

fn name_in(body: &[u8]) -> Name {
    let words = [32, 40, 48].map(|at| le(&body[at..at + 8]));
    (body[..32].try_into().unwrap(), words)
}

fn entry_in(body: &[u8]) -> Entry {
    let (key, [allocation, session, version]) = name_in(body);
    let words: Vec<u64> = body[72..].chunks(8).map(le).collect();
    let extents = le(&body[70..72]) as usize;
    let row = CaptureEntry {
        key,
        allocation,
        session,
        version,
        deadline_ns: le(&body[56..64]),
        lifetime_ms: le(&body[64..68]) as u32,
        tail: le(&body[68..70]) as u16,
        extents: words[..extents].to_vec(),
    };
    let (place, visited) = (words.get(extents).copied(), false);
    Entry {
        row,
        place,
        visited,
    }
}

impl Said {
    fn of((level, lsn, own): (usize, u64, u64), kind: u8, body: &[u8]) -> Self {
        let (gone, from) = match kind {
            2 | 3 | 5 => {
                let (key, [allocation, session, version]) = name_in(body);
                (Some(([allocation, session], Some((key, version)))), 57)
            }
            7 | 8 if body[8] >= 0x80 => (Some(([le(&body[..8]), le(&body[9..17])], None)), 17),
            7 | 8 => (Some(([le(&body[..8]), own], None)), 9),
            1 | 4 | 6 => (None, 0),
            _ => panic!("a record of kind {kind}, which this reading does not know"),
        };
        let new = matches!(kind, 1 | 3 | 4 | 5 | 8);
        let moved = (kind == 6).then(|| (name_in(body), le(&body[56..64]), le(&body[64..72])));
        Self {
            level,
            lsn,
            gone,
            new: new.then(|| entry_in(&body[from..])),
            moved,
        }
    }
}

/// The fields of a run that its records share: the session, the second session, and the lifetime and tail.
struct Shared<'a> {
    session: u64,
    second: u64,
    expiry: &'a [u8],
}

/// The removal and the entry that the first record of `bytes` states, and the record's length, by this file's own
/// arithmetic: a tag, for a removal the allocation and with bit 4 the session, for an entry the key and four words,
/// then with bit 6 its lifetime and tail and with bit 5 its place.
fn record_in(run: &Shared<'_>, bytes: &[u8]) -> (Option<Gone>, Option<Entry>, usize) {
    let (tag, mut at) = (bytes[0], 1);
    let mut take = |len: usize| {
        at += len;
        &bytes[at - len..at]
    };
    assert!(
        tag & 0x87 != 7 && tag < 0x80,
        "tag {tag:#x}, which this reading does not know"
    );
    let gone = (tag & 7 != 0).then(|| {
        let allocation = le(take(8));
        let session = match tag & 0x18 {
            0 => run.session,
            0x08 => run.second,
            _ => le(take(8)),
        };
        ([allocation, session], None)
    });
    let new = (tag & 7 == 0 || tag & 7 > 3).then(|| {
        let key = take(32).try_into().unwrap();
        let [allocation, extent, version, deadline_ns] = [(); 4].map(|()| le(take(8)));
        let expiry = if tag & 0x40 != 0 { take(6) } else { run.expiry };
        let row = CaptureEntry {
            key,
            allocation,
            session: run.session,
            version,
            deadline_ns,
            lifetime_ms: le(&expiry[..4]) as u32,
            tail: le(&expiry[4..]) as u16,
            extents: vec![extent],
        };
        let place = (tag & 0x20 != 0).then(|| le(take(8)));
        Entry {
            row,
            place,
            visited: false,
        }
    });
    (gone, new, at)
}

/// `payload`, a block of session `own`, with its records of one extent at the most laid in runs: each stretch of two
/// or more of them that a run holds in no more bytes. A block whose last record goes on in the next one stays as it is,
/// since that record has to reach the payload's end.
fn in_runs(own: u64, payload: Vec<u8>) -> Vec<u8> {
    let (mut at, mut parts) = (10, Vec::new());
    for _ in 0..payload[8] {
        let end = at + 16 + le(&payload[at + 2..at + 4]) as usize;
        parts.push(&payload[at..end]);
        at = end;
    }
    let count = |part: &[u8]| (le(&part[12..14]), le(&part[14..16]));
    if parts
        .last()
        .is_none_or(|last| count(last).0 + 1 != count(last).1)
    {
        return payload;
    }
    let joins = |part: &&[u8]| {
        let (kind, body) = (part[0], &part[16..]);
        let whole = count(part) == (0, 1) && !matches!(kind, 6 | 9);
        whole && {
            let new = Said::of((0, 0, own), kind, body).new;
            new.is_none_or(|new| new.row.extents.len() == 1 && new.row.session == own)
        }
    };
    let (mut out, mut stated) = (payload[..10].to_vec(), 0);
    for stretch in parts.chunk_by(|one, next| joins(one) && joins(next)) {
        let long = stretch.concat();
        let run = (stretch.len() > 1).then(|| run_of(own, stretch));
        let run = run.filter(|run| run.len() <= long.len());
        stated += if run.is_some() { 1 } else { stretch.len() };
        out.extend(run.unwrap_or(long));
    }
    out[8] = stated as u8;
    out
}

/// The run of a block of session `own` that holds the records of `parts`.
fn run_of(own: u64, parts: &[&[u8]]) -> Vec<u8> {
    let (mut second, mut expiry) = (0, None);
    let mut records = Vec::new();
    for part in parts {
        let (kind, body) = (part[0], &part[16..]);
        let said = Said::of((0, 0, own), kind, body);
        let cause = match kind {
            2 | 3 | 5 => body[56],
            7 | 8 => body[8] & 0x3F,
            _ => 0,
        };
        let at = records.len();
        records.push(0);
        let mut tag = 0;
        if let Some(([allocation, session], _)) = said.gone {
            tag = 1 + cause + if said.new.is_some() { 3 } else { 0 };
            records.extend(allocation.to_le_bytes());
            if session != own && second == 0 {
                second = session;
            }
            if session != own && session == second {
                tag |= 0x08;
            } else if session != own {
                tag |= 0x10;
                records.extend(session.to_le_bytes());
            }
        }
        if let Some(Entry { row, place, .. }) = said.new {
            let words = [row.allocation, row.extents[0], row.version, row.deadline_ns];
            records.extend(row.key);
            records.extend(words.into_iter().flat_map(u64::to_le_bytes));
            let own = [&row.lifetime_ms.to_le_bytes()[..], &row.tail.to_le_bytes()].concat();
            if *expiry.get_or_insert_with(|| own.clone()) != own {
                tag |= 0x40;
                records.extend(own);
            }
            if let Some(place) = place {
                tag |= 0x20;
                records.extend(place.to_le_bytes());
            }
        }
        records[at] = tag;
    }
    let mut run = vec![9, 0x79];
    run.extend((26 + records.len() as u16).to_le_bytes());
    run.extend(&parts[0][4..14]);
    run.extend((parts.len() as u16).to_le_bytes());
    run.extend(own.to_le_bytes());
    run.extend(expiry.unwrap_or_else(|| vec![0; 6]));
    run.extend([0, 0, 1, 0]);
    run.extend(second.to_le_bytes());
    run.extend(records);
    run
}

fn said(log: &Log) -> Vec<Said> {
    let mut records = Vec::new();
    for (level, suffix) in log.chain.iter().enumerate() {
        let mut later = log.chain[level + 1..].iter();
        let closed = later.any(|later| later.session != suffix.session);
        let end = if closed { suffix.certified } else { suffix.end };
        let blocks = suffix.start.max(log.cut)..end;
        let (mut body, mut next) = (Vec::new(), None);
        for (lsn, payload) in blocks.map_while(|lsn| Some((lsn, log.landed.get(&lsn)?))) {
            let mut at = 10;
            for _ in 0..payload[8] {
                let part = &payload[at..];
                let len = le(&part[2..4]) as usize;
                body.extend_from_slice(&part[16..16 + len]);
                at += 16 + len;
                let (seq, index) = (le(&part[4..12]), le(&part[12..14]));
                let due = next.is_none_or(|next| next == (seq, index));
                assert!(due, "part {index} of record {seq} where {next:?} is due");
                if part[0] == 9 {
                    let (stated, mut rest) = body.split_at(26);
                    let run = Shared {
                        session: le(&stated[..8]),
                        second: le(&stated[18..]),
                        expiry: &stated[8..14],
                    };
                    assert_eq!(run.session, suffix.session);
                    let count = le(&part[14..16]);
                    for _ in 0..count {
                        let (gone, new, len) = record_in(&run, rest);
                        rest = &rest[len..];
                        records.push(Said {
                            level,
                            lsn,
                            gone,
                            new,
                            moved: None,
                        });
                    }
                    assert!(rest.is_empty(), "a run ends with its last record");
                    next = Some((seq + count, 0));
                    body.clear();
                    continue;
                }
                let ends = index + 1 == le(&part[14..16]);
                next = Some(if ends { (seq + 1, 0) } else { (seq, index + 1) });
                if ends {
                    let block = (level, lsn, suffix.session);
                    records.push(Said::of(block, part[0], &body));
                    body.clear();
                }
            }
        }
    }
    records
}

fn folded(rows: &[Entry], records: &[Said]) -> Vec<Vec<u8>> {
    let mut keys: BTreeMap<Key, Vec<(usize, Entry)>> = BTreeMap::new();
    for row in rows {
        let held = keys.entry(row.row.key).or_default();
        held.push((0, row.clone()));
    }
    for said in records {
        if let Some(gone) = &said.gone {
            for held in keys.values_mut() {
                held.retain(|(_, entry)| !takes(gone, &entry.name()));
            }
        }
        if let Some(new) = &said.new {
            let held = keys.entry(new.row.key).or_default();
            held.push((said.level + 1, new.clone()));
        }
        if let Some((member, from, to)) = &said.moved {
            for (level, entry) in keys.entry(member.0).or_default() {
                if entry.name() == *member && (*level == 0 || entry.place == Some(*from)) {
                    entry.place = Some(*to);
                }
            }
        }
    }
    let standing: Vec<&(usize, Entry)> = keys.values().flatten().collect();
    let taken = |(level, entry): &(usize, Entry)| {
        let mut later = standing.iter().filter(|later| later.0 > *level);
        later.any(|(_, new)| new.takes_from(entry))
    };
    let last = keys.values().filter_map(|held| held.last());
    last.filter(|held| !taken(held))
        .map(|(_, entry)| entry.bytes())
        .collect()
}

fn runs(within: Range<u64>, length: u64) -> Vec<Range<u64>> {
    let mut runs = Vec::new();
    let mut at = within.start;
    while at < within.end {
        let end = (at / length + 1) * length;
        runs.push(at..end.min(within.end));
        at = end;
    }
    runs
}

fn settings(log: &Log) -> LoadLimits {
    LoadLimits {
        payload_start: 0,
        payload_end: PAYLOAD,
        reserve_units: 1,
        slot_count: log.slots,
        n_max: log.slots,
        record_chunk_len: 8192,
        extents: EXTENT_LIMIT as usize,
        tails: log.tails,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Late {
    Neither,
    Lists,
    Rest,
}

fn loaded(log: &Log, length: u64, (ahead, late): (usize, Late), case: &str) -> Vec<Vec<u8>> {
    let layout = Layout {
        units: FIRST_SLOT_UNIT + REGION,
        ..no_suffix()
    };
    let mut decode = SlotDecode::new(
        (Crc32c::detect(), log.write),
        checkpoint(),
        log.units.len() as u32,
        log.chain.last().unwrap().session + 2,
        settings(log),
        routing(3),
        (layout, log.cut, &log.chain),
    )
    .unwrap();
    let places = Arc::new(ReadPlaces::new(log.slots));
    decode.reading_places(Arc::clone(&places));
    if length != OWN {
        decode.batched(1);
    }
    let land = |decode: &mut SlotDecode, run: &Range<u64>| {
        let units = &log.units[run.start as usize..run.end as usize];
        let bytes = units.iter().flat_map(|unit| &unit[..]).copied().collect();
        let job = decode.window(run.start as u32, units.len() as u32, bytes);
        settle(decode, job);
    };
    let blocks = |decode: &mut SlotDecode, first: u64, count: u64| {
        let units = log.medium.range(first..first + count);
        let bytes: Vec<u8> = units.flat_map(|(_, unit)| &unit[..]).copied().collect();
        assert_eq!(bytes.len(), count as usize * UNIT_LEN, "each block reads");
        decode.blocks(first, count, bytes);
        let mut held = None;
        while let Some(work) = decode.work() {
            let done = run(work);
            match (&done, late) {
                (Done::Lists(_), Late::Lists) | (Done::Replay(_), Late::Rest) => held = Some(done),
                _ => decode.landed(done),
            }
        }
        held
    };
    let mut half = None;
    let windows = runs(0..log.units.len() as u64, length);
    let ahead = windows.len() * ahead / 2;
    windows[..ahead]
        .iter()
        .for_each(|run| land(&mut decode, run));
    for (level, suffix) in log.chain.iter().enumerate() {
        let last = level + 1 == log.chain.len();
        let end = if last { suffix.end } else { suffix.certified };
        for run in runs(suffix.start.max(log.cut)..end, length) {
            half = blocks(&mut decode, run.start, run.end - run.start).or(half);
        }
    }
    let mut behind = windows[ahead..].iter();
    (behind.by_ref().take(1)).for_each(|run| land(&mut decode, run));
    if let Some(half) = half {
        decode.landed(half);
        settle(&mut decode, None);
    }
    behind.for_each(|run| land(&mut decode, run));
    while let Some(reread) = decode.take_reread(|_, _| true) {
        match reread {
            Reread::Blocks { lsn, count } => assert!(blocks(&mut decode, lsn, count).is_none()),
            Reread::Units { .. } => panic!("each unit of the slot is whole"),
        }
    }
    assert!(decode.done(), "each read landed");
    let load = decode.finish().unwrap();
    assert_eq!((load.verdict, &load.damage), (Ok(()), &None), "{case}");
    assert!(load.suffix.installable(), "{case}: {:?}", load.suffix);
    let withheld = (load.suffix.withheld, load.slot_withheld);
    assert_eq!(withheld, (0, 0), "{case}: entries withheld");
    let chunks = load.shards.iter().flatten();
    let entry = |entry: &super::checkpoint::Loaded, extents: &[u64]| {
        let named = entry.identity;
        let row = CaptureEntry {
            key: named.key,
            allocation: named.allocation,
            session: named.session,
            version: named.version,
            deadline_ns: entry.deadline_ns,
            lifetime_ms: entry.lifetime_ms,
            tail: entry.tail(),
            extents: extents.to_vec(),
        };
        let place = tail_len(row.tail).and_then(|_| places.of(&named));
        Entry {
            row,
            place: place.map(TailPlace::unit),
            visited: entry.visited(),
        }
    };
    let placed = |chunk: &super::checkpoint::Chunk| -> Vec<Vec<u8>> {
        let kept = chunk.placed();
        kept.map(|(_, held, extents)| entry(held, extents).bytes())
            .collect()
    };
    let mut rows: Vec<Vec<u8>> = chunks.flat_map(placed).collect();
    rows.sort_unstable();
    rows
}

fn checkpoint() -> Checkpoint {
    Checkpoint {
        shard: shard(),
        session: GENERATION | 4,
        capture: 5,
    }
}

#[derive(Debug, Clone, Default)]
struct Pool {
    members: BTreeMap<usize, Entry>,
    slots: Vec<usize>,
    cells: Vec<u64>,
}

impl Pool {
    fn give_back(&mut self, entry: &Entry) {
        self.slots.push(entry.row.slot());
        let starts = entry.row.extents.iter().map(|&bits| units(bits).0);
        self.cells
            .extend(starts.filter(|&start| start < WIDE).map(|start| start / 8));
    }
}

struct Writer {
    rng: SplitMix64,
    write: BlockWrite,
    drains: bool,
    tails: bool,
    short: u64,
    session: u64,
    issued: u64,
    pool: Pool,
    leaving: Vec<Entry>,
    left: Vec<Name>,
    moves: Vec<(Name, u64)>,
    last: Option<Key>,
    packer: Packer,
    seq: u64,
    lsn: u64,
    landed: BTreeMap<u64, Vec<u8>>,
}

impl Writer {
    fn odds(&mut self, one_in: u64) -> bool {
        self.rng.below(one_in) == 0
    }

    fn drawn<T>(rng: &mut SplitMix64, from: &mut Vec<T>) -> Option<T> {
        let at = rng.below(from.len().max(1) as u64) as usize;
        (at < from.len()).then(|| from.swap_remove(at))
    }

    fn fresh(&mut self, key: Key) -> Option<Entry> {
        let slot = Self::drawn(&mut self.rng, &mut self.pool.slots)?;
        self.issued += 1;
        let placed = self.tails && self.odds(2);
        let wide = !placed && self.odds(80);
        let count = match (placed, wide) {
            (true, _) => 1,
            (_, true) => 400 + self.rng.below(100),
            _ => 1 + self.rng.below(5) / 2,
        };
        let extent = |at: u64| {
            if wide {
                return (WIDE + 1024 * slot as u64 + 2 * at, 1);
            }
            let cell = Self::drawn(&mut self.rng, &mut self.pool.cells).unwrap();
            let skipped = self.rng.below(5);
            (8 * cell + skipped, 1 + self.rng.below(8 - skipped) as u32)
        };
        let extents = (0..count).map(extent);
        let bits = extents.map(|(start, len)| ExtentLocator::new(start, len).unwrap().bits());
        let row = CaptureEntry {
            key,
            allocation: (slot as u64) << 32 | self.issued,
            session: self.session,
            version: 100 + self.issued,
            extents: bits.collect(),
            ..CaptureEntry::default()
        };
        let pair =
            [(0, 0), (1 << 50 | self.rng.below(1 << 20), 60_000)][self.rng.below(2) as usize];
        let tail = match placed {
            true => member_tail(1 + self.rng.below(88) as u8),
            false => 0,
        };
        Some(Entry {
            row: CaptureEntry {
                deadline_ns: pair.0,
                lifetime_ms: pair.1,
                tail,
                ..row
            },
            place: placed.then(|| self.page()),
            visited: false,
        })
    }

    fn page(&mut self) -> u64 {
        TAIL_PAGES.start + self.rng.below(TAIL_PAGES.end - TAIL_PAGES.start)
    }

    fn append(&mut self, (kind, body): (u8, Vec<u8>)) {
        push(&mut self.packer, self.seq, (kind, &body));
        self.seq += 1;
        if self.odds(4) {
            self.packer.seal();
        }
    }

    fn removal(&mut self, old: &CaptureEntry, cause: Cause, new: Option<Joins>) -> (u8, Vec<u8>) {
        if self.rng.below(4) < self.short {
            return short_body(old, cause, self.session, new);
        }
        let (kind, mut body) = remove(old, cause).body().unwrap();
        let Some((new, place)) = new else {
            return (kind, body);
        };
        body.extend(match place {
            Some(unit) => placed_body(new, unit),
            None => Record::Insert(new.clone()).body().unwrap().1,
        });
        (if place.is_some() { 5 } else { 3 }, body)
    }

    fn remove(&mut self, slot: usize) -> Entry {
        let gone = self.pool.members.remove(&slot).unwrap();
        self.left.push(gone.name());
        self.leaving.push(gone.clone());
        gone
    }

    fn publish(&mut self, key: Key, old: Option<usize>) -> Option<usize> {
        let new = self.fresh(key)?;
        let old = old.map(|slot| self.remove(slot).row);
        let joins = (&new.row, new.place);
        let record = match (&old, new.place) {
            (Some(old), _) => self.removal(old, Cause::Evict, Some(joins)),
            (None, None) => Record::Insert(new.row.clone()).body().unwrap(),
            (None, Some(unit)) => (4, placed_body(&new.row, unit)),
        };
        self.append(record);
        let slot = new.row.slot();
        self.pool.members.insert(slot, new);
        Some(slot)
    }

    fn end(&mut self, slot: usize) {
        let cause = [Cause::Evict, Cause::Invalidate, Cause::Expire][self.rng.below(3) as usize];
        let gone = self.remove(slot);
        let record = self.removal(&gone.row, cause, None);
        self.append(record);
    }

    fn shift(&mut self, slot: usize) {
        let to = self.page();
        let Some(member) = self.pool.members.get_mut(&slot) else {
            return;
        };
        let name = member.name();
        if let Some(from) = member.place.replace(to) {
            let body = move_body(&member.row, from, to);
            self.moves.push((name, to));
            self.append((6, body));
        } else {
            member.place = None;
        }
    }

    fn slot_of(&self, key: Key) -> Option<usize> {
        let mut members = self.pool.members.iter();
        members.find_map(|(&slot, entry)| (entry.row.key == key).then_some(slot))
    }

    fn step(&mut self, keys: u64) {
        let again = self.last.filter(|_| self.rng.below(3) == 0);
        let key = again.unwrap_or_else(|| key(self.rng.below(keys)));
        self.last = Some(key);
        let Some(slot) = self.slot_of(key) else {
            if self.drains && !self.odds(4) {
                return;
            }
            if let Some(slot) = self.publish(key, None)
                && self.odds(5)
            {
                self.end(slot);
            }
            return;
        };
        match self.rng.below(10) {
            _ if self.drains => self.end(slot),
            0..=2 => {
                self.end(slot);
                if self.odds(3) {
                    self.publish(key, None);
                }
            }
            3..=6 => {
                if self.odds(3) {
                    self.shift(slot);
                }
                let Some(slot) = self.publish(key, Some(slot)) else {
                    return;
                };
                match self.rng.below(6) {
                    0 => self.end(slot),
                    1 => drop(self.publish(key, Some(slot))),
                    2 => self.shift(slot),
                    _ => {}
                }
            }
            _ => self.shift(slot),
        }
    }

    fn commit(&mut self) -> Range<u64> {
        self.packer.seal();
        let first = self.lsn;
        for mut payload in self.packer.sealed.drain(..) {
            name(&mut payload, self.lsn - first);
            if self.lsn.is_multiple_of(2) {
                payload = in_runs(self.session, payload);
            }
            self.landed.insert(self.lsn, payload);
            self.lsn += 1;
        }
        for gone in std::mem::take(&mut self.leaving) {
            self.pool.give_back(&gone);
        }
        first..self.lsn
    }

    fn command(&mut self, keys: u64) -> Range<u64> {
        for _ in 0..1 + self.rng.below(6) {
            self.step(keys);
        }
        self.commit()
    }

    fn image(&self, session: u64, lsn: u64, payload: &[u8]) -> Image {
        let block = Block {
            shard: shard(),
            session,
            lsn,
        };
        let mut unit = Box::new([0; UNIT_LEN]);
        seal_under(Crc32c::detect(), self.write, block, payload, &mut unit);
        unit
    }

    fn sealed(&self, lsn: u64) -> Image {
        self.image(self.session, lsn, &self.landed[&lsn])
    }

    fn beneath(&mut self, lsn: u64) -> Image {
        let member = self.pool.members.values().next().cloned();
        let Some(member) = member.filter(|_| self.rng.below(2) == 0) else {
            return Box::new([0; UNIT_LEN]);
        };
        let (kind, body) = remove(&member.row, Cause::Evict).body().unwrap();
        let mut packer = Packer::under(self.write);
        push(&mut packer, 0, (kind, &body));
        packer.seal();
        self.image(GENERATION | 2, lsn - REGION, &packer.sealed[0])
    }
}

fn key(at: u64) -> Key {
    let mut rng = SplitMix64::new(at);
    let words = [(); 4].map(|()| rng.next_u64().to_le_bytes());
    words.as_flattened().try_into().unwrap()
}

fn drawn(seed: u64) -> Log {
    let mut rng = SplitMix64::new(seed);
    let slots = [8, 24, 60, 130][rng.below(4) as usize];
    let keys = slots as u64 * 3 / 2;
    let full = rng.below(2) == 0;
    let start = REGION + 100 + rng.below(50);
    let write = match rng.below(3) {
        0 => BlockWrite::Sealed,
        _ => BlockWrite::Atomic,
    };
    let mut writer = Writer {
        write,
        drains: rng.below(6) == 0,
        tails: rng.below(4) > 0,
        short: [0, 2, 2, 4][rng.below(4) as usize],
        session: checkpoint().session,
        issued: 0,
        pool: Pool {
            members: BTreeMap::new(),
            slots: (0..slots).collect(),
            cells: (0..3 * slots as u64).collect(),
        },
        leaving: Vec::new(),
        left: Vec::new(),
        moves: Vec::new(),
        last: None,
        packer: Packer::under(write),
        seq: 0,
        lsn: start,
        landed: BTreeMap::new(),
        rng,
    };
    let held = if full {
        slots as u64
    } else {
        1 + writer.rng.below(slots as u64)
    };
    for at in 0..held {
        let entry = writer.fresh(key(at)).unwrap();
        writer.pool.members.insert(entry.row.slot(), entry);
    }
    for _ in 0..writer.rng.below(3) {
        writer.command(keys);
    }
    if writer.odds(2) {
        writer.step(keys);
        writer.packer.seal();
    }
    let cut = writer.lsn + writer.packer.sealed.len() as u64;
    let mut rows: Vec<Entry> = writer.pool.members.values().cloned().collect();
    let mut saved = 0;
    (writer.left, writer.moves) = (Vec::new(), Vec::new());
    let (mut chain, mut medium, mut seen) = (Vec::new(), BTreeMap::new(), Vec::new());
    let tenures = 1 + writer.rng.below(3);
    for tenure in 1..=tenures {
        let from = if tenure == 1 { start } else { writer.lsn };
        for _ in 0..1 + writer.rng.below(6) {
            writer.command(keys);
        }
        let whole = writer.lsn;
        medium.extend((from..whole).map(|lsn| (lsn, writer.sealed(lsn))));
        let standing = writer.pool.clone();
        if !writer.odds(4) {
            for _ in 0..if writer.drains { slots } else { 0 } {
                writer.step(keys);
            }
            let flight = writer.command(keys);
            for lsn in flight.clone() {
                let (image, under) = (writer.sealed(lsn), writer.beneath(lsn));
                let mut torn = image.clone();
                let edge = 512 * (1 + writer.rng.below(7) as usize);
                let old = [0..edge, edge..UNIT_LEN][writer.rng.below(2) as usize].clone();
                torn[old.clone()].copy_from_slice(&under[old]);
                let ends = lsn == whole && tenure < tenures;
                let read = match writer.rng.below(4) {
                    0 if torn != image => {
                        seen.extend((tenure == tenures).then_some("a torn block"));
                        torn
                    }
                    2.. if !ends => image.clone(),
                    _ => under,
                };
                if read != image {
                    writer.landed.remove(&lsn);
                }
                medium.insert(lsn, read);
            }
            let landed = writer.landed.range(flight.clone()).count() as u64;
            let part = (1..flight.end - flight.start).contains(&landed);
            seen.extend((part && tenure == tenures).then_some("an end inside a command"));
        }
        let end = writer.lsn + writer.rng.below(6);
        for lsn in writer.lsn..end {
            let under = writer.beneath(lsn);
            let older = tenure == tenures && under[..] != [0; UNIT_LEN];
            seen.extend(older.then_some("an older tenure's block behind the end"));
            medium.insert(lsn, under);
        }
        let low = from.max(cut);
        chain.push(Suffix {
            session: writer.session,
            start: from,
            certified: match tenure == tenures {
                true => low + writer.rng.below(whole - low + 1),
                false => whole,
            },
            end,
        });
        if tenure == 1 {
            let (left, moves) = (writer.left.clone(), writer.moves.clone());
            saved = copied(&mut writer.rng, &mut rows, &left, &moves);
        }
        (writer.pool, writer.lsn) = (standing, end);
        writer.session += 2;
        for _ in 0..writer.rng.below(4) {
            let slots: Vec<usize> = writer.pool.members.keys().copied().collect();
            let at = writer.rng.below(slots.len().max(1) as u64) as usize;
            if let Some(slot) = slots.get(at).filter(|_| tenure < tenures) {
                let ended = writer.pool.members.remove(slot).unwrap();
                writer.pool.give_back(&ended);
                seen.push("an entry whose life ended between two tenures");
            }
        }
    }
    if rows.len() == slots {
        seen.push("a table full to its last slot");
    }
    if writer
        .landed
        .get(&cut)
        .is_some_and(|payload| payload[9] > 0)
    {
        seen.push("a cut inside a command");
    }
    if write == BlockWrite::Sealed {
        seen.push("the sealed form of a block");
    }
    let mut replayed = writer.landed.range(cut..).map(|(_, payload)| payload);
    if replayed.any(|payload| payload[8] > 0 && payload[10] == 9) {
        seen.push("a block that opens with a run");
    }
    let units = encoded(write, &rows, writer.tails);
    Log {
        write,
        slots,
        tails: writer.tails,
        rows,
        saved,
        units,
        cut,
        chain,
        landed: writer.landed,
        medium,
        seen,
    }
}

fn copied(rng: &mut SplitMix64, rows: &mut [Entry], left: &[Name], moves: &[(Name, u64)]) -> usize {
    for row in rows.iter_mut() {
        let name = row.name();
        let units = moves.iter().filter(|moved| moved.0 == name);
        let seen = units.take(rng.below(3) as usize).last();
        row.place = seen.map(|moved| moved.1).or(row.place);
        row.visited = rng.below(3) == 0;
    }
    let most = left.len() as u64;
    let saved = &left[..rng.below(2 * most + 1).min(most) as usize];
    let behind = |row: &Entry| saved.iter().position(|gone| *gone == row.name());
    rows.sort_by_key(|row| behind(row).map_or(0, |at| at + 1));
    rows.iter().filter(|row| behind(row).is_some()).count()
}

fn encoded(write: BlockWrite, rows: &[Entry], tails: bool) -> Units {
    let (mut cut, budget) = (Cut::new(), EngineBudget::unlimited());
    for entry in rows {
        let captured = Captured {
            visited: entry.visited,
            place: entry.place.and_then(TailPlace::new),
        };
        cut.push_captured(&entry.row, captured, &budget).unwrap();
    }
    cut.state_marks();
    if tails {
        cut.state_places(PAYLOAD);
    }
    let seal = (Crc32c::detect(), write);
    let counted = (&cut, cut.counted());
    encode_counted(seal, checkpoint(), counted, u32::MAX, &mut Vec::new()).unwrap()
}

fn window(said: &Said, length: u64) -> (usize, u64) {
    (said.level, said.lsn / length)
}

const FAULTS: [&str; 6] = [
    "a removal in the last window skipped",
    "an entry of an earlier window left standing over a later one",
    "a window's end one record short",
    "a move applied to the old unit",
    "the first record of a window counted to the one before",
    "a short removal skipped",
];

fn planted(fault: usize, records: &[Said], length: u64) -> Vec<Said> {
    let mut records = records.to_vec();
    let place = |said: &Said| window(said, length);
    let edges: Vec<usize> = (1..records.len())
        .filter(|&at| place(&records[at - 1]) != place(&records[at]))
        .collect();
    match fault {
        0 => {
            let from = edges.last().copied().unwrap_or(0);
            let last = records[from..].iter_mut().rfind(|said| said.gone.is_some());
            if let Some(said) = last {
                said.gone = None;
            }
        }
        1 => {
            let mut first: BTreeMap<Key, (usize, u64)> = BTreeMap::new();
            records.retain(|said| {
                let new = said.new.as_ref().map(|new| new.row.key);
                new.is_none_or(|key| *first.entry(key).or_insert(place(said)) == place(said))
            });
        }
        2 => {
            for &edge in edges.iter().rev() {
                records.remove(edge - 1);
            }
            records.pop();
        }
        3 => {
            for (_, from, to) in records.iter_mut().filter_map(|said| said.moved.as_mut()) {
                *to = *from;
            }
        }
        4 => edges.iter().for_each(|&edge| records.swap(edge - 1, edge)),
        _ => {
            for said in &mut records {
                said.gone = said.gone.filter(|gone| gone.1.is_some());
            }
        }
    }
    records
}

const KINDS: [&str; 14] = [
    "a removal",
    "a key replaced twice in one window",
    "a key that two windows name",
    "a removal in the window behind the one that published its entry",
    "a publication in the window behind the one that removed its key's entry",
    "a replace and a move of one key in one window",
    "a fill refused with its record in the log",
    "an entry whose record spans two blocks",
    "a short removal of an entry of its own block's session",
    "a short removal of an entry of an earlier session",
    "a short removal of an entry of the checkpoint",
    "a short removal of an entry that a move touched ahead of it",
    "a short removal that brings an entry with a place",
    "a removal of each form",
];

fn kinds(log: &Log, records: &[Said], length: u64) -> Vec<&'static str> {
    let place = |said: &Said| window(said, length);
    let new = |said: &Said| said.new.as_ref().map(Entry::name);
    let rows = log.rows.iter().map(Entry::name);
    let names: Vec<Name> = rows.chain(records.iter().filter_map(new)).collect();
    let named = |said: &Said| {
        let moved = said.moved.as_ref().map(|moved| moved.0);
        let gone = || {
            let gone = said.gone.as_ref();
            gone.and_then(|gone| names.iter().find(|name| takes(gone, name)).copied())
        };
        new(said).or(moved).or_else(gone).map(|name| name.0)
    };
    let mut seen = [false; KINDS.len()];
    let short = |said: &Said| said.gone.filter(|gone| gone.1.is_none());
    let long = |said: &Said| said.gone.is_some_and(|gone| gone.1.is_some());
    for (at, said) in records.iter().enumerate() {
        if let Some(gone) = short(said) {
            let own = gone.0[1] == log.chain[said.level].session;
            let moves = records[..at].iter().filter_map(|said| said.moved.as_ref());
            seen[8] |= own;
            seen[9] |= !own;
            seen[10] |= log.rows.iter().any(|row| takes(&gone, &row.name()));
            seen[11] |= moves.map(|moved| moved.0).any(|name| takes(&gone, &name));
            seen[12] |= said.new.as_ref().is_some_and(|new| new.place.is_some());
            seen[13] |= records.iter().any(long);
        }
        seen[0] |= said.gone.is_some() && said.new.is_none();
        seen[7] |= said
            .new
            .as_ref()
            .is_some_and(|new| new.row.extents.len() >= 400);
        for later in records[at + 1..]
            .iter()
            .filter(|later| named(later).is_some() && named(later) == named(said))
        {
            let (one, next) = (place(said) == place(later), said.level == later.level);
            let next = next && place(later).1 == place(said).1 + 1;
            let ends = (new(said).zip(later.gone)).is_some_and(|(new, gone)| takes(&gone, &new));
            let ends = ends && later.new.is_none();
            let replaces = |said: &Said| said.gone.is_some() && said.new.is_some();
            let moves = replaces(said) && later.moved.is_some();
            seen[1] |= one && replaces(said) && replaces(later);
            seen[2] |= !one;
            seen[3] |= next && ends;
            seen[4] |= next && said.gone.is_some() && said.new.is_none() && later.new.is_some();
            seen[5] |= one && (moves || replaces(later) && said.moved.is_some());
            seen[6] |= ends && std::ptr::eq(later, &records[at + 1]);
        }
    }
    let kinds = KINDS.into_iter().zip(seen);
    let mut kinds: Vec<_> = kinds.filter(|kind| kind.1).map(|kind| kind.0).collect();
    kinds.extend(&log.seen);
    if !log.cut.is_multiple_of(length) {
        kinds.push("a cut inside a window");
    }
    let entries = records.iter().filter(|said| said.new.is_some()).count();
    if entries > 0 && log.saved > entries {
        kinds.push("a side list longer than the suffix's entries");
    }
    if log.saved > records.len() {
        kinds.push("a side list longer than the suffix's whole records");
    }
    kinds.sort_unstable();
    kinds.dedup();
    kinds
}

#[test]
fn drawn_logs_load_the_table_that_their_records_give_one_after_another() {
    let mut seen: BTreeMap<&str, u64> = BTreeMap::new();
    let mut caught = [[0; FAULTS.len()]; LENGTHS.len()];
    for seed in 0..LOGS {
        let log = drawn(seed);
        let records = said(&log);
        let table = folded(&log.rows, &records);
        for kind in kinds(&log, &records, 7) {
            *seen.entry(kind).or_default() += 1;
        }
        for (at, length) in LENGTHS.into_iter().enumerate() {
            let ahead = (seed as usize + at) % 3;
            let late = [Late::Neither, Late::Lists, Late::Rest][(seed as usize / 3 + at) % 3];
            let case = format!(
                "seed {seed}, reads of {length}, {ahead} halves of the slot first, late {late:?}"
            );
            let read = loaded(&log, length, (ahead, late), &case);
            let first = read.iter().zip(&table).position(|(a, b)| a != b);
            let rows = (read.len(), table.len());
            assert!(
                read == table,
                "{case}: {rows:?} rows, the first difference at {first:?}"
            );
            for (fault, caught) in caught[at].iter_mut().enumerate() {
                *caught += u64::from(folded(&log.rows, &planted(fault, &records, length)) != table);
            }
        }
    }
    let drawn = [
        "a cut inside a command",
        "a cut inside a window",
        "a side list longer than the suffix's entries",
        "a side list longer than the suffix's whole records",
        "a table full to its last slot",
        "a block that opens with a run",
        "a torn block",
        "an end inside a command",
        "an entry whose life ended between two tenures",
        "an older tenure's block behind the end",
        "the sealed form of a block",
    ];
    for kind in KINDS.iter().chain(&drawn) {
        let logs = seen.get(kind).copied().unwrap_or(0);
        assert!(logs >= LOGS / 50, "premise: {logs} logs hold {kind}");
    }
    for (length, caught) in LENGTHS.iter().zip(&caught[..3]) {
        for (fault, logs) in FAULTS.iter().zip(caught) {
            assert!(
                *logs >= LOGS / 50,
                "windows of {length}: {logs} tables tell {fault}"
            );
        }
    }
}
