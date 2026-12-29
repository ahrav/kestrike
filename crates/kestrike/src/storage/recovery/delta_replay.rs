//! Replay of a tenure chain's mutation suffixes over the named checkpoint's entries: the blocks of each ancestry
//! suffix from the cut, read and checked one by one, their records regrouped whole, and the frontier applied in the
//! preservation model's order.
//!
//! - CHECK-BEFORE-APPLY: a block applies only after its identity, crc, content and continuation checks, and a record
//!   only when whole; any failed check is a hole.
//! - FRONTIER: In any suffix, each REMOVE, including the REMOVE half of a REPLACE, in a record that decodes whole
//!   excludes its identity before the suffix's first hole and behind a damage hole. An identity names one
//!   incarnation. A tail hole ends its suffix's exclusions.
//! - NO-SKIP: An INSERT applies only before its suffix's first hole. A hole is damage below the certified end, in a
//!   block that passed its identity and crc checks, or where a later block of the suffix passed them and names a
//!   command that starts above the hole (BLOCK-NAMES-COMMAND of `delta`, COMMAND-START of `suffix`). Every other
//!   hole is the tail. Replay names the inserts it drops behind damage and drops the records behind a tail. A block
//!   that passed its identity and crc checks and fails its content check names its own LSN.
//! - CLOSED-TAIL: if a later suffix in the ancestry belongs to a different session, replay stops at the first LSN in
//!   the earlier suffix's range at or above its certified end. The stop is that suffix's first hole when no earlier
//!   hole stands, and it is a tail: the report stays installable. Replay reads the ancestry's last suffix, and a
//!   suffix followed by suffixes of its own session alone, over its whole range.
//! - ONE-OWNER: the checkpoint is level 0 and suffix `k` level `k + 1`. A later entry of a key supersedes earlier
//!   ones; an entry sharing a payload unit or a slot with an entry of a later level, superseded or not, is
//!   superseded, because that level's tenure allocated it only after its recovery excluded the earlier owner. Loss stays local to the
//!   entries a fault names; [`SuffixReport::installable`] states the replay's own condition for installing, and the
//!   warm install also refuses a load that withheld any entry.
//!   An entry that a record excluded neither supersedes another entry nor counts as superseded itself.
//!
//! [`patch`] replays the suffixes alone and returns a [`Patch`] that gives each checkpoint entry its ONE-OWNER fate
//! separately: checkpoint entries that passed the load guard share no key, slot or unit, so a checkpoint entry is
//! superseded exactly when it meets a key, slot or unit of a suffix entry no record excluded, and no checkpoint entry
//! changes a suffix entry's fate.

use crate::failover::records::{Layout, Suffix};
use crate::index::Key;
use crate::net::ownership::Shard;

use super::super::allocation::AllocationId;
use super::super::device::BlockWrite;
use super::super::geometry::DIRECT_UNITS;
use super::super::portable::recovery::{absent, malformed};
use super::super::prefetch::hint_read;
use super::super::record::{Crc32c, HeaderMismatch, admits};
use super::capture::CaptureEntry;
use super::delta::{
    Assembler, Block, BlockHole, INSERT_FIXED, Identity, PART_HEADER, Part, Record, UNIT_LEN,
    blocks, command, identity_of, open, room, span, verifies,
};
use super::load_guard::{
    LoadCause, LoadLimits, LoadRefusal, checked, extent_range, fingerprint, last_fits, sort_high,
};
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
    /// Identities a REMOVE or a REPLACE excluded.
    pub excluded: Vec<Identity>,
    /// Identities a later entry of their key, or of a later level sharing a unit or slot, superseded.
    pub superseded: Vec<Identity>,
    /// Identities withheld because an entry of their level shares a unit or slot.
    pub withheld: Vec<Identity>,
    /// `withheld_suffixes` lists the ancestry position of each suffix that holds a withheld entry, in ascending order.
    pub withheld_suffixes: Vec<usize>,
    /// The inserts behind their suffix's first hole, each in a whole record that passes its own checks.
    pub dropped: Vec<Identity>,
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
}

