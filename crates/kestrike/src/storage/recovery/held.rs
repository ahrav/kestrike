//! Suffix replay holds entries and exclusions under a byte bound.

use std::sync::Arc;

use crate::failover::records::{Layout, Suffix};
use crate::index::Key;

use super::super::portable::recovery::absent;
use super::super::prefetch::hint_read;
use super::super::tail_page::{Member, Shift};
use super::checkpoint::LANDED_READS;
use super::delta::{
    COMMAND_BLOCKS_READ, INSERT_FIXED, Identity, Inserted, Move, Name, PART_HEADER, PARTS_AT, Part,
    REMOVE_LEN, Removed, SHORT_LEN, UNIT_LEN, name_of, removes_a_block, room, span,
};
use super::delta_replay::{Bucketed, Exclusions, Listed, SuffixReport, Unlisted, Whole, replayed};
use super::load_guard::{LoadLimits, apart_in_bounds, fingerprint, key_high, sort_high};
use super::packed;

const CHUNK: usize = 1 << 10;
const GONE: u32 = 1 << 31;
const FREE: u32 = u32::MAX;
const SHORT: u32 = 0;

const LOCATOR: usize = size_of::<u64>();
/// `HELD` is the per-entry byte allowance in the suffix replay bound.
const HELD: usize = size_of::<Held>()
    + size_of::<u32>()
    + size_of::<Key>()
    + 2 * size_of::<usize>()
    + size_of::<usize>()
    + size_of::<u64>();
const EXTENT: usize = LOCATOR + size_of::<(u64, u64)>() + 2 * size_of::<u64>() + LOCATOR;
const LIVE: usize = size_of::<super::checkpoint::Loaded>() + size_of::<u64>();
const NODE: usize = size_of::<Gone>() + size_of::<(Key, u64)>();
const EXCLUDED: usize = NODE + size_of::<Whole>() + 2 * size_of::<usize>();
const KEPT: usize = NODE + size_of::<u64>() + size_of::<Shift>() + 2 * size_of::<usize>();
const NAMED: usize = size_of::<Name>() + size_of::<u32>();
const FOLDED: usize = size_of::<Gone>() + size_of::<Name>() + 2 * size_of::<usize>();
const WAITING: usize = 3 * size_of::<Identity>();
const WIDE: usize = 1 << 18;
const A_BLOCK: usize = 192;
const _: () = assert!(
    EXTENT >= LOCATOR + size_of::<Member>(),
    "a place is charged as an extent, with what the load's places hold of it"
);
const PARTS: usize = 2 * packed::most_records() * size_of::<Part>();
/// What the removals of one block wait in behind a hole: whole identities, or the names that a run's removals give.
const WAITS: usize = {
    let whole = removes_a_block() as usize * WAITING;
    let named = packed::most_records() * 3 * size_of::<Name>();
    if whole > named { whole } else { named }
};

const _: () = assert!(size_of::<Held>() == 96 && NODE == 64);
/// The least payload that a removal takes: its allocation, in a REPLACE of a run.
const GIVEN: usize = size_of::<u64>();
const _: () = assert!(
    NAMED <= FOLDED && FOLDED <= EXCLUDED && GIVEN < packed::REMOVE_LEN,
    "a removal by name alone is charged at the most it holds"
);
const _: () = assert!(
    3 * size_of::<Name>() * (PART_HEADER + REMOVE_LEN) <= WAITING * (PART_HEADER + SHORT_LEN),
    "a block's short removals wait in no more memory than its removals of `REMOVE_LEN` bytes"
);

/// The uploads whose records `blocks` full blocks hold at the most: each writes the INSERT of an object of one extent and
/// a REMOVE for each of the `evicted` objects that leave for it, in the short form of an object of the log's own session
/// where `short` holds.
pub(crate) fn uploads_in(blocks: u64, evicted: u64, short: bool) -> u64 {
    let insert = (PART_HEADER + INSERT_FIXED + LOCATOR) as u64;
    let remove = if short { SHORT_LEN } else { REMOVE_LEN };
    let removes = evicted * (PART_HEADER + remove) as u64;
    blocks * (room() - PARTS_AT) as u64 / (insert + removes)
}

