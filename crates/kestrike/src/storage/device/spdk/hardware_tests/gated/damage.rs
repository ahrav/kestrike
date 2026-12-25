//! Damage at rest. The command `damage` writes one unit of the cell's volume between a `stop` and the next `start`,
//! the owner of a start that was given a kind of damage writes the account of its load, and the crash exercise's
//! `check` holds the misses behind the damage to these two records.
//!
//! Invariants:
//!
//! - MARKED-DEVICE: `damage` writes only through the block node whose numbers are the exercise's namespace's and
//!   whose serial is the state directory's, and only behind a read of the marker in the node's last block that
//!   names the marker the command was given. The unit it writes ends inside the exercise's bytes, below that block.
//! - ONE-UNIT: a run writes one unit of 4,096 bytes, once, under the state directory's owner lock and with no unit
//!   of the cycle active. The unit passed the product's reader ahead of the write. A refusal ahead of the write
//!   leaves the volume and the state directory's records as they stood.
//! - PRODUCT-NAMES: the keys a damage record names are the product's own reading: a journal block's are those of
//!   the records with a part in it, and a checkpoint unit's are the entries that the slot reader held ahead of the
//!   write and lacks behind it.
//! - ACCOUNT-AHEAD-OF-OPEN: the owner of a start that was given a kind of damage writes its account ahead of the
//!   start's open record, accepted or refused, and serves no turn ahead of it.
//! - NAMED-OR-ACCOUNTED: behind a damage record a miss of a filled key passes only where the record names the key
//!   and no later session filled it, or where the load that lost it was refused and its account holds the refusal's
//!   code and a damage.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io::{self, Seek, SeekFrom, Write};
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::cell::binding::{Host, OwnerLock};
use super::super::cell::commands::{self, Var, own_euid, stated_as, told};
use super::super::cell::exercise::{
    Exercise, last_start, opening as opened, ordinals, record_name, reserved, serial_held,
};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::Ledger;
use super::super::cell::measure::{clock_us, read_label, tagged};
use super::super::cell::ops::key_bytes;
use super::super::cell::owner::{FORM, Opened, variant};
use super::super::cell::rules::Opening;
use super::super::cell::state;
use super::super::cell::tools::{Printed, sha256_of};
use super::super::cell::units::{Systemd, Units, named, prefix};
use super::check::failed_as;
use super::commands::{carried, usage};
use super::crash::filled;
use super::instants::{Given, INSTANT, line, recorded};
use super::reading::is_volume;
use super::sizing::{self, Wide};
use crate::failover::records::{Layout, ShardRecord, Suffix, VolumeRecord, delta_blocks};
use crate::host::incarnation::SHORT;
use crate::net::ownership::session_of;
use crate::storage::checkpoint::tests::Inline;
use crate::storage::checkpoint::{SlotLoad, SlotReader, UNIT_LEN, UnitDamage};
use crate::storage::device::BlockWrite;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::record::Crc32c;
use crate::storage::recovery::LoadLimits;
use crate::storage::recovery::delta::{
    Assembler, Block, BlockHole, Decoded, Record as Change, decode,
};
use crate::storage::store::{Key, StoreError};
use crate::storage::{EngineBudget, RecoveryReport, Storage};

/// The variable that names the marker the volume's last block must hold.
const MARKER: &str = "MARKER";
/// The first line of the marker's block.
const MARKED: &str = "CELL-MARKER 1\n";
/// The bytes of a unit's record header: a checkpoint unit's and a journal block's payload starts here.
const HEADER_LEN: usize = 116;
/// The verdict of the product's reader on a unit that passes every check.
const WHOLE: &str = "whole";
/// The state-directory entries that `damage` reserves: its record and the record's staging name.
const RESERVE: usize = 2;
/// The failure of a cycle that lost a fill with no record of the loss.
pub(super) const UNACCOUNTED: &str = "check:damage-unaccounted";

/// What `damage` does to a unit at rest: which unit it takes, and whether the unit then fails the check of its
/// record header or of its payload. A record holds a kind as its word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) enum Kind {
    UnitHeader,
    UnitChunk,
    BlockHeader,
    BlockChunk,
}

impl Kind {
    pub(crate) const ALL: [Self; 4] = [
        Self::UnitHeader,
        Self::UnitChunk,
        Self::BlockHeader,
        Self::BlockChunk,
    ];

    pub(crate) fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.word() == word)
    }

    /// `given` reads the kind that the instant's variable names for `damage`.
    ///
    /// # Errors
    ///
    /// The variable's name with the kinds, for an unset variable and for every other word.
    fn given(var: Var<'_>) -> Result<Self, String> {
        let word = Reader(var).set(INSTANT)?;
        let kind = word.as_deref().and_then(Self::parse);
        kind.ok_or_else(|| {
            let words = Self::ALL.map(Self::word).join(", ");
            format!("{}: damage takes one of {words}", Reader::name(INSTANT))
        })
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::UnitHeader => "checkpoint-unit-header",
            Self::UnitChunk => "checkpoint-unit-chunk",
            Self::BlockHeader => "journal-block-header",
            Self::BlockChunk => "journal-block-chunk",
        }
    }

    /// The bytes that replace `unit`: zeros for a header kind, and for a chunk kind `unit` with the first byte
    /// behind its record header flipped.
    fn damaged(self, unit: &[u8; UNIT_LEN]) -> [u8; UNIT_LEN] {
        match self {
            Self::UnitHeader | Self::BlockHeader => [0; UNIT_LEN],
            Self::UnitChunk | Self::BlockChunk => {
                let mut flipped = *unit;
                flipped[HEADER_LEN] ^= 0xff;
                flipped
            }
        }
    }
}

