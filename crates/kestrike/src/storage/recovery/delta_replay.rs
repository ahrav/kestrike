//! Replay of a tenure chain's mutation suffixes over the named checkpoint's entries: the blocks of each ancestry
//! suffix from the cut, read and checked one by one, their records regrouped whole, and the frontier applied in the
//! preservation model's order.
//!
//! - CHECK-BEFORE-APPLY: a block applies only after its identity, crc, content and continuation checks, and a record
//!   only when whole; any failed check is a hole.
//! - FRONTIER: In any suffix, each REMOVE, including the REMOVE half of a REPLACE, in a record that decodes whole
//!   excludes its identity before the suffix's first hole and behind a damage hole. An identity names one
//!   incarnation. A tail hole ends its suffix's exclusions. The stop of a closed suffix does not: behind it
//!   CLOSED-TAIL counts each whole removal.
//! - NO-SKIP: An INSERT applies only before its suffix's first hole. A hole is damage below the certified end, in a
//!   block that passed its identity and crc checks, or where a later block of the suffix passed them and names a
//!   command that starts above the hole (BLOCK-NAMES-COMMAND of `delta`, COMMAND-START of `suffix`). Every other
//!   hole is the tail. Replay counts the inserts it drops behind damage and drops the records behind a tail. A block
//!   that passed its identity and crc checks and fails its content check names its own LSN.
//! - CLOSED-TAIL: if a later suffix in the ancestry belongs to a different session, the earlier suffix is closed at
//!   its certified end. The first LSN in its range at or above that end is its stop: that suffix's first hole when
//!   no earlier hole stands, and a tail, so the report stays installable. Replay reads the blocks from the stop to
//!   the end of the suffix's range for their removals alone. Of a block there that passes its checks, each record
//!   that is whole excludes what it removes, also where the record began below the stop, and no INSERT, no
//!   inserting half of a REPLACE and no MOVE applies. A block there that no read returned or that fails a check is
//!   the suffix's unwritten end: it enters no count of the report, classes no hole and takes no second read. No
//!   load raises a certified end by what it reads there. Replay reads the ancestry's last suffix, and a
//!   suffix followed by suffixes of its own session alone, over its whole range.
//! - ONE-OWNER: the checkpoint is level 0 and suffix `k` level `k + 1`. A later entry of a key supersedes earlier
//!   ones; an entry sharing a payload unit or a slot with an entry of a later level, superseded or not, is
//!   superseded, because that level's tenure allocated it only after its recovery excluded the earlier owner. Loss stays local to the
//!   entries a fault names; [`SuffixReport::installable`] states the replay's own condition for installing, and the
//!   warm install also refuses a load that withheld any entry.
//!   An entry that a record excluded neither supersedes another entry nor counts as superseded itself.

use crate::failover::records::{Layout, Suffix};
use crate::index::Key;
use crate::net::ownership::Shard;

use super::super::allocation::AllocationId;
use super::super::device::BlockWrite;
use super::super::geometry::DIRECT_UNITS;
use super::super::portable::recovery::{absent, malformed};
use super::super::prefetch::hint_read;
use super::super::record::{Crc32c, HeaderMismatch, RecordPricer, admits};
#[cfg(any(test, fuzzing))]
use super::super::tail_page::ReadPlaces;
#[cfg(any(test, fuzzing))]
use super::capture::CaptureEntry;
use super::delta::{
    Assembler, Block, BlockHole, Decoded, Identity, Inserted, MOVE, Move, Name, Part, Removed,
    UNIT_LEN, blocks, command, halves, moved, name_of, names, open, span, verifies,
};
use super::held::{Bound, Lists, Live, Placed, Rest, Table};
use super::load_guard::{LoadCause, LoadLimits, LoadRefusal, checked, end_fits, extent_range};
use super::suffix::BOUND_VERSION;

/// A hole in a suffix: the first block that failed and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hole {
    pub lsn: u64,
    pub cause: BlockHole,
}

/// What a replay found beside its live entries. A caller installs the entries only once the report is
/// [`installable`](Self::installable), and reports the holes.
#[must_use]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SuffixReport {
    pub excluded: u64,
    pub superseded: u64,
    pub withheld: u64,
    /// `withheld_suffixes` lists the ancestry position of each suffix that holds a withheld entry, in ascending order.
    pub withheld_suffixes: Vec<usize>,
    pub dropped: u64,
    /// `paired` counts discarded inserts that store a present portable pair.
    pub paired: u64,
    /// The first hole of each suffix that is damage.
    pub damage: Vec<Hole>,
    /// The first hole of each suffix that ends its unflushed tail.
    pub tails: Vec<Hole>,
    /// `behind` contains `(hole.lsn, count)` for each tail hole when at least one later block in the same suffix
    /// passes its identity and crc checks; `count` is the number of such blocks.
    pub behind: Vec<(u64, u64)>,
    /// The LSNs whose unit the device could not read, the region's end of each suffix recorded longer than it, and,
    /// when the replay refuses its limits, the first LSN it leaves unread.
    pub unread: Vec<u64>,
    pub disputed: Vec<u64>,
    /// The LSNs at or above their suffix's certified end whose block passes the other block-write encoding's checks
    /// of its length, record header and chunk checksum and, for the sealed encoding, its sector stamps
    /// (`delta::verifies`); the check parses no part.
    pub other: Vec<u64>,
    /// Suffixes recorded longer than their region.
    pub overlong: u64,
    /// `limited` lists the LSNs of the damage holes whose block's first failure has class [`LoadCause::Limit`]: an
    /// insert that fails `limits` when the reader admits its session, its incarnation exceeds 0, and its
    /// expiry pair is absent or
    /// well-formed, or a header key mismatch on a block that verifies under the other block-write encoding.
    pub limited: Vec<u64>,
    /// `missed` counts blocks whose decode returned `BlockHole::Unread`.
    pub missed: u64,
    pub first_missed: Option<u64>,
    /// `wide` counts otherwise live INSERTs that exceed [`LoadLimits::extents`].
    pub wide: u64,
    pub crowded: Option<u64>,
}