/// What the replay of a record's suffixes is charged for.
///
/// `entries` bounds the removals that leave a name in the table. A removal whose insert the table holds frees that
/// entry and leaves none, and one whose name stands already leaves no second ([`Table::exclude`]). So a name stands for
/// an object that the checkpoint held at the cut, or for one whose insert lay in a block that the replay lost. An owner
/// removes an object once, in the suffix of its own tenure or in a later one, and a checkpoint holds at most
/// [`LoadLimits::n_max`] entries. Behind a lost block a removal waits outside the table. It takes a name there once the
/// hole is damage, and such a load installs nothing, whether the table is full or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bound {
    pub blocks: u64,
    pub levels: usize,
    pub slots: usize,
    pub entries: usize,
    pub extents: usize,
    pub tails: bool,
}

impl Bound {
    pub fn of(ancestry: &[Suffix], cut: u64, layout: &Layout, limits: &LoadLimits) -> Option<Self> {
        let runs = replayed(ancestry, cut, layout);
        let mut runs = runs.map(|lsns| lsns.end.saturating_sub(lsns.start));
        let (blocks, levels) = runs.try_fold((0u64, 0), |(sum, levels), blocks| {
            Some((sum.checked_add(blocks)?, levels + usize::from(blocks > 0)))
        })?;
        Some(Self {
            blocks,
            levels,
            slots: limits.slot_count,
            entries: limits.n_max,
            extents: limits.extents,
            tails: limits.tails,
        })
    }

    fn payload(&self) -> Option<usize> {
        usize::try_from(self.blocks).ok()?.checked_mul(room())
    }

    fn nodes(&self) -> Option<usize> {
        let inserts = self.slots.checked_mul(self.levels)?;
        let named = inserts.checked_add(self.entries)?;
        let payload = self.payload()?;
        let removals = self.entries.min(payload.div_ceil(GIVEN));
        let left = payload.saturating_sub(removals * GIVEN);
        Some(named.min(removals + left.div_ceil(packed::INSERT_LEN)))
    }

    fn node(&self) -> usize {
        match self.tails {
            true => EXCLUDED.max(KEPT),
            false => EXCLUDED,
        }
    }

    /// `pool` bounds the bytes that suffix replay can retain.
    fn pool(&self) -> Option<usize> {
        let words = self.extents.checked_add(usize::from(self.tails))?;
        let held = words.checked_mul(EXTENT)?.checked_add(HELD)?;
        let insert = (words.checked_mul(LOCATOR)?).checked_add(PART_HEADER + INSERT_FIXED)?;
        // An entry of one extent takes the least payload in a run. `least` gives the payload under which an entry of
        // `held` bytes is charged at the dearer of the two rates: its own part's, or that of such an entry of `one`.
        let place = usize::from(self.tails);
        let one = HELD + (1 + place) * EXTENT;
        let run = packed::INSERT_LEN + place * size_of::<u64>();
        let least = |held: usize, one: usize| Some(insert.min(held.checked_mul(run)? / one));
        let live = held.checked_add(LIVE)?;
        let later = self.slots.checked_mul(self.levels.saturating_sub(1))?;
        let mut kinds = [
            (EXTENT, LOCATOR, WIDE),
            (live, least(live, one + LIVE)?, self.slots),
            // A removal by name alone, and what one that states the whole identity adds to it.
            (FOLDED, GIVEN, self.entries),
            (self.node() - FOLDED, REMOVE_LEN - GIVEN, self.entries),
            (held, least(held, one)?, later),
        ];
        kinds.sort_by(|a, b| (b.0 as u128 * a.1 as u128).cmp(&(a.0 as u128 * b.1 as u128)));
        let (mut left, mut sum) = (self.payload()?, 0usize);
        for (bytes, payload, most) in kinds {
            let taken = most.min(left.div_ceil(payload));
            sum = sum.checked_add(taken.checked_mul(bytes)?)?;
            left = left.saturating_sub(taken.saturating_mul(payload));
        }
        Some(sum)
    }

