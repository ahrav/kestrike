//! The damage exercise: the step `damage` writes one kind of damage on the device between two tenures of a cycle,
//! and the exercise's `check` holds the recovery behind it to the loss table of `docs/durability-guarantees.md`.
//!
//! Invariants:
//!
//! - DAMAGE-IS-SHOWN: a record of the step that names damage stands only behind a read of the device that the
//!   product's own decode of the target fails with the recorded class, and that gave every other unit of the slot
//!   and every other block of the suffixes as the read ahead of the write gave it. The record is linked whole behind
//!   the driver's proven stop and the device's hand-back: a step that was cut ahead of that leaves none, and one that
//!   was cut behind it leaves a whole one with no exit 0.
//! - OWN-CONNECT: the step writes behind its own driver's connect, which disables a controller that it finds enabled.
//!   Under a custody mark of this boot its environment starts only behind the proof of a quiet controller, as an
//!   owner's does, and that proof disables one that it finds enabled. A controller that either finds disabled gets no
//!   disable from the step, and no reading tells what disabled it or when: the row STOPPED-ENDS-LANDING of
//!   `docs/storage-assumptions.md` takes such a reading as no end of a killed owner's open writes, and the step
//!   claims none. It takes no record, no mark and no earlier start's end as showing a disable.
//! - NO-VOLUME: the step attaches no volume, commits no record of the store and writes at most one unit.
//! - ONE-SUBJECT: the volume that the shard record names active, the cycle's identity record and the probed device
//!   state one serial, so the device that the step writes is the volume that its record names. The check holds the
//!   record's volume to the identity record again, so the records of another volume's cycle judge none of this one.
//! - ONE-DAMAGE: an attempt of the step, `cell-struck.<ordinal>`, stands on disk ahead of its one write and stays
//!   there. No later step runs in a cycle that holds one, so a device that a step wrote and did not show gives the
//!   cycle no record. A wipe takes the directory's entries in no order that its reader knows, so one that was cut can
//!   take the attempt and leave all that a step asks for. So the step also marks the cycle's ledger and store ahead of
//!   its write, in the file of the lifecycle lock that no wipe takes, and no later step runs over either of the two.
//! - NO-VERDICT-UNSHOWN: `check` judges a cycle only by a whole record of the step that names the run, the cycle,
//!   the start that followed the step and the variable's word.
//! - READS-ALONE: behind a warm open no request but a read reaches the owner ahead of the verdict.
//! - ONE-REPORT: `check` holds the standing check's report in memory and publishes one report under that name, with
//!   the member `damage`, under the ledger's lock that it takes over from the standing check.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::ops::{Range, RangeInclusive};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::AbortOnUnwind;
use super::super::cell::binding::{Binder, HeldLog, Host, Manifest, OwnerLock, Recorded};
use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::commands::{self, Seen, Var, own_euid, told, usage};
use super::super::cell::device::{
    self, Lent, Spdk, arena, finish, limits, no_iommu_allowed, state_of, unbound,
};
use super::super::cell::exercise::{
    Exercise, USAGE, composed, identity_serial, in_host_time, last_start, opening, ordinals,
    record_name, started, stoppable,
};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::{Book, LEDGER, Ledger};
use super::super::cell::measure::{
    MARK_PAUSE, Stopped, Tenures, Untenured, bind_by, carried, clock_us, concluded, device_started,
    fitted, held_to, kernel_read, mark_written, reused_under, tagged, tenures_by, unrecorded_read,
};
use super::super::cell::medium::{Medium, UNIT};
use super::super::cell::ops::{Op, Request, key_bytes};
use super::super::cell::owner::{
    CHUNK_LEN, CellRig, Cpus, ENGINE_BUDGET, FORM, Opened, Shape, cpus, startable,
};
use super::super::cell::pattern::{Act, Pattern};
use super::super::cell::rules::{Composition, Event, Opening, unwritten};
use super::super::cell::said::{Deferred, written};
use super::super::cell::tools::{Printed, sha256_of};
use super::super::cell::units::{Systemd, Units, named, none_above, prefix};
use super::super::cell::{state, workload};
use super::authority::{demanded, unlocked};
use super::check::{failed_as, stated};
use super::commands::Cased;
use super::crash::{Handed, failed, reported, window};
use super::hold::WRITES;
use super::instants::{self, Given, line, recorded};
use super::reading::launched;
use super::status;
use crate::failover::records::{
    ATTEMPTS_MAX, FIRST_SLOT_UNIT, Layout, NamedCheckpoint, ShardRecord, UNIT_ENTRIES,
    UNIT_OVERHEAD, VolumeId, VolumeRecord, delta_blocks,
};
use crate::failover::report::{Damage, Metadata, Phase, VolumeEntry};
use crate::host::agent::Agent;
use crate::host::fallback::identity;
use crate::host::recover::labeled;
use crate::index::KeyHasher;
use crate::native::Environment;
use crate::net::ownership::{Shard, session_of};
use crate::storage::AllocationId;
use crate::storage::device::BlockWrite;
use crate::storage::geometry::EXTENT_LIMIT;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::PortableExpiry;
use crate::storage::portable::recovery::malformed;
use crate::storage::record::Crc32c;
use crate::storage::recovery::checkpoint::{
    self, Checkpoint, Chunk, Reread, SlotDecode, SlotLoad, UnitDamage, run,
};
use crate::storage::recovery::compact_unit_tests::logical;
use crate::storage::recovery::delta::{self, Assembler, Block, BlockHole};
use crate::storage::recovery::delta_replay::{Fold, SuffixReport, replayed};
use crate::storage::recovery::{
    Decision, LoadCause, LoadLimits, LoadRefusal, Probed, Session, decide_under, session_at,
    warm_gate_under,
};
use crate::storage::store::Key;
use crate::storage::{IO_UNIT, OpenReason};

/// The variable of the step and of its check, behind the cell's prefix.
const DAMAGE: &str = "DAMAGE";

/// The kind of the step's record, `cell-damage.<ordinal>`, whose ordinal is that of the start that follows the step.
const RECORD: &str = "damage";

/// The kind of the step's attempt, `cell-struck.<ordinal>`, which stands on disk ahead of the step's one write.
const ATTEMPT: &str = "struck";

/// The step's entries of the state directory: its attempt and its record, each with its staging name, and the staging
/// name of its mark.
const RESERVE: usize = 5;

/// The bytes the damage changes: one burst of 32 bits, which a crc32c never misses.
const BURST: usize = 4;

/// The first byte of the burst in its unit. The header of a one-unit record ends at or below [`UNIT_OVERHEAD`], so
/// the burst lies in the payload and the header stays whole.
const BURST_AT: usize = UNIT_OVERHEAD;

const _: () = assert!(BURST_AT + BURST <= IO_UNIT);

/// The bytes of a slot's form in the payload of its unit 0.
const FORM_AT: Range<usize> = 20..24;

/// What the step damages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Word {
    CheckpointUnit,
    JournalCertified,
    JournalUncertified,
    None,
}

impl Word {
    pub(super) const ALL: [Self; 4] = [
        Self::CheckpointUnit,
        Self::JournalCertified,
        Self::JournalUncertified,
        Self::None,
    ];

    pub(super) fn word(self) -> &'static str {
        match self {
            Self::CheckpointUnit => "checkpoint-unit",
            Self::JournalCertified => "journal-certified",
            Self::JournalUncertified => "journal-uncertified",
            Self::None => "none",
        }
    }

    /// # Errors
    ///
    /// The reader's reason, which names the variable, for one that is unset, that is not UTF-8 or that holds
    /// another word than the four, an empty one included.
    fn read(var: Var<'_>) -> Result<Self, String> {
        let text = Reader(var).text(DAMAGE)?;
        let word = Self::ALL.into_iter().find(|word| word.word() == text);
        word.ok_or_else(|| {
            let words = Self::ALL.map(Self::word).join(", ");
            Reader::refused(DAMAGE, &text, &format!("one of {words}"))
        })
    }

    /// The starts of a cycle behind the step: behind damage of the journal the refused one and the cold one, and
    /// one behind every other word.
    fn starts(self) -> u64 {
        match self {
            Self::JournalCertified | Self::JournalUncertified => 2,
            Self::CheckpointUnit | Self::None => 1,
        }
    }
}

/// The unit of the slot, or the block of the newest suffix, that the step damaged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Target {
    Unit(u32),
    Lsn(u64),
}

/// How the product's decode of the damaged unit or block failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Class {
    /// [`UnitDamage::Chunk`] of a unit and [`BlockHole::Chunk`] of a block.
    Chunk,
}

/// A key of the pattern and the version of one of its fills.
pub(super) type Fill = (u64, u64);

/// What the step wrote and what that takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Struck {
    pub(super) target: Target,
    /// The device bytes of the target, `[start, end)`.
    pub(super) range: [u64; 2],
    /// The SHA-256 of `range` as the step read it ahead of its write, and as it read it behind it.
    pub(super) before: String,
    pub(super) after: String,
    pub(super) class: Class,
    /// For a unit, each fill of the pattern with a row on it; for a block, each fill of the pattern that a record at
    /// or behind it in the suffix inserts or removes.
    pub(super) takes: Vec<Fill>,
    /// For a unit, the fills that a whole record of a suffix makes for a key of `takes` and that no later record
    /// removes; none for a block.
    pub(super) refilled: Vec<Fill>,
}

/// Whether the step writes the lists `takes` and `refilled` together for `target` over `pattern`: rising fills of the
/// pattern, for a unit one a key, no more than its rows, with a refill of a taken key alone and with a key of the pattern
/// left for the other units, and for a block no refill.
fn listed(target: Target, [takes, refilled]: [&[Fill]; 2], pattern: &Pattern) -> bool {
    let fills = filled(pattern);
    let rising = |list: &[Fill]| {
        let own = list.iter().all(|fill| fills.contains(fill));
        own && list.windows(2).all(|pair| pair[0] < pair[1])
    };
    let own = match target {
        Target::Lsn(_) => refilled.is_empty(),
        Target::Unit(_) => {
            let once = |list: &[Fill]| list.windows(2).all(|pair| pair[0].0 < pair[1].0);
            let taken: BTreeMap<u64, u64> = takes.iter().copied().collect();
            let again = |(key, version): &Fill| taken.get(key).is_some_and(|own| own <= version);
            once(takes)
                && once(refilled)
                && (1..=UNIT_ENTRIES).contains(&(takes.len() as u64))
                && fills.iter().any(|(key, _)| !taken.contains_key(key))
                && refilled.iter().all(again)
        }
    };
    own && rising(takes) && rising(refilled)
}

/// The fills that `pattern` makes.
fn filled(pattern: &Pattern) -> BTreeSet<Fill> {
    let fills = pattern.steps().filter(|act| act.op == Op::Fill);
    fills.map(|act| (act.key, act.version)).collect()
}

/// The step's record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Damaged {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    pub(super) word: Word,
    /// The certified end of the newest suffix, and null where the shard record names no suffix.
    pub(super) certified: Option<u64>,
    /// The units of the slot that the shard record names, unit 0 included.
    pub(super) units: u32,
    /// The bytes that the step changed on the device: 0 for the word `none`.
    pub(super) changed: u64,
    /// Null for the word `none`.
    pub(super) damage: Option<Struck>,
    /// The rows of the ledger at the step. They hold every act of the pattern.
    pub(super) lines: u64,
    /// The shard of the record that the step read, and the volume that it names active.
    pub(super) shard: u32,
    pub(super) volume: String,
    /// The SHA-256 of the record of the start ahead of the step. Its bytes are one start's own, where another launch behind
    /// a wipe draws its ordinal again.
    pub(super) started: String,
}

/// The step's attempt: the damage that it is about to write, ahead of start `ordinal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attempt {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    word: Word,
    target: Target,
    range: [u64; 2],
}

impl Damaged {
    fn of(
        base: &Base,
        (ordinal, lines, started): (u64, u64, String),
        (word, shard): (Word, &ShardRecord),
        found: Found,
    ) -> Self {
        Self {
            form: FORM,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            word,
            certified: found.certified,
            units: found.units,
            changed: found.damage.as_ref().map_or(0, |_| BURST as u64),
            damage: found.damage,
            lines,
            shard: shard.shard.get(),
            volume: shard.active.as_str().to_owned(),
            started,
        }
    }

    /// The attempt that the step left ahead of this record's write, and `None` for a record of no damage.
    fn attempt(&self) -> Option<Attempt> {
        self.damage.as_ref().map(|damage| Attempt {
            form: self.form,
            run: self.run.clone(),
            cycle: self.cycle,
            ordinal: self.ordinal,
            word: self.word,
            target: damage.target,
            range: damage.range,
        })
    }

