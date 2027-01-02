//! The client's durable watermark: per shard record and coverage page, the highest version and value the client
//! observed, per shard the checkpoint it adopted at its generation, and per shard record the checkpoint presence
//! it last observed.
//!
//! Versions, `(g, E)` and page fences only rise under the store contract, and the client raises the watermark to
//! every value it reads or commits, except the pages `Client::create_shard` creates, which the reconciler never
//! reads or writes again. A later result at a lower version, with a lower `(g, E)` or fence, or at an
//! equal version with a different one is evidence of a lost, rolled-back or doubly won write or of a stale read;
//! on a [`Regression`] the client refuses the result, withdraws and alarms.
//!
//! The watermark keeps each volume record's highest read or committed version in memory for the life of the open
//! client. A later result of that record below its mark is a [`Regression::Value`],
//! as for a shard record. The file holds the marks of shard records and pages: a log keeps, returns and compares
//! those, and a clone carries those. Each open starts with empty volume marks. The client's first read or commit
//! of a volume record sets that record's mark.
//!
//! PRESENCE-KEPT: the log holds, in each shard record's slot, the checkpoint presence the client last observed
//! for that record, so a client that reopens compares a result against what its predecessor last observed. An
//! observation that changes the presence counts as a raise of its mark, a mark's first observation at an
//! unchanged version included: the client writes the slot through [`WatermarkLog::raise`] before the result
//! returns, and a result that repeats the held version, value and presence writes nothing.
//!
//! The encoding this build writes, format 3, is a 128-byte header and a table of 128-byte slots. Each slot holds
//! one mark with its presence, or the free marker, and closes with a digest of its index and bytes; the marks fill
//! a prefix of the table.
//! [`FileLog`] raises a set of marks by rewriting their slots in place, then one data sync, and replaces the file
//! whole on a record, on a raise that brings two or more new marks, and when a new mark finds no free slot.
//! Outside a failed writeback and a write call that lands in part, either the path names the last file that a
//! reload or a record made durable, with each raise that succeeded since, and its bytes differ from that at most in
//! the slots of the one raise that was interrupted or failed, or the path names the previous file of a record whose
//! directory sync was unconfirmed; either way the file loads a watermark whose every mark is its value before or
//! after that raise or record. A slot at a multiple of 128 bytes lies inside one 512-byte sector of the file,
//! and the log relies on the device writing a sector atomically: NVMe specifies atomic writes in whole logical
//! blocks of at least 512 bytes. The log relies on writeback as well. Another process's sync or the kernel's own
//! writeback can send a cached block to the device ahead of the raise's sync, and a device that requires no stable
//! pages can read the block while a later call changes it. A raise therefore changes each 4,096-byte block of the
//! file by one write call, which holds the slots between the changed ones as the file holds them. The sync behind
//! each raise and each whole record leaves no writeback of the file running, and the log relies on the kernel making
//! one call's change of a cached block under the lock that the start of the block's writeback takes, so no writeback
//! reads a block while a raise changes it. Where a file system writes back in units larger than 4,096 bytes, as one
//! with a larger block does, two calls of one raise can change one unit: a crash can then leave a slot of the later
//! call half changed, and the load refuses the file on that slot's digest. The log takes one write call inside a
//! cached block as one change that lands whole. That fails where the process's limit on a file's size was lowered
//! into the file behind its open, which cuts the call short at the limit, and where the kernel takes the copy into
//! the cached block in two halves and lets writeback in between them. Either can leave a slot half written, and the
//! next load then refuses the file on that slot's digest. Under these premises a crash during a raise leaves each
//! written slot's previous or new bytes, and the one new mark a raise writes in place takes the next free slot, so
//! the marks still fill a prefix and the file loads each raised mark before or after the raise. A load refuses a
//! header or slot that fails its digest, a torn or zeroed slot included, and a mark after a free slot. The file
//! format carries its own format version, so the store records' format and the watermark's change independently.
//!
//! This build also reads format 2: a 64-byte header and 64-byte slots, each an entry and the digest of the index
//! and those 52 bytes, with no place for a presence. One decoder reads both, dispatched on the header's version,
//! and loads a format 2 file's marks with no presence. [`FileLog`]'s reload replaces a format 2 file whole with
//! its marks in format 3, each presence not observed, in a table of the source's slot count, so a conversion drops
//! no mark and refuses no file the other format's limit admits: both formats hold at most `MAX_SLOTS` slots. This
//! build writes no byte of format 2: a build that reads both formats and writes format 2 records a format 3 file
//! in that format at its open and drops each presence it held.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use super::{Key, Version};
use crate::bind::Mappings;
use crate::bind::record_step::{RecordStep, step};
use crate::failover::flip::cleared;
use crate::failover::records::{
    ATTEMPTS_MAX, CHECKPOINT, CodecError, NamedCheckpoint, Reader, ShardRecord, VolumeId, head,
    put_checkpoint, put_named,
};
use crate::net::ownership::{Shard, ShardGeneration};

/// The watermark entry a result fell below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Regression {
    /// The record's version or value fell below or reused its mark, the record of a held mark is absent, or a
    /// create or exact-version write of the record committed at a version other than the one it names.
    /// [`Watermark::observe`] returns this variant for a page value with a nonzero second word.
    Value(Key),
    /// At the adopted checkpoint's generation, `Checkpoint` flags an older checkpoint or a different checkpoint with
    /// the adopted checkpoint's `(session, capture)`. It flags an unnamed record at that generation if the cut is
    /// nonzero, the record has a suffix, or its `E` is at or below the capturing session's `E`. It also flags a record
    /// at the shard's marked version and `(g, E)` whose checkpoint presence differs from the presence this client
    /// last observed. If the last observed record named a checkpoint, `Checkpoint` flags an unnamed record of that
    /// generation above the mark that fails [`cleared`] for that checkpoint, or whose version increase over the mark
    /// is at most its increase in `attempts`. At the marked version and `(g, E)`, `Checkpoint` flags a record that
    /// names another checkpoint than the one last observed. Above the mark in the last observed record's generation,
    /// `Checkpoint` flags a checkpoint with an earlier `(session, capture)` than the one last observed, the same
    /// `(session, capture)` with another slot or unit count, and, after an unnamed record at a nonzero `E`, a
    /// checkpoint of a session below that record's `g·2^32 + 2E`.
    Checkpoint(Shard),
}

/// The format version this build writes.
pub(crate) const FORMAT: u16 = 3;
/// The format versions this build reads, low to high: format 2 and the one it writes. [`width`] gives each its
/// layout and no layout to a version outside them.
pub(crate) const READS: (u16, u16) = (2, 3);
/// The bytes in format 2's header and in each of its slots, which this build reads and does not write.
const SLOT: usize = 64;
/// The bytes in format 3's header and in each of its slots.
const WIDE: usize = 2 * SLOT;
/// The bytes in the header and in each slot of the format this build writes: the one length the encoder, a
/// slot's seal and an in-place raise's offsets take. It divides 512, so a slot at a multiple of it lies inside one
/// 512-byte sector.
const WRITTEN_SLOT: usize = match width(FORMAT) {
    Some(bytes) => bytes,
    None => panic!("the written format has a layout"),
};
/// An in-place raise changes each aligned block of this many bytes of the file by one write call.
const BLOCK: usize = 4096;
/// One entry: the key's kind, shard and page, the version, the value, the checkpoint after its flag and its
/// generation.
const ENTRY: usize = 1 + 4 + 2 + 8 + 8 + 4 + 1 + CHECKPOINT + 4;
/// A slot's last 12 bytes, in either format, which hold the leading bytes of the slot's SHA-256; a slot corrupted
/// at random matches its digest with probability `2^-96`.
const SLOT_DIGEST: usize = SLOT - ENTRY;
/// A written slot's bytes ahead of its digest: the entry, the presence and zeros.
const BODY: usize = WRITTEN_SLOT - SLOT_DIGEST;
/// The presence a format 3 slot holds behind its entry: the tag, the observation's generation, its attempts and
/// the checkpoint.
const PRESENCE: usize = 1 + 4 + 4 + CHECKPOINT;
/// The kind byte of a free slot, whose other entry bytes are zero.
const FREE: u8 = 0xFF;
/// The header's bytes before its SHA-256: the magic, the format version, the slot count and zeros.
const HEAD_BODY: usize = 32;
/// The fewest slots a record's encoding holds. A record's encoding holds at least twice as many slots as marks, so
/// after a whole replace at `m` marks, at least `m` new marks take free slots in place. A file a reload converted
/// keeps its source's slot count, which can be lower than twice its marks.
const MIN_SLOTS: usize = 64;
/// The most slots a file holds, in either format: the table of a format 2 file of 64 MiB. A table filled in place
/// holds that many marks, and a format 3 file of that table holds 128 MiB.
const MAX_SLOTS: usize = (64 << 20) / SLOT - 1;

/// The bytes of the header and of each slot in a file of format `version`, or `None` for a version this build does
/// not read: every version outside [`READS`], whatever an arm below would give it.
const fn width(version: u16) -> Option<usize> {
    if version < READS.0 || READS.1 < version {
        return None;
    }
    match version {
        2 => Some(SLOT),
        3 => Some(WIDE),
        _ => None,
    }
}

// The row a build declares to the rollout gate is built from `READS` and `FORMAT`, and the decoder reads the
// versions `width` gives a layout, none of them outside `READS`. Each version of `READS` has a slot length the
// decoder's dispatch has an arm for, and the written version lies among them. A written slot has room for an
// entry and the presence behind it, and lies inside one 512-byte sector at each of its offsets.
const _: () = {
    let (low, high) = READS;
    assert!(low <= FORMAT && FORMAT <= high);
    let mut version = low;
    while version <= high {
        assert!(matches!(width(version), Some(SLOT | WIDE)));
        version += 1;
    }
    assert!(ENTRY + PRESENCE <= BODY && 512 % WRITTEN_SLOT == 0);
};

/// A record's value as the watermark orders it: `(g, E)` for a shard record, `(fence, 0)` for a page.
pub(super) type Value = (u64, u32);

/// The record a watermark entry is for: a shard record or a coverage page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Entry {
    Shard(Shard),
    Page(Shard, u16),
}

impl Entry {
    /// The entry of `key`, or `None` for a volume record, a standby census or a replacement receipt, which have
    /// none.
    fn of(key: Key) -> Option<Self> {
        match key {
            Key::Shard(shard) => Some(Self::Shard(shard)),
            Key::Page(shard, page) => Some(Self::Page(shard, page)),
            Key::Volume(_) | Key::Standbys(_) | Key::Replacement(_) => None,
        }
    }

    fn holds(self, (first, second): Value) -> bool {
        match self {
            Self::Shard(_) => ShardGeneration::new(first).is_some() && second <= ATTEMPTS_MAX,
            Self::Page(..) => second == 0,
        }
    }
}

/// A record's highest version and value, for a shard record the checkpoint adopted at its generation, and the
/// checkpoint presence the client last observed for it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    version: Version,
    value: Value,
    adopted: Option<(ShardGeneration, NamedCheckpoint)>,
    seen: Presence,
}

impl Mark {
    fn order(&self) -> Option<(u64, u64, u32)> {
        let (generation, named) = self.adopted?;
        Some((generation.get(), named.session, named.capture))
    }

    fn agrees(&self, other: &Self) -> bool {
        let versions = self.version.cmp(&other.version);
        let values = self.value.cmp(&other.value);
        (versions == values || (versions.is_ne() && values.is_eq()))
            && (self.order() != other.order() || self.adopted == other.adopted)
    }
}

/// The highest store values one host observed or adopted, with the checkpoint presence it last observed for each
/// shard record. Two watermarks are equal where their marks and those presences are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Watermark {
    marks: BTreeMap<Entry, Mark>,
    /// The highest version of each volume record the client has read or committed since opening.
    volumes: Volumes,
}

/// The volume marks of one open client, keyed by volume.
#[derive(Debug, Default)]
struct Volumes(BTreeMap<VolumeId, Version>);

/// A clone of `Volumes` is empty, so a watermark that a log keeps or returns carries the durable marks alone.
impl Clone for Volumes {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// Every two `Volumes` values are equal, so [`Watermark`] equality compares the durable marks alone.
impl PartialEq for Volumes {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Volumes {}

/// The checkpoint presence the client last observed for a shard record, or none: a mark the client has not
/// observed since its log was written in a format that holds no presence. The log holds it in the mark's slot, so
/// a client that reopens compares what its predecessor last observed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Presence(Option<Seen>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Named(ShardGeneration, NamedCheckpoint),
    Unnamed(ShardGeneration, u32),
}

/// Host-local durable storage for the watermark. One client process writes a log.
pub trait WatermarkLog {
    /// The recorded watermark.
    ///
    /// # Errors
    ///
    /// `NotFound` when the log holds no watermark, `InvalidData` for a record that does not decode, or the read's
    /// I/O error. A host records [`Watermark::default`] before its first client opens, and only then; a later
    /// `NotFound` is a lost log.
    fn load(&self) -> io::Result<Watermark>;

