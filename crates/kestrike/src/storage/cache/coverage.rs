//! Acknowledged-invalidation coverage kept in a shard's `B` store pages, and the fencing that carries it from one
//! tenure to the next.
//!
//! A page holds a fence, the session of the last tenure that fenced it, a saturation flag and entries
//! `(key, version interval)` over the client's per-key versions; key `k` lives on page [`page_of`]`(k)`. Every page
//! write is an exact-version compare-and-swap on a value the tenure read or wrote, and keeps the page's fence and
//! blocked set at least as large as the value it replaces. The module upholds:
//!
//! - FENCE-BEFORE-USE: a tenure adopts a page's blocked set only from the acknowledged success of its own write that
//!   set or confirmed its fence on that page. A read showing the tenure's own fence can only come from its own
//!   write whose reply was lost, so the fence step writes the page again before adopting it. [`Fencing::coverage`]
//!   answers only once every page is fenced.
//! - CARRY-FORWARD: a coverage write an earlier tenure submitted either commits before a successor's fence
//!   commits, and the fence's read carries its entry, or fails its version condition. So every INVALIDATE an
//!   earlier tenure acknowledged is in a successor's coverage once the successor fenced every page.
//! - COVER-BEFORE-SUBMIT: everything a coverage write will block, its interval, a hull or a saturation, enters the
//!   tenure's coverage before the write is submitted.
//! - ACK-ON-COMMIT: [`Fencing::cover_page`] returns [`Progress::Done`], the INVALIDATE's acknowledgment point, only on
//!   the acknowledged success of its own compare-and-swap with the page's fence equal to the tenure's session.
//!   [`Fencing::cover_begin`] and [`Fencing::cover_end`] split that step at its store request, and `cover_end`
//!   returns [`Cover::Done`] under the same rule; `cover_page` runs the two halves.
//! - COMMITTED-REPEAT: [`Fencing::acknowledged_blocks`] answers `true` for an entry only when the page's known value
//!   comes from the tenure's acknowledged fence write or coverage write and blocks the entry.
//! - PAGE-CAP: a merge whose page would exceed `C_page` is written saturated, and a size rejection re-reads the page
//!   and writes it saturated. A read page above `C_page` is refused: the fence checks each page as its read returns,
//!   with the length compare ahead of the pass over the page's keys, and reads no later page behind a refusal; a
//!   re-read builds no [`KeyIndex`] of such a page and refuses it when the reply is applied, as a regression where
//!   its fence is below the tenure's session and by the same check otherwise. The in-memory coverage applies the same
//!   hull and page bounds, so the entries it holds for a page encode within `C_page` whatever the store's outcomes.
//! - PAGE-COUNT: a tenure sizes its coverage only from a page count whose next key, the one past the count, holds
//!   no record or the empty page at its first version. A shard record keeps its count from creation, and a key's
//!   page follows from the count, so a count below the shard's leaves the invalidations that stand on the pages
//!   above it outside every coverage sized from it. [`Fencing::fenced`], the one place a tenure's coverage is
//!   sized, reads that one key behind its last page write and hands the coverage out only where the key is absent
//!   or holds the empty page at its first version, by the store client's judgment of a page that a creation finds
//!   (`Client::unwritten`); any other page there withdraws [`Withdraw::Malformed`] at that page. That read is a
//!   step of the fence as a page's read is. One that returns no value is asked again, [`FENCE_WAIT_US`] apart:
//!   under a store with a clock while less than [`FENCE_SPAN_US`] has passed since the end of the pass that
//!   fenced the last page, which is the fence's last gain, and less than [`FENCE_LIMIT_US`] since the fence
//!   began, and under a store with no clock `rounds` times at most. The key is asked once whatever the clock
//!   reads, since a limit that the last pass overran turns no complete fence down, and the bounds end the asks
//!   behind the first; a store with a clock whose pause at the read's start returns no instant is asked that
//!   once. Where a bound ends those reads, the fence
//!   ends [`FenceRefused::Unresolved`] at that page and hands no coverage out, as it does for a page that
//!   stays unread, so a store that answers that key late inside the bounds turns no start down. The one read
//!   refuses every count below the count that an acknowledging tenure fenced under, under one premise: a tenure
//!   acknowledges an INVALIDATE only behind a whole fence. Three facts carry it: a tenure hands its coverage out
//!   only with every page of its count fenced and sends the write that acknowledges an INVALIDATE only behind
//!   that, each fence is a write of its page, and the store has no delete. So on a shard where an invalidation
//!   was acknowledged, every page below the count that the acknowledging tenure fenced under stands above its
//!   first version, the page one past a lower count among them. The limit that stands: a count that was lowered
//!   ahead of the shard's first whole fence and raised again behind an acknowledgment is not turned down. The
//!   acknowledging tenure fenced under the lowered count, so the pages between the two counts stand at their
//!   first version and the fence under the raised count passes them, and a key that the raised count places on
//!   one of them is admitted where the acknowledgment saturated its page under the lowered count. The read does
//!   not refuse every count below a page that a tenure wrote: a fence
//!   that was cut can leave a page written above one it did not reach, and a count that ends at the unreached
//!   page passes over the written one. No tenure served behind a cut fence, so the written page holds no
//!   acknowledged invalidation. The empty page at its first version passes because a shard's creation can leave
//!   one past a rightful count: a creation makes its pages ahead of its record, so one that was cut under a
//!   higher count and run again under a lower one, and one under a higher count whose record's create was
//!   refused, leave pages that no tenure fenced. A count lowered on a shard that no tenure ever fenced passes as
//!   well: no acknowledged invalidation stands there. The read stands behind the last page write, so the pages
//!   below a refused count carry the refused tenure's fence, which a later tenure's fence carries forward as any
//!   predecessor's. One write waits for the key: the fence write that would store in format 2 a page of format 1
//!   that holds an entry or is saturated, which the table of the formats takes under a count of one alone
//!   (PLACEMENT). Stored in format 2 that page blocks other keys under every other count, so the pass asks the
//!   key ahead of that write, by the same answers, and writes only behind an absent key or the empty page at its
//!   first version. An answer of that key is no gain of the fence: those asks stand under the fence's span as it
//!   counts for a pass, from the last pass that fenced a page and from the fence's start where none has, and
//!   under its limit; the key is asked once whatever the clock reads there as well. A count turned down there
//!   leaves the page as it was stored, in
//!   the format under which the table refuses it for every other count, and a key that returned no value inside
//!   the bounds ends the fence [`FenceRefused::Unresolved`] at that key with no page written. That fence asks the
//!   key again behind its write, as every fence does, so a page written at the key between the two asks turns
//!   the fence down with that page already in format 2; no writer of the product writes there under the record's
//!   count. A count above the shard's pages refuses ahead of it, at
//!   the absent page the fence reads. At the largest count a record holds, 65,535, the key one past it is the
//!   last index a page key holds.
//! - A page read showing a fence above the tenure's session withdraws the tenure ([`Withdraw::NewerFence`]). After
//!   withdrawal, [`Fencing::fence`], [`Fencing::fence_all`], [`Fencing::cover_page`] and [`Fencing::cover_begin`]
//!   return the withdrawal error before issuing a request, [`Fencing::cover_end`] returns it for the reply it awaits
//!   and applies nothing, and [`Fencing::coverage`] answers `None`.
//! - REPLY-PAIRING: [`Fencing::cover_end`] applies only the reply to the request the fencing awaits on the reply's
//!   page, the last [`PageRequest`] it issued for that page, identified by the fencing's `id` and its request
//!   count, and refuses any other reply with [`Withdraw::Unpaired`] before changing a known value, the fenced count
//!   or the coverage.
//! - KEY-MARKS: for each fenced page the fencing holds the mark of every key of the page's known value. A coverage
//!   write states an entry new to its page only when the entry's mark is new, so a merge that reads no page entry
//!   merges into a value with no interval of its key; every other merge takes the page's own intervals of its key.
//! - ONE-MERGE: a coverage write commits the bytes of one [`merged`] per entry, in order. [`Fencing::cover_begin`]
//!   decides each entry's merge, on the thread that begins the write, and [`PageRequest::run`] builds the value
//!   from the known value and those decisions, on the thread that issues the write.
//! - KEY-INDEX: the thread that issues a page's write or read builds a [`KeyIndex`] from every chunk of the value the
//!   store returned, from each key to the positions of its chunks, before it records that value's version and chunk
//!   count, and the reply carries the index to the fencing of that page. A write of keys the page holds takes their
//!   chunks from the index only when the index names the version and chunk count of the page's known value, every
//!   position it returns for a key holds that key, the positions ascend and the lookups stay within their budget.
//!   Those checks refuse a wrong position; that the index lists every chunk of a key rests on the build, so an index
//!   serves only the page it was built for. On any other answer, and with no index, the write takes its keys' chunks
//!   from one pass over the page. A re-read value above `C_page` builds no index: the length compare stands ahead
//!   of the build, the reply carries the index as the request held it, and the re-read refuses the page as PAGE-CAP
//!   states.
//! - PLACEMENT: a page's format states the page of the shard a key lies on ([`page_of`]), and a tenure places
//!   every key by format 2. It takes a read page only where the page means under format 2 what it means under the
//!   format it is stored in ([`keeps_meaning`]): the check of every read page asks that table ahead of the page's
//!   form and answers [`Withdraw::Placement`] for any other page. A pass that read a page of format 1 writes no
//!   page until every page of the shard is fenced or was read in that pass, and a fence write is the one write that
//!   stores in format 2 a page the tenure read in format 1 (PAGE-WRITES in the store client). So where a shard
//!   stored in format 1 holds a page the table refuses, the tenure withdraws before it writes any page of the
//!   shard. That holds while no write of format 1 can still commit on the shard, and one that a stopped tenure of
//!   a build of that format left with an unknown outcome is such a write. The rollout gate refuses beside this
//!   build each build that reads format 1 alone, which keeps a running writer of that format away and is no proof
//!   against a write it sent. A format-1 write that commits between a pass's read of a page and its fence write
//!   fails that page's write alone, since a fence write is conditioned on the version the pass read, and the next
//!   read of the page can then refuse a shard whose other pages the pass stored in format 2; no entry of the late
//!   write is lost. Over the shard of both formats that this leaves, a later tenure writes its fence to pages of
//!   each pass that reads no page of format 1, and withdraws at the pass that reads the refused page, with no
//!   write of that pass: a withdrawal for a page's placement does not show that the tenure wrote no page. The
//!   reads of two passes do not add up: a start over a shard that holds a page of format 1 fences that page only in
//!   a pass that reads every page not yet fenced, so a store that answers fewer reads a pass than such a shard has
//!   unfenced pages leaves its start unresolved. A pass that read a page of format 1 beside a page neither fenced
//!   nor read in it is a held pass, and it writes nothing. How a start of held passes ends follows the store.
//!   Under a store with a clock a held pass is charged to no store call and the start waits behind it, until
//!   [`FENCE_SPAN_US`] has passed with no page gained, or [`FENCE_LIMIT_US`] since it began, or the store
//!   refuses the wait: a pause that returns no instant, as a store's does where the wait would reach the deadline
//!   of an ask it saved, ends the start at once. Under a store with no clock each held pass is charged to the
//!   start's store calls, `rounds` passes of the shard, and the start ends when they are spent. A pass that read
//!   no page of format 1 is no held pass, also where it left a page unread: it writes at most its width of the
//!   pages it read and is charged as any pass is. A read that returns another store error than an unavailable
//!   one, and a page whose check withdraws, end the start at that pass, also where it is the first. While a page
//!   of format 1 that a pass read stands unfenced, each pass reads every unfenced page, and the page limit bounds
//!   the pages it writes and not the pages it reads: the pages of format 1 it read ahead of the others, each
//!   group in page order. The width bounds how many of the pages it read a pass writes, never which pass may
//!   write. A pass that read every unfenced page and left none of format 1 ends that, and the passes carry by the
//!   page limit again.

use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::num::NonZeroU16;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::super::store::{
    AT_ONCE, Client, Key, Read, Refusal, Regression, Store, StoreError, Version, WatermarkLog,
};
use crate::failover::records::{CoveragePage, PageFormat, Record, ShardRecord};
use crate::index::FixedPass;
use crate::net::ownership::Shard;
use crate::storage::{CacheVersion, Session};

#[cfg(test)]
mod ack_tests;
#[cfg(test)]
mod crash_tests;
#[cfg(test)]
mod format_tests;
#[cfg(test)]
mod index_tests;
#[cfg(test)]
test_module! { mod saturated_tests; }
#[cfg(test)]
mod placement_tests;
#[cfg(test)]
mod tests;

/// The bytes of one encoded entry: the 32-byte key, then the interval's low and high bounds, each a little-endian
/// `u64`. A page's entry bytes are its entries' encodings in order; the page record's format version covers this
/// layout.
pub const ENTRY_LEN: usize = 48;

/// The encoded bytes of a page holding `entries` entries.
pub fn page_len(entries: usize) -> usize {
    CoveragePage::default().encoded_len() + entries * ENTRY_LEN
}

pub const SPREAD_ENTRIES: u16 = 426;

/// The store round trip, in microseconds, that [`fence_fits`] charges each store call of a fence pass.
pub const FENCE_CALL_US: u64 = 100_000;

/// The time, in microseconds, within which [`fence_fits`] requires one fence pass to end.
pub const FENCE_SPAN_US: u64 = 30_000_000;

pub const FENCE_LIMIT_US: u64 = 600_000_000;

/// [`Fencing::fenced`] passes `FENCE_WAIT_US` microseconds to [`Client::pause`] after a fence pass with a read that
/// returned no value.
pub const FENCE_WAIT_US: u64 = FENCE_CALL_US;

/// [`Fencing::fenced`] passes `FENCE_PACE_US` microseconds to [`Client::pause`] after a fence pass in which every
/// read returned a value.
pub const FENCE_PACE_US: u64 = 1_000;

/// The bounds that end the asks of the key one past the page count behind a read that returned no value
/// (PAGE-COUNT). The key is asked once under each of them.
#[derive(Clone, Copy)]
enum Asks {
    /// A store with no clock: this many asks in all, and one where the count is zero.
    Rounds(usize),
    /// A store with a clock: the key is asked again while less than [`FENCE_SPAN_US`] has passed since `gained`
    /// and less than [`FENCE_LIMIT_US`] since `started`, the instant the fence began at.
    Within { started: u64, gained: u64 },
    /// A store with a clock that returned no instant for the span to count from: no further ask.
    Once,
}

/// The bounds under which a fence step outside [`Fencing::fenced`] asks the key one past the page count ahead of
/// a write that stores in format 2 a page of format 1 that blocks a key (PAGE-COUNT): those of a fence that
/// holds no clock and one round, so the step asks once.
const ONE_ASK: Asks = Asks::Rounds(1);

/// `fence_calls` returns two store calls for each [`AT_ONCE`] pages, a partial group included.
pub const fn fence_calls(pages: NonZeroU16) -> u64 {
    2 * (pages.get() as u64).div_ceil(AT_ONCE as u64)
}

/// `fence_fits` reports whether `fence_calls(pages)` store calls of [`FENCE_CALL_US`] each end within
/// [`FENCE_SPAN_US`].
pub const fn fence_fits(pages: NonZeroU16) -> bool {
    fence_calls(pages) * FENCE_CALL_US <= FENCE_SPAN_US
}

pub fn capacity(record: &ShardRecord) -> u64 {
    let cap = u64::from(record.page_cap.get());
    let page = cap.saturating_sub(page_len(0) as u64) / ENTRY_LEN as u64;
    u64::from(record.pages.get()) * page
}

/// The table for `entries` fits when its group count times `GROUP_BYTES` fits in `usize` and is at most `room`.
const fn table_within(entries: usize, room: usize) -> bool {
    match groups_for(entries).checked_mul(GROUP_BYTES) {
        Some(table) => table <= room,
        None => false,
    }
}

/// Returns the largest entry count that fits in `bytes` after budgeting for the per-page vectors of `u16::MAX`
/// pages, or 0 when no count fits.
pub const fn loaded_within(bytes: usize) -> usize {
    let pages = u16::MAX as usize * (size_of::<usize>() + size_of::<bool>());
    let room = bytes.saturating_sub(pages);
    if !table_within(0, room) {
        return 0;
    }
    let (mut within, mut past) = (0, room / size_of::<Entry>() + 1);
    assert!(!table_within(past, room));
    while past - within > 1 {
        let entries = within + (past - within) / 2;
        if table_within(entries, room) {
            within = entries;
        } else {
            past = entries;
        }
    }
    within
}

/// An inclusive interval of one key's versions, with `low <= high`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Interval {
    low: CacheVersion,
    high: CacheVersion,
}

impl Interval {
    /// The interval `[low, high]`, or `None` when `low > high`.
    pub fn new(low: CacheVersion, high: CacheVersion) -> Option<Self> {
        (low <= high).then_some(Self { low, high })
    }

    pub fn low(self) -> CacheVersion {
        self.low
    }

    pub fn high(self) -> CacheVersion {
        self.high
    }

    pub fn contains(self, version: CacheVersion) -> bool {
        self.low <= version && version <= self.high
    }

    fn hull(self, other: Self) -> Self {
        Self {
            low: self.low.min(other.low),
            high: self.high.max(other.high),
        }
    }

    fn within(self, other: Self) -> bool {
        other.low <= self.low && self.high <= other.high
    }

    /// Whether `self` and `other` overlap or touch: each starts at most one version after the other ends, so their
    /// hull equals their union.
    fn meets(self, other: Self) -> bool {
        other.low.0 <= self.high.0.saturating_add(1) && self.low.0 <= other.high.0.saturating_add(1)
    }
}

/// `joined` returns the union of `interval` with every interval of `others` that the union [meets](Interval::meets),
/// and the count of `others` outside that union. The union holds exactly the versions of `interval` and of the
/// intervals it took in.
fn joined(interval: Interval, others: impl Iterator<Item = Interval> + Clone) -> (Interval, usize) {
    let mut union = interval;
    loop {
        let (before, mut kept) = (union, 0);
        for other in others.clone() {
            if union.meets(other) {
                union = union.hull(other);
            }
            kept += usize::from(!other.within(union));
        }
        if union == before {
            return (union, kept);
        }
    }
}

/// A key and an interval of its versions that an INVALIDATE covers.
pub type Entry = ([u8; 32], Interval);

/// The entry bytes of `entries`, in the layout [`ENTRY_LEN`] states.
pub fn encode_entries(entries: &[Entry]) -> Vec<u8> {
    let mut out = Vec::with_capacity(entries.len() * ENTRY_LEN);
    for (key, interval) in entries {
        out.extend_from_slice(key);
        out.extend(interval.low.0.to_le_bytes());
        out.extend(interval.high.0.to_le_bytes());
    }
    out
}