    /// Whether the members are ones that the step writes together over `pattern`, on a volume of `bytes`.
    fn formed(&self, pattern: &Pattern, bytes: u64) -> bool {
        let named = Shard::new(self.shard).is_some() && VolumeId::new(&self.volume).is_some();
        if !named || self.units == 0 {
            return false;
        }
        let Some(damage) = &self.damage else {
            return self.word == Word::None && self.changed == 0;
        };
        let below = |lsn| self.certified.is_some_and(|certified| lsn < certified);
        // A slot's unit stands no lower than behind the units of the same slot ahead of it.
        let (placed, lowest) = match (self.word, damage.target) {
            // Another fill of the pattern stands on other data units alone, so the slot holds a second one, and a
            // refill is a record of a suffix.
            (Word::CheckpointUnit, Target::Unit(unit)) => {
                let within = unit > 0 && unit < self.units && self.units > 2;
                let refilled = self.certified.is_some() || damage.refilled.is_empty();
                (within && refilled, u64::from(unit))
            }
            // The block holds a whole record of the pattern, so it takes one fill at the least. A block above the
            // certified end can be a pad with no record behind it.
            (Word::JournalCertified, Target::Lsn(lsn)) => {
                (below(lsn) && !damage.takes.is_empty(), 0)
            }
            (Word::JournalUncertified, Target::Lsn(lsn)) => {
                (self.certified.is_some() && !below(lsn), 0)
            }
            _ => (false, 0),
        };
        let [start, end] = damage.range;
        let sum = |text: &str| {
            let digit = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
            text.len() == 64 && text.bytes().all(digit)
        };
        placed
            && self.changed == BURST as u64
            && start % UNIT == 0
            && start / UNIT >= FIRST_SLOT_UNIT + lowest
            && start.checked_add(UNIT) == Some(end)
            && end <= bytes
            && sum(&damage.before)
            && sum(&damage.after)
            && damage.before != damage.after
            && listed(damage.target, [&damage.takes, &damage.refilled], pattern)
    }

    /// The record of the step ahead of start `ordinal`.
    ///
    /// # Errors
    ///
    /// The reason names the record: an absent one, one that [`recorded`] refuses, one whose members the step does
    /// not write together, and one of another word than `word`.
    pub(super) fn read(
        dir: &Path,
        base: &Base,
        ordinal: u64,
        (word, pattern): (Word, &Pattern),
    ) -> Result<Self, String> {
        let name = record_name(RECORD, ordinal);
        let read: Option<Self> = recorded(dir, RECORD, ordinal, base)?;
        let read = read.ok_or_else(|| format!("{name} is missing: no step ran ahead of it"))?;
        if !read.formed(pattern, base.bytes) {
            return Err(format!("{name} holds members that the step does not write"));
        }
        match read.word == word {
            true => Ok(read),
            false => Err(format!(
                "{name} states {}, and {} names {}",
                read.word.word(),
                Reader::name(DAMAGE),
                word.word()
            )),
        }
    }
}

/// Why the step ended with no record: a refusal ends it with 2 and the device as it stood, and a failure with 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Unstruck {
    Refused(String),
    Failed(String),
}

/// What the store names on the device: the shard record of the cycle's last tenure and its volume's layout.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stored {
    pub(super) shard: ShardRecord,
    pub(super) layout: Layout,
}

/// What the step read of the slot and the suffixes, and what it did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Found {
    pub(super) certified: Option<u64>,
    pub(super) units: u32,
    pub(super) damage: Option<Struck>,
}

/// A suffix of the shard record's ancestry over the blocks that the next load reads.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Journal {
    session: u64,
    certified: u64,
    lsns: Range<u64>,
    /// The block of each of `lsns` in order, behind its unit of the device.
    blocks: Vec<(u64, Vec<u8>)>,
}

impl Journal {
    /// The bytes of the block of `lsn`, one of `lsns`.
    fn bytes(&self, lsn: u64) -> &[u8] {
        &self.blocks[(lsn - self.lsns.start) as usize].1
    }
}

/// What the entries that a decode met are, by the allocation and the session that name each: a fill of the pattern, and
/// `None` for an entry of another key.
type Names = BTreeMap<delta::Name, Option<Fill>>;

/// A record of a suffix that decoded whole: the block that ends it, whether that block holds all of it, and the fills of
/// the pattern that it removes and inserts.
struct Entry {
    lsn: u64,
    alone: bool,
    fills: Vec<Fill>,
}

/// The records of a suffix, those of the blocks that landed behind its unflushed tail's first hole among them. A load
/// takes nothing of the tail.
struct Walk {
    entries: Vec<Entry>,
    /// The LSN of the first hole, or the end of the suffix's range.
    hole: u64,
    /// Each block whose record `entries` does not state whole, with what that record does.
    lacks: Vec<(u64, &'static str)>,
}

/// The slot and the suffixes that the next load reads, as one pass over the device gave them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Image {
    /// The device unit of the slot's unit 0, and the slot's units in order.
    first: u64,
    units: Vec<Vec<u8>>,
    /// In the ancestry's order, so the newest suffix is last.
    journals: Vec<Journal>,
}

impl Stored {
    /// The device unit of unit 0 of the slot of `checkpoint`. Every unit of that slot and every block of the journal
    /// is then a unit of the prefix that the volume record states, below the first payload unit.
    ///
    /// # Errors
    ///
    /// The reason, for a layout whose slots end past its prefix and for a checkpoint that names no slot of it.
    fn slot(&self, checkpoint: NamedCheckpoint) -> Result<u64, String> {
        let layout = &self.layout;
        let floor = layout.check_floor();
        floor.map_err(|why| format!("the volume record's layout: {why:?}"))?;
        (layout.prefix_unit(checkpoint.slot, 0))
            .filter(|_| (1..=layout.slot_units).contains(&checkpoint.units))
            .ok_or_else(|| format!("the layout holds no slot of {checkpoint:?}"))
    }

    /// The session of the start behind the step.
    ///
    /// # Errors
    ///
    /// The reason, for a shard record that leaves the starts of `word` too few attempts or no generation: they then open
    /// nothing, whatever the step damages.
    fn next(&self, word: Word) -> Result<Session, String> {
        let (generation, attempts) = (self.shard.generation.get(), self.shard.attempts);
        let left = u64::from(ATTEMPTS_MAX.saturating_sub(attempts));
        match left >= word.starts() && generation < u64::from(u32::MAX) {
            true => Ok(session_at(generation, attempts)),
            false => Err(format!(
                "the shard record at generation {generation} and attempt {attempts} leaves no {} further starts",
                word.starts()
            )),
        }
    }

    /// Whether the next starts go over the root slots `a` and `b` to what `word` asks of them, by the product's own
    /// decisions under the record's label. Every word asks a warm attach that reaches its load. A journal word also asks
    /// that the cold open behind the drop may write over the pair, in the format that the label asks for: over another
    /// pair the cold fallback holds the checkpoint, and a damaged journal then shows no drop, whatever the recovery does.
    ///
    /// # Errors
    ///
    /// The decision, for another pair.
    fn rooted(&self, [a, b]: [&Probed; 2], word: Word, next: &Session) -> Result<(), String> {
        if let Some(gated) = warm_gate_under(a, b, labeled(&self.shard)) {
            return Err(format!(
                "the root pair is none that a warm attach of this shard loads over: {gated:?}"
            ));
        }
        if matches!(word, Word::CheckpointUnit | Word::None) {
            return Ok(());
        }
        let decided = decide_under(a, b, next, labeled(&self.shard));
        match decided {
            Decision::Reset { format, .. } if identity(&self.shard, Some(format)) => Ok(()),
            _ => Err(format!(
                "the root pair is none that a cold open of this shard writes over: {decided:?}"
            )),
        }
    }
}

impl Image {
    /// The slot of `checkpoint`, whose unit 0 is the device's unit `first`, and the suffixes that a load replays.
    fn read<'a, R: CellRig<'a>>(
        medium: &mut Medium<'_, 'a, R>,
        stored: &Stored,
        (checkpoint, first): (NamedCheckpoint, u64),
    ) -> Result<Self, String> {
        let layout = &stored.layout;
        let slot = medium.read(first * UNIT, u64::from(checkpoint.units) * UNIT)?;
        let (blocks, ancestry) = (delta_blocks(layout), stored.shard.ancestry.as_slice());
        let mut journals = Vec::new();
        for (suffix, lsns) in ancestry
            .iter()
            .zip(replayed(ancestry, stored.shard.cut, layout))
        {
            let read = |lsn: u64| {
                let unit = layout.units - blocks + lsn % blocks;
                Ok((unit, medium.read(unit * UNIT, UNIT)?))
            };
            journals.push(Journal {
                session: suffix.session,
                certified: suffix.certified,
                blocks: lsns.clone().map(read).collect::<Result<_, String>>()?,
                lsns,
            });
        }
        Ok(Self {
            first,
            units: slot.chunks(IO_UNIT).map(<[u8]>::to_vec).collect(),
            journals,
        })
    }

    /// The bytes of `target` behind their device unit.
    fn target(&mut self, target: Target) -> Option<(u64, &mut Vec<u8>)> {
        match target {
            Target::Unit(unit) => {
                let bytes = self.units.get_mut(unit as usize)?;
                Some((self.first + u64::from(unit), bytes))
            }
            Target::Lsn(lsn) => {
                let newest = self.journals.last_mut()?;
                let at = usize::try_from(lsn.checked_sub(newest.lsns.start)?).ok()?;
                let (unit, bytes) = newest.blocks.get_mut(at)?;
                Some((*unit, bytes))
            }
        }
    }
}

/// Complements the burst of `unit`.
fn burst(unit: &mut [u8]) {
    for byte in &mut unit[BURST_AT..BURST_AT + BURST] {
        *byte = !*byte;
    }
}

/// The data units of a slot that hold a row of each fill of the pattern.
type Placed = BTreeMap<Fill, RangeInclusive<u32>>;

/// What the step damages, with the two lists of [`Struck`].
struct Chosen {
    target: Target,
    takes: Vec<Fill>,
    refilled: Vec<Fill>,
}

/// The names by which the product's decoders read an [`Image`], and the pattern's keys as they spell them, with its
/// fills.
struct Reading<'s> {
    stored: &'s Stored,
    checkpoint: NamedCheckpoint,
    seal: (Crc32c, BlockWrite),
    /// The payload units of the device, which bound the extents of an entry.
    payload: u64,
    keys: BTreeMap<[u8; 32], u64>,
    fills: BTreeSet<Fill>,
}

