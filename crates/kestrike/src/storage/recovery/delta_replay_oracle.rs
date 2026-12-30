use std::collections::{BTreeMap, BTreeSet};

use crate::failover::records::{Layout, Suffix};
use crate::index::Key;
use crate::net::ownership::Shard;

use super::super::allocation::AllocationId;
use super::super::device::BlockWrite;
use super::super::geometry::DIRECT_UNITS;
use super::super::portable::recovery::{absent, malformed};
use super::super::prefetch::hint_read;
use super::super::record::{Crc32c, HeaderMismatch, admits};
use super::super::tail_page::ReadPlaces;
use super::capture::CaptureEntry;
use super::delta::{
    Assembler, Block, BlockHole, INSERT_FIXED, Identity, PART_HEADER, Part, Record, UNIT_LEN,
    command, identity_of, open, place_of, room, span, verifies,
};
use super::delta_replay::{
    Bucketed, Checked, Fate, Hole, PLANT, PROBES, Patch, Plant, Seek, SuffixReport, closed, fields,
    lsns, patch, planted, region_end, replayed,
};
use super::load_guard::{
    LoadCause, LoadLimits, LoadRefusal, checked, end_fits, extent_range, fingerprint, sort_high,
};

#[must_use]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub excluded: Vec<Identity>,
    pub superseded: Vec<Identity>,
    pub withheld: Vec<Identity>,
    pub withheld_suffixes: Vec<usize>,
    pub dropped: Vec<Identity>,
    pub paired: u64,
    pub damage: Vec<Hole>,
    pub tails: Vec<Hole>,
    pub behind: Vec<(u64, u64)>,
    pub unread: Vec<u64>,
    pub disputed: Vec<u64>,
    pub other: Vec<u64>,
    pub overlong: u64,
    pub limited: Vec<u64>,
    pub missed: u64,
    pub first_missed: Option<u64>,
    pub wide: u64,
}

impl Report {
    pub fn counted(&self) -> SuffixReport {
        let count = |list: &[Identity]| list.len() as u64;
        SuffixReport {
            excluded: count(&self.excluded),
            superseded: count(&self.superseded),
            withheld: count(&self.withheld),
            withheld_suffixes: self.withheld_suffixes.clone(),
            dropped: count(&self.dropped),
            paired: self.paired,
            damage: self.damage.clone(),
            tails: self.tails.clone(),
            behind: self.behind.clone(),
            unread: self.unread.clone(),
            disputed: self.disputed.clone(),
            other: self.other.clone(),
            overlong: self.overlong,
            limited: self.limited.clone(),
            missed: self.missed,
            first_missed: self.first_missed,
            wide: self.wide,
            crowded: None,
        }
    }

    pub fn installable(&self) -> bool {
        self.counted().installable()
    }

    pub fn damage_cause(&self) -> Option<LoadCause> {
        self.counted().damage_cause()
    }

    fn miss(&mut self, lsn: u64) {
        self.missed += 1;
        self.first_missed = Some(self.first_missed.map_or(lsn, |first| first.min(lsn)));
    }

    pub fn withhold(&mut self, blocks: impl IntoIterator<Item = (u64, bool)>) {
        let mut counted = self.counted();
        counted.withhold(blocks);
        (self.unread, self.disputed) = (counted.unread, counted.disputed);
        (self.other, self.limited) = (counted.other, counted.limited);
        (self.damage, self.tails) = (counted.damage, counted.tails);
        (self.missed, self.first_missed) = (counted.missed, counted.first_missed);
    }
}

type Reader = (Crc32c, Shard, u64);

pub type Patched = (Vec<CaptureEntry>, Report, Patch, Checked);

fn fate_of(patch: &Patch, entry: &CaptureEntry) -> Fate {
    patch.fate(&mut Seek::default(), &identity_of(entry), &entry.extents)
}

