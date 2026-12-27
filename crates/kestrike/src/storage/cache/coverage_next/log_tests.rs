use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;

use crate::failover::records::{CoveragePage, Record};
use crate::net::ownership::Shard;
use crate::storage::cache::coverage::{ENTRY_LEN, SHRINKS, page_of};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key, Outcome, Read, Store, StoreError, Write};
use crate::storage::store_tests::shard;

type Chunk = [u8; ENTRY_LEN];
type Seg = (u64, u64);

const MAGIC: u64 = 0x5348_5244_4C4F_4731;
const FIRST_TENURE: u64 = 3;

#[derive(Default, Clone, Copy, Debug)]
struct Count {
    requests: u64,
    calls: u64,
    write_units: u64,
    read_units: u64,
    bytes_out: u64,
    bytes_in: u64,
}

impl Count {
    fn since(self, earlier: Self) -> Self {
        Self {
            requests: self.requests - earlier.requests,
            calls: self.calls - earlier.calls,
            write_units: self.write_units - earlier.write_units,
            read_units: self.read_units - earlier.read_units,
            bytes_out: self.bytes_out - earlier.bytes_out,
            bytes_in: self.bytes_in - earlier.bytes_in,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Stop {
    Cut,
    Deposed,
}

/// The head record's body. `floor` blocks every version at or below it, `folded` is the highest version a fold
/// moved into a base, `runs` names the segments a start reads as ranges of one tenure's numbers, and `inline` holds
/// the batches whose segment write is not yet acknowledged.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
struct Head {
    next: u64,
    floor: u64,
    folded: u64,
    runs: Vec<(u64, u64, u64)>,
    inline: Vec<(Seg, Vec<Chunk>)>,
}

/// A blocked set: a floor and the entries above it.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
struct Held {
    floor: u64,
    entries: BTreeSet<Chunk>,
}

impl Held {
    fn of(floor: u64, entries: impl Iterator<Item = Chunk>) -> Self {
        Self {
            floor,
            entries: entries.filter(|entry| high_of(entry) > floor).collect(),
        }
    }

    fn blocks(&self, entry: &Chunk) -> bool {
        high_of(entry) <= self.floor || self.entries.contains(entry)
    }

    fn within(&self, other: &Self) -> bool {
        self.floor <= other.floor && self.entries.iter().all(|entry| other.blocks(entry))
    }
}

fn word(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at * 8..at * 8 + 8].try_into().expect("a word"))
}

fn high_of(entry: &Chunk) -> u64 {
    word(entry, 5)
}

fn meta(words: &[u64]) -> Chunk {
    let mut bytes = [0_u8; ENTRY_LEN];
    for (at, value) in words.iter().enumerate() {
        bytes[at * 8..at * 8 + 8].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

impl Head {
    fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        let (runs, inline) = (self.runs.len() as u64, self.inline.len() as u64);
        bytes.extend_from_slice(&meta(&[
            MAGIC,
            self.next,
            runs,
            inline,
            self.floor,
            self.folded,
        ]));
        for &(tenure, from, to) in &self.runs {
            bytes.extend_from_slice(&meta(&[tenure, from, to]));
        }
        for ((tenure, n), batch) in &self.inline {
            bytes.extend_from_slice(&meta(&[*tenure, *n, batch.len() as u64]));
            batch
                .iter()
                .for_each(|entry| bytes.extend_from_slice(entry));
        }
        bytes
    }

    fn decode(bytes: &[u8]) -> Self {
        if bytes.is_empty() {
            return Self::default();
        }
        let parts = bytes.as_chunks::<ENTRY_LEN>().0;
        assert_eq!(word(&parts[0], 0), MAGIC, "a head");
        let (runs, inline) = (word(&parts[0], 2) as usize, word(&parts[0], 3) as usize);
        let (next, floor, folded) = (word(&parts[0], 1), word(&parts[0], 4), word(&parts[0], 5));
        let mut head = Self {
            next,
            floor,
            folded,
            ..Self::default()
        };
        let mut at = 1;
        for _ in 0..runs {
            head.runs.push((
                word(&parts[at], 0),
                word(&parts[at], 1),
                word(&parts[at], 2),
            ));
            at += 1;
        }
        for _ in 0..inline {
            let (seg, len) = (
                (word(&parts[at], 0), word(&parts[at], 1)),
                word(&parts[at], 2) as usize,
            );
            head.inline
                .push((seg, parts[at + 1..at + 1 + len].to_vec()));
            at += 1 + len;
        }
        head
    }

    fn named(&self) -> impl Iterator<Item = Seg> + '_ {
        self.runs
            .iter()
            .flat_map(|&(tenure, from, to)| (from..to).map(move |n| (tenure, n)))
    }

    fn names(&self, seg: Seg) -> bool {
        self.runs
            .iter()
            .any(|&(tenure, from, to)| tenure == seg.0 && (from..to).contains(&seg.1))
    }

    fn held(&self, seg: Seg) -> Option<&Vec<Chunk>> {
        self.inline
            .iter()
            .find(|(inline, _)| *inline == seg)
            .map(|(_, batch)| batch)
    }

    fn name(&mut self, seg: Seg) {
        match self
            .runs
            .iter_mut()
            .find(|run| run.0 == seg.0 && run.2 == seg.1)
        {
            Some(run) => run.2 += 1,
            None => self.runs.push((seg.0, seg.1, seg.1 + 1)),
        }
    }

    fn unname(&mut self, seg: Seg) {
        let found = self
            .runs
            .iter()
            .position(|run| run.0 == seg.0 && (run.1..run.2).contains(&seg.1));
        let Some(at) = found else {
            return;
        };
        let (tenure, from, to) = self.runs[at];
        if seg.1 == from {
            self.runs[at].1 += 1;
        } else if seg.1 + 1 == to {
            self.runs[at].2 -= 1;
        } else {
            self.runs[at].2 = seg.1;
            self.runs.insert(at + 1, (tenure, seg.1 + 1, to));
        }
        self.runs.retain(|run| run.1 < run.2);
    }
}

/// One tenure's view of a shard: the head it holds, the segments and the bases it has read, and its counts. `plant`
/// selects a wrong form; 0 is the rule.
struct Tenure {
    client: Client<Shared, MemLog>,
    raw: Shared,
    shard: Shard,
    pages: u16,
    fence: u64,
    head: Option<Read<CoveragePage>>,
    hv: Head,
    base: Vec<Option<Read<CoveragePage>>>,
    segs: BTreeMap<Seg, Vec<Chunk>>,
    durable: BTreeSet<Seg>,
    sent: BTreeSet<Seg>,
    mine: u64,
    count: Count,
    budget: u64,
    acked: Vec<Chunk>,
    plant: u8,
    order: u8,
    lose: Option<u64>,
    fold_at: usize,
    compact_at: usize,
    pend: usize,
    compact_units: u64,
    merges: u64,
    track: bool,
    missing: u64,
    commits: u64,
    folds: u64,
    base_commits: u64,
    base_refusals: u64,
    exists: u64,
    commit_units: u64,
    fold_units: u64,
    floored: bool,
    sent_floor: u64,
    swept: u64,
    raises: u64,
    dropped: u64,
    raise_units: u64,
    moved: bool,
}

fn mix(n: u64) -> u64 {
    let mut z = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn chunk(head: u64, tail: u64) -> Chunk {
    let mut bytes = [0xA5_u8; ENTRY_LEN];
    bytes[..8].copy_from_slice(&head.to_le_bytes());
    bytes[8..16].copy_from_slice(&tail.to_be_bytes());
    bytes[32..40].copy_from_slice(&3_u64.to_le_bytes());
    bytes[40..48].copy_from_slice(&5_u64.to_le_bytes());
    bytes
}

fn chunk_at(head: u64, tail: u64, high: u64) -> Chunk {
    let mut bytes = chunk(head, tail);
    bytes[32..40].copy_from_slice(&1_u64.to_le_bytes());
    bytes[40..48].copy_from_slice(&high.to_le_bytes());
    bytes
}

fn page_of_chunk(entry: &Chunk, pages: u16) -> u16 {
    let key: &[u8; 32] = entry[..32].try_into().expect("a key");
    page_of(key, NonZeroU16::new(pages).expect("pages"))
}

fn chunks(bytes: &[u8]) -> impl Iterator<Item = Chunk> + '_ {
    bytes.as_chunks::<ENTRY_LEN>().0.iter().copied()
}

fn units(bytes: usize, unit: usize) -> u64 {
    bytes.max(1).div_ceil(unit) as u64
}

impl Tenure {
    fn new(store: &Shared, pages: u16, fence: u64) -> Self {
        Self {
            client: Client::open(store.clone(), MemLog::default()).expect("the log reloads"),
            raw: store.clone(),
            shard: shard(),
            pages,
            fence,
            head: None,
            hv: Head::default(),
            base: vec![None; usize::from(pages)],
            segs: BTreeMap::new(),
            durable: BTreeSet::new(),
            sent: BTreeSet::new(),
            mine: 0,
            count: Count::default(),
            budget: u64::MAX,
            acked: Vec::new(),
            plant: 0,
            order: 0,
            lose: None,
            fold_at: 0,
            compact_at: 0,
            pend: 0,
            compact_units: 0,
            merges: 0,
            track: true,
            missing: 0,
            commits: 0,
            folds: 0,
            base_commits: 0,
            base_refusals: 0,
            exists: 0,
            commit_units: 0,
            fold_units: 0,
            floored: false,
            sent_floor: 0,
            swept: 0,
            raises: 0,
            dropped: 0,
            raise_units: 0,
            moved: false,
        }
    }