impl SuffixReport {
    /// The replay entries qualify for installation when `unread`, `damage`, and `other` are all empty.
    /// The warm install also refuses a load that withheld a slot or suffix entry. An unread
    /// unit may yield its records on a later read. Under a damage hole the entries are a partial history of the
    /// hole's suffix: they lack the inserts the hole lost and every insert behind it, and may keep an entry whose
    /// REMOVE the hole held. Tails, exclusions, supersessions and withheld entries are the replay's
    /// outcome and leave the report installable; the warm install still refuses a load with a withheld entry.
    /// A dropped insert belongs to a record that passes its checks after the suffix's first hole, so its report
    /// contains damage.
    pub fn installable(&self) -> bool {
        self.unread.is_empty() && self.damage.is_empty() && self.other.is_empty()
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
#[derive(Clone, Copy)]
struct FirstHole {
    hole: Hole,
    damaged: bool,
    limited: bool,
    kept: (usize, usize),
    behind: u64,
}

/// `Checked` stores one inclusive LSN range for each suffix whose first hole takes its class from other blocks: the
/// blocks of a failed record check, or the later block whose passed checks class the hole as damage.
pub type Checked = Vec<(u64, u64)>;

#[cfg(test)]
thread_local! {
    /// `PROBES` tracks verifications this thread's replays perform under the other block-write encoding.
    pub(crate) static PROBES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Whether a [`shaped`](super::delta::shaped) `entry` fits `limits` for the reader of session `reader`: of a session the reader admits, its
/// incarnation above 0, its expiry pair absent or well-formed, its
/// slot below the count, every extent inside the payload area and a last record that fits. A decoded insert is
/// already shaped; a checkpoint entry is checked for its shape as well.
///
/// # Errors
///
/// `Limits` when `limits` are invalid.
fn ranged(
    limits: &LoadLimits,
    reader: u64,
) -> Result<impl Fn(&CaptureEntry) -> Result<(), LoadCause> + '_, LoadRefusal> {
    let (pricer, _) = checked(*limits)?;
    Ok(move |entry: &CaptureEntry| {
        let (identity, extents) = (identity_of(entry), &entry.extents);
        let pair = (entry.deadline_ns, entry.lifetime_ms);
        let unissued = AllocationId::of_record_tag(entry.allocation).incarnation() == 0;
        if !admits(&identity, &identity, reader) || unissued || !absent(pair) && malformed(pair) {
            return Err(LoadCause::Saved);
        }
        let inside = |&bits: &u64| extent_range(bits, limits).is_ok();
        let last = extents.last().copied().unwrap_or_default();
        let fits = entry.slot() < limits.slot_count
            && extents.iter().all(inside)
            && last_fits(&pricer, last, entry.tail);
        fits.then_some(()).ok_or(LoadCause::Limit)
    })
}

/// The result of a replay over the checkpoint's entries.
#[cfg(test)]
#[must_use]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SuffixLoad {
    /// The live entries, checkpoint order then replay order.
    pub entries: Vec<CaptureEntry>,
    pub report: SuffixReport,
}

#[cfg(test)]
impl SuffixLoad {
    pub fn installable(&self) -> bool {
        self.report.installable()
    }
}

/// The fields of an identity, in a total order.
type Fields = ([u8; 32], u64, u64, u64);

fn fields(id: Identity) -> Fields {
    (id.key, id.allocation, id.session, id.version)
}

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
    pub(super) fn new(items: impl Iterator<Item = T> + Clone, key: fn(&T) -> &Key) -> Self {
        let count = items.clone().count();
        let bits = count.next_power_of_two().trailing_zeros();
        let bucket = |item: &T| bucket(key(item), bits);
        let mut ends = vec![0; 1 << bits];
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

/// Binary search keeps lookup comparisons logarithmic for collision-heavy buckets above this threshold.
const SCAN: usize = 8;

/// The bucket of `key` among `2^bits`: the top bits of the product that also places its filter word.
fn bucket(key: &Key, bits: u32) -> usize {
    (key_word(key).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 1 >> (63 - bits)) as usize
}

/// What a replayed suffix does to the checkpoint's entries, as [`fate`](Self::fate) states: the identities its records
/// excluded and the keys of the suffix entries no record excluded, each by its key's bucket, and those entries' slots
/// and units, each sorted and the units as disjoint spans.
#[derive(Debug, PartialEq, Eq)]
pub struct Patch {
    excluded: Bucketed<Fields>,
    keys: Bucketed<Key>,
    slots: Vec<usize>,
    spans: Vec<(u64, u64)>,
    /// The end of every [`STRIDE`]th span, which a span search reads before the spans themselves.
    ends: Vec<u64>,
    /// A hashed bit filter, at least 32 bits per word, over the keys of the excluded identities and the suffix
    /// entries and the 64-unit blocks their spans touch, each setting three bits of one filter word: an entry that
    /// meets the patch by its key or a unit finds every bit of its key or of a block of its extents set.
    filter: Vec<u64>,
}

/// The count of spans from one sampled span to the next.
const STRIDE: usize = 64;

/// The filter word of `word` among `words` filter words, a power of two, and its three bits there, by multiplicative
/// hashing: the product's top bits select the filter word and its low eighteen bits the three bits.
fn probe(words: usize, word: u64) -> (usize, u64) {
    let hashed = word.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let at = hashed >> 1 >> (63 - words.trailing_zeros());
    let bits = 1 << (hashed & 63) | 1 << (hashed >> 6 & 63) | 1 << (hashed >> 12 & 63);
    (at as usize, bits)
}

/// The filter word of a key.
fn key_word(key: &Key) -> u64 {
    (key.as_chunks::<8>().0.iter()).fold(0, |word, part| word ^ u64::from_le_bytes(*part))
}

/// The filter words of the 64-unit blocks the units `[start, end)` touch.
fn block_words((start, end): (u64, u64)) -> impl Iterator<Item = u64> {
    (start >> 6..=end.saturating_sub(1).max(start) >> 6).map(|block| block ^ 0xA5A5_0000_0000_0000)
}

/// The slot index `identity`'s allocation names.
fn slot_of(identity: &Identity) -> usize {
    AllocationId::of_record_tag(identity.allocation).slot_index()
}

/// Where a slot search of a [`Patch`] ended, and the slot it searched.
#[derive(Debug, Default)]
pub struct Seek {
    at: usize,
    below: Option<usize>,
}

/// A checkpoint entry's fate under a [`Patch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Kept,
    Excluded,
    Superseded,
}

impl Patch {
    /// The patch of `report`'s exclusions and of `entries`, the suffix entries no record excluded.
    pub(super) fn new<'a>(
        report: &SuffixReport,
        entries: impl Iterator<Item = &'a CaptureEntry> + Clone,
    ) -> Self {
        let entries = || entries.clone();
        let excluded = report.excluded.iter().copied().map(fields);
        // The slots and the spans are reserved at their counts, so neither holds growth room.
        let counts = |(count, extents): (usize, usize), entry: &CaptureEntry| {
            (count + 1, extents + entry.extents.len())
        };
        let (count, extents) = entries().fold((0, 0), counts);
        let (mut slots, mut spans) = (Vec::with_capacity(count), Vec::with_capacity(extents));
        slots.extend(entries().map(CaptureEntry::slot));
        spans.extend(entries().flat_map(|entry| entry.extents.iter().map(|&bits| span(bits))));
        let mut patch = Self {
            excluded: Bucketed::new(excluded, |fields| &fields.0),
            keys: Bucketed::new(entries().map(|entry| entry.key), |key| key),
            slots,
            spans,
            ends: Vec::new(),
            filter: Vec::new(),
        };
        patch.slots.sort_unstable();
        patch.spans.sort_unstable();
        patch.spans.dedup_by(|later, earlier| {
            let joins = later.0 <= earlier.1;
            if joins {
                earlier.1 = earlier.1.max(later.1);
            }
            joins
        });
        patch.ends = (patch.spans.iter().step_by(STRIDE).map(|span| span.1)).collect();
        // The filter over the keys of the excluded identities and of the entries, and over the spans. Its words are
        // counted and then placed in a second pass over the patch, so no list of them is held.
        let Self {
            excluded,
            keys,
            spans,
            filter,
            ..
        } = &mut patch;
        let words = || {
            let gone = excluded.items.iter().map(|fields| &fields.0);
            let keyed = gone.chain(&keys.items).map(key_word);
            keyed.chain(spans.iter().flat_map(|&span| block_words(span)))
        };
        *filter = vec![0; (32 * words().count()).next_power_of_two().max(64) / 64];
        for word in words() {
            let (at, bits) = probe(filter.len(), word);
            filter[at] |= bits;
        }
        patch
    }