/// The entries `bytes` encode, or `None` when its length is not a multiple of [`ENTRY_LEN`] or an interval has
/// `low > high`.
pub fn decode_entries(bytes: &[u8]) -> Option<Vec<Entry>> {
    let (chunks, rest) = bytes.as_chunks::<ENTRY_LEN>();
    if !rest.is_empty() {
        return None;
    }
    let bound = |bytes: &[u8]| {
        CacheVersion(u64::from_le_bytes(
            bytes
                .try_into()
                .expect("an entry's bounds are 8 bytes each"),
        ))
    };
    let mut entries = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        let (key, bounds) = chunk.split_at(32);
        let (low, high) = bounds.split_at(8);
        let key = key.try_into().expect("an entry's key is 32 bytes");
        entries.push((key, Interval::new(bound(low), bound(high))?));
    }
    Some(entries)
}

/// The key pair of [`page_of`]: the sixteen bytes `kestrikecoverage`, read as two little-endian words. No other
/// function hashes under it.
const PAGE_PASS: FixedPass = FixedPass::new(0x656b_6972_7473_656b, 0x6567_6172_6576_6f63);

/// The page of `key` among `pages` under format 2 ([`PageFormat::Hashed`]): `h mod pages`, where `h` is the 64 bits
/// of SipHash-1-3 over the key's 32 bytes as the whole message, under the key `k0 = 0x656b69727473656b`,
/// `k1 = 0x6567617265766f63`. The function draws no seed and reads the key's words little-endian, so it is one
/// function for every tenure, host, build and byte order, and a stored page of format 2 names the same keys to
/// every reader. Its pair is its own. The index routes a key to a shard and a bucket under a pair that a process
/// draws or takes from the checkpoint it loads, and a service's key function chooses a key's slot from the key's
/// first byte; neither decides the key's page, so the keys of one slot and the keys of one prefix spread over the
/// pages.
///
/// Format 1 ([`PageFormat::Prefix`]) places `key` on the page its first 8 bytes, read as a little-endian `u64`,
/// name mod `pages`. With one page both formats place every key on page 0.
pub fn page_of(key: &[u8; 32], pages: NonZeroU16) -> u16 {
    (PAGE_PASS.word(key) % u64::from(pages.get())) as u16
}

/// The table of the page formats: whether `page`, of a shard of `pages` pages, means under [`page_of`], by which a
/// tenure places every key, what it means under the format it is stored in.
///
/// - [`PageFormat::Hashed`] places keys by [`page_of`]: every page.
/// - [`PageFormat::Prefix`] places keys by their first 8 bytes: a page of a shard of one page, where both formats
///   place every key on page 0, and a page that is empty and not saturated, which blocks no key under either
///   format. Any other page blocks keys, by an entry or by its saturation, that [`page_of`] can place on another
///   page. The table reads no key of a page, so it takes no such page, whichever page its keys lie on.
fn keeps_meaning(page: &CoveragePage, pages: NonZeroU16) -> bool {
    match page.format {
        PageFormat::Hashed => true,
        PageFormat::Prefix => pages.get() == 1 || !blocks_by_prefix(page),
    }
}

/// Whether `page` is stored in format 1 and blocks a key, by an entry or by its saturation: the page that the
/// table of the formats takes under a count of one alone. A fence write stores it in format 2, where it blocks
/// other keys under every other count, so the fence asks the key one past its count ahead of that write
/// (PAGE-COUNT).
fn blocks_by_prefix(page: &CoveragePage) -> bool {
    page.format == PageFormat::Prefix && (page.saturated || !page.entries.is_empty())
}

/// The keys that [`page_of`] places on page `page` of `pages`, among the first 2^20 keys whose first 8 bytes count
/// up from 0 as a little-endian `u64` over 24 bytes of `0x5a`, in that order: a case that names the page of its
/// keys draws them here.
#[cfg(test)]
pub(crate) fn keys_on(page: u16, pages: NonZeroU16) -> impl Iterator<Item = [u8; 32]> {
    let counted = (0u64..1 << 20).map(|n| {
        let mut key = [0x5a; 32];
        key[..8].copy_from_slice(&n.to_le_bytes());
        key
    });
    counted.filter(move |key| page_of(key, pages) == page)
}

/// The `nth` key of [`keys_on`], from 0.
#[cfg(test)]
pub(crate) fn key_on(page: u16, pages: NonZeroU16, nth: usize) -> [u8; 32] {
    keys_on(page, pages)
        .nth(nth)
        .expect("the counted keys hold more keys of the page")
}

/// The key of one encoded entry.
fn entry_key(chunk: &[u8; ENTRY_LEN]) -> &[u8; 32] {
    chunk.first_chunk::<32>().expect("an entry holds its key")
}

/// The low and high bounds of one encoded entry.
fn bounds(chunk: &[u8; ENTRY_LEN]) -> (CacheVersion, CacheVersion) {
    let bound = |at: usize| {
        CacheVersion(u64::from_le_bytes(
            chunk[at..at + 8]
                .try_into()
                .expect("an entry's bounds are 8 bytes each"),
        ))
    };
    (bound(32), bound(40))
}

/// The entry one encoded entry holds, or `None` when its interval has `low > high`.
fn entry_of(chunk: &[u8; ENTRY_LEN]) -> Option<Entry> {
    let (low, high) = bounds(chunk);
    Some((*entry_key(chunk), Interval::new(low, high)?))
}

/// Whether `bytes` encodes entries, each with `low <= high` and a key on page `page` of `pages`.
fn entries_on(bytes: &[u8], page: u16, pages: NonZeroU16) -> bool {
    let (chunks, rest) = bytes.as_chunks::<ENTRY_LEN>();
    rest.is_empty()
        && chunks
            .iter()
            .all(|chunk| entry_of(chunk).is_some() && page_of(entry_key(chunk), pages) == page)
}

/// Whether the entry bytes `next` block every version of every key that the entry bytes `prior` block.
///
/// `blocks_all` matches retained chunks in order and judges each other interval of `prior` against the union of its
/// key's intervals in `next`. When `prior` ends in a partial entry, `next` must equal `prior`. `next` must retain each
/// inverted interval of `prior`.
pub(crate) fn blocks_all(next: &[u8], prior: &[u8]) -> bool {
    #[cfg(test)]
    if SHRINKS.with(std::cell::Cell::get) {
        return true;
    }
    let (held, torn) = prior.as_chunks::<ENTRY_LEN>();
    if !torn.is_empty() {
        return next == prior;
    }
    let (chunks, _) = next.as_chunks::<ENTRY_LEN>();
    let (mut added, mut replaced) = (chunks, Vec::new());
    for chunk in held {
        match added.split_first() {
            Some((kept, behind)) if kept == chunk => added = behind,
            _ => match entry_of(chunk) {
                Some(entry) => replaced.push(entry),
                None => return false,
            },
        }
    }
    if replaced.is_empty() {
        return true;
    }
    replaced.sort_unstable_by(|a, b| key_order(&a.0, &b.0));
    covered(&replaced, added) || covered(&replaced, chunks)
}

fn key_order(a: &[u8; 32], b: &[u8; 32]) -> std::cmp::Ordering {
    key_head(a).cmp(&key_head(b)).then_with(|| a.cmp(b))
}

/// Whether each interval of `replaced`, sorted by [`key_order`], lies in the union of its key's intervals in `by`.
fn covered(replaced: &[Entry], by: &[[u8; ENTRY_LEN]]) -> bool {
    let named = |chunk: &&[u8; ENTRY_LEN]| {
        let key = entry_key(chunk);
        (replaced.binary_search_by(|(other, _)| key_order(other, key))).is_ok()
    };
    let mut held: Vec<Entry> = by.iter().filter(named).filter_map(entry_of).collect();
    held.sort_unstable_by(|a, b| key_order(&a.0, &b.0).then_with(|| a.1.cmp(&b.1)));
    let mut runs: Vec<Entry> = Vec::with_capacity(held.len());
    for (key, interval) in held {
        match runs.last_mut() {
            Some((of, run)) if *of == key && interval.low.0 <= run.high.0.saturating_add(1) => {
                *run = run.hull(interval);
            }
            _ => runs.push((key, interval)),
        }
    }
    replaced.iter().all(|(key, interval)| {
        let upto = |(of, run): &Entry| key_order(of, key).then(run.low.cmp(&interval.low)).is_le();
        (runs[..runs.partition_point(upto)].last())
            .is_some_and(|(of, run)| of == key && interval.within(*run))
    })
}

/// The bounds a coverage write keeps: past `intervals` intervals of one key on a page, the key's intervals become
/// their hull; past `page_bytes` encoded bytes, the page is written saturated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub intervals: usize,
    pub page_bytes: usize,
}

pub(crate) fn well_formed(
    value: &CoveragePage,
    page: u16,
    pages: NonZeroU16,
    limits: Limits,
) -> bool {
    // The checks below place the page's keys by format 2.
    if !keeps_meaning(value, pages) {
        return false;
    }
    // The length compare stands ahead of the pass over the page's keys, so the check allocates for no page above
    // the bound.
    if value.encoded_len() > limits.page_bytes {
        return false;
    }
    // A page holding more intervals of one key than this tenure's bound would adopt as their hull, covering gaps.
    // A writer with an interval bound of 0 retains one hull interval per key, so fencing uses a minimum bound of 1.
    let mut keys: Vec<_> = (value.entries.as_chunks().0.iter())
        .map(entry_key)
        .collect();
    keys.sort_unstable();
    let bound = limits.intervals.max(1);
    // A saturated page excludes every version of every key on it and holds no entry. A page that reads saturated
    // beside entries is damaged, so its flag is no evidence for the versions it would exclude.
    entries_on(&value.entries, page, pages)
        && !keys.chunk_by(|a, b| a == b).any(|run| run.len() > bound)
        && !(value.saturated && !value.entries.is_empty())
}

/// The value a coverage write of `entry` puts over `page`: `page` itself when it is saturated or already blocks
/// `entry`; otherwise the write uses [`joined`] to merge `entry` with the key's intervals that overlap or touch the
/// growing union, with the key's intervals replaced by their hull past `limits.intervals`, and the whole page
/// saturated when its encoding would exceed `limits.page_bytes`. The result's blocked set contains `page`'s, and
/// its fence is `page`'s. `None` when `page`'s entries do not decode.
pub fn merged(page: &CoveragePage, entry: Entry, limits: Limits) -> Option<CoveragePage> {
    let (chunks, rest) = page.entries.as_chunks::<ENTRY_LEN>();
    let decodes = rest.is_empty()
        && chunks.iter().all(|chunk| {
            let (low, high) = bounds(chunk);
            low <= high
        });
    decodes.then(|| {
        let mut draft = Draft::of(page);
        merge(&mut draft, entry, limits, Held::Unread);
        draft.next().over(page)
    })
}

#[cfg(test)]
thread_local! {
    /// A planted defect: `merge`, which every coverage write runs, keeps the new entry alone, so a coverage write drops
    /// what the page blocked.
    /// When `SHRINKS` is true in tests, `blocks_all` accepts any `next`, including one that drops prior coverage.
    pub(crate) static SHRINKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(crate) static ENTRIES_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static EXCLUDES: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn visit(entries: usize) {
    ENTRIES_READ.with(|visited| visited.set(visited.get() + entries));
}

/// What a merge blocks beyond the page's blocked set and the merged entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    /// The combined blocked set of the page and the entry equals the merged value's blocked set.
    Entry,
    /// The merged value holds this hull in place of the key's intervals.
    Hull(Interval),
    Saturated,
}

struct Draft<'a> {
    fence: u64,
    saturated: bool,
    /// The format of the value `head` came from, which the drafted value keeps.
    format: PageFormat,
    head: &'a [u8],
    /// The indices of the chunks of `head` that merges removed, each once.
    dropped: Vec<u32>,
    tail: Vec<u8>,
}

impl<'a> Draft<'a> {
    /// The draft of `page` itself, whose entries decode.
    fn of(page: &'a CoveragePage) -> Self {
        Self {
            fence: page.fence,
            saturated: page.saturated,
            format: page.format,
            head: &page.entries,
            dropped: Vec::new(),
            tail: Vec::new(),
        }
    }

    fn count(&self) -> usize {
        self.head.len() / ENTRY_LEN - self.dropped.len() + self.tail.len() / ENTRY_LEN
    }

    /// Moves the remaining entries of `head` in front of `tail`'s, so `tail` holds every entry.
    fn flatten(&mut self) {
        if !self.head.is_empty() {
            #[cfg(test)]
            visit(self.head.len() / ENTRY_LEN);
            self.dropped.sort_unstable();
            self.tail = edited(self.head, &self.dropped, &self.tail);
            self.head = &[];
            self.dropped.clear();
        }
    }

    /// The drafted value: whole when `head` holds no entry, otherwise the edits to the value `head` came from.
    fn next(mut self) -> Next {
        if self.head.is_empty() {
            Next::Whole(CoveragePage {
                fence: self.fence,
                saturated: self.saturated,
                entries: self.tail,
                format: self.format,
            })
        } else {
            self.dropped.sort_unstable();
            Next::Edited {
                dropped: self.dropped,
                appended: self.tail,
            }
        }
    }
}

/// The entries of `head` without the chunks at `dropped`, which ascend, followed by `tail`.
fn edited(head: &[u8], dropped: &[u32], tail: &[u8]) -> Vec<u8> {
    let mut entries = Vec::with_capacity(head.len() - dropped.len() * ENTRY_LEN + tail.len());
    let mut from = 0;
    for &index in dropped {
        let at = index as usize * ENTRY_LEN;
        entries.extend_from_slice(&head[from..at]);
        from = at + ENTRY_LEN;
    }
    entries.extend_from_slice(&head[from..]);
    entries.extend_from_slice(tail);
    entries
}

/// The value of a coverage write, as [`Draft::next`] leaves it. [`Next::over`] builds an edited value on the
/// thread that issues the write, so the thread that drafted it copies no entry of the page.
#[derive(Debug)]
enum Next {
    Whole(CoveragePage),
    /// The basis without its entries at `dropped`, which ascend, followed by the entries of `appended`. The value
    /// keeps the basis's fence, saturation flag and format.
    Edited {
        dropped: Vec<u32>,
        appended: Vec<u8>,
    },
}

impl Next {
    /// The value over `basis`, the value the draft started from.
    fn over(self, basis: &CoveragePage) -> CoveragePage {
        match self {
            Self::Whole(page) => page,
            Self::Edited { dropped, appended } => CoveragePage {
                entries: edited(&basis.entries, &dropped, &appended),
                ..*basis
            },
        }
    }
}