    /// Makes `mark` durable, replacing the previous record whole; the client adopts nothing until this returns.
    ///
    /// # Errors
    ///
    /// The I/O error of the first failed step. A failure before the record is replaced leaves the previous record;
    /// a failure after it leaves the new record in place, its durability unconfirmed. The client withdraws on
    /// either. A [`FileLog`] also refuses a record whose file its name does not link at its look behind the
    /// replacement's directory sync, with the errors [`FileLog::record`] states: `NotFound` where the name links
    /// another file or nothing, as after another writer renamed a file over the name or removed it, where the
    /// path holds that other file or names nothing and a load of the path reads none of this record. The client
    /// withdraws on that refusal too.
    ///
    /// The first two sentences hold for a log that one writer changes. Where another writer changed what the
    /// log's name links, the name can hold a third file, neither the previous record nor the new one, or none:
    /// behind a [`FileLog`]'s refusal for a lost name, and behind a failure that returns ahead of that look, as
    /// a directory sync that failed. A file another writer put at the name can load, with marks below those
    /// the client acknowledged, so behind such a failure a log that loads is no proof of repair, and a client
    /// that opens over it checks its results against that file's marks.
    fn record(&mut self, mark: &Watermark) -> io::Result<()>;

    /// Makes `mark` durable with one log write; the client adopts nothing until this returns. The caller guarantees
    /// that `mark` differs from the watermark this log last made durable only in the marks of `keys`. [`FileLog`]
    /// writes those marks in place with one data sync when the log holds an open file, `mark` contains every raised
    /// entry, and the raise introduces at most one new mark with a free slot available for it; otherwise, [`FileLog`]
    /// records `mark` whole.
    ///
    /// # Errors
    ///
    /// The I/O error of the first failed step, as for [`WatermarkLog::record`]: the log holds the previous
    /// watermark, the new one with its durability unconfirmed, or, after an in-place write, each raised mark's
    /// previous or new value. Two logs can hold none of these: one whose file another writer changed, and one whose
    /// in-place write call landed in part, whose next load can refuse the file. The client withdraws on any error.
    /// A third is a log whose name another writer gave to another file or removed, as
    /// [`WatermarkLog::record`] states. A [`FileLog`] that refused a record, a seed or a reload for a lost name
    /// refuses each later raise with `NotFound` and writes nothing, until a reload or a seed that succeeds, or a
    /// new log.
    fn raise(&mut self, mark: &Watermark, keys: &[Key]) -> io::Result<()> {
        let _ = keys;
        self.record(mark)
    }

    /// `reload` makes the loaded watermark durable before returning successfully, including after a record whose
    /// directory sync was unconfirmed or a raise whose sync did not return.
    ///
    /// That holds where no sync reported a failed writeback. Behind a sync of the log's file or of its directory
    /// that returned an error, a `reload` that returns successfully is no proof of repair: a file system can
    /// report a failed writeback once and answer the next sync with success while the bytes or the directory
    /// entry are still off the device.
    /// Behind a crash the path can name an earlier file, or none, and the reload acts on the file
    /// it finds: it converts one of the other format and refuses an absent one `NotFound`. The failure is held
    /// by the process that saw it alone, whose client stays withdrawn: no opener carries it across a restart,
    /// so a later process's successful reload says nothing of it. A caller that saw a sync fail does not take
    /// a later successful reload for the log's repair.
    ///
    /// The default loads the watermark and records it whole. A log that wraps a [`FileLog`] forwards this call to
    /// it: a load and a record do not require that the file the load decoded is still the one file the name
    /// links when the record publishes, and they do not make that publication depend on that file. The record
    /// holds its own output to the name. A load and a record also lay the marks of
    /// a file of the other format the build reads out in a table of twice their number, which the marks of a table
    /// filled past half do not fit.
    ///
    /// # Errors
    ///
    /// The load's error, as for [`WatermarkLog::load`], then the error of the first failed step that makes the
    /// loaded bytes durable, which leaves the loaded watermark in place with its durability unconfirmed.
    fn reload(&mut self) -> io::Result<Watermark> {
        let mark = self.load()?;
        self.record(&mark)?;
        Ok(mark)
    }
}

impl Watermark {
    /// Checks a result of `key` at `version` holding `value` and raises the mark to it, returning whether the mark
    /// changed. The durable marks cover shard records and pages; [`Watermark::observe_volume`] checks a volume
    /// record, and a result of any other key passes with `Ok(false)`.
    pub(super) fn observe(&mut self, key: Key, at: (Version, Value)) -> Result<bool, Regression> {
        let Some(entry) = Entry::of(key) else {
            return Ok(false);
        };
        if !entry.holds(at.1) {
            return Err(Regression::Value(key));
        }
        self.check(key, at)?;
        let (version, value) = at;
        let held = self.marks.get(&entry);
        let mark = Mark {
            version,
            value,
            adopted: held.and_then(|held| held.adopted),
            seen: Presence(held.and_then(|held| held.seen.0)),
        };
        let raised = held != Some(&mark);
        self.marks.insert(entry, mark);
        Ok(raised)
    }

    /// Refuses a result of `key` at `version` holding `value` that falls below the mark, or that holds the mark's
    /// version with another value, and leaves the mark as it is.
    pub(super) fn check(&self, key: Key, at: (Version, Value)) -> Result<(), Regression> {
        let (version, value) = at;
        let held = Entry::of(key).and_then(|entry| self.marks.get(&entry));
        let regressed = held.is_some_and(|held| {
            let reused = version == held.version && value != held.value;
            version < held.version || value < held.value || reused
        });
        (!regressed).then_some(()).ok_or(Regression::Value(key))
    }

    /// Refuses a result of `volume`'s record at a `version` below the highest version this watermark observed for
    /// that record, and sets the volume's mark to `version` otherwise. A result at the marked version passes with
    /// any bytes.
    pub(super) fn observe_volume(
        &mut self,
        volume: VolumeId,
        version: Version,
    ) -> Result<(), Regression> {
        let held = self.volumes.0.entry(volume).or_insert(version);
        if version < *held {
            return Err(Regression::Value(Key::Volume(volume)));
        }
        *held = version;
        Ok(())
    }

    pub(super) fn without_volume_marks(self) -> Self {
        Self {
            volumes: Volumes::default(),
            ..self
        }
    }

    pub(super) fn reuses(&self, key: &Key, version: Version) -> bool {
        let held = match key {
            Key::Volume(volume) => self.volumes.0.get(volume).copied(),
            key => self.held(key),
        };
        held.is_some_and(|held| version <= held)
    }

    /// Refuses an absent record of `key` when the watermark holds a mark for it: shard records and pages are never
    /// deleted, so the record's absence is a lost or rolled-back write.
    pub(super) fn absent(&self, key: Key) -> Result<(), Regression> {
        let held = Entry::of(key).is_some_and(|entry| self.marks.contains_key(&entry));
        (!held).then_some(()).ok_or(Regression::Value(key))
    }

    /// Refuses `record` at the generation of the checkpoint adopted for its shard when it names an earlier
    /// `(session, capture)` than the adopted checkpoint, or the same `(session, capture)` with another slot or unit
    /// count. A record that [`cleared`] admits as the adopted checkpoint's clear passes.
    pub(super) fn check_checkpoint(&self, record: &ShardRecord) -> Result<(), Regression> {
        let adopted = self
            .marks
            .get(&Entry::Shard(record.shard))
            .and_then(|mark| mark.adopted);
        let Some((generation, ck)) = adopted else {
            return Ok(());
        };
        let (named, identity) = (
            record.checkpoint.map(|n| (n.session, n.capture)),
            Some((ck.session, ck.capture)),
        );
        let renamed = named == identity && record.checkpoint != Some(ck);
        let regressed = (named < identity || renamed) && !cleared(&ck, record);
        match generation == record.generation && regressed {
            true => Err(Regression::Checkpoint(record.shard)),
            false => Ok(()),
        }
    }

    pub(super) fn check_presence(
        &self,
        record: &ShardRecord,
        version: Version,
    ) -> Result<(), Regression> {
        #[cfg(test)]
        if crate::failover::flip::plant::planted(
            crate::failover::flip::plant::Break::IgnoresPresence,
        ) {
            return Ok(());
        }
        let at = (version, (record.generation.get(), record.attempts));
        let held = self.marks.get(&Entry::Shard(record.shard));
        let marked = held.is_some_and(|held| (held.version, held.value) == at);
        let above = held.is_some_and(|held| held.version < version && held.value <= at.1);
        let Some(seen) = held.and_then(|held| held.seen.0) else {
            return Ok(());
        };
        let named = match seen {
            Seen::Named(_, named) => Some(named),
            Seen::Unnamed(..) => None,
        };
        // One version holds one record, so a record at the marked version and `(g, E)` names the observed checkpoint.
        let conflicts = marked && named != record.checkpoint;
        // Within one generation, each commit increments the version once and raises `attempts` by at most one, and
        // the commit that clears a checkpoint leaves `attempts` unchanged. The version increase from a named record
        // to its clear therefore exceeds the increase in `attempts`.
        let stepped = held.is_some_and(|held| {
            let gained = record.attempts.saturating_sub(held.value.1);
            version.get().saturating_sub(held.version.get()) > u64::from(gained)
        });
        // If the last observed record named a checkpoint, an unnamed record above the mark in the same generation
        // must satisfy `cleared` for that checkpoint.
        let erased = above
            && record.checkpoint.is_none()
            && matches!(seen, Seen::Named(generation, named)
                if generation == record.generation && !(stepped && cleared(&named, record)));
        let regressed = above
            && record.checkpoint.is_some_and(|next| {
                let base = record.generation.get() << 32;
                match seen {
                    Seen::Named(generation, last) if generation == record.generation => {
                        let (next_id, last_id) =
                            ((next.session, next.capture), (last.session, last.capture));
                        next_id < last_id || (next_id == last_id && next != last)
                    }
                    Seen::Named(generation, _) => {
                        generation < record.generation && next.session < base
                    }
                    Seen::Unnamed(generation, attempts) => {
                        let floor =
                            (generation.get() << 32).saturating_add(2 * u64::from(attempts));
                        generation <= record.generation && next.session < floor.max(base)
                    }
                }
            });
        let hurried = above
            && record.checkpoint.is_some()
            && match seen {
                Seen::Named(generation, last) if generation == record.generation => {
                    record.checkpoint != Some(last) && !stepped
                }
                Seen::Unnamed(generation, _) if generation == record.generation => !stepped,
                Seen::Named(generation, _) | Seen::Unnamed(generation, _) => {
                    let gain = held.map(|held| version.get().saturating_sub(held.version.get()));
                    generation < record.generation && gain <= Some(1)
                }
            };
        match conflicts || erased || regressed || hurried {
            true => Err(Regression::Checkpoint(record.shard)),
            false => Ok(()),
        }
    }

    /// Notes `record`'s checkpoint presence as the one last observed for its shard, and returns whether it differs
    /// from the presence the mark held, a mark's first observation included. The caller counts a changed presence
    /// as a raise of the mark, so the log holds it before the result returns.
    pub(super) fn note_presence(&mut self, record: &ShardRecord) -> bool {
        let seen = match record.checkpoint {
            Some(named) => Seen::Named(record.generation, named),
            None => Seen::Unnamed(record.generation, record.attempts),
        };
        let Some(mark) = self.marks.get_mut(&Entry::Shard(record.shard)) else {
            return false;
        };
        let noted = Presence(Some(seen));
        let changed = mark.seen != noted;
        mark.seen = noted;
        changed
    }

    /// Records the checkpoint `record` names as adopted at its generation, where the shard's mark holds that
    /// generation or a later one.
    pub(super) fn adopt_checkpoint(&mut self, record: &ShardRecord) {
        let Some(mark) = self.marks.get_mut(&Entry::Shard(record.shard)) else {
            return;
        };
        #[cfg(test)]
        if crate::failover::flip::plant::planted(crate::failover::flip::plant::Break::ErasesAdopted)
            && record.checkpoint.is_none()
        {
            mark.adopted = None;
        }
        if let Some(named) = record.checkpoint
            && record.generation.get() <= mark.value.0
        {
            mark.adopted = Some((record.generation, named));
        }
    }