impl TryFrom<String> for Kind {
    type Error = String;

    fn try_from(word: String) -> Result<Self, String> {
        Self::parse(&word).ok_or_else(|| format!("{word:?} names no kind of damage"))
    }
}

impl From<Kind> for String {
    fn from(kind: Kind) -> Self {
        kind.word().to_owned()
    }
}

/// The journal suffix a damage record states, as the store's shard record held it when `damage` read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stated {
    pub(crate) session: u64,
    pub(crate) start: u64,
    pub(crate) certified: u64,
    pub(crate) end: u64,
}

impl From<Suffix> for Stated {
    fn from(suffix: Suffix) -> Self {
        Self {
            session: suffix.session,
            start: suffix.start,
            certified: suffix.certified,
            end: suffix.end,
        }
    }
}

/// The record `cell-damage.<ordinal>`: what `damage` wrote behind the tenure of start `ordinal`, the last start of
/// the cycle when it ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Damage {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    pub(crate) kind: Kind,
    /// The byte of the volume that the written unit starts at.
    pub(crate) offset: u64,
    /// The checkpoint slot and its unit that were written; null for a journal kind.
    pub(crate) slot: Option<u32>,
    pub(crate) unit: Option<u32>,
    /// The journal blocks that were written, by LSN; empty for a checkpoint kind.
    pub(crate) blocks: Vec<u64>,
    /// The unit count of the checkpoint that the shard record names; null where it names none.
    pub(crate) units: Option<u32>,
    pub(crate) cut: u64,
    /// The shard record's last suffix; null where it holds none.
    pub(crate) suffix: Option<Stated>,
    /// The pattern's keys that the product's reader names on the unit, in rising order.
    pub(crate) keys: Vec<u64>,
    /// The verdict of the product's reader on the unit ahead of the write and behind it: [`WHOLE`], or the row of
    /// the recovery's corruption table.
    pub(crate) ahead: String,
    pub(crate) behind: String,
}

impl Damage {
    /// `all` returns the damage records of `base`'s cycle that starts below `last` stand behind, by rising ordinal.
    ///
    /// # Errors
    ///
    /// `all` returns the failure of the listing, [`recorded`]'s refusal of a record, and an error for a record
    /// that the listing named and that is absent at its read.
    pub(super) fn all(dir: &Path, base: &Base, last: u64) -> Result<Vec<Self>, String> {
        let unlisted = |error: io::Error| format!("the damage records: {:?}", error.kind());
        let mut listed = ordinals(dir, "damage").map_err(unlisted)?;
        listed.retain(|ordinal| *ordinal < last);
        listed.sort_unstable();
        let read = |ordinal| {
            recorded(dir, "damage", ordinal, base)?
                .ok_or_else(|| format!("{} left its name", record_name("damage", ordinal)))
        };
        listed.into_iter().map(read).collect()
    }
}

/// The ten counts of a load, in the words of the recovery's record line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub(crate) struct Counts {
    pub(crate) installed: u64,
    pub(crate) omitted: u64,
    pub(crate) failed_units: u64,
    pub(crate) unread_units: u64,
    pub(crate) suffix_damage: u64,
    pub(crate) suffix_tails: u64,
    pub(crate) suffix_dropped: u64,
    pub(crate) suffix_unread: u64,
    pub(crate) slot_superseded: u64,
    pub(crate) slot_withheld: u64,
}

/// The first unit damage of a load: the unit, which a count mismatch of unit 0 names as 0, and its row of the
/// recovery's corruption table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct First {
    pub(crate) unit: u32,
    pub(crate) row: String,
}

impl From<&UnitDamage> for First {
    fn from(damage: &UnitDamage) -> Self {
        let (unit, row) = match damage {
            UnitDamage::Header { unit, .. } => (*unit, "unit-header"),
            UnitDamage::Chunk { unit } => (*unit, "unit-chunk"),
            UnitDamage::Content { unit } => (*unit, "unit-content"),
            UnitDamage::Units { .. } => (0, "unit-count"),
            UnitDamage::Unread { unit } => (*unit, "unit-unread"),
        };
        let row = row.to_owned();
        Self { unit, row }
    }
}