/// What a draft holds of one entry's key, as the caller of [`merge`] states it.
#[derive(Clone, Copy)]
enum Held<'h> {
    /// No interval of the key.
    None,
    /// These intervals of the key, each the chunk of `head` at its index, and none in `tail`. The statement is
    /// about the value the draft started from and holds while no earlier merge had the key.
    Head(&'h [(u32, Interval)]),
    /// These intervals of the key in `head`, and in `tail` the intervals that earlier merges of the key appended.
    Again(&'h [(u32, Interval)]),
    /// Nothing stated: the merge reads the draft's entries.
    Unread,
}

fn merge(draft: &mut Draft<'_>, entry: Entry, limits: Limits, held: Held<'_>) -> Change {
    #[cfg(test)]
    if SHRINKS.with(std::cell::Cell::get) {
        (draft.head, draft.dropped, draft.tail) = (&[], Vec::new(), Vec::new());
    }
    let (key, interval) = entry;
    // Once `head` is empty its chunks are gone or in `tail`, so a statement about them no longer locates them.
    let held = match held {
        Held::Head(_) | Held::Again(_) if draft.head.is_empty() => Held::Unread,
        held => held,
    };
    if matches!(held, Held::Unread) {
        draft.flatten();
    }
    let head = key_head(&key);
    let keyed =
        |chunk: &[u8; ENTRY_LEN]| key_head(entry_key(chunk)) == head && entry_key(chunk) == &key;
    let (mut blocked, mut count, mut hull) = (false, 0, interval);
    let (mut union, mut kept) = (interval, 0);
    let mut meet = |other: Interval| {
        count += 1;
        blocked |= interval.within(other);
        hull = hull.hull(other);
        if union.meets(other) {
            union = union.hull(other);
        }
        kept += usize::from(!other.within(union));
    };
    let (stated, reads) = match held {
        Held::None => (&[][..], false),
        Held::Head(chunks) => (chunks, false),
        Held::Again(chunks) => (chunks, true),
        Held::Unread => (&[][..], true),
    };
    stated.iter().for_each(|&(_, other)| meet(other));
    let mut appended = Vec::new();
    if reads {
        let (chunks, _) = draft.tail.as_chunks::<ENTRY_LEN>();
        #[cfg(test)]
        visit(chunks.len());
        for chunk in chunks.iter().filter(|chunk| keyed(chunk)) {
            let (low, high) = bounds(chunk);
            appended.push(Interval { low, high });
            meet(Interval { low, high });
        }
    }
    if draft.saturated || blocked {
        return Change::Entry;
    }
    // The pass in which the union grew judged earlier intervals against a smaller union, so `joined` judges them
    // all against the grown one.
    if union != interval {
        let others = (stated.iter().map(|&(_, other)| other)).chain(appended.iter().copied());
        (union, kept) = joined(union, others);
    }
    let hulled = kept + 1 > limits.intervals;
    let removed = if hulled { count } else { count - kept };
    let entries = draft.count() - removed + 1;
    if page_len(entries) > limits.page_bytes {
        (draft.saturated, draft.head) = (true, &[]);
        (draft.dropped, draft.tail) = (Vec::new(), Vec::new());
        return Change::Saturated;
    }
    let removes = |other: Interval| hulled || other.within(union);
    if removed != 0 {
        let gone = stated.iter().filter(|(_, other)| removes(*other));
        draft.dropped.extend(gone.map(|&(index, _)| index));
    }
    if removed != 0 && reads {
        let (chunks, _) = draft.tail.as_chunks::<ENTRY_LEN>();
        #[cfg(test)]
        visit(chunks.len());
        let mut remaining = Vec::with_capacity(draft.tail.len() + ENTRY_LEN);
        for chunk in chunks {
            let (low, high) = bounds(chunk);
            if !(keyed(chunk) && removes(Interval { low, high })) {
                remaining.extend_from_slice(chunk);
            }
        }
        draft.tail = remaining;
    }
    let (added, change) = if hulled {
        (hull, Change::Hull(hull))
    } else {
        (union, Change::Entry)
    };
    draft.tail.extend_from_slice(&key);
    draft.tail.extend(added.low.0.to_le_bytes());
    draft.tail.extend(added.high.0.to_le_bytes());
    change
}

/// A word that equal keys share, so [`merge`] compares it before whole keys.
fn key_head(key: &[u8; 32]) -> u64 {
    u64::from_ne_bytes(*key.first_chunk::<8>().expect("a key holds 8 bytes"))
}

/// The bits of the filter [`keyed`] tests each page entry against.
const FILTER_BITS: u32 = 12;

/// The filter bit of a key head: the top [`FILTER_BITS`] bits of its product with an odd word.
fn filter_bit(head: u64) -> usize {
    (head.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (u64::BITS - FILTER_BITS)) as usize
}

/// For each of `entries`, what `page` holds of its key: `None` when an earlier entry has its key, otherwise the
/// chunks of `page` with its key, by position, which an entry that `fresh` states new to the page has none of. With
/// `lookup`, an index and the version of the value whose entries `page` holds, the chunks of each other entry come
/// from [`KeyIndex::found`] when it answers for the batch. Otherwise one pass over the page tests each of its
/// entries against a filter of the other entries' key heads and, on a filter hit, compares the whole key against
/// each batch entry with the same head, so the pass costs one filter test per page entry whatever the batch's size.
fn keyed(
    page: &[u8],
    entries: &[Entry],
    fresh: &[bool],
    lookup: Option<(&KeyIndex, Version)>,
) -> Vec<Option<Vec<(u32, Interval)>>> {
    let mut heads: Vec<(u64, usize)> = (entries.iter().enumerate())
        .map(|(at, (key, _))| (key_head(key), at))
        .collect();
    heads.sort_unstable();
    let mut held = vec![Some(Vec::new()); entries.len()];
    for (at, &(head, entry)) in heads.iter().enumerate() {
        // `heads` holds equal heads in entry order, so the entries before `at` with this head are the earlier ones.
        let repeats = (heads[..at].iter().rev())
            .take_while(|(other, _)| *other == head)
            .any(|&(_, earlier)| entries[earlier].0 == entries[entry].0);
        if repeats {
            held[entry] = None;
        }
    }
    if !(held.iter().zip(fresh)).any(|(held, &fresh)| held.is_some() && !fresh) {
        return held;
    }
    #[cfg(test)]
    let lookup = lookup.filter(|_| INDEX_PLANT.with(std::cell::Cell::get) != IndexPlant::Unused);
    if let Some((index, version)) = lookup {
        let found = index.found(page, version, entries, fresh, &mut held);
        #[cfg(test)]
        LOOKUPS.with(|lookups| {
            if let Some(lookups) = lookups.borrow_mut().as_mut() {
                lookups.push(found);
            }
        });
        if found.is_ok() {
            return held;
        }
    }
    let mut filter = [0_u64; 1 << (FILTER_BITS - 6)];
    for &(head, entry) in &heads {
        if held[entry].is_some() && !fresh[entry] {
            let bit = filter_bit(head);
            filter[bit >> 6] |= 1 << (bit & 63);
        }
    }
    let (chunks, _) = page.as_chunks::<ENTRY_LEN>();
    #[cfg(test)]
    visit(chunks.len());
    for (position, chunk) in (0..).zip(chunks) {
        let head = key_head(entry_key(chunk));
        let bit = filter_bit(head);
        if filter[bit >> 6] >> (bit & 63) & 1 == 1 {
            let from = heads.partition_point(|&(other, _)| other < head);
            let same = heads[from..].iter().take_while(|(other, _)| *other == head);
            for &(_, entry) in same.filter(|&&(_, entry)| entries[entry].0 == *entry_key(chunk)) {
                if let Some(chunks) = &mut held[entry] {
                    let (low, high) = bounds(chunk);
                    chunks.push((position, Interval { low, high }));
                }
            }
        }
    }
    held
}

/// Applies [`merge`] to the draft of `page` for each of `entries` in order, passes each entry's change to
/// `changed`, and returns the drafted value. `fresh[i]` states that neither `page` nor an entry before `entries[i]`
/// holds an interval of its key; `false` is always a valid statement. `lookup`, when present, is a [`KeyIndex`] and
/// the version of the value `page` is. A batch of fresh entries reads no page entry. Any other batch finds its keys'
/// chunks in [`keyed`], through the index or in one pass over the page, and each of its merges takes what was found,
/// except the merge of an entry whose key an earlier entry has, which reads the draft.
fn merge_each(
    page: &CoveragePage,
    entries: &[Entry],
    fresh: &[bool],
    limits: Limits,
    lookup: Option<(&KeyIndex, Version)>,
    mut changed: impl FnMut(Entry, Change),
) -> Next {
    let mut draft = Draft::of(page);
    if fresh.iter().all(|&fresh| fresh) {
        for &entry in entries {
            changed(entry, merge(&mut draft, entry, limits, Held::None));
        }
        return draft.next();
    }
    let found = keyed(&page.entries, entries, fresh, lookup);
    let mut left = Vec::new();
    for (at, (&entry, &fresh)) in entries.iter().zip(fresh).enumerate() {
        let held = match &found[at] {
            _ if fresh => Held::None,
            None => {
                let first = (entries[..at].iter()).position(|(key, _)| *key == entry.0);
                let chunks = first.and_then(|first| found[first].as_deref());
                let chunks = chunks.expect("the first entry of a key has the key's chunks");
                left.clear();
                left.extend((chunks.iter()).filter(|(index, _)| !draft.dropped.contains(index)));
                Held::Again(&left)
            }
            Some(chunks) if chunks.is_empty() => Held::None,
            Some(chunks) => Held::Head(chunks),
        };
        changed(entry, merge(&mut draft, entry, limits, held));
    }
    draft.next()
}

/// The saturated page with fence `fence` over `basis`, the value it replaces, whose format it keeps: no entries,
/// and every version of every key on it blocked.
fn saturated(fence: u64, basis: &CoveragePage) -> CoveragePage {
    CoveragePage {
        fence,
        saturated: true,
        entries: Vec::new(),
        format: basis.format,
    }
}

/// A tenure's in-memory coverage, `Cov_T`: intervals per key and the saturated pages. `(k, v)` is covered when `v`
/// lies in an interval of `k` or `k`'s page is saturated, and a covered pair stays covered. An interval that a held
/// interval of its key contains, or one on a saturated page, is not held. Past `limits.intervals` intervals a key
/// holds their hull, and a page whose held intervals would encode past `limits.page_bytes` saturates, dropping its
/// keys.
///
/// [`Coverage::adding`] merges the incoming interval with each held interval of the same key that overlaps or
/// touches the growing union. The union covers exactly the versions in the incoming interval and the held
/// intervals it absorbs.
///
/// The held intervals are one entry per `(key, interval)` in an open-addressing table of groups of eight slots.
/// Each group has one control word of eight bytes, one per slot: [`EMPTY`], [`DELETED`], or the control byte of
/// a full slot's [`KeyHash`]. A key's probe sequence visits groups triangularly from its hash's group and ends at the
/// first group holding an [`EMPTY`] byte; an entry lies in a group of its key's probe sequence at or before that
/// group. A group's byte becomes [`EMPTY`] again only while the group holds another [`EMPTY`] byte, so later
/// probes continue past every group that an insertion found full. A saturation leaves its page's entries in their
/// slots and counts them as deleted slots.
///
/// When a nonempty coverage replaces its table, the old table becomes the draining table. Each entry lies in
/// exactly one table: a lookup probes the new table, then the draining one; an insertion fills the new table; a
/// removal clears the slot that holds the entry. [`Coverage::reserve`] moves at most [`MOVE_SHARE`] groups per
/// reserved entry, so adding one entry moves at most `8 * MOVE_SHARE` entries. The new table has at least as many
/// groups as the old. A reservation the new table cannot hold and [`Coverage::reserve_for`] finish the move in
/// one call.
///
/// The hash is NH over the key's eight 32-bit words (Black et al., *UMAC: Fast and Secure Message Authentication*,
/// CRYPTO 1999), whose sums of two distinct keys agree with probability at most `2^-32`, multiplied by an odd
/// word, whose top bits pick the first group as a multiply-shift hash (Dietzfelbinger et al., *A Reliable
/// Randomized Algorithm for the Closest-Pair Problem*, 1997). Every coverage draws its hash keys from
/// [`RandomState`], so two distinct cache keys chosen independently of them share a first group with probability
/// at most `2^-32 + 2 / groups`.
#[derive(Clone)]
pub struct Coverage {
    pages: NonZeroU16,
    limits: Limits,
    seeds: [u64; 5],
    control: Vec<u64>,
    slots: Vec<Slot>,
    /// `old` is the draining table, empty outside a move.
    old: Draining,
    /// `full` counts held entries across the new and draining tables.
    full: usize,
    deleted: usize,
    /// The number of intervals the table holds for each page's keys.
    on_page: Vec<usize>,
    saturated: Vec<bool>,
    saturated_pages: usize,
}

type Slot = [u64; 6];

fn key_words(key: &[u8; 32]) -> [u64; 4] {
    let (words, _) = key.as_chunks::<8>();
    [0, 1, 2, 3].map(|at| u64::from_ne_bytes(words[at]))
}

fn slot_of((key, interval): Entry) -> Slot {
    let [a, b, c, d] = key_words(&key);
    [a, b, c, d, interval.low.0, interval.high.0]
}

fn entry_in(slot: &Slot) -> Entry {
    let mut key = [0; 32];
    for (bytes, word) in key.as_chunks_mut::<8>().0.iter_mut().zip(slot) {
        *bytes = word.to_ne_bytes();
    }
    let interval = Interval {
        low: CacheVersion(slot[4]),
        high: CacheVersion(slot[5]),
    };
    (key, interval)
}

/// The table a move drains. The move takes groups from the last down and truncates `slots` behind each, so
/// `slots.len() / 8` groups remain to drain. `control` keeps a moved entry's byte, so each probe ends where it
/// did before the move; a probe skips a match whose slot is truncated, since that entry lies in the new table.
#[derive(Clone, Default)]
struct Draining {
    control: Vec<u64>,
    slots: Vec<Slot>,
}

impl Draining {
    fn full_slots(&self) -> impl Iterator<Item = usize> + '_ {
        full_in(&self.control).take_while(|&at| at < self.slots.len())
    }
}

#[derive(Clone, Copy)]
enum Found {
    Table(usize),
    Draining(usize),
}

/// A slot's control byte from the table's build until an insertion fills the slot, and after a removal from a group
/// that holds another [`EMPTY`] byte.
const EMPTY: u8 = 0x00;

/// `on_page` counts the page's intervals after the predicted change and before [`Coverage::add_on`] checks the
/// page byte limit.
enum Adding {
    Held,
    Hull {
        hull: Interval,
        on_page: usize,
    },
    Beside {
        union: Interval,
        inside: bool,
        on_page: usize,
    },
}
/// A slot's control byte after its entry was removed from a group that held no [`EMPTY`] byte.
const DELETED: u8 = 0x7F;
const LANES: u64 = 0x0101_0101_0101_0101;
const HIGH: u64 = 0x8080_8080_8080_8080;
/// [`Coverage::reserve`] moves at most `MOVE_SHARE` groups per reserved entry. During a move the table holds one
/// entry past seven eighths of its slots per `MOVE_SHARE` groups of the draining table.
const MOVE_SHARE: usize = 8;
/// [`Coverage::advance`] requests a shrink when the draining table has at least `RELEASE` groups of spare
/// capacity.
const RELEASE: usize = 512;
/// The heap bytes of one table group: one control word and eight slots.
const GROUP_BYTES: usize = size_of::<u64>() + 8 * size_of::<Slot>();
const _: () = assert!(size_of::<Slot>() == size_of::<Entry>());

/// `groups_for` returns the group count, a power of two of at least 2, whose slots hold `entries` entries within
/// seven eighths.
const fn groups_for(entries: usize) -> usize {
    let groups = (entries * 8 / 7 + 1).div_ceil(8).next_power_of_two();
    if groups < 2 { 2 } else { groups }
}

/// The 64-bit keyed hash of a key: its top 32 bits choose the key's first group. The control byte has bit 7 set
/// and uses hash bits 24 through 30 as its low seven bits.
#[derive(Clone, Copy)]
struct KeyHash(u64);

impl KeyHash {
    /// The hash of `key` under `seeds`: NH over the key's eight 32-bit words, multiplied by the odd `seeds[4]`.
    #[inline]
    fn of(seeds: &[u64; 5], key: &[u8; 32]) -> Self {
        let (words, _) = key.as_chunks::<4>();
        let mut sum = 0u64;
        for (pair, seed) in words.as_chunks::<2>().0.iter().zip(seeds) {
            let low = u32::from_le_bytes(pair[0]).wrapping_add(*seed as u32);
            let high = u32::from_le_bytes(pair[1]).wrapping_add((seed >> 32) as u32);
            sum = sum.wrapping_add(u64::from(low) * u64::from(high));
        }
        Self(sum.wrapping_mul(seeds[4]))
    }

    /// The key's 32-bit mark: the top 32 bits of the hash with the low bit set, so no mark is 0.
    fn mark(self) -> u32 {
        (self.0 >> 32) as u32 | 1
    }

    fn byte(self) -> u8 {
        0x80 | ((self.0 >> 24) & 0x7F) as u8
    }

    fn group(self, groups: usize) -> usize {
        (((self.0 >> 32) * groups as u64) >> 32) as usize
    }
}

/// The keys of one page's known value, as 32-bit marks of their hashes in an open-addressing table at most half
/// full, so a coverage write learns which of its keys the page holds without reading the page. [`Marks::of`] sizes
/// the table for the value's entry count, which is at least its key count. [`Marks::insert`] grows the table when
/// one more mark would pass half full, to the smallest size that holds that mark at half full, so a table that
/// only `insert` built is, past 8 slots, at least a quarter full. [`Marks::insert`]
/// returns `false` for every hash inserted before and, for another hash, with probability about `len / 2^31` over
/// the hash keys. A mark is the top 32 bits of its [`KeyHash`] with the low bit set; its top bits choose its first
/// slot, and a probe runs through the following slots to the first free one, which holds 0.
#[derive(Debug, Clone, Default)]
struct Marks {
    /// Empty, or a power of two of at least 8 slots.
    slots: Vec<u32>,
    len: usize,
}

impl Marks {
    /// The marks of the keys `value` holds, hashed by `coverage`.
    fn of(value: &CoveragePage, coverage: &Coverage) -> Self {
        let (chunks, _) = value.entries.as_chunks::<ENTRY_LEN>();
        let mut marks = Self::default();
        if !chunks.is_empty() {
            marks.grow(chunks.len());
        }
        for chunk in chunks {
            marks.insert(coverage.hash(entry_key(chunk)));
        }
        marks
    }

    /// Rebuilds the table as the smallest that holds `len` marks at half full.
    fn grow(&mut self, len: usize) {
        let slots = table_slots(len);
        let held = std::mem::replace(&mut self.slots, vec![0; slots]);
        for mark in held.into_iter().filter(|&mark| mark != 0) {
            let at = self.slot(mark);
            self.slots[at] = mark;
        }
    }

    /// The slot that holds `mark`, or the free slot its probe ends at.
    fn slot(&self, mark: u32) -> usize {
        let mask = self.slots.len() - 1;
        let mut at = home_slot(mark, self.slots.len());
        while self.slots[at] != 0 && self.slots[at] != mark {
            at = (at + 1) & mask;
        }
        at
    }

    /// Adds the mark of `hash` and returns whether the table lacked it.
    fn insert(&mut self, hash: KeyHash) -> bool {
        if 2 * (self.len + 1) > self.slots.len() {
            self.grow(self.len + 1);
        }
        let mark = hash.mark();
        let at = self.slot(mark);
        let fresh = self.slots[at] == 0;
        self.slots[at] = mark;
        self.len += usize::from(fresh);
        fresh
    }
}

/// The slot count of an open-addressing table at most half full for `len` entries: the smallest power of two of at
/// least `2 * len` and at least 8.
fn table_slots(len: usize) -> usize {
    (2 * len).next_power_of_two().max(8)
}

/// The slot a probe for `mark` starts at in a table of `slots` slots, a power of two of at least 8 and at most
/// `2^32`: the mark's top bits.
fn home_slot(mark: u32, slots: usize) -> usize {
    mark as usize >> (u32::BITS - slots.trailing_zeros())
}

/// A build's version and count and its slots.
#[cfg(test)]
type Built = (Option<(Version, usize)>, Vec<u64>);

/// The positions of the chunks of one page value by key, which the thread that issued the page's write or read
/// builds from the value the store returned ([`KeyIndex::build`]), so a coverage write of keys the page holds finds
/// their chunks without a pass over the page. `slots` is empty until the first build; once a build names a value
/// it is an open-addressing table at most half full, a power of two of at least 8 slots: 0 for a free slot,
/// otherwise a chunk's key mark ([`KeyHash::mark`] under `seeds`) in the high 32 bits and its position in the low
/// 32. A key's chunks lie in ascending position order on the probe from [`home_slot`] of its mark through the
/// following slots to the first free one. `of` names the value's version and chunk count, and is `None` before a
/// build and after a build that stopped; a probe of `slots` runs only while `of` names a value.
#[derive(Clone)]
struct KeyIndex {
    seeds: [u64; 5],
    of: Option<(Version, usize)>,
    slots: Vec<u64>,
    /// Under [`IndexPlant::Stale`] and [`IndexPlant::Restamped`], the last build's version, count and slots, which
    /// the next build hands back in place of its own.
    #[cfg(test)]
    previous: Option<Built>,
}

/// Why [`KeyIndex::found`] answered nothing, so the caller takes the batch's chunks from a pass over the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unindexed {
    /// The index names another version or chunk count than the value it is asked about, or no value.
    Stale,
    /// The index lists no chunk for a key.
    Miss,
    /// A position the index lists for a key's mark is past the value's chunks, holds another key, or does not
    /// ascend. A current index answers it when another key of the page shares the key's mark, which happens with
    /// probability about `len / 2^31` over the hash keys; the key check keeps the key from taking the other key's
    /// chunks.
    Mismatch,
    /// The batch's probes visited more slots than its budget, one per chunk of the value and two per looked-up key.
    Crowded,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IndexPlant {
    /// The index as built.
    Used,
    /// [`keyed`] never consults an index: a run without the index.
    Unused,
    /// Planted defect: every position the index returns is one chunk past the one it names.
    OffByOne,
    /// Planted defect: each build after an index's first hands back the index of the value the previous build
    /// indexed, with that value's version and count: an index one write stale.
    Stale,
    /// Planted defect: as [`IndexPlant::Stale`], with the version and count of the new value.
    Restamped,
}

#[cfg(test)]
thread_local! {
    pub(crate) static INDEX_PLANT: std::cell::Cell<IndexPlant> = const { std::cell::Cell::new(IndexPlant::Used) };
    /// While `Some`, the answer of each batch [`keyed`] asked an index about, in order.
    static LOOKUPS: std::cell::RefCell<Option<Vec<Result<(), Unindexed>>>> =
        const { std::cell::RefCell::new(None) };
}

impl fmt::Debug for KeyIndex {
    /// Formats the value the index names and its slot count; the seeds stay private, as [`Coverage`]'s do.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyIndex")
            .field("of", &self.of)
            .field("slots", &self.slots.len())
            .finish_non_exhaustive()
    }
}