impl Reading<'_> {
    /// The fill of the pattern that an entry of `key` at `version` is, and `None` for another key's.
    ///
    /// # Errors
    ///
    /// The key and the version, for a version of a key of the pattern that the pattern does not fill: the check knows no
    /// such fill, so no list can state it.
    fn fill(&self, key: &[u8; 32], version: u64) -> Result<Option<Fill>, Fill> {
        let own = self.keys.get(key).map(|&key| (key, version));
        match own {
            Some(other) if !self.fills.contains(&other) => Err(other),
            own => Ok(own),
        }
    }

    /// The session of the last tenure, whose reader a load is, and the bounds of that load.
    fn reader(&self) -> Result<(u64, LoadLimits), String> {
        let (shard, layout) = (&self.stored.shard, &self.stored.layout);
        let tenure = u32::try_from(shard.generation.get())
            .ok()
            .zip(shard.attempts.checked_mul(2));
        let (generation, epoch) =
            tenure.ok_or("the shard record's session is past its counters")?;
        let limits = LoadLimits {
            payload_start: 0,
            payload_end: self.payload,
            reserve_units: 0,
            slot_count: layout.entries as usize,
            n_max: layout.entries as usize,
            record_chunk_len: CHUNK_LEN,
            extents: EXTENT_LIMIT as usize,
            tails: false,
        };
        Ok((session_of(generation, epoch), limits))
    }

    /// The product's load of `slot` with the suffixes of `journals` behind it, or with none, for a reader of the last
    /// tenure's session.
    fn loaded(&self, slot: &[Vec<u8>], journals: &[Journal]) -> Result<SlotLoad, String> {
        let (shard, layout, units) = (
            &self.stored.shard,
            self.stored.layout,
            self.checkpoint.units,
        );
        let checkpoint = Checkpoint {
            shard: shard.shard,
            session: self.checkpoint.session,
            capture: self.checkpoint.capture,
        };
        let (reader, limits) = self.reader()?;
        // The decode takes the writer's key pair from unit 0 in place of this hasher's.
        let hasher = (KeyHasher::with_key_pair(0, 0), 1);
        let suffixes = match journals {
            [] => (layout, 0, &[][..]),
            _ => (layout, shard.cut, shard.ancestry.as_slice()),
        };
        let decode = SlotDecode::new(
            self.seal, checkpoint, units, reader, limits, hasher, suffixes,
        );
        let mut decode = decode.ok_or("the slot's decode did not start")?;
        let blocks = journals
            .iter()
            .flat_map(|journal| journal.lsns.clone().zip(&journal.blocks));
        let blocks: BTreeMap<u64, &Vec<u8>> =
            blocks.map(|(lsn, (_, bytes))| (lsn, bytes)).collect();
        for (&lsn, &bytes) in &blocks {
            decode.blocks(lsn, 1, bytes.clone());
        }
        let window = |first: u32, count: u32| slot[first as usize..][..count as usize].concat();
        let mut job = decode.window(0, units, window(0, units));
        loop {
            while let Some(work) = job.take().or_else(|| decode.work()) {
                decode.landed(run(work));
            }
            // The decode classes a unit or a block that fails its check behind a second read of it.
            match decode.take_reread(|_, _| true) {
                Some(Reread::Units { first, count }) => {
                    job = decode.window(first, count, window(first, count));
                }
                Some(Reread::Blocks { lsn, count }) => {
                    let again = blocks.range(lsn..lsn + count).map(|(_, bytes)| &bytes[..]);
                    decode.blocks(lsn, count, again.collect::<Vec<_>>().concat());
                }
                None => break,
            }
        }
        decode
            .finish()
            .ok_or_else(|| "a job of the slot's decode failed".to_owned())
    }

    /// Holds `whole`, the product's load of the slot with the suffixes behind it, to what a warm open asks of it: the
    /// guard's verdict on the entries that it would install, no entry withheld, and of each row with a deadline one that
    /// its conversion takes.
    ///
    /// # Errors
    ///
    /// What the load lacks. Such a history opens no start warm, whatever the step damages.
    fn admitted(&self, whole: &SlotLoad) -> Result<(), String> {
        let withheld = (whole.slot_withheld, whole.suffix.withheld);
        if whole.verdict.is_err() || !whole.installable() || withheld != (0, 0) {
            return Err(format!(
                "the slot and the journal load together as {:?} with {:?} and {withheld:?} entries withheld",
                whole.verdict, whole.damage
            ));
        }
        let mut rows = whole.shards.iter().flatten().flat_map(Chunk::placed);
        let odd = rows.find(|(_, row, _)| {
            let expiry = row.expiry();
            let untagged = AllocationId::of_record_tag(row.identity.allocation).incarnation() == 0;
            expiry != PortableExpiry::ABSENT
                && (untagged || malformed((expiry.deadline_ns, expiry.lifetime_ms)))
        });
        match odd {
            None => Ok(()),
            Some((_, row, _)) => Err(format!(
                "the history holds a row that no warm open restores: {:?} with {:?}",
                row.identity,
                row.expiry()
            )),
        }
    }

    /// The product's replay of the suffixes of `image`: the entries that stand behind it, which a load takes beside the
    /// slot's, and its report, which tells a suffix's unflushed tail from damage.
    fn replay(&self, image: &Image) -> Result<(Vec<delta::Identity>, SuffixReport), String> {
        let (shard, (reader, limits)) = (&self.stored.shard, self.reader()?);
        let suffixes = (shard.cut, shard.ancestry.as_slice());
        let of = (&self.stored.layout, &limits);
        let fold = Fold::new(self.seal, (shard.shard, reader), of, suffixes);
        let mut fold =
            fold.map_err(|refusal| format!("the journal's replay did not start: {refusal:?}"))?;
        for journal in &image.journals {
            for (lsn, (_, bytes)) in journal.lsns.clone().zip(&journal.blocks) {
                fold.take(lsn, 1, &mut bytes.clone());
            }
        }
        let (live, report, ..) = fold.finish();
        Ok((live.iter().map(|entry| *entry.identity).collect(), report))
    }

    /// What each entry is that `load` keeps.
    ///
    /// # Errors
    ///
    /// The entry of a version that the pattern does not fill.
    fn kept(&self, load: &SlotLoad) -> Result<Names, String> {
        let chunks = load.shards.iter().flatten();
        let entries = chunks.flat_map(|chunk| chunk.placed().map(|(_, entry, _)| entry.identity));
        let named = |entry: delta::Identity| {
            let fill = self.fill(&entry.key, entry.version);
            fill.map(|fill| (delta::name_of(&entry), fill))
        };
        entries
            .map(named)
            .collect::<Result<_, _>>()
            .map_err(|(key, version)| {
                format!(
                    "the slot holds key {key} at version {version}, which the pattern does not fill"
                )
            })
    }

    /// The data units that hold a row of each fill of the pattern, in the intact slot `slot` that `load` read. The cache's
    /// encode places a row an extent, in the load's order, [`UNIT_ENTRIES`] to a data unit from unit 1 on. No load of
    /// a damaged slot enters it, so a recovery that loses more than the damage takes is held to a list that is none of
    /// its own.
    ///
    /// # Errors
    ///
    /// The reason, for a slot of the compact form, which the cache reads and never writes and whose units hold more rows
    /// than that, and for rows that fill another count of units than the slot has.
    fn placed(&self, slot: &[Vec<u8>], load: &SlotLoad) -> Result<Placed, String> {
        let first = slot
            .first()
            .and_then(|unit| unit.as_slice().try_into().ok());
        let form = first.map(|unit| logical(self.seal.1, unit)[FORM_AT].to_vec());
        let written = [checkpoint::WRITTEN_FORM, checkpoint::PLACED_FORM];
        if !written
            .iter()
            .any(|own| form.as_deref() == Some(&own.to_le_bytes()))
        {
            return Err(format!(
                "the slot is of the form {form:?}, whose rows the step does not place: the cache writes {written:?}"
            ));
        }
        let (mut rows, mut placed) = (0, Placed::new());
        for (_, entry, extents) in load.shards.iter().flatten().flat_map(Chunk::placed) {
            let first = rows;
            rows += extents.len() as u64;
            let unit = |row: u64| 1 + (row / UNIT_ENTRIES) as u32;
            if let Ok(Some(fill)) = self.fill(&entry.identity.key, entry.identity.version) {
                placed.insert(fill, unit(first)..=unit(rows - 1));
            }
        }
        match checkpoint::units(rows) == u64::from(self.checkpoint.units) {
            true => Ok(placed),
            false => Err(format!(
                "the slot's {rows} rows do not fill its {} units",
                self.checkpoint.units
            )),
        }
    }

    /// Whether the product's load of `slot` meets the failed chunk check of `unit` as its one damage.
    ///
    /// # Errors
    ///
    /// The damage that the load met instead.
    fn chunk_failed(&self, slot: &[Vec<u8>], unit: u32) -> Result<(), String> {
        let load = self.loaded(slot, &[])?;
        let one = load.damage.as_ref().is_some_and(|damage| {
            let first = damage.first == UnitDamage::Chunk { unit };
            first && damage.failed == [unit] && damage.unread.is_empty()
        });
        match one {
            true => Ok(()),
            false => Err(format!(
                "unit {unit} behind its damage reads {:?}",
                load.damage
            )),
        }
    }

    /// The parts of the block of `lsn`, decoded from `bytes`, a copy of it.
    fn opened<'b>(
        &self,
        journal: &Journal,
        lsn: u64,
        bytes: &'b mut [u8],
    ) -> Result<delta::Decoded<'b>, BlockHole> {
        let ((crc, write), session) = (self.seal, journal.session);
        let shard = self.stored.shard.shard;
        let block = Block {
            shard,
            session,
            lsn,
        };
        delta::open(crc, write, block, session, bytes, Vec::new())
    }

    /// The first LSN of the command that the block of `lsn` names, where the block passes its identity and its
    /// checksum.
    fn command(&self, journal: &Journal, lsn: u64) -> Option<u64> {
        let mut bytes = journal.bytes(lsn).to_vec();
        let named = delta::command(lsn, &bytes);
        let opened = self.opened(journal, lsn, &mut bytes);
        matches!(opened, Ok(_) | Err(BlockHole::Content)).then_some(named)
    }

    /// `names` holds what each entry is that the slot or an earlier record names by its allocation and session,
    /// since a short removal states no key. The walk is of a journal that [`replay`](Self::replay) found whole, so a hole
    /// ends an unflushed tail: the walk goes on behind it as the replay does, for what the damaged block's list states.
    fn walked(&self, journal: &Journal, names: &mut Names) -> Walk {
        let mut walk = Walk {
            entries: Vec::new(),
            hole: journal.lsns.end,
            lacks: Vec::new(),
        };
        let mut assembler = Assembler::default();
        for lsn in journal.lsns.clone() {
            let read = self.records(journal, lsn, (&mut assembler, names), &mut walk);
            if read.is_none() {
                walk.hole = walk.hole.min(lsn);
                assembler.reset();
            }
        }
        walk
    }

    /// Adds the records that end in the block of `lsn` to `walk`, and gives `None` for a block that is a hole.
    fn records(
        &self,
        journal: &Journal,
        lsn: u64,
        (assembler, names): (&mut Assembler, &mut Names),
        walk: &mut Walk,
    ) -> Option<()> {
        let mut bytes = journal.bytes(lsn).to_vec();
        let parts = self.opened(journal, lsn, &mut bytes).ok()?;
        assembler.admit(&parts).ok()?;
        for part in parts {
            let head = part.0;
            let Some(body) = assembler.feed(part).ok()? else {
                continue;
            };
            let (removed, inserted) = match delta::halves(head.kind, &body, journal.session) {
                Some(halves) => halves,
                None => delta::moved(&body).map(|_| (None, None))?,
            };
            let removed = removed.and_then(|(removed, _)| {
                // A whole removal states what it ends, and one of an entry that is no fill of the pattern ends none.
                let named = match removed.whole() {
                    Some(entry) => Some(self.fill(&entry.key, entry.version).unwrap_or(None)),
                    None => names.get(&removed.name).copied(),
                };
                let Some(fill) = named else {
                    let why = "removes an entry whose fill no block read names";
                    walk.lacks.push((lsn, why));
                    return None;
                };
                fill
            });
            let inserted = inserted.and_then(|inserted| {
                let entry = inserted.identity;
                let Ok(fill) = self.fill(&entry.key, entry.version) else {
                    let why =
                        "inserts a key of the pattern at a version that the pattern does not fill";
                    walk.lacks.push((lsn, why));
                    return None;
                };
                names.insert(delta::name_of(&entry), fill);
                fill
            });
            walk.entries.push(Entry {
                lsn,
                alone: head.count == 1,
                fills: removed.into_iter().chain(inserted).collect(),
            });
        }
        Some(())
    }

    /// The step's target for `word` in the slot of `load` and the suffixes of `image`, which replay as `replay` states
    /// and leave the entries `live`, and `None` for the word `none`.
    ///
    /// # Errors
    ///
    /// The reason states what the slot or the suffix holds: a history that the next load does not install whole, whatever
    /// the word, or no target. Over damage that the step did not make, a recovery that ignores the step's own passes.
    fn chosen(
        &self,
        image: &Image,
        (load, live, replay): (&SlotLoad, &[delta::Identity], &SuffixReport),
        word: Word,
    ) -> Result<Option<Chosen>, String> {
        if load.damage.is_some() || load.verdict.is_err() || load.slot_withheld != 0 {
            return Err(format!(
                "the slot loads as {:?} with {:?} and {} entries withheld",
                load.verdict, load.damage, load.slot_withheld
            ));
        }
        if !replay.installable() || replay.withheld != 0 {
            return Err(format!(
                "the journal is damaged ahead of the step: holes {:?}, unread blocks {:?}, blocks of the other \
                 encoding {:?}, a replay past its bound {:?} and {} entries withheld",
                replay.damage, replay.unread, replay.other, replay.crowded, replay.withheld
            ));
        }
        if word == Word::None {
            return Ok(None);
        }
        let mut names = self.kept(load)?;
        if word == Word::CheckpointUnit {
            let placed = self.placed(&image.units, load)?;
            return self.of_slot(&placed, live).map(Some);
        }
        let walks = image
            .journals
            .iter()
            .map(|journal| self.walked(journal, &mut names));
        let walks: Vec<Walk> = walks.collect();
        let newest = image.journals.last().zip(walks.last());
        let (journal, walk) = newest.ok_or("the shard record names no suffix")?;
        self.of_journal(journal, walk, word).map(Some)
    }

    /// The lowest data unit that holds a row of a fill of `placed` while another of them stands on other units alone. Of
    /// the fills that it takes, those stand again that the entries `live` of the suffixes hold: the replay settles which
    /// insert a removal ends and which it keeps out, in whichever order the two stand.
    fn of_slot(&self, placed: &Placed, live: &[delta::Identity]) -> Result<Chosen, String> {
        let on = |unit: u32| {
            let held = placed
                .iter()
                .filter(move |(_, units)| units.contains(&unit));
            held.map(|(fill, _)| *fill)
        };
        let units = self.checkpoint.units;
        let unit = (1..units).find(|&unit| (1..placed.len()).contains(&on(unit).count()));
        let unit = unit.ok_or_else(|| {
            format!(
                "the slot holds {} data units and {} fills of the pattern: none of the units holds a row of one \
                 while another stands whole on other units",
                units - 1,
                placed.len()
            )
        })?;
        let takes: Vec<Fill> = on(unit).collect();
        let mut again = BTreeMap::new();
        for entry in live {
            let fill = self.fill(&entry.key, entry.version);
            let fill = fill.map_err(|(key, version)| {
                format!(
                    "the journal leaves key {key} at version {version}, which the pattern does not fill"
                )
            })?;
            again.extend(fill);
        }
        let refilled = takes
            .iter()
            .filter_map(|&(key, _)| Some((key, *again.get(&key)?)));
        Ok(Chosen {
            target: Target::Unit(unit),
            refilled: refilled.collect(),
            takes,
        })
    }

    /// For `journal-certified`, the lowest block below the certified end that holds a whole record of the pattern;
    /// for `journal-uncertified`, the lowest whole block at or above that end behind which a block names a later
    /// command.
    ///
    /// # Errors
    ///
    /// The reason, for a suffix with no such block, and for one with a record that `walk` does not state whole where that
    /// record can change the target or what it takes. Any block can change which one below the certified end is the first
    /// with a record of the pattern. The other target hangs on the commands alone, and its list on the blocks from it on.
    fn of_journal(&self, journal: &Journal, walk: &Walk, word: Word) -> Result<Chosen, String> {
        let (Walk { entries, hole, .. }, certified, lsns) =
            (walk, journal.certified, &journal.lsns);
        let (lsn, lacks) = match word {
            Word::JournalCertified => {
                let own = |entry: &&Entry| entry.alone && !entry.fills.is_empty();
                let first = entries.iter().find(own).map(|entry| entry.lsn);
                let lacks = "no block below that end holds a whole record of the pattern";
                (first.filter(|&lsn| lsn < certified), lacks)
            }
            _ => {
                let later = |lsn: &u64| {
                    let mut behind = lsn + 1..lsns.end;
                    behind.any(|at| self.command(journal, at).is_some_and(|first| first > *lsn))
                };
                let lacks =
                    "no whole block at or above that end has a block of a later command behind it";
                ((certified.max(lsns.start)..*hole).find(later), lacks)
            }
        };
        let holds = format!(
            "the newest suffix reads whole from LSN {} to {hole} and is certified to {certified}",
            lsns.start
        );
        let from = match word {
            Word::JournalCertified => Some(lsns.start),
            _ => lsn,
        };
        let unstated = from.and_then(|from| walk.lacks.iter().find(|(at, _)| *at >= from));
        if let Some((block, why)) = unstated {
            return Err(format!(
                "the journal states no whole history of the pattern: block {block} {why}"
            ));
        }
        let lsn = lsn.ok_or_else(|| format!("{holds}: {lacks}"))?;
        let behind = entries.iter().filter(|entry| entry.lsn >= lsn);
        let takes: BTreeSet<Fill> = behind
            .flat_map(|entry| entry.fills.iter().copied())
            .collect();
        Ok(Chosen {
            target: Target::Lsn(lsn),
            takes: takes.into_iter().collect(),
            refilled: Vec::new(),
        })
    }
}