/// The record `cell-account.<ordinal>`: what the load of start `ordinal` kept and lost, by the recovery's own
/// report. The owner of a start that was given a kind of damage writes it, whatever its open came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Account {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    pub(crate) kind: Kind,
    /// Null where the open was refused ahead of any load, so no recovery reported one.
    pub(crate) counts: Option<Counts>,
    /// The slot's first unit damage; null where the load read none.
    pub(crate) first: Option<First>,
    /// The class of the check that refused the load, as the recovery names it; null for a load that was not
    /// refused.
    pub(crate) cause: Option<String>,
    /// The reason code of a refused open and the word of its fall back; null behind an accepted open.
    pub(crate) refusal: Option<String>,
    pub(crate) fallback: Option<String>,
}

impl Account {
    fn of((base, ordinal, kind): (&Base, u64, Kind), report: Option<&RecoveryReport>) -> Self {
        let warm = report.map(|report| &report.warm);
        let counts = warm.map(|warm| Counts {
            installed: warm.installed,
            omitted: warm.omitted,
            failed_units: warm.failed_units.into(),
            unread_units: warm.unread_units.into(),
            suffix_damage: warm.suffix_damage.into(),
            suffix_tails: warm.suffix_tails.into(),
            suffix_dropped: warm.suffix_dropped,
            suffix_unread: warm.suffix_unread,
            slot_superseded: warm.slot_superseded,
            slot_withheld: warm.slot_withheld,
        });
        Self {
            form: FORM,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            kind,
            counts,
            first: warm.and_then(|warm| warm.first_damage.as_ref().map(First::from)),
            cause: warm.and_then(|warm| Some(format!("{:?}", warm.cause?))),
            refusal: None,
            fallback: None,
        }
    }

    /// `read` returns the account of start `ordinal`, as [`recorded`] reads it, and `None` where none stands: the
    /// start was given no kind of damage, or its owner ended ahead of the record.
    pub(super) fn read(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<Self>, String> {
        recorded(dir, "account", ordinal, base)
    }

    /// Whether the account gives a refused open's loss a cause: it holds the refusal's code and a damaged unit or
    /// a damaged suffix.
    fn accounts(&self) -> bool {
        let damaged = (self.counts).is_some_and(|counts| {
            [
                counts.failed_units,
                counts.unread_units,
                counts.suffix_damage,
            ] != [0; 3]
        });
        self.refusal.is_some() && (damaged || self.first.is_some())
    }
}

/// The account that the tenure on this thread owes.
struct Owing {
    base: Base,
    ordinal: u64,
    kind: Kind,
    /// The account that the tenure published at its first serving turn.
    published: Option<Account>,
}

thread_local! {
    /// It holds nothing unless [`owing`] installed one, which the gated `owner` command does for a start that was
    /// given a kind of damage.
    static OWING: RefCell<Option<Owing>> = const { RefCell::new(None) };
}

/// Removes its thread's owed account and the plant of the short bring-up's report at its drop, on return and on
/// unwind.
#[must_use = "the thread's owed account is removed when this guard drops"]
pub(crate) struct Owes(std::marker::PhantomData<*const ()>);

impl Drop for Owes {
    fn drop(&mut self) {
        OWING.take();
        SHORT.set(None);
    }
}

/// `owing` has the tenure that runs next on the calling thread write the account of start `ordinal`. It plants
/// [`SHORT`], so a bring-up that ends short of `Live` leaves its recovery's report for a refused open's account.
pub(crate) fn owing(base: &Base, ordinal: u64, kind: Kind) -> Owes {
    SHORT.set(Some(None));
    OWING.set(Some(Owing {
        base: base.clone(),
        ordinal,
        kind,
        published: None,
    }));
    Owes(std::marker::PhantomData)
}

/// The publisher of a tenure's records, as the tenure hands it: a record's name and its bytes.
type Publish<'p> = &'p dyn Fn(&str, &[u8]) -> io::Result<()>;

/// `served` publishes the account of a load whose open was accepted, at the tenure's first serving turn and at no
/// other. With no account owed it reads [`OWING`] and calls neither `report` nor `publish`.
///
/// # Errors
///
/// The record's name with the kind of the publication's failure. The tenure ends on it ahead of its open record.
pub(super) fn served(
    report: impl FnOnce() -> RecoveryReport,
    publish: Publish<'_>,
) -> Result<(), String> {
    OWING.with_borrow_mut(|owing| {
        let Some(owing) = owing.as_mut().filter(|owing| owing.published.is_none()) else {
            return Ok(());
        };
        let of = (&owing.base, owing.ordinal, owing.kind);
        let account = Account::of(of, Some(&report()));
        publish_account(&account, publish)?;
        owing.published = Some(account);
        Ok(())
    })
}

/// `refused` publishes the account of a refused open: the refusal's `code`, the word of its fall back and what the
/// recovery's report states of the load. That report is the one a bring-up short of `Live` left in [`SHORT`], or
/// the one of the account that the same tenure published at its first serving turn, which this account replaces.
/// With no account owed it reads [`OWING`] alone.
///
/// # Errors
///
/// The record's name with the kind of the publication's failure.
pub(super) fn refused(
    (code, fallback): (&str, Option<&str>),
    publish: Publish<'_>,
) -> Result<(), String> {
    OWING.with_borrow(|owing| {
        let Some(owing) = owing else {
            return Ok(());
        };
        let of = (&owing.base, owing.ordinal, owing.kind);
        let short = || Account::of(of, SHORT.get().flatten().as_ref());
        let account = Account {
            refusal: Some(code.to_owned()),
            fallback: fallback.map(str::to_owned),
            ..owing.published.clone().unwrap_or_else(short)
        };
        publish_account(&account, publish)
    })
}

fn publish_account(account: &Account, publish: Publish<'_>) -> Result<(), String> {
    let name = record_name("account", account.ordinal);
    publish(&name, line(account).as_bytes()).map_err(|error| format!("{name}: {:?}", error.kind()))
}

/// The volume as `damage` reaches it: an opened node, read and written one unit at a time through a buffer aligned
/// for direct I/O.
pub(crate) struct Volume {
    file: std::fs::File,
    buffer: Vec<u8>,
    at: usize,
}

impl Volume {
    pub(crate) fn over(file: std::fs::File) -> Self {
        let buffer = vec![0_u8; 2 * UNIT_LEN];
        let at = buffer.as_ptr().align_offset(UNIT_LEN);
        Self { file, buffer, at }
    }