impl KeyIndex {
    /// An index that names no value, hashing keys under `seeds`.
    fn new(seeds: [u64; 5]) -> Self {
        Self {
            seeds,
            of: None,
            slots: Vec::new(),
            #[cfg(test)]
            previous: None,
        }
    }

    /// Rebuilds the index as the index of `read`, in the slots it already holds unless they exceed four times the
    /// table the value needs. The build stops, leaving an index that names no value, when its probes visit more
    /// than eight occupied slots per chunk, or for a value of more than `2^31` chunks, past what a 32-bit position
    /// and mark address; the page codec's 32-bit entry length keeps every value below `2^27` chunks.
    fn build(&mut self, read: &Read<CoveragePage>) {
        let (chunks, _) = read.value().entries.as_chunks::<ENTRY_LEN>();
        self.of = None;
        if chunks.len() > 1 << 31 {
            return;
        }
        let len = table_slots(chunks.len());
        if self.slots.capacity() > 4 * len {
            self.slots = Vec::new();
        }
        self.slots.clear();
        self.slots.resize(len, 0);
        let mask = len - 1;
        let mut budget = 8 * chunks.len();
        for (position, chunk) in (0_u32..).zip(chunks) {
            let mark = KeyHash::of(&self.seeds, entry_key(chunk)).mark();
            let mut at = home_slot(mark, len);
            while self.slots[at] != 0 {
                let Some(left) = budget.checked_sub(1) else {
                    return;
                };
                budget = left;
                at = (at + 1) & mask;
            }
            self.slots[at] = u64::from(mark) << 32 | u64::from(position);
        }
        self.of = Some((read.version(), chunks.len()));
        #[cfg(test)]
        self.planted(read);
    }

    /// Applies [`IndexPlant::Stale`] or [`IndexPlant::Restamped`] to the build just made of `read`.
    #[cfg(test)]
    fn planted(&mut self, read: &Read<CoveragePage>) {
        let plant = INDEX_PLANT.with(std::cell::Cell::get);
        if matches!(plant, IndexPlant::Stale | IndexPlant::Restamped) {
            let built = (self.of, self.slots.clone());
            if let Some((of, slots)) = self.previous.replace(built) {
                self.slots = slots;
                self.of = match plant {
                    IndexPlant::Stale => of,
                    _ => Some((read.version(), read.value().entries.len() / ENTRY_LEN)),
                };
            }
        }
    }

    /// Appends to `found` the chunks of `chunks`, the entries of the value the index names, that hold `key`, with
    /// their positions. Each position the index lists for the key's mark is checked against the key of the chunk
    /// there before the chunk is taken. Each visited slot spends one of `budget`.
    ///
    /// # Errors
    ///
    /// [`Unindexed::Miss`], [`Unindexed::Mismatch`] or [`Unindexed::Crowded`], with `found` holding whatever was
    /// appended before the answer.
    fn chunks(
        &self,
        chunks: &[[u8; ENTRY_LEN]],
        key: &[u8; 32],
        found: &mut Vec<(u32, Interval)>,
        budget: &mut usize,
    ) -> Result<(), Unindexed> {
        let mark = KeyHash::of(&self.seeds, key).mark();
        let mask = self.slots.len() - 1;
        let mut at = home_slot(mark, self.slots.len());
        let mut next = 0_u32;
        let mut appended = false;
        while self.slots[at] != 0 {
            *budget = budget.checked_sub(1).ok_or(Unindexed::Crowded)?;
            let slot = self.slots[at];
            if (slot >> 32) as u32 == mark {
                let position = slot as u32;
                #[cfg(test)]
                let position = match INDEX_PLANT.with(std::cell::Cell::get) {
                    IndexPlant::OffByOne => position.wrapping_add(1),
                    _ => position,
                };
                let chunk = (chunks.get(position as usize))
                    .filter(|chunk| position >= next && entry_key(chunk) == key)
                    .ok_or(Unindexed::Mismatch)?;
                let (low, high) = bounds(chunk);
                found.push((position, Interval { low, high }));
                (next, appended) = (position + 1, true);
            }
            at = (at + 1) & mask;
        }
        if !appended {
            return Err(Unindexed::Miss);
        }
        Ok(())
    }

    /// Fills `held[i]`, an empty vector for each entry that `fresh` does not state new and whose `held[i]` is
    /// `Some`, with the chunks of `page`, the entries of the value at `version`, that [`KeyIndex::chunks`] answers
    /// for its key. The index answers only when it names that value's version and chunk count. The batch's probes
    /// share a budget of one slot per chunk of the value and two per looked-up key, so the lookups cost no more
    /// than the pass they replace and that budget again.
    ///
    /// # Errors
    ///
    /// [`Unindexed::Stale`] before any probe, or the first other answer, after which every `held[i]` is emptied
    /// again.
    fn found(
        &self,
        page: &[u8],
        version: Version,
        entries: &[Entry],
        fresh: &[bool],
        held: &mut [Option<Vec<(u32, Interval)>>],
    ) -> Result<(), Unindexed> {
        let (chunks, _) = page.as_chunks::<ENTRY_LEN>();
        if self.of != Some((version, chunks.len())) {
            return Err(Unindexed::Stale);
        }
        let mut budget = chunks.len() + 2 * entries.len();
        for (at, (key, _)) in entries.iter().enumerate() {
            if let (false, Some(found)) = (fresh[at], held[at].as_mut())
                && let Err(why) = self.chunks(chunks, key, found, &mut budget)
            {
                held.iter_mut().flatten().for_each(Vec::clear);
                return Err(why);
            }
        }
        Ok(())
    }
}

/// The slots of `control` whose byte is `byte`, as the high bit of each such byte, with possible extra bits above
/// a match; callers check every candidate.
fn matching(control: u64, byte: u8) -> u64 {
    let x = control ^ (u64::from(byte) * LANES);
    x.wrapping_sub(LANES) & !x & HIGH
}

/// The slots of `control` that are [`EMPTY`].
fn empty(control: u64) -> u64 {
    !control & (!control << 1) & HIGH
}

/// The slots of `control` that are [`EMPTY`] or [`DELETED`].
fn free(control: u64) -> u64 {
    !control & HIGH
}

fn mark(control: &mut [u64], at: usize, byte: u8) {
    let shift = (at % 8) * 8;
    let word = &mut control[at / 8];
    *word = (*word & !(0xFF << shift)) | (u64::from(byte) << shift);
}

/// The full slots of `control`, in ascending order.
fn full_in(control: &[u64]) -> impl Iterator<Item = usize> + '_ {
    (0..).zip(control).flat_map(|(group, &word)| {
        let mut full = word & HIGH;
        std::iter::from_fn(move || {
            let at = group * 8 + (full.trailing_zeros() / 8) as usize;
            (full != 0).then(|| {
                full &= full - 1;
                at
            })
        })
    })
}

/// `probe` requires `hash` to be the hash of `key`. It returns the first index in probe order whose slot contains
/// `key` and whose interval satisfies `matches`, and skips an index at or past `slots.len()`.
fn probe(
    control: &[u64],
    slots: &[Slot],
    key: &[u64; 4],
    hash: KeyHash,
    matches: &mut impl FnMut(Interval) -> bool,
) -> Option<usize> {
    let groups = control.len();
    if groups == 0 {
        return None;
    }
    let mut group = hash.group(groups);
    let mut step = 0;
    loop {
        let word = control[group];
        let mut candidates = matching(word, hash.byte());
        while candidates != 0 {
            let at = group * 8 + (candidates.trailing_zeros() / 8) as usize;
            candidates &= candidates - 1;
            if let Some(slot) = slots.get(at)
                && slot[..4] == key[..]
                && matches(entry_in(slot).1)
            {
                return Some(at);
            }
        }
        if empty(word) != 0 {
            return None;
        }
        step += 1;
        group = (group + step) & (groups - 1);
    }
}

/// Passes `word` to `black_box`, whose best-effort hint keeps the caller's load of `word` in the compiled code.
/// [`Coverage::absorb_valid`] loads the first-group control word of each entry in a batch this way before the
/// batch's insertions probe those groups.
fn touch(word: u64) {
    std::hint::black_box(word);
}

impl fmt::Debug for Coverage {
    /// Formats the coverage's pages, limits, held entries, per-page interval counts and saturated pages. The hash keys
    /// remain private to the coverage, so cache keys stay independent of them, as the collision bound in [`Coverage`]
    /// requires.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Coverage")
            .field("pages", &self.pages)
            .field("limits", &self.limits)
            .field("entries", &self.entries())
            .field("on_page", &self.on_page)
            .field("saturated", &self.saturated)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Coverage {
    fn eq(&self, other: &Self) -> bool {
        self.pages == other.pages
            && self.limits == other.limits
            && self.on_page == other.on_page
            && self.saturated == other.saturated
            && self.entries() == other.entries()
    }
}

impl Eq for Coverage {}

impl Coverage {
    fn new(pages: NonZeroU16, limits: Limits) -> Self {
        #[expect(
            clippy::disallowed_methods,
            reason = "slot placement under these seeds changes table capacity, which warm attach budgets; whether a simulated run reaches that budget edge is unverified"
        )]
        let state = RandomState::new();
        let mut seeds = [0; 5];
        for (seed, n) in seeds.iter_mut().zip(0u8..) {
            *seed = state.hash_one(n);
        }
        seeds[4] |= 1;
        Self {
            pages,
            limits,
            seeds,
            control: Vec::new(),
            slots: Vec::new(),
            old: Draining::default(),
            full: 0,
            deleted: 0,
            on_page: vec![0; usize::from(pages.get())],
            saturated: vec![false; usize::from(pages.get())],
            saturated_pages: 0,
        }
    }

    /// The exact blocked set of `values`, the values of pages `0..B` in order, each a page that means under format 2
    /// what it means under the format it names ([`keeps_meaning`]).
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn of_pages(pages: NonZeroU16, values: &[CoveragePage]) -> Self {
        let unbounded = Limits {
            intervals: usize::MAX,
            page_bytes: usize::MAX,
        };
        let mut coverage = Self::new(pages, unbounded);
        // One reservation for every page's entries, as a tenure's fence makes it, so the table's size follows the
        // count of the entries and not the order in which the pages are absorbed.
        coverage.reserve_for(values);
        for (page, value) in (0..).zip(values) {
            assert!(coverage.absorb(page, value), "page {page} absorbs");
        }
        coverage
    }

    pub(crate) fn emptied(&self) -> Self {
        Self::new(self.pages, self.limits)
    }

    #[cfg(test)]
    pub(crate) fn insert(&mut self, (key, interval): Entry) {
        self.add(key, interval);
    }

    /// The intervals held for `key`, in order.
    #[cfg(test)]
    pub(crate) fn intervals_of(&self, key: &[u8; 32]) -> Vec<Interval> {
        self.entries()
            .into_iter()
            .filter(|(other, _)| other == key)
            .map(|(_, interval)| interval)
            .collect()
    }

    /// The held entries, in order.
    fn entries(&self) -> Vec<Entry> {
        let mut entries: Vec<Entry> = (self.full_slots().map(|at| &self.slots[at]))
            .chain(self.old.full_slots().map(|at| &self.old.slots[at]))
            .map(entry_in)
            .filter(|(key, _)| !self.page_saturated(key))
            .collect();
        entries.sort_unstable();
        entries
    }

    /// `full_slots` yields indices into `self.slots`; `entries` scans `self.old.slots` separately.
    fn full_slots(&self) -> impl Iterator<Item = usize> + '_ {
        full_in(&self.control)
    }

    /// The key's hash: NH over its 32-bit words under `seeds[..4]`, then the product with the odd `seeds[4]`.
    fn hash(&self, key: &[u8; 32]) -> KeyHash {
        KeyHash::of(&self.seeds, key)
    }

    /// Whether `(key, version)` is covered: the membership test that FILL admission and residency query.
    #[inline]
    pub fn covers(&self, key: &[u8; 32], version: CacheVersion) -> bool {
        self.page_saturated(key)
            || self
                .find(key, self.hash(key), |interval| interval.contains(version))
                .is_some()
    }

    /// Whether the coverage excludes `version` of `key` from FILL admission and from warm recovery, the one rule both
    /// apply: a nonzero version while an interval of `key` contains it, and version 0, judged by its key, while any
    /// interval of `key` is held. A saturated page of `key` excludes every version.
    pub(crate) fn excludes(&self, key: &[u8; 32], version: CacheVersion) -> bool {
        #[cfg(test)]
        if let Some(answer) = EXCLUDES.get() {
            return answer;
        }
        if version == CacheVersion(0) {
            self.page_saturated(key) || self.find(key, self.hash(key), |_| true).is_some()
        } else {
            self.covers(key, version)
        }
    }

    fn page_saturated(&self, key: &[u8; 32]) -> bool {
        self.saturated_pages != 0 && self.saturated[usize::from(page_of(key, self.pages))]
    }

    #[cfg(test)]
    pub(crate) fn heap_bytes(&self) -> usize {
        size_of::<u64>() * (self.control.capacity() + self.old.control.capacity())
            + size_of::<Slot>() * (self.slots.capacity() + self.old.slots.capacity())
            + size_of::<usize>() * self.on_page.capacity()
            + size_of::<bool>() * self.saturated.capacity()
    }

    #[cfg(test)]
    pub(crate) fn successor_bytes(&self, entries: usize, held: bool) -> usize {
        let groups = if entries == 0 { 0 } else { groups_for(entries) };
        let table = groups * (size_of::<u64>() + 8 * size_of::<Entry>());
        let pages = self.on_page.len() * (size_of::<usize>() + size_of::<bool>());
        match held {
            true => self.heap_bytes().max(table + pages),
            false => table + pages,
        }
    }

    /// The slot of an entry of `key`, whose hash is `hash`, with an interval that `matches`.
    fn find(
        &self,
        key: &[u8; 32],
        hash: KeyHash,
        mut matches: impl FnMut(Interval) -> bool,
    ) -> Option<Found> {
        let key = key_words(key);
        if let Some(at) = probe(&self.control, &self.slots, &key, hash, &mut matches) {
            return Some(Found::Table(at));
        }
        probe(&self.old.control, &self.old.slots, &key, hash, &mut matches).map(Found::Draining)
    }

    /// Places `entry`, whose hash is `hash`, in the first free slot of its probe sequence; the table has one.
    fn place(&mut self, entry: Entry, hash: KeyHash) {
        self.put(slot_of(entry), hash);
        self.full += 1;
    }

    /// `put` requires a free slot on `hash`'s probe sequence and leaves `full` unchanged.
    fn put(&mut self, slot: Slot, hash: KeyHash) {
        let groups = self.control.len();
        let mut group = hash.group(groups);
        let mut step = 0;
        while free(self.control[group]) == 0 {
            step += 1;
            group = (group + step) & (groups - 1);
        }
        let byte = (free(self.control[group]).trailing_zeros() / 8) as usize;
        let at = group * 8 + byte;
        if (self.control[group] >> (byte * 8)) as u8 == DELETED {
            self.deleted -= 1;
        }
        mark(&mut self.control, at, hash.byte());
        self.slots[at] = slot;
    }

    fn begin(&mut self, groups: usize) {
        let control = std::mem::replace(&mut self.control, vec![0; groups]);
        let slots = std::mem::replace(&mut self.slots, vec![[0; 6]; groups * 8]);
        self.deleted = 0;
        if self.full != 0 {
            self.old = Draining { control, slots };
        }
    }

    /// `advance` moves entries from up to `groups` undrained groups, starting at the end of the draining table,
    /// and releases their slot storage.
    fn advance(&mut self, groups: usize) {
        let left = self.old.slots.len() / 8;
        let rest = left.saturating_sub(groups);
        for group in (rest..left).rev() {
            let mut full = self.old.control[group] & HIGH;
            while full != 0 {
                let slot = self.old.slots[group * 8 + (full.trailing_zeros() / 8) as usize];
                full &= full - 1;
                let key = entry_in(&slot).0;
                if !self.page_saturated(&key) {
                    self.put(slot, self.hash(&key));
                }
            }
        }
        if rest == 0 {
            self.old = Draining::default();
        } else {
            self.old.slots.truncate(rest * 8);
            if self.old.slots.capacity() - self.old.slots.len() >= 8 * RELEASE {
                self.old.slots.shrink_to_fit();
            }
        }
    }

    /// `limit` admits full and deleted slots totaling seven eighths of the table's capacity plus
    /// `ceil(self.old.control.len() / MOVE_SHARE)`.
    fn limit(&self) -> usize {
        self.control.len() * 7 + self.old.control.len().div_ceil(MOVE_SHARE)
    }

    fn reserve(&mut self, more: usize) {
        if self.full + self.deleted + more > self.limit() {
            self.advance(usize::MAX);
            if self.full + self.deleted + more > self.limit() {
                self.begin(self.control.len().max(groups_for(self.full + more)));
            }
        }
        let left = self.old.slots.len() / 8;
        if left != 0 {
            let spare = self.limit() + 1 - (self.full + self.deleted + more);
            self.advance(left.div_ceil(spare));
        }
    }

    fn remove(&mut self, found: Found) {
        match found {
            Found::Table(at) => {
                let byte = if empty(self.control[at / 8]) != 0 {
                    EMPTY
                } else {
                    self.deleted += 1;
                    DELETED
                };
                mark(&mut self.control, at, byte);
            }
            Found::Draining(at) => mark(&mut self.old.control, at, DELETED),
        }
        self.full -= 1;
    }

    /// Covers every version of `key` in `interval`.
    fn add(&mut self, key: [u8; 32], interval: Interval) {
        let hash = self.hash(&key);
        self.add_on(page_of(&key, self.pages), key, interval, hash);
    }

    /// [`Coverage::add`] of `key`, which lies on page `page` and has hash `hash`.
    fn add_on(&mut self, page: u16, key: [u8; 32], interval: Interval, hash: KeyHash) {
        let at = usize::from(page);
        if self.saturated[at] {
            return;
        }
        let on_page = match self.adding(at, &key, hash, interval) {
            Adding::Held => return,
            Adding::Hull { hull, on_page } => {
                while let Some(slot) = self.find(&key, hash, |_| true) {
                    self.remove(slot);
                }
                self.reserve(1);
                self.place((key, hull), hash);
                on_page
            }
            Adding::Beside {
                union,
                inside,
                on_page,
            } => {
                if inside {
                    while let Some(slot) = self.find(&key, hash, |other| other.within(union)) {
                        self.remove(slot);
                    }
                }
                self.reserve(1);
                self.place((key, union), hash);
                on_page
            }
        };
        self.on_page[at] = on_page;
        if page_len(on_page) > self.limits.page_bytes {
            self.saturate(page);
        }
    }

    fn adding(&self, at: usize, key: &[u8; 32], hash: KeyHash, interval: Interval) -> Adding {
        let (mut held, mut kept, mut hull, mut union) = (0, 0, interval, interval);
        // The held intervals of one key lie a version or more apart, so each one that meets the union meets
        // `interval`, and one pass takes them all in.
        let contained = self.find(key, hash, |other| {
            held += 1;
            hull = hull.hull(other);
            if union.meets(other) {
                union = union.hull(other);
            }
            kept += usize::from(!other.within(union));
            interval.within(other)
        });
        if contained.is_some() {
            Adding::Held
        } else if kept + 1 > self.limits.intervals {
            Adding::Hull {
                hull,
                on_page: self.on_page[at] - held + 1,
            }
        } else {
            Adding::Beside {
                union,
                inside: kept < held,
                on_page: self.on_page[at] - held + kept + 1,
            }
        }
    }

    /// `admits_with` predicts admission for `version` of `key` after [`Coverage::add`] adds `(key, interval)`.
    /// Version 0, a saturated page of `key` and a version inside one of the key's resulting intervals each
    /// return `false`.
    pub(crate) fn admits_with(&self, (key, interval): Entry, version: CacheVersion) -> bool {
        let at = usize::from(page_of(&key, self.pages));
        if version == CacheVersion(0) || self.saturated[at] {
            return false;
        }
        let hash = self.hash(&key);
        let (outside, on_page) = match self.adding(at, &key, hash, interval) {
            Adding::Held => return !self.covers(&key, version),
            Adding::Hull { hull, on_page } => (!hull.contains(version), on_page),
            Adding::Beside { on_page, .. } => {
                let kept = self.find(&key, hash, |other| other.contains(version));
                (!interval.contains(version) && kept.is_none(), on_page)
            }
        };
        outside && page_len(on_page) <= self.limits.page_bytes
    }

    fn saturate(&mut self, page: u16) {
        let at = usize::from(page);
        if self.saturated[at] {
            return;
        }
        self.saturated[at] = true;
        self.saturated_pages += 1;
        let dead = std::mem::take(&mut self.on_page[at]);
        self.full -= dead;
        self.deleted += dead;
    }

    /// Covers the blocked set of `value`, the value of page `page`. Returns `false` and covers nothing when `page` is
    /// at or past `B`, `value` names format 1 and the table of the formats does not take it ([`keeps_meaning`]): the
    /// coverage places every key by format 2, or `value`'s entries do not decode or hold a key of another page.
    #[must_use]
    fn absorb(&mut self, page: u16, value: &CoveragePage) -> bool {
        if usize::from(page) >= self.saturated.len()
            || !keeps_meaning(value, self.pages)
            || !entries_on(&value.entries, page, self.pages)
        {
            return false;
        }
        self.absorb_valid(page, value);
        true
    }

    /// Grows the table once so that the entries of every page in `values` fit, as [`Coverage::absorb_valid`] would
    /// reserve for each page in turn.
    fn reserve_for<'a>(&mut self, values: impl IntoIterator<Item = &'a CoveragePage>) {
        let entries = values
            .into_iter()
            .filter(|value| !value.saturated)
            .map(|value| value.entries.len() / ENTRY_LEN)
            .sum();
        self.advance(usize::MAX);
        self.reserve(entries);
        self.advance(usize::MAX);
    }

    /// `absorb_valid` requires a `value` whose entries [`entries_on`] accepts for page `page`, below `B`.
    fn absorb_valid(&mut self, page: u16, value: &CoveragePage) {
        if value.saturated || self.saturated[usize::from(page)] {
            self.saturate(page);
            return;
        }
        let (chunks, _) = value.entries.as_chunks::<ENTRY_LEN>();
        let mut more = chunks.len();
        if self.full + self.deleted + more > self.limit() {
            more = chunks
                .iter()
                .filter(|chunk| {
                    let (key, interval) =
                        entry_of(chunk).expect("entries_on checked every interval");
                    let held = |other| interval.within(other);
                    self.find(&key, self.hash(&key), held).is_none()
                })
                .count();
        }
        self.reserve(more);
        let mut hashes = [KeyHash(0); 32];
        for batch in chunks.chunks(hashes.len()) {
            for (hash, chunk) in hashes.iter_mut().zip(batch) {
                *hash = self.hash(entry_key(chunk));
                touch(self.control[hash.group(self.control.len())]);
            }
            for (&hash, chunk) in hashes.iter().zip(batch) {
                let (key, interval) = entry_of(chunk).expect("entries_on checked every interval");
                self.add_on(page, key, interval, hash);
            }
        }
    }

    /// `absorb_accepted` requires a `value` whose entries [`entries_on`] accepts for page `page`, below `B`.
    fn absorb_accepted(&mut self, page: u16, value: &CoveragePage) {
        debug_assert!(
            usize::from(page) < self.saturated.len()
                && entries_on(&value.entries, page, self.pages),
            "page {page}'s value was accepted by checked or built from an accepted value"
        );
        self.absorb_valid(page, value);
    }
}