    /// The filter word of `word` and its three bits there.
    fn probe(&self, word: u64) -> (usize, u64) {
        probe(self.filter.len(), word)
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
            hint_read((&raw const self.filter[self.probe(word).0]).cast());
        }
    }

    fn hits(&self, word: u64) -> bool {
        let (at, bits) = self.probe(word);
        self.filter[at] & bits == bits
    }

    /// Whether the patch changes no entry.
    pub fn is_empty(&self) -> bool {
        self.excluded.items.is_empty() && self.keys.items.is_empty()
    }

    /// Whether a suffix entry names `slot`. `seek` holds where the search of the slot before it ended: a slot at or
    /// above that one, the order a capture pass emits its members in, is found by stepping forward from there, and a
    /// lower slot by a search of every slot.
    fn names(&self, seek: &mut Seek, slot: usize) -> bool {
        if seek.below.is_none_or(|below| slot < below) {
            seek.at = self.slots.partition_point(|&held| held < slot);
        }
        while self.slots.get(seek.at).is_some_and(|&held| held < slot) {
            seek.at += 1;
        }
        seek.below = Some(slot);
        self.slots.get(seek.at) == Some(&slot)
    }

    /// The fate of the checkpoint entry of identity `entry` and extents `extents`: `Excluded` when a record excluded
    /// the identity, else `Superseded` when the entry shares a key, a slot or a payload unit with a suffix entry, else
    /// `Kept`: the fate ONE-OWNER gives a checkpoint entry that shares no key, slot or unit with another checkpoint
    /// entry. A caller passes a run of entries with one `seek`, which makes the slot searches of entries in
    /// ascending slot order one forward walk; the fate is the same under any `seek` that only this patch's searches
    /// have moved.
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
        let key = self.hits(key_word(&entry.key));
        let slot = self.names(seek, slot_of(entry));
        if key && self.excluded.holds(&fields(*entry), &entry.key) {
            Fate::Excluded
        } else if key && self.keys.holds(&entry.key, &entry.key)
            || slot
            || extents.iter().any(meets)
        {
            Fate::Superseded
        } else {
            Fate::Kept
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
    /// `OpenTail` reads the entire predecessor suffix when another session's suffix follows it, including records
    /// above its certified end.
    OpenTail,
    /// With `HideUnread`, a failed read increments `load.missed` and leaves `load.unread` unchanged.
    HideUnread,
}

#[cfg(test)]
thread_local! {
    pub(crate) static PLANT: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn planted(plant: Plant) -> bool {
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

/// Under CLOSED-TAIL, a later suffix from another session makes `ancestry[level].certified` an exclusive upper bound
/// on replay.
pub fn closed(ancestry: &[Suffix], level: usize) -> bool {
    let session = ancestry[level].session;
    let later = &ancestry[level + 1..];
    let closed = later.iter().any(|later| later.session != session);
    #[cfg(test)]
    let closed = closed && !planted(Plant::OpenTail);
    closed
}

/// `replayed` yields, for each suffix of `ancestry`, the LSNs whose blocks a replay from `cut` reads: [`lsns`],
/// bounded above by the certified end of a [`closed`] suffix.
pub fn replayed<'a>(
    ancestry: &'a [Suffix],
    cut: u64,
    layout: &'a Layout,
) -> impl DoubleEndedIterator<Item = std::ops::Range<u64>> + 'a {
    ancestry.iter().enumerate().map(move |(level, suffix)| {
        let range = lsns(suffix, cut, layout);
        match closed(ancestry, level) {
            true => range.start..range.end.min(suffix.certified.max(range.start)),
            false => range,
        }
    })
}