/// `struck` starts a driver of `rig`, reads what `stored` names, writes the damage of `word`, shows it by a second
/// read of the slot and the suffixes, and stops the driver on every way out. It reads the root pair once, and under
/// the word `none` the slot and the suffixes once as well: there it returns behind the first read, with no target
/// shown to fail. On the device the driver's own start reads block 0 as its canary ahead of these reads, and nothing
/// of it is taken. It calls `attempt` with the target and its device bytes ahead of the write, and writes only behind
/// its success.
///
/// # Errors
///
/// [`Unstruck::Refused`] with nothing written: for a shard record whose counters leave the starts behind the
/// step no room ([`Stored::next`]), ahead of the driver, for one with no checkpoint, a layout whose slots or
/// journal end past the metadata prefix ([`Stored::slot`]), a root pair that the starts behind the step do not
/// go over as the word asks ([`Stored::rooted`]), a slot or a journal that the next load does not install whole
/// ahead of the step, a journal that states no whole history ([`Walk`]) and a device that holds no target of the
/// word. [`Unstruck::Failed`] for a driver that did not start, a command that failed, a decode of the slot or a
/// replay of the journal that did not end, an attempt that did not stand, a read behind the write that shows another
/// damage than the word's, and a stop that is not proven.
pub(super) fn struck<'a, R: CellRig<'a>>(
    rig: &mut R,
    stored: &Stored,
    pattern: &Pattern,
    word: Word,
    attempt: &Attempting<'_>,
) -> Result<Found, Unstruck> {
    let next = stored.next(word).map_err(Unstruck::Refused)?;
    let mut medium = Medium::over(rig)
        .map_err(|cut| Unstruck::Failed(format!("the step's driver: {}", cut.what)))?;
    let found = strike(&mut medium, (stored, &next), pattern, word, attempt);
    let Err(cut) = medium.ended() else {
        return found;
    };
    let stop = format!("the driver's stop: {}", cut.what);
    Err(Unstruck::Failed(match found {
        Ok(_) => stop,
        Err(Unstruck::Refused(why) | Unstruck::Failed(why)) => format!("{why}; {stop}"),
    }))
}

fn strike<'a, R: CellRig<'a>>(
    medium: &mut Medium<'_, 'a, R>,
    (stored, next): (&Stored, &Session),
    pattern: &Pattern,
    word: Word,
    attempt: &Attempting<'_>,
) -> Result<Found, Unstruck> {
    let refused = |why: &str| Unstruck::Refused(why.to_owned());
    let failed = |why: String| Unstruck::Failed(format!("the device: {why}"));
    let checkpoint =
        (stored.shard.checkpoint).ok_or_else(|| refused("the shard record names no checkpoint"))?;
    let slot = stored.slot(checkpoint).map_err(Unstruck::Refused)?;
    let area = medium.area(stored.layout.units).map_err(failed)?;
    let [a, b] = medium.roots(&area).map_err(failed)?;
    let rooted = stored.rooted([&a, &b], word, next);
    rooted.map_err(Unstruck::Refused)?;
    let mut image = Image::read(medium, stored, (checkpoint, slot)).map_err(failed)?;
    let reading = Reading {
        stored,
        checkpoint,
        seal: (Crc32c::detect(), area.block_write()),
        payload: medium.units().saturating_sub(stored.layout.units),
        keys: (0..pattern.keys).map(|key| (key_bytes(key), key)).collect(),
        fills: filled(pattern),
    };
    let mut found = Found {
        certified: image.journals.last().map(|newest| newest.certified),
        units: checkpoint.units,
        damage: None,
    };
    // A decode or a replay that did not end tells nothing of a target, so it is no refusal.
    let load = reading
        .loaded(&image.units, &[])
        .map_err(Unstruck::Failed)?;
    let (live, replay) = reading.replay(&image).map_err(Unstruck::Failed)?;
    let chosen = reading.chosen(&image, (&load, &live, &replay), word);
    let chosen = chosen.map_err(Unstruck::Refused)?;
    let whole = reading.loaded(&image.units, &image.journals);
    let admitted = reading.admitted(&whole.map_err(Unstruck::Failed)?);
    admitted.map_err(Unstruck::Refused)?;
    let Some(chosen) = chosen else {
        return Ok(found);
    };
    // The check reads the record by the same rule, so the step writes nothing that it could not state.
    if !listed(chosen.target, [&chosen.takes, &chosen.refilled], pattern) {
        return Err(refused(&format!(
            "the device's entries take {:?} and refill {:?}, which no cycle of the pattern leaves",
            chosen.takes, chosen.refilled
        )));
    }
    let missing = || failed(format!("{:?} is no whole unit of the read", chosen.target));
    let (unit, bytes) = image.target(chosen.target).ok_or_else(missing)?;
    let (at, before) = (unit * UNIT, sha256_of(bytes));
    burst(bytes);
    let bytes: &[u8; IO_UNIT] = bytes.as_slice().try_into().map_err(|_| missing())?;
    let range = [at, at + UNIT];
    attempt(chosen.target, range).map_err(Unstruck::Failed)?;
    medium.write(at, bytes).map_err(failed)?;
    let after = sha256_of(bytes);
    let shown = Image::read(medium, stored, (checkpoint, slot)).map_err(failed)?;
    // `image` holds the damaged target beside every other byte of the first read.
    if shown != image {
        return Err(failed(
            "the read behind the write shows another image".to_owned(),
        ));
    }
    let class = match (chosen.target, shown.journals.last()) {
        (Target::Unit(unit), _) => reading
            .chunk_failed(&shown.units, unit)
            .map(|_| Class::Chunk),
        (Target::Lsn(lsn), Some(newest)) => {
            match reading.opened(newest, lsn, &mut newest.bytes(lsn).to_vec()) {
                Err(BlockHole::Chunk) => Ok(Class::Chunk),
                other => Err(format!("block {lsn} behind its damage opens as {other:?}")),
            }
        }
        (Target::Lsn(_), None) => Err("the read behind the write holds no suffix".to_owned()),
    };
    found.damage = Some(Struck {
        target: chosen.target,
        range,
        before,
        after,
        class: class.map_err(failed)?,
        takes: chosen.takes,
        refilled: chosen.refilled,
    });
    Ok(found)
}

/// Puts the step's attempt on disk, ahead of its write of a target over the device bytes `[start, end)`.
type Attempting<'s> = dyn Fn(Target, [u64; 2]) -> Result<(), String> + 's;

/// What the step took of the cycle ahead of the device.
pub(super) struct Stepping<'c> {
    pub(super) exercise: &'c Exercise,
    /// The bytes of the workload that the cycle's pattern record states.
    workload: &'c [u8],
    pub(super) pattern: &'c Pattern,
    pub(super) stored: Stored,
    /// The serial of the volume that `stored` names active (ONE-SUBJECT).
    pub(super) serial: String,
    pub(super) word: Word,
    pub(super) attempt: &'c Attempting<'c>,
}

impl Stepping<'_> {
    /// The shape of the step's rig under `cpus`, by the workload that the step admitted. The file can hold other bytes by
    /// now, and a second read would size the rig by them.
    pub(super) fn shape(&self, cpus: Option<Cpus>) -> Result<Shape, String> {
        let shaped = self.exercise.shaped(self.workload, cpus);
        shaped.map(|(_, shape)| shape)
    }
}

/// The damage exercise's cycles are plain ones: no event, no peer, no takeover and no start that was given an instant.
/// A crash's instant leaves the start's armed record and a state of the write path the cycle's writes record, and other
/// checks than this one judge what stands behind either. The start record of an accepted start states that instant too,
/// where the armed record is lost ([`instants::crash_stated`]). `plain` returns the refusal of such a statement that does
/// not read: the step is not taken over it, and the check passes no cycle behind it.
fn plain(exercise: &Exercise) -> Result<Option<String>, String> {
    let dir = exercise.base.state.as_path();
    if exercise.event != Event::Plain || exercise.peer.is_some() {
        return Err("a cycle with an event or a peer is none of the damage exercise".to_owned());
    }
    commands::formless(dir)?;
    let armed = ordinals(dir, "armed").map_err(|error| format!("the armed records: {error}"))?;
    let armed = armed.first().map(|start| record_name("armed", *start));
    let held = match std::fs::symlink_metadata(dir.join(WRITES)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("{WRITES}: {:?}", error.kind())),
        Ok(_) => Some(WRITES.to_owned()),
    };
    let last = last_start(dir).map_err(|error| format!("the start history: {:?}", error.kind()))?;
    let stands = armed.or(held).map(|name| format!("{name} stands"));
    let (found, unread) = match (stands, instants::crash_stated(&exercise.base, last)) {
        (Some(stands), _) => (Some(stands), None),
        (None, Ok(stated)) => (stated, None),
        (None, Err(why)) => (None, Some(why)),
    };
    match found {
        None => Ok(unread),
        Some(found) => Err(format!(
            "{found}: a cycle with an instant is none of the damage exercise"
        )),
    }
}

/// The open of start `ordinal`, which the cache's owner accepted.
///
/// # Errors
///
/// The reason, for a start with no start record, with none that reads or with no such open.
fn accepted(dir: &Path, base: &Base, ordinal: u64) -> Result<Opening, String> {
    let open = match ordinal {
        0 => None,
        _ => {
            started(dir, ordinal, base)?;
            opening(dir, ordinal, base)?.map(|(open, _)| open)
        }
    };
    let cached = |open: &Opening| matches!(open.composition, Composition::Cache { .. });
    open.filter(|open| open.open != Opened::Refused && cached(open))
        .ok_or_else(|| format!("start {ordinal} left no accepted open of the gated owner"))
}

/// The ordinal of the start that follows the step, in a cycle whose last start opened as the cache's owner and in which
/// no step went ahead of a write (ONE-DAMAGE), with the session of that last start and the cycle's [`marks`].
///
/// # Errors
///
/// The reason names what the cycle holds or lacks. How the last start ended is not read: no record shows a quiet
/// device (OWN-CONNECT).
fn following(exercise: &Exercise) -> Result<(u64, Option<u64>, String), String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    plain(exercise)?.map_or(Ok(()), Err)?;
    let last = last_start(dir).map_err(|error| format!("the start history: {:?}", error.kind()))?;
    none_above(dir, last)?;
    let session = accepted(dir, base, last)?.session;
    let next = last
        .checked_add(1)
        .ok_or("the cycle's starts are past u64")?;
    // The attempt of a step that did not end, and the record of one that did, the control's among them: the check takes
    // one step for a cycle, so a further one would write damage for no result.
    for kind in [ATTEMPT, RECORD] {
        let held = ordinals(dir, kind);
        let held = held.map_err(|error| format!("the {kind} records: {:?}", error.kind()))?;
        if let Some(&earlier) = held.first() {
            let name = record_name(kind, earlier);
            return Err(format!(
                "{name} stands: a step of this cycle ran, and a cycle takes one"
            ));
        }
    }
    let marks = marks(dir)?;
    // A step publishes its marks whole and as short text, and the lock takes its file with any content: a file that is
    // too long or no text holds none of them, and no wipe takes it away.
    let held = match state::read(dir, commands::LIFECYCLE) {
        Err(error) if error.kind() == std::io::ErrorKind::InvalidData => None,
        held => held.map_err(|error| format!("{}: {:?}", commands::LIFECYCLE, error.kind()))?,
    };
    let held = held.unwrap_or_default();
    if let Some(own) = marks
        .lines()
        .find(|own| held.lines().any(|line| line == *own))
    {
        return Err(format!(
            "{} holds the line {own:?}: a step of this cycle went ahead of its write, and no wipe ended whole since",
            commands::LIFECYCLE
        ));
    }
    Ok((next, session, marks))
}