/// The coverage growth monitor. Over the page values a tenure holds as committed: the saturated pages, the largest
/// page's encoded bytes, to compare against `C_page`, and the `(key, interval)` entries the pages hold.
/// `held_saturated_pages` counts the pages the in-memory coverage holds saturated while their known value is not,
/// whose keys the tenure refuses to admit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Growth {
    pub saturated_pages: usize,
    pub largest_page_bytes: usize,
    pub pairs: usize,
    pub held_saturated_pages: usize,
}

/// Why [`Fencing::new`] refuses, checked in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FencingRefusal {
    /// The session's `E` bump was on another shard than the record's.
    Shard,
    /// The session's generation is not the record's.
    Generation,
    /// The record's `C_page` is smaller than the encoded empty page.
    PageCap,
}

/// [`Fencing::fenced`] refuses if construction fails, a step withdraws, a coverage page remains unfenced when its
/// passes end, or the key one past the record's page count stays unread until a bound of the fence ends its
/// reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FenceRefused {
    Fencing(FencingRefusal),
    Fence(Withdraw),
    /// Page `page` remains unfenced when the passes end; or each read of the key one past the record's count,
    /// which `page` then names, returned no value until the fence's span, its limit, a pause for which the store
    /// returned no instant or, under a store with no clock, its rounds ended those reads (PAGE-COUNT). The fence
    /// reads that key in two places, and `page` is the same number in both: behind its last page write, with
    /// every page fenced, and ahead of the write that would store in format 2 a page of format 1 that blocks a
    /// key, with that page unfenced.
    Unresolved {
        page: u16,
    },
}

/// Why a tenure withdraws from its shard's coverage pages. The [`Fencing`] latches every cause [`Fencing::fence`],
/// [`Fencing::fence_all`], [`Fencing::cover_page`] and [`Fencing::cover_end`] return after a request or a read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Withdraw {
    /// Page `page` holds `fence`, the session of a later tenure: the tenure is deposed.
    NewerFence { page: u16, fence: u64 },
    /// Every store-client error a step treats as terminal. The steps answer an unavailable read, an unknown
    /// outcome, a throttled write, a failed condition and the merged coverage write's size rejection themselves. The
    /// steps treat all remaining store-client errors as terminal, including rejections of fence writes and saturated
    /// writes.
    Store(StoreError),
    /// Page `page` holds entry bytes that do not decode, an entry whose key lies on another page, an encoding longer
    /// than `C_page`, more intervals of one key than the tenure's interval bound, or a set saturation flag beside
    /// entries; or the fence step read it under a fence below the tenure's session whose epoch is not zero and that
    /// is no activated session ([`Session::is_activated`]): neither a tenure's fence nor a seal. [`Fencing::fenced`]
    /// also returns it for the key one past the record's page count, which `page` then names, where the store
    /// holds an item there that is not the empty page at its first version (PAGE-COUNT): a page that is not
    /// empty or stands above its first version, or bytes that decode as no page. It reads that key behind its
    /// last page write and, ahead of the write that would store in format 2 a page of format 1 that blocks a key,
    /// with no page written.
    Malformed { page: u16 },
    /// Page `page` is stored in format 1 and would mean something else under format 2, by which the tenure places
    /// every key ([`keeps_meaning`]): the shard has more than one page, and the page holds an entry or is
    /// saturated. PLACEMENT states which pages the tenure can have written by then.
    Placement { page: u16 },
    /// The caller named page `page`, at or past the shard's page count `B`.
    NoPage { page: u16 },
    /// The reply passed to [`Fencing::cover_end`] answers no request the fencing awaits: a reply to another
    /// fencing's request, of the same session or another, to a request already applied, or to one a later
    /// request of the same page replaced. [`Fencing::cover_end`] returns [`Withdraw::Unpaired`] before changing the
    /// known value, fenced count, or coverage, and leaves the latch unchanged.
    Unpaired,
}

/// The result of a fence or coverage step that did not withdraw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// The page is fenced, or the INVALIDATE's coverage write committed and may be acknowledged.
    Done,
    /// Nothing was adopted beyond what the step proved; the caller repeats the step.
    Unresolved,
}

/// `Passed` counts page writes and remaining unfenced input pages for one [`Fencing::fence_pages`] call.
#[derive(Debug, Clone, Copy, Default)]
struct Passed {
    written: usize,
    throttled: usize,
    /// The writes that committed or failed their condition.
    answered: usize,
    /// `unread` counts reads that returned `StoreError::Unavailable`.
    unread: usize,
    unfenced: usize,
    /// `outpaced` counts writes the store refused with `Refusal::Condition`.
    outpaced: usize,
    /// The call read a page of format 1 while a page of the shard was neither fenced nor read in it, so it wrote
    /// nothing (PLACEMENT).
    held_back: bool,
    /// A page of format 1 that the call read is unfenced behind it: the call was held, the width left the page
    /// unwritten, or its write did not commit. A write that failed its condition or whose outcome is unknown
    /// leaves its page unknown to the fencing, so the page counts here.
    prefixed: bool,
    /// The call read every page of the shard that was unfenced as it began.
    every: bool,
    /// The pages the call read and checked and left unwritten, since its write width was spent; `unfenced` counts
    /// them.
    deferred: usize,
    /// PAGE-COUNT: the call read a page of format 1 that blocks a key, and the key one past the page count returned
    /// no value inside the bounds the caller gave, so the call wrote nothing.
    past_unread: bool,
}

impl Passed {
    fn progress(self) -> Progress {
        match self.unfenced {
            0 => Progress::Done,
            _ => Progress::Unresolved,
        }
    }
}

/// The identities [`Fencing::new`] hands out, one per fencing of the process; 0 names no fencing.
static FENCINGS: AtomicU64 = AtomicU64::new(1);

/// The identity of one request of a coverage step: the process-unique identity of the [`Fencing`] that issued it,
/// and the count of requests that fencing issued up to and including it. A test-only clone of a fencing keeps the
/// original's identity.
#[derive(Debug, Clone, Copy)]
struct Step {
    fencing: u64,
    n: u64,
}

impl PartialEq for Step {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(test)]
        if UNBOUND_REPLIES.with(std::cell::Cell::get) {
            return true;
        }
        (self.fencing, self.n) == (other.fencing, other.n)
    }
}

impl Eq for Step {}

type Writes<'r> = Vec<(&'r Read<CoveragePage>, CoveragePage)>;

type Written = Result<Read<CoveragePage>, StoreError>;

/// The store request of one coverage step on one page. [`PageRequest::run`] issues it on the thread that calls it:
/// the store lane, or the caller of a synchronous composition ([`Fencing::cover_page`], `Owner::cover_pending`).
/// Only a [`Fencing`] builds one, and its reply carries the request's [`Step`], so the fencing applies the reply
/// only to the request it awaits.
#[derive(Debug)]
#[must_use = "a coverage step waits for the reply to its request"]
pub struct PageRequest {
    step: Step,
    shard: Shard,
    page: u16,
    op: Op,
    /// The tenure's page bound `C_page`, above which [`PageRequest::run`] builds no index of a re-read value.
    page_bytes: usize,
    /// The page's [`KeyIndex`], which [`PageRequest::run`] rebuilds for the value the store returns, a re-read
    /// value above `page_bytes` excepted, and the reply carries back.
    index: Box<KeyIndex>,
}

#[derive(Debug)]
enum Op {
    /// An exact-version compare-and-swap of `next` on `basis`, the page's known value, which the request shares
    /// with the fencing. `saturating` marks the saturated write that follows a size rejection.
    Write {
        basis: Arc<Read<CoveragePage>>,
        next: Next,
        saturating: bool,
    },
    /// A read of the page; `saturate` marks the re-read after a size rejection, which the saturated write follows.
    Reread { saturate: bool },
}

impl PageRequest {
    /// The page the request reads or writes.
    pub fn page(&self) -> u16 {
        self.page
    }

    /// Issues the request's one store call on `client`, the client of the store the fencing fenced. A write first
    /// builds its value from its basis and the edits the fencing drafted. The [`KeyIndex`] the request carries is
    /// rebuilt for the value the store returned (KEY-INDEX), and kept as it was when the call returned none. It is
    /// kept as well when a re-read returned a value above the page bound: the length compare stands ahead of the
    /// build, and the re-read refuses that page when the reply is applied (PAGE-CAP). A written value takes no
    /// compare: it is the tenure's own, a merge over a known value or the saturated page behind a size rejection,
    /// and PAGE-CAP holds both within the bound.
    pub fn run<S: Store, L: WatermarkLog>(self, client: &mut Client<S, L>) -> PageReply {
        let mut replies = Self::run_all(vec![self], client);
        replies.pop().expect("one reply for the request")
    }

    /// `run_all` returns replies in request order. It issues the writes in one [`Client::replace_all`] call, then
    /// each re-read.
    pub fn run_all<S: Store, L: WatermarkLog>(
        requests: Vec<Self>,
        client: &mut Client<S, L>,
    ) -> Vec<PageReply> {
        Self::run_over(requests, client, |client, writes| {
            (client.replace_all(writes), ())
        })
        .0
    }

    /// `run_beside` returns replies in request order with `lead`'s value. It issues the writes and runs `lead` in
    /// one [`Client::replace_beside`] call, then each re-read.
    pub(crate) fn run_beside<S: Store, L: WatermarkLog, T>(
        requests: Vec<Self>,
        client: &mut Client<S, L>,
        lead: impl FnOnce(&mut Client<S, L>) -> T,
    ) -> (Vec<PageReply>, T) {
        Self::run_over(requests, client, |client, writes| {
            client.replace_beside(writes, lead)
        })
    }

    fn run_over<S: Store, L: WatermarkLog, T>(
        requests: Vec<Self>,
        client: &mut Client<S, L>,
        write: impl for<'r> FnOnce(&mut Client<S, L>, Writes<'r>) -> (Vec<Written>, T),
    ) -> (Vec<PageReply>, T) {
        let (mut bases, mut nexts) = (Vec::new(), Vec::new());
        let staged: Vec<_> = requests
            .into_iter()
            .map(|request| {
                let Self {
                    step,
                    shard,
                    page,
                    op,
                    page_bytes,
                    index,
                } = request;
                let reread = match op {
                    Op::Write {
                        basis,
                        next,
                        saturating,
                    } => {
                        nexts.push(next.over(basis.value()));
                        bases.push(basis);
                        Err(saturating)
                    }
                    Op::Reread { saturate } => Ok((saturate, Key::Page(shard, page))),
                };
                (step, page, page_bytes, index, reread)
            })
            .collect();
        let writes = bases.iter().map(|basis| &**basis).zip(nexts).collect();
        let (written, led) = write(client, writes);
        let mut written = written.into_iter();
        let keys: Vec<Key> = (staged.iter())
            .filter_map(|(.., reread)| reread.as_ref().ok().map(|&(_, key)| key))
            .collect();
        let mut reread_values = client.read_all::<CoveragePage>(&keys).into_iter();
        let replies = staged
            .into_iter()
            .map(|(step, page, page_bytes, mut index, reread)| {
                let answer = match reread {
                    Err(saturating) => Answer::Written {
                        saturating,
                        written: written.next().expect("one result for each write"),
                    },
                    Ok((saturate, _)) => Answer::Reread {
                        saturate,
                        read: reread_values.next().expect("one result for each re-read"),
                    },
                };
                match &answer {
                    Answer::Written {
                        written: Ok(value), ..
                    } => index.build(value),
                    Answer::Reread {
                        read: Ok(value), ..
                    } if value.value().encoded_len() <= page_bytes => index.build(value),
                    _ => {}
                }
                PageReply {
                    step,
                    page,
                    answer,
                    index,
                }
            })
            .collect();
        (replies, led)
    }

    /// A re-read of `page` that no fencing awaits, under no page bound.
    #[cfg(test)]
    pub(crate) fn reread(shard: Shard, page: u16) -> Self {
        Self {
            step: Step { fencing: 0, n: 0 },
            shard,
            page,
            op: Op::Reread { saturate: false },
            page_bytes: usize::MAX,
            index: Box::new(KeyIndex::new([1; 5])),
        }
    }
}

/// The store's answer to one [`PageRequest`], which [`Fencing::cover_end`] applies.
#[derive(Debug)]
pub struct PageReply {
    step: Step,
    page: u16,
    answer: Answer,
    /// The request's [`KeyIndex`], rebuilt for the value the store returned, and as it was when none returned or a
    /// re-read returned a value above the page bound.
    index: Box<KeyIndex>,
}

impl PageReply {
    pub fn page(&self) -> u16 {
        self.page
    }
}

#[derive(Debug)]
enum Answer {
    Written {
        saturating: bool,
        written: Result<Read<CoveragePage>, StoreError>,
    },
    Reread {
        saturate: bool,
        read: Result<Read<CoveragePage>, StoreError>,
    },
}

/// What [`Fencing::cover_end`] decided for a coverage step.
#[derive(Debug)]
pub enum Cover {
    /// The step's write committed with an acknowledged success, the acknowledgment point of every entry it carried.
    Done,
    /// The step ended with no acknowledged commit and no value of the page from the store, an unknown outcome or an
    /// unavailable re-read; its entries stay in the coverage, and a later step writes them.
    Unresolved,
    /// The store throttled the step's write, which may have committed. The page keeps its known value as the basis
    /// of a later step, and the entries stay in the coverage for that step's write.
    Throttled,
    /// The step ended with no acknowledged commit, and the re-read after a failed condition became the page's known
    /// value, the basis of a later step that writes the entries.
    Rebased,
    /// The step continues with this request, whose reply goes to [`Fencing::cover_end`] in turn.
    Next(PageRequest),
}

#[cfg(test)]
thread_local! {
    /// A planted defect for tests: while set, [`Fencing::cover_end`] returns [`Cover::Done`] for a write whose
    /// outcome is unknown, which lacks an acknowledged success, so the ACK-ON-COMMIT checks can show they fail.
    pub(crate) static ACK_ON_UNKNOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A planted defect for tests: while set, every two [`Step`]s compare equal, so [`Fencing::cover_end`] applies a
    /// reply to whichever request the fencing awaits.
    pub(crate) static UNBOUND_REPLIES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The most pages of a shard whose kept growth figures a debug build checks against a pass over the known values
/// each time a known value changes.
const RECOUNTED_PAGES: usize = 64;

/// A fenced shard's coverage pages as the tenure last knows them: the known values that read saturated, of the page
/// count, and the largest known value's encoding, of the page capacity. `largest` and `capacity` measure page size in
/// encoded bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageCensus {
    pub saturated: usize,
    pub pages: usize,
    pub largest: usize,
    pub capacity: usize,
}