    /// `adopt` preserves or raises each mark field independently for the selected `keys`.
    #[cfg(any(test, feature = "measure", kestrike_lab))]
    pub(crate) fn adopt(&mut self, from: &Self, keys: &[Key]) -> bool {
        let entries = keys.iter().copied().filter_map(Entry::of);
        let raised = entries.filter_map(|entry| Some((entry, from.marks.get(&entry)?)));
        let agrees = |(entry, mark): (Entry, &Mark)| {
            (self.marks.get(&entry)).is_none_or(|held| held.agrees(mark))
        };
        if !raised.clone().all(agrees) {
            return false;
        }
        raised.for_each(|(entry, mark)| self.merge(entry, mark));
        true
    }

    pub(crate) fn covers(&self, other: &Self) -> bool {
        (other.marks.iter()).all(|(entry, mark)| {
            (self.marks.get(entry)).is_some_and(|held| {
                held.agrees(mark) && held.version >= mark.version && held.order() >= mark.order()
            })
        })
    }

    #[cfg(any(test, feature = "measure", kestrike_lab))]
    fn merge(&mut self, entry: Entry, mark: &Mark) {
        let held = self.marks.entry(entry).or_insert_with(|| mark.clone());
        // `seen` records the presence observed at `version`. The incoming observation wins ties.
        if mark.version >= held.version {
            held.seen = mark.seen.clone();
        }
        held.version = held.version.max(mark.version);
        held.value = held.value.max(mark.value);
        if held.order() < mark.order() {
            held.adopted = mark.adopted;
        }
    }

    /// The version the watermark holds for `key`.
    pub(super) fn held(&self, key: &Key) -> Option<Version> {
        let entry = Entry::of(*key)?;
        self.marks.get(&entry).map(|mark| mark.version)
    }

    /// The `(version, (g, E))` the watermark holds for `shard`.
    pub(crate) fn shard_mark(&self, shard: Shard) -> Option<(Version, Value)> {
        self.marks
            .get(&Entry::Shard(shard))
            .map(|mark| (mark.version, mark.value))
    }

    /// This watermark with each presence not observed: its marks as a format 2 file holds them, and as the
    /// reload of one records them.
    #[cfg(test)]
    pub(crate) fn unobserved(&self) -> Self {
        let mut bare = self.clone();
        for mark in bare.marks.values_mut() {
            mark.seen = Presence::default();
        }
        bare
    }

    /// The header, then the slots, in format 3. The header is magic `WMRK`, format version `u16` and the slot
    /// count `u32`, zeros to byte 32, the SHA-256 of those 32 bytes and 64 zero bytes. The slots hold each mark in
    /// key order, one per slot, then free slots: twice the marks and at least `MIN_SLOTS` in all, and no more than
    /// `MAX_SLOTS`, the most a file holds, so more than half that many marks leave fewer free slots than marks. A
    /// slot is 116 bytes, its entry and the presence behind it or the free marker `FREE`, zero-padded, followed by
    /// the leading `SLOT_DIGEST` bytes of the SHA-256 of its index `u32` and those 116 bytes. An entry is the key's
    /// kind (0 shard, 1 page), shard `u32` and page `u16` (zero for a shard), the version `u64`, the value
    /// `(u64, u32)`, the adopted checkpoint after its flag, and its generation `u32` (zero when absent). The
    /// presence is the bytes [`observation`] reads. All integers are big-endian.
    ///
    /// # Errors
    ///
    /// `Length`, before anything is laid out, for more than `MAX_SLOTS` marks: no file holds them, and
    /// [`Watermark::decode`] refuses a longer table.
    pub fn encode(&self) -> Result<Vec<u8>, CodecError> {
        if self.marks.len() > MAX_SLOTS {
            return Err(CodecError::Length);
        }
        Ok(self.encoded(self.doubled().min(MAX_SLOTS)))
    }

    /// The slots a whole record gives the marks: twice their number and at least `MIN_SLOTS`. A record refuses a
    /// table of more than `MAX_SLOTS` slots, where [`Watermark::encode`] holds the table to that many.
    fn doubled(&self) -> usize {
        (2 * self.marks.len()).max(MIN_SLOTS)
    }

    /// The encoding of [`Watermark::encode`] over a table of `slots` slots. A reload that converts a file keeps the
    /// source's slot count through this, so a table an in-place raise filled past half converts whole.
    ///
    /// # Panics
    ///
    /// If `slots` is below the number of marks, since each mark takes a slot of its own. An encoding passes the
    /// lesser of [`Watermark::doubled`] and `MAX_SLOTS` for no more marks than that, a record
    /// [`Watermark::doubled`], and a converting reload the slot count of the file it decoded the marks from.
    fn encoded(&self, slots: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(WRITTEN_SLOT * (1 + slots));
        for part in self.laid(slots) {
            out.extend_from_slice(&part);
        }
        out
    }

    /// The iterator yields the header followed by the `slots` table slots in file order.
    ///
    /// # Panics
    ///
    /// `laid` panics when `slots` is below the number of marks, since each mark takes a slot of its own.
    fn laid(&self, slots: usize) -> impl Iterator<Item = [u8; WRITTEN_SLOT]> + '_ {
        let marks = self.marks.len();
        assert!(slots >= marks, "{slots} slots for {marks} marks");
        let mut body = head(b"WMRK", FORMAT, HEAD_BODY);
        body.extend((slots as u32).to_be_bytes());
        body.resize(HEAD_BODY, 0);
        let mut header = [0; WRITTEN_SLOT];
        header[..HEAD_BODY].copy_from_slice(&body);
        header[HEAD_BODY..SLOT].copy_from_slice(&Sha256::digest(&body));
        let marked =
            (self.marks.iter().enumerate()).map(|(index, (entry, mark))| slot(index, *entry, mark));
        let free = (marks..slots).map(|index| sealed(index, [FREE]));
        std::iter::once(header).chain(marked).chain(free)
    }

    /// `encodes` returns whether `bytes` equal [`Watermark::encoded`] over `slots` slots. It compares `bytes`
    /// with that encoding by generating one slot at a time.
    fn encodes(&self, slots: usize, bytes: &[u8]) -> bool {
        slots >= self.marks.len()
            && bytes.len() == WRITTEN_SLOT * (1 + slots)
            && (bytes
                .as_chunks::<WRITTEN_SLOT>()
                .0
                .iter()
                .zip(self.laid(slots)))
            .all(|(held, laid)| *held == laid)
    }

    /// Decodes a watermark file of either format this build reads, with its marks in any slot order: format 3 as
    /// [`Watermark::encode`] writes it and [`FileLog`]'s in-place raises rewrite it, whose header holds 64 zero
    /// bytes behind format 2's and whose 128-byte slot holds, behind format 2's entry, a tag at the
    /// slot's byte 52 (0 not observed, 1 observed and unnamed, 2 observed and named), the observation's generation
    /// `u32` at bytes 53 to 56, its attempts `u32` at bytes 57 to 60, set where unnamed, the 20 checkpoint bytes at
    /// bytes 61 to 80, set where named, zeros to byte 116 and the digest of the index and those 116 bytes; and
    /// format 2, a 64-byte header and 64-byte slots of an entry and its digest. Each
    /// field has that one place whatever the tag, and a field the tag does not use is zero. A format 3 file's
    /// marks decode with the presence their slots hold, and a format 2 file's with none.
    ///
    /// # Errors
    ///
    /// - [`CodecError::Checksum`] for a header or slot whose digest does not match its bytes and index, a torn,
    ///   zeroed or moved slot included. The header's digest is checked before any header field is read.
    /// - `Length` for input shorter than its format's header, a header that declares fewer than `MIN_SLOTS` slots or
    ///   more than `MAX_SLOTS`, or input other than the header's slot count of whole slots.
    /// - `Magic` for a header of another magic, and `Version` for a format version other than 2 and 3.
    /// - `Flag` for nonzero header padding, a mark after a free slot, a free slot with nonzero bytes, a kind or flag
    ///   byte outside its values, a shard entry with a nonzero page, or nonzero bytes of an absent part; in format
    ///   3 also for a tag outside its values, a nonzero byte between the presence and the digest, a nonzero field
    ///   its tag does not use, and an observation in a page's slot.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        Self::decode_slots(bytes).map(|(mark, ..)| mark)
    }

    /// `FILE_MAX` exposes the watermark load limit in bytes.
    pub const FILE_MAX: u64 = LOAD_LIMIT;

    /// `listed` returns a format-version and mark-count header followed by one line per mark.
    ///
    /// # Errors
    ///
    /// `listed` accepts the same inputs as [`Watermark::decode`].
    pub fn listed(bytes: &[u8]) -> io::Result<Vec<String>> {
        let (Self { marks, .. }, _, _, format) =
            Self::decode_slots(bytes).map_err(|_| undecoded(bytes))?;
        let head = format!("format {format}, marks: {}", marks.len());
        let lines = marks.iter().map(|(entry, mark)| {
            let (version, (first, second)) = (mark.version.get(), mark.value);
            let adopted = mark.adopted.map_or_else(String::new, |(generation, named)| {
                let NamedCheckpoint {
                    slot,
                    session,
                    capture,
                    units,
                } = named;
                format!(
                    ", adopted checkpoint of generation {}: slot {slot} session {session} capture {capture} \
                     units {units}",
                    generation.get()
                )
            });
            match *entry {
                Entry::Shard(shard) => format!(
                    "shard {}: version {version}, (g, E) = ({first}, {second}){adopted}",
                    shard.get()
                ),
                Entry::Page(shard, page) => format!(
                    "page {}#{page}: version {version}, fence {first}",
                    shard.get()
                ),
            }
        });
        Ok(std::iter::once(head).chain(lines).collect())
    }

    /// Decodes as [`Watermark::decode`] does, and also returns the slot count, the file's format version and, for a
    /// file of [`FORMAT`], the format this build writes in place, each mark's slot index; for a file of another
    /// version it returns no index. A [`FileLog`] reload of a [`FORMAT`] file keeps the indices and the slot count
    /// for in-place raises. A reload of a file of another version converts it: it keeps the slot count alone and
    /// takes the indices of the file it records, whose marks lie in key order.
    fn decode_slots(
        bytes: &[u8],
    ) -> Result<(Self, BTreeMap<Entry, usize>, usize, u16), CodecError> {
        Self::decode_indexed(bytes, false)
    }

    /// Decodes as [`Watermark::decode_slots`] does and returns each mark's slot index for a file of every format
    /// this build reads. [`FileLog`]'s sweep reads a staged file's slot order from the indices, whichever build
    /// staged the file.
    fn decode_staged(
        bytes: &[u8],
    ) -> Result<(Self, BTreeMap<Entry, usize>, usize, u16), CodecError> {
        Self::decode_indexed(bytes, true)
    }

    /// The map holds each mark's slot index when the file's version is [`FORMAT`] or `every` is true, and is
    /// empty otherwise.
    fn decode_indexed(
        bytes: &[u8],
        every: bool,
    ) -> Result<(Self, BTreeMap<Entry, usize>, usize, u16), CodecError> {
        let (version, r, rest) = Self::stated(bytes)?;
        // Each format's table is read at its own slot length, fixed at compile time, so the slot loop's splits,
        // digest input and zero checks run over constant lengths. Each length arm is a format this build reads,
        // and the decoder rejects a header version outside `READS`. A reload reads the slot indices of a
        // `FORMAT` file, which it rewrites in place, and the sweep reads the indices of a stage of each format.
        let indexed = every || version == FORMAT;
        let (mark, indices, count) = match width(version) {
            Some(SLOT) => Self::table::<SLOT>(r, rest, indexed)?,
            Some(WIDE) => Self::table::<WIDE>(r, rest, indexed)?,
            _ => return Err(CodecError::Version),
        };
        Ok((mark, indices, count, version))
    }

    /// `stated` returns the header version, a `Reader` positioned just past the version, and `&bytes[SLOT..]`.
    /// `stated` verifies the header body's SHA-256 digest before checking `WMRK`.
    ///
    /// # Errors
    ///
    /// `stated` returns `Length` when `bytes.len() < SLOT`, `Checksum` when the stored digest differs from
    /// SHA-256 of the body, and `Magic` when the digest matches but the body's first four bytes differ from
    /// `WMRK`.
    fn stated(bytes: &[u8]) -> Result<(u16, Reader<'_>, &[u8]), CodecError> {
        let (header, rest) = bytes.split_at_checked(SLOT).ok_or(CodecError::Length)?;
        let (body, digest) = header.split_at(HEAD_BODY);
        if Sha256::digest(body).as_slice() != digest {
            return Err(CodecError::Checksum);
        }
        let mut r = Reader(body);
        if &r.take::<4>()? != b"WMRK" {
            return Err(CodecError::Magic);
        }
        let version = r.u16()?;
        Ok((version, r, rest))
    }

    /// The marks, the slot count and, with `indexed`, each mark's slot index of a file whose header and slots hold
    /// `N` bytes each, from `r`, the header's body behind its version, and `rest`, the file behind the header's
    /// first `SLOT` bytes: the header's remaining `N - SLOT` bytes, which are zero, and then the slots. Without
    /// `indexed` the map of indices is empty; the marks' own map refuses two slots of one key either way.
    fn table<const N: usize>(
        mut r: Reader<'_>,
        rest: &[u8],
        indexed: bool,
    ) -> Result<(Self, BTreeMap<Entry, usize>, usize), CodecError> {
        let count = r.u32()? as usize;
        if r.0.iter().any(|&byte| byte != 0) {
            return Err(CodecError::Flag);
        }
        let (padding, slots) = rest.split_at_checked(N - SLOT).ok_or(CodecError::Length)?;
        if padding.iter().any(|&byte| byte != 0) {
            return Err(CodecError::Flag);
        }
        let (slots, cut) = slots.as_chunks::<N>();
        if !(MIN_SLOTS..=MAX_SLOTS).contains(&count) || slots.len() != count || !cut.is_empty() {
            return Err(CodecError::Length);
        }
        let mut mark = Self::default();
        let mut indices = BTreeMap::new();
        let mut free = false;
        for (index, bytes) in slots.iter().enumerate() {
            match read_slot(index, bytes)? {
                None => free = true,
                Some(_) if free => return Err(CodecError::Flag),
                Some((entry, mut held)) => {
                    match indexed {
                        true => drop(indices.insert(entry, index)),
                        false => held.seen = Presence::default(),
                    }
                    if mark.marks.insert(entry, held).is_some() {
                        return Err(CodecError::Field);
                    }
                }
            }
        }
        if mark.marks.is_empty() && count > MIN_SLOTS {
            return Err(CodecError::Length);
        }
        Ok((mark, indices, count))
    }
}