/// The step's marks of the cycle: the text that it leaves in the file of the lifecycle lock ahead of its write, one line
/// for the ledger and one for the store. A line states the entry's inode and birth, so it is of that very entry. A step
/// needs both, no start and no fill makes either anew while it stands, and a wipe that ended whole took both. So a cycle
/// that holds either is the struck one, whatever a wipe that was cut took and whatever starts came behind it.
///
/// # Errors
///
/// The entry that is absent or that states no birth.
fn marks(dir: &Path) -> Result<String, String> {
    let mark = |name: &str| {
        let entry = std::fs::symlink_metadata(dir.join(name));
        let born = entry.and_then(|entry| Ok((entry.ino(), entry.created()?)));
        let (inode, born) = born.map_err(|error| format!("{name}: {:?}", error.kind()))?;
        let born = born.duration_since(std::time::UNIX_EPOCH);
        let born = born.map_err(|_| format!("{name} states a birth ahead of the epoch"))?;
        Ok(format!("struck {name} {inode} {}\n", born.as_nanos()))
    };
    [LEDGER, crate::soak::STORE_DIR]
        .into_iter()
        .map(mark)
        .collect()
}

/// The rows of the cycle's ledger, which hold every act of `pattern`: a start behind the step that serves the whole
/// pattern then serves what its recovery kept, and no fill that it took itself. None is of a session above `session`, the
/// last start's: the check parts the rows ahead of the step from those behind it by their sessions, so it would refuse
/// the record's count.
///
/// # Errors
///
/// The refusal of the ledger, and the reason for a cycle with none, for one that lacks an act and for one that holds a
/// row of a later session.
fn acknowledged(
    exercise: &Exercise,
    pattern: &Pattern,
    session: Option<u64>,
) -> Result<u64, String> {
    let held = Book::open(&exercise.base.state, &exercise.header())?;
    let (ledger, _) = held.ok_or("no ledger stands: no fill of the cycle ran ahead of the step")?;
    let later = ledger
        .lines
        .iter()
        .find(|line| Some(line.session) > session);
    if let Some(line) = later {
        return Err(format!(
            "the ledger holds a row on key {} under session {}, above the last start's {session:?}",
            line.key, line.session
        ));
    }
    whole(pattern, &ledger).map(|()| ledger.lines.len() as u64)
}

/// # Errors
///
/// The key of the first act of `pattern` that `ledger` lacks.
fn whole(pattern: &Pattern, ledger: &Ledger) -> Result<(), String> {
    match unwritten(pattern, ledger) {
        None => Ok(()),
        Some(act) => Err(format!(
            "the ledger lacks the pattern's act on key {} ahead of the step",
            act.key
        )),
    }
}

/// The shard record and its volume's layout, read through the store's own client under the owner lock.
fn stored(dir: &Path, lock: &OwnerLock) -> Result<Stored, String> {
    super::replace::stored(dir)?;
    let (mut client, (shard, ..)) = crate::soak::gated_client(&lock.0)?;
    let shard = client.read::<ShardRecord>(Key::Shard(shard));
    let shard = *shard
        .map_err(|error| format!("the shard record: {error:?}"))?
        .value();
    let volume = client.read::<VolumeRecord>(Key::Volume(shard.active));
    let layout = volume
        .map_err(|error| format!("the volume record: {error:?}"))?
        .value()
        .layout;
    Ok(Stored { shard, layout })
}

/// The serial of `volume`, which the cycle's identity record has to state (ONE-SUBJECT).
///
/// # Errors
///
/// The refusal of the identity record, and the reason for one that states another serial.
fn subject(exercise: &Exercise, volume: &str) -> Result<String, String> {
    let held = identity_serial(&exercise.base.state, &exercise.base)?;
    match crate::bind::serial_of(volume).as_ref() == Some(&held) {
        true => Ok(held),
        false => Err(format!(
            "{volume} is another volume than the cycle's device {held}"
        )),
    }
}

/// `stepped` runs the step of `word` in the cycle of `exercise`: its refusals, the store's read, `device` over the
/// held owner lock, the record and the line. `device` returns behind the device's hand-back. A refusal of the device part
/// calls the second of the pair, which writes what the native code told ([`turned_away`]).
///
/// It exits 0 behind the line `DAMAGE`. It exits 2 with no write to the device and no record for a state directory
/// that the cell's rule refuses, a pattern that the cycle's fill did not send, a lifecycle or an owner lock that
/// another holds, an active unit of the cycle, a cycle with no accepted open ahead of the step, with a step's attempt
/// or record in place or over a ledger or a store that a step marked, a ledger that lacks an act of the pattern or
/// holds a row of a later session than the last start's, a store that it cannot read or that names another volume
/// active than the cycle's, and a device with no target. It exits 1 where the units do not list, where the attempt
/// or a device step failed, with no record, and where the record or the line cannot be written.
pub(super) fn stepped<U: Units>(
    mut exercise: Exercise,
    (owner, word): (u32, Word),
    units: impl FnOnce(&Base) -> U,
    (device, drain): (
        impl FnOnce(&Stepping<'_>, OwnerLock) -> Result<Found, Unstruck>,
        impl FnOnce(),
    ),
    out: &mut impl Write,
) -> i32 {
    let _said = Deferred::begin();
    let mut read = || -> Result<_, String> {
        stoppable::<Spdk<'_, '_>>(exercise.base.limit_s)?;
        let inputs = commands::inputs(&exercise);
        commands::outside_state(&exercise.base.state, &inputs)?;
        let held = commands::state_held(&exercise.base.state, owner)?;
        exercise.base.state = commands::pinned(&held);
        let workload = exercise.snapshot()?;
        let (pattern, _) = exercise.shaped(&workload, None)?;
        match commands::patterned(&exercise, &workload)? {
            (_, true) => Ok((workload, pattern, held)),
            _ => Err(
                "no pattern record stands: no fill of the cycle ran ahead of the step".to_owned(),
            ),
        }
    };
    let (workload, pattern, held) = match read() {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let cycle = match commands::roomed(base, "damage", RESERVE) {
        Ok(cycle) => cycle,
        Err((2, why)) => return usage(&why),
        Err((_, why)) => return failed(&why),
    };
    let live = window(&mut clock_us, base.limit_s)
        .and_then(|limit| units(base).active(&prefix(base), limit));
    match live {
        Ok(live) if live.is_empty() => {}
        Ok(live) => return usage(&format!("the unit {} is still active", named(&live))),
        Err(why) => return failed(&why),
    }
    let ahead = following(&exercise).and_then(|(ordinal, session, marks)| {
        let lines = acknowledged(&exercise, &pattern, session)?;
        let started = launched(dir, ordinal - 1).ok_or("the last start's record does not read")?;
        let lock = OwnerLock::acquire(dir).map_err(|error| unlocked(error.kind()))?;
        let stored = stored(dir, &lock)?;
        let serial = subject(&exercise, stored.shard.active.as_str())
            .map_err(|why| format!("the store's active volume: {why}"))?;
        Ok(((ordinal, marks), (lines, started), (stored, serial), lock))
    });
    let ((ordinal, marks), (lines, started), (stored, serial), lock) = match ahead {
        Ok(ahead) => ahead,
        Err(why) => return usage(&why),
    };
    let stepping = Stepping {
        exercise: &exercise,
        workload: &workload,
        pattern: &pattern,
        stored,
        serial,
        word,
        attempt: &|target, range| {
            let name = record_name(ATTEMPT, ordinal);
            let attempt = Attempt {
                form: FORM,
                run: base.run.clone(),
                cycle: base.cycle,
                ordinal,
                word,
                target,
                range,
            };
            state::lodged_first(dir, &name, line(&attempt).as_bytes())
                .map_err(|error| format!("{name}: {:?}", error.kind()))?;
            state::publish(dir, commands::LIFECYCLE, marks.as_bytes())
                .map_err(|error| format!("{}: {:?}", commands::LIFECYCLE, error.kind()))
        },
    };
    let found = match device(&stepping, lock) {
        Ok(found) => found,
        Err(Unstruck::Refused(why)) => return turned_away(&why, drain),
        Err(Unstruck::Failed(why)) => return failed(&why),
    };
    let shard = &stepping.stored.shard;
    let record = Damaged::of(base, (ordinal, lines, started), (word, shard), found);
    let name = record_name(RECORD, ordinal);
    if let Err(error) = state::lodged_first(dir, &name, line(&record).as_bytes()) {
        return failed(&format!("{name}: {:?}", error.kind()));
    }
    drop((cycle, held));
    let damage = record.damage.as_ref();
    let said = json!({
        "word": word,
        "target": damage.map(|damage| damage.target),
        "class": damage.map(|damage| damage.class),
    });
    match tagged(out, "DAMAGE", &said.to_string()) {
        Ok(()) => 0,
        Err(error) => failed(&format!(
            "standard output: {:?}; {name} stands",
            error.kind()
        )),
    }
}

/// Ends the device part of a step with 2, as [`usage`] does, with `why` the first line of the error stream and the closing
/// line its last. The acts of that part queued what they tell of the device, the environment's startup among it, and
/// `drain` writes what the native code told meanwhile: both stand between the two.
fn turned_away(why: &str, drain: impl FnOnce()) -> i32 {
    written(&format_args!("cell: {why}"));
    drain();
    let closed = commands::closed(why, USAGE);
    let rest = closed.strip_prefix(why).unwrap_or(&closed);
    told(format_args!("the step wrote nothing{rest}"));
    2
}

pub(super) fn damage_command(var: Var<'_>) -> i32 {
    let (word, exercise) = match given(var, &Host::system()) {
        Ok(given) => given,
        Err(why) => return usage(&why),
    };
    // SAFETY: The installing thread has exclusive access to SPDK's log callback and DPDK's log stream during callback installation.
    let held = unsafe { HeldLog::begin() };
    let units = |base: &Base| Systemd::new(base.limit_s);
    let device = (reached, move || drop(held));
    stepped(exercise, (0, word), units, device, &mut Printed)
}

/// The word and the exercise of a command of root in the host's PID namespace. A word of an instant or of a takeover
/// beside them is refused: the exercise's cycles hold neither ([`plain`]).
fn given(var: Var<'_>, host: &Host) -> Result<(Word, Exercise), String> {
    let word = Word::read(var)?;
    for short in [instants::INSTANT, instants::POINT] {
        if let Some(other) = Reader(var).set(short)?.filter(|other| !other.is_empty()) {
            let rule = "no word in a cycle of the damage exercise";
            return Err(Reader::refused(short, &other, rule));
        }
    }
    super::takeover::unarmed(var)?;
    Ok((word, commands::stated_as(var, (0, (own_euid(), host)))?))
}

/// The binder of the step: a gated start's, whose bind takes the state directory's admission to the kernel's node first
/// and refuses beside another holder of it.
pub(super) fn binder(host: Host, dir: &Path) -> Cased {
    Cased(Binder::new(host, dir.to_path_buf()), Given::default())
}

/// `reached` runs [`struck`] over the cycle's device by the acts of a `start` and of a `stop`: the start's probe and
/// bind, which under a custody mark of this boot reuse the standing binding alone, the environment, which starts
/// behind the proof that such a mark asks for, and the stop's release.
///
/// It tries to release the device on every way out behind the bind but three, which leave it bound for `stop`: a bind
/// that left no record of what it bound, a driver whose stop is unproven, behind which it writes the custody mark, and
/// a mark that the proof did not lift. A release that fails is none that is confirmed: the device can be restored
/// already, where the read of its node met the limit, or stand bound. The step then fails, and `stop` settles which.
fn reached(stepping: &Stepping<'_>, lock: OwnerLock) -> Result<Found, Unstruck> {
    let base = &stepping.exercise.base;
    let dir = base.state.as_path();
    let binder = binder(Host::system(), dir);
    let probe = |lock: &OwnerLock| device_started(base, &binder, lock);
    let ahead = || {
        let route = workload::routed(dir, &base.wc_manifest, "WC_MANIFEST")?;
        let manifest = Manifest::read(&route.named(), 0)
            .map_err(|error| format!("{}: {error}", Reader::name("WC_MANIFEST")))?;
        let pair = cpus()?;
        startable(&pair)?;
        let shape = stepping.shape(Some(pair))?;
        let device = probe(&lock).map_err(|why| format!("{}: {why}", Reader::name("DEVICE")))?;
        fitted(base.bytes, device.size)?;
        if device.serial != stepping.serial {
            return Err(format!(
                "the device's serial {} is not the cycle's {}",
                device.serial, stepping.serial
            ));
        }
        let admitted = state_of(&lock).map_err(|error| format!("the state directory: {error}"))?;
        Ok((manifest, shape, device, admitted))
    };
    let (manifest, shape, device, admitted) = ahead().map_err(Unstruck::Refused)?;
    let limit_us = window(&mut clock_us, base.limit_s).map_err(Unstruck::Failed)?;
    let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut clock_us, limit_us);
    let bound = bind_by(&device, &manifest, &binder, lock, clock, base, probe);
    let release = |whole: &Recorded| {
        let limit = window(&mut clock_us, base.limit_s)?;
        let timed: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut clock_us, limit);
        let reads = (kernel_read, unrecorded_read);
        let settled = commands::settled_on(&binder, whole.serial(), Some(whole), timed, reads);
        settled
            .0
            .1
            .map_err(|why| format!("the device's release is not confirmed: {why}"))
    };
    let wrote = held_to(device.step, device.bound.as_ref(), bound.as_ref().ok()).cloned();
    let custody = || reused_under(carried(dir, &device.boot)?, device.clone()).map(drop);
    let handed = |made: Option<&Recorded>| {
        let nothing = || "the bind left no record: the binding stands for stop".to_owned();
        let freed = made
            .or(wrote.as_ref())
            .ok_or_else(nothing)
            .and_then(release);
        freed.inspect_err(|why| told(format_args!("{why}"))).is_ok()
    };
    let binding = commands::prelaunch(bound, custody, handed).map_err(Unstruck::Failed)?;
    let of = Tenures {
        state: dir,
        admitted,
        binding: &binding,
        shape: &shape,
        scope: (&base.run, base.cycle),
        limit_us,
        boot: &device.boot,
        binder: &binder,
    };
    let mut kept = None;
    let ran = tenures_by(&of, no_iommu_allowed(), &mut kept, unbound, |of, held| {
        driven(of, held, stepping)
    });
    let (found, ended) = match ran {
        Ok((_, Stopped::Unproven(why))) => {
            let boot = || Some(device.boot.clone());
            mark_written(dir, boot, || std::thread::sleep(MARK_PAUSE));
            // The owner lock stays held to the end of the process, which follows.
            std::mem::forget(kept);
            return Err(Unstruck::Failed(format!(
                "{why}: the device stays bound for stop"
            )));
        }
        Ok((found, Stopped::Unfinished(why))) => (found, Err(why)),
        Ok((found, Stopped::Clean)) => (found, Ok(())),
        Err(refused) => {
            let marked = refused.is_marked();
            // A refusal can hold the failure of the environment's teardown behind it, which `concluded` gives beside it.
            let refused = concluded(Err(refused), || {
                Err("the step releases behind this".to_owned())
            });
            let whys = refused.ran.err().into_iter().chain(refused.teardown);
            let why = Unstruck::Failed(whys.collect::<Vec<_>>().join("; "));
            if marked {
                return Err(why);
            }
            (Err(why), Ok(()))
        }
    };
    // The release is tried whatever the end was, and each failure is told beside the ones ahead of it.
    let ends = [ended, release(&binding)]
        .into_iter()
        .filter_map(Result::err);
    let why = ends.collect::<Vec<_>>().join("; ");
    match (found, why.is_empty()) {
        (found, true) => found,
        (Ok(_), false) => Err(Unstruck::Failed(why)),
        (Err(Unstruck::Refused(first) | Unstruck::Failed(first)), false) => {
            Err(Unstruck::Failed(format!("{first}; {why}")))
        }
    }
}