    /// `opened` opens the kernel's node `namespace` of `host` for reads and writes with direct I/O, following no
    /// link, and admits it only as the volume `serial` ([`is_volume`]).
    pub(super) fn opened(host: &Host, namespace: &str, serial: &str) -> Result<Self, String> {
        let unopened = |error: io::Error| {
            format!(
                "the node {namespace} does not open: {}",
                read_label(Err(error))
            )
        };
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_DIRECT | libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(host.dev().join(namespace))
            .map_err(unopened)?;
        let meta = file.metadata().map_err(unopened)?;
        let block = meta.file_type().is_block_device();
        is_volume(host, (namespace, serial), (meta.rdev(), block))?;
        Ok(Self::over(file))
    }

    fn bytes(&mut self) -> Result<u64, String> {
        (self.file.seek(SeekFrom::End(0)))
            .map_err(|error| format!("the volume's size: {}", read_label(Err(error))))
    }

    fn aligned(&mut self) -> &mut [u8] {
        &mut self.buffer[self.at..self.at + UNIT_LEN]
    }

    fn unit(&mut self, start: u64) -> Result<[u8; UNIT_LEN], String> {
        let (at, end) = (self.at, self.at + UNIT_LEN);
        match self.file.read_at(&mut self.buffer[at..end], start) {
            Ok(UNIT_LEN) => {}
            read => return Err(format!("the read at byte {start}: {}", read_label(read))),
        }
        let mut unit = [0; UNIT_LEN];
        unit.copy_from_slice(self.aligned());
        Ok(unit)
    }

    /// `write` writes `unit` at byte `start` and syncs the volume.
    fn write(&mut self, start: u64, unit: &[u8; UNIT_LEN]) -> Result<(), String> {
        self.aligned().copy_from_slice(unit);
        let (at, end) = (self.at, self.at + UNIT_LEN);
        let written = self.file.write_all_at(&self.buffer[at..end], start);
        (written.and_then(|()| self.file.sync_all()))
            .map_err(|error| format!("the write at byte {start}: {}", read_label(Err(error))))
    }

    /// `marked` holds the volume to the cell's marker: its last whole block, which lies at or above `cap`, holds
    /// the line [`MARKED`], a JSON object of the members `cell`, `marker` and `slot` whose `marker` is the text
    /// `marker`, and zeros behind it.
    fn marked(&mut self, marker: &str, cap: u64) -> Result<(), String> {
        let unit = UNIT_LEN as u64;
        let last = (self.bytes()? / unit)
            .checked_sub(1)
            .map(|last| last * unit);
        let last = last.filter(|last| *last >= cap);
        let last =
            last.ok_or("the volume holds no block above the exercise's bytes for its marker")?;
        let block = self.unit(last)?;
        let len = block
            .iter()
            .rposition(|byte| *byte != 0)
            .map_or(0, |at| at + 1);
        let stated = std::str::from_utf8(&block[..len]).ok();
        let object = stated.and_then(|text| text.strip_prefix(MARKED));
        let object = object.and_then(|text| serde_json::from_str::<Value>(text).ok());
        let members = object.as_ref().and_then(Value::as_object);
        let formed = members.filter(|members| {
            members.len() == 3 && members.contains_key("cell") && members.contains_key("slot")
        });
        let formed = formed.ok_or("the volume's last block holds no marker")?;
        match formed.get("marker").and_then(Value::as_str) == Some(marker) {
            true => Ok(()),
            false => Err("the volume's marker is another than the command's".to_owned()),
        }
    }
}

/// The unit a run writes: a data unit of the named slot, or a journal block of the last suffix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Unit { slot: u32, unit: u32 },
    Block { lsn: u64 },
}