impl SuffixReport {
    /// The warm install also refuses a load that withheld a slot or suffix entry. An unread
    /// unit may yield its records on a later read. Under a damage hole the entries are a partial history of the
    /// hole's suffix: they lack the inserts the hole lost and every insert behind it, and may keep an entry whose
    /// REMOVE the hole held. Tails, exclusions, supersessions and withheld entries are the replay's
    /// outcome and leave the report installable; the warm install still refuses a load with a withheld entry.
    /// A dropped insert belongs to a record that passes its checks after the suffix's first hole, so its report
    /// contains damage.
    pub fn installable(&self) -> bool {
        self.unread.is_empty()
            && self.damage.is_empty()
            && self.other.is_empty()
            && self.crowded.is_none()
    }

    fn miss(&mut self, lsn: u64) {
        self.missed += 1;
        self.first_missed = Some(self.first_missed.map_or(lsn, |first| first.min(lsn)));
    }

    pub(super) fn withhold(&mut self, blocks: impl IntoIterator<Item = (u64, bool)>) {
        let listed = self.unread.len();
        for (lsn, disputed) in blocks {
            self.disputed.extend(disputed.then_some(lsn));
            self.other.retain(|&held| held != lsn);
            self.limited.retain(|&held| held != lsn);
            if !self.unread.contains(&lsn) {
                self.unread.push(lsn);
                self.miss(lsn);
            }
            let holes = self.damage.iter_mut().chain(&mut self.tails);
            for hole in holes.filter(|hole| hole.lsn == lsn) {
                hole.cause = BlockHole::Unread;
            }
        }
        if self.unread.len() > listed {
            self.unread.sort_unstable();
        }
    }

    /// The class of the damage holes whose block was read: `Limit` when `limited` lists each of them, `Saved` when
    /// it lists fewer, and `None` when the report has no such hole.
    pub fn damage_cause(&self) -> Option<LoadCause> {
        let read = |hole: &&Hole| hole.cause != BlockHole::Unread;
        let mut read = self.damage.iter().filter(read).peekable();
        read.peek()?;
        match read.all(|hole| self.limited.contains(&hole.lsn)) {
            true => Some(LoadCause::Limit),
            false => Some(LoadCause::Saved),
        }
    }
}

/// A suffix's first hole, whether it is damage, and whether its block's first failure has class
/// [`LoadCause::Limit`].
#[derive(Debug, Clone, Copy)]
struct FirstHole {
    hole: Hole,
    damaged: bool,
    limited: bool,
    kept: u64,
    behind: u64,
}

/// `Checked` stores one inclusive LSN range for each suffix whose first hole takes its class from other blocks: the
/// blocks of a failed record check, or the later block whose passed checks class the hole as damage.
pub type Checked = Vec<(u64, u64)>;

#[cfg(test)]
thread_local! {
    /// `PROBES` tracks verifications this thread's replays perform under the other block-write encoding.
    pub(crate) static PROBES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    pub(crate) static LOADS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub(super) type Whole = (Name, (Key, u64));

/// Items in the order of the bucket their key hashes to, then their own, and the end of each bucket's run among
/// them: a search reads the ends of one bucket and searches its sorted run.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Bucketed<T> {
    items: Vec<T>,
    ends: Vec<usize>,
}

impl<T: Ord + Copy + Default> Bucketed<T> {
    /// `items` under one bucket per item, rounded up to a power of two, where `key` gives an item's key: a count
    /// of each bucket's items gives its run, each item goes to the next place of its bucket's run, and each run
    /// then sorts.
    pub(super) fn new(
        count: usize,
        items: impl Iterator<Item = T> + Clone,
        key: fn(&T) -> &Key,
    ) -> Self {
        let bits = count.next_power_of_two().trailing_zeros();
        Self::laid(count, items, |item| bucket(key(item), bits))
    }

    fn laid(
        count: usize,
        items: impl Iterator<Item = T> + Clone,
        bucket: impl Fn(&T) -> usize,
    ) -> Self {
        let mut ends = vec![0; count.next_power_of_two()];
        for item in items.clone() {
            ends[bucket(&item)] += 1;
        }
        let mut start = 0;
        for count in &mut ends {
            start += std::mem::replace(count, start);
        }
        let mut placed = vec![T::default(); count];
        for item in items {
            let at = &mut ends[bucket(&item)];
            placed[*at] = item;
            *at += 1;
        }
        let mut from = 0;
        for &end in &ends {
            placed[from..end].sort_unstable();
            from = end;
        }
        Self {
            items: placed,
            ends,
        }
    }

    /// Whether the items hold `item`, whose key is `key`.
    pub(super) fn holds(&self, item: &T, key: &Key) -> bool {
        let bucket = bucket(key, self.ends.len().trailing_zeros());
        let from = bucket.checked_sub(1).map_or(0, |before| self.ends[before]);
        let run = &self.items[from..self.ends[bucket]];
        if run.len() <= SCAN {
            run.contains(item)
        } else {
            run.binary_search(item).is_ok()
        }
    }
}

fn sorted<T: Ord + Copy + Default>(
    count: usize,
    items: impl Iterator<Item = T> + Clone,
    name: fn(&T) -> Name,
) -> Vec<T> {
    let top = items.clone().map(|item| name(&item).0).max().unwrap_or(0);
    let bits = count.next_power_of_two().trailing_zeros();
    let spare = (u64::BITS - top.leading_zeros()).saturating_sub(bits);
    let bucket = |item: &T| name(item).0.checked_shr(spare).unwrap_or(0) as usize;
    Bucketed::laid(count, items, bucket).items
}