/// Replays `ancestry` over `entries`, the named checkpoint's, from `cut`, as [`records`] reads it; the batch form of
/// [`patch`] and [`Patch::fate`]. Only checkpoint entries that pass both `shaped` and [`ranged`] reach [`records`].
#[cfg(test)]
pub fn replay(
    reader: (Crc32c, Shard, u64),
    bounds: (&Layout, &LoadLimits),
    entries: Vec<CaptureEntry>,
    cut: u64,
    ancestry: &[Suffix],
    read: impl FnMut(u64, &mut [u8; UNIT_LEN]) -> bool,
) -> Result<SuffixLoad, LoadRefusal> {
    let (layout, limits) = bounds;
    let mut entries = entries;
    let ranged = ranged(limits, reader.2)?;
    let unfit = entries.extract_if(.., |entry| {
        !(super::delta::shaped(entry) && ranged(entry).is_ok())
    });
    let unfit: Vec<Identity> = unfit.map(|entry| identity_of(&entry)).collect();
    let (entries, levels, mut report, _, wide) = records(
        BlockWrite::Atomic,
        reader,
        (layout, limits),
        entries,
        cut,
        ancestry,
        read,
    )?;
    report.withheld.splice(0..0, unfit);
    let fate = keys(&entries, &report.excluded);
    let entries = resolve(entries, fate, (&levels, &wide), &mut report);
    Ok(SuffixLoad { entries, report })
}

/// Replays `ancestry` alone from `cut`, as [`records`] reads it: the suffix's live entries in replay order, its report,
/// and the patch that gives each checkpoint entry its fate.
///
/// # Errors
///
/// `Limits` when `limits` are invalid.
pub fn patch(
    write: BlockWrite,
    reader: (Crc32c, Shard, u64),
    (layout, limits): (&Layout, &LoadLimits),
    cut: u64,
    ancestry: &[Suffix],
    read: impl FnMut(u64, &mut [u8; UNIT_LEN]) -> bool,
) -> Result<(Vec<CaptureEntry>, SuffixReport, Patch, Checked), LoadRefusal> {
    let (entries, levels, mut report, checked, wide) = records(
        write,
        reader,
        (layout, limits),
        Vec::new(),
        cut,
        ancestry,
        read,
    )?;
    let fate = keys(&entries, &report.excluded);
    let unexcluded = entries
        .iter()
        .zip(&fate)
        .filter(|(_, fate)| **fate != EXCLUDED);
    let patch = Patch::new(&report, unexcluded.map(|(entry, _)| entry));
    let live = resolve(entries, fate, (&levels, &wide), &mut report);
    Ok((live, report, patch, checked))
}

/// The bytes a replay holds for one record that keeps an entry: its entry, its report identity, its key run's
/// identities and key, its key and slot sort words, its fate, its slot pair, its patch key and slot, its key's filter
/// word and the two ends of its key's bucket. The bound counts the entry once: [`records`] shrinks its entries to
/// their count before [`keys`], [`Patch::new`] and [`resolve`] make their holdings, and while the decode runs, an
/// entry's growth room, one more entry at the most, stands in the place of those holdings, which this sum counts at
/// more than one entry.
///
/// The sum holds no term for the entry's routed copy. A destination's run is reserved at its count and filled once
/// [`patch`] has returned, in the replay's job or in a route job behind it, when [`keys`] and [`resolve`] have freed
/// what they held. A kept entry then holds its entry, its fate, its share of the patch, [`PATCHED`], and its copy
/// in the run, [`ROUTED`] at the most, which together stand under this sum.
const RECORD: usize = size_of::<CaptureEntry>()
    + 4 * size_of::<Identity>()
    + 2 * (size_of::<Key>() + size_of::<usize>())
    + 2 * size_of::<(usize, usize)>()
    + 4 * size_of::<u64>()
    + 1
    + size_of::<u64>()
    + 2 * size_of::<usize>()
    + 64;
/// No less than the bytes of a kept entry's copy in its destination's run without its extents, which stand in the
/// run's own list: the copy holds the entry's identity, expiry and tail with its key's fingerprint.
const ROUTED: usize = size_of::<(CaptureEntry, u64)>();
/// The bytes of a kept entry's share of the patch without its extents: its key, the two ends of its key's bucket,
/// its slot and its key's filter word.
const PATCHED: usize = size_of::<Key>() + 3 * size_of::<usize>() + size_of::<u64>();
/// The bytes a replay holds for one extent of a kept entry: its locator in its entry, its span sort words, its
/// overlap claim with the growth room of the claims' list, its patch span, which [`Patch::new`] reserves at the
/// extents' count, two filter words, which [`Patch::new`] counts and places with no list of them, and a byte for the
/// sampled end of each [`STRIDE`]th span. The locator's copy in its destination's run is made once the span sort
/// words and the overlap claim are freed, as [`RECORD`] states of the routed copy.
const EXTENT: usize = size_of::<u64>()
    + 3 * size_of::<u64>()
    + 2 * size_of::<(u64, usize)>()
    + size_of::<(u64, u64)>()
    + 2 * size_of::<u64>()
    + 1;
/// The bytes of one extent's locator in an INSERT body.
const LOCATOR: usize = size_of::<u64>();
/// `WIDE_EXTENT` counts bytes per extent for INSERTs with more than [`LoadLimits::extents`] extents: the locator in
/// the entry, the patch span with a byte for its sampled end and its two filter words, and one third of an overlap
/// claim's size, rounded up to a whole byte. [`wide_pairs`] holds claims in batches: for two or more wide entries,
/// [`resolve`] requests `(wide_extents / 3).max(1)` claim slots.
const WIDE_EXTENT: usize = size_of::<u64>()
    + size_of::<(u64, u64)>()
    + 1
    + 2 * size_of::<u64>()
    + size_of::<(u64, usize)>().div_ceil(3);