/// `chosen` picks the unit that `kind` takes of the volume that `record` and `layout` describe, with its first byte:
/// the last data unit of the named checkpoint, or the middle block of the last suffix's certified blocks at or
/// above the cut.
///
/// # Errors
///
/// The reason there is no such unit, and the refusal of one that ends past `cap`.
fn chosen(
    kind: Kind,
    (record, layout): (&ShardRecord, &Layout),
    cap: u64,
) -> Result<(Place, u64), String> {
    let (place, unit) = match kind {
        Kind::UnitHeader | Kind::UnitChunk => {
            let named = (record.checkpoint).ok_or("the shard record names no checkpoint")?;
            let unit = named.units.saturating_sub(1);
            if unit == 0 {
                return Err("the named checkpoint holds unit 0 alone".to_owned());
            }
            let slot = named.slot;
            (Place::Unit { slot, unit }, layout.prefix_unit(slot, unit))
        }
        Kind::BlockHeader | Kind::BlockChunk => {
            let suffix = record.ancestry.as_slice().last();
            let range = suffix.map(|suffix| suffix.start.max(record.cut)..suffix.certified);
            let range = range.filter(|range| !range.is_empty());
            let range = range.ok_or("no journal block lies at or above the cut and certified")?;
            let lsn = range.start + (range.end - range.start) / 2;
            (Place::Block { lsn }, block_at(layout, lsn))
        }
    };
    let offset = unit.and_then(|unit| unit.checked_mul(UNIT_LEN as u64));
    let inside = |offset: &u64| {
        offset
            .checked_add(UNIT_LEN as u64)
            .is_some_and(|end| end <= cap)
    };
    let offset = offset.filter(inside);
    let offset =
        offset.ok_or_else(|| format!("{place:?} lies outside the exercise's {cap} bytes"))?;
    Ok((place, offset))
}

/// The prefix unit of the journal block `lsn`, in the delta region that ends the prefix; `None` for a layout with no
/// such region.
fn block_at(layout: &Layout, lsn: u64) -> Option<u64> {
    let region = delta_blocks(layout);
    lsn.checked_rem(region).map(|at| layout.units - region + at)
}

/// What the product's readers read the volume by: the shard record and the layout the store holds, the storage that
/// the gated sizing builds over that layout, and the session that the next start's tenure reads under.
struct Reads<'r> {
    record: &'r ShardRecord,
    layout: &'r Layout,
    storage: &'r Storage<TestPlatform>,
    reader: u64,
}

impl Reads<'_> {
    /// `slot` is the slot reader's load of the named checkpoint and the suffixes behind it, as a warm attach of the
    /// next tenure builds and drives it. The kind `ebs` writes the atomic block encoding alone.
    fn slot(&self, volume: &mut Volume) -> Result<SlotLoad, String> {
        let (record, storage) = (self.record, self.storage);
        let named = record
            .checkpoint
            .ok_or("the shard record names no checkpoint")?;
        let descriptor = storage.pool.descriptor();
        let index = storage
            .index()
            .ok_or("the sizing's storage holds no index")?;
        let limits = LoadLimits {
            payload_start: 0,
            payload_end: descriptor.geometry.payload_units(),
            reserve_units: storage.pool.image.reserve_units,
            slot_count: descriptor.slot_count,
            n_max: self.layout.entries as usize,
            record_chunk_len: storage.record.chunk_len(),
        };
        let mut slot = SlotReader::with_read_len(
            (Crc32c::detect(), BlockWrite::Atomic),
            self.layout,
            record.shard,
            (named, record.cut, record.ancestry.as_slice()),
            self.reader,
            (limits, &EngineBudget::unlimited()),
            (index.hasher.clone(), index.geometry.enabled().len()),
            UNIT_LEN as u64,
        )
        .map_err(|refusal| format!("the slot reader: {refusal:?}"))?;
        while !slot.done() {
            let range = slot.next_read().ok_or("the slot reader issues no read")?;
            slot.complete(range, &volume.unit(range.start())?);
        }
        Ok(slot.load())
    }

    /// `block` reads the journal block `lsn` of `suffix` and hands `with` its parts, or the hole that the journal's
    /// block reader finds.
    fn block<T>(
        &self,
        volume: &mut Volume,
        (suffix, lsn): (&Suffix, u64),
        with: impl FnOnce(Result<Decoded<'_>, BlockHole>) -> T,
    ) -> Result<T, String> {
        let at = block_at(self.layout, lsn).ok_or("the layout holds no journal block")?;
        let unit = volume.unit(at * UNIT_LEN as u64)?;
        let block = Block {
            shard: self.record.shard,
            session: suffix.session,
            lsn,
        };
        let decoded = decode(Crc32c::detect(), block, self.reader, &unit, Vec::new());
        Ok(with(decoded))
    }

    /// `keys_on` returns the keys of each record of `suffix` with a part in block `lsn`, by the journal's record
    /// decoder. A record can span blocks, so it reads from the first block that a replay reads to the block that
    /// ends the last such record.
    fn keys_on(&self, volume: &mut Volume, (suffix, lsn): (&Suffix, u64)) -> Result<Keys, String> {
        let (mut assembler, mut keys) = (Assembler::default(), Keys::new());
        // The first block of the record that the blocks read so far leave open.
        let mut begun = None;
        for at in suffix.start.max(self.record.cut)..suffix.end {
            if at > lsn && begun.is_none() {
                break;
            }
            self.block(volume, (suffix, at), |parts| {
                let Some(parts) = parts.ok().filter(|parts| assembler.admit(parts).is_ok()) else {
                    assembler.reset();
                    begun = None;
                    return;
                };
                for (head, body) in parts {
                    let first = *begun.get_or_insert(at);
                    let whole = assembler.feed((head, body)).ok().flatten();
                    if head.index + 1 == head.count {
                        begun = None;
                    }
                    let change = whole.and_then(|body| Change::decode(head.kind, &body));
                    if let Some(change) = change.filter(|_| (first..=at).contains(&lsn)) {
                        keys.extend(match change {
                            Change::Insert(entry) => vec![entry.key],
                            Change::Remove { identity, .. } => vec![identity.key],
                            Change::Replace { old, new, .. } => vec![old.key, new.key],
                        });
                    }
                }
            })?;
        }
        Ok(keys)
    }
}