fn merged(
    (a, b): (impl Iterator<Item = u32>, impl Iterator<Item = u32>),
) -> impl Iterator<Item = u32> {
    let (mut a, mut b) = (a.peekable(), b.peekable());
    std::iter::from_fn(move || {
        let heads = [a.peek(), b.peek()];
        let least = heads.into_iter().flatten().min().copied()?;
        while a.next_if_eq(&least).is_some() {}
        while b.next_if_eq(&least).is_some() {}
        Some(least)
    })
}

/// Binary search keeps lookup comparisons logarithmic for collision-heavy buckets above this threshold.
const SCAN: usize = 8;

/// The bucket of `key` among `2^bits`: the top bits of the product that also places its filter word.
fn bucket(key: &Key, bits: u32) -> usize {
    (key_word(key).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 1 >> (63 - bits)) as usize
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Exclusions {
    short: Vec<Name>,
    whole: Vec<Whole>,
    slots: Box<[u32]>,
}

impl Exclusions {
    pub(super) fn of(removed: impl Iterator<Item = Removed> + Clone) -> Self {
        let whole = (removed.clone()).filter_map(|gone| Some((gone.name, gone.rest?)));
        let short = removed.filter(|gone| gone.rest.is_none());
        let short = short.map(|gone| gone.name);
        let short = sorted(short.clone().count(), short, |name| *name);
        let whole = sorted(whole.clone().count(), whole, |whole| whole.0);
        let mut slots = Vec::with_capacity(short.len() + whole.len());
        slots.extend(merged((
            short.iter().map(|name| slot_of(name.0)),
            whole.iter().map(|whole| slot_of(whole.0.0)),
        )));
        Self {
            short,
            whole,
            slots: slots.into_boxed_slice(),
        }
    }

    fn is_empty(&self) -> bool {
        self.short.is_empty() && self.whole.is_empty()
    }

    fn holds(&self, seek: &mut Seek, entry: &Identity) -> bool {
        let name = name_of(entry);
        let short = seek.short.from(&self.short, |name| *name, name);
        if short.first() == Some(&name) {
            seek.short.pass();
            return true;
        }
        let whole = seek.whole.from(&self.whole, |whole| whole.0, name);
        let mut whole = whole.iter().take_while(|whole| whole.0 == name);
        let held = whole.any(|whole| whole.1 == (entry.key, entry.version));
        if held {
            seek.whole.pass();
        }
        held
    }
}

/// [`fate`](Self::fate) determines each checkpoint entry's fate from the suffix's removals and its surviving entries.
#[derive(Debug, PartialEq, Eq)]
pub struct Patch {
    excluded: Exclusions,
    keys: Bucketed<Key>,
    slots: Vec<u32>,
    spans: Vec<(u64, u64)>,
    /// The end of every [`STRIDE`]th span, which a span search reads before the spans themselves.
    ends: Vec<u64>,
    /// A hashed bit filter, at least 32 bits per word, over the keys of the suffix entries and the 64-unit blocks
    /// their spans touch, each setting three bits of one filter word: an entry that
    /// meets the patch by its key or a unit finds every bit of its key or of a block of its extents set.
    filter: Vec<u64>,
}

/// The count of spans from one sampled span to the next.
const STRIDE: usize = 64;

/// The filter word of a key.
fn key_word(key: &Key) -> u64 {
    (key.as_chunks::<8>().0.iter()).fold(0, |word, part| word ^ u64::from_le_bytes(*part))
}

/// The filter words of the 64-unit blocks the units `[start, end)` touch.
fn block_words((start, end): (u64, u64)) -> impl Iterator<Item = u64> {
    (start >> 6..=end.saturating_sub(1).max(start) >> 6).map(|block| block ^ 0xA5A5_0000_0000_0000)
}

fn slot_of(allocation: u64) -> u32 {
    AllocationId::of_record_tag(allocation).slot_index() as u32
}

#[derive(Debug, Default)]
pub struct Seek {
    named: Walk<u32>,
    slots: Walk<u32>,
    short: Walk<Name>,
    whole: Walk<Name>,
}

#[derive(Debug, Default)]
struct Walk<T> {
    at: usize,
    below: Option<T>,
}

impl<T: Ord + Copy> Walk<T> {
    fn from<'l, I>(&mut self, list: &'l [I], of: fn(&I) -> T, asked: T) -> &'l [I] {
        let below = |held: &I| {
            #[cfg(test)]
            LOADS.set(LOADS.get() + 1);
            of(held) < asked
        };
        if self.below.is_none_or(|last| asked <= last) {
            self.at = list.partition_point(below);
        }
        let ahead = &list[self.at..];
        let mut reach = 1;
        while ahead.get(reach - 1).is_some_and(below) {
            reach *= 2;
        }
        let last = &ahead[reach / 2..(reach - 1).min(ahead.len())];
        self.at += reach / 2 + last.partition_point(below);
        self.below = Some(asked);
        &list[self.at..]
    }

    fn pass(&mut self) {
        self.at += 1;
    }
}

/// A checkpoint entry's fate under a [`Patch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Kept,
    Excluded,
    Superseded,
}

/// The filter word of `word` and its three bits there, by multiplicative hashing: the product's top bits select
/// the filter word and its low eighteen bits the three bits.
fn probe(word: u64, words: usize) -> (usize, u64) {
    let hashed = word.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let at = hashed >> 1 >> (63 - words.trailing_zeros());
    let bits = 1 << (hashed & 63) | 1 << (hashed >> 6 & 63) | 1 << (hashed >> 12 & 63);
    (at as usize, bits)
}