/// `driven` runs [`struck`] over the cell's rig on the bound device, under the pair that the gated owner registers,
/// and ends the environment behind the driver's proven stop.
fn driven(
    of: &Tenures<'_>,
    (held, env): (Lent<'_>, Environment),
    stepping: &Stepping<'_>,
) -> Result<(Result<Found, Unstruck>, Stopped), Untenured> {
    let placed = arena(of.shape, TestPlatform::linux()).and_then(|arena| Ok((arena, limits()?)));
    let (arena, limits) = match placed {
        Ok(placed) => placed,
        Err(refused) => return Err(Untenured::refused(refused.code).behind(unbound(env))),
    };
    let guard = AbortOnUnwind;
    let mut rig = Spdk {
        lock: held.lock(),
        host: Host::system(),
        env: &env,
        arena: &arena,
        registration: None,
        authorities: std::collections::VecDeque::new(),
        pair: demanded(),
        records: None,
        failed: None,
        closed: 0,
        serial: of.binding.serial().to_owned(),
        run: of.scope.0.to_owned(),
        cycle: of.scope.1,
        bytes: of.shape.bytes,
        depth: of.shape.values().table_depth,
        tick: of.shape.tick(),
        bounded: of.shape.bounded(),
        budget: ENGINE_BUDGET,
        unstopped: false,
        io: None,
        started: Vec::new(),
        limits: Some(limits),
    };
    let found = struck(
        &mut rig,
        &stepping.stored,
        stepping.pattern,
        stepping.word,
        stepping.attempt,
    );
    device::reported(&mut rig.started);
    let idle = rig.idle();
    drop(rig);
    drop(guard);
    let ended = |(env, arena)| finish(env, arena);
    Ok((
        found,
        commands::tenure_stopped_by(idle, (env, arena), ended),
    ))
}

/// One answer that the check's owner gave to a read of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum First {
    Miss,
    /// A hit, with the version of the key's fill whose bytes it holds, and `None` for other bytes.
    Hit(Option<u64>),
}

/// What the check's owner answered: the first answer to a read of each key, and for each key that the check filled again
/// whether its last read behind the acknowledgment is a hit.
#[derive(Debug, Default)]
struct Answers {
    first: BTreeMap<u64, First>,
    again: BTreeMap<u64, bool>,
}

/// The connection of the standing check, which notes the [`Answers`] and passes each reply on unchanged. Under `alone`
/// it sends no request but a read (READS-ALONE).
struct Noting<'n, C> {
    call: C,
    answers: &'n RefCell<Answers>,
    pattern: Pattern,
    alone: bool,
}

impl<C> Noting<'_, C> {
    fn noted(&self, key: u64, replied: &Replied) -> Option<First> {
        let (version, bytes) = match replied {
            Replied::Miss => return Some(First::Miss),
            Replied::Hit {
                judged_error: true, ..
            } => return Some(First::Hit(None)),
            Replied::Hit { version, bytes, .. } => (*version, bytes),
            _ => return None,
        };
        // The gated owner's reply states no version, which reads as 0.
        let own =
            |act: &Act| act.op == Op::Fill && act.key == key && [0, act.version].contains(&version);
        let mut fills = self.pattern.steps().filter(own).map(|act| act.version);
        Some(First::Hit(
            fills.find(|&fill| self.pattern.intact(key, fill, bytes)),
        ))
    }
}

impl<C: Call> Call for Noting<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        if self.alone && request.op != Op::Get {
            let (op, key) = (request.op, request.key);
            return Err(format!(
                "the check sends reads alone here, and asked {op:?} of key {key}"
            ));
        }
        let reply = self.call.call(request)?;
        let mut answers = self.answers.borrow_mut();
        if request.op == Op::Get
            && let Some(answer) = self.noted(request.key, &reply.replied)
        {
            let hit = answer != First::Miss;
            answers
                .again
                .entry(request.key)
                .and_modify(|own| *own = hit);
            answers.first.entry(request.key).or_insert(answer);
        }
        if request.op == Op::Fill && reply.replied == Replied::Acked {
            answers.again.insert(request.key, false);
        }
        Ok(reply)
    }
}

/// What the owner of a judged start said of its load: its open record, and the last status that it published with
/// the entry of its volume. A status or an entry of another shard, volume or tenure is none of that owner's, and an
/// entry that is not its status's own by the host agent's rule ([`Agent::own_entry`]) is none.
struct Account {
    ordinal: u64,
    open: Opening,
    /// The open record's `fallback` word.
    fallback: Option<String>,
    /// The reason names the status record that holds no entry.
    entry: Result<VolumeEntry, String>,
    /// The status is the one that an owner leaves behind a committed drop of its checkpoint: ended, of the phase
    /// `Starting`, with no entry and with no tenure, record or ending stated.
    bare: bool,
    /// The session of the accepted open ahead of the step.
    ahead: Option<u64>,
    /// The session of the tenure ahead of this start's own. Each start behind the step takes one tenure.
    behind: Option<u64>,
}

/// Whether `open` is of a start whose warm load was refused: behind the survey of the store and ahead of the open.
fn load_refused(open: &Opening) -> bool {
    open.open == Opened::Refused && open.reason_code.starts_with("LoadRefusal::")
}

/// Holds the first Publish that the gated record of start `ordinal` states to the start's `open`, whose record
/// [`composed`] found whole. The owner takes the cause from its own note on the checkpoint, `cold-open` where the shard
/// record named none, and a load that was refused ahead of its open commits no Publish. Another refusal can follow one:
/// the owner publishes ahead of its open record, and a record that then fails leaves the open refused.
///
/// # Errors
///
/// The reason, for a record that does not read and for one that states such a contradiction.
fn published(dir: &Path, ordinal: u64, open: &Opening) -> Result<(), String> {
    let name = record_name("gated", ordinal);
    let text = state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let Some(text) = text else {
        return Ok(());
    };
    let stated: Value = serde_json::from_str(&text).map_err(|error| format!("{name}: {error}"))?;
    let first = &stated["first_publish"];
    let named = first["cause"] != "cold-open";
    let why = match first.is_null() {
        true => return Ok(()),
        false if load_refused(open) => "of a load that was refused ahead of its open",
        false if stated["checkpoint_named"] != named => {
            "of another cause than its note on the checkpoint"
        }
        false => return Ok(()),
    };
    Err(format!("{name} states a first Publish {why}: {first}"))
}

impl Account {
    /// The account of start `ordinal` for the shard and the volume that `record` names, with the word of the start's
    /// gated record on whether the shard record named a checkpoint ahead of it.
    fn read(exercise: &Exercise, ordinal: u64, record: &Damaged) -> Result<Self, String> {
        let (base, dir) = (&exercise.base, exercise.base.state.as_path());
        started(dir, ordinal, base)?;
        let name = record_name("open", ordinal);
        let read = opening(dir, ordinal, base)?;
        let (open, line) = read.ok_or_else(|| format!("{name} is missing"))?;
        // The two records of a start go together or give no account of it. A refused start can end ahead of its gated
        // record, and then nothing tells whether the shard record named a checkpoint.
        let pattern = (exercise.seed, exercise.keys);
        let open = composed(dir, ordinal, open, base, pattern)?;
        published(dir, ordinal, &open)?;
        let stated: Value =
            serde_json::from_str(&line).map_err(|error| format!("{name}: {error}"))?;
        let status = record_name(status::STATUS, ordinal);
        let own = |shard: Shard, volume: &VolumeId| {
            (shard.get(), volume.as_str()) == (record.shard, record.volume.as_str())
        };
        let read = status::last(dir, base, ordinal).and_then(|(read, ended)| {
            let judged = own(read.shard, &read.volume);
            let whole = read.entry.is_none() || Agent::own_entry(&read).is_some();
            let why = match (judged, whole) {
                (true, true) => return Ok((read, ended)),
                (true, false) => "holds an entry that is not its own",
                (false, _) => "is of another shard or volume than the step's",
            };
            Err(format!("{status} {why}"))
        });
        let bare = read.as_ref().is_ok_and(|(status, ended)| {
            let unstated =
                status.tenure.is_none() && status.target.is_none() && status.ended.is_none();
            *ended && status.phase == Phase::Starting && status.entry.is_none() && unstated
        });
        let entry = read.and_then(|(read, _)| {
            let lacks = || format!("{status}, of phase {:?}, holds no entry", read.phase);
            read.entry.ok_or_else(lacks)
        });
        Ok(Self {
            ordinal,
            open,
            fallback: stated["fallback"].as_str().map(str::to_owned),
            entry,
            bare,
            ahead: None,
            behind: None,
        })
    }

    /// Places the start behind `place` others of the cycle and the accepted open `ahead` of the step, and takes its entry
    /// away where the entry's tenure is not this start's. An accepted open names its session. A refused one names that of
    /// the tenure ahead of its own: its tenure is the next one.
    ///
    /// # Errors
    ///
    /// The reason, for a refused open that names the session of another tenure than the one ahead of it: it is none of
    /// this start's. A refused load has to name that tenure: it follows the survey of the store, which reads it. A start
    /// that was refused ahead of the survey names none.
    fn tenured(&mut self, ahead: Option<u64>, place: u64) -> Result<(), String> {
        self.ahead = ahead;
        self.behind = ahead.map(|ahead| ahead + TENURE * place);
        let (ordinal, open) = (self.ordinal, &self.open);
        let refused = open.open == Opened::Refused;
        let witnessed = refused && (open.session.is_some() || load_refused(open));
        if witnessed && open.session != self.behind {
            return Err(format!(
                "start {ordinal} is refused behind session {:?}, and the tenure ahead of it has {:?}",
                open.session, self.behind
            ));
        }
        let Ok(entry) = &self.entry else {
            return Ok(());
        };
        let tenure = entry.tenure;
        let session =
            tenure.map(|(generation, epoch)| session_of(generation.get() as u32, epoch.get()));
        let judged = match refused {
            true => self.behind.map(|behind| behind + TENURE),
            false => open.session,
        };
        if session.is_none() || session != judged {
            let name = record_name(status::STATUS, ordinal);
            self.entry = Err(format!(
                "{name} holds the entry of another tenure: {tenure:?}"
            ));
        }
        Ok(())
    }

    /// # Errors
    ///
    /// The reason why a rule that reads the start's entry gives no verdict.
    fn entered(&self) -> Result<(), String> {
        self.entry.as_ref().map(drop).map_err(Clone::clone)
    }

    /// # Errors
    ///
    /// The reason why the start's status is no account of its owner at all: it holds no entry and is not the bare one
    /// that a committed drop leaves.
    fn stands(&self) -> Result<(), String> {
        match self.bare {
            true => Ok(()),
            false => self.entered(),
        }
    }

    fn load(&self) -> Option<Load> {
        self.entry.as_ref().ok().map(Load::of)
    }

    fn json(&self) -> Value {
        json!({
            "ordinal": self.ordinal,
            "open": self.open.open.word(),
            "reason_code": self.open.reason_code,
            "fallback": self.fallback,
            "checkpoint_named": self.named(),
            "entry": self.load().map(|load| load.json()),
            "bare": self.bare,
        })
    }