fn apart(entries: &[CaptureEntry]) -> bool {
    let mut keys: Vec<_> = entries.iter().map(|entry| entry.key).collect();
    let mut slots: Vec<_> = entries.iter().map(CaptureEntry::slot).collect();
    let extents = entries.iter().flat_map(|entry| &entry.extents);
    let mut spans: Vec<_> = extents.map(|&bits| span(bits)).collect();
    keys.sort_unstable();
    slots.sort_unstable();
    spans.sort_unstable();
    keys.windows(2).all(|pair| pair[0] != pair[1])
        && slots.windows(2).all(|pair| pair[0] != pair[1])
        && spans.windows(2).all(|pair| pair[0].1 <= pair[1].0)
}

fn units(
    cut: u64,
    (layout, ancestry): (&Layout, &[Suffix]),
    read: &mut impl FnMut(u64, &mut [u8; UNIT_LEN]) -> bool,
) -> BTreeMap<u64, Option<Box<[u8; UNIT_LEN]>>> {
    let read = |lsn| {
        let mut unit = Box::new([0; UNIT_LEN]);
        let arrived = read(lsn, &mut unit);
        (lsn, arrived.then_some(unit))
    };
    let runs = replayed(ancestry, cut, layout);
    runs.flatten().map(read).collect()
}

fn kept(
    units: &BTreeMap<u64, Option<Box<[u8; UNIT_LEN]>>>,
) -> impl FnMut(u64, &mut [u8; UNIT_LEN]) -> bool + '_ {
    |lsn, into| match units.get(&lsn).and_then(Option::as_ref) {
        Some(unit) => {
            into.copy_from_slice(&unit[..]);
            true
        }
        None => false,
    }
}

pub fn alike(
    write: BlockWrite,
    reader: Reader,
    (layout, limits, places): (&Layout, &LoadLimits, Option<&ReadPlaces>),
    cut: u64,
    ancestry: &[Suffix],
    mut read: impl FnMut(u64, &mut [u8; UNIT_LEN]) -> bool,
) -> Result<Patched, LoadRefusal> {
    let bounds = (layout, limits);
    let units = units(cut, (layout, ancestry), &mut read);
    let probes = PROBES.with(std::cell::Cell::get);
    let today = oracle_patch(write, reader, bounds, cut, ancestry, kept(&units));
    PROBES.with(|count| count.set(probes));
    let bounds = (layout, limits, places);
    let fold = patch(write, reader, bounds, cut, ancestry, kept(&units));
    let ((today, listed, whole, ranges), (live, report, folded, checked)) = match (today, fold) {
        (Ok(today), Ok(fold)) => (today, fold),
        (today, fold) => {
            assert_eq!(today.map(drop), fold.map(drop), "the refusal");
            return Err(LoadRefusal::Limits);
        }
    };
    assert_eq!(live, today, "the live entries, in replay order");
    assert_eq!(report, listed.counted(), "the report");
    assert_eq!(checked, ranges, "the checked ranges");
    whole.covers(&folded);
    Ok((live, listed, folded, checked))
}

pub fn replay(
    reader: Reader,
    bounds: (&Layout, &LoadLimits),
    entries: Vec<CaptureEntry>,
    cut: u64,
    ancestry: &[Suffix],
    mut read: impl FnMut(u64, &mut [u8; UNIT_LEN]) -> bool,
) -> Result<SuffixLoad, LoadRefusal> {
    let units = units(cut, (bounds.0, ancestry), &mut read);
    let probes = PROBES.with(std::cell::Cell::get);
    let base = entries.clone();
    let load = oracle_replay(reader, bounds, entries, cut, ancestry, kept(&units));
    let fold = alike(
        BlockWrite::Atomic,
        reader,
        (bounds.0, bounds.1, None),
        cut,
        ancestry,
        kept(&units),
    );
    let after = PROBES.with(std::cell::Cell::get);
    PROBES.with(|count| count.set(probes + (after - probes) / 2));
    let (load, (live, _, patch, _)) = (load?, fold?);
    let ranged = ranged(bounds.1, reader.2)?;
    let base: Vec<_> = (base.into_iter())
        .filter(|entry| super::delta::shaped(entry) || super::delta::apart(entry))
        .filter(|entry| ranged(entry).is_ok())
        .collect();
    let blind = planted(Plant::SpanBlind);
    if apart(&base) && !blind {
        let kept = base
            .into_iter()
            .filter(|entry| fate_of(&patch, entry) == Fate::Kept);
        let whole: Vec<_> = kept.chain(live).collect();
        assert_eq!(
            whole, load.entries,
            "the table of the checkpoint and the suffix"
        );
    }
    Ok(load)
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
            && end_fits(&pricer, last, entry.tail);
        fits.then_some(()).ok_or(LoadCause::Limit)
    })
}