pub(super) type Listed = (Exclusions, Bucketed<Key>);

/// [`listed`](Self::listed) adds the exclusion and key lists to `Unlisted` and returns the complete [`Patch`].
#[derive(Debug)]
pub struct Unlisted {
    slots: Vec<u32>,
    spans: Vec<(u64, u64)>,
    ends: Vec<u64>,
    filter: Vec<u64>,
}

impl Unlisted {
    pub(super) fn new<'k>(
        (count, keys): (usize, impl Iterator<Item = &'k Key>),
        slots: Vec<u64>,
        packed: Vec<u64>,
    ) -> Self {
        let mut spans: Vec<(u64, u64)> = Vec::with_capacity(packed.len());
        for claim in packed {
            let (start, end) = (claim >> 7, (claim >> 7) + (claim & 127));
            match spans.last_mut() {
                Some(earlier) if start <= earlier.1 => earlier.1 = earlier.1.max(end),
                _ => spans.push((start, end)),
            }
        }
        let held: Vec<u32> = slots.iter().map(|&slot| slot as u32).collect();
        drop(slots);
        let blocks: usize = (spans.iter().map(|&span| block_words(span).count())).sum();
        let words = (32 * (count + blocks)).next_power_of_two().max(64) / 64;
        let mut filter = vec![0; words];
        let mut set = |word| {
            let (at, bits) = probe(word, words);
            filter[at] |= bits;
        };
        keys.map(key_word).for_each(&mut set);
        (spans.iter().flat_map(|&span| block_words(span))).for_each(set);
        Self {
            slots: held,
            ends: (spans.iter().step_by(STRIDE).map(|span| span.1)).collect(),
            spans,
            filter,
        }
    }

    pub(super) fn listed(self, (excluded, keys): Listed) -> Patch {
        let Self {
            slots,
            spans,
            ends,
            filter,
        } = self;
        Patch {
            excluded,
            keys,
            slots,
            spans,
            ends,
            filter,
        }
    }
}

impl Patch {
    #[cfg(test)]
    pub(super) fn new((excluded, keys): Listed, slots: Vec<u64>, packed: Vec<u64>) -> Self {
        let held = (keys.items.len(), keys.items.iter());
        Unlisted::new(held, slots, packed).listed((excluded, keys))
    }

    #[cfg(test)]
    pub(super) fn empty() -> Self {
        let keys = Bucketed::new(0, std::iter::empty(), |key| key);
        Self::new((Exclusions::default(), keys), Vec::new(), Vec::new())
    }

    /// The first span that ends past unit `start`. The search starts at the last sampled span that ends at or before
    /// `start`, or at the first span when none does, and covers the two [`STRIDE`]s of spans from there, which hold
    /// the span.
    fn span_past(&self, start: u64) -> Option<&(u64, u64)> {
        let run = self
            .ends
            .partition_point(|&end| end <= start)
            .saturating_sub(1)
            * STRIDE;
        let spans = &self.spans[run..];
        let spans = &spans[..spans.len().min(2 * STRIDE)];
        spans.get(spans.partition_point(|span| span.1 <= start))
    }

    /// Requests the filter words [`fate`](Self::fate) reads for the key and for the first 64-unit block of the first
    /// extent of the entry of identity `entry` and extents `extents`.
    pub fn request(&self, entry: &Identity, extents: &[u64]) {
        let block = extents.first().map_or(0, |&bits| span(bits).0 >> 6);
        for word in [key_word(&entry.key), block ^ 0xA5A5_0000_0000_0000] {
            hint_read((&raw const self.filter[probe(word, self.filter.len()).0]).cast());
        }
    }

    fn hits(&self, word: u64) -> bool {
        let (at, bits) = probe(word, self.filter.len());
        self.filter[at] & bits == bits
    }

    /// Whether the patch changes no entry.
    pub fn is_empty(&self) -> bool {
        self.excluded.is_empty() && self.keys.items.is_empty()
    }

    /// The fate of the checkpoint entry of identity `entry` and extents `extents`: `Excluded` when a record excluded
    /// the identity, else `Superseded` when the entry shares a key, a slot or a payload unit with a suffix entry, else
    /// `Kept`: the fate ONE-OWNER gives a checkpoint entry that shares no key, slot or unit with another checkpoint
    /// entry. The fate is the same under any `seek` that only this patch's searches have moved.
    pub fn fate(&self, seek: &mut Seek, entry: &Identity, extents: &[u64]) -> Fate {
        let meets = |&bits: &u64| {
            let (start, end) = span(bits);
            #[cfg(test)]
            if planted(Plant::SpanBlind) {
                return false;
            }
            // A span past `DIRECT_UNITS` units fails the guard's bounds; it skips the filter, whose probes grow with it.
            (end - start > u64::from(DIRECT_UNITS)
                || block_words((start, end)).any(|w| self.hits(w)))
                && self.span_past(start).is_some_and(|span| span.0 < end)
        };
        let slot = slot_of(entry.allocation);
        let of = |held: &u32| *held;
        let named = seek.named.from(&self.excluded.slots, of, slot).first() == Some(&slot);
        if named && self.excluded.holds(seek, entry) {
            return Fate::Excluded;
        }
        let taken = seek.slots.from(&self.slots, of, slot).first() == Some(&slot);
        let key = || self.hits(key_word(&entry.key)) && self.keys.holds(&entry.key, &entry.key);
        match taken || key() || extents.iter().any(meets) {
            true => Fate::Superseded,
            false => Fate::Kept,
        }
    }
}