    pub fn bytes(&self, read_len: u64) -> Option<usize> {
        if self.blocks == 0 {
            return Some(0);
        }
        let behind = (self.blocks - 1).min(COMMAND_BLOCKS_READ - 1) as usize;
        let waiting = behind * WAITS;
        let chunk = |most: usize, bytes: usize| most.min(CHUNK) * bytes;
        let nodes = self.nodes()?;
        let inserts = nodes.min(self.payload()?.div_ceil(packed::INSERT_LEN));
        let moves = if self.tails { size_of::<u64>() } else { 0 };
        let fixed =
            PARTS + waiting + chunk(inserts, size_of::<Held>()) + chunk(nodes, NODE + moves);
        let blocks = usize::try_from(self.blocks).ok()?;
        let landed = LANDED_READS.checked_mul(usize::try_from(read_len).ok()?)?;
        (blocks.checked_mul(A_BLOCK)?)
            .checked_add(self.pool()?)?
            .checked_add(fixed)?
            .checked_add(landed.min(blocks.checked_mul(UNIT_LEN)?))
    }
}

#[derive(Debug)]
enum Run {
    One(u64),
    Many(Box<[u64]>),
}

impl Run {
    fn as_slice(&self) -> &[u64] {
        match self {
            Self::One(bits) => std::slice::from_ref(bits),
            Self::Many(run) => run,
        }
    }
}

#[derive(Debug)]
struct Held {
    identity: Identity,
    deadline_ns: u64,
    run: Run,
    lifetime_ms: u32,
    order: u32,
    next: u32,
    tail: u16,
}

impl Held {
    fn paired(&self) -> bool {
        !absent((self.deadline_ns, self.lifetime_ms))
    }

    fn place(&self) -> Option<u64> {
        match self.run.as_slice() {
            &[_, place] if apart_in_bounds(1, self.tail) => Some(place),
            _ => None,
        }
    }

    fn extents(&self) -> &[u64] {
        let words = self.run.as_slice();
        &words[..words.len() - usize::from(self.place().is_some())]
    }

    fn stands(&self) -> bool {
        self.order != FREE
    }
}

#[derive(Debug)]
struct Gone {
    name: Name,
    next: u32,
    rest: u32,
}

#[derive(Debug)]
struct Slab<T> {
    chunks: Vec<Vec<T>>,
    len: usize,
}

impl<T> Default for Slab<T> {
    fn default() -> Self {
        Self {
            chunks: Vec::new(),
            len: 0,
        }
    }
}

impl<T> Slab<T> {
    fn push(&mut self, item: T, most: u32) -> u32 {
        if self.len.is_multiple_of(CHUNK) {
            let left = (most as usize).saturating_sub(self.len);
            self.chunks.push(Vec::with_capacity(left.clamp(1, CHUNK)));
        }
        let at = self.len;
        self.chunks[at / CHUNK].push(item);
        self.len += 1;
        at as u32
    }

    fn at(&self, at: u32) -> &T {
        &self.chunks[at as usize / CHUNK][at as usize % CHUNK]
    }

    fn at_mut(&mut self, at: u32) -> &mut T {
        &mut self.chunks[at as usize / CHUNK][at as usize % CHUNK]
    }

    fn iter(&self) -> impl Iterator<Item = (u32, &T)> + Clone {
        (0..).zip(self.chunks.iter().flatten())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    Held,
    Excluded,
    Past,
}

#[derive(Debug, Default)]
struct Told {
    rest: Slab<(Key, u64)>,
    moves: Option<Slab<u64>>,
}

#[derive(Debug, Default)]
struct Names {
    gone: Slab<Gone>,
    told: Box<Told>,
}

impl Names {
    fn stated(&self, gone: &Gone) -> Option<(Key, u64)> {
        (gone.rest != SHORT).then(|| *self.told.rest.at(gone.rest - 1))
    }

    fn unit(&self, gone: &Gone) -> Option<u64> {
        let moves = self.told.moves.as_ref().filter(|_| gone.rest != SHORT)?;
        Some(*moves.at(gone.rest - 1)).filter(|&unit| unit != 0)
    }

    fn removed(&self, gone: &Gone) -> Option<Removed> {
        let (name, rest) = (gone.name, self.stated(gone));
        (self.unit(gone).is_none()).then_some(Removed { name, rest })
    }