/// One tenure's fencing of its shard's coverage pages, with the coverage it holds. Page `p` is fenced exactly when
/// `known[p]` holds a value, which is the value the tenure's own acknowledged write committed or a later read of
/// the page; its fence is the tenure's session. `fenced` counts the fenced pages. `marks[p]` holds the mark of
/// every key of `known[p]`, under the coverage's hash keys, and may hold the marks of keys that coverage writes of
/// the page carried since a read of the page last became its known value. `index[p]` holds page p's [`KeyIndex`]
/// while no request of the page carries it: the index the page's last applied reply brought, or `None` before the
/// page's first applied reply and after a request or reply that carried the index was dropped. A use checks it
/// against the known value (KEY-INDEX). The `id` and request count identify a request. `steps` counts issued
/// requests, and `awaiting[p]` holds the request count that [`Fencing::cover_end`] accepts for page `p`, so each
/// page can await at most one request independently of other pages.
///
/// [`Fencing::install`] is the one writer of `known` and keeps the growth figures of the known values beside it,
/// so [`Fencing::census`] reads them in constant time: `saturated` counts the known values that read saturated,
/// `pairs` sums their `(key, interval)` entries, and `lengths` is a max tournament over their encoded lengths. Leaf
/// `B + p` of `lengths` holds page `p`'s encoded length, 0 while the page is unfenced; each node `n` below `B` holds
/// the larger of nodes `2n` and `2n + 1`; node 1 holds the largest known length. With `B = 1` the one leaf is node 1.
#[cfg_attr(test, derive(Clone))]
pub struct Fencing {
    shard: Shard,
    own: u64,
    known: Vec<Option<Arc<Read<CoveragePage>>>>,
    /// `acknowledged[p]` is true when `known[p]` comes from the tenure's acknowledged fence write or coverage write,
    /// and false when it comes from a read.
    acknowledged: Vec<bool>,
    marks: Vec<Marks>,
    index: Vec<Option<Box<KeyIndex>>>,
    fenced: usize,
    saturated: usize,
    pairs: usize,
    lengths: Vec<usize>,
    coverage: Arc<Coverage>,
    withdrawn: Option<Withdraw>,
    id: u64,
    steps: u64,
    awaiting: Vec<Option<u64>>,
}

impl fmt::Debug for Fencing {
    /// Formats the fencing's shard, session, known page values, fenced count, coverage, withdrawal and request
    /// counts: the state two fencings share after equal inputs and equal store replies, so their output is equal.
    /// The output leaves out `id`, which each [`Fencing::new`] call draws anew, and `marks`, which are hashes under
    /// the coverage's hash keys, private to the [`Coverage`].
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fencing")
            .field("shard", &self.shard)
            .field("own", &self.own)
            .field("known", &self.known)
            .field("fenced", &self.fenced)
            .field("coverage", &self.coverage)
            .field("withdrawn", &self.withdrawn)
            .field("steps", &self.steps)
            .field("awaiting", &self.awaiting)
            .finish_non_exhaustive()
    }
}

/// A page that a read returned, as [`Fencing::checked`] takes it: the read itself, which a re-read's reply holds,
/// or a borrow of the page's value, which is what the client shows the fence ahead of its log write.
trait ReadPage {
    fn value(&self) -> &CoveragePage;
}

impl ReadPage for Read<CoveragePage> {
    fn value(&self) -> &CoveragePage {
        Read::value(self)
    }
}

impl ReadPage for &CoveragePage {
    fn value(&self) -> &CoveragePage {
        self
    }
}

impl Fencing {
    pub fn page_bytes(record: &ShardRecord) -> Result<usize, FencingRefusal> {
        let page_bytes = usize::try_from(record.page_cap.get()).expect("a u32 fits a 64-bit usize");
        if page_bytes < page_len(0) {
            return Err(FencingRefusal::PageCap);
        }
        Ok(page_bytes)
    }

    /// The fencing of `record`'s `B` pages by the tenure of `session`, keeping at most `intervals` intervals of one
    /// key on a page and `record`'s `C_page` bytes per page.
    ///
    /// # Errors
    ///
    /// The first [`FencingRefusal`] that applies.
    pub fn new(
        record: &ShardRecord,
        session: &Session,
        intervals: usize,
    ) -> Result<Self, FencingRefusal> {
        if session.shard() != record.shard {
            return Err(FencingRefusal::Shard);
        }
        if session.generation() != record.generation {
            return Err(FencingRefusal::Generation);
        }
        let page_bytes = Self::page_bytes(record)?;
        let limits = Limits {
            intervals,
            page_bytes,
        };
        Ok(Self {
            shard: record.shard,
            own: session.get(),
            known: vec![None; usize::from(record.pages.get())],
            acknowledged: vec![false; usize::from(record.pages.get())],
            marks: vec![Marks::default(); usize::from(record.pages.get())],
            index: vec![None; usize::from(record.pages.get())],
            fenced: 0,
            saturated: 0,
            pairs: 0,
            lengths: vec![0; 2 * usize::from(record.pages.get())],
            coverage: Arc::new(Coverage::new(record.pages, limits)),
            withdrawn: None,
            id: FENCINGS.fetch_add(1, Ordering::Relaxed),
            steps: 0,
            awaiting: vec![None; usize::from(record.pages.get())],
        })
    }

    /// # Errors
    ///
    /// [`FenceRefused`]: the construction's refusal, the first withdrawing step, or the lowest page still unfenced
    /// when the loop ends; and, behind the last page write, the refusal of the key one past the record's page
    /// count (PAGE-COUNT), with the pages below that count fenced under `session`. That key's read is a step of the
    /// fence as a page's read is: one that returns no value is asked again, [`FENCE_WAIT_US`] apart, within the
    /// fence's span, counted from the end of the pass that fenced the last page, and within its limit, counted
    /// from its start, and under a store with no clock `rounds` times at most; the reads that a bound ends
    /// refuse `Unresolved` at that key's page. A pass that would store in format 2 a page of format 1 that blocks
    /// a key asks that key ahead of its write as well, with the span counted from the last pass that fenced a page,
    /// and from the fence's start where none has, since an answer of that key is no gain, and
    /// refuses by the same answers with that page as it was stored.
    pub fn fenced<S: Store, L: WatermarkLog>(
        client: &mut Client<S, L>,
        record: &ShardRecord,
        session: &Session,
        intervals: usize,
        rounds: usize,
    ) -> Result<Self, FenceRefused> {
        let mut fencing = Self::new(record, session, intervals).map_err(FenceRefused::Fencing)?;
        let mut calls = (rounds as u64).saturating_mul(fence_calls(record.pages));
        let started = client.pause(0);
        let mut gained = started;
        // `most` is the width the loop narrows behind held pages and doubles behind a pass with none: the unfenced
        // pages a pass carries. While a page of format 1 that a pass read stands unfenced, `whole` holds: each pass
        // carries every unfenced page, and `most` bounds the pages it writes. PLACEMENT: a pass that read a page of
        // format 1 writes only where it read every unfenced page; the width bounds how many of the pages it read a
        // pass writes, never which pass may write. A pass that read every unfenced page and left none of format 1
        // lowers `whole`, and the passes carry by `most` again.
        let mut most = fencing.known.len();
        let mut whole = false;
        // A write of this start was throttled or failed its condition.
        let mut pressed = false;
        let groups = |pages: usize| (pages as u64).div_ceil(AT_ONCE as u64);
        loop {
            let unfenced = (0..record.pages.get()).filter(|&page| fencing.known(page).is_none());
            let carried: Vec<u16> = match whole {
                true => unfenced.collect(),
                false => unfenced.take(most).collect(),
            };
            let reads = groups(carried.len());
            // Under `whole` the read is owed in full, so the store calls left behind it bound the pages the pass
            // writes: the start goes on while they pay the read and one write call.
            let width = match whole {
                true => {
                    let paid = calls.saturating_sub(reads).saturating_mul(AT_ONCE as u64);
                    most.min(usize::try_from(paid).unwrap_or(usize::MAX))
                }
                false => most,
            };
            let pass = reads + groups(carried.len().min(width));
            if width == 0 || pass > calls {
                break;
            }
            let before = fencing.fenced;
            // PAGE-COUNT: an answer of the key one past the count is no gain. A pass that asks it ahead of a write
            // asks under the span of the passes, which counts from the last gained page and from the start where
            // the fence gained none.
            let ahead = match started.zip(gained) {
                Some((started, gained)) => Asks::Within { started, gained },
                None => Asks::Rounds(rounds),
            };
            let passed = (fencing.fence_pages(client, &carried, width, ahead))
                .map_err(FenceRefused::Fence)?;
            let past = record.pages.get();
            if passed.past_unread {
                return Err(FenceRefused::Unresolved { page: past });
            }
            // One reading of the clock ends a pass that fenced a page, and the client's watch is told of that gain
            // here, ahead of the asks of the key one past the count: the host then hears of the last pass and of
            // those asks as two silences and never as one. An ask of that key is no gain, and one that returned no
            // value tells the watch nothing.
            let ended = match fencing.fenced > before {
                true => client.pause(0),
                false => None,
            };
            if let (Some(begun), Some(now)) = (started, ended) {
                gained = Some(now);
                client.gained(begun, now);
            }
            if fencing.complete() {
                // The span of these asks counts from that instant, the end of the pass that fenced the last page,
                // which is the fence's last gain. A store with a clock that returns no instant here gives the asks
                // no bound to go on under, so the key is asked once.
                let behind = match (started, ended) {
                    (None, _) => Asks::Rounds(rounds),
                    (Some(started), Some(gained)) => Asks::Within { started, gained },
                    (Some(_), None) => Asks::Once,
                };
                let asked = fencing.past_count(client, behind);
                return match asked.map_err(FenceRefused::Fence)? {
                    Progress::Done => Ok(fencing),
                    Progress::Unresolved => Err(FenceRefused::Unresolved { page: past }),
                };
            }
            // `whole` as the pass began it: the pass then paid a read of every unfenced page.
            let began = whole;
            let rose = passed.prefixed && !whole;
            whole = passed.prefixed || (whole && !passed.every);
            // Failed reads narrow `most` while it bounds a pass's reads. They say nothing of the store's writes, so
            // where no write of the start was held, the first pass that writes under `whole` offers every page.
            if rose && !pressed {
                most = fencing.known.len();
            }
            let stalled = match started {
                Some(_) => passed.throttled + passed.outpaced,
                None => passed.throttled,
            };
            pressed |= passed.throttled + passed.outpaced > 0;
            let held = match started {
                Some(_) if passed.held_back => passed.unfenced,
                Some(_) => stalled + passed.unread,
                None => stalled,
            };
            // A page the width left unwritten is no page the pass failed to fence, so it spends no call.
            if passed.unfenced - passed.deferred > held {
                calls -= pass;
            }
            if held == 0 {
                most = most.saturating_mul(2);
                // A pass under `whole` paid a read of every unfenced page, and so does the next where `whole` still
                // holds: the limit stands behind the one and ahead of the other, with no wait. The pass that
                // lowered `whole` is such a pass too.
                if (began || whole)
                    && let (Some(begun), Some(now)) = (started, client.pause(0))
                    && now.saturating_sub(begun) >= FENCE_LIMIT_US
                {
                    break;
                }
                continue;
            }
            match whole {
                // Each pass pays the read of every unfenced page, so it gains most by offering every page it read:
                // a held write narrows the offer to one page only where the pass's writes answered none, and the
                // answered count of a pass of many store calls is no width.
                true if stalled > 0 => {
                    most = match passed.answered {
                        0 => 1,
                        _ => fencing.known.len(),
                    };
                }
                true => {}
                false if held * 2 >= passed.written + passed.unread => {
                    most = passed.answered.max(1);
                }
                false => {}
            }
            let wait = match passed.unread {
                0 => FENCE_PACE_US,
                _ => FENCE_WAIT_US,
            };
            let within = match (started, gained, client.pause(wait)) {
                (Some(started), Some(gained), Some(now)) => {
                    now.saturating_sub(gained) < FENCE_SPAN_US
                        && now.saturating_sub(started) < FENCE_LIMIT_US
                }
                _ => false,
            };
            if !within {
                break;
            }
        }
        let page = (0..record.pages.get())
            .find(|&page| fencing.known(page).is_none())
            .expect("an unresolved fencing leaves a page unfenced");
        Err(FenceRefused::Unresolved { page })
    }