/// A planted defect for a negative control.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    /// Inserts after a hole apply.
    SkipHoles,
    /// A REPLACE cut by a hole excludes its old identity from its first part alone.
    PartialRecord,
    /// No record excludes.
    NoExclusion,
    /// The last suffix drops its intact inserts of even slots and names them as dropped.
    DropIntact,
    /// A checkpoint entry sharing only units with a suffix entry is kept.
    SpanBlind,
    /// Every insert, a REPLACE's new entry included, leaves the replay before it applies: it supersedes nothing and
    /// enters no level.
    DropInserts,
    /// `OpenTail` applies in full the records of a predecessor suffix that another session's suffix follows, its
    /// inserts at and above its certified end among them.
    OpenTail,
    /// With `HideUnread`, a failed read increments `load.missed` and leaves `load.unread` unchanged.
    HideUnread,
    DropEarlier,
    ExcludeBehindHole,
    ForgetHole,
    /// Reads each verified block as a command of its own: the block's own LSN stands as its command's start.
    OwnStart,
}

#[cfg(test)]
thread_local! {
    pub(crate) static PLANT: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(super) fn planted(plant: Plant) -> bool {
    PLANT.with(std::cell::Cell::get) == Some(plant)
}

/// The end of the delta region of `layout` for `suffix`: its start plus the region's `J` blocks. A replay reads the
/// suffix's blocks below it, and a suffix that ends above it is overlong.
pub fn region_end(suffix: &Suffix, layout: &Layout) -> u64 {
    suffix.start.saturating_add(blocks(layout))
}

/// The LSNs of `suffix` a replay from `cut` reads over the delta region of `layout`: from the later of its start and
/// the cut to the earlier of its end and [`region_end`].
pub fn lsns(suffix: &Suffix, cut: u64, layout: &Layout) -> std::ops::Range<u64> {
    suffix.start.max(cut)..suffix.end.min(region_end(suffix, layout))
}

/// Under CLOSED-TAIL, a later suffix from another session closes `ancestry[level]` at its certified end: replay
/// applies its records in full below that end alone.
pub fn closed(ancestry: &[Suffix], level: usize) -> bool {
    let session = ancestry[level].session;
    let later = &ancestry[level + 1..];
    let closed = later.iter().any(|later| later.session != session);
    #[cfg(test)]
    let closed = closed && !planted(Plant::OpenTail);
    closed
}

/// `replayed` yields, for each suffix of `ancestry`, the LSNs whose blocks a replay from `cut` reads and applies in
/// full: [`lsns`], bounded above by the certified end of a [`closed`] suffix.
pub fn replayed<'a>(
    ancestry: &'a [Suffix],
    cut: u64,
    layout: &'a Layout,
) -> impl DoubleEndedIterator<Item = std::ops::Range<u64>> + ExactSizeIterator + 'a {
    ancestry.iter().enumerate().map(move |(level, suffix)| {
        let range = lsns(suffix, cut, layout);
        match closed(ancestry, level) {
            true => range.start..range.end.min(suffix.certified.max(range.start)),
            false => range,
        }
    })
}

/// `late` yields, for each suffix of `ancestry`, the LSNs behind its [`replayed`] range that a replay from `cut`
/// reads for their removals alone: the blocks of a [`closed`] suffix from the later of its certified end and the cut
/// to the end of [`lsns`] (CLOSED-TAIL). The range of a suffix that is not closed is empty.
pub fn late<'a>(
    ancestry: &'a [Suffix],
    cut: u64,
    layout: &'a Layout,
) -> impl DoubleEndedIterator<Item = std::ops::Range<u64>> + ExactSizeIterator + 'a {
    let runs = ancestry.iter().zip(replayed(ancestry, cut, layout));
    runs.map(move |(suffix, run)| run.end..lsns(suffix, cut, layout).end)
}

/// `reads` yields the LSN ranges whose blocks a load from `cut` reads, in the order its replay takes them: the
/// [`replayed`] range of each suffix and then its [`late`] range. A read command covers blocks of one range, so
/// none holds a block below a closed end beside one at or above it.
pub fn reads<'a>(
    ancestry: &'a [Suffix],
    cut: u64,
    layout: &'a Layout,
) -> impl DoubleEndedIterator<Item = std::ops::Range<u64>> + 'a {
    let ranges = replayed(ancestry, cut, layout).zip(late(ancestry, cut, layout));
    ranges.flat_map(|(run, late)| [run, late])
}

/// At a warm start, this build charges the full suffix for [`BOUND_VERSION`] values in the inclusive range
/// `BOUNDS_CHARGED`.
pub const BOUNDS_CHARGED: (u32, u32) = (1, 2);

const _: () = assert!(BOUNDS_CHARGED.0 <= BOUND_VERSION && BOUND_VERSION <= BOUNDS_CHARGED.1);

#[derive(Debug, Default)]
struct Open {
    assembler: Assembler,
    first: Option<FirstHole>,
    began: Option<u64>,
    range: Option<(u64, u64)>,
    waiting: Option<Box<Waiting>>,
}

#[derive(Debug, Default)]
struct Waiting {
    whole: Vec<Identity>,
    short: Vec<Name>,
}

impl Waiting {
    fn push(&mut self, gone: Removed) {
        match gone.whole() {
            Some(gone) => self.whole.push(gone),
            None => self.short.push(gone.name),
        }
    }

    fn removed(self) -> impl Iterator<Item = Removed> {
        let short = self.short.into_iter();
        let short = short.map(|name| Removed { name, rest: None });
        self.whole.into_iter().map(Removed::from).chain(short)
    }
}