    fn removes(&self, gone: &Gone, entry: &Identity) -> bool {
        let named = || self.removed(gone).is_some_and(|gone| gone.names(entry));
        gone.name == name_of(entry) && named()
    }
}

#[derive(Debug)]
pub struct Table {
    held: Slab<Held>,
    names: Names,
    most: u32,
    node: u32,
    buckets: Vec<u32>,
    free: u32,
    count: usize,
    spans: usize,
    order: u32,
    slots: usize,
    pool: usize,
}

fn bucket_of((allocation, session): Name, buckets: usize) -> usize {
    let word = allocation ^ session.rotate_left(23);
    let bits = buckets.trailing_zeros();
    ((word ^ word >> 32).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 1 >> (63 - bits)) as usize
}

impl Table {
    pub fn new(bound: &Bound) -> Option<Self> {
        let nodes = bound.nodes()?;
        if nodes >= GONE as usize {
            return None;
        }
        Some(Self {
            held: Slab::default(),
            names: Names {
                gone: Slab::default(),
                told: Box::new(Told {
                    rest: Slab::default(),
                    moves: bound.tails.then(Slab::default),
                }),
            },
            most: nodes as u32,
            node: bound.node() as u32,
            buckets: vec![0; nodes.next_power_of_two()],
            free: 0,
            count: 0,
            spans: 0,
            order: 0,
            slots: bound.slots,
            pool: bound.pool()?,
        })
    }

    pub fn order(&self) -> u32 {
        self.order
    }

    fn past(&self) -> bool {
        let live = self.count.min(self.slots);
        let short = self.names.gone.len - self.names.told.rest.len;
        let used = self.count * HELD
            + self.spans * EXTENT
            + self.names.told.rest.len * self.node as usize
            + (short * FOLDED).max(short * NAMED + live * LIVE);
        used > self.pool || self.held.len.max(self.names.gone.len) >= (GONE - 1) as usize
    }

    pub fn bucket(&self, name: Name) -> usize {
        let bucket = bucket_of(name, self.buckets.len());
        hint_read((&raw const self.buckets[bucket]).cast());
        bucket
    }

    pub fn request(&self, bucket: usize) {
        let node = self.buckets[bucket];
        if node & GONE != 0 {
            hint_read((&raw const *self.names.gone.at((node & !GONE) - 1)).cast());
        } else if node != 0 {
            let held: *const u8 = (&raw const *self.held.at(node - 1)).cast();
            hint_read(held);
            hint_read(held.wrapping_add(64));
        }
    }

    pub fn insert(&mut self, new: &Inserted<'_>, place: Option<u64>) -> Placed {
        let bucket = bucket_of(name_of(&new.identity), self.buckets.len());
        let (mut behind, mut node) = (0, self.buckets[bucket]);
        while node & GONE != 0 {
            let gone = self.names.gone.at((node & !GONE) - 1);
            if self.names.removes(gone, &new.identity) {
                return Placed::Excluded;
            }
            (behind, node) = (node, gone.next);
        }
        let extents = new.extents();
        self.count += 1;
        self.spans += extents.len() + usize::from(place.is_some());
        if self.past() || self.order == FREE - 1 {
            return Placed::Past;
        }
        let run = match (extents.len(), place) {
            (1, None) => Run::One(extents.fold(0, |_, bits| bits)),
            _ => Run::Many(extents.chain(place).collect()),
        };
        let entry = Held {
            identity: new.identity,
            deadline_ns: new.deadline_ns,
            run,
            lifetime_ms: new.lifetime_ms,
            order: self.order,
            next: node,
            tail: new.tail,
        };
        self.order += 1;
        self.hang(bucket, behind, entry);
        Placed::Held
    }

    fn hang(&mut self, bucket: usize, behind: u32, entry: Held) {
        let at = match self.free {
            0 => self.held.push(entry, self.most),
            free => {
                let place = self.held.at_mut(free - 1);
                self.free = place.next;
                *place = entry;
                free - 1
            }
        };
        self.link(bucket, behind, at + 1);
    }

    pub fn shift(&mut self, moved: &Move) -> bool {
        let whole = Removed::from(moved.identity);
        let bucket = bucket_of(whole.name, self.buckets.len());
        let (mut node, mut known) = (self.buckets[bucket], false);
        while node & GONE != 0 {
            let gone = self.names.gone.at((node & !GONE) - 1);
            if self.names.removes(gone, &moved.identity) {
                return true;
            }
            let (next, rest) = (gone.next, gone.rest);
            if gone.name == whole.name
                && self.names.stated(gone) == whole.rest
                && let Some(moves) = &mut self.names.told.moves
            {
                *moves.at_mut(rest - 1) = moved.to;
                known = true;
            }
            node = next;
        }
        while node != 0 {
            let entry = self.held.at_mut(node - 1);
            if entry.identity == moved.identity {
                if entry.place() == Some(moved.from)
                    && let Run::Many(words) = &mut entry.run
                {
                    words[1] = moved.to;
                }
                return true;
            }
            node = entry.next;
        }
        known || self.name(bucket, &whole, moved.to)
    }