/// The bytes of one block's decoded parts: a part takes at least its header of the block's payload, and the bound
/// budgets twice the parts' storage.
const PARTS: usize = 2 * room().div_ceil(PART_HEADER) * size_of::<Part>();

// `EXTENT / LOCATOR >= RECORD / (PART_HEADER + INSERT_FIXED)`, so the bytes held for each payload byte of an INSERT,
// `(RECORD + e * EXTENT) / (PART_HEADER + INSERT_FIXED + e * LOCATOR)`, stay constant or increase with the extent
// count `e`.
const _: () = assert!(EXTENT * (PART_HEADER + INSERT_FIXED) >= RECORD * LOCATOR);
const _: () = assert!(
    WIDE_EXTENT * (PART_HEADER + INSERT_FIXED) <= RECORD * LOCATOR,
    "`bytes` charges an INSERT's payload bytes at `RECORD / (PART_HEADER + INSERT_FIXED)` or more, which covers \
     `RECORD` and `WIDE_EXTENT` for each extent of an INSERT of any extent count"
);
// At the route a kept entry and each of its extents hold no more than their bytes of the sum: the entry with its
// fate, its share of the patch and its copy, and for an extent its locator twice, its patch span with the byte of
// its sampled end and its two filter words.
const _: () = assert!(size_of::<CaptureEntry>() + 1 + PATCHED + ROUTED <= RECORD);
const _: () = assert!(2 * LOCATOR + size_of::<(u64, u64)>() + 1 + 2 * size_of::<u64>() <= EXTENT);

/// The replay bound of `blocks` suffix blocks for a reader that keeps an INSERT of at most `extents` extents
/// ([`LoadLimits::extents`]). The bound counts each block's unit, [`PARTS`] once, and every payload byte of every
/// block at the rate of a single-part INSERT with `extents` extents. A REMOVE body packs denser, but a REMOVE holds
/// only its excluded identity in the
/// report, the patch and a key run, its sort words and one filter word, which a record's share over the bytes of a
/// REMOVE's part covers with the two ends of its identity's bucket. `None` when the bound overflows `usize`.
pub fn bytes(blocks: u64, extents: usize) -> Option<usize> {
    let held = extents.checked_mul(EXTENT)?.checked_add(RECORD)?;
    let taken = extents
        .checked_mul(LOCATOR)?
        .checked_add(PART_HEADER + INSERT_FIXED)?;
    let blocks = usize::try_from(blocks).ok()?;
    if blocks == 0 {
        return Some(0);
    }
    let payload = blocks.checked_mul(room())?;
    let records = (payload as u128)
        .checked_mul(held as u128)?
        .div_ceil(taken as u128);
    blocks
        .checked_mul(UNIT_LEN)?
        .checked_add(PARTS)?
        .checked_add(usize::try_from(records).ok()?)
}

/// At a warm start, this build charges the full suffix for [`BOUND_VERSION`] values in the inclusive range
/// `BOUNDS_CHARGED`.
pub const BOUNDS_CHARGED: (u32, u32) = (1, 2);

const _: () = assert!(BOUNDS_CHARGED.0 <= BOUND_VERSION && BOUND_VERSION <= BOUNDS_CHARGED.1);

type Records = (
    Vec<CaptureEntry>,
    Vec<usize>,
    SuffixReport,
    Checked,
    Vec<usize>,
);