    /// PAGE-COUNT: asks the store what stands under the key one past the fencing's page count. [`Fencing::fenced`]
    /// asks once every page is fenced, and a pass asks ahead of a write that would store in format 2 a page of
    /// format 1 that blocks a key. An absent key and the empty page at its first version pass, as
    /// [`Progress::Done`]. The key is asked once whatever the clock reads: a fence that fenced its last page is
    /// complete but for this answer, and a limit that its last pass overran turns no complete fence down. The
    /// bounds end the asks behind the first. A read that returns no value is asked
    /// again behind a pause of [`FENCE_WAIT_US`], as a page's read is, by `asks`, the bounds its caller states.
    /// Under a store with a clock it is asked again while less than [`FENCE_SPAN_US`] has passed since the instant
    /// the caller's span counts from and less than [`FENCE_LIMIT_US`] since the fence began. Behind the pass that
    /// fenced the last page that instant is the end of that pass, which is the fence's last gain. Ahead of a
    /// write it is the end of the last pass that fenced a page, and the fence's start where none has: an answer
    /// of this key is no gain, so the asks ahead of a write start no span of their own. A pause that returns no
    /// instant ends the asks as it ends the passes, and where the store gave the caller no instant for the span
    /// the key is asked that once, by no count of rounds. Under a store with no clock it is asked as often as the
    /// caller's rounds at most. Where a bound ends the reads with no value returned, the answer is
    /// [`Progress::Unresolved`], which the fence refuses as [`FenceRefused::Unresolved`] at that key's page.
    ///
    /// # Errors
    ///
    /// [`Withdraw::Malformed`] at that key's page for any other page there, and [`Withdraw::Store`] for a client
    /// error other than an unavailable read.
    fn past_count<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        asks: Asks,
    ) -> Result<Progress, Withdraw> {
        let page = self.coverage.pages.get();
        let mut asked = 0;
        loop {
            match client.unwritten(Key::Page(self.shard, page)) {
                Ok(None | Some(true)) => return Ok(Progress::Done),
                Ok(Some(false)) => return Err(Withdraw::Malformed { page }),
                Err(StoreError::Unavailable) => {}
                Err(error) => return Err(Withdraw::Store(error)),
            }
            asked += 1;
            let again = match asks {
                Asks::Once => false,
                Asks::Within { started, gained } => {
                    client.pause(FENCE_WAIT_US).is_some_and(|now| {
                        now.saturating_sub(gained) < FENCE_SPAN_US
                            && now.saturating_sub(started) < FENCE_LIMIT_US
                    })
                }
                Asks::Rounds(rounds) => {
                    client.pause(FENCE_WAIT_US);
                    asked < rounds.max(1)
                }
            };
            if !again {
                return Ok(Progress::Unresolved);
            }
        }
    }

    /// Whether every page is fenced: the fencing progress, which a withdrawal leaves as it was. Until then the tenure
    /// serves misses only: it admits no FILL, restores nothing and acknowledges no INVALIDATE. [`Fencing::coverage`]
    /// is the serving gate.
    pub fn complete(&self) -> bool {
        self.fenced == self.known.len()
    }

    /// The coverage that FILL admission and residency check against, once every page is fenced and while the
    /// tenure is not withdrawn.
    pub fn coverage(&self) -> Option<&Coverage> {
        self.shared().map(|coverage| &**coverage)
    }

    pub(crate) fn shared(&self) -> Option<&Arc<Coverage>> {
        (self.withdrawn.is_none() && self.complete()).then_some(&self.coverage)
    }

    pub(crate) fn interval_bound(&self) -> usize {
        self.coverage.limits.intervals.max(1)
    }

    /// Page `page`'s known value, present once the tenure fenced it.
    pub fn known(&self, page: u16) -> Option<&Read<CoveragePage>> {
        self.known.get(usize::from(page))?.as_deref()
    }

    /// The census of the pages' known values once the tenure fenced every page, `None` before; a withdrawn tenure
    /// keeps its last census. It counts the known values only, which an acknowledged write or a read set, so an
    /// in-memory saturation whose write has no known outcome, which [`Growth::held_saturated_pages`] counts, is
    /// outside `saturated`.
    pub fn census(&self) -> Option<PageCensus> {
        self.complete().then(|| {
            let committed = self.committed();
            PageCensus {
                saturated: committed.saturated_pages,
                pages: self.known.len(),
                largest: committed.largest_page_bytes,
                capacity: self.coverage.limits.page_bytes,
            }
        })
    }

    /// The growth monitor's figures over the fenced pages' known values, with no in-memory saturation, read from
    /// the figures [`Fencing::install`] keeps.
    fn committed(&self) -> Growth {
        Growth {
            saturated_pages: self.saturated,
            largest_page_bytes: self.lengths[1],
            pairs: self.pairs,
            held_saturated_pages: 0,
        }
    }

    /// [`Fencing::committed`] computed by one pass over the known values, which the kept figures must equal.
    fn recounted(&self) -> Growth {
        self.known.iter().flatten().map(|read| read.value()).fold(
            Growth::default(),
            |growth, page| Growth {
                saturated_pages: growth.saturated_pages + usize::from(page.saturated),
                largest_page_bytes: growth.largest_page_bytes.max(page.encoded_len()),
                pairs: growth.pairs + page.entries.len() / ENTRY_LEN,
                held_saturated_pages: 0,
            },
        )
    }

    /// The growth monitor's figures over the fenced pages' known values and the in-memory saturations.
    pub fn growth(&self) -> Growth {
        let committed = self.committed();
        let held_saturated_pages = (0..)
            .zip(&self.coverage.saturated)
            .filter(|&(page, &held)| {
                held && !self.known(page).is_some_and(|read| read.value().saturated)
            })
            .count();
        Growth {
            held_saturated_pages,
            ..committed
        }
    }

    /// The read of page `page` once it passed the check; a read that returned no value yields `Ok(None)`. `read`
    /// holds the read itself, as a re-read's reply does, or a borrow of the page's value, as the client shows the
    /// fence each page ahead of its log write; a passing read returns as it was given.
    ///
    /// # Errors
    ///
    /// [`Withdraw::NewerFence`] when the page's fence is above the tenure's session; [`Withdraw::Placement`] when
    /// the page is stored in format 1 and the table of the formats does not take it ([`keeps_meaning`]), which is
    /// asked ahead of the page's form; [`Withdraw::Malformed`] when
    /// its encoding exceeds `C_page`, which is compared ahead of the pass that collects and sorts the page's keys,
    /// its entries do not decode or hold a key of another page, it holds more intervals per key than
    /// `self.coverage.limits.intervals.max(1)`, as a page written under a larger bound can, or it reads saturated
    /// and holds entries, which no coverage write produces; [`Withdraw::Store`] for any other client error.
    fn checked<P: ReadPage>(
        &self,
        page: u16,
        read: Result<P, StoreError>,
    ) -> Result<Option<P>, Withdraw> {
        let read = match read {
            Ok(read) => read,
            Err(StoreError::Unavailable) => return Ok(None),
            Err(error) => return Err(Withdraw::Store(error)),
        };
        let fence = read.value().fence;
        if fence > self.own {
            return Err(Withdraw::NewerFence { page, fence });
        }
        // The format is asked ahead of the form, which asks it too, so that its refusal has a name of its own.
        if !keeps_meaning(read.value(), self.coverage.pages) {
            return Err(Withdraw::Placement { page });
        }
        if !well_formed(
            read.value(),
            page,
            self.coverage.pages,
            self.coverage.limits,
        ) {
            return Err(Withdraw::Malformed { page });
        }
        Ok(Some(read))
    }

    /// Takes `read` as page `page`'s known value, counting the page fenced when it was not, and moves the kept
    /// growth figures from the value it replaces to `read`: the saturated count, the pair count, and the page's
    /// leaf of the length tournament with its ancestors, up to the first one the new length leaves as it was. A
    /// page's length can fall, as when a merge replaces a key's intervals with their hull or the page is written
    /// saturated, so each ancestor is recomputed from both children. Debug builds compare the kept figures with
    /// [`Fencing::recounted`] for a shard of at most [`RECOUNTED_PAGES`] pages, where that pass is cheap. The caller
    /// keeps `marks[page]` holding the mark of every key of `read`. `acknowledged` states whether `read` comes from
    /// the tenure's acknowledged fence write or coverage write.
    fn install(&mut self, page: u16, read: Read<CoveragePage>, acknowledged: bool) {
        self.acknowledged[usize::from(page)] = acknowledged;
        let value = read.value();
        let (saturated, pairs, length) = (
            usize::from(value.saturated),
            value.entries.len() / ENTRY_LEN,
            value.encoded_len(),
        );
        let slot = &mut self.known[usize::from(page)];
        match slot.as_ref().map(|read| read.value()) {
            Some(replaced) => {
                self.saturated -= usize::from(replaced.saturated);
                self.pairs -= replaced.entries.len() / ENTRY_LEN;
            }
            None => self.fenced += 1,
        }
        self.saturated += saturated;
        self.pairs += pairs;
        *slot = Some(Arc::new(read));
        let mut node = self.known.len() + usize::from(page);
        self.lengths[node] = length;
        while node > 1 {
            node /= 2;
            let larger = self.lengths[2 * node].max(self.lengths[2 * node + 1]);
            if self.lengths[node] == larger {
                break;
            }
            self.lengths[node] = larger;
        }
        debug_assert!(
            self.known.len() > RECOUNTED_PAGES || self.committed() == self.recounted(),
            "the kept growth figures equal a pass over the known values"
        );
    }

    /// Takes `read`, a value the store returned for page `page`, as the page's known value, and marks its keys.
    /// `acknowledged` states whether `read` comes from the tenure's acknowledged fence write.
    fn set_known(&mut self, page: u16, read: Read<CoveragePage>, acknowledged: bool) {
        self.marks[usize::from(page)] = Marks::of(read.value(), &self.coverage);
        self.install(page, read, acknowledged);
    }

    /// Page `page`'s [`KeyIndex`] for a request of the page: the one the fencing holds, or a new one that names no
    /// value when the slot is empty.
    fn take_index(&mut self, page: u16) -> Box<KeyIndex> {
        let seeds = self.coverage.seeds;
        self.index[usize::from(page)]
            .take()
            .unwrap_or_else(|| Box::new(KeyIndex::new(seeds)))
    }

    /// Takes `read` as page `page`'s known value and covers its blocked set. `acknowledged` states whether `read`
    /// comes from the tenure's acknowledged fence write.
    fn adopt(&mut self, page: u16, read: Read<CoveragePage>, acknowledged: bool) {
        Arc::make_mut(&mut self.coverage).absorb_accepted(page, read.value());
        self.set_known(page, read, acknowledged);
    }

    /// Records the withdrawal that `result` carries and returns `result`. [`Fencing::fence`] returns
    /// [`Withdraw::NoPage`] and [`Fencing::cover_end`] returns [`Withdraw::Unpaired`] before any step, so neither
    /// reaches here.
    fn latched<T>(&mut self, result: Result<T, Withdraw>) -> Result<T, Withdraw> {
        if let Err(withdraw) = result {
            self.withdrawn.get_or_insert(withdraw);
        }
        result
    }

    /// Fences page `page`: reads it and writes it back with the tenure's session as its fence by an exact-version
    /// compare-and-swap on the read version, which confirms the fence when the read already shows it. The page's
    /// blocked set enters the coverage only on that write's acknowledged success. A fenced page returns
    /// [`Progress::Done`] with no request. The step fences a read page whose fence holds epoch zero or is an
    /// activated session at or below the tenure's ([`Session::is_activated`]): a predecessor's or the tenure's own.
    /// Epoch zero is the fence of an empty page, which is zero, and of a seal: a generation at epoch zero, the value
    /// by which the replacement of a generation that no session fenced orders its read of page 0 ahead of the new
    /// generation's first fence (`quint/unfenced.qnt`). Every tenure writes its activated session as its fence, so
    /// any other fence below the tenure's session is neither a tenure's fence nor a seal, and the step refuses that
    /// page before its write. A page read in format 1 stays unresolved, with no write, while another page of the
    /// shard is unfenced (PLACEMENT): [`Fencing::fence_all`] fences such a shard. A page of format 1 that blocks a
    /// key is written only behind one read of the key one past the page count that finds it absent or holding the
    /// empty page at its first version (PAGE-COUNT); where that read returns no value the page stays unresolved,
    /// with no write.
    ///
    /// # Errors
    ///
    /// [`Fencing::fence`] returns a latched withdrawal before issuing any request. Otherwise, it returns
    /// [`Withdraw::NoPage`] when `page` is at or past `B`, and, before issuing a write, [`Fencing::checked`]'s errors
    /// and then [`Withdraw::Malformed`] for a read page whose fence holds an epoch other than zero and is no
    /// activated session ([`Session::is_activated`]), and [`Withdraw::Malformed`] at the page count where the key
    /// one past it was asked and holds any other page; where the client's log write for the mark the read raised
    /// fails, [`Withdraw::Store`] answers ahead of them.
    /// A failed condition, an unknown outcome, a throttled reply and [`Refusal::Unsent`] leave the page unresolved;
    /// [`Fencing`] latches and returns every other write error as [`Withdraw::Store`].
    pub fn fence<S: Store, L: WatermarkLog>(
        &mut self,
        client: &mut Client<S, L>,
        page: u16,
    ) -> Result<Progress, Withdraw> {
        if let Some(withdraw) = self.withdrawn {
            return Err(withdraw);
        }
        if usize::from(page) >= self.known.len() {
            return Err(Withdraw::NoPage { page });
        }
        self.fence_pages(client, &[page], usize::MAX, ONE_ASK)
            .map(Passed::progress)
    }

    /// Fences every page not yet fenced, each as [`Fencing::fence`] does, with the pages' reads issued as one
    /// [`Client::read_until`] in page order, each page checked as its read returns, and then the writes of the pages
    /// whose reads passed their checks as one [`Client::fence_within`]. Each page's write conditions on its own read,
    /// so the per-page order of FENCE-BEFORE-USE and CARRY-FORWARD holds for every page. [`Progress::Done`] once
    /// every page is fenced, and [`Progress::Unresolved`] when a page's read returned no value or its write failed
    /// its condition, had an unknown outcome, was throttled or returned [`Refusal::Unsent`]; those pages stay unfenced
    /// for the next call. A pass that read a page of format 1 while a page of the shard stayed unread writes no page
    /// and returns [`Progress::Unresolved`] as well (PLACEMENT), and so does a pass that read a page of format 1
    /// that blocks a key where one read of the key one past the page count returned no value (PAGE-COUNT).
    ///
    /// # Errors
    ///
    /// A latched withdrawal returns before requests begin. Otherwise, [`Fencing`] latches and returns the first
    /// withdrawal in page order: [`Fencing::checked`]'s errors and, behind them, [`Withdraw::Malformed`] for a read
    /// page whose fence holds an epoch other than zero and is no activated session, before any write is issued, then
    /// [`Withdraw::Malformed`] at the page count where the key one past it was asked and holds a page that is not
    /// the empty page at its first version, before any write as well, then
    /// [`Withdraw::Store`] for any other write error. The reads go out a group of pages at a time, and no group is
    /// read behind the one that held a page whose check withdraws. Where the
    /// client's log write for the marks the reads raised fails, [`Withdraw::Store`] answers for the first page whose
    /// mark rose, ahead of the withdrawal of the check that ended the reads, and no page write is issued.
    pub fn fence_all<S: Store, L: WatermarkLog>(
        &mut self,
        client: &mut Client<S, L>,
    ) -> Result<Progress, Withdraw> {
        if let Some(withdraw) = self.withdrawn {
            return Err(withdraw);
        }
        let pages: Vec<u16> = (0..).take(self.known.len()).collect();
        self.fence_pages(client, &pages, usize::MAX, ONE_ASK)
            .map(Passed::progress)
    }

    /// Each page in `pages` must index `self.known`. Reads the unfenced ones in page order and checks each as its
    /// read returns: [`Fencing::checked`] first, and then the fence of a page that passed, which must hold epoch
    /// zero, as an empty page's fence and a seal do, or be an activated session ([`Session::is_activated`]); any
    /// other fence refuses the page as [`Withdraw::Malformed`].
    /// The first page that withdraws ends the reads: [`Client::read_until`] reads a group of pages at a time, and no
    /// group is read behind the one that held that page. The step then writes `width` of the read pages back, the
    /// pages of format 1 ahead of the others and each group in page order,
    /// each with the tenure's session as its fence, in format 2, by an exact-version compare-and-swap on its read
    /// version; it drops the other reads, and a later call reads those pages again. Where
    /// a page read in this call is stored in format 1 and a page of the shard is neither fenced nor read in this
    /// call, it writes nothing (PLACEMENT): `width` bounds how many of the pages it read a call writes, never which
    /// call may write. Where a page it would write is stored in format 1 and blocks a key, it first asks the key one
    /// past the page count ([`Fencing::past_count`], under `ahead`, the bounds the caller's fence gives those
    /// asks) and writes only behind a pass: a key that holds any other page withdraws, and one that returned no
    /// value inside the bounds leaves every page unwritten, which the returned [`Passed`] states (PAGE-COUNT).
    /// The returned [`Passed`] counts page writes and remaining unfenced input
    /// pages for this call. `pages` names each page once, in ascending order: the hold counts the call's reads
    /// against the shard's pages, so a page named twice would stand in for one that was not read.
    ///
    /// The fence step alone takes a page under a fence below the tenure's session, so the test of that fence stands
    /// here: a re-read answers every such fence as a store regression ([`Fencing::reread`]) before it calls
    /// [`Fencing::checked`].
    ///
    /// The client's log write for the marks the reads raised follows the last read. Where it fails, the log's error
    /// stands in place of each read whose mark rose and answers in page order, ahead of the withdrawal that ended
    /// the reads.
    fn fence_pages<S: Store, L: WatermarkLog>(
        &mut self,
        client: &mut Client<S, L>,
        pages: &[u16],
        width: usize,
        ahead: Asks,
    ) -> Result<Passed, Withdraw> {
        debug_assert!(
            pages.is_sorted_by(|page, next| page < next),
            "a fence names each page once, in ascending order"
        );
        let unfenced: Vec<u16> = pages
            .iter()
            .copied()
            .filter(|&page| self.known(page).is_none())
            .collect();
        let keys: Vec<Key> = unfenced
            .iter()
            .map(|&page| Key::Page(self.shard, page))
            .collect();
        let mut refusal = None;
        let bytes = self.coverage.limits.page_bytes;
        let mut shown = unfenced.iter();
        let reads = client.read_until(&keys, bytes, |read| {
            let page = *shown
                .next()
                .expect("the client shows one read for each key");
            refusal = match self.checked(page, read) {
                // A fence that passed the check is at or below the tenure's session. Every tenure writes its
                // activated session, an empty page holds zero and a seal holds a generation at epoch zero, so a
                // fence of another epoch that is no activated session is none of the three: the page is refused
                // before its write, and nothing of it is adopted.
                Ok(Some(read)) if read.fence as u32 != 0 && !Session::is_activated(read.fence) => {
                    Some(Withdraw::Malformed { page })
                }
                checked => checked.err(),
            };
            refusal.is_some()
        });
        // A read whose mark the client's log write failed to record returns the log's error, which answers here as
        // any store error does. The refused read, where there is one, is the last, and its withdrawal returns below,
        // ahead of any write.
        let mut basis = Vec::with_capacity(reads.len());
        let mut unread = 0;
        for (page, read) in unfenced.into_iter().zip(reads) {
            match read {
                Ok(read) => basis.push((page, read)),
                Err(StoreError::Unavailable) => unread += 1,
                Err(error) => return self.latched(Err(Withdraw::Store(error))),
            }
        }
        if let Some(withdraw) = refusal {
            return self.latched(Err(withdraw));
        }
        // PLACEMENT: a fence write stores its page in format 2. While a page of the shard is neither fenced nor read
        // in this pass, that page can still refuse the shard as it stands in format 1, so a pass that read a page of
        // format 1 writes none of the pages it read.
        let prefixed = (basis.iter()).any(|(_, read)| read.value().format == PageFormat::Prefix);
        if prefixed && self.fenced + basis.len() < self.known.len() {
            let unfenced = pages.iter().filter(|&&page| self.known(page).is_none());
            return Ok(Passed {
                unread,
                unfenced: unfenced.count(),
                held_back: true,
                prefixed,
                ..Passed::default()
            });
        }
        // The hold stands ahead of the width: the pass read every page it may write beside. Where the width leaves
        // read pages unwritten, the pass writes the pages of format 1 ahead of the others, each group in page order
        // and all of them sent in page order: a pass at a narrow width then stores in format 2 the pages that hold
        // every pass to the whole read, and not the lowest pages again.
        let every = self.fenced + basis.len() == self.known.len();
        let deferred = basis.len().saturating_sub(width);
        let of_format_1 = (basis.iter())
            .filter(|(_, read)| read.value().format == PageFormat::Prefix)
            .count();
        if deferred > 0 {
            let (mut first, mut others) =
                (width.min(of_format_1), width.saturating_sub(of_format_1));
            basis.retain(|(_, read)| {
                let left = match read.value().format {
                    PageFormat::Prefix => &mut first,
                    PageFormat::Hashed => &mut others,
                };
                let chosen = *left > 0;
                *left -= usize::from(chosen);
                chosen
            });
        }
        let beyond = of_format_1 > width;
        // PAGE-COUNT: the table took a page of format 1 that blocks a key under the record's count of one, and the
        // write below stores it in format 2, where it blocks other keys under every other count. The key one past
        // the count answers first, so a record that counts fewer pages than the shard holds is refused with the
        // page as it was stored.
        if (basis.iter()).any(|(_, read)| blocks_by_prefix(read.value())) {
            match self.past_count(client, ahead) {
                Ok(Progress::Done) => {}
                Ok(Progress::Unresolved) => {
                    let unfenced = pages.iter().filter(|&&page| self.known(page).is_none());
                    return Ok(Passed {
                        unread,
                        unfenced: unfenced.count(),
                        past_unread: true,
                        ..Passed::default()
                    });
                }
                Err(withdraw) => return self.latched(Err(withdraw)),
            }
        }
        let own = self.own;
        let written = client.fence_within(
            bytes,
            basis.iter().map(|(_, read)| {
                let next = CoveragePage {
                    fence: own,
                    format: PageFormat::Hashed,
                    ..read.value().clone()
                };
                (read, next)
            }),
        );
        Arc::make_mut(&mut self.coverage).reserve_for(written.iter().flatten().map(Read::value));
        let mut passed = Passed {
            written: basis.len(),
            unread,
            every,
            deferred,
            ..Passed::default()
        };
        for ((page, _), written) in basis.iter().zip(written) {
            match written {
                Ok(written) => {
                    passed.answered += 1;
                    self.adopt(*page, written, true);
                }
                Err(StoreError::Throttled) => passed.throttled += 1,
                Err(StoreError::Refused(Refusal::Condition)) => {
                    passed.answered += 1;
                    passed.outpaced += 1;
                }
                Err(StoreError::Unknown | StoreError::Refused(Refusal::Unsent)) => {}
                Err(error) => return self.latched(Err(Withdraw::Store(error))),
            }
        }
        let unfenced = pages.iter().filter(|&&page| self.known(page).is_none());
        passed.unfenced = unfenced.count();
        passed.prefixed = beyond
            || (basis.iter()).any(|(page, read)| {
                read.value().format == PageFormat::Prefix && self.known(*page).is_none()
            });
        Ok(passed)
    }

    /// Covers `entries`, all on one page, for INVALIDATEs that share one write. Each entry enters the coverage at
    /// once. Once every page is fenced, the page's known value with each entry [`merged`] in turn enters the
    /// coverage and is written by an exact-version compare-and-swap on the page's known version, whose fence is the
    /// tenure's session. [`Progress::Done`] only on that write's acknowledged success, or on the acknowledged success
    /// of the saturated write that follows its size rejection, and it acknowledges every entry. A failed condition
    /// re-reads the page as its next basis, and an unknown outcome keeps the basis; both return
    /// [`Progress::Unresolved`].
    ///
    /// # Errors
    ///
    /// The latched withdrawal, with no request; otherwise [`Fencing::cover_end`]'s errors other than
    /// [`Withdraw::Unpaired`], in that list's order.
    ///
    /// # Panics
    ///
    /// When `entries` is empty or names keys of two pages.
    pub fn cover_page<S: Store, L: WatermarkLog>(
        &mut self,
        client: &mut Client<S, L>,
        entries: &[Entry],
    ) -> Result<Progress, Withdraw> {
        let Some(mut request) = self.cover_begin(entries)? else {
            return Ok(Progress::Unresolved);
        };
        loop {
            match self.cover_end(request.run(client))? {
                Cover::Done => return Ok(Progress::Done),
                Cover::Unresolved | Cover::Throttled | Cover::Rebased => {
                    return Ok(Progress::Unresolved);
                }
                Cover::Next(next) => request = next,
            }
        }
    }

    /// The first half of [`Fencing::cover_page`], up to its store request. Each entry, and then each hull or
    /// saturation the page's merge makes, enters the coverage before the call returns, so FILL admission refuses
    /// what the write will block before the write is issued (COVER-BEFORE-SUBMIT); the entries stay in the coverage
    /// whatever later happens to the request. Once every page is fenced, it returns the exact-version write of the
    /// merged page on the page's known value, and [`Fencing::cover_end`] then awaits that request's reply for the
    /// page. A later call for the same page replaces the page's awaited request, and [`Fencing::cover_end`] rejects
    /// the earlier reply with [`Withdraw::Unpaired`]. Other pages retain their awaited requests. For an unfenced
    /// page, [`Fencing::cover_begin`] returns `Ok(None)`.
    ///
    /// Under a warm bootstrap the call changes the coverage that the warm source checks restored entries against,
    /// so its caller makes no call before the warm load's `LoadComplete`.
    ///
    /// # Errors
    ///
    /// The latched withdrawal, before any change to the coverage.
    ///
    /// # Panics
    ///
    /// When `entries` is empty or names keys of two pages.
    pub fn cover_begin(&mut self, entries: &[Entry]) -> Result<Option<PageRequest>, Withdraw> {
        if let Some(withdraw) = self.withdrawn {
            return Err(withdraw);
        }
        let page = page_of(&entries[0].0, self.coverage.pages);
        let coverage = Arc::make_mut(&mut self.coverage);
        for &(key, interval) in entries {
            let on = page_of(&key, coverage.pages);
            assert_eq!(on, page, "one write covers one page");
            // The page just checked is the entry's, so the coverage takes it and asks for no page again.
            let hash = coverage.hash(&key);
            coverage.add_on(on, key, interval, hash);
        }
        if !self.complete() {
            return Ok(None);
        }
        let basis = self.known[usize::from(page)]
            .clone()
            .expect("every page is fenced and page_of is below B");
        let index = self.index[usize::from(page)].as_deref();
        let (coverage, marks) = (
            Arc::make_mut(&mut self.coverage),
            &mut self.marks[usize::from(page)],
        );
        // An entry's mark is new exactly when no key of the known value and no earlier entry has its mark, and the
        // marks then hold every key the write can commit.
        let fresh: Vec<bool> = (entries.iter())
            .map(|(key, _)| marks.insert(coverage.hash(key)))
            .collect();
        let limits = coverage.limits;
        let merged = |entry: Entry, change| match change {
            Change::Entry => {}
            Change::Hull(hull) => coverage.add(entry.0, hull),
            Change::Saturated => coverage.saturate(page),
        };
        let lookup = index.map(|index| (index, basis.version()));
        let next = merge_each(basis.value(), entries, &fresh, limits, lookup, merged);
        let write = Op::Write {
            basis,
            next,
            saturating: false,
        };
        Ok(Some(self.issue(page, write)))
    }

    /// Call `cover_reread` before retrying a write to `page` that returned [`Cover::Unresolved`].
    ///
    /// # Errors
    ///
    /// `cover_reread` returns the latched `Withdraw` before checking `self.complete()`.
    pub fn cover_reread(&mut self, page: u16) -> Result<Option<PageRequest>, Withdraw> {
        if let Some(withdraw) = self.withdrawn {
            return Err(withdraw);
        }
        if !self.complete() {
            return Ok(None);
        }
        Ok(Some(self.issue(page, Op::Reread { saturate: false })))
    }

    /// The second half of [`Fencing::cover_page`]: applies `reply`, the reply to the request the fencing awaits,
    /// from [`Fencing::cover_begin`] or an earlier [`Cover::Next`]. It returns [`Cover::Done`] only on the
    /// acknowledged success of the step's write, and adopts the committed value as the page's known value
    /// (ACK-ON-COMMIT). An unknown outcome keeps the basis and returns [`Cover::Unresolved`]. A throttled reply keeps
    /// the basis and returns [`Cover::Throttled`]. A failed condition
    /// returns [`Cover::Next`] with a re-read, which adopts the read page as the next basis and returns
    /// [`Cover::Rebased`], or [`Cover::Unresolved`] when the read is unavailable. A size rejection of the merged write returns [`Cover::Next`] with a re-read, which
    /// returns the saturated write in [`Cover::Next`].
    ///
    /// # Errors
    ///
    /// [`Withdraw::Unpaired`], with nothing applied, when `reply` answers no request the fencing awaits. Otherwise
    /// the latched withdrawal; on a re-read, [`Withdraw::Store`] with [`StoreError::Regression`] for a read page
    /// whose fence is below the tenure's session, whatever the page's form, then [`Fencing::checked`]'s errors, and
    /// then the same regression for a read page that breaks the successor rule over the known page, that is below the
    /// known version, or that is at it and differs from the known page;
    /// [`Withdraw::Store`] for a rejected follow-up saturated write and any other write error but
    /// [`Refusal::Rejected`] of the merged write, [`StoreError::Unknown`], [`StoreError::Throttled`],
    /// [`Refusal::Condition`] and
    /// [`Refusal::Unsent`], the refusal of a write whose call ended before its first request byte, which withdraws
    /// nothing and ends [`Cover::Unresolved`] as an unknown outcome does. Each error but `Unpaired` latches.
    ///
    /// A regression reaches this list from two places. The store client refuses a read or a committed write that
    /// fails its watermark check, or a commit at the wrong version, and that regression, the client's own, withdraws
    /// the client. The regression of a page that the client returned, with a lower fence, below the known version, at it
    /// with a value that differs from the known one, or in breach of the successor rule over it, is the fencing's: it
    /// withdraws the tenure and does not withdraw the client.
    pub fn cover_end(&mut self, reply: PageReply) -> Result<Cover, Withdraw> {
        if self.awaited(reply.page) != Some(reply.step) {
            return Err(Withdraw::Unpaired);
        }
        self.awaiting[usize::from(reply.page)] = None;
        if let Some(withdraw) = self.withdrawn {
            return Err(withdraw);
        }
        let PageReply {
            page,
            answer,
            index,
            ..
        } = reply;
        // The index names the value this reply returned, or the one the page's slot held when it returned none or a
        // re-read value above the page bound; a later use checks it against the known value (KEY-INDEX).
        self.index[usize::from(page)] = Some(index);
        let covered = match answer {
            // The store rejects on size before it checks the condition, so the rejected write's basis may be stale,
            // and the re-read supplies the page's current version for the saturated write.
            Answer::Written {
                saturating: false,
                written: Err(StoreError::Refused(Refusal::Rejected)),
            } => Ok(Cover::Next(self.issue(page, Op::Reread { saturate: true }))),
            Answer::Written { written, .. } => self.settle(page, written),
            Answer::Reread { saturate, read } => self.reread(page, read, saturate),
        };
        self.latched(covered)
    }

    fn awaited(&self, page: u16) -> Option<Step> {
        let slot = self.awaiting.get(usize::from(page)).copied();
        slot.flatten().map(|n| Step {
            fencing: self.id,
            n,
        })
    }

    pub fn awaits(&self, request: &PageRequest) -> bool {
        self.awaited(request.page) == Some(request.step)
    }

    /// `shown` reports `StoreError::Regression` from any write or re-read reply, regardless of the awaited step.
    /// For the awaited re-read of its page it reports a fence above the tenure's session as
    /// [`Withdraw::NewerFence`], and as `StoreError::Regression` a fence below the tenure's session and a page that
    /// [`Fencing::regressed`] names.
    pub fn shown(&self, reply: &PageReply) -> Option<Withdraw> {
        let read = match &reply.answer {
            Answer::Written {
                written: Err(error),
                ..
            }
            | Answer::Reread {
                read: Err(error), ..
            } => {
                let regressed = matches!(error, StoreError::Regression(_));
                return regressed.then_some(Withdraw::Store(*error));
            }
            Answer::Reread { read: Ok(read), .. }
                if self.awaited(reply.page) == Some(reply.step) =>
            {
                read
            }
            _ => return None,
        };
        let (page, fence) = (reply.page, read.value().fence);
        match fence.cmp(&self.own) {
            std::cmp::Ordering::Greater => Some(Withdraw::NewerFence { page, fence }),
            std::cmp::Ordering::Equal if !self.regressed(page, read.value()) => None,
            std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
                let regression = Regression::Value(Key::Page(self.shard, page));
                Some(Withdraw::Store(StoreError::Regression(regression)))
            }
        }
    }

    /// Whether [`Fencing::reread`] answers `value`, a page under the tenure's own fence, with a regression, the
    /// successor rule's alone, as the version test's is answered at the step's end: the page is well formed and
    /// [`weakened`](Fencing::weakened).
    fn regressed(&self, page: u16, value: &CoveragePage) -> bool {
        let (pages, limits) = (self.coverage.pages, self.coverage.limits);
        well_formed(value, page, pages, limits) && self.weakened(page, value)
    }

    /// Issues the next coverage request, on page `page`, as the one request the fencing awaits. The request carries
    /// the page's [`KeyIndex`] and the tenure's page bound.
    fn issue(&mut self, page: u16, op: Op) -> PageRequest {
        self.steps += 1;
        self.awaiting[usize::from(page)] = Some(self.steps);
        PageRequest {
            step: Step {
                fencing: self.id,
                n: self.steps,
            },
            shard: self.shard,
            page,
            op,
            page_bytes: self.coverage.limits.page_bytes,
            index: self.take_index(page),
        }
    }

    /// The shard's page count `B`.
    pub fn pages(&self) -> NonZeroU16 {
        self.coverage.pages
    }

    pub(crate) fn page_shape(&self) -> (u16, u64) {
        let cap = self.coverage.limits.page_bytes as u64;
        (self.coverage.pages.get(), cap)
    }

    pub fn shard(&self) -> Shard {
        self.shard
    }

    /// The tenure's session value, which every fence written by [`Fencing::fence`] and [`Fencing::fence_all`] carries.
    pub fn session(&self) -> u64 {
        self.own
    }

    /// Adds `entry` to the coverage with no request, so FILL admission refuses its versions while its write waits.
    pub fn hold(&mut self, (key, interval): Entry) {
        Arc::make_mut(&mut self.coverage).add(key, interval);
    }

    /// `spares` returns `true` when `version` exceeds the high end of `entry`'s interval, [`Fencing::coverage`]
    /// returns `Some`, and the coverage with `entry` [held](Fencing::hold) admits `version` of the entry's key
    /// ([`Coverage::admits_with`]). An INVALIDATE of `entry` leaves a resident and a fill of such a version in
    /// place.
    pub fn spares(&self, entry: Entry, version: CacheVersion) -> bool {
        version > entry.1.high()
            && (self.coverage()).is_some_and(|coverage| coverage.admits_with(entry, version))
    }

    /// Whether FILL admission may admit `version` of `key`: every page is fenced, the tenure is not withdrawn, and
    /// the coverage, pending entries included, does not [exclude](Coverage::excludes) the version, the rule warm
    /// recovery applies to a stored entry.
    pub fn admits(&self, key: &[u8; 32], version: CacheVersion) -> bool {
        self.coverage()
            .is_some_and(|coverage| !coverage.excludes(key, version))
    }

    /// Whether every page is fenced, the tenure is not withdrawn, and the coverage, pending entries included,
    /// [excludes](Coverage::excludes) `version` of `key`.
    pub fn excludes(&self, key: &[u8; 32], version: CacheVersion) -> bool {
        self.coverage()
            .is_some_and(|coverage| coverage.excludes(key, version))
    }

    /// Returns `true` when every page is fenced, the tenure is not withdrawn, and the known value of `key`'s page is
    /// saturated. [`Fencing::admits`] checks the coverage, pending entries included; `known_saturated` checks the
    /// known page value, which the tenure's acknowledged write or a read set.
    pub fn known_saturated(&self, key: &[u8; 32]) -> bool {
        let page = page_of(key, self.coverage.pages);
        self.coverage().is_some() && self.known(page).is_some_and(|read| read.value().saturated)
    }

    /// `acknowledged_blocks` returns `true` only when [`Fencing::coverage`] returns `Some` and the known value for
    /// `key`'s page comes from the tenure's acknowledged fence write or coverage write. That value must be saturated
    /// or hold one interval of `key` that contains `interval`, the condition ACK-ON-COMMIT sets for an acknowledgment
    /// of `(key, interval)`. In-memory coverage includes an entry before its write (COVER-BEFORE-SUBMIT), so
    /// `acknowledged_blocks` tests the known page value. An interval that two or more of the key's intervals
    /// contain only together yields `false`.
    pub fn acknowledged_blocks(&self, (key, interval): Entry) -> bool {
        if self.coverage().is_none() {
            return false;
        }
        let page = usize::from(page_of(&key, self.coverage.pages));
        let Some(known) = self.known[page]
            .as_deref()
            .filter(|_| self.acknowledged[page])
        else {
            return false;
        };
        let value = known.value();
        if value.saturated {
            return true;
        }
        let hash = self.coverage.hash(&key);
        let inside = |held: Interval| interval.within(held);
        if !self.coverage.saturated[page] && self.coverage.find(&key, hash, inside).is_none() {
            return false;
        }
        let asked = [(key, interval)];
        let mut held = vec![Some(Vec::new())];
        let indexed = (self.index[page].as_deref())
            .map(|index| index.found(&value.entries, known.version(), &asked, &[false], &mut held));
        match indexed {
            Some(Ok(())) => {}
            Some(Err(Unindexed::Miss)) => return false,
            _ => held = keyed(&value.entries, &asked, &[false], None),
        }
        (held[0].iter().flatten()).any(|&(_, held)| inside(held))
    }

    /// Settles a coverage write of page `page`, whose value the caller covered before submitting it: adopts the
    /// committed value on an acknowledged success, requests a re-read after a failed condition, and keeps the basis
    /// after an unknown outcome, which leaves the write's commit status unresolved, and after [`Refusal::Unsent`].
    fn settle(
        &mut self,
        page: u16,
        written: Result<Read<CoveragePage>, StoreError>,
    ) -> Result<Cover, Withdraw> {
        #[cfg(test)]
        if ACK_ON_UNKNOWN.with(std::cell::Cell::get) && written == Err(StoreError::Unknown) {
            return Ok(Cover::Done);
        }
        match written {
            Ok(written) => {
                // The committed value holds keys of its basis and of the write's entries, which are marked, and a
                // saturated value holds none.
                if written.value().saturated {
                    self.marks[usize::from(page)] = Marks::default();
                }
                self.install(page, written, true);
                Ok(Cover::Done)
            }
            Err(StoreError::Refused(Refusal::Condition)) => Ok(Cover::Next(
                self.issue(page, Op::Reread { saturate: false }),
            )),
            Err(StoreError::Unknown | StoreError::Refused(Refusal::Unsent)) => {
                Ok(Cover::Unresolved)
            }
            Err(StoreError::Throttled) => Ok(Cover::Throttled),
            Err(error) => Err(Withdraw::Store(error)),
        }
    }

    /// Whether `value`, a page the tenure re-read, breaks the successor rule over the page's known value.
    fn weakened(&self, page: u16, value: &CoveragePage) -> bool {
        self.known(page)
            .is_some_and(|known| value.succeeds(known.value()).is_err())
    }

    /// Applies a re-read of page `page`, which the tenure fenced; an unavailable read keeps the known value. Fences
    /// never decrease and a newer one withdraws; a read that shows a fence below the tenure's session on a page the
    /// tenure fenced fails to show the tenure's fence write, a regression. The fence is tested ahead of the page's
    /// form: a read page below the tenure's session answers the regression whatever else it holds, and every other
    /// read takes the form check ([`Fencing::checked`]). So an accepted read shows the tenure's own fence. A read
    /// that breaks the successor rule over the page's known value, one that admits a version the known value blocks
    /// among them, is a regression as well: the tenure keeps the known value and withdraws. After a
    /// failed condition the read becomes the known value and its blocked set enters the coverage. After a size
    /// rejection (`saturate`) an accepted read becomes the known value as well, and in place of its blocked set the
    /// saturation, which blocks every pair on the page, enters the coverage, and the saturated write on the known
    /// value follows.
    ///
    /// The version test stands in the same condition as the successor rule, behind the fence test and the form check.
    /// Versions never decrease, so a page below the known version, which an acknowledged write or an earlier re-read
    /// returned, fails to show that version's write, a regression. A tenure that took such a page as its next write
    /// basis would go on over a store that can lack an entry the tenure acknowledged. A store client whose mark of the
    /// page is above the read refuses it first, but a step takes any client of the store, and another one can hold a
    /// mark that admits the read, or none. A page at the known version passes where it equals the known page: the store
    /// rejects a write on its size before it checks the condition, so the re-read behind a size rejection can return
    /// that page. One version holds one value, so a page at the known version that differs from the known page fails to
    /// show the write the tenure knows at that version, the same regression.
    fn reread(
        &mut self,
        page: u16,
        read: Result<Read<CoveragePage>, StoreError>,
        saturate: bool,
    ) -> Result<Cover, Withdraw> {
        let regression = Regression::Value(Key::Page(self.shard, page));
        let regressed = Err(Withdraw::Store(StoreError::Regression(regression)));
        if read
            .as_ref()
            .is_ok_and(|read| read.value().fence < self.own)
        {
            return regressed;
        }
        let read = self.checked(page, read)?;
        if (read.as_ref()).is_some_and(|read| {
            self.weakened(page, read.value())
                || (self.known(page))
                    .is_some_and(|known| read.version() <= known.version() && read != known)
        }) {
            return regressed;
        }
        if !saturate {
            let Some(read) = read else {
                return Ok(Cover::Unresolved);
            };
            self.adopt(page, read, false);
            return Ok(Cover::Rebased);
        }
        if let Some(read) = read {
            self.set_known(page, read, false);
        }
        let basis = self.known[usize::from(page)]
            .clone()
            .expect("cover fenced every page first");
        let next = saturated(self.own, basis.value());
        Arc::make_mut(&mut self.coverage).absorb_accepted(page, &next);
        let write = Op::Write {
            basis,
            next: Next::Whole(next),
            saturating: true,
        };
        Ok(Cover::Next(self.issue(page, write)))
    }

    #[cfg(test)]
    pub(crate) fn partial(&self) -> &Coverage {
        &self.coverage
    }

    #[cfg(test)]
    pub(crate) fn replace_coverage(&mut self, coverage: Coverage) {
        self.coverage = Arc::new(coverage);
        for (marks, known) in self.marks.iter_mut().zip(&self.known) {
            if let Some(read) = known {
                *marks = Marks::of(read.value(), &self.coverage);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn read_as_fenced<S: Store, L: WatermarkLog>(
        &mut self,
        client: &mut Client<S, L>,
        page: u16,
    ) -> Progress {
        let Ok(read) = client.read::<CoveragePage>(Key::Page(self.shard, page)) else {
            return Progress::Unresolved;
        };
        self.adopt(page, read, false);
        Progress::Done
    }
}