/// Cache keys, as the product's records hold them.
type Keys = BTreeSet<[u8; 32]>;

/// The verdict of the journal's block reader: [`WHOLE`], or the hole's row of the recovery's corruption table.
fn block_row(parts: Result<Decoded<'_>, BlockHole>) -> &'static str {
    match parts {
        Ok(_) => WHOLE,
        Err(BlockHole::Header(_)) => "block-header",
        Err(BlockHole::Chunk) => "block-chunk",
        Err(BlockHole::Content) => "block-content",
        Err(BlockHole::Unread) => "block-unread",
        Err(BlockHole::Closed) => "suffix-closed",
    }
}

/// The keys of the entries that `load` holds.
fn held(load: &SlotLoad) -> Keys {
    let chunks = load.shards.iter().flatten();
    let entries = chunks.flat_map(|chunk| chunk.placed().map(|(_, entry, _)| entry.identity.key));
    entries.collect()
}

/// `made` runs the product's reader on the chosen unit, writes `kind`'s damage over it and runs the reader again.
/// It returns the reader's two verdicts on the unit and the keys that the reader names on it.
///
/// # Errors
///
/// Ahead of the write: a unit that fails its reader, a load that does not install, and a read's failure. From the
/// write on: the write's failure, with the volume's status, and a unit that still passes its reader.
fn made(
    volume: &mut Volume,
    kind: Kind,
    reads: &Reads<'_>,
    (place, offset): (Place, u64),
) -> Result<((String, String), Keys), String> {
    let passes = |row: &str| format!("{place:?} reads {row} ahead of the write");
    let ahead = match place {
        Place::Unit { .. } => {
            let load = reads.slot(volume)?;
            if let Some(damage) = &load.damage {
                return Err(passes(&First::from(&damage.first).row));
            }
            if load.verdict.is_err() || !load.installable() {
                return Err("the named checkpoint and its suffixes do not load".to_owned());
            }
            Ahead::Slot(held(&load))
        }
        Place::Block { lsn } => {
            let suffix = *reads.record.ancestry.as_slice().last().ok_or("no suffix")?;
            let row = reads.block(volume, (&suffix, lsn), block_row)?;
            if row != WHOLE {
                return Err(passes(row));
            }
            Ahead::Block(suffix, lsn, reads.keys_on(volume, (&suffix, lsn))?)
        }
    };
    let unit = volume.unit(offset)?;
    volume.write(offset, &kind.damaged(&unit))?;
    let (row, keys) = match ahead {
        Ahead::Slot(ahead) => {
            let load = reads.slot(volume)?;
            let row = load
                .damage
                .as_ref()
                .map(|damage| First::from(&damage.first).row);
            let keys = ahead.difference(&held(&load)).copied().collect();
            (row.unwrap_or_else(|| WHOLE.to_owned()), keys)
        }
        Ahead::Block(suffix, lsn, keys) => {
            let row = reads.block(volume, (&suffix, lsn), block_row)?;
            (row.to_owned(), keys)
        }
    };
    match row == WHOLE {
        true => Err(format!("{place:?} was written and still passes its reader")),
        false => Ok(((WHOLE.to_owned(), row), keys)),
    }
}

/// What the product's reader read of the chosen unit ahead of the write: the keys of the slot's load, or the
/// journal block with the keys on it.
enum Ahead {
    Slot(Keys),
    Block(Suffix, u64, Keys),
}

pub(crate) fn damage_command(var: Var<'_>) -> i32 {
    let host = Host::system();
    let read = Kind::given(var).and_then(|kind| {
        let exercise = stated_as(var, (0, (own_euid(), &host)))?;
        let marker = Reader(var).text(MARKER)?;
        Ok((kind, exercise, marker))
    });
    let (kind, exercise, marker) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let mut units = Systemd::new(exercise.base.limit_s);
    let open = |namespace: &str, serial: &str| Volume::opened(&host, namespace, serial);
    let given = (kind, marker.as_str());
    damaging(
        &exercise,
        0,
        given,
        (&mut units, &mut clock_us),
        open,
        &mut Printed,
    )
}

/// `damaging` damages one unit of the cell's volume at rest, in the directory that its hold of the state directory
/// pins, and prints `DAMAGE` with the record it published.
///
/// It exits 2 for a state directory it cannot hold, and 1 for every other refusal and failure, each with its
/// reason on the error stream, no line and no record.
pub(super) fn damaging(
    exercise: &Exercise,
    owner: u32,
    given: (Kind, &str),
    (units, clock): (&mut dyn Units, &mut dyn FnMut() -> Option<u64>),
    open: impl FnOnce(&str, &str) -> Result<Volume, String>,
    out: &mut impl Write,
) -> i32 {
    let hold = match commands::state_held(&exercise.base.state, owner) {
        Ok(hold) => hold,
        Err(why) => return usage(&why),
    };
    let mut exercise = exercise.clone();
    exercise.base.state = commands::pinned(&hold);
    let record = damaged(&exercise, given, (units, clock), open);
    let printed = record.and_then(|record| {
        let unprinted = |error: io::Error| format!("standard output: {:?}", error.kind());
        tagged(out, "DAMAGE", line(&record).trim_end()).map_err(unprinted)
    });
    match printed {
        Ok(()) => 0,
        Err(why) => {
            told(format_args!("{why}"));
            1
        }
    }
}

/// `damaged` takes the steps of [`damaging`] under the state directory's owner lock, which it holds from ahead of
/// its listing of the cycle's units to its record's publication, so no start binds the volume meanwhile.
///
/// # Errors
///
/// The reason of the step that refuses or fails. One that follows the write says that the unit was written.
fn damaged(
    exercise: &Exercise,
    (kind, marker): (Kind, &str),
    (units, clock): (&mut dyn Units, &mut dyn FnMut() -> Option<u64>),
    open: impl FnOnce(&str, &str) -> Result<Volume, String>,
) -> Result<Damage, String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let lock = OwnerLock::acquire(dir)
        .map_err(|error| format!("the state directory's owner lock: {:?}", error.kind()))?;
    let limit = clock().and_then(|now| now.checked_add(base.limit_s.checked_mul(1_000_000)?));
    let live = units.active(&prefix(base), limit.ok_or("the clock")?)?;
    if !live.is_empty() {
        return Err(format!("the unit {} is still active", named(&live)));
    }
    let serial = serial_held(dir, base)?;
    let namespace = base.device.file_name().and_then(|name| name.to_str());
    let namespace = namespace.ok_or("the device's name")?;
    let ordinal = last_start(dir).map_err(|error| format!("the starts: {:?}", error.kind()))?;
    let name = record_name("damage", ordinal);
    if ordinal == 0 || recorded::<Damage>(dir, "damage", ordinal, base)?.is_some() {
        return Err(format!("{name} stands, or no start of the cycle does"));
    }
    reserved(dir, "damage", RESERVE)?;
    let (mut client, (shard, ..)) = crate::soak::gated_client(&lock.0)?;
    let unread = |error: StoreError| format!("the store: StoreError::{}", variant(&error));
    let read = client
        .read::<ShardRecord>(Key::Shard(shard))
        .map_err(unread)?;
    let record = read.value();
    let volume = client
        .read::<VolumeRecord>(Key::Volume(record.active))
        .map_err(unread)?;
    let layout = volume.value().layout;
    let (place, offset) = chosen(kind, (record, &layout), base.bytes)?;
    let mut volume = open(namespace, &serial)?;
    volume.marked(marker, base.bytes)?;
    let workload = exercise.snapshot()?;
    let (pattern, width) = carried(exercise, &sha256_of(&workload), &Given::default(), None)?;
    let (_, shape) = exercise.shaped(&workload, None)?;
    let wide = Wide {
        shape: &shape,
        width,
    };
    let storage = sizing::storage(&wide, pattern, &layout)?;
    let attempt = record
        .attempts
        .checked_add(1)
        .and_then(|next| next.checked_mul(2));
    let generation = u32::try_from(record.generation.get()).ok();
    let reader = generation
        .zip(attempt)
        .ok_or("the shard record's attempts are spent")?;
    let reads = Reads {
        record,
        layout: &layout,
        storage: &storage,
        reader: session_of(reader.0, reader.1),
    };
    let ((ahead, behind), keys) = made(&mut volume, kind, &reads, (place, offset))?;
    let (slot, unit, blocks) = match place {
        Place::Unit { slot, unit } => (Some(slot), Some(unit), Vec::new()),
        Place::Block { lsn } => (None, None, vec![lsn]),
    };
    let damage = Damage {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal,
        kind,
        offset,
        slot,
        unit,
        blocks,
        units: record.checkpoint.map(|named| named.units),
        cut: record.cut,
        suffix: record.ancestry.as_slice().last().copied().map(Stated::from),
        keys: (0..exercise.keys)
            .filter(|key| keys.contains(&key_bytes(*key)))
            .collect(),
        ahead,
        behind,
    };
    state::lodged_first(dir, &name, line(&damage).as_bytes()).map_err(|error| {
        let kind = error.kind();
        format!("the unit at byte {offset} was written, and {name} did not publish: {kind:?}")
    })?;
    Ok(damage)
}