    fn head_key(&self) -> Key {
        Key::Page(self.shard, self.pages)
    }

    fn seg_key(&self, seg: Seg) -> Key {
        let space =
            u32::try_from(100 + seg.0 * 1000 + (seg.1 >> 16)).expect("a segment's key space");
        Key::Page(
            Shard::new(space).expect("a nonzero shard"),
            (seg.1 & 0xFFFF) as u16,
        )
    }

    fn spend(&mut self) -> Result<(), Stop> {
        if self.budget == 0 {
            return Err(Stop::Cut);
        }
        self.budget -= 1;
        self.count.requests += 1;
        Ok(())
    }

    fn read(&mut self, key: Key) -> Result<Option<Read<CoveragePage>>, Stop> {
        self.spend()?;
        match self.client.read::<CoveragePage>(key) {
            Ok(read) => {
                let len = read.value().encoded_len();
                self.count.read_units += units(len, 4096);
                self.count.bytes_in += len as u64;
                Ok(Some(read))
            }
            Err(StoreError::Absent) => {
                self.count.read_units += 1;
                Ok(None)
            }
            Err(other) => panic!("a read ended {other:?}"),
        }
    }

    fn write(
        &mut self,
        read: &Read<CoveragePage>,
        next: CoveragePage,
    ) -> Result<Option<Read<CoveragePage>>, Stop> {
        self.spend()?;
        let len = next.encoded_len();
        self.count.write_units += units(len.max(read.value().encoded_len()), 1024);
        self.count.bytes_out += len as u64;
        match self.client.replace(read, next) {
            Ok(written) => Ok(Some(written)),
            Err(StoreError::Refused(_)) => Ok(None),
            Err(other) => panic!("a write ended {other:?}"),
        }
    }

    fn create(&mut self, seg: Seg, batch: &[Chunk]) -> Result<(), Stop> {
        self.spend()?;
        let value = CoveragePage {
            fence: self.fence,
            saturated: false,
            entries: batch.concat(),
        };
        let len = value.encoded_len();
        self.count.write_units += units(len, 1024);
        self.count.bytes_out += len as u64;
        match self
            .raw
            .write(&self.seg_key(seg), &Write::Create(value.encode()))
        {
            Outcome::Committed(_) => {}
            Outcome::NotCommitted(_) => self.exists += 1,
            other => panic!("a create ended {other:?}"),
        }
        self.durable.insert(seg);
        Ok(())
    }

    /// HEAD-FENCE: reads the head and sets the tenure's fence by a write on the read version. The write keeps the
    /// floor, `folded`, every name and every inline batch.
    fn fence_head(&mut self) -> Result<(), Stop> {
        loop {
            let read = self.read(self.head_key())?.expect("a head");
            if read.value().fence > self.fence {
                return Err(Stop::Deposed);
            }
            let mut next = CoveragePage {
                fence: self.fence,
                ..read.value().clone()
            };
            if self.plant == 12 {
                let mut reset = Head::decode(&next.entries);
                reset.floor = 0;
                next.entries = reset.encode();
            }
            self.count.calls += 2;
            if let Some(written) = self.write(&read, next)? {
                self.hv = Head::decode(&written.value().entries);
                self.sent_floor = self.sent_floor.max(self.hv.floor);
                self.moved = !written.value().entries.is_empty();
                self.head = Some(written);
                for (seg, batch) in self.hv.inline.clone() {
                    self.segs.insert(seg, batch);
                }
                return Ok(());
            }
        }
    }

    fn load_segments(&mut self) -> Result<(), Stop> {
        let wanted: Vec<Seg> = self
            .hv
            .named()
            .filter(|seg| !self.segs.contains_key(seg))
            .collect();
        self.count.calls += wanted.len().div_ceil(16) as u64;
        for seg in wanted {
            match self.read(self.seg_key(seg))? {
                Some(read) => {
                    self.segs
                        .insert(seg, chunks(&read.value().entries).collect());
                    self.durable.insert(seg);
                }
                None => {
                    self.missing += 1;
                    self.segs.insert(seg, Vec::new());
                }
            }
        }
        Ok(())
    }

    fn read_bases(&mut self) -> Result<(), Stop> {
        self.count.calls += u64::from(self.pages).div_ceil(16);
        for page in 0..self.pages {
            let read = self.read(Key::Page(self.shard, page))?.expect("a base");
            self.base[usize::from(page)] = Some(read);
        }
        Ok(())
    }

    fn reads_bases(&self) -> bool {
        !self.floored || (self.plant != 17 && self.hv.folded > self.hv.floor)
    }

    fn load_bases(&mut self) -> Result<(), Stop> {
        if self.reads_bases() {
            self.read_bases()
        } else {
            Ok(())
        }
    }

    /// A start in the head's form: the fence, each named segment that the head does not hold inline, and every base
    /// where `folded` stands above the floor (SKIP-BASES).
    fn start(&mut self) -> Result<(), Stop> {
        self.fence_head()?;
        self.load_segments()?;
        self.load_bases()
    }

    /// The page form's fence: reads each page and sets the tenure's fence in it by a write on the read version.
    fn page_fence(&mut self) -> Result<(), Stop> {
        self.count.calls += 2 * u64::from(self.pages).div_ceil(16);
        for page in 0..self.pages {
            loop {
                let read = self.read(Key::Page(self.shard, page))?.expect("a page");
                if read.value().fence > self.fence {
                    return Err(Stop::Deposed);
                }
                let next = CoveragePage {
                    fence: self.fence,
                    ..read.value().clone()
                };
                if let Some(written) = self.write(&read, next)? {
                    self.base[usize::from(page)] = Some(written);
                    break;
                }
            }
        }
        Ok(())
    }

    /// The page form's commit: writes each page that holds an entry of `batch` and acknowledges a page's entries at
    /// its write.
    fn page_commit(&mut self, batch: &[Chunk]) -> Result<(), Stop> {
        let mut by_page: BTreeMap<u16, Vec<Chunk>> = BTreeMap::new();
        for entry in batch {
            by_page
                .entry(page_of_chunk(entry, self.pages))
                .or_default()
                .push(*entry);
        }
        self.count.calls += (by_page.len() as u64).div_ceil(16);
        for (page, entries) in by_page {
            let at = usize::from(page);
            loop {
                let base = self.base[at].clone().expect("a fenced page");
                let mut next = base.value().clone();
                entries
                    .iter()
                    .for_each(|entry| next.entries.extend_from_slice(entry));
                if let Some(written) = self.write(&base, next)? {
                    self.base[at] = Some(written);
                    self.acked.extend_from_slice(&entries);
                    break;
                }
                let read = self.read(Key::Page(self.shard, page))?.expect("a page");
                if read.value().fence > self.fence {
                    return Err(Stop::Deposed);
                }
                self.base[at] = Some(read);
            }
        }
        Ok(())
    }

    /// A start of a build that reads both forms: the head's fence first, then the head's form where the head holds a
    /// body and the page form where it holds none.
    fn start_any(&mut self) -> Result<(), Stop> {
        if self.plant == 21 {
            let read = self.read(self.head_key())?.expect("a head");
            if read.value().entries.is_empty() {
                self.head = Some(read);
                return self.page_fence();
            }
        }
        self.fence_head()?;
        if self.moved {
            self.load_segments()?;
            return self.load_bases();
        }
        if self.plant == 22 {
            self.read_bases()
        } else {
            self.page_fence()
        }
    }

    /// The move: one write of the head on its version, from no body to a body with no name and `folded` at the
    /// highest version the pages hold.
    fn convert(&mut self) -> Result<(), Stop> {
        assert!(!self.moved, "a head that holds a body");
        let held = self
            .base
            .iter()
            .flatten()
            .flat_map(|read| chunks(&read.value().entries));
        let top = held.map(|entry| high_of(&entry)).max().unwrap_or(0);
        let body = Head {
            folded: if self.plant == 23 { 0 } else { top },
            ..Head::default()
        };
        let head = self.head.clone().expect("a read head");
        let value = CoveragePage {
            entries: body.encode(),
            ..head.value().clone()
        };
        self.count.calls += 1;
        match self.write(&head, value)? {
            Some(written) => {
                self.head = Some(written);
                self.hv = body;
                self.moved = true;
                Ok(())
            }
            None => self.deposed(),
        }
    }

    fn deposed(&mut self) -> Result<(), Stop> {
        let read = self.read(self.head_key())?.expect("a head");
        assert!(
            read.value().fence > self.fence,
            "a head write failed under the tenure's own fence"
        );
        Err(Stop::Deposed)
    }

    fn put_segment(&mut self, seg: Seg, batch: &[Chunk]) -> Result<(), Stop> {
        if self.lose == Some(seg.1) {
            self.lose = None;
            return self.spend();
        }
        self.create(seg, batch)
    }