/// # Errors
///
/// `Limits` when `limits` are invalid.
fn records(
    write: BlockWrite,
    (crc, shard, reader): (Crc32c, Shard, u64),
    (layout, limits): (&Layout, &LoadLimits),
    mut entries: Vec<CaptureEntry>,
    cut: u64,
    ancestry: &[Suffix],
    mut read: impl FnMut(u64, &mut [u8; UNIT_LEN]) -> bool,
) -> Result<Records, LoadRefusal> {
    let ranged = ranged(limits, reader)?;
    let mut load = SuffixReport::default();
    let mut checked = Checked::new();
    let mut levels = vec![entries.len()];
    let mut wide_at = Vec::new();
    let (mut unit, mut spare) = (Box::new([0; UNIT_LEN]), Vec::new());
    for (level, suffix) in ancestry.iter().enumerate() {
        let (mut assembler, mut first) = (Assembler::default(), None::<FirstHole>);
        let (mut began, mut range) = (None::<u64>, None::<(u64, u64)>);
        let (session, region) = (suffix.session, region_end(suffix, layout));
        load.unread.extend((suffix.end > region).then_some(region));
        load.overlong += u64::from(suffix.end > region);
        // CLOSED-TAIL: a later suffix of another session closes this suffix at its certified end.
        let closed = closed(ancestry, level);
        for lsn in lsns(suffix, cut, layout) {
            if closed && lsn >= suffix.certified {
                let cause = BlockHole::Closed;
                first.get_or_insert(FirstHole {
                    hole: Hole { lsn, cause },
                    damaged: false,
                    limited: false,
                    kept: (load.excluded.len(), load.dropped.len()),
                    behind: 0,
                });
                break;
            }
            let block = Block {
                shard,
                session,
                lsn,
            };
            let below = lsn < suffix.certified;
            let mut crossed = false;
            let arrived = read(lsn, &mut unit);
            let named = command(lsn, &unit[..]);
            let decoded = if arrived {
                match open(crc, write, block, reader, &mut unit[..], spare) {
                    Err(hole @ BlockHole::Header(HeaderMismatch::Key))
                        if !below || first.is_none() =>
                    {
                        #[cfg(test)]
                        PROBES.with(|probes| probes.set(probes.get() + 1));
                        crossed = verifies(crc, write.other(), block, reader, &unit[..]);
                        Err(hole)
                    }
                    opened => opened,
                }
            } else {
                Err(BlockHole::Unread)
            };
            load.other.extend((crossed && !below).then_some(lsn));
            let passed = matches!(decoded, Ok(_) | Err(BlockHole::Content));
            let opened = decoded.is_ok();
            let decoded = decoded.and_then(|decoded| assembler.admit(&decoded).map(|()| decoded));
            let ahead = lsn.saturating_sub(1).max(suffix.start.max(cut));
            let from = opened.then(|| began.unwrap_or(ahead));
            let mut failed = (decoded.as_ref().err()).map(|&hole| (hole, crossed, from));
            let missed = matches!(failed, Some((BlockHole::Unread, ..)));
            if missed {
                load.miss(lsn);
            }
            #[cfg(test)]
            let missed = missed && !planted(Plant::HideUnread);
            load.unread.extend(missed.then_some(lsn));
            if let (Some(first), true) = (first.as_mut(), passed) {
                first.behind = first.behind.saturating_add(1);
            }
            let start = if opened { named } else { lsn };
            let classes = passed && first.is_some_and(|first| start > first.hole.lsn);
            if let (Some(first), true) = (first.as_mut(), classes) {
                if !first.damaged && first.hole.cause != BlockHole::Unread {
                    debug_assert!(
                        range.is_none(),
                        "an undamaged first hole has no checked range"
                    );
                    range = Some((lsn, lsn));
                }
                first.damaged = true;
            }
            for (at, &part) in decoded.iter().flatten().enumerate() {
                let start = began.filter(|_| at == 0).unwrap_or(lsn);
                let record = match assembler.feed(part) {
                    Ok(Some(body)) => Record::decode(part.0.kind, &body),
                    Ok(None) => continue,
                    Err(_) => None,
                };
                let Some(record) = record else {
                    failed.get_or_insert((BlockHole::Content, false, Some(start)));
                    assembler.reset();
                    continue;
                };
                let (removed, inserted) = match record {
                    Record::Insert(entry) => (None, Some(entry)),
                    Record::Remove { identity, .. } => (Some(identity), None),
                    Record::Replace { old, new, .. } => (Some(old), Some(new)),
                };
                // FRONTIER: a record that decoded whole, one `Record::decode` returned, excludes its removed identity
                // ahead of the reader's limits and session check of its insert, whatever that check finds.
                #[cfg(test)]
                let removed = removed.filter(|_| !planted(Plant::NoExclusion));
                load.excluded.extend(removed);
                #[cfg(test)]
                let inserted = inserted.filter(|_| !planted(Plant::DropInserts));
                if let Some(cause) = (inserted.as_ref()).and_then(|entry| ranged(entry).err()) {
                    let limited = cause == LoadCause::Limit;
                    failed.get_or_insert((BlockHole::Content, limited, Some(start)));
                    continue;
                }
                let wide = |entry: &CaptureEntry| entry.extents.len() > limits.extents;
                #[cfg(test)]
                let first = first.filter(|_| !planted(Plant::SkipHoles));
                #[cfg(test)]
                let failed = failed.or_else(|| {
                    let even = inserted.as_ref().is_some_and(|entry| entry.slot() % 2 == 0);
                    (planted(Plant::DropIntact) && levels.len() == ancestry.len() && even)
                        .then_some((BlockHole::Content, false, None))
                });
                match inserted {
                    Some(entry) if first.is_none() && failed.is_none() => {
                        wide_at.extend(wide(&entry).then_some(entries.len()));
                        entries.push(entry);
                    }
                    Some(entry) => load.dropped.push(identity_of(&entry)),
                    None => {}
                }
            }
            if let Some((cause, limited, from)) = failed {
                let (hole, damaged) = (Hole { lsn, cause }, below || passed);
                if first.is_none() {
                    range = from.map(|from| (from, lsn));
                }
                #[cfg(test)]
                if planted(Plant::PartialRecord) {
                    load.excluded.extend(assembler.open_removal());
                }
                first.get_or_insert(FirstHole {
                    hole,
                    damaged,
                    limited,
                    kept: (load.excluded.len(), load.dropped.len()),
                    behind: 0,
                });
                // A record failure resets the assembler at the record; a later record of the block stays open.
                if decoded.is_err() {
                    assembler.reset();
                }
            }
            let single = decoded.as_ref().is_ok_and(|parts| parts.len() == 1);
            began = match assembler.open {
                Some(_) => began.filter(|_| single).or(Some(lsn)),
                None => None,
            };
            // Collecting in place keeps a decoded block's vector for the next; `decode` clears it, a hole frees it.
            let parts = decoded.unwrap_or_default().into_iter();
            spare = parts.map(|(head, _)| (head, &[][..])).collect();
        }
        let (lsn, cause) = (suffix.end.min(region).saturating_sub(1), BlockHole::Content);
        match first {
            Some(FirstHole {
                hole,
                damaged: true,
                limited,
                ..
            }) => {
                load.damage.push(hole);
                load.limited.extend(limited.then_some(hole.lsn));
            }
            Some(FirstHole {
                hole, kept, behind, ..
            }) => {
                load.tails.push(hole);
                load.behind
                    .extend((behind > 0).then_some((hole.lsn, behind)));
                load.excluded.truncate(kept.0);
                load.dropped.truncate(kept.1);
            }
            None if assembler.open.is_some() => {
                load.damage.push(Hole { lsn, cause });
                range = began.map(|from| (from, lsn));
            }
            None => {}
        }
        checked.extend(range);
        levels.push(entries.len());
    }
    // The decode pushed each entry with growth room. No later holding of a record exists yet, so the room goes here and
    // each later step holds one entry for each kept record.
    entries.shrink_to_fit();
    Ok((entries, levels, load, checked, wide_at))
}