/// What a cycle's records state of damage behind the start that `check` judged, `last`.
pub(super) struct Behind {
    /// The cycle's damage records below `last`, each with the session under which the start it stands behind
    /// opened; null for a start whose open names none.
    damages: Vec<(Damage, Option<u64>)>,
    /// The account of `last`.
    account: Option<Account>,
    /// The account of the latest start below `last` and behind the first damage whose open was refused.
    refused: Option<Account>,
}

impl Behind {
    /// `read` returns `None` for a cycle that this module's rule does not judge: no damage record stands below
    /// `last`, and `last` holds no account, so it was given no kind of damage.
    ///
    /// # Errors
    ///
    /// The refusal of a record it reads, and an error for a start of a damage record with no open record.
    pub(super) fn read(dir: &Path, base: &Base, last: u64) -> Result<Option<Self>, String> {
        let any_launch = Base {
            launch: None,
            ..base.clone()
        };
        let account = Account::read(dir, base, last)?;
        let mut damages = Vec::new();
        for damage in Damage::all(dir, base, last)? {
            let name = record_name("open", damage.ordinal);
            let open = opened(dir, damage.ordinal, &any_launch)?;
            let (open, _) = open.ok_or_else(|| format!("{name} does not stand"))?;
            damages.push((damage, open.session));
        }
        let Some(first) = damages.first().map(|(damage, _)| damage.ordinal) else {
            let undamaged = |account| Self {
                damages,
                account: Some(account),
                refused: None,
            };
            return Ok(account.map(undamaged));
        };
        let unlisted = |error: io::Error| format!("the open records: {:?}", error.kind());
        let mut opens = ordinals(dir, "open").map_err(unlisted)?;
        opens.retain(|ordinal| (first + 1..last).contains(ordinal));
        opens.sort_unstable();
        let mut refused = None;
        for ordinal in opens {
            let open = opened(dir, ordinal, &any_launch)?;
            if open.is_some_and(|(open, _)| open.open == Opened::Refused) {
                refused = Account::read(dir, base, ordinal)?;
            }
        }
        Ok(Some(Self {
            damages,
            account,
            refused,
        }))
    }