    fn name(&mut self, bucket: usize, named: &Removed, unit: u64) -> bool {
        let rest = match named.rest {
            Some(rest) => {
                if let Some(moves) = &mut self.names.told.moves {
                    moves.push(unit, self.most);
                }
                self.names.told.rest.push(rest, self.most) + 1
            }
            None => SHORT,
        };
        let named = Gone {
            name: named.name,
            next: self.buckets[bucket],
            rest,
        };
        let at = self.names.gone.push(named, self.most);
        self.buckets[bucket] = (at + 1) | GONE;
        !self.past()
    }

    fn link(&mut self, bucket: usize, behind: u32, node: u32) {
        match behind {
            0 => self.buckets[bucket] = node,
            gone if gone & GONE != 0 => self.names.gone.at_mut((gone & !GONE) - 1).next = node,
            held => self.held.at_mut(held - 1).next = node,
        }
    }

    /// `exclude` consumes the exclusion when it removes matching held entries.
    pub fn exclude(&mut self, removed: &Removed, paired: &mut u64) -> bool {
        let bucket = bucket_of(removed.name, self.buckets.len());
        let (mut behind, mut node, mut found) = (0, self.buckets[bucket], false);
        while node != 0 {
            if node & GONE != 0 {
                let at = (node & !GONE) - 1;
                let gone = self.names.gone.at(at);
                let (next, rest) = (gone.next, gone.rest);
                if gone.name == removed.name {
                    let Some(stated) = self.names.stated(gone) else {
                        return true;
                    };
                    match removed.rest {
                        None => (self.names.gone.at_mut(at).rest, found) = (SHORT, true),
                        Some(own) if own == stated => {
                            if let Some(moves) = &mut self.names.told.moves {
                                *moves.at_mut(rest - 1) = 0;
                            }
                            found = true;
                        }
                        Some(_) => {}
                    }
                }
                (behind, node) = (node, next);
                continue;
            }
            let entry = self.held.at_mut(node - 1);
            let next = entry.next;
            if !removed.names(&entry.identity) {
                (behind, node) = (node, next);
                continue;
            }
            *paired += u64::from(entry.paired());
            self.spans -= entry.run.as_slice().len();
            self.count -= 1;
            (entry.run, entry.order, entry.next) = (Run::One(0), FREE, self.free);
            self.free = node;
            self.link(bucket, behind, next);
            (node, found) = (next, true);
        }
        found || self.name(bucket, removed, 0)
    }

    pub fn apart(self) -> (Lists, Rest) {
        let (held, names) = (Arc::new(self.held), Arc::new(self.names));
        let lists = Lists {
            held: Arc::clone(&held),
            names: Arc::clone(&names),
            count: self.count,
        };
        let count = self.count;
        (lists, Rest { held, names, count })
    }
}

/// `Lists` and [`Rest`] can run concurrently on different threads.
#[derive(Debug, Default)]
pub struct Lists {
    held: Arc<Slab<Held>>,
    names: Arc<Names>,
    count: usize,
}

impl Lists {
    pub fn is_empty(&self) -> bool {
        self.held.len == 0 && self.names.gone.len == 0
    }