/// The longest watermark file a [`FileLog`] loads: a format 3 file of `MAX_SLOTS` slots, 128 MiB. A format 2 file
/// of that table holds 64 MiB, room in either format for every mark of hundreds of thousands of records.
pub(crate) const LOAD_LIMIT: u64 = (WIDE * (1 + MAX_SLOTS)) as u64;

/// The slot holding `entry`'s `mark` at `index`: the entry, then the presence the mark holds, as [`observed`]
/// lays it out.
fn slot(index: usize, entry: Entry, mark: &Mark) -> [u8; WRITTEN_SLOT] {
    let (kind, shard, page) = match entry {
        Entry::Shard(shard) => (0, shard, 0),
        Entry::Page(shard, page) => (1, shard, page),
    };
    debug_assert!(kind == 0 || mark.value.1 == 0, "a page mark's second word");
    debug_assert!(kind == 0 || mark.seen.0.is_none(), "a page mark's presence");
    let mut out = Vec::with_capacity(ENTRY + PRESENCE);
    out.push(kind);
    out.extend(shard.get().to_be_bytes());
    out.extend(page.to_be_bytes());
    out.extend(mark.version.get().to_be_bytes());
    out.extend(mark.value.0.to_be_bytes());
    out.extend(mark.value.1.to_be_bytes());
    let (generation, named) = mark.adopted.unzip();
    put_checkpoint(&mut out, named);
    out.extend((generation.map_or(0, |g| g.get()) as u32).to_be_bytes());
    observed(&mut out, mark.seen.0);
    sealed(index, out)
}

/// Appends the presence `seen` as a format 3 slot holds it behind its entry, the bytes [`observation`] reads: the
/// tag, the observation's generation, its attempts where unnamed and the checkpoint where named, with zeros in
/// the field the tag does not use. Nothing of it comes from the mark's value.
fn observed(out: &mut Vec<u8>, seen: Option<Seen>) {
    let (tag, generation, attempts, named) = match seen {
        None => (0, 0, 0, NamedCheckpoint::default()),
        Some(Seen::Unnamed(generation, attempts)) => {
            (1, generation.get(), attempts, NamedCheckpoint::default())
        }
        Some(Seen::Named(generation, named)) => (2, generation.get(), 0, named),
    };
    out.push(tag);
    out.extend((generation as u32).to_be_bytes());
    out.extend(attempts.to_be_bytes());
    put_named(out, named);
}

/// The slot at `index` holding `body`, at most a slot's bytes ahead of its digest, zero-padded to them and closed
/// by the leading bytes of the SHA-256 of the index and those bytes. The digest binds the slot to its index, so a
/// slot copied to another index fails its check.
fn sealed(index: usize, body: impl AsRef<[u8]>) -> [u8; WRITTEN_SLOT] {
    let mut slot = [0; WRITTEN_SLOT];
    let body = body.as_ref();
    slot[..body.len()].copy_from_slice(body);
    let digest = slot_digest(index, &slot[..BODY]);
    slot[BODY..].copy_from_slice(&digest);
    slot
}

fn slot_digest(index: usize, entry: &[u8]) -> [u8; SLOT_DIGEST] {
    let digest = Sha256::new()
        .chain_update((index as u32).to_be_bytes())
        .chain_update(entry)
        .finalize();
    let mut out = [0; SLOT_DIGEST];
    out.copy_from_slice(&digest[..SLOT_DIGEST]);
    out
}

/// The entry and mark the slot at `index` holds, or `None` for a free slot, after its digest and every field are
/// checked. `bytes` is a slot of either format, of `N` bytes: its last `SLOT_DIGEST` bytes are the digest of the
/// index and the bytes before them, an entry and, in format 3, the presence behind it.
fn read_slot<const N: usize>(
    index: usize,
    bytes: &[u8; N],
) -> Result<Option<(Entry, Mark)>, CodecError> {
    let (body, digest) = bytes.split_at(N - SLOT_DIGEST);
    if slot_digest(index, body) != digest {
        return Err(CodecError::Checksum);
    }
    if body[0] == FREE {
        let zeroed = body[1..].iter().all(|&byte| byte == 0);
        return zeroed.then_some(None).ok_or(CodecError::Flag);
    }
    let (body, observed) = body.split_at(ENTRY);
    let mut r = Reader(body);
    let (kind, shard, page) = (r.u8()?, r.u32()?, r.u16()?);
    let shard = Shard::new(shard).ok_or(CodecError::Field)?;
    let entry = match (kind, page) {
        (0, 0) => Entry::Shard(shard),
        (1, page) => Entry::Page(shard, page),
        _ => return Err(CodecError::Flag),
    };
    let version = Version::new(r.u64()?).ok_or(CodecError::Field)?;
    let value = (r.u64()?, r.u32()?);
    if !entry.holds(value) {
        return Err(CodecError::Field);
    }
    let (named, generation) = (r.checkpoint()?, r.u32()?);
    let adopted = match (named, ShardGeneration::new(generation.into())) {
        (Some(ck), Some(generation)) if matches!(entry, Entry::Shard(_)) => Some((generation, ck)),
        (Some(_), _) => return Err(CodecError::Field),
        (None, None) => None,
        (None, Some(_)) => return Err(CodecError::Flag),
    };
    // A format 2 slot holds no presence and its mark loads as not observed, which is the conversion's rule: the
    // file a reload records from it holds each presence not observed.
    let seen = Presence(observation(entry, observed)?);
    let mark = Mark {
        version,
        value,
        adopted,
        seen,
    };
    Ok(Some((entry, mark)))
}

/// The checkpoint presence a format 3 slot of `entry` holds in `bytes`, the slot's bytes between its entry and its
/// digest, bytes 52 to 115 of the slot: a tag at byte 52 (0 not observed, 1 observed and unnamed, 2 observed and
/// named), the observation's generation `u32` at bytes 53 to 56, its attempts `u32` at bytes 57 to 60, set where
/// unnamed, the 20 checkpoint bytes at bytes 61 to 80, set where named, and zeros. Each field has that one place
/// whatever the tag, and a field the tag does not use is zero. A format 2 slot holds no such bytes and reads as
/// not observed. No part of the presence is read from the mark's value.
///
/// # Errors
///
/// `Flag` for a tag outside its values, a nonzero byte behind the checkpoint bytes, a nonzero field the tag does
/// not use (any under tag 0, the checkpoint under tag 1, the attempts under tag 2) and an observation in a page's
/// slot. `Field` for an observation at generation zero.
fn observation(entry: Entry, bytes: &[u8]) -> Result<Option<Seen>, CodecError> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let mut r = Reader(bytes);
    let (tag, generation, attempts) = (r.u8()?, r.u32()?, r.u32()?);
    let named = r.named()?;
    if r.0.iter().any(|&byte| byte != 0) {
        return Err(CodecError::Flag);
    }
    let unnamed = named == NamedCheckpoint::default();
    let shard = matches!(entry, Entry::Shard(_));
    let at = ShardGeneration::new(generation.into());
    match tag {
        0 if generation == 0 && attempts == 0 && unnamed => Ok(None),
        1 if shard && unnamed => at
            .map(|at| Some(Seen::Unnamed(at, attempts)))
            .ok_or(CodecError::Field),
        2 if shard && attempts == 0 => at
            .map(|at| Some(Seen::Named(at, named)))
            .ok_or(CodecError::Field),
        _ => Err(CodecError::Flag),
    }
}

/// The production watermark log: one file, mode 0600. [`WatermarkLog::record`] replaces it whole through the
/// crate's atomic writer, which creates a fresh temporary sibling without following links, syncs it, renames it
/// over the record and syncs the directory, so a crash leaves the previous or the new watermark; the log keeps the
/// writer's handle on the new file for in-place raises, so a file another writer renames over the path never
/// receives them. [`WatermarkLog::reload`] reads the file through a handle open for writing. Over a file of the
/// format it reads, behind the same refusals, it replaces the file whole with the marks in the format this build
/// writes, in a table of the source's slot count, through the atomic writer's form for a caller that replaces the
/// file it read: the writer exchanges its new file with the entry at the path in one call, looks at the entry the
/// exchange displaced, unlinks it only where it is the file the reload read, and otherwise swaps the two names
/// back and refuses, so a file another writer put at the path is not replaced; it refuses when the path then
/// names another file than the one it wrote,
/// and keeps the writer's handle. [`WatermarkLog::raise`] rewrites the raised marks' slots in that file and syncs
/// its data once, and at most one new mark takes the next free slot, so a crash during the raise leaves each
/// slot's previous or new bytes and the marks still fill a prefix of the slots. A raise replaces the file whole
/// when it brings two or more new marks, when a new mark finds no free slot, and when the log holds no open file:
/// before its first record or reload and after a failed record, reload or raise. A whole replacement changes which
/// file the path names, so every other name of the replaced file keeps its bytes. An in-place raise of a file that
/// the path names returns `InvalidData` where the file has more than one hard link or another length than its
/// table's.
///
/// One failed write is set apart from those. A record, a seed or a reload whose look behind its directory sync
/// finds that the log's name does not link the file it wrote (`kept`) leaves the log in the lost-name state
/// (`LogFile::Lost`): a raise and a record then replace nothing. Each answers `NotFound` and writes nothing,
/// until a reload or a seed that succeeds, or a new log over the path, so a file another writer put at the
/// name is replaced by no call that does not say so.
///
/// The log holds its file to one rule of owner and mode (`private`), read on the opened file: at each
/// admission of a file it loads, reloads or reads for its sweep, and at the look behind a whole record.
///
/// | The opened file's | Admitted |
/// | --- | --- |
/// | owner | the user the log runs as, the owner of `/proc/self` |
/// | permission bits, under `0o777` | `0o600`: the owner's read and write, and no bit of the group or of others |
/// | special bits, under `0o7000` | none: a set-user-ID, a set-group-ID or a sticky bit refuses the file |
///
/// The link count is read apart from that rule: a reload and an in-place raise refuse a file with a second
/// name before they write, and the look behind a whole record refuses a new file that has one.
pub struct FileLog {
    dir: crate::bind::HeldDirectory,
    name: std::ffi::OsString,
    held: LogFile,
}