    /// Why the cycle is no result: its start was given a kind of damage and none was made.
    pub(super) fn unmade(&self) -> Option<String> {
        let given = self.account.as_ref().filter(|_| self.damages.is_empty());
        let kind = given.map(|account| account.kind.word());
        kind.map(|kind| {
            format!("the start was given {kind}, and no damage record of the cycle stands")
        })
    }

    /// Whether a damage record names `key`, whose last ledger row stands under `session`, for a miss of that row:
    /// the record stands behind the tenure that wrote the row or a later one, so a fill that the owner
    /// acknowledged behind the damage is excused by no record of it.
    fn names(&self, key: u64, session: u64) -> bool {
        self.damages.iter().any(|(damage, own)| {
            damage.keys.contains(&key) && own.is_some_and(|own| session <= own)
        })
    }

    /// `ruled` holds the misses of the judged start to the damage and account records in the place of the standing
    /// rules on a missed fill and on the open, `check:3` and `check:open`: it sets `result` and returns the
    /// report's member. `missed` holds the keys whose first read by the standing check missed. Behind a warm open
    /// each filled key that missed must be named. Behind a refused open its own account, and behind a cold one the
    /// account of the refused start ahead of it, must give the loss a cause, which every miss then has. Every other
    /// standing failure stays as it reads. The kind of the open is stated and not judged.
    pub(super) fn ruled(
        &self,
        opening: &Opening,
        (ledger, missed): (&Ledger, &BTreeSet<u64>),
        result: &mut Value,
    ) -> Value {
        let missed = (filled(ledger).into_iter()).filter(|(key, _)| missed.contains(key));
        let lost: BTreeSet<u64> = missed.map(|(key, _)| key).collect();
        let named = |key: &u64| {
            let row = ledger.last(*key);
            row.is_some_and(|row| self.names(*key, row.session))
        };
        let (named, unnamed): (Vec<u64>, Vec<u64>) = lost.into_iter().partition(named);
        let account = match opening.open {
            Opened::Warm | Opened::Refused => self.account.as_ref(),
            Opened::Cold => self.refused.as_ref(),
        };
        let accounted = match opening.open {
            Opened::Warm => unnamed.is_empty(),
            Opened::Cold | Opened::Refused => account.is_some_and(Account::accounts),
        };
        let code = result["reason_code"].as_str();
        let replaced = code.is_some_and(|code| ["check:3", "check:open"].contains(&code));
        if result["ok"] == true || replaced {
            match accounted {
                true => {
                    result["ok"] = true.into();
                    result["reason_code"] = opening.reason_code.as_str().into();
                }
                false => failed_as(result, UNACCOUNTED),
            }
        }
        let records = self
            .damages
            .iter()
            .map(|(damage, _)| json!({"ordinal": damage.ordinal, "kind": damage.kind.word()}));
        json!({
            "records": records.collect::<Vec<_>>(),
            "open": opening.open.word(),
            "fallback": account.and_then(|account| account.fallback.as_deref()),
            "account": account,
            "named": named,
            "unnamed": unnamed,
        })
    }
}