    pub(super) fn listed(self) -> Listed {
        let nodes = self.names.gone.iter().map(|(_, gone)| gone);
        let excluded = Exclusions::of(nodes.filter_map(|gone| self.names.removed(gone)));
        drop(self.names);
        let keys = standing(&self.held).map(|(_, entry)| entry.identity.key);
        (excluded, Bucketed::new(self.count, keys, |key| key))
    }
}

#[derive(Debug, Default)]
pub struct Rest {
    held: Arc<Slab<Held>>,
    names: Arc<Names>,
    count: usize,
}

fn standing(held: &Slab<Held>) -> impl Iterator<Item = (u32, &Held)> + Clone {
    held.iter().filter(|(_, entry)| entry.stands())
}

impl Rest {
    pub fn settle(
        self,
        ends: &[u32],
        extents: usize,
        report: &mut SuffixReport,
    ) -> (Live, Unlisted) {
        let Self { held, names, count } = self;
        let mut moved = Vec::new();
        if names.told.moves.is_some() {
            let shifts = || {
                names.gone.iter().filter_map(|(_, gone)| {
                    let (name, rest) = (gone.name, names.stated(gone));
                    let identity = Removed { name, rest }.whole()?;
                    let to = names.unit(gone)?;
                    Some(Shift { identity, to })
                })
            };
            moved.reserve_exact(shifts().count());
            moved.extend(shifts());
        }
        drop(names);
        let (fate, slots, spans) = fates(&held, ends);
        let mut levels = vec![false; ends.len()];
        let (mut words, mut left): (Vec<u64>, Vec<u64>) = (Vec::new(), Vec::new());
        for (at, entry) in standing(&held) {
            let wide = entry.extents().len() > extents;
            match fate[at as usize] {
                0 if wide => report.wide += 1,
                0 => {
                    words.push(u64::from(entry.order) << 32 | u64::from(at));
                    continue;
                }
                WITHHELD => {
                    report.withheld += 1;
                    levels[ends.partition_point(|&end| end <= entry.order)] = true;
                }
                _ => report.superseded += 1,
            }
            left.extend(entry.place());
            report.paired += u64::from(entry.paired());
        }
        drop(fate);
        let withheld = (0..levels.len()).filter(|&level| levels[level]);
        report.withheld_suffixes.extend(withheld);
        let mut aux = Vec::new();
        if !words.is_sorted() {
            aux.resize(words.len(), 0);
            sort_high(&mut words, &mut aux, 0, u64::BITS);
            words = std::mem::take(&mut aux);
        }
        let order = words.iter().map(|&word| word as u32).collect();
        drop((words, aux));
        let keys = standing(&held).map(|(_, entry)| &entry.identity.key);
        let patch = Unlisted::new((count, keys), slots, spans);
        let live = Live {
            held,
            order,
            left: left.into_boxed_slice(),
            moved: moved.into_boxed_slice(),
        };
        (live, patch)
    }
}

const WITHHELD: u8 = 1;
const SUPERSEDED: u8 = 2;

fn fates(held: &Slab<Held>, ends: &[u32]) -> (Vec<u8>, Vec<u64>, Vec<u64>) {
    let entries = || standing(held);
    let order = |at: u32| held.at(at).order;
    let mut fate = vec![0; held.len];
    let sorted = |mut words: Vec<u64>| {
        let mut aux = vec![0; words.len()];
        let spread = u64::BITS - words.iter().fold(0, |top, word| top | word).leading_zeros();
        sort_high(&mut words, &mut aux, 0, spread);
        aux
    };
    let high = key_high(held.len);
    let prints =
        entries().map(|(at, entry)| fingerprint(&entry.identity.key) & high | u64::from(at));
    let mut kept: Vec<&Key> = Vec::new();
    for run in sorted(prints.collect()).chunk_by_mut(|a, b| (*a ^ *b) & high == 0) {
        if run.len() == 1 {
            continue;
        }
        let place = |word: u64| (word & !high) as u32;
        run.sort_unstable_by_key(|&word| std::cmp::Reverse(order(place(word))));
        kept.clear();
        for &word in &*run {
            let key = &held.at(place(word)).identity.key;
            match kept.contains(&key) {
                true => fate[place(word) as usize] = SUPERSEDED,
                false => kept.push(key),
            }
        }
    }
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    let slots =
        entries().map(|(at, entry)| entry.identity.allocation & !0xFFFF_FFFF | u64::from(at));
    let mut slots = sorted(slots.collect());
    for run in slots.chunk_by(|a, b| a >> 32 == b >> 32) {
        if run.len() > 1 {
            let latest = run
                .iter()
                .map(|&word| word as u32)
                .max_by_key(|&at| order(at));
            let others = run.iter().map(|&word| word as u32);
            pairs.extend(
                others
                    .zip(latest.into_iter().cycle())
                    .filter(|pair| pair.0 != pair.1),
            );
        }
    }
    let packed = |bits: &u64| {
        let (start, end) = span(*bits);
        start << 7 | (end - start)
    };
    let claims = || {
        entries().flat_map(|(at, entry)| entry.extents().iter().map(move |bits| (packed(bits), at)))
    };
    let end = |claim: u64| (claim >> 7) + (claim & 127);
    let spans = sorted(claims().map(|claim| claim.0).collect());
    let clear = spans.windows(2).all(|pair| end(pair[0]) <= pair[1] >> 7);
    slots.iter_mut().for_each(|word| *word >>= 32);
    let mut owned: Vec<(u64, u32)> = Vec::new();
    if !clear {
        owned.extend(claims());
        owned.sort_unstable();
    }
    let laps = || {
        owned.iter().enumerate().flat_map(|(at, claim)| {
            let later = owned[at + 1..].iter();
            let lapping = later.take_while(|other| other.0 >> 7 < end(claim.0));
            lapping.map(|other| (claim.1, other.1))
        })
    };
    let ordered = |(a, b): (u32, u32)| if order(a) < order(b) { (a, b) } else { (b, a) };
    let clashes = || pairs.iter().copied().chain(laps()).map(ordered);
    let higher = |(a, b): (u32, u32)| {
        let (a, b) = (order(a), order(b));
        ends.iter().any(|&end| a < end && end <= b)
    };
    for (earlier, _) in clashes().filter(|&pair| higher(pair)) {
        fate[earlier as usize] = SUPERSEDED;
    }
    for (earlier, later) in clashes().filter(|&pair| !higher(pair)) {
        let (earlier, later) = (earlier as usize, later as usize);
        if fate[earlier] != SUPERSEDED {
            (fate[earlier], fate[later]) = (WITHHELD, fate[later].max(WITHHELD));
        }
    }
    (fate, slots, spans)
}

#[derive(Debug, Clone, Copy)]
pub struct LiveEntry<'a> {
    pub identity: &'a Identity,
    pub deadline_ns: u64,
    pub lifetime_ms: u32,
    pub tail: u16,
    pub extents: &'a [u64],
}