    /// COMMIT-AT-HEAD and SPILL-ORDER: one call writes the head with the batch inline under a new name and creates the
    /// batch's segment. The batch is acknowledged at the head's acknowledged write. An inline batch leaves the head
    /// behind its segment's acknowledged create.
    fn commit(&mut self, batch: &[Chunk]) -> Result<(), Stop> {
        let before = self.count.write_units;
        if self.plant != 2 {
            let inline = self
                .hv
                .inline
                .iter()
                .filter(|(seg, _)| !self.durable.contains(seg));
            let waiting: Vec<(Seg, Vec<Chunk>)> = inline.cloned().collect();
            for (seg, held) in waiting {
                self.create(seg, &held)?;
            }
        }
        let seg = if self.plant == 4 {
            (0, self.hv.next)
        } else {
            (self.fence, self.mine)
        };
        self.mine += 1;
        let mut next = self.hv.clone();
        let spilled = if self.plant == 2 {
            &self.sent
        } else {
            &self.durable
        };
        next.inline.retain(|(inline, _)| !spilled.contains(inline));
        next.next += 1;
        next.name(seg);
        next.inline.push((seg, batch.to_vec()));
        self.segs.insert(seg, batch.to_vec());
        self.sent.insert(seg);
        self.count.calls += 1;
        let seg_first = self.order == 1 || self.plant == 1;
        if seg_first {
            self.put_segment(seg, batch)?;
            if self.plant == 1 {
                self.acked.extend_from_slice(batch);
            }
        }
        let head = self.head.clone().expect("a fenced head");
        let value = CoveragePage {
            entries: next.encode(),
            ..head.value().clone()
        };
        let written = self.write(&head, value)?;
        if !seg_first {
            self.put_segment(seg, batch)?;
        }
        self.commit_units += self.count.write_units - before;
        let Some(written) = written else {
            return self.deposed();
        };
        self.head = Some(written);
        self.hv = next;
        self.commits += 1;
        if self.plant != 1 {
            self.acked.extend_from_slice(batch);
        }
        if self.compact_at > 0 && self.hv.named().count() >= self.compact_at {
            self.compact()?;
        }
        let pending = || {
            self.hv
                .named()
                .map(|seg| self.segs.get(&seg).map_or(0, Vec::len))
                .sum::<usize>()
        };
        let due = (self.fold_at > 0 && self.hv.named().count() >= self.fold_at)
            || (self.pend > 0 && pending() >= self.pend);
        if due {
            self.fold()?;
        }
        Ok(())
    }

    /// The segments of one merge with the floor on: the run of neighbours in version order with the fewest entries, at
    /// most 8,000, preferring a run in which no segment holds more than half.
    fn neighbours(&self) -> Vec<Seg> {
        let top = |seg: &Seg| self.segs[seg].iter().map(high_of).max().unwrap_or(0);
        let mut named: Vec<(u64, Seg, usize)> = self
            .hv
            .named()
            .map(|seg| (top(&seg), seg, self.segs[&seg].len()))
            .collect();
        named.sort_unstable();
        let longest = (self.compact_at / 2).min(named.len());
        for even in [true, false] {
            for run in (2..=longest).rev() {
                let part = |from: usize| named[from..from + run].iter().map(|part| part.2);
                let fits = |from: &usize| {
                    let (total, most) =
                        (part(*from).sum::<usize>(), part(*from).max().unwrap_or(0));
                    total <= 8000 && (!even || 2 * most <= total)
                };
                let best = (0..=named.len() - run)
                    .filter(fits)
                    .map(|from| (part(from).sum::<usize>(), from))
                    .min();
                if let Some((_, from)) = best {
                    return named[from..from + run].iter().map(|part| part.1).collect();
                }
            }
        }
        Vec::new()
    }

    fn smallest(&self) -> Vec<Seg> {
        let mut named: Vec<(usize, Seg)> = self
            .hv
            .named()
            .map(|seg| (self.segs[&seg].len(), seg))
            .collect();
        named.sort_unstable();
        let (mut take, mut total) = (Vec::new(), 0_usize);
        for &(len, seg) in named.iter().take(self.compact_at / 2) {
            if total + len > 8000 {
                break;
            }
            total += len;
            take.push(seg);
        }
        take
    }

    /// Merges named segments into one. FOLD-ORDER: the merged segment is created ahead of the head write that names it
    /// in place of its parts.
    fn compact(&mut self) -> Result<(), Stop> {
        let take = if self.floored {
            self.neighbours()
        } else {
            self.smallest()
        };
        if take.len() < 2 {
            return self.fold();
        }
        let entries: Vec<Chunk> = take
            .iter()
            .flat_map(|seg| self.segs[seg].iter().copied())
            .collect();
        let seg = if self.plant == 4 {
            (0, self.hv.next)
        } else {
            (self.fence, self.mine)
        };
        self.mine += 1;
        let mut next = self.hv.clone();
        take.iter().for_each(|taken| next.unname(*taken));
        next.inline.retain(|(inline, _)| !take.contains(inline));
        next.next += 1;
        next.name(seg);
        let before = self.count.write_units;
        self.count.calls += 2;
        if self.plant != 7 {
            self.create(seg, &entries)?;
        }
        let head = self.head.clone().expect("a fenced head");
        let value = CoveragePage {
            entries: next.encode(),
            ..head.value().clone()
        };
        let written = self.write(&head, value)?;
        if self.plant == 7 {
            self.create(seg, &entries)?;
        }
        self.compact_units += self.count.write_units - before;
        let Some(written) = written else {
            return self.deposed();
        };
        self.head = Some(written);
        self.hv = next;
        take.iter().for_each(|taken| {
            self.segs.remove(taken);
        });
        self.segs.insert(seg, entries);
        self.merges += 1;
        Ok(())
    }

    /// BASE-UNION and BASE-UNDER-HEAD: writes a base on its known version as the union of the known base and
    /// `entries`, less every entry at or below the head's floor. A refused write re-reads the base.
    fn fold_page(&mut self, page: u16, entries: &[Chunk]) -> Result<(), Stop> {
        let at = usize::from(page);
        if self.base[at].is_none() {
            let read = self.read(Key::Page(self.shard, page))?.expect("a base");
            self.base[at] = Some(read);
        }
        let floor = match (self.floored, self.plant) {
            (false, _) => 0,
            (true, 15) => self.sent_floor,
            (true, _) => self.hv.floor,
        };
        loop {
            let base = self.base[at].clone().expect("a read base");
            let mut next = base.value().clone();
            if self.plant == 5 {
                next.entries.clear();
            }
            if floor > 0 {
                next.entries = chunks(&next.entries)
                    .filter(|entry| high_of(entry) > floor)
                    .flatten()
                    .collect();
            }
            let held: BTreeSet<Chunk> = if self.track {
                chunks(&next.entries).collect()
            } else {
                BTreeSet::new()
            };
            for entry in entries
                .iter()
                .filter(|entry| !held.contains(*entry) && high_of(entry) > floor)
            {
                next.entries.extend_from_slice(entry);
            }
            match self.write(&base, next)? {
                Some(written) => {
                    self.base[at] = Some(written);
                    self.base_commits += 1;
                    return Ok(());
                }
                None => {
                    self.base_refusals += 1;
                    let read = self.read(Key::Page(self.shard, page))?.expect("a base");
                    self.base[at] = Some(read);
                }
            }
        }
    }

    /// FOLD-ORDER and FOLDED-MARK: drops `names` from the head and raises `folded` to `top`, the highest version
    /// folded.
    fn trim(&mut self, names: &[Seg], top: u64) -> Result<(), Stop> {
        let mut next = self.hv.clone();
        names.iter().for_each(|seg| next.unname(*seg));
        next.inline.retain(|(seg, _)| !names.contains(seg));
        if self.floored && self.plant != 16 {
            next.folded = next.folded.max(top);
        }
        let head = self.head.clone().expect("a fenced head");
        let value = CoveragePage {
            entries: next.encode(),
            ..head.value().clone()
        };
        self.count.calls += 1;
        match self.write(&head, value)? {
            Some(written) => {
                self.head = Some(written);
                self.hv = next;
                for seg in names {
                    self.segs.remove(seg);
                }
                Ok(())
            }
            None => self.deposed(),
        }
    }

    /// HEAD-FLOOR and DROP-BELOW: raises the head's floor to `to` and drops the name and the inline batch of each
    /// segment whose every entry ends at or below it.
    fn raise(&mut self, to: u64) -> Result<(), Stop> {
        if to <= self.hv.floor {
            return Ok(());
        }
        let under = |seg: &Seg| {
            self.segs
                .get(seg)
                .is_some_and(|batch| batch.iter().all(|entry| high_of(entry) <= to))
        };
        let below: Vec<Seg> = self
            .hv
            .named()
            .filter(|seg| self.plant == 11 || under(seg))
            .collect();
        let mut next = self.hv.clone();
        next.floor = to;
        below.iter().for_each(|seg| next.unname(*seg));
        next.inline.retain(|(seg, _)| !below.contains(seg));
        self.sent_floor = self.sent_floor.max(to);
        let before = self.count.write_units;
        self.count.calls += 1;
        let head = self.head.clone().expect("a fenced head");
        let value = CoveragePage {
            entries: next.encode(),
            ..head.value().clone()
        };
        let written = self.write(&head, value)?;
        self.raise_units += self.count.write_units - before;
        let Some(written) = written else {
            return self.deposed();
        };
        self.head = Some(written);
        self.hv = next;
        for seg in &below {
            self.segs.remove(seg);
        }
        self.raises += 1;
        self.dropped += below.len() as u64;
        self.swept = to;
        Ok(())
    }