/// What a [`FileLog`] holds of its file between two of its calls.
enum LogFile {
    /// No open file: ahead of the log's first record, seed or reload, behind one of those that failed for
    /// another reason than a lost name at its last look, and behind a raise in place that failed. The next
    /// raise that brings a durable mark records whole.
    Unopened,
    /// The file of the log's last record, seed or reload, which the log's name linked at that write's look.
    Open(Table),
    /// The look behind a whole write found that the log's name does not link the file written: the name links
    /// another file or nothing. The log holds no open file, and a raise and a record answer `NotFound` with
    /// nothing written, since a whole record would rename over whatever the name then links. A reload and a
    /// seed make their own write from this state, and the one that succeeds leaves it: a reload replaces the
    /// file it read and no other, and a seed publishes over a vacant name alone. One that fails leaves the log
    /// in the state.
    Lost,
}

/// The file a [`FileLog`] last recorded or reloaded, open for reading and writing, and the slot of each mark it
/// holds. The file is in the format this build writes, which the in-place raise's slot offsets rest on: a reload
/// keeps a file of that format alone and replaces any other. The marks fill a prefix of the slots, so a new mark's
/// slot is the number of marks.
struct Table {
    file: File,
    slots: BTreeMap<Entry, usize>,
    /// The file's slot count.
    capacity: usize,
}

/// `Staged` classifies the bytes of a staged watermark for [`FileLog`]'s sweep before the sweep reads the log
/// beside the stage. A writer stages a file in the format its build writes, and a state directory keeps its
/// entries across a change of build, so the sweep classifies a stage of each format this build reads
/// ([`READS`]).
///
/// For [`FORMAT`], the sweep checks that the staged bytes equal [`Watermark::encoded`] for the decoded marks and
/// slot count. For each other format in [`READS`], the sweep requires successful decoding and marks in key
/// order starting at slot 0. If the table's slot count differs from the count returned by [`Watermark::doubled`],
/// the sweep also requires `None` for every observation because a conversion writes `None` for each one.
enum Staged {
    /// The bytes fail to decode, or they hold marks outside the layouts that a writer stages.
    /// For the other format, the decoder verifies each slot's digest against its index and bytes and requires
    /// zero bytes in unused fields.
    Unproved,
    Unmarked,
    /// The bytes hold marks in the table that a record writes for them, with [`Watermark::doubled`] slots.
    Recorded,
    /// The bytes hold marks in a table of another slot count, which a converting reload stages. The sweep
    /// requires the log beside the stage to hold these marks in this slot count. The comparison reads each
    /// key's version, value and adopted checkpoint, the fields every format this build reads holds.
    Converted(Watermark, usize),
}

type Live = (File, Vec<u8>);

/// `Published` selects how [`written`] publishes the new file: `Create` requires a vacant name, `Over` exchanges
/// the new file with the file read, and `Replace` renames over any entry.
enum Published<'a> {
    Create,
    Over(&'a File),
    Replace,
}

impl Staged {
    fn of(bytes: &[u8]) -> Self {
        let Ok((staged, indices, slots, version)) = Watermark::decode_staged(bytes) else {
            return Self::Unproved;
        };
        if staged == Watermark::default() {
            return Self::Unmarked;
        }
        let ordered = indices.values().copied().eq(0..indices.len());
        if !ordered {
            return Self::Unproved;
        }
        let recorded = slots == staged.doubled();
        let observed = |mark: &Mark| mark.seen.0.is_some();
        let excess = |mark: &Mark| matches!(mark.seen.0, Some(Seen::Unnamed(_, attempts)) if attempts > ATTEMPTS_MAX);
        // A conversion writes `None` for every observation. Each `Seen::Unnamed` observation in a record carries
        // a shard record's attempt count, at most `ATTEMPTS_MAX`.
        let observations = (recorded || !staged.marks.values().any(observed))
            && !staged.marks.values().any(excess);
        let laid = observations && (version != FORMAT || staged.encodes(slots, bytes));
        if !laid {
            return Self::Unproved;
        }
        match recorded {
            true => Self::Recorded,
            false => Self::Converted(staged, slots),
        }
    }
}

impl FileLog {
    /// The bytes of `file`, a staged file of the log's, as the sweep of an open reads them: at most the longest
    /// log file, behind `accept`'s look at the opened file's metadata. A caller that judges a staging entry as
    /// the sweep does reads it through this, so the two share one read and one bound.
    ///
    /// # Errors
    ///
    /// `InvalidData` where `file` is no regular file, where `accept` refuses it, where it is longer than the
    /// longest log file, and where the read returns fewer bytes than the length looked at; else the read's error.
    pub(crate) fn staged_bytes(
        file: &File,
        accept: impl FnOnce(&std::fs::Metadata) -> bool,
    ) -> io::Result<Vec<u8>> {
        let linked = |meta: &std::fs::Metadata| meta.len() == 0 || private(meta, meta.uid());
        crate::bind::Mappings::read_opened(file, LOAD_LIMIT, |meta| linked(meta) && accept(meta))
    }

    /// `directory` must be the directory that holds the log's file. The caller must exclude all log writers during
    /// the call. For a staged watermark containing a mark, the sweep requires a format this build reads, slot
    /// indices in key order and, in format `FORMAT`, bytes equal to [`Watermark::encoded`] over the stage's slot
    /// count. Where that count differs from [`Watermark::doubled`], the log in `directory` must hold the same
    /// marks, by each key's version, value and adopted checkpoint, in the same slot count. Removal
    /// requires `beside` to open and decode the log in `directory` before the unlink, and the sweep writes the
    /// log's bytes back and syncs them ahead of the unlink. Otherwise, the sweep retains
    /// the staged watermark. The sweep drops the staged-file buffer before reading the log.
    /// After the write-back, the log's name must still link the written-back file on the directory's mount
    /// before the sweep unlinks the stage.
    /// For a stage with marks, `beside` refuses a log file that has more than one hard link, and the sweep retains the stage.
    /// `swept` returns `(removed, kept)`: `removed` lists the staging entries the sweep unlinked, and `kept`
    /// includes the staging entries the sweep retains.
    #[must_use]
    pub fn swept(
        &self,
        directory: std::os::fd::BorrowedFd<'_>,
    ) -> (Vec<crate::bind::KeptStaging>, Vec<crate::bind::KeptStaging>) {
        use std::os::unix::ffi::OsStrExt;
        let names = |stem: &[u8]| stem == self.name.as_bytes();
        let whole = |_: &[u8], file: &File| -> io::Result<bool> {
            match self.judged(directory, Self::staged_bytes(file, |_| true)?, true)? {
                None => Ok(false),
                Some(None) => Ok(true),
                Some(Some((live, held))) => {
                    self.written_back(&live, &held)?;
                    self.names(directory, &live).map(|()| true)
                }
            }
        };
        let family = crate::bind::Family {
            names: &names,
            bound: LOAD_LIMIT,
            whole: &whole,
        };
        crate::bind::KeptStaging::parted(crate::bind::sweep_at(directory, &[family]))
    }

    /// `judged` returns `None` when the sweep keeps the stage that holds `staged`, `Some(None)` for an empty
    /// watermark when `self.load()` succeeds or `LogReading::of` classifies its error as `Known`, and
    /// `Some(Some((file, bytes)))` when the log in `directory` accounts for the stage's marks,
    /// with the log's file open for reading and writing and the bytes read from it.
    pub(crate) fn judged(
        &self,
        directory: std::os::fd::BorrowedFd<'_>,
        staged: Vec<u8>,
        write: bool,
    ) -> io::Result<Option<Option<Live>>> {
        let converted = match Staged::of(&staged) {
            Staged::Unproved => return Ok(None),
            Staged::Unmarked => {
                return match self.load().map_err(|error| (LogReading::of(&error), error)) {
                    Ok(_) | Err((LogReading::Known, _)) => Ok(Some(None)),
                    Err((LogReading::Misplaced, error)) => Err(error),
                    Err((LogReading::Unread(_), _)) => Ok(None),
                    Err((LogReading::Failed, error)) => Err(io::Error::new(
                        error.kind(),
                        format!("the log {:?} beside it was not read: {error}", self.name),
                    )),
                };
            }
            Staged::Recorded => None,
            Staged::Converted(marks, slots) => Some((marks, slots)),
        };
        drop(staged);
        let (live, held, beside, capacity) = self.beside(directory, write)?;
        let accounted = |marks: &Watermark| beside.covers(marks) && marks.covers(&beside);
        match converted.is_some_and(|(marks, slots)| !accounted(&marks) || capacity != slots) {
            true => Ok(None),
            false => Ok(Some(Some((live, held)))),
        }
    }