/// The fate [`keys`] gives an entry a record excluded.
const EXCLUDED: u8 = 3;

/// The key fates of `entries`, in replay order, under the identities `excluded` names: [`EXCLUDED`] for an entry
/// `excluded` names, 2 for an entry a later entry of its key that is not excluded supersedes, and 0 otherwise.
fn keys(entries: &[CaptureEntry], excluded: &[Identity]) -> Vec<u8> {
    // Entries, then exclusions, as `fingerprint << bits | index`: a run of one fingerprint holds every identity of a key.
    let gone = excluded.iter().map(|gone| &gone.key);
    let ids = entries.iter().map(|entry| &entry.key).chain(gone).zip(0..);
    let bits = usize::BITS - (entries.len() + excluded.len()).leading_zeros();
    let at = |key: &u64| (key & ((1 << bits) - 1)) as usize;
    let mut keys: Vec<u64> = ids.map(|(key, at)| fingerprint(key) << bits | at).collect();
    let mut aux = vec![0; keys.len()];
    let keys = sort_high(&mut keys, &mut aux, 0, u64::BITS);
    let (mut fate, mut named, mut kept) = (vec![0u8; entries.len()], Vec::new(), Vec::new());
    // A read hint for the entry or exclusion of each key 32 ahead lets the core overlap the cache misses of the runs.
    let mut ahead = keys.iter().skip(32).map(|key| match entries.get(at(key)) {
        Some(entry) => (&raw const *entry).cast::<u8>(),
        None => (&raw const excluded[at(key) - entries.len()]).cast(),
    });
    let runs = keys.chunk_by(|a, b| a >> bits == b >> bits);
    let runs = runs.inspect(|run| ahead.by_ref().take(run.len()).for_each(hint_read));
    let quad = |id: &Identity| (id.allocation, id.session, id.version, id.key);
    let named_by = |x: &u64| quad(&excluded[at(x) - entries.len()]);
    for run in runs.filter(|run| run.len() > 1) {
        let (members, gone) = run.split_at(run.partition_point(|key| at(key) < fate.len()));
        // The run's exclusions, sorted for a search, and the keys of its entries with a later entry none names.
        named.splice(.., gone.iter().map(named_by));
        named.sort_unstable();
        kept.clear();
        for member in members.iter().map(at).rev() {
            let identity = quad(&identity_of(&entries[member]));
            let later = 2 * u8::from(kept.contains(&identity.3));
            fate[member] = named.binary_search(&identity).map_or(later, |_| EXCLUDED);
            kept.extend((fate[member] == 0).then_some(identity.3));
        }
    }
    fate
}

/// Calls `visit` with each pair of the entries at `wide` whose spans overlap, the earlier entry first; a pair may be
/// visited more than once. `held` holds up to `held.capacity()` claims per batch, sorted by start. For each span of
/// each entry at `wide`, `wide_pairs` searches the batch for other entries' claims whose starts fall in
/// `[start, end)`. Of two overlapping spans one starts inside the other, so the batches together yield every
/// overlapping pair.
fn wide_pairs(
    entries: &[CaptureEntry],
    wide: &[usize],
    held: &mut Vec<(u64, usize)>,
    mut visit: impl FnMut((usize, usize)),
) {
    let spans = |&at: &usize| {
        entries[at]
            .extents
            .iter()
            .map(move |&bits| (span(bits), at))
    };
    let room = held.capacity();
    let mut rest = wide.iter().flat_map(spans);
    loop {
        held.clear();
        let batch = rest.by_ref().take(room);
        held.extend(batch.map(|((start, end), at)| (start << 7 | (end - start), at)));
        if held.is_empty() {
            return;
        }
        held.sort_unstable();
        for ((start, end), at) in wide.iter().flat_map(spans) {
            let from = held.partition_point(|claim| claim.0 >> 7 < start);
            let inside = held[from..].iter().take_while(|claim| claim.0 >> 7 < end);
            let others = inside.filter(|claim| claim.1 != at);
            others.for_each(|claim| visit((at.min(claim.1), at.max(claim.1))));
        }
    }
}