#[derive(Debug, Default)]
pub struct Live {
    held: Arc<Slab<Held>>,
    order: Box<[u32]>,
    left: Box<[u64]>,
    moved: Box<[Shift]>,
}

impl Live {
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn members(&self) -> impl Iterator<Item = (Identity, u64)> + '_ {
        let held = self.order.iter().map(|&at| self.held.at(at));
        held.filter_map(|entry| Some((entry.identity, entry.place()?)))
    }

    pub fn left(&self) -> impl Iterator<Item = u64> + '_ {
        self.left.iter().copied()
    }

    pub fn moved(&self) -> &[Shift] {
        &self.moved
    }

    pub fn iter(&self) -> impl Iterator<Item = LiveEntry<'_>> {
        self.order.iter().enumerate().map(|(place, &at)| {
            if let Some(&ahead) = self.order.get(place + 16) {
                hint_read((&raw const *self.held.at(ahead)).cast());
            }
            let entry = self.held.at(at);
            LiveEntry {
                identity: &entry.identity,
                deadline_ns: entry.deadline_ns,
                lifetime_ms: entry.lifetime_ms,
                tail: entry.tail,
                extents: entry.extents(),
            }
        })
    }
}

#[cfg(any(test, fuzzing))]
impl LiveEntry<'_> {
    pub fn entry(&self) -> super::capture::CaptureEntry {
        super::capture::CaptureEntry {
            key: self.identity.key,
            allocation: self.identity.allocation,
            session: self.identity.session,
            version: self.identity.version,
            deadline_ns: self.deadline_ns,
            lifetime_ms: self.lifetime_ms,
            tail: self.tail,
            extents: self.extents.to_vec(),
        }
    }
}

#[cfg(test)]
impl Table {
    pub fn admits(bound: &Bound, inserts: usize, short: usize) -> bool {
        let mut table = Self::new(bound).expect("the bound has a table");
        (table.count, table.spans, table.names.gone.len) = (inserts, inserts, short);
        !table.past()
    }

    pub fn drop_key(&mut self, key: &Key) {
        let entries = self.held.iter().filter(|(_, entry)| entry.stands());
        let earlier = entries.filter(|(_, entry)| entry.identity.key == *key);
        let earlier: Vec<Identity> = earlier.map(|(_, entry)| entry.identity).collect();
        for identity in earlier {
            self.exclude(&identity.into(), &mut 0);
        }
    }
}