    fn beside(
        &self,
        directory: std::os::fd::BorrowedFd<'_>,
        write: bool,
    ) -> io::Result<(File, Vec<u8>, Watermark, usize)> {
        let refused = |error: io::Error| match crate::bind::Misplaced::of(&error) {
            Some(_) => error,
            None => io::Error::new(
                error.kind(),
                format!(
                    "it holds marks and the log {:?} beside it does not load: {error}",
                    self.name
                ),
            ),
        };
        let owner = owner().map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "it holds marks and the lookup of the log's user at /proc/self failed: {error}"
                ),
            )
        })?;
        let held = crate::bind::HeldDirectory::duplicate(directory)?;
        let file = held.regular_placed(&self.name, write).map_err(refused)?;
        let bytes = own_bytes(&file, owner, || ()).map_err(refused)?;
        let (mark, _, slots, _) =
            Watermark::decode_slots(&bytes).map_err(|_| refused(undecoded(&bytes)))?;
        if !held.links_placed(&self.name, &file).map_err(refused)? {
            return Err(refused(replaced(&held, &self.name)));
        }
        if file.metadata().map_err(refused)?.nlink() > 1 {
            return Err(refused(io::Error::new(io::ErrorKind::InvalidData, Linked)));
        }
        Ok((file, bytes, mark, slots))
    }

    fn names(&self, directory: std::os::fd::BorrowedFd<'_>, live: &File) -> io::Result<()> {
        let refused = |error: io::Error, found: &str| match crate::bind::Misplaced::of(&error) {
            Some(_) => error,
            None => io::Error::new(
                error.kind(),
                format!(
                    "it holds marks and the log {:?} beside it {found} behind the write-back: {error}",
                    self.name
                ),
            ),
        };
        let looked = crate::bind::HeldDirectory::duplicate(directory)
            .and_then(|held| held.links_placed(&self.name, live));
        let other = "names another file";
        match looked {
            Ok(true) => Ok(()),
            Ok(false) => Err(refused(io::ErrorKind::NotFound.into(), other)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Err(refused(error, other)),
            Err(error) => Err(refused(error, "could not be looked up")),
        }
    }

    fn written_back(&self, file: &File, bytes: &[u8]) -> io::Result<()> {
        #[cfg(test)]
        if let Some(change) = DECODED.take() {
            change();
        }
        let failed = |step: &'static str| {
            move |error: io::Error| {
                io::Error::new(
                    error.kind(),
                    format!(
                        "it holds marks and the {step} of the log {:?} beside it failed: {error}",
                        self.name
                    ),
                )
            }
        };
        step(RecordStep::Write, || file.write_all_at(bytes, 0)).map_err(failed("write-back"))?;
        let synced = step(RecordStep::FileSync, || {
            #[cfg(test)]
            if let Ok(meta) = file.metadata() {
                SYNCED.with_borrow_mut(|synced| synced.push((meta.dev(), meta.ino())));
            }
            file.sync_all()
        });
        synced.map_err(failed("sync"))
    }

    /// A log at `path`.
    ///
    /// # Errors
    ///
    /// `new` returns `InvalidInput` if `path` lacks a file name or continues past it, as `watermark/` and
    /// `watermark/.` do, or if that name ends in `.tmp` or in `.displaced` in any ASCII case once its bytes
    /// outside ASCII and then its
    /// trailing periods are dropped, as `watermark.TMP` and `watermark.tmp.` do.
    /// The record writer appends `.tmp` to each record path for staging, and `.displaced` for the entry a
    /// converting record takes from the path.
    /// Reserving those suffixes keeps record paths distinct from staging paths and from displaced paths.
    /// `new` returns `InvalidInput` for a `path` of `PATH_MAX` bytes or more, because the kernel rejects a path of
    /// that length with `ENAMETOOLONG`.
    /// `new` propagates errors from opening the parent directory of `path`.
    pub fn new(path: PathBuf) -> io::Result<Self> {
        let (_, name) = crate::bind::HeldDirectory::split(&path)?;
        crate::bind::HeldDirectory::admits(name)?;
        crate::bind::check_record_name(name)?;
        let bytes = path.as_os_str().len();
        if bytes >= libc::PATH_MAX as usize {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "the log's path holds {bytes} bytes, and an open by path takes fewer than {}",
                    libc::PATH_MAX
                ),
            ));
        }
        let (dir, name) = crate::bind::HeldDirectory::containing(&path)?;
        Ok(Self {
            dir,
            name: name.to_owned(),
            held: LogFile::Unopened,
        })
    }

    pub fn in_dir(directory: std::os::fd::BorrowedFd<'_>, name: &str) -> io::Result<Self> {
        let name = std::ffi::OsStr::new(name);
        crate::bind::HeldDirectory::admits(name)?;
        crate::bind::check_record_name(name)?;
        Ok(Self {
            dir: crate::bind::HeldDirectory::duplicate(directory)?,
            name: name.to_owned(),
            held: LogFile::Unopened,
        })
    }

    /// `seed` publishes the empty watermark only if the log's name is vacant. An existing entry stays unchanged.
    ///
    /// # Errors
    ///
    /// `seed` propagates errors from [`owner`] and [`written`], including `AlreadyExists` if publication finds an
    /// entry at the log's name. Behind the publication's directory sync `seed` holds the published file against
    /// the log's name at one look, with the errors `kept` states: `NotFound` where the name links another file,
    /// and that look's own error, which is `NotFound` where the name links nothing and the placement's refusal
    /// where a mount covers the entry. Three of its refusals follow another writer that renamed a file over the
    /// name, removed it or renamed the published file aside: the path then holds that other file or names
    /// nothing, and the published file has no name or stands under another. Behind each refusal of that look
    /// the log holds no open file, and behind each of its `NotFound` refusals the log is in the lost-name state
    /// `kept` states. The look also holds the published file to its table's length and refuses another length
    /// `InvalidData`. A seed makes its write from the lost-name state of an earlier write as well, since it
    /// publishes over a vacant name alone: one that succeeds leaves that state, and one that fails, as with
    /// `AlreadyExists` over the file another writer put at the name, leaves the log in it.
    pub fn seed(&mut self) -> io::Result<()> {
        self.closed();
        let (owner, mark) = (owner()?, Watermark::default());
        let (slots, create) = (mark.doubled(), Published::Create);
        let table = written(&self.dir, &self.name, &mark, slots, create, owner)?;
        self.kept(table)
    }

    pub(crate) fn pinned(&self) -> io::Result<File> {
        self.dir.placed(&self.name)
    }

    pub(crate) fn user() -> io::Result<u32> {
        owner()
    }

    /// `loaded` decodes the watermark in `pinned`, the entry [`pinned`](Self::pinned) returned.
    pub(crate) fn loaded(&self, pinned: &File, owner: u32) -> io::Result<Watermark> {
        self.seen(pinned, owner).map(|(mark, _)| mark)
    }

    fn seen(&self, pinned: &File, owner: u32) -> io::Result<(Watermark, u64)> {
        let file = crate::bind::reopened_regular(&self.name, pinned, false)
            .map_err(|error| Unloaded::read(error, false))?;
        let bytes = own_bytes(&file, owner, sized)?;
        let (mark, ..) = Watermark::decode_slots(&bytes).map_err(|_| undecoded(&bytes))?;
        let read = crate::bind::past_pin("metadata read of the opened log");
        let links = file.metadata().map_err(read)?.nlink();
        Ok((mark, links))
    }

    /// `looked` returns the watermark of the log file and that file's hard-link count, both read through one
    /// open of one pinned entry, so the count belongs to the file that was decoded.
    pub fn looked(&self) -> io::Result<(Watermark, u64)> {
        let owner = Self::user()?;
        self.seen(&self.pinned()?, owner)
    }

    /// Writes `mark`'s mark of each of `entries` into the entry's slot, and a new entry's mark into the next free
    /// slot, and syncs the file's data once. Each [`BLOCK`] of the file that holds such a slot takes one write call,
    /// from its first changed slot to its last. Where unchanged slots lie between those, the call writes them as a
    /// read ahead of the raise's first write returned them. Returns `false`, having written nothing, when the log
    /// holds no open file, `entries` holds two or more new entries, a new entry finds no free slot, or `mark` holds no
    /// mark of an entry.
    ///
    /// # Errors
    ///
    /// `InvalidData`, with nothing written, when the path names the open file and the file has more than one hard
    /// link or another length than its table's, a header and `capacity` slots. With nothing written, the error of the
    /// read of a block's slots, `UnexpectedEof` where the file was cut behind the look at its length. The write's, the
    /// sync's or a metadata read's error, or `NotFound` when the path no longer names the written
    /// file, as after another writer removed it, renamed it aside or renamed a file over it, whether or not the
    /// written file keeps a link under another name: a later load of the path reads none of this write.
    /// `InvalidData`, with the slots written, when the path names the written file and the file's length behind the
    /// sync is not its table's. Each read of the length is one look at the length alone: a file cut and lengthened
    /// back to it, by another writer or by the write of the table's last slot, passes, and a later load refuses a
    /// slot left as zeros on its digest.
    fn write_slots(&mut self, mark: &Watermark, entries: &BTreeSet<Entry>) -> io::Result<bool> {
        let LogFile::Open(table) = &mut self.held else {
            return Ok(false);
        };
        let new = entries
            .iter()
            .filter(|entry| !table.slots.contains_key(entry))
            .count();
        let next = table.slots.len();
        if new > 1 || (new == 1 && next >= table.capacity) {
            return Ok(false);
        }
        let mut slots = Vec::with_capacity(entries.len());
        for &entry in entries {
            let Some(held) = mark.marks.get(&entry) else {
                return Ok(false);
            };
            let index = table.slots.get(&entry).copied().unwrap_or(next);
            slots.push((entry, index, held));
        }
        unshared(&self.dir, &self.name, &table.file)?;
        let length = (WRITTEN_SLOT * (1 + table.capacity)) as u64;
        if table.file.metadata().map_err(unstated)?.len() != length {
            return Err(io::ErrorKind::InvalidData.into());
        }
        slots.sort_unstable_by_key(|&(_, index, _)| index);
        let at = |index: usize| WRITTEN_SLOT * (1 + index);
        let mut blocks = Vec::new();
        for changed in slots.chunk_by(|a, b| at(a.1) / BLOCK == at(b.1) / BLOCK) {
            let (first, last) = (at(changed[0].1), at(changed[changed.len() - 1].1));
            let mut bytes = vec![0; last + WRITTEN_SLOT - first];
            if bytes.len() > WRITTEN_SLOT * changed.len() {
                sized();
                let read = table.file.read_exact_at(&mut bytes, first as u64);
                read.map_err(unstated)?;
            }
            for &(entry, index, held) in changed {
                let slot = slot(index, entry, held);
                bytes[at(index) - first..][..WRITTEN_SLOT].copy_from_slice(&slot);
            }
            blocks.push((first as u64, bytes));
        }
        // No writeback meets a block half changed: each block takes one call between two data syncs.
        for (offset, bytes) in &blocks {
            step(RecordStep::Write, || {
                table.file.write_all_at(bytes, *offset)
            })?;
        }
        // One data sync persists all slots the raise wrote, including any checkpoint presence changes.
        step(RecordStep::FileSync, || table.file.sync_data())?;
        #[cfg(test)]
        if let Some(change) = WRITTEN.take() {
            change();
        }
        if !self.dir.links_placed(&self.name, &table.file)? {
            return Err(io::ErrorKind::NotFound.into());
        }
        if table.file.metadata().map_err(unstated)?.len() != length {
            return Err(io::ErrorKind::InvalidData.into());
        }
        table
            .slots
            .extend(slots.into_iter().map(|(entry, index, _)| (entry, index)));
        Ok(true)
    }
}

impl WatermarkLog for FileLog {
    /// Loads a log file of this process's user with mode 0600 and no special bit, the rule of [`FileLog`]'s mode
    /// table, of either format this build reads, at most
    /// `MAX_SLOTS` slots and so at most `LOAD_LIMIT` bytes. An opened file of another kind, owner, mode or size,
    /// one whose read returns fewer bytes than the length looked at ahead of it,
    /// or one that does not decode, refuses with `InvalidData`, and the error names which of them the load met
    /// (`Shared` for the owner and mode, [`UnreadFormat`] for a header that states a format version outside
    /// [`READS`], [`Unloaded`] for the others). The open's and the read's errors pass as
    /// they are:
    /// `NotFound` for an absent file, and the open's own error, of no stable kind, for a link at the path. A load
    /// writes nothing.
    ///
    /// LOG-MOUNT: `load` returns `InvalidData` carrying `Misplaced` when the file's mount ID differs from its
    /// parent directory's.
    fn load(&self) -> io::Result<Watermark> {
        let owner = Self::user()?;
        self.loaded(&self.pinned()?, owner)
    }

    /// Refuses with `InvalidInput` an encoding of more than `MAX_SLOTS` slots, which [`load`](Self::load) would
    /// refuse, before it replaces the file. It looks up the user the log runs as ahead of the write, since the
    /// look behind the whole replacement holds the new file's owner to that user: a lookup that fails returns
    /// its error with nothing staged and the log's file as it stood. Behind the replacement's directory sync it
    /// holds the new file against the log's name at one look, with the errors `kept` states: `NotFound` where
    /// the name links another file, and that look's own error, which is `NotFound` where the name links
    /// nothing and the placement's refusal where a mount covers the entry. Three of its refusals follow another
    /// writer that renamed a file over the name, removed it or renamed the new file aside: the path then holds
    /// that other file or names nothing, the new file has no name or stands under another, and a later load of
    /// the path reads none of this record. Behind each refusal of that look the log holds no open file. Its
    /// other errors are those of the whole replacement (`written`), and behind each the log holds no open
    /// file.
    ///
    /// Behind each `NotFound` of that look the log is in the lost-name state `kept` states: this record and a
    /// raise then refuse `NotFound` ahead of any write, with the file at the name as it stands, until a reload
    /// or a seed that succeeds, or a new log. The look also holds the new file to its table's length and
    /// refuses another length `InvalidData`.
    fn record(&mut self, mark: &Watermark) -> io::Result<()> {
        self.named()?;
        self.closed();
        let owner = owner()?;
        let (slots, replace) = (mark.doubled(), Published::Replace);
        let table = written(&self.dir, &self.name, mark, slots, replace, owner)?;
        self.kept(table)
    }

    fn raise(&mut self, mark: &Watermark, keys: &[Key]) -> io::Result<()> {
        self.named()?;
        let entries: BTreeSet<Entry> = keys.iter().copied().filter_map(Entry::of).collect();
        if entries.is_empty() {
            return Ok(());
        }
        match self.write_slots(mark, &entries) {
            Ok(true) => Ok(()),
            Ok(false) => self.record(mark),
            Err(error) => {
                self.held = LogFile::Unopened;
                Err(error)
            }
        }
    }

    /// Returns `InvalidData` for a file it opens for reading and writing that [`load`](Self::load) refuses on its
    /// metadata or decoding, for one whose read returns fewer bytes than the length looked at ahead of it, as a
    /// load refuses it, and for a file with more than one hard link, before any write. Returns `NotFound`
    /// when the path no longer names the file it read once the directory is
    /// synced, as after another writer renamed a file over it: a later load of the path reads another watermark. A path it cannot open for reading and writing, such as a directory or a file without
    /// owner write permission, returns the open error, and later I/O errors propagate. Writing the bytes back before the sync
    /// sends them to the device even when the page cache holds them clean after a failed writeback.
    ///
    /// Over a format 2 file the reload makes each of those refusals before any write, then records the marks whole
    /// in format 3, each presence not observed, in a table of the source's slot count: a crash leaves the format 2
    /// file or the format 3 file,
    /// each whole. Both load the marks the reload read where the format 2 file's bytes and its name were durable
    /// ahead of the reload; behind a raise or a record whose sync did not return, the format 2 file keeps that
    /// write's own crash outcomes until the record's directory sync returns, and a reload that returns the marks
    /// has made them durable. A record whose directory sync fails returns that error with the new file in place;
    /// behind it the log stands outside this guarantee, as behind any failed writeback.
    ///
    /// A crash inside the record leaves one of the images the writer's text lists, and the next open of the
    /// log, its sweep and then its reload, takes each so:
    ///
    /// - The format 2 file at the path, alone or beside a whole staged file: the sweep removes the staged
    ///   file, and the reload converts the format 2 file.
    ///
    /// `NotFound` reports a missing or replaced log. `InvalidData` reports a placement failure when it carries `Misplaced`; its other causes describe failures to load the log.
    ///
    /// LOG-MOUNT: `reload` returns `InvalidData` carrying `Misplaced` when the opened file's mount ID differs
    /// from its parent directory's. That check precedes the read and every write.
    ///
    /// A reload makes its read and its write from the lost-name state of an earlier write as well, since it
    /// replaces the file it read and no other: one that succeeds leaves that state, and one that fails leaves
    /// the log in it. Its own `NotFound` behind the directory's sync, the look of `kept`, puts the log in that
    /// state, and that look also holds the file the reload keeps to its table's length and refuses another
    /// length `InvalidData`.
    fn reload(&mut self) -> io::Result<Watermark> {
        self.closed();
        let read = self.admitted()?;
        self.finished(read)
    }
}