#[derive(Debug)]
pub struct Fold {
    crc: Crc32c,
    write: BlockWrite,
    shard: Shard,
    reader: u64,
    layout: Layout,
    limits: LoadLimits,
    pricer: RecordPricer,
    cut: u64,
    ancestry: Vec<Suffix>,
    level: usize,
    next: u64,
    end: u64,
    /// Whether `next..end` is the level's [`late`] range, whose blocks count for their removals alone.
    late: bool,
    open: Open,
    report: SuffixReport,
    checked: Checked,
    table: Option<Table>,
    ends: Vec<u32>,
    parts: Vec<Part<'static>>,
    asked: Vec<usize>,
}

#[cfg(any(test, fuzzing))]
pub type Folded = (Live, SuffixReport, Patch, Checked);

#[derive(Debug, Default)]
pub struct Settle {
    rest: Rest,
    ends: Vec<u32>,
    extents: usize,
    report: SuffixReport,
    checked: Checked,
}

impl Settle {
    pub(super) fn refused(report: SuffixReport) -> Self {
        Self {
            report,
            ..Self::default()
        }
    }

    pub(super) fn settled(mut self) -> (Live, SuffixReport, Unlisted, Checked) {
        let report = &mut self.report;
        let (live, patch) = self.rest.settle(&self.ends, self.extents, report);
        (live, self.report, patch, self.checked)
    }
}

impl Fold {
    pub fn new(
        (crc, write): (Crc32c, BlockWrite),
        (shard, reader): (Shard, u64),
        (layout, limits): (&Layout, &LoadLimits),
        (cut, ancestry): (u64, &[Suffix]),
    ) -> Result<Self, LoadRefusal> {
        let (pricer, _) = checked(*limits)?;
        let bound = Bound::of(ancestry, cut, layout, limits);
        let table = bound.and_then(|bound| Table::new(&bound));
        let mut fold = Self {
            crc,
            write,
            shard,
            reader,
            layout: *layout,
            limits: *limits,
            pricer,
            cut,
            ancestry: ancestry.to_vec(),
            level: 0,
            next: 0,
            end: 0,
            late: false,
            open: Open::default(),
            report: SuffixReport::default(),
            checked: Checked::new(),
            table: Some(table.ok_or(LoadRefusal::Limits)?),
            ends: Vec::with_capacity(ancestry.len()),
            parts: Vec::new(),
            asked: Vec::new(),
        };
        fold.records();
        Ok(fold)
    }

    pub fn expects(&self) -> Option<u64> {
        (self.level < self.ancestry.len()).then_some(self.next)
    }

    pub fn take(&mut self, first: u64, count: u64, bytes: &mut [u8]) {
        #[cfg(test)]
        if planted(Plant::ForgetHole) {
            self.open.first = None;
        }
        for lsn in first..first.saturating_add(count) {
            while self.expects().is_some_and(|next| next < lsn) {
                self.block(None);
            }
            if self.expects() == Some(lsn) {
                let at = (lsn - first) as usize * UNIT_LEN;
                self.block(bytes.get_mut(at..at + UNIT_LEN));
            }
        }
    }

    pub fn apart(mut self) -> (Lists, Settle) {
        while self.expects().is_some() {
            self.block(None);
        }
        let (lists, rest) = self.table.take().map(Table::apart).unwrap_or_default();
        let settle = Settle {
            rest,
            ends: self.ends,
            extents: self.limits.extents,
            report: self.report,
            checked: self.checked,
        };
        (lists, settle)
    }

    #[cfg(any(test, fuzzing))]
    pub fn finish(self) -> Folded {
        let (lists, settle) = self.apart();
        let (live, report, patch, checked) = settle.settled();
        (live, report, patch.listed(lists.listed()), checked)
    }

    fn records(&mut self) {
        while let Some(suffix) = self.ancestry.get(self.level) {
            let region = region_end(suffix, &self.layout);
            if suffix.end > region {
                self.report.unread.push(region);
                self.report.overlong += 1;
            }
            let run = replayed(&self.ancestry, self.cut, &self.layout).nth(self.level);
            let run = run.unwrap_or_default();
            (self.next, self.end) = (run.start, run.end);
            if self.next < self.end || self.closes() {
                return;
            }
            self.leave();
        }
    }

    /// Enters the level's [`late`] range behind its replayed one, where it holds a block. The range's first LSN is
    /// the suffix's stop: its first hole where no earlier hole stands, a tail that no block behind it turns into
    /// damage. The assembler keeps a record that the last block below the stop left open.
    fn closes(&mut self) -> bool {
        let late = late(&self.ancestry, self.cut, &self.layout).nth(self.level);
        let late = late.unwrap_or_default();
        if self.late || late.start >= late.end {
            return false;
        }
        self.open.first.get_or_insert(FirstHole {
            hole: Hole {
                lsn: late.start,
                cause: BlockHole::Closed,
            },
            damaged: false,
            limited: false,
            kept: self.report.dropped,
            behind: 0,
        });
        (self.next, self.end, self.late) = (late.start, late.end, true);
        true
    }

    fn leave(&mut self) {
        let suffix = self.ancestry[self.level];
        let whole = lsns(&suffix, self.cut, &self.layout);
        let Open {
            assembler,
            first,
            began,
            mut range,
            ..
        } = std::mem::take(&mut self.open);
        self.late = false;
        let lsn = whole.end.saturating_sub(1);
        match first {
            Some(FirstHole {
                hole,
                damaged: true,
                limited,
                ..
            }) => {
                self.report.damage.push(hole);
                self.report.limited.extend(limited.then_some(hole.lsn));
            }
            Some(FirstHole {
                hole, kept, behind, ..
            }) => {
                self.report.tails.push(hole);
                let behind = (behind > 0).then_some((hole.lsn, behind));
                self.report.behind.extend(behind);
                self.report.dropped = kept;
            }
            None if assembler.open.is_some() => {
                let cause = BlockHole::Content;
                self.report.damage.push(Hole { lsn, cause });
                range = began.map(|from| (from, lsn));
            }
            None => {}
        }
        self.checked.extend(range);
        self.ends.push(self.table.as_ref().map_or(0, Table::order));
        self.level += 1;
    }