    /// Folds every named segment: writes the entries above the floor into their bases, then trims the names.
    fn fold(&mut self) -> Result<(), Stop> {
        let names: Vec<Seg> = self.hv.named().collect();
        let floor = if self.floored { self.hv.floor } else { 0 };
        let mut by_page: BTreeMap<u16, Vec<Chunk>> = BTreeMap::new();
        let mut top = 0;
        for seg in &names {
            for entry in self.segs.get(seg).expect("a named segment's content") {
                if high_of(entry) > floor {
                    top = top.max(high_of(entry));
                    by_page
                        .entry(page_of_chunk(entry, self.pages))
                        .or_default()
                        .push(*entry);
                }
            }
        }
        let before = self.count.write_units;
        if self.plant == 3 {
            self.trim(&names, top)?;
        }
        let unread = by_page
            .keys()
            .filter(|page| self.base[usize::from(**page)].is_none())
            .count();
        self.count.calls += (by_page.len() as u64).div_ceil(16) + (unread as u64).div_ceil(16);
        for (page, entries) in &by_page {
            self.fold_page(*page, entries)?;
        }
        if self.plant != 3 {
            self.trim(&names, top)?;
        }
        self.fold_units += self.count.write_units - before;
        self.folds += 1;
        Ok(())
    }