/// `Admitted` holds a log file that passed the reload's read-only checks, together with the bytes and marks the
/// reload read from that file.
pub(crate) struct Admitted {
    file: File,
    bytes: Vec<u8>,
    pub(crate) mark: Watermark,
    slots: BTreeMap<Entry, usize>,
    capacity: usize,
    version: u16,
    owner: u32,
}

impl FileLog {
    pub(crate) fn admitted(&self) -> io::Result<Admitted> {
        let owner = owner()?;
        let file = (self.dir.regular_placed(&self.name, true))
            .map_err(|error| Unloaded::read(error, false))?;
        // The read is the load's, made on the descriptor the reload writes through.
        let bytes = own_bytes(&file, owner, sized)?;
        let (mark, slots, capacity, version) =
            Watermark::decode_slots(&bytes).map_err(|_| undecoded(&bytes))?;
        #[cfg(test)]
        if let Some(change) = DECODED.take() {
            change();
        }
        unshared(&self.dir, &self.name, &file)?;
        Ok(Admitted {
            file,
            bytes,
            mark,
            slots,
            capacity,
            version,
            owner,
        })
    }

    fn displaced(&self) -> std::ffi::OsString {
        let mut displaced = self.name.clone();
        displaced.push(crate::bind::DISPLACED_SUFFIX);
        displaced
    }

    /// `clears` returns `(device, inode)` for a regular file at the log's displaced name that passes the `owner`
    /// check, has exactly one link, and holds a watermark that `live` covers.
    pub(crate) fn clears(&self, live: &Watermark, owner: u32) -> Option<(u64, u64)> {
        let met = (self.dir.regular_placed(&self.displaced(), false)).and_then(|file| {
            let bytes = own_bytes(&file, owner, || ())?;
            let (mark, ..) = Watermark::decode_slots(&bytes).map_err(|_| undecoded(&bytes))?;
            let entry = file.metadata()?;
            Ok((entry.nlink() == 1 && live.covers(&mark)).then_some((entry.dev(), entry.ino())))
        });
        met.ok().flatten()
    }

    fn cleared(&self, live: &Watermark, owner: u32) {
        if self.clears(live, owner).is_some() {
            let _ = step(RecordStep::Unlink, || self.dir.unlink(&self.displaced()));
        }
    }

    pub(crate) fn finished(&mut self, read: Admitted) -> io::Result<Watermark> {
        self.closed();
        let Admitted {
            file,
            bytes,
            mark,
            slots,
            capacity,
            version,
            owner,
        } = read;
        self.cleared(&mark, owner);
        let table = match version == FORMAT {
            true => {
                let at = crate::bind::DISPLACED_SUFFIX;
                let copied = Mappings::renewed_in(&self.dir, (&self.name, at), &bytes, &file);
                let file = copied.map_err(unconverted)?;
                owned(&file, owner)?;
                Table {
                    file,
                    slots,
                    capacity,
                }
            }
            false => {
                drop((bytes, slots));
                step(RecordStep::FileSync, || file.sync_data()).map_err(unconverted)?;
                crate::bind::Mappings::sync_in(&self.dir).map_err(unconverted)?;
                let over = Published::Over(&file);
                written(&self.dir, &self.name, &mark, capacity, over, owner).map_err(unconverted)?
            }
        };
        self.kept(table)?;
        Ok(mark)
    }

    /// Keeps `table`, the file of a whole write of the log, as the log's open file only where, at one look
    /// behind the write's directory sync, the log's name links that file, which `links_placed` reads on the
    /// entry at the name and on the file's link count, and the file has its table's length, a header and
    /// `capacity` slots. One sample of the file's metadata behind `links_placed` gives that length and the
    /// file's count of links once more, and a file with no link left there has lost the name as well. A file
    /// the name does not link holds marks that no load of the name reads, a file of
    /// another length is one that a load refuses, and a write that returned success over either would let the
    /// client admit a watermark the log does not hold (WATERMARK).
    ///
    /// A look that passes is enough for that rule under one premise, which is the premise [`WatermarkLog`]
    /// states, one client process writes a log, spelled out: one logical writer changes the file's contents
    /// and the names of the log's directory; the name links the written file from the start of the write's
    /// directory sync through this look; and the next start resolves the same directory. Outside that premise
    /// no look at a path is enough, and four histories pass this one. The look answers for the name at its read
    /// alone: where the name changes behind the look and ahead of this function's return, the write returns
    /// success over a name that links another file or nothing. Where another party takes the name from the
    /// file and gives it back, ahead of the directory's sync or while that sync runs, the look passes over a
    /// link that no sync of this write is known to have made durable, and a crash can leave the name with the
    /// other entry or with none. Where another writer lays bytes of the file's own length over it in place, as
    /// a copy of an older log, every identity and the length the look reads stand, and a load reads that
    /// writer's marks. And a file moved aside behind the look's pin of the name passes: the look compares the
    /// pinned entry with the file and then reads the file's count of links, and reads the name no second time.
    ///
    /// Each caller leaves the log with no open file ahead of its write. A refusal for a lost name, each
    /// `NotFound` of this look, puts the log in the lost-name state ([`LogFile::Lost`]): every later raise, one
    /// that brings no durable mark included, and every later record answers `NotFound` with nothing written,
    /// until a reload or a seed that succeeds, or a new log, since a whole record renames over whatever the
    /// name links, a file of another writer included. Each other refusal, the placement's, a failed read's and
    /// the length's, sets no such state. Behind one, a log that was not in the state holds no open file: the
    /// next raise that brings a durable mark,
    /// one of a shard record or of a page, attempts a whole record, and a raise that brings none returns with
    /// no write. A client that withdrew on a refusal calls the log no more. Where the name changes behind a
    /// write that returned success, a raise in place refuses at its own look ahead of its write and writes
    /// nothing. That refusal sets no state: a raise behind it that records whole replaces whatever entry the
    /// name links, a file of another writer included, and is then held to the name by this look.
    ///
    /// # Errors
    ///
    /// Behind a write that succeeded, `NotFound` where the name links another file than `table`'s. The look's
    /// own error returns as it is: `NotFound` where the name links nothing, and the placement's refusal,
    /// `InvalidData` that carries `Misplaced`, where a mount covers the entry at the name or the entry's mount
    /// was not read. `NotFound` as well where the sample of the file's metadata behind the look, which gives
    /// the length, reads no link of the file: its last name went behind the look's own read of the count.
    /// `InvalidData` with no cause where the name links the file and the file's length is not
    /// its table's; the error of that sample's read, which returns as kind `Other` where its kind is
    /// `NotFound` or `InvalidData`. A refusal of the
    /// writer's own earlier look at the name returns from the write, ahead of this look. A file renamed over
    /// the name, a removed name and a written file renamed aside are three cases of the first two, among
    /// others.
    fn kept(&mut self, table: Table) -> io::Result<()> {
        let look = || -> io::Result<()> {
            let lost = || io::Error::from(io::ErrorKind::NotFound);
            if !self.dir.links_placed(&self.name, &table.file)? {
                return Err(lost());
            }
            let sample = table.file.metadata().map_err(unstated)?;
            if sample.nlink() == 0 {
                return Err(lost());
            }
            match sample.len() == (WRITTEN_SLOT * (1 + table.capacity)) as u64 {
                true => Ok(()),
                false => Err(io::ErrorKind::InvalidData.into()),
            }
        };
        if let Err(error) = look() {
            if error.kind() == io::ErrorKind::NotFound {
                self.held = LogFile::Lost;
            }
            return Err(error);
        }
        self.held = LogFile::Open(table);
        Ok(())
    }

    /// Refuses a raise and a record of a log in the lost-name state ([`LogFile::Lost`]), ahead of any read or
    /// write of theirs. A raise that brings no durable mark is refused with the others: the marks the log last
    /// wrote stand in a file that the log's name does not link, so an `Ok` there would let an answer go out
    /// that the log of the next start does not cover.
    ///
    /// # Errors
    ///
    /// `NotFound`, the kind of the refusal that set the state, with no cause.
    fn named(&self) -> io::Result<()> {
        match self.held {
            LogFile::Lost => Err(io::ErrorKind::NotFound.into()),
            LogFile::Unopened | LogFile::Open(_) => Ok(()),
        }
    }

    /// Leaves the log with no open file ahead of a whole write, so a write that fails leaves none. The
    /// lost-name state stands through it: the write that succeeds leaves that state, at `kept`.
    fn closed(&mut self) {
        if let LogFile::Open(_) = self.held {
            self.held = LogFile::Unopened;
        }
    }
}

/// Replaces the entry `name` of the held directory `dir` whole with `mark` in a table of `slots` slots, as
/// [`Watermark::encoded`] lays it out, through the crate's atomic writer, and returns the written file with
/// the slot of each mark. With [`Published::Over`], the file a converting reload read under that name, the
/// writer replaces that file and no other: it exchanges the new file with the entry at the name and unlinks
/// the entry it displaced only where that is the file read (`Mappings::write_kept_over`); a record passes
/// [`Published::Replace`] and replaces whatever file the name links, since the marks it writes are the
/// client's own.
///
/// The writer set the new file's mode to 0600 and read it back ahead of the file's link. Behind the writer's
/// return `written` reads the file once through the returned descriptor and keeps it only where it passes the
/// log's one rule of owner and mode ([`private`]), with `owner` the user the log runs as, and its link count
/// is not above one. The count is read apart from that rule, and is the new file's own: the file it replaced
/// may have
/// other names. A count of 0 passes this look: the file then has no name and the entry `name` links another
/// file or none, which each caller's look at the name answers: a record, a seed and a reload hold the returned
/// file against the name behind the directory's sync ([`FileLog::kept`]) and refuse a file the name does not
/// link or whose length is not its table's. Each is read at that look and held against no change behind it.
///
/// # Errors
///
/// `InvalidInput`, before any write, for a table of more than `MAX_SLOTS` slots, which a load would refuse;
/// with [`Published::Over`], `NotFound`, with the name linking what it linked, where the name links another
/// file than the file read or none: nothing of the record is left where the error carries the writer's
/// `Displaced`, and where it
/// carries `DisplacedUncleared` the writer's cleanup failed and its file may stand, at the displaced name or
/// at the staging name, where the sweep of the log's next open
/// ([`FileLog::swept`]) keeps it while it holds marks and the log beside it does not load, and that open is
/// refused; with [`Published::Over`], `AlreadyExists` where an entry stands at the log's displaced name, and
/// the exchange's own error on a file system that refuses it, each with the file read at the name and nothing
/// of the record left;
/// `PermissionDenied`, with no rename made and nothing staged, where the new file's mode did not
/// read back as 0600 ahead of its link; `PermissionDenied`, with the new file in place at the name, where it
/// is not `owner`'s with mode 0600 or it has a second name at `written`'s look; that look's own error; the
/// writer's error
/// otherwise.
fn written(
    dir: &crate::bind::HeldDirectory,
    name: &std::ffi::OsStr,
    mark: &Watermark,
    slots: usize,
    published: Published<'_>,
    owner: u32,
) -> io::Result<Table> {
    if slots > MAX_SLOTS {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let bytes = mark.encoded(slots);
    let file = match published {
        Published::Over(read) => Mappings::write_kept_over(dir, name, &bytes, read)?,
        Published::Replace => Mappings::kept_in(dir, name, &bytes, true, None)?,
        Published::Create => {
            Mappings::create_kept_in(dir, name, &bytes).map_err(|(error, _)| error)?
        }
    };
    owned(&file, owner)?;
    let indices = mark
        .marks
        .keys()
        .enumerate()
        .map(|(index, entry)| (*entry, index));
    Ok(Table {
        file,
        slots: indices.collect(),
        capacity: slots,
    })
}

/// The error a converting reload returns for `error`, its record's. A reload's `InvalidData` and `NotFound` state
/// the log's own contents to its callers, which answer them with a restore of the log. A path that names another
/// file than the one read, at the record's exchange or ahead of it, or than the one written, behind it, is such
/// a state and
/// returns as `NotFound`. Any other `InvalidData` or `NotFound` of the record is the writer's refusal over its
/// own staging entry or its directory, with the read file in place, and returns as kind `Other`. A path that
/// names nothing behind the record's publication is a lost log: the writer's `Absent` returns as it is, kind
/// `NotFound`. Where a second entry took the path between the record's exchange and its swap back, the
/// path names the entry the exchange displaced, another file than the one read: the writer's refusal carries
/// `Displaced` under its text, which names where the second entry stands, and returns as it is, kind
/// `NotFound`.
/// `NotFound` reports a missing or replaced log. `InvalidData` reports a placement failure when it carries `Misplaced`; its other causes describe failures to load the log.
fn unconverted(error: io::Error) -> io::Error {
    use crate::bind::Unconfirmed;
    let kind = match (Unconfirmed::under(&error), error.kind()) {
        (
            Some(Unconfirmed::Displaced | Unconfirmed::DisplacedUncleared(_) | Unconfirmed::Absent),
            _,
        ) => return error,
        (Some(Unconfirmed::Installed), _) => io::ErrorKind::NotFound,
        (_, io::ErrorKind::InvalidData | io::ErrorKind::NotFound) => io::ErrorKind::Other,
        _ => return error,
    };
    // A cause the writer attached moves into the returned error, so a caller still reads it by its type; an
    // operating-system error becomes the cause itself.
    match error.get_ref().is_some() {
        true => error
            .into_inner()
            .map_or_else(|| kind.into(), |cause| io::Error::new(kind, cause)),
        false => io::Error::new(kind, error),
    }
}

fn owned(file: &File, owner: u32) -> io::Result<()> {
    let meta = file.metadata()?;
    match private(&meta, owner) && meta.nlink() <= 1 {
        true => Ok(()),
        false => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the recorded file is not the log's user's alone with mode 0600, or the file has a second name",
        )),
    }
}