    /// Whether the shard record named a checkpoint as the start began, where the start's gated record tells.
    fn named(&self) -> Option<bool> {
        match self.open.composition {
            Composition::Cache { named } => named,
            Composition::Fixture => None,
        }
    }

    /// The failure of a start that did not open as `open`. A warm open stands over a shard record that named a
    /// checkpoint, and a cold one over a record that named none: a cold open over a named one lost what it names. A
    /// refused load had a checkpoint to refuse, so a record that says there was none denies it.
    fn opened(&self, open: Opened) -> Failing {
        let (stands, code, named) = (self.open.open.word(), &self.open.reason_code, self.named());
        let over = match open {
            Opened::Warm => named == Some(true),
            Opened::Cold => named == Some(false),
            Opened::Refused => named != Some(false),
        };
        let why = format!(
            "start {} is {stands} as {code}, with a checkpoint named ahead of it: {named:?}",
            self.ordinal
        );
        (self.open.open != open || !over).then_some(("check:damage-open", why))
    }

    /// The failure of a start that opened under a session which is not above that of the tenure ahead of its own: the
    /// accepted open's ahead of the step, or the refused start's behind it. It took a session again.
    fn again(&self) -> Failing {
        let (own, behind) = (self.open.session, self.behind);
        let why = format!(
            "start {} opened under session {own:?}, and the tenure ahead of it has {behind:?}",
            self.ordinal
        );
        (own <= behind).then_some(("check:damage-session", why))
    }

    /// The failure of a start whose entry states another load than `load`, or a count that its own load rules out.
    fn stated(&self, load: Load) -> Failing {
        let (stands, entry) = (self.load(), self.entry.as_ref().ok());
        let other = (stands != Some(load))
            .then(|| format!("{stands:?}, and the rule asks {load:?}"))
            .or_else(|| entry.and_then(contradicted));
        other.map(|other| {
            let why = format!("start {} states {other}", self.ordinal);
            ("check:damage-account", why)
        })
    }

    /// The failure of a cold start whose entry states another refusal than `refused`, a warm load or bindings that it
    /// restored. With a refusal it is the entry of a cold fallback, as `VolumeEntry::fell_back` reads one: the refusal
    /// beside open metadata.
    fn cooled(&self, refused: (Option<LoadRefusal>, Option<LoadCause>)) -> Failing {
        let entry = self.entry.as_ref().ok();
        let restored = entry.and_then(|entry| entry.times.retained_us);
        let load = Load {
            metadata: Some(Metadata::Open),
            kept: None,
            refused,
        };
        let warm = restored.map(|at| {
            let why = format!("start {} restored bindings, live at {at} us", self.ordinal);
            ("check:damage-account", why)
        });
        self.stated(load).or(warm)
    }
}

/// What an entry says of its warm load: the attach's metadata outcome, the retention account, `None` where it holds
/// none, and the load's refusal with its cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Load {
    metadata: Option<Metadata>,
    kept: Option<Kept>,
    refused: (Option<LoadRefusal>, Option<LoadCause>),
}

/// What a retention account says of the load's losses: the first damage, the failed and the unread units and the
/// damaged suffixes, and beside them two losses that no damage of the step makes: suffix blocks left unread and slot
/// entries withheld for their session. The decoder of an entry admits no more units and blocks whose two reads differ
/// than unread ones, so those counts need no look of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Kept {
    first_damage: Option<Damage>,
    failed_units: u32,
    unread_units: u32,
    suffix_damage: u32,
    suffix_unread: u64,
    slot_withheld: u64,
}

impl Load {
    fn of(entry: &VolumeEntry) -> Self {
        let kept = entry.retention.map(|kept| Kept {
            first_damage: kept.first_damage,
            failed_units: kept.failed_units,
            unread_units: kept.unread_units,
            suffix_damage: kept.suffix_damage,
            suffix_unread: kept.suffix_unread,
            slot_withheld: kept.slot_withheld,
        });
        Self {
            metadata: entry.metadata,
            kept,
            refused: (entry.load_refusal, entry.load_cause),
        }
    }

    fn json(&self) -> Value {
        let (refusal, cause) = self.refused;
        let mut value = json!({
            "metadata": self.metadata.map(|metadata| format!("{metadata:?}")),
            "refusal": refusal.map(|refusal| format!("{refusal:?}")),
            "cause": cause.map(|cause| format!("{cause:?}")),
            "kept": null,
        });
        if let Some(kept) = self.kept {
            value["kept"] = json!({
                "first_damage": kept.first_damage.map(|first| format!("{first:?}")),
                "failed_units": kept.failed_units,
                "unread_units": kept.unread_units,
                "suffix_damage": kept.suffix_damage,
                "suffix_unread": kept.suffix_unread,
                "slot_withheld": kept.slot_withheld,
            });
        }
        value
    }
}

/// A count of the retention account that the entry's own load rules out: entries installed by a refused load, which
/// commits none, units restored by a load that the stale-write refusal ended ahead of the allocator's restore, and
/// inserts dropped behind a suffix's damage beside no damaged suffix. No other count is asked to be 0.
fn contradicted(entry: &VolumeEntry) -> Option<String> {
    let kept = entry.retention?;
    let refused = entry.load_refusal.is_some();
    let installed = kept.installed.filter(|&count| refused && count != 0);
    let stale = entry.load_refusal == Some(STALE.0);
    let restored = Some(kept.held_units).filter(|&count| stale && count != 0);
    let dropped = Some(kept.suffix_dropped).filter(|&count| count != 0 && kept.suffix_damage == 0);
    let installed = installed.map(|count| format!("{count} entries that a refused load installed"));
    let restored = restored.map(|count| format!("{count} units that a refused load restored"));
    let dropped = dropped.map(|count| format!("{count} inserts dropped beside no damaged suffix"));
    installed.or(restored).or(dropped)
}

/// The sessions between one tenure of a shard's generation and the next: a tenure takes one attempt, whose activated
/// epoch stands two above that of the attempt ahead of it.
const TENURE: u64 = 2;

/// The refusal and the cause of a warm load over a damaged journal history, a cause that the cold fallback drops.
const STALE: (LoadRefusal, LoadCause) = (LoadRefusal::StaleWrite, LoadCause::Saved);

/// The rule that failed, as `RESULT` names it, with what it met; `None` where none did.
type Failing = Option<(&'static str, String)>;

/// The report's member `account` where the refused start's open record stood for its entry.
const ROAD: &str = "open record, counts unread";

/// What the rules read of one cycle.
struct Judging<'j> {
    record: &'j Damaged,
    /// The starts behind the step in their order; the standing check judged the last.
    starts: &'j [Account],
    ledger: &'j Ledger,
    answers: &'j Answers,
}

impl Judging<'_> {
    /// The place and the version of the last fill of `key` in the ledger, and whether that is the key's last row.
    fn filled(&self, key: u64) -> Option<(u64, u64, bool)> {
        let rows = self.ledger.lines.iter().enumerate().rev();
        let mut own = rows.filter(|(_, line)| line.key == key).peekable();
        let last = own.peek()?.0;
        let (place, fill) = own.find(|(_, line)| line.op == Op::Fill)?;
        Some((place as u64, fill.version, place == last))
    }

    fn hits(&self) -> impl Iterator<Item = (u64, Option<u64>)> {
        let answers = self.answers.first.iter();
        answers.filter_map(|(&key, first)| match first {
            First::Miss => None,
            First::Hit(held) => Some((key, *held)),
        })
    }

    /// Under every word: a hit that holds other bytes than the key's last acknowledged fill.
    fn wrong(&self) -> Failing {
        let last = |key| self.filled(key).map(|(_, version, _)| version);
        let (key, held) = self
            .hits()
            .find(|&(key, held)| held.is_none() || held != last(key))?;
        let why = format!(
            "key {key} answers the bytes of {held:?}, last filled at {:?}",
            last(key)
        );
        Some(("check:damage-bytes", why))
    }

    /// The rule of the record's word, with [`Judging::fallen`]'s word on the refused start's account.
    ///
    /// # Errors
    ///
    /// The reason why the cycle gets no verdict: a judged start whose status holds no entry of the volume, but for
    /// the refused start that [`Judging::fallen`] reads by its open record.
    fn ruled(&self) -> Result<(Failing, Option<&'static str>), String> {
        let (failing, road) = match (self.record.word, self.starts) {
            (Word::None | Word::CheckpointUnit, [warm]) => {
                warm.entered()?;
                (self.warm(warm, self.record.damage.as_ref()), None)
            }
            (Word::JournalCertified | Word::JournalUncertified, [refused, cold]) => {
                self.fallen(refused, cold)?
            }
            _ => return Err("the starts behind the step are not the word's".to_owned()),
        };
        let again = self.starts.last().and_then(Account::again);
        let failing = failing.or_else(|| self.forgotten()).or(again);
        // The report names the road of a cycle that passed on it.
        let road = road.filter(|_| failing.is_none());
        Ok((failing, road))
    }

    /// A key that the check filled again, whose fill the owner acknowledged and whose read behind it is no hit. The
    /// standing check asks nothing of such a read in a plain cycle.
    fn forgotten(&self) -> Failing {
        let (key, _) = self.answers.again.iter().find(|(_, hit)| !**hit)?;
        let why = format!("key {key} was filled again and acknowledged, and answers no hit");
        Some(("check:damage-refill", why))
    }

    /// A warm start that lost `damage` and no more: its entry states that one failed unit or none, each key that the
    /// damage takes and no suffix fills again answers no hit, and every other key whose last row is a fill answers
    /// one.
    fn warm(&self, start: &Account, damage: Option<&Struck>) -> Failing {
        let kept = damage.map_or(Kept::default(), |damage| match damage.class {
            Class::Chunk => Kept {
                first_damage: Some(Damage::Chunk),
                failed_units: 1,
                ..Kept::default()
            },
        });
        let load = Load {
            metadata: Some(Metadata::Open),
            kept: Some(kept),
            refused: (None, None),
        };
        let keys = |fills: &[Fill]| fills.iter().map(|(key, _)| *key).collect::<BTreeSet<_>>();
        let lost = damage.map(|damage| &keys(&damage.takes) - &keys(&damage.refilled));
        let lost = lost.unwrap_or_default();
        let hits: BTreeSet<u64> = self.hits().map(|(key, _)| key).collect();
        let mut owed = (self.ledger.lines.iter().map(|line| line.key))
            .filter(|key| !lost.contains(key))
            .filter(|&key| self.filled(key).is_some_and(|(.., last)| last));
        let served = lost.intersection(&hits).next().map(|key| {
            (
                "check:damage-kept",
                format!("key {key} has a row on the damaged unit and answers a hit"),
            )
        });
        let missed = owed.find(|key| !hits.contains(key)).map(|key| {
            (
                "check:damage-lost",
                format!("key {key} is outside the damage and answers no hit"),
            )
        });
        (start.opened(Opened::Warm))
            .or_else(|| start.stated(load))
            .or(served)
            .or(missed)
    }

    /// A refused start over the damaged history whose fallback dropped the checkpoint, and the cold start over the
    /// cleared record, which serves no fill of an earlier start.
    ///
    /// The refused start's entry gives its account of the load. One road reads that account without an entry, and it
    /// stands only while the product publishes none behind a committed drop: beside a status that is
    /// [`bare`](Account::bare), the open record states the refusal, its cause and the drop, and the cold start's entry
    /// states no refusal and no warm load. All of that stands or the cycle gets no verdict, since what lacks is evidence
    /// and no recovery. No count of the damage is read on that road: that it was one block is the step's word alone. The
    /// second value names the road.
    ///
    /// Two failures need no account of the load, so a bare status is enough beside them: another fallback word than
    /// `dropped`, which the store's answer can leave behind a status that holds no entry, and a second start whose open
    /// record is not cold, whatever its own entry states.
    ///
    /// # Errors
    ///
    /// The reason why the cycle gets no verdict: a start whose status holds no entry, but for a refused start on that road
    /// or beside one of the two failures.
    fn fallen(
        &self,
        refused: &Account,
        cold: &Account,
    ) -> Result<(Failing, Option<&'static str>), String> {
        cold.entered()?;
        let (open, code) = (refused.open.open, &refused.open.reason_code);
        let stale = OpenReason::Caused(STALE.0, STALE.1).to_string();
        let word = refused.fallback.as_deref();
        // What a bare status leaves to the open record and to the second start's entry, and what of it lacks. That entry
        // is read beside a cold open alone: another open fails the cycle ahead of it, below.
        let load = cold.load();
        let loaded = load.filter(|load| load.refused != (None, None) || load.kept.is_some());
        let other = (open != Opened::Refused || *code != stale).then(String::new);
        let undropped = || word.is_none().then(|| " and states no drop".to_owned());
        let lacks = other.or_else(undropped).map(|rest| {
            format!(
                "the open record in its place reads {} as {code}{rest}",
                open.word()
            )
        });
        let warm = || {
            loaded.map(|load| {
                format!(
                    "start {} opened cold beside an entry that states {load:?}, a refusal or a warm load",
                    cold.ordinal
                )
            })
        };
        let lacks = lacks.or_else(warm);
        let told = word.is_some_and(|word| word != "dropped") || cold.open.open != Opened::Cold;
        let road = refused.bare && lacks.is_none() && !told;
        if !(road || refused.bare && told) {
            refused.entered().map_err(|why| match lacks {
                Some(lacks) if refused.bare => format!("{why}, and {lacks}"),
                _ => why,
            })?;
        }
        let coded = (*code != stale).then(|| {
            let why = format!("start {} is refused as {code}", refused.ordinal);
            ("check:damage-open", why)
        });
        let word = word.unwrap_or("null");
        let dropped = (word != "dropped").then(|| {
            let why = format!("the fallback of start {} reads {word}", refused.ordinal);
            ("check:damage-fallback", why)
        });
        // The guide's table gives the order of the codes: both opens, then the drop, then what each entry states.
        let opened = refused.opened(Opened::Refused).or(coded);
        let opened = opened.or_else(|| cold.opened(Opened::Cold)).or(dropped);
        if opened.is_some() {
            return Ok((opened, None));
        }
        let account = match refused.bare {
            true => cold.cooled((None, None)),
            false => {
                let stale = (Some(STALE.0), Some(STALE.1));
                let load = Load {
                    metadata: Some(Metadata::Unloadable),
                    kept: Some(Kept {
                        suffix_damage: 1,
                        ..Kept::default()
                    }),
                    refused: stale,
                };
                refused.stated(load).or_else(|| cold.cooled(stale))
            }
        };
        // A fill behind the step's rows is one that the check itself sent to the cold start, and each such row names that
        // start's session. The session alone does not tell it: a start that took an earlier session again would pass that
        // session's fills off as its own.
        let own = |key: &u64| {
            let place = self.filled(*key).map(|(place, ..)| place);
            place.is_some_and(|place| place >= self.record.lines)
        };
        let revived = self.hits().map(|(key, _)| key).find(|key| !own(key));
        let revived = revived.map(|key| {
            let why = format!("key {key} answers an earlier start's fill");
            ("check:damage-revived", why)
        });
        Ok((account.or(revived), road.then_some(ROAD)))
    }
}