    fn coverage(&self) -> Held {
        let inline = self
            .hv
            .inline
            .iter()
            .flat_map(|(_, batch)| batch.iter().copied());
        let segs = self.segs.values().flat_map(|batch| batch.iter().copied());
        let bases = self
            .base
            .iter()
            .flatten()
            .flat_map(|read| chunks(&read.value().entries));
        Held::of(
            self.sent_floor.max(self.hv.floor),
            inline.chain(segs).chain(bases),
        )
    }
}

fn seeded_entry(page: u16, pages: u16, n: u64) -> Chunk {
    chunk(u64::from(page) + u64::from(pages) * (n + 1), n | (1 << 62))
}

fn seed(store: &Shared, pages: u16, fill: u64) {
    let mut raw = store.clone();
    for page in 0..=pages {
        let mut held = CoveragePage::default();
        for n in 0..fill * u64::from(page < pages) {
            held.entries
                .extend_from_slice(&seeded_entry(page, pages, n));
        }
        let created = raw.write(&Key::Page(shard(), page), &Write::Create(held.encode()));
        assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    }
}

/// What a start reads by the head's word: the floor, the inline batches, the named segments and, where `folded`
/// stands above the floor, every base.
fn stored(store: &Shared, pages: u16, floored: bool) -> Held {
    let mut reader = Tenure::new(store, pages, 0);
    let head = reader
        .read(reader.head_key())
        .expect("an uncut read")
        .expect("a head");
    let hv = Head::decode(&head.value().entries);
    let mut held: Vec<Chunk> = hv
        .inline
        .iter()
        .flat_map(|(_, batch)| batch.iter().copied())
        .collect();
    for seg in hv.named().filter(|seg| hv.held(*seg).is_none()) {
        if let Some(read) = reader.read(reader.seg_key(seg)).expect("an uncut read") {
            held.extend(chunks(&read.value().entries));
        }
    }
    if !floored || hv.folded > hv.floor {
        for page in 0..pages {
            let read = reader
                .read(Key::Page(shard(), page))
                .expect("an uncut read")
                .expect("a base");
            held.extend(chunks(&read.value().entries));
        }
    }
    Held::of(hv.floor, held.into_iter())
}

/// The fields of a case: `name=value` pairs joined by commas, read from the environment variable `name`, or from
/// `unset` where the variable is not set.
fn fields(name: &str, unset: &str) -> Vec<(String, u64)> {
    let text = std::env::var(name).unwrap_or_else(|_| unset.to_owned());
    let parts = text.split(',').filter(|part| !part.is_empty());
    parts
        .map(|part| {
            let (field, value) = part.split_once('=').expect("name=value");
            (field.to_owned(), value.parse().expect("a number"))
        })
        .collect()
}

fn batch_of(from: u64, len: u64) -> Vec<Chunk> {
    (from..from + len).map(|n| chunk(mix(n), n)).collect()
}

fn batch_at(from: u64, len: u64, high: u64) -> Vec<Chunk> {
    (from..from + len)
        .map(|n| chunk_at(mix(n), n, high))
        .collect()
}

fn stored_len(store: &Shared, pages: u16) -> u64 {
    let mut reader = Tenure::new(store, pages, 0);
    let head = reader
        .read(reader.head_key())
        .expect("an uncut read")
        .expect("a head");
    let hv = Head::decode(&head.value().entries);
    let mut held: u64 = hv.inline.iter().map(|(_, batch)| batch.len() as u64).sum();
    for seg in hv.named().filter(|seg| hv.held(*seg).is_none()) {
        let read = reader
            .read(reader.seg_key(seg))
            .expect("an uncut read")
            .expect("a named segment");
        held += (read.value().entries.len() / ENTRY_LEN) as u64;
    }
    for page in 0..pages {
        let read = reader
            .read(Key::Page(shard(), page))
            .expect("an uncut read")
            .expect("a base");
        held += (read.value().entries.len() / ENTRY_LEN) as u64;
    }
    held
}

#[test]
fn shard_log_price() {
    if std::env::var_os("OEIC_LOG").is_none() {
        return;
    }
    SHRINKS.with(|held| held.set(true));
    let (mut pages, mut fill, mut batch, mut fold, mut changes, mut form) =
        (64_u64, 0_u64, 16_u64, 64_u64, 4096_u64, 1_u64);
    let (mut compact, mut pend) = (0_u64, 0_u64);
    for (field, value) in fields("OEIC_LOG", "") {
        match field.as_str() {
            "pages" => pages = value,
            "fill" => fill = value,
            "batch" => batch = value,
            "fold" => fold = value,
            "changes" => changes = value,
            "form" => form = value,
            "compact" => compact = value,
            "pend" => pend = value,
            other => panic!("unknown field {other}"),
        }
    }
    let pages = u16::try_from(pages).expect("pages");
    let commits = changes / batch;
    let changes = commits * batch;
    let store = Shared::new();
    seed(&store, pages, fill);
    let per = |total: u64| total as f64 / changes as f64;
    let mut tenure = Tenure::new(&store, pages, FIRST_TENURE);
    tenure.track = false;
    if form == 0 {
        tenure.read_bases().expect("the pages read");
        for page in 0..pages {
            tenure.fold_page(page, &[]).expect("a fence write");
        }
        tenure.count.calls += u64::from(pages).div_ceil(16);
        let fence = tenure.count;
        let mut writes = 0_u64;
        for c in 0..commits {
            let mut by_page: BTreeMap<u16, Vec<Chunk>> = BTreeMap::new();
            for entry in batch_of(c * batch, batch) {
                by_page
                    .entry(page_of_chunk(&entry, pages))
                    .or_default()
                    .push(entry);
            }
            let round: u64 = by_page
                .values()
                .map(|entries| entries.len().div_ceil(64) as u64)
                .sum();
            tenure.count.calls += round.div_ceil(16);
            writes += round;
            for (page, entries) in &by_page {
                for part in entries.chunks(64) {
                    tenure.fold_page(*page, part).expect("a page write");
                }
            }
        }
        let life = tenure.count.since(fence);
        println!(
            "PAGE pages={pages} fill={fill} batch={batch} changes={changes} rounds={commits} writes={writes} \
             req_per={:.4} calls_per={:.4} wu_per={:.4} out_per={:.1} start_req={} start_calls={} start_wu={} \
             start_ru={} start_out={} start_in={}",
            per(life.requests),
            per(life.calls),
            per(life.write_units),
            per(life.bytes_out),
            fence.requests,
            fence.calls,
            fence.write_units,
            fence.read_units,
            fence.bytes_out,
            fence.bytes_in,
        );
        return;
    }
    (tenure.fold_at, tenure.compact_at, tenure.pend) =
        (fold as usize, compact as usize, pend as usize);
    tenure.start().expect("the tenure starts");
    let start = tenure.count;
    for c in 0..commits {
        tenure
            .commit(&batch_of(c * batch, batch))
            .expect("a commit the double takes");
    }
    let life = tenure.count.since(start);
    let head_bytes = tenure.head.as_ref().expect("a head").value().encoded_len();
    let mut successor = Tenure::new(&store, pages, FIRST_TENURE + 1);
    successor.track = false;
    successor.fence_head().expect("the successor fences");
    let fence = successor.count;
    let named = successor.hv.named().count();
    successor
        .load_segments()
        .expect("the successor reads the segments");
    let segments = successor.count.since(fence);
    successor
        .read_bases()
        .expect("the successor reads the bases");
    let mid = successor.count;
    if named > 0 {
        successor.fold().expect("a settling fold");
    }
    let settling = successor.count.since(mid);
    println!(
        "LOG pages={pages} fill={fill} batch={batch} fold={fold} changes={changes} commits={commits} folds={} \
         base_writes={} req_per={:.4} calls_per={:.4} wu_per={:.4} commit_wu_per={:.4} fold_wu_per={:.4} compact={compact} pend={pend} merges={} compact_wu_per={:.4} \
         out_per={:.1} head_bytes={head_bytes} start_req={} start_calls={} start_wu={} start_ru={} start_out={} \
         start_in={} mid_named={named} mid_fence_req={} mid_fence_wu={} mid_fence_out={} mid_seg_req={} \
         mid_seg_calls={} mid_seg_ru={} mid_seg_in={} mid_start_req={} mid_start_calls={} mid_start_ru={} \
         mid_start_in={} settled_wu_per={:.4} settled_req_per={:.4}",
        tenure.folds,
        tenure.base_commits,
        per(life.requests),
        per(life.calls),
        per(life.write_units),
        per(tenure.commit_units),
        per(tenure.fold_units),
        tenure.merges,
        per(tenure.compact_units),
        per(life.bytes_out),
        start.requests,
        start.calls,
        start.write_units,
        start.read_units,
        start.bytes_out,
        start.bytes_in,
        fence.requests,
        fence.write_units,
        fence.bytes_out,
        segments.requests,
        segments.calls,
        segments.read_units,
        segments.bytes_in,
        mid.requests,
        mid.calls,
        mid.read_units,
        mid.bytes_in,
        per(life.write_units + settling.write_units),
        per(life.requests + settling.requests),
    );
    assert_eq!(successor.missing, 0, "a named segment was absent");
    assert_eq!(
        stored_len(&store, pages),
        fill * u64::from(pages) + changes,
        "the stored union holds every entry once"
    );
}

fn within(part: &[Chunk], whole: &Held) -> bool {
    part.iter().all(|entry| whole.blocks(entry))
}

fn resume(first: &mut Tenure) -> (Result<(), Stop>, Result<(), Stop>, u64) {
    let commits = first.base_commits;
    first.budget = u64::MAX;
    let next = 20_000 + first.acked.len() as u64;
    let end = first.commit(&batch_of(next, 1));
    if first.floored {
        let lifted = first.raise(u64::MAX / 2);
        assert_eq!(
            lifted,
            Err(Stop::Deposed),
            "a deposed tenure raised the floor"
        );
    }
    let folded = first.fold();
    (end, folded, first.base_commits - commits)
}

#[test]
fn shard_log_kill_sweep() {
    SHRINKS.with(|held| held.set(true));
    let (mut pages, mut batch, mut commits, mut fold, mut later) =
        (4_u64, 2_u64, 12_u64, 3_u64, 6_u64);
    let (mut plant, mut order, mut compact, mut pend) = (0_u8, 0_u8, 0_u64, 0_u64);
    let (mut floor, mut every, mut lag) = (0_u64, 0_u64, 0_u64);
    for (field, value) in fields("OEIC_SWEEP", "floor=1,raise=4,lag=6") {
        match field.as_str() {
            "pages" => pages = value,
            "batch" => batch = value,
            "commits" => commits = value,
            "fold" => fold = value,
            "later" => later = value,
            "plant" => plant = value as u8,
            "order" => order = value as u8,
            "compact" => compact = value,
            "pend" => pend = value,
            "floor" => floor = value,
            "raise" => every = value,
            "lag" => lag = value,
            other => panic!("unknown field {other}"),
        }
    }
    let pages = u16::try_from(pages).expect("pages");
    let floored = floor == 1;
    let tenure = |store: &Shared, fence: u64| {
        let mut tenure = Tenure::new(store, pages, fence);
        (tenure.plant, tenure.order, tenure.fold_at) = (plant, order, fold as usize);
        (tenure.compact_at, tenure.pend, tenure.floored) =
            (compact as usize, pend as usize, floored);
        tenure
    };
    let step = |tenure: &mut Tenure, ids: u64, clock: u64, c: u64| -> Result<(), Stop> {
        if !floored {
            return tenure.commit(&batch_of(ids + c * batch, batch));
        }
        let now = clock + c + 1;
        tenure.commit(&batch_at(ids + c * batch, batch, now))?;
        if every > 0 && (c + 1).is_multiple_of(every) {
            tenure.raise(now.saturating_sub(lag))?;
        }
        Ok(())
    };
    let fresh = || {
        let store = Shared::new();
        seed(&store, pages, 0);
        let mut first = tenure(&store, FIRST_TENURE);
        first.start().expect("the first tenure starts");
        (store, first)
    };
    let (total, whole_folds, whole_raises, whole_dropped) = {
        let (_, mut first) = fresh();
        let start = first.count.requests;
        for c in 0..commits {
            step(&mut first, 0, 0, c).expect("an uncut commit");
        }
        (
            first.count.requests - start,
            first.folds,
            first.raises,
            first.dropped,
        )
    };
    let (mut late, mut inside, mut refused, mut exists, mut inherited, mut runs) =
        (0_u64, 0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
    let (mut skipped, mut read_all, mut by_floor) = (0_u64, 0_u64, 0_u64);
    for arm in 0..3_u8 {
        for cut in 0..=total {
            let (store, mut first) = fresh();
            first.budget = cut;
            let stop = (0..commits).find_map(|c| step(&mut first, 0, 0, c).err());
            assert!(
                stop == Some(Stop::Cut) || (stop.is_none() && cut == total),
                "cut {cut} ended {stop:?}"
            );
            let before = stored(&store, pages, floored);
            assert!(
                within(&first.acked, &before) && first.swept <= before.floor,
                "cut {cut}: the store lost an entry"
            );
            let mut second = tenure(&store, FIRST_TENURE + 1);
            if arm == 2 && stop.is_some() && plant == 6 {
                second.read_bases().expect("the successor reads the bases");
                first.budget = u64::MAX;
                first
                    .fence_head()
                    .expect("the first tenure reads its head again");
                let _ = first.fold();
                second.fence_head().expect("the successor fences");
                second
                    .load_segments()
                    .expect("the successor reads the segments");
            } else if arm == 2 && stop.is_some() {
                second.fence_head().expect("the successor fences");
                let acked = first.acked.len();
                let (end, folded, landed) = resume(&mut first);
                assert_eq!(
                    (end, folded),
                    (Err(Stop::Deposed), Err(Stop::Deposed)),
                    "cut {cut}: a deposed tenure went on"
                );
                assert_eq!(
                    first.acked.len(),
                    acked,
                    "cut {cut}: a deposed tenure acknowledged inside the window"
                );
                inside += landed;
                second
                    .load_segments()
                    .expect("the successor reads the segments");
                second.load_bases().expect("the successor reads the bases");
            } else {
                second.start().expect("the successor starts");
            }
            inherited += second.hv.inline.len() as u64;
            skipped += u64::from(!second.reads_bases());
            read_all += u64::from(second.reads_bases());
            let covered = second.coverage();
            by_floor += first
                .acked
                .iter()
                .filter(|entry| !covered.entries.contains(*entry))
                .count() as u64;
            assert!(
                within(&first.acked, &covered) && first.swept <= covered.floor,
                "cut {cut} arm {arm}: the successor lost an entry"
            );
            if plant == 0 {
                assert_eq!(
                    second.missing, 0,
                    "cut {cut} arm {arm}: a named segment was absent"
                );
                assert_eq!(
                    covered, before,
                    "cut {cut} arm {arm}: the successor holds the stored union at its fence"
                );
            }
            if arm == 1 && stop.is_some() {
                let acked = first.acked.len();
                let (end, folded, landed) = resume(&mut first);
                assert_eq!(
                    (end, folded),
                    (Err(Stop::Deposed), Err(Stop::Deposed)),
                    "cut {cut}: a deposed tenure went on"
                );
                assert_eq!(
                    first.acked.len(),
                    acked,
                    "cut {cut}: a deposed tenure acknowledged"
                );
                late += landed;
            }
            for c in 0..later {
                step(&mut second, 10_000, commits, c).expect("a successor's commit");
            }
            refused += second.base_refusals;
            exists += second.exists;
            let after = stored(&store, pages, floored);
            let known = second.coverage();
            let swept = first.swept.max(second.swept);
            assert!(
                within(&first.acked, &after)
                    && within(&second.acked, &after)
                    && swept <= after.floor,
                "cut {cut} arm {arm}: the store lost an entry later"
            );
            assert!(
                within(&first.acked, &known) && within(&second.acked, &known),
                "cut {cut} arm {arm}: the successor's coverage shrank"
            );
            assert!(
                before.within(&after),
                "cut {cut} arm {arm}: the stored union shrank"
            );
            runs += 1;
        }
    }
    println!(
        "SWEEP pages={pages} batch={batch} commits={commits} fold={fold} later={later} plant={plant} order={order} compact={compact} pend={pend} \
         requests={total} folds={whole_folds} runs={runs} inherited_inline_batches={inherited} \
         late_base_writes_behind_the_base_read={late} late_base_writes_inside_the_window={inside} \
         successor_base_refusals={refused} successor_creates_that_found_the_segment={exists}"
    );
    if floored {
        println!(
            "FLOOR pages={pages} batch={batch} commits={commits} fold={fold} later={later} plant={plant} order={order} compact={compact} raise={every} lag={lag} \
             runs={runs} raises={whole_raises} names_a_raise_dropped={whole_dropped} starts_with_no_base_read={skipped} \
             starts_that_read_every_base={read_all} acknowledged_entries_the_floor_alone_holds_at_a_start={by_floor}"
        );
    }
}

#[test]
fn shard_log_lost_segment() {
    SHRINKS.with(|held| held.set(true));
    let (mut pages, mut batch, mut commits, mut plant) = (4_u64, 2_u64, 8_u64, 0_u8);
    for (field, value) in fields("OEIC_LOST", "") {
        match field.as_str() {
            "pages" => pages = value,
            "batch" => batch = value,
            "commits" => commits = value,
            "plant" => plant = value as u8,
            other => panic!("unknown field {other}"),
        }
    }
    let pages = u16::try_from(pages).expect("pages");
    let mut retried = 0_u64;
    for order in 0..2_u8 {
        for lost in 0..commits {
            let store = Shared::new();
            seed(&store, pages, 0);
            let mut first = Tenure::new(&store, pages, FIRST_TENURE);
            (first.plant, first.order, first.lose) = (plant, order, Some(lost));
            first.start().expect("the first tenure starts");
            for c in 0..commits {
                first.commit(&batch_of(c * batch, batch)).expect("a commit");
            }
            let held = stored(&store, pages, false);
            assert!(
                within(&first.acked, &held),
                "order {order} lost {lost}: the store lost an entry"
            );
            let mut second = Tenure::new(&store, pages, FIRST_TENURE + 1);
            second.start().expect("the successor starts");
            assert_eq!(
                second.missing, 0,
                "order {order} lost {lost}: a named segment was absent"
            );
            assert!(
                within(&first.acked, &second.coverage()),
                "order {order} lost {lost}: the successor lost an entry"
            );
            retried += u64::from(first.count.requests > 2 * commits + 2 + u64::from(pages));
        }
    }
    println!(
        "LOST pages={pages} batch={batch} commits={commits} plant={plant} runs={} retried={retried}",
        2 * commits
    );
}

#[test]
fn shard_log_wait() {
    if std::env::var_os("OEIC_WAIT").is_none() {
        return;
    }
    use std::collections::VecDeque;
    let (mut rate, mut pages, mut delay, mut secs, mut list) =
        (1000_u64, 1024_u64, 10_000_u64, 30_u64, 4096_u64);
    let (mut form, mut host, mut warm, mut cap, mut at_once, mut carry) =
        (1_u64, 0_u64, 5_u64, 8000_u64, 16_u64, 64_u64);
    for (field, value) in fields("OEIC_WAIT", "") {
        match field.as_str() {
            "rate" => rate = value,
            "pages" => pages = value,
            "delay" => delay = value,
            "secs" => secs = value,
            "list" => list = value,
            "form" => form = value,
            "host" => host = value,
            "warm" => warm = value,
            "cap" => cap = value,
            "at_once" => at_once = value,
            "carry" => carry = value,
            other => panic!("unknown field {other}"),
        }
    }
    let arrival = |n: u64| n * 1_000_000 / rate;
    let (end, warm_us) = (secs * 1_000_000, warm * 1_000_000);
    let mut held: Vec<VecDeque<u64>> = vec![VecDeque::new(); pages as usize];
    let (mut waiting, mut placed, mut declined, mut acked, mut jobs, mut carried) =
        (0_u64, 0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
    let (mut n, mut now, mut cursor, mut held_max) = (0_u64, 0_u64, 0_usize, 0_u64);
    let mut waits: Vec<u64> = Vec::new();
    loop {
        let mut admit = |until: u64,
                         n: &mut u64,
                         placed: &mut u64,
                         waiting: &mut u64,
                         held: &mut Vec<VecDeque<u64>>| {
            while arrival(*n) <= until && arrival(*n) < end {
                if *placed >= list {
                    declined += u64::from(arrival(*n) >= warm_us);
                } else {
                    let page = if form == 0 {
                        (mix(*n) % pages) as usize
                    } else {
                        0
                    };
                    held[page].push_back(arrival(*n));
                    *placed += 1;
                    *waiting += 1;
                }
                *n += 1;
            }
        };
        admit(now, &mut n, &mut placed, &mut waiting, &mut held);
        held_max = held_max.max(placed);
        if waiting == 0 {
            if arrival(n) >= end {
                break;
            }
            now = arrival(n);
            continue;
        }
        let mut job: Vec<u64> = Vec::new();
        if form == 0 {
            let mut taken = 0;
            for step in 0..pages as usize {
                let page = (cursor + step) % pages as usize;
                if held[page].is_empty() {
                    continue;
                }
                let part = (held[page].len() as u64).min(carry) as usize;
                job.extend(held[page].drain(..part));
                taken += 1;
                if taken == at_once {
                    cursor = (page + 1) % pages as usize;
                    break;
                }
            }
            if taken < at_once {
                cursor = 0;
            }
        } else {
            let part = (held[0].len() as u64).min(cap) as usize;
            job.extend(held[0].drain(..part));
        }
        waiting -= job.len() as u64;
        let done = now + delay + host;
        admit(done, &mut n, &mut placed, &mut waiting, &mut held);
        held_max = held_max.max(placed);
        for sent in &job {
            if *sent >= warm_us {
                waits.push(done - sent);
                acked += 1;
            }
        }
        placed -= job.len() as u64;
        carried += job.len() as u64;
        jobs += 1;
        now = done;
    }
    waits.sort_unstable();
    let at = |share: f64| {
        waits
            .get(((waits.len() as f64 - 1.0) * share) as usize)
            .copied()
            .unwrap_or(0)
    };
    println!(
        "WAIT form={form} rate={rate} pages={pages} delay={delay} host={host} list={list} secs={secs} \
         acked_per_s={:.1} declined={declined} wait_p50_us={} wait_p99_us={} wait_max_us={} jobs={jobs} \
         carried_per_job={:.2} held_max={held_max}",
        acked as f64 / (secs - warm) as f64,
        at(0.5),
        at(0.99),
        at(1.0),
        carried as f64 / jobs.max(1) as f64,
    );
}

#[test]
fn shard_log_chain_sweep() {
    SHRINKS.with(|held| held.set(true));
    let (mut pages, mut batch, mut commits, mut fold, mut later, mut order) =
        (4_u64, 2_u64, 7_u64, 3_u64, 6_u64, 0_u8);
    let (mut compact, mut pend, mut floor, mut every, mut lag) =
        (0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
    for (field, value) in fields("OEIC_CHAIN", "floor=1,raise=3,lag=2") {
        match field.as_str() {
            "pages" => pages = value,
            "batch" => batch = value,
            "commits" => commits = value,
            "fold" => fold = value,
            "later" => later = value,
            "order" => order = value as u8,
            "compact" => compact = value,
            "pend" => pend = value,
            "floor" => floor = value,
            "raise" => every = value,
            "lag" => lag = value,
            other => panic!("unknown field {other}"),
        }
    }
    let pages = u16::try_from(pages).expect("pages");
    let floored = floor == 1;
    let tenure = |store: &Shared, fence: u64| {
        let mut tenure = Tenure::new(store, pages, fence);
        (tenure.order, tenure.fold_at, tenure.floored) = (order, fold as usize, floored);
        (tenure.compact_at, tenure.pend) = (compact as usize, pend as usize);
        tenure
    };
    let step = |tenure: &mut Tenure, ids: u64, clock: u64, c: u64| -> Result<(), Stop> {
        if !floored {
            return tenure.commit(&batch_of(ids + c * batch, batch));
        }
        let now = clock + c + 1;
        tenure.commit(&batch_at(ids + c * batch, batch, now))?;
        if every > 0 && (c + 1).is_multiple_of(every) {
            tenure.raise(now.saturating_sub(lag))?;
        }
        Ok(())
    };
    let (mut runs, mut inherited, mut older_runs, mut exists) = (0_u64, 0_u64, 0_u64, 0_u64);
    let (mut skipped, mut read_all) = (0_u64, 0_u64);
    for first_cut in 0..=2 * commits + 6 {
        let total = {
            let store = Shared::new();
            seed(&store, pages, 0);
            let mut first = tenure(&store, FIRST_TENURE);
            first.start().expect("the first tenure starts");
            first.budget = first_cut;
            let _ = (0..commits).find_map(|c| step(&mut first, 0, 0, c).err());
            let mut second = tenure(&store, FIRST_TENURE + 1);
            second.start().expect("the second tenure starts");
            let start = second.count.requests;
            for c in 0..commits {
                step(&mut second, 1_000, commits, c).expect("an uncut commit");
            }
            second.count.requests - start
        };
        for cut in 0..=total {
            let store = Shared::new();
            seed(&store, pages, 0);
            let mut first = tenure(&store, FIRST_TENURE);
            first.start().expect("the first tenure starts");
            first.budget = first_cut;
            let _ = (0..commits).find_map(|c| step(&mut first, 0, 0, c).err());
            let mut second = tenure(&store, FIRST_TENURE + 1);
            second.start().expect("the second tenure starts");
            second.budget = cut;
            let stop = (0..commits).find_map(|c| step(&mut second, 1_000, commits, c).err());
            assert!(
                stop == Some(Stop::Cut) || (stop.is_none() && cut == total),
                "cut {cut} ended {stop:?}"
            );
            let before = stored(&store, pages, floored);
            let swept = first.swept.max(second.swept);
            assert!(
                within(&first.acked, &before)
                    && within(&second.acked, &before)
                    && swept <= before.floor,
                "cut {first_cut}/{cut}: the store lost an entry"
            );
            let mut third = tenure(&store, FIRST_TENURE + 2);
            third.start().expect("the third tenure starts");
            assert_eq!(
                third.missing, 0,
                "cut {first_cut}/{cut}: a named segment was absent"
            );
            inherited += third.hv.inline.len() as u64;
            older_runs += third
                .hv
                .runs
                .iter()
                .filter(|run| run.0 == FIRST_TENURE)
                .count() as u64;
            skipped += u64::from(!third.reads_bases());
            read_all += u64::from(third.reads_bases());
            let covered = third.coverage();
            assert_eq!(
                covered, before,
                "cut {first_cut}/{cut}: the third tenure holds the stored union at its fence"
            );
            for c in 0..later {
                step(&mut third, 2_000, 2 * commits, c).expect("a third tenure's commit");
            }
            exists += third.exists;
            let after = stored(&store, pages, floored);
            let known = third.coverage();
            let all = first
                .acked
                .iter()
                .chain(second.acked.iter())
                .chain(third.acked.iter());
            assert!(
                all.clone().all(|entry| after.blocks(entry)),
                "cut {first_cut}/{cut}: the store lost an entry later"
            );
            assert!(
                all.clone().all(|entry| known.blocks(entry)),
                "cut {first_cut}/{cut}: the coverage shrank"
            );
            assert!(
                before.within(&after) && swept.max(third.swept) <= after.floor,
                "cut {first_cut}/{cut}: the stored union shrank"
            );
            runs += 1;
        }
    }
    println!(
        "CHAIN pages={pages} batch={batch} commits={commits} fold={fold} later={later} order={order} compact={compact} pend={pend} runs={runs} \
         inline_batches_the_third_inherited={inherited} runs_of_the_first_tenure_the_third_read={older_runs} \
         third_creates_that_found_the_segment={exists}"
    );
    if floored {
        println!(
            "CHAINFLOOR pages={pages} batch={batch} commits={commits} fold={fold} later={later} order={order} compact={compact} raise={every} lag={lag} \
             runs={runs} starts_with_no_base_read={skipped} starts_that_read_every_base={read_all}"
        );
    }
}

#[test]
fn log_floor_start() {
    if std::env::var_os("OEIC_START").is_none() {
        return;
    }
    SHRINKS.with(|held| held.set(true));
    let (mut pages, mut standing, mut form, mut each) = (1024_u64, 65_536_u64, 2_u64, 8000_u64);
    for (field, value) in fields("OEIC_START", "") {
        match field.as_str() {
            "pages" => pages = value,
            "standing" => standing = value,
            "form" => form = value,
            "seg" => each = value,
            other => panic!("unknown field {other}"),
        }
    }
    let pages = u16::try_from(pages).expect("pages");
    let store = Shared::new();
    let mut raw = store.clone();
    let fill = if form == 2 {
        0
    } else {
        standing / u64::from(pages)
    };
    for page in 0..pages {
        let mut held = CoveragePage::default();
        for n in 0..fill {
            held.entries
                .extend_from_slice(&seeded_entry(page, pages, n));
        }
        let created = raw.write(&Key::Page(shard(), page), &Write::Create(held.encode()));
        assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    }
    let keys = Tenure::new(&store, pages, 0);
    let mut hv = Head::default();
    let mut segments = 0;
    if form == 3 {
        (hv.floor, hv.folded) = (4, 5);
    }
    if form == 2 {
        hv.floor = 4;
        segments = standing.div_ceil(each);
        for n in 0..segments {
            let len = each.min(standing - n * each);
            let entries = batch_at(n * each, len, 5 + n).concat();
            let value = CoveragePage {
                fence: FIRST_TENURE,
                saturated: false,
                entries,
            };
            let created = raw.write(
                &keys.seg_key((FIRST_TENURE, n)),
                &Write::Create(value.encode()),
            );
            assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
        }
        if segments > 0 {
            hv.runs.push((FIRST_TENURE, 0, segments));
        }
        hv.next = segments;
    }
    let head = CoveragePage {
        fence: FIRST_TENURE,
        saturated: false,
        entries: hv.encode(),
    };
    let head_bytes = head.encoded_len();
    let created = raw.write(&Key::Page(shard(), pages), &Write::Create(head.encode()));
    assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    let mut successor = Tenure::new(&store, pages, FIRST_TENURE + 1);
    successor.track = false;
    successor.floored = form >= 2;
    if form == 0 {
        successor.read_bases().expect("the pages read");
        for page in 0..pages {
            successor.fold_page(page, &[]).expect("a fence write");
        }
        successor.count.calls += u64::from(pages).div_ceil(16);
    } else {
        successor.start().expect("the successor starts");
    }
    let start = successor.count;
    let one = batch_at(1 << 40, 1, 1 << 30);
    if form == 0 {
        successor.count.calls += 1;
        successor
            .fold_page(page_of_chunk(&one[0], pages), &one)
            .expect("a page write");
    } else {
        successor.commit(&one).expect("a commit");
    }
    let first = successor.count.since(start);
    let held = successor.coverage();
    assert_eq!(successor.missing, 0, "a named segment was absent");
    assert_eq!(
        held.entries.len() as u64,
        fill * u64::from(pages) + segments.min(1) * standing + 1,
        "the start holds every entry"
    );
    println!(
        "START form={form} pages={pages} standing={standing} segments={segments} head_bytes={head_bytes} read_bases={} \
         req={} calls={} wu={} ru={} out={} in={} first_req={} first_calls={} first_wu={} first_out={}",
        u64::from(form == 0 || successor.base.iter().all(Option::is_some)),
        start.requests,
        start.calls,
        start.write_units,
        start.read_units,
        start.bytes_out,
        start.bytes_in,
        first.requests,
        first.calls,
        first.write_units,
        first.bytes_out,
    );
}

#[test]
fn log_floor_life() {
    if std::env::var_os("OEIC_LIFE").is_none() {
        return;
    }
    SHRINKS.with(|held| held.set(true));
    let (mut pages, mut batch, mut changes, mut window) =
        (1024_u64, 16_u64, 131_072_u64, 16_384_u64);
    let (mut every, mut compact, mut floor, mut pend) = (64_u64, 64_u64, 1_u64, 0_u64);
    for (field, value) in fields("OEIC_LIFE", "") {
        match field.as_str() {
            "pages" => pages = value,
            "batch" => batch = value,
            "changes" => changes = value,
            "window" => window = value,
            "raise" => every = value,
            "compact" => compact = value,
            "floor" => floor = value,
            "pend" => pend = value,
            other => panic!("unknown field {other}"),
        }
    }
    let pages = u16::try_from(pages).expect("pages");
    let floored = floor == 1;
    let store = Shared::new();
    seed(&store, pages, 0);
    let mut tenure = Tenure::new(&store, pages, FIRST_TENURE);
    tenure.track = false;
    (tenure.floored, tenure.compact_at, tenure.pend) = (floored, compact as usize, pend as usize);
    tenure.start().expect("the tenure starts");
    let start = tenure.count;
    let commits = changes / batch;
    let changes = commits * batch;
    let (mut standing_max, mut named_max, mut head_max) = (0_usize, 0_usize, 0_usize);
    for c in 0..commits {
        let now = c + 1;
        tenure
            .commit(&batch_at(c * batch, batch, now))
            .expect("a commit the double takes");
        if floored && every > 0 && now.is_multiple_of(every) {
            tenure
                .raise(now.saturating_sub(window / batch))
                .expect("a raise the double takes");
        }
        if now.is_multiple_of(16) {
            let standing: usize = tenure
                .hv
                .named()
                .map(|seg| tenure.segs.get(&seg).map_or(0, Vec::len))
                .sum();
            standing_max = standing_max.max(standing);
            named_max = named_max.max(tenure.hv.named().count());
            head_max = head_max.max(tenure.head.as_ref().expect("a head").value().encoded_len());
        }
    }
    let life = tenure.count.since(start);
    let per = |total: u64| total as f64 / changes as f64;
    let mut successor = Tenure::new(&store, pages, FIRST_TENURE + 1);
    successor.track = false;
    successor.floored = floored;
    successor.start().expect("the successor starts");
    let begun = successor.count;
    assert_eq!(successor.missing, 0, "a named segment was absent");
    assert!(
        within(&tenure.acked, &successor.coverage()),
        "the successor lost an entry"
    );
    println!(
        "LIFE floor={floor} pages={pages} batch={batch} changes={changes} window={window} raise={every} compact={compact} pend={pend} \
         commits={commits} raises={} names_a_raise_dropped={} merges={} folds={} base_writes={} req_per={:.4} wu_per={:.4} \
         commit_wu_per={:.4} merge_wu_per={:.4} raise_wu_per={:.4} fold_wu_per={:.4} out_per={:.1} standing_max={standing_max} \
         named_max={named_max} head_max={head_max} start_read_bases={} start_req={} start_calls={} start_wu={} start_ru={} \
         start_in={} start_floor={} start_entries={}",
        tenure.raises,
        tenure.dropped,
        tenure.merges,
        tenure.folds,
        tenure.base_commits,
        per(life.requests),
        per(life.write_units),
        per(tenure.commit_units),
        per(tenure.compact_units),
        per(tenure.raise_units),
        per(tenure.fold_units),
        per(life.bytes_out),
        u64::from(successor.reads_bases()),
        begun.requests,
        begun.calls,
        begun.write_units,
        begun.read_units,
        begun.bytes_in,
        successor.hv.floor,
        successor.coverage().entries.len(),
    );
}

fn stored_any(store: &Shared, pages: u16) -> Held {
    let mut reader = Tenure::new(store, pages, 0);
    let head = reader
        .read(reader.head_key())
        .expect("an uncut read")
        .expect("a head");
    if !head.value().entries.is_empty() {
        return stored(store, pages, true);
    }
    let mut held: Vec<Chunk> = Vec::new();
    for page in 0..pages {
        let read = reader
            .read(Key::Page(shard(), page))
            .expect("an uncut read")
            .expect("a page");
        held.extend(chunks(&read.value().entries));
    }
    Held::of(0, held.into_iter())
}

#[test]
fn shard_log_move_sweep() {
    SHRINKS.with(|held| held.set(true));
    let (mut pages, mut batch, mut paged, mut logged, mut later) =
        (4_u64, 2_u64, 4_u64, 6_u64, 4_u64);
    let (mut build, mut plant, mut every, mut lag, mut fold) = (2_u64, 0_u8, 3_u64, 2_u64, 3_u64);
    for (field, value) in fields("OEIC_MOVE", "") {
        match field.as_str() {
            "pages" => pages = value,
            "batch" => batch = value,
            "paged" => paged = value,
            "logged" => logged = value,
            "later" => later = value,
            "build" => build = value,
            "plant" => plant = value as u8,
            "raise" => every = value,
            "lag" => lag = value,
            "fold" => fold = value,
            other => panic!("unknown field {other}"),
        }
    }
    let pages = u16::try_from(pages).expect("pages");
    let tenure = |store: &Shared, fence: u64, plant: u8| {
        let mut tenure = Tenure::new(store, pages, fence);
        (tenure.plant, tenure.fold_at, tenure.floored) = (plant, fold as usize, true);
        tenure
    };
    let step =
        |tenure: &mut Tenure, ids: u64, clock: u64, moves: bool, at: u64| -> Result<(), Stop> {
            let now = clock + at + 1;
            if !tenure.moved {
                if at < paged || !moves {
                    return tenure.page_commit(&batch_at(ids + at * batch, batch, now));
                }
                tenure.convert()?;
            }
            tenure.commit(&batch_at(ids + at * batch, batch, now))?;
            if every > 0 && (at + 1).is_multiple_of(every) {
                tenure.raise(now.saturating_sub(lag))?;
            }
            Ok(())
        };
    let fresh = || {
        let store = Shared::new();
        seed(&store, pages, 0);
        let mut first = tenure(&store, FIRST_TENURE, if plant == 23 { plant } else { 0 });
        first.start_any().expect("the first tenure starts");
        (store, first)
    };
    let total = {
        let (_, mut first) = fresh();
        let start = first.count.requests;
        for at in 0..paged + logged {
            step(&mut first, 0, 0, true, at).expect("an uncut step");
        }
        assert!(first.moved, "the first tenure moved the shard");
        first.count.requests - start
    };
    let (mut runs, mut cut_paged, mut cut_moved, mut found_pages, mut found_head) =
        (0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
    let (mut window_acks, mut second_moves, mut skipped) = (0_u64, 0_u64, 0_u64);
    for arm in 0..3_u8 {
        for cut in 0..=total {
            let (store, mut first) = fresh();
            first.budget = cut;
            let stop = (0..paged + logged).find_map(|at| step(&mut first, 0, 0, true, at).err());
            assert!(
                stop == Some(Stop::Cut) || (stop.is_none() && cut == total),
                "cut {cut} ended {stop:?}"
            );
            cut_paged += u64::from(!first.moved);
            cut_moved += u64::from(first.moved);
            let mut before = stored_any(&store, pages);
            assert!(
                within(&first.acked, &before) && first.swept <= before.floor,
                "cut {cut}: the store lost an entry"
            );
            let mut second = tenure(&store, FIRST_TENURE + 1, plant);
            let go_on = |first: &mut Tenure, inside: bool| -> u64 {
                let acked = first.acked.len();
                first.budget = u64::MAX;
                if first.moved {
                    let (end, folded, _) = resume(first);
                    assert_eq!(
                        (end, folded),
                        (Err(Stop::Deposed), Err(Stop::Deposed)),
                        "cut {cut}: a deposed tenure went on"
                    );
                    assert_eq!(
                        first.acked.len(),
                        acked,
                        "cut {cut}: a deposed tenure acknowledged"
                    );
                    return 0;
                }
                let end = first.page_commit(&batch_at(30_000 + cut, 1, 1 << 20));
                assert!(
                    inside || end == Err(Stop::Deposed),
                    "cut {cut}: a deposed tenure of the page form went on"
                );
                assert!(
                    inside || first.acked.len() == acked,
                    "cut {cut}: a deposed tenure of the page form acknowledged"
                );
                assert_eq!(
                    first.convert(),
                    Err(Stop::Deposed),
                    "cut {cut}: a deposed tenure moved the shard"
                );
                (first.acked.len() - acked) as u64
            };
            if arm == 2 && stop.is_some() && plant != 21 {
                second.fence_head().expect("the successor fences the head");
                window_acks += go_on(&mut first, true);
                before = stored_any(&store, pages);
                if second.moved {
                    second
                        .load_segments()
                        .expect("the successor reads the segments");
                    second.load_bases().expect("the successor reads the bases");
                } else if plant == 22 {
                    second.read_bases().expect("the successor reads the pages");
                } else {
                    second.page_fence().expect("the successor fences the pages");
                }
            } else {
                second.start_any().expect("the successor starts");
            }
            found_pages += u64::from(!second.moved);
            found_head += u64::from(second.moved);
            skipped += u64::from(second.moved && !second.reads_bases());
            let covered = second.coverage();
            assert!(
                within(&first.acked, &covered) && first.swept <= covered.floor,
                "cut {cut} arm {arm}: the successor lost an entry"
            );
            if plant == 0 {
                assert_eq!(
                    second.missing, 0,
                    "cut {cut} arm {arm}: a named segment was absent"
                );
                assert_eq!(
                    covered, before,
                    "cut {cut} arm {arm}: the successor holds the stored union at its fence"
                );
            }
            if build == 2 && !second.moved {
                second.convert().expect("the successor moves the shard");
                second_moves += 1;
            }
            if arm == 1 && stop.is_some() {
                go_on(&mut first, false);
            }
            for at in 0..later {
                step(&mut second, 10_000, paged + logged, false, at).expect("a successor's step");
            }
            let after = stored_any(&store, pages);
            let known = second.coverage();
            let swept = first.swept.max(second.swept);
            assert!(
                within(&first.acked, &after)
                    && within(&second.acked, &after)
                    && swept <= after.floor,
                "cut {cut} arm {arm}: the store lost an entry later"
            );
            assert!(
                within(&first.acked, &known) && within(&second.acked, &known),
                "cut {cut} arm {arm}: the successor's coverage shrank"
            );
            assert!(
                before.within(&after),
                "cut {cut} arm {arm}: the stored union shrank"
            );
            let mut third = tenure(&store, FIRST_TENURE + 2, 0);
            third.start_any().expect("a third tenure starts");
            assert_eq!(
                third.moved, second.moved,
                "cut {cut} arm {arm}: the third tenure reads the form the second left"
            );
            let last = third.coverage();
            assert!(
                within(&first.acked, &last) && within(&second.acked, &last),
                "cut {cut} arm {arm}: the third tenure lost an entry"
            );
            runs += 1;
        }
    }
    println!(
        "MOVE pages={pages} batch={batch} paged={paged} logged={logged} later={later} build={build} plant={plant} raise={every} lag={lag} fold={fold} \
         requests={total} runs={runs} cuts_in_the_page_form={cut_paged} cuts_behind_the_move={cut_moved} \
         successors_that_found_pages={found_pages} successors_that_found_the_head={found_head} moves_by_the_successor={second_moves} \
         starts_with_no_base_read={skipped} page_form_acknowledgments_inside_the_window={window_acks}"
    );
}