fn sized() {
    #[cfg(test)]
    if let Some(change) = SIZED.take() {
        change();
    }
}

fn own_bytes(file: &File, owner: u32, looked: impl FnOnce()) -> io::Result<Vec<u8>> {
    let (mut seen, mut shared, mut long) = (false, false, false);
    let read = read_log(file, |meta| {
        looked();
        seen = true;
        shared = !private(meta, owner);
        long = meta.len() > LOAD_LIMIT;
        !shared
    });
    let read = read.map_err(|error| Unloaded::read(error, seen));
    let refused = match (shared, long) {
        (true, _) => Err(io::Error::new(io::ErrorKind::InvalidData, Shared)),
        (false, true) => read,
        (false, false) => return read,
    };
    let mut header = [0; SLOT];
    #[cfg(test)]
    let failed = HEADER_ERRNO.take().map(io::Error::from_raw_os_error);
    #[cfg(not(test))]
    let failed = None;
    let headed = failed.map_or_else(|| file.read_exact_at(&mut header, 0), Err);
    match headed.map(|()| undecoded(&header)) {
        Ok(unread) if UnreadFormat::of(&unread).is_some() => Err(unread),
        Ok(_) => refused,
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => refused,
        Err(error) => Err(crate::bind::past_pin("header read of the opened log")(
            error,
        )),
    }
}

fn unstated(error: io::Error) -> io::Error {
    match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::InvalidData => io::Error::other(error),
        _ => error,
    }
}

/// The log's one rule of owner and mode, read on an opened file's metadata: the file's owner is `owner`, the
/// user the log runs as, and its mode's bits under `0o7777` read `0o600`, the owner's read and write and no
/// other bit. A bit of the group or of others refuses the file, and so does a set-user-ID, a set-group-ID
/// or a sticky bit. The admission of a file the log loads, reloads or reads for its sweep holds the file to
/// this rule, and so does the look behind a whole record (`written`); the record writer holds its own file
/// to the same mode ahead of the file's link.
///
/// Three readers outside the log hold a file to the same rule. The soak store calls this function on each
/// record file it opens (`LocalStore::admits`). The measurement cell's listing of a store ahead of the
/// store's retirement states the same owner and the same mask itself, on the entry's metadata with no link
/// followed: its file also builds in a checkout of the cell's start commit, whose crate does not export
/// this function. The look of `kestrike-bind --move-kept` at a staged watermark (`log_sweeps` in
/// `crates/kestrike/src/bind/aside.rs`) states the same mask itself, on the metadata of the stage's pin,
/// and holds the stage's owner to the store directory's owner, the user the command must run as: it reads
/// no mark of a stage of another owner or at another mode. A file that is not exactly mode 0600 is one the
/// store did not write as it stands: the store refuses it and writes nothing through it, and the cell lists
/// it for no removal.
pub(crate) fn private(meta: &std::fs::Metadata, owner: u32) -> bool {
    meta.mode() & 0o7777 == 0o600 && meta.uid() == owner
}

fn read_log(file: &File, accept: impl FnOnce(&std::fs::Metadata) -> bool) -> io::Result<Vec<u8>> {
    #[cfg(test)]
    let failed = READ_ERRNO.take().map(io::Error::from_raw_os_error);
    #[cfg(not(test))]
    let failed = None;
    let read = || crate::bind::Mappings::read_opened(file, LOAD_LIMIT, accept);
    failed
        .map_or_else(read, Err)
        .map_err(crate::bind::past_pin("read of the opened log"))
}

#[cfg(test)]
thread_local! {
    /// Setting `READ_ERRNO` to `Some(errno)` makes the next `read_log` call on this thread fail with that errno.
    pub(crate) static READ_ERRNO: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// Setting `HEADER_ERRNO` to `Some(errno)` makes the next header read of a log past `LOAD_LIMIT` on this thread fail with that errno.
    pub(super) static HEADER_ERRNO: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// The errno a case scripts for the next lookup of the user the log runs as, which fails with it.
    pub(crate) static OWNER_ERRNO: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

/// The user the log runs as, the owner of `/proc/self`, which [`private`] holds a log file's owner to.
///
/// # Errors
///
/// The lookup's error. A load's and a reload's `NotFound` and `InvalidData` state the log's own contents, so a
/// lookup that fails with either kind returns as kind `Other` with the lookup's error as its cause.
/// `NotFound` reports a missing or replaced log. `InvalidData` reports a placement failure when it carries `Misplaced`; its other causes describe failures to load the log.
fn owner() -> io::Result<u32> {
    #[cfg(test)]
    if let Some(errno) = OWNER_ERRNO.take() {
        return Err(unstated(io::Error::from_raw_os_error(errno)));
    }
    std::fs::metadata("/proc/self")
        .map(|meta| meta.uid())
        .map_err(unstated)
}

/// An in-place write changes the bytes under every hard link of the file, so a reload and an in-place raise check
/// the link count through the open `file` before they write.
pub(crate) fn unshared(
    dir: &crate::bind::HeldDirectory,
    name: &std::ffi::OsStr,
    file: &File,
) -> io::Result<()> {
    if !dir.links_placed(name, file)? {
        return Err(io::ErrorKind::NotFound.into());
    }
    match file.metadata().map_err(unstated)?.nlink() {
        1 => Ok(()),
        0 => Err(io::ErrorKind::NotFound.into()),
        _ => Err(io::Error::new(io::ErrorKind::InvalidData, Linked)),
    }
}

fn replaced(dir: &crate::bind::HeldDirectory, name: &std::ffi::OsStr) -> io::Error {
    match dir.placed(name) {
        Ok(_) => io::ErrorKind::NotFound.into(),
        Err(error) => error,
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static DECODED: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    /// A change a case makes behind the reload's look at its file's metadata and ahead of its read, or behind a raise's
    /// look at its file's length and ahead of its first read of the slots between two changed ones.
    pub(crate) static SIZED: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    /// An in-place raise runs the `WRITTEN` test hook once after `sync_data` succeeds and before `dir.links_placed` rechecks the path.
    pub(super) static WRITTEN: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    pub(super) static SYNCED: std::cell::RefCell<Vec<(u64, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// `Linked::of` distinguishes a watermark file's hard-link refusal from other `InvalidData` errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Linked;

impl Linked {
    pub(crate) fn of(error: &io::Error) -> bool {
        (error.get_ref()).is_some_and(|cause| cause.is::<Self>())
    }
}

impl std::fmt::Display for Linked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the watermark file has more than one hard link")
    }
}

impl std::error::Error for Linked {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shared;

impl FileLog {
    pub(crate) fn unowned(error: &io::Error) -> bool {
        (error.get_ref()).is_some_and(|cause| cause.is::<Shared>())
    }
}

impl std::fmt::Display for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the watermark file is not a regular file of this user with mode 0600")
    }
}

impl std::error::Error for Shared {}

/// `UnreadFormat` is the cause of the `InvalidData` that a load or a reload returns for a log whose header
/// reports a version through [`Watermark::stated`] that this build cannot read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnreadFormat {
    found: u16,
}

impl UnreadFormat {
    pub fn of(error: &io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref::<Self>().copied()
    }
}

// `UnreadFormat::fmt` lists both endpoints of `READS`; consecutive endpoints make that list exhaustive.
const _: () = assert!(READS.0 + 1 == READS.1);

impl std::fmt::Display for UnreadFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (found, (low, high)) = (self.found, READS);
        write!(
            f,
            "format version {found}, this build reads versions {low} and {high}"
        )
    }
}

impl std::error::Error for UnreadFormat {}

/// Load and reload use [`UnreadFormat`] to distinguish an unreadable version from other `InvalidData` failures.
fn undecoded(bytes: &[u8]) -> io::Error {
    match Watermark::stated(bytes) {
        Ok((found, ..)) if width(found).is_none() => {
            io::Error::new(io::ErrorKind::InvalidData, UnreadFormat { found })
        }
        _ => Unloaded::Decode.into(),
    }
}

/// A load or reload reports `Unloaded` as the cause of `InvalidData` for file kind, length, or decoding failures.
/// `Unloaded` displays the same text as `InvalidData`, so the error's text is the
/// kind's own with or without the cause, and a caller that names the condition reads it through
/// [`Unloaded::of`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unloaded {
    /// The path names no regular file.
    Kind,
    /// The file is longer than `LOAD_LIMIT`, or its read returned other bytes than the length looked at.
    Length,
    /// The bytes do not decode as a watermark.
    Decode,
}

impl Unloaded {
    /// The condition behind `error`, where `error` is a load's or a reload's refusal of the log's file.
    pub fn of(error: &io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref::<Self>().copied()
    }

    /// The error of a log file's open or read: an `InvalidData` that carries no cause names its condition by
    /// `seen`, whether the read looked at the opened file's owner and mode: the open and the read refuse a
    /// file that is not regular ahead of that look, and one of another length behind it. Every other error
    /// returns as it is, an `InvalidData` that carries a cause of its own among them.
    fn read(error: io::Error, seen: bool) -> io::Error {
        if error.kind() != io::ErrorKind::InvalidData || error.get_ref().is_some() {
            return error;
        }
        match seen {
            false => Self::Kind.into(),
            true => Self::Length.into(),
        }
    }
}

impl From<Unloaded> for io::Error {
    fn from(cause: Unloaded) -> Self {
        Self::new(io::ErrorKind::InvalidData, cause)
    }
}

impl std::fmt::Display for Unloaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", io::ErrorKind::InvalidData)
    }
}

impl std::error::Error for Unloaded {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogReading {
    /// `Unread` and `Misplaced` take precedence over `Known` for `NotFound` and `InvalidData`.
    Known,
    Unread(UnreadFormat),
    Misplaced,
    Failed,
}

impl LogReading {
    pub fn of(error: &io::Error) -> Self {
        if let Some(cause) = UnreadFormat::of(error) {
            return Self::Unread(cause);
        }
        if crate::bind::Misplaced::of(error).is_some() {
            return Self::Misplaced;
        }
        match error.kind() {
            io::ErrorKind::InvalidData | io::ErrorKind::NotFound => Self::Known,
            _ => Self::Failed,
        }
    }
}

#[cfg(test)]
#[path = "watermark_decode_tests.rs"]
mod decode_tests;
#[cfg(test)]
#[path = "watermark_formats_tests.rs"]
mod formats_tests;
#[cfg(test)]
pub(crate) use formats_tests::in_own_group;