/// The result of a replay over the checkpoint's entries.
#[must_use]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SuffixLoad {
    /// The live entries, checkpoint order then replay order.
    pub entries: Vec<CaptureEntry>,
    pub report: Report,
}

impl SuffixLoad {
    pub fn installable(&self) -> bool {
        self.report.installable()
    }
}

/// Replays `ancestry` over `entries`, the named checkpoint's, from `cut`, as [`records`] reads it; the batch form of
/// [`patch`] and [`Patch::fate`]. Only checkpoint entries that pass both `shaped` and [`ranged`] reach [`records`].
pub fn oracle_replay(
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
        let shaped = super::delta::shaped(entry) || super::delta::apart(entry);
        !(shaped && ranged(entry).is_ok())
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
pub fn oracle_patch(
    write: BlockWrite,
    reader: (Crc32c, Shard, u64),
    (layout, limits): (&Layout, &LoadLimits),
    cut: u64,
    ancestry: &[Suffix],
    read: impl FnMut(u64, &mut [u8; UNIT_LEN]) -> bool,
) -> Result<(Vec<CaptureEntry>, Report, Patch, Checked), LoadRefusal> {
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
    let excluded = report.excluded.iter().copied().map(fields);
    let excluded = Bucketed::new(report.excluded.len(), excluded, |fields| &fields.0);
    let members: Vec<&CaptureEntry> = unexcluded.map(|(entry, _)| entry).collect();
    let keys = Bucketed::new(
        members.len(),
        members.iter().map(|entry| entry.key),
        |key| key,
    );
    let mut slots: Vec<u64> = members.iter().map(|entry| entry.slot() as u64).collect();
    let extents = members.iter().flat_map(|entry| &entry.extents);
    let packed = extents.map(|&bits| span(bits));
    let mut packed: Vec<u64> = packed
        .map(|(start, end)| start << 7 | (end - start))
        .collect();
    slots.sort_unstable();
    packed.sort_unstable();
    let patch = Patch::new(excluded, keys, slots, packed);
    let live = resolve(entries, fate, (&levels, &wide), &mut report);
    Ok((live, report, patch, checked))
}

/// The bytes a replay holds for one record that keeps an entry: its entry, its routed copy, its report identity, its
/// key run's identities and key, its key and slot sort words, its fate, its slot pair, its patch key and slot, its
/// key's filter word and the two ends of its key's bucket. The bound budgets twice the entry and routed-copy storage.
const RECORD: usize = 2 * (size_of::<CaptureEntry>() + size_of::<(CaptureEntry, u64)>())
    + 4 * size_of::<Identity>()
    + 2 * (size_of::<Key>() + size_of::<usize>())
    + 2 * size_of::<(usize, usize)>()
    + 4 * size_of::<u64>()
    + 1
    + (size_of::<u64>() + 8)
    + 2 * size_of::<usize>()
    + 64;
/// The bytes a replay holds for one extent of a kept entry: its locator, in its entry and then in its destination's
/// run, its span sort words, its overlap claim and its patch span. The bound budgets two filter words per extent.
const EXTENT: usize = 2 * size_of::<u64>()
    + 3 * size_of::<u64>()
    + size_of::<(u64, usize)>()
    + 2 * size_of::<(u64, u64)>()
    + 2 * (size_of::<u64>() + 8);
/// The bytes of one extent's locator in an INSERT body.
const LOCATOR: usize = size_of::<u64>();
/// `WIDE_EXTENT` counts bytes per extent for INSERTs with more than [`LoadLimits::extents`] extents: the locator in
/// the entry, the patch span and its two filter words, and one third of an overlap claim's size, rounded up to a
/// whole byte. [`wide_pairs`] holds claims in batches: for two or more wide entries, [`resolve`] requests
/// `(wide_extents / 3).max(1)` claim slots.
const WIDE_EXTENT: usize = size_of::<u64>()
    + 2 * size_of::<(u64, u64)>()
    + 2 * (size_of::<u64>() + 8)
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

type Records = (Vec<CaptureEntry>, Vec<usize>, Report, Checked, Vec<usize>);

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
    let mut load = Report::default();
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
                    Ok(Some(body)) => Record::decode(part.0.kind, &body)
                        .map(|record| (record, place_of(part.0.kind, &body))),
                    Ok(None) => continue,
                    Err(_) => None,
                };
                let Some((record, place)) = record else {
                    failed.get_or_insert((BlockHole::Content, false, Some(start)));
                    assembler.reset();
                    continue;
                };
                let payload = limits.payload_start..limits.payload_end;
                let (removed, inserted) = match record {
                    Record::Move(moved) => {
                        let outside = !payload.contains(&moved.to);
                        let hole = (BlockHole::Content, true, Some(start));
                        failed = failed.or(outside.then_some(hole));
                        continue;
                    }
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
                let outside = place.is_some_and(|place| !payload.contains(&place));
                let refused = (inserted.as_ref()).and_then(|entry| ranged(entry).err());
                if let Some(cause) = refused.or(outside.then_some(LoadCause::Limit)) {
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
    load: &mut Report,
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

pub type Reads = BTreeMap<u64, (u64, Vec<u8>)>;

pub fn judged(
    (blocks, report, checked): (&Reads, &Report, &[(u64, u64)]),
    (ancestry, cut, prefix): (&[Suffix], u64, &Layout),
) -> BTreeSet<u64> {
    let holes = report.damage.iter().chain(&report.tails);
    let holes = holes.filter(|hole| hole.cause != BlockHole::Unread);
    let ranges = checked.iter().flat_map(|&(from, at)| from..=at);
    let rested = (holes.map(|hole| hole.lsn))
        .chain(report.other.iter().copied())
        .chain(ranges);
    let holding = |lsn: u64| {
        let (&first, (count, bytes)) = blocks.range(..=lsn).next_back()?;
        let whole = bytes.len() / UNIT_LEN == *count as usize;
        (lsn - first < *count && whole).then_some(first)
    };
    let mut judged: BTreeSet<u64> = rested.filter_map(holding).collect();
    for tail in report.tails.iter().filter(|_| report.missed == 0) {
        let mut suffixes = replayed(ancestry, cut, prefix);
        let Some(suffix) = suffixes.find(|lsns| lsns.contains(&tail.lsn)) else {
            continue;
        };
        let behind = |&(&first, &(count, _)): &(&u64, &(u64, Vec<u8>))| {
            first.max(tail.lsn + 1) < suffix.end.min(first.saturating_add(count))
        };
        let later = blocks.range(..suffix.end).filter(behind);
        judged.extend(later.map(|(&first, _)| first));
    }
    // A suffix that holds a withheld entry takes a second read of each of its blocks.
    let withheld = (report.withheld_suffixes.iter())
        .filter_map(|&at| replayed(ancestry, cut, prefix).nth(at))
        .flatten();
    judged.extend(withheld.filter_map(holding));
    judged
}