    fn fits(&self, new: &Inserted<'_>) -> Result<(), LoadCause> {
        let pair = (new.deadline_ns, new.lifetime_ms);
        let allocation = AllocationId::of_record_tag(new.identity.allocation);
        let unissued = allocation.incarnation() == 0;
        if !admits(&new.identity, &new.identity, self.reader)
            || unissued
            || !absent(pair) && malformed(pair)
        {
            return Err(LoadCause::Saved);
        }
        let inside = |bits: u64| extent_range(bits, &self.limits).is_ok();
        let last = new.extents().fold(0, |_, bits| bits);
        let fits = allocation.slot_index() < self.limits.slot_count
            && new.extents().all(inside)
            && end_fits(&self.pricer, last, new.tail)
            && new.place.is_none_or(|place| self.holds(place));
        fits.then_some(()).ok_or(LoadCause::Limit)
    }

    fn holds(&self, unit: u64) -> bool {
        (self.limits.payload_start..self.limits.payload_end).contains(&unit)
    }

    fn shift(&mut self, lsn: u64, moved: &Move) {
        if self.limits.tails
            && let Some(table) = &mut self.table
            && !table.shift(moved)
        {
            self.crowd(lsn);
        }
    }

    fn exclude(&mut self, lsn: u64, gone: &Removed) {
        self.report.excluded += 1;
        let paired = &mut self.report.paired;
        if let Some(table) = &mut self.table
            && !table.exclude(gone, paired)
        {
            self.crowd(lsn);
        }
    }

    fn insert(&mut self, lsn: u64, new: &Inserted<'_>) {
        let Some(table) = &mut self.table else {
            return;
        };
        #[cfg(test)]
        if planted(Plant::DropEarlier) {
            table.drop_key(&new.identity.key);
        }
        match table.insert(new, new.place.filter(|_| self.limits.tails)) {
            Placed::Held => {}
            Placed::Excluded => {
                let pair = (new.deadline_ns, new.lifetime_ms);
                self.report.paired += u64::from(!absent(pair));
            }
            Placed::Past => self.crowd(lsn),
        }
    }

    fn crowd(&mut self, lsn: u64) {
        self.report.crowded = Some(lsn);
        self.table = None;
    }

    fn block(&mut self, unit: Option<&mut [u8]>) {
        let lsn = self.next;
        let suffix = self.ancestry[self.level];
        let block = Block {
            shard: self.shard,
            session: suffix.session,
            lsn,
        };
        let (below, mut crossed, mut named) = (lsn < suffix.certified, false, lsn);
        let spare = std::mem::take(&mut self.parts);
        let decoded = match unit {
            Some(unit) => {
                named = command(lsn, unit);
                match open(self.crc, self.write, block, self.reader, unit, spare) {
                    Err(hole @ BlockHole::Header(HeaderMismatch::Key))
                        if !self.late && (!below || self.open.first.is_none()) =>
                    {
                        #[cfg(test)]
                        PROBES.with(|probes| probes.set(probes.get() + 1));
                        crossed = verifies(self.crc, self.write.other(), block, self.reader, unit);
                        Err(hole)
                    }
                    opened => opened,
                }
            }
            None => Err(BlockHole::Unread),
        };
        self.apply((lsn, named), (below, crossed), decoded);
        self.next += 1;
        if self.next >= self.end && !self.closes() {
            self.leave();
            self.records();
        }
    }