/// Keeps at most one owner per key, payload unit and slot among the `entries` [`keys`] did not exclude, by ONE-OWNER,
/// and returns the live ones. `entries` are shaped and in replay order with `levels[k]` entries through level `k`, and
/// `fate` is their key fate. An entry conflicts with the latest entry of its slot and with every entry whose span
/// overlaps one of its own.
fn resolve(
    mut entries: Vec<CaptureEntry>,
    mut fate: Vec<u8>,
    (levels, wide): (&[usize], &[usize]),
    load: &mut SuffixReport,
) -> Vec<CaptureEntry> {
    // Fates: `EXCLUDED`, 2 for a superseded entry, 1 for a withheld one and 0 for a live one.
    let rest = || (0..entries.len()).rev().filter(|&at| fate[at] != EXCLUDED);
    let narrow = || rest().filter(|at| wide.binary_search(at).is_err());
    let claims = |at: usize| entries[at].extents.iter().map(|&bits| span(bits));
    let packed = |at: usize| claims(at).map(move |(start, end)| (start << 7 | (end - start), at));
    let end = |span: u64| (span >> 7) + (span & 127);
    // Conflicting pairs, the earlier entry first: each entry of a shared slot with the slot's latest entry, the last of
    // its run of `(slot, index)` pairs.
    let mut slots: Vec<(usize, usize)> = rest().map(|at| (entries[at].slot(), at)).collect();
    slots.sort_unstable();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for run in slots.chunk_by(|a, b| a.0 == b.0) {
        let latest = run[run.len() - 1].1;
        pairs.extend(run[..run.len() - 1].iter().map(|&(_, at)| (at, latest)));
    }
    // Each claimed span as `start << 7 | length`.
    let mut spans: Vec<u64> = narrow()
        .flat_map(|at| packed(at).map(|claim| claim.0))
        .collect();
    let spread = u64::BITS - spans.iter().fold(0, |top, span| top | span).leading_zeros();
    let mut aux = vec![0; spans.len()];
    let spans = sort_high(&mut spans, &mut aux, 0, spread);
    // Sorted spans with no neighbors overlapping are disjoint; any other spans are sorted again with their entries.
    let clear = spans.windows(2).all(|pair| end(pair[0]) <= pair[1] >> 7);
    let live_wide: Vec<usize> = rest().filter(|at| wide.binary_search(at).is_ok()).collect();
    let sought = !clear || !live_wide.is_empty();
    let mut owned: Vec<(u64, usize)> = narrow().filter(|_| sought).flat_map(packed).collect();
    owned.sort_unstable();
    // Pairs of entries whose claims overlap, earlier first, walked for each rule: n claims of one unit make n(n-1)/2.
    let after = |at: usize| owned[at + 1..].iter().zip(std::iter::repeat(owned[at]));
    let lapping = |at: usize| after(at).take_while(|(b, a)| b.0 >> 7 < end(a.0));
    let ordered = |(b, a): (&(u64, usize), (u64, usize))| (a.1.min(b.1), a.1.max(b.1));
    let laps = || (0..owned.len()).flat_map(lapping).map(ordered);
    let reach = u64::from(DIRECT_UNITS);
    let from =
        |start: u64| owned.partition_point(|claim| claim.0 >> 7 < start.saturating_sub(reach));
    let met = |(start, stop): (u64, u64)| {
        let near = owned[from(start)..]
            .iter()
            .take_while(move |claim| claim.0 >> 7 < stop);
        near.filter(move |claim| end(claim.0) > start)
    };
    let beside = |&at: &usize| {
        claims(at)
            .flat_map(met)
            .map(move |claim| (at.min(claim.1), at.max(claim.1)))
    };
    let wide_laps = || live_wide.iter().flat_map(beside);
    let clashes = || pairs.iter().copied().chain(laps()).chain(wide_laps());
    let wide_extents: usize = live_wide.iter().map(|&at| entries[at].extents.len()).sum();
    let batch = match live_wide.len() {
        0 | 1 => 0,
        _ => (wide_extents / 3).max(1),
    };
    let mut held = Vec::with_capacity(batch);
    // A later level supersedes; in one level an earlier entry that is not superseded is withheld, and so is its peer,
    // except that a later entry that is superseded stays superseded.
    let higher = |(a, b): (usize, usize)| levels.iter().any(|&end| a < end && end <= b);
    let superseded = clashes().filter(|&pair| higher(pair));
    superseded.for_each(|(earlier, _)| fate[earlier] = 2);
    wide_pairs(&entries, &live_wide, &mut held, |pair| {
        if higher(pair) {
            fate[pair.0] = 2;
        }
    });
    let mut peer = |(earlier, later): (usize, usize)| {
        if fate[earlier] != 2 {
            (fate[earlier], fate[later]) = (1, fate[later].max(1));
        }
    };
    let peers = clashes().filter(|&pair| !higher(pair));
    peers.for_each(&mut peer);
    wide_pairs(&entries, &live_wide, &mut held, |pair| {
        if !higher(pair) {
            peer(pair);
        }
    });
    let fated = |mark| entries.iter().zip(&fate).filter(move |e| *e.1 == mark);
    load.withheld.extend(fated(1).map(|e| identity_of(e.0)));
    let suffix = |at: usize| levels.partition_point(|&end| end <= at).checked_sub(1);
    let withheld = (0..fate.len()).filter(|&at| fate[at] == 1);
    load.withheld_suffixes.extend(withheld.filter_map(suffix));
    load.withheld_suffixes.dedup();
    load.superseded.extend(fated(2).map(|e| identity_of(e.0)));
    let (mut fates, mut at) = (fate.iter(), 0);
    entries.retain(|entry| {
        let (kept, narrow) = (fates.next() == Some(&0), wide.binary_search(&at).is_err());
        load.wide += u64::from(kept && !narrow);
        let live = kept && narrow;
        if !live && at >= levels[0] {
            load.paired += u64::from(!absent((entry.deadline_ns, entry.lifetime_ms)));
        }
        at += 1;
        live
    });
    entries
}