/// What [`cycled`] reads: the step's record, the starts behind it, and the refusal that [`plain`] returned.
type Cycled = (Damaged, Vec<Account>, Option<String>);

/// The step's record and the starts behind it, as they stand ahead of the check's first request.
///
/// # Errors
///
/// The reason why the cycle gets no verdict: a cycle that is not [`plain`], too few starts for the word, a start ahead
/// of the step with no [`accepted`] open, a record of the step that is absent, that [`Damaged::read`] refuses, that
/// names another volume than the cycle's identity record or that does not stand ahead of the starts its word asks for,
/// another record of the step in the cycle, an attempt of the step other than the one that its record states, a start
/// whose open record does not read or whose gated record does not go with it, a refused open behind another tenure than
/// the one ahead of it, a last start that leaves a tenure between it and the start ahead of the step that no judged start
/// took, and a warm start over a reading of the clock by which the cache holds no entry of an earlier process.
fn cycled(exercise: &Exercise, word: Word) -> Result<Cycled, String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let unstated = plain(exercise)?;
    let last = last_start(dir).map_err(|error| format!("the start history: {:?}", error.kind()))?;
    let first = last.checked_sub(word.starts() - 1);
    let first = first.filter(|first| *first > 1).ok_or_else(|| {
        let (word, starts) = (word.word(), word.starts());
        format!(
            "the last start is {last}, and {word} takes one ahead of the step and {starts} behind it"
        )
    })?;
    let ahead = accepted(dir, base, first - 1)?;
    let (pattern, _) = exercise.loaded()?;
    let record = Damaged::read(dir, base, first, (word, &pattern))?;
    if launched(dir, first - 1).as_ref() != Some(&record.started) {
        return Err(format!(
            "{} is of a step behind another start than the one that {} records",
            record_name(RECORD, first),
            record_name("start", first - 1)
        ));
    }
    subject(exercise, &record.volume)
        .map_err(|why| format!("{}: {why}", record_name(RECORD, first)))?;
    let listed = |kind: &str| {
        let unlisted = |error: std::io::Error| format!("the {kind} records: {:?}", error.kind());
        ordinals(dir, kind).map_err(unlisted)
    };
    let steps = listed(RECORD)?;
    if steps != [first] {
        return Err(format!(
            "the step ran ahead of the starts {steps:?}, and a verdict takes one step"
        ));
    }
    let attempts = listed(ATTEMPT)?;
    let attempt: Option<Attempt> = recorded(dir, ATTEMPT, first, base)?;
    if attempts.iter().any(|&other| other != first) || attempt != record.attempt() {
        return Err(format!(
            "the attempts of the step ahead of the starts {attempts:?} are not what the record of {} beside them \
             leaves",
            word.word()
        ));
    }
    let starts = (first..=last).map(|ordinal| Account::read(exercise, ordinal, &record));
    let mut starts: Vec<Account> = starts.collect::<Result<_, _>>()?;
    // Each start takes one tenure, so a last start further on leaves one between them that no judged start's record
    // shows, and which of the two was the refused start's nothing tells. One no further on than the tenure ahead of its
    // own took a session again, which the check fails.
    let furthest = ahead.session.map(|ahead| ahead + TENURE * word.starts());
    let session = starts.last().and_then(|last| last.open.session);
    if session > furthest {
        return Err(format!(
            "start {last} opened under session {session:?}, and the {} starts behind {:?} reach {furthest:?}",
            word.starts(),
            ahead.session
        ));
    }
    for (place, start) in (0..).zip(&mut starts) {
        start.tenured(ahead.session, place)?;
    }
    match starts.iter().find(|start| start.open.emptied()) {
        Some(start) => Err(format!(
            "start {} opened over an untrusted reading of the clock and holds no entry of an earlier process",
            start.ordinal
        )),
        None => Ok((record, starts, unstated)),
    }
}

/// `checking` judges a cycle of the damage exercise. It holds the state directory once, reads the step's record and
/// the starts behind it ([`cycled`]) and runs the standing check in that directory, with its connection inside a
/// [`Noting`], its lines held back and its report handed to this function.
///
/// It exits 0 behind `RESULT` and `CLOCK`. It exits 2 with no line and no report for a cycle that gets no verdict, as
/// [`cycled`] and [`judged`] state them, and where the standing check exits 2. It exits 1 where the standing check
/// does, and where the report or a line cannot be written.
pub(super) fn checking<C: Call>(
    mut exercise: Exercise,
    (owner, word): (u32, Word),
    seen: &Seen,
    (listening, connect): (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    clock: &mut dyn FnMut() -> Option<u64>,
    out: &mut impl Write,
) -> i32 {
    let _said = Deferred::begin();
    let unjudged = |why: String| usage(&format!("no verdict: {why}"));
    let given = commands::outside_state(&exercise.base.state, &commands::inputs(&exercise));
    let held = match given.and_then(|()| commands::state_held(&exercise.base.state, owner)) {
        Ok(held) => held,
        Err(why) => return usage(&why),
    };
    exercise.base.state = commands::pinned(&held);
    let dir = exercise.base.state.as_path();
    let (record, starts, unstated) = match cycled(&exercise, word) {
        Ok(cycle) => cycle,
        Err(why) => return unjudged(why),
    };
    let answers = RefCell::new(Answers::default());
    let noting = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        connect(exercise, pattern, opening).map(|call| Noting {
            call,
            answers: &answers,
            pattern: pattern.clone(),
            alone: opening.open == Opened::Warm,
        })
    };
    let (mut handed, mut kept, mut printed) = (None, None, Vec::new());
    let mut hold = |_: &Path, name: &str, report: &[u8], _: commands::Put| {
        let (name, text) = (
            name.to_owned(),
            String::from_utf8_lossy(report).into_owned(),
        );
        handed = Some(Handed { name, text });
        Ok(())
    };
    let seam = commands::Seam::keeping(&mut hold, &mut kept);
    let standing = commands::checked(
        &exercise,
        seen,
        (listening, noting),
        clock,
        &mut printed,
        seam,
    );
    let (0, Some(handed), Some((ledger, book))) = (standing, handed, kept) else {
        return standing.max(1);
    };
    let answers = answers.into_inner();
    let judging = Judging {
        record: &record,
        starts: &starts,
        ledger: &ledger,
        answers: &answers,
    };
    let printed = String::from_utf8_lossy(&printed);
    let (report, result, clock) = match judged(&exercise, &judging, &handed, &printed) {
        Ok(judged) => judged,
        Err(why) => return unjudged(why),
    };
    if let Some(why) = unstated.filter(|_| result["ok"] == true) {
        return unjudged(why);
    }
    if let Err(error) = state::publish(dir, &handed.name, format!("{report}\n").as_bytes()) {
        return failed(&format!("{}: {:?}", handed.name, error.kind()));
    }
    drop(book);
    let lines = tagged(out, "RESULT", &result.to_string());
    match lines.and_then(|()| tagged(out, "CLOCK", &clock)) {
        Ok(()) => 0,
        Err(error) => failed(&format!("standard output: {:?}", error.kind())),
    }
}

/// The report with its member `damage`, the `RESULT` object and the `CLOCK` text of a cycle whose standing check
/// finished.
///
/// A hit with other bytes fails the cycle ahead of every other rule and ahead of a missing account. The standing
/// check's own failure stands ahead of the word's rule, but for its rule 3 behind damage. Its failure of a last start
/// that opened nothing is a verdict on that start's open, so it takes each judged start's status, as the word's rule
/// does ([`Account::stands`]). Behind a clean stop rule 3 asks for a warm start that answers every fill of the ledger
/// but one that a cut act excuses. Behind a kill it asks for a warm start at the most, where the shard record named a
/// checkpoint or nothing tells, and admits a cold one over a record that named none. Damage rules such a start out,
/// and the word's rule takes its place. It is the last rule that the standing check asks of a plain cycle, so no
/// other failure stands behind it.
///
/// # Errors
///
/// The reason why the cycle gets no verdict: a report or lines of the standing check that do not read, a ledger whose
/// rows ahead of the step do not hold the pattern whole or are not those of the starts ahead of it, a last start that
/// opened nothing beside a status of a judged start that is no account of its owner, and the refusal of
/// [`Judging::ruled`].
fn judged(
    exercise: &Exercise,
    judging: &Judging<'_>,
    handed: &Handed,
    printed: &str,
) -> Result<(Value, Value, String), String> {
    let last = judging
        .starts
        .last()
        .ok_or("no start stands behind the step")?;
    let mut report = reported(exercise, last.ordinal, handed)?;
    let mut result = stated(printed.as_bytes()).ok_or("the standing check printed no RESULT")?;
    let clock = printed.lines().find_map(|line| line.strip_prefix("CLOCK "));
    let clock = clock
        .ok_or("the standing check printed no CLOCK")?
        .to_owned();
    let (pattern, _) = exercise.loaded()?;
    let rows = usize::try_from(judging.record.lines).ok();
    let split = rows.and_then(|rows| judging.ledger.lines.split_at_checked(rows));
    let (ahead, behind) = split.ok_or("the ledger has lost rows since the step")?;
    // The sessions tell where the step stands among the rows, by none of its words: a row that an earlier start took
    // and that the record leaves out would pass for a fill of the last start's own.
    let counted = ahead.iter().all(|line| Some(line.session) <= last.ahead)
        && (behind.iter()).all(|line| Some(line.session) == last.open.session);
    if !counted {
        return Err(format!(
            "the step's record counts {} rows ahead of it, and the ledger's sessions part the starts elsewhere",
            ahead.len()
        ));
    }
    let ahead = Ledger {
        header: judging.ledger.header.clone(),
        lines: ahead.to_vec(),
    };
    whole(&pattern, &ahead)?;
    let code = result["reason_code"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let excused = judging.record.word != Word::None && code == "check:3";
    let stands = result["ok"] == true || excused;
    let mut account = None;
    let failing = match judging.wrong() {
        Some((rule, why)) => Some((rule.to_owned(), why)),
        None if !stands => {
            if code == "check:open" {
                judging.starts.iter().try_for_each(Account::stands)?;
            }
            Some((code, "the standing check's rule".to_owned()))
        }
        None => {
            let (failing, road) = judging.ruled()?;
            account = road;
            failing.map(|(rule, why)| (rule.to_owned(), why))
        }
    };
    match &failing {
        Some((rule, _)) => failed_as(&mut result, rule),
        None => {
            result["ok"] = true.into();
            result["reason_code"] = last.open.reason_code.as_str().into();
        }
    }
    report["result"] = result.clone();
    report["damage"] = json!({
        "record": judging.record,
        "starts": judging.starts.iter().map(Account::json).collect::<Vec<_>>(),
        "account": account,
        "judgment": {
            "ok": failing.is_none(),
            "rule": failing.as_ref().map(|(rule, _)| rule),
            "why": failing.as_ref().map(|(_, why)| why),
        },
    });
    Ok((report, result, clock))
}

pub(super) fn check_command(var: Var<'_>) -> i32 {
    let host = Host::system();
    let (word, exercise) = match given(var, &host) {
        Ok(given) => given,
        Err(why) => return usage(&why),
    };
    let seen = Seen {
        boot: host.instance_and_boot().map(|(_, boot)| boot),
        host_time: in_host_time(Path::new("/proc")).unwrap_or(false),
    };
    let seams = (commands::answering, commands::remote);
    checking(
        exercise,
        (0, word),
        &seen,
        seams,
        &mut clock_us,
        &mut Printed,
    )
}