    /// Applies the block at `lsn`. A block of the level's [`late`] range that fails a check or that no read returned
    /// is the unwritten end of its suffix: it enters no count of the report and classes no hole. Of one that passes,
    /// each whole record excludes what it removes, and its insert and its move are left out uncounted.
    fn apply(
        &mut self,
        (lsn, named): (u64, u64),
        (below, crossed): (bool, bool),
        decoded: Result<Decoded<'_>, BlockHole>,
    ) {
        let own = self.ancestry[self.level].session;
        self.report.other.extend((crossed && !below).then_some(lsn));
        let passed = matches!(decoded, Ok(_) | Err(BlockHole::Content));
        let opened = decoded.is_ok();
        let assembler = &self.open.assembler;
        let decoded = decoded.and_then(|decoded| assembler.admit(&decoded).map(|()| decoded));
        let floor = self.ancestry[self.level].start.max(self.cut);
        let from = opened.then(|| self.open.began.unwrap_or(lsn.saturating_sub(1).max(floor)));
        let mut failed = (decoded.as_ref().err()).map(|&hole| (hole, crossed, from));
        let missed = !self.late && matches!(failed, Some((BlockHole::Unread, ..)));
        if missed {
            self.report.miss(lsn);
        }
        #[cfg(test)]
        let missed = missed && !planted(Plant::HideUnread);
        self.report.unread.extend(missed.then_some(lsn));
        let classing = passed && !self.late;
        if let Some(first) = self.open.first.as_mut().filter(|_| classing) {
            first.behind = first.behind.saturating_add(1);
            #[cfg(test)]
            let named = if planted(Plant::OwnStart) { lsn } else { named };
            if (if opened { named } else { lsn }) > first.hole.lsn {
                if !first.damaged && first.hole.cause != BlockHole::Unread {
                    debug_assert!(
                        self.open.range.is_none(),
                        "an undamaged first hole has no checked range"
                    );
                    self.open.range = Some((lsn, lsn));
                }
                first.damaged = true;
                let waiting = self.open.waiting.take();
                for gone in waiting.into_iter().flat_map(|waiting| waiting.removed()) {
                    self.exclude(lsn, &gone);
                }
            }
        }
        if let (Ok(parts), Some(table)) = (&decoded, &self.table) {
            self.asked.clear();
            let named = parts.iter().flat_map(|part| names(part, own));
            self.asked.extend(named.map(|name| table.bucket(name)));
            self.asked.iter().for_each(|&bucket| table.request(bucket));
        }
        for (at, &part) in decoded.iter().flatten().enumerate() {
            let start = self.open.began.filter(|_| at == 0).unwrap_or(lsn);
            let body = self.open.assembler.feed(part);
            if let (MOVE, Ok(Some(body))) = (part.0.kind, &body) {
                match moved(body) {
                    Some(moved) if self.holds(moved.to) => {
                        if self.open.first.is_none() && failed.is_none() {
                            self.shift(lsn, &moved);
                        }
                    }
                    moved => {
                        let limited = moved.is_some();
                        failed.get_or_insert((BlockHole::Content, limited, Some(start)));
                    }
                }
                continue;
            }
            let record = match &body {
                Ok(Some(body)) => halves(part.0.kind, body, own),
                Ok(None) => continue,
                Err(_) => None,
            };
            let Some((removed, inserted)) = record else {
                failed.get_or_insert((BlockHole::Content, false, Some(start)));
                self.open.assembler.reset();
                continue;
            };
            #[cfg(test)]
            let removed = removed.filter(|_| !planted(Plant::NoExclusion));
            if let Some((gone, _)) = removed {
                let waits = !self.late && self.open.first.is_some_and(|first| !first.damaged);
                #[cfg(test)]
                let waits = waits && !planted(Plant::ExcludeBehindHole);
                match waits {
                    true => self.open.waiting.get_or_insert_default().push(gone),
                    false => self.exclude(lsn, &gone),
                }
            }
            #[cfg(test)]
            let inserted = inserted.filter(|_| !planted(Plant::DropInserts));
            let Some(new) = inserted else {
                continue;
            };
            if let Err(cause) = self.fits(&new) {
                let limited = cause == LoadCause::Limit;
                failed.get_or_insert((BlockHole::Content, limited, Some(start)));
                continue;
            }
            let behind = self.open.first.is_some() || failed.is_some();
            #[cfg(test)]
            let behind = self.drops_planted(behind, failed.is_some(), &new);
            if self.late {
                continue;
            }
            match behind {
                true => self.report.dropped += 1,
                false => self.insert(lsn, &new),
            }
        }
        if let Some((cause, limited, from)) = failed {
            if self.open.first.is_none() {
                self.open.range = from.map(|from| (from, lsn));
            }
            #[cfg(test)]
            if planted(Plant::PartialRecord)
                && let Some(gone) = self.open.assembler.open_removal(own)
            {
                self.exclude(lsn, &gone);
            }
            self.open.first.get_or_insert(FirstHole {
                hole: Hole { lsn, cause },
                damaged: below || passed,
                limited,
                kept: self.report.dropped,
                behind: 0,
            });
            if decoded.is_err() {
                self.open.assembler.reset();
            }
        }
        let single = decoded.as_ref().is_ok_and(|parts| parts.len() == 1);
        self.open.began = match self.open.assembler.open {
            Some(_) => self.open.began.filter(|_| single).or(Some(lsn)),
            None => None,
        };
        let parts = decoded.unwrap_or_default().into_iter();
        self.parts = parts.map(|(head, _)| (head, &[][..])).collect();
    }

    #[cfg(test)]
    fn drops_planted(&self, behind: bool, failed: bool, new: &Inserted<'_>) -> bool {
        let slot = AllocationId::of_record_tag(new.identity.allocation).slot_index();
        let last = self.level + 1 == self.ancestry.len();
        match PLANT.with(std::cell::Cell::get) {
            Some(Plant::SkipHoles) => failed,
            Some(Plant::DropIntact) => behind || last && slot.is_multiple_of(2),
            _ => behind,
        }
    }
}

#[cfg(any(test, fuzzing))]
pub fn patch(
    write: BlockWrite,
    (crc, shard, reader): (Crc32c, Shard, u64),
    (layout, limits, places): (&Layout, &LoadLimits, Option<&ReadPlaces>),
    cut: u64,
    ancestry: &[Suffix],
    mut read: impl FnMut(u64, &mut [u8; UNIT_LEN]) -> bool,
) -> Result<(Vec<CaptureEntry>, SuffixReport, Patch, Checked), LoadRefusal> {
    let mut fold = Fold::new(
        (crc, write),
        (shard, reader),
        (layout, limits),
        (cut, ancestry),
    )?;
    let mut unit = Box::new([0; UNIT_LEN]);
    while let Some(lsn) = fold.expects() {
        let arrived = read(lsn, &mut unit);
        fold.take(lsn, 1, if arrived { &mut unit[..] } else { &mut [] });
    }
    let (live, report, patch, checked) = fold.finish();
    if let Some(places) = places {
        places.replayed(&live);
    }
    Ok((
        live.iter().map(|member| member.entry()).collect(),
        report,
        patch,
        checked,
    ))
}

#[cfg(test)]
impl Patch {
    pub(super) fn covers(&self, folded: &Self) {
        assert_eq!(self.keys, folded.keys, "the keys");
        assert_eq!(self.slots, folded.slots, "the slots");
        assert_eq!(self.spans, folded.spans, "the spans");
        let (excluded, listed) = (&self.excluded, &folded.excluded);
        let short = |name: &Name| excluded.short.binary_search(name).is_ok();
        let whole = |whole: &Whole| excluded.whole.binary_search(whole).is_ok();
        assert!(
            listed.short.iter().all(short) && listed.whole.iter().all(whole),
            "an exclusion no record names"
        );
    }
}
