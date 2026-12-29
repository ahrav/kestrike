//! Damage of the cell's volume. The command `damage` writes one unit between a `stop` and the next `start`, or every
//! journal block above the certified end between a `kill` and the next `start`. The owner of a start that was given a
//! kind of damage at rest writes the account of its load, and the crash exercise's `check` holds the misses behind
//! the damage to these two records.
//!
//! Invariants:
//!
//! - MARKED-DEVICE: `damage` writes only through the block node whose numbers are the exercise's namespace's and
//!   whose serial is the state directory's, and only behind a read of the marker in the node's last block that
//!   names the marker the command was given. The unit it writes ends inside the exercise's bytes, below that block.
//!   The open of the node is exclusive, as the product's bind opens it: the kernel refuses it while a mount, a swap
//!   area or another holder claims the disk or one of its partitions.
//! - ONE-UNIT: a run writes one unit of 4,096 bytes at rest, once, and behind a kill each journal block from the
//!   stated end through the head of the killed owner's record, once each. It runs under the state directory's
//!   lifecycle lock and its owner lock and with no unit of the cycle active. Each unit that an owner wrote passed
//!   the product's reader ahead of the first write. A refusal ahead of the run's trace leaves the volume and the
//!   state directory's records as they stood.
//! - TRACE-AHEAD: a run lodges `cell-damage.<ordinal>` ahead of its first write as a line that is no record, its
//!   trace, and puts the record in the trace's place behind its re-read of each written unit. A run that fails or
//!   ends between the two leaves the trace. A later run behind the same start refuses it, and so does the crash
//!   exercise's `check` of each later start, as it refuses every damage record that is none: a unit was written, or
//!   may be, and no record states it, so `check` passes no start and fails none for a miss. An entry at the
//!   record's staging name refuses the run ahead of the trace, and so ahead of the first write.
//! - PRODUCT-NAMES: the keys that a record of damage at rest names are the product's own reading: a journal block's
//!   are those of the records with a part in it, and a checkpoint unit's are the entries that the slot reader held
//!   ahead of the write and lacks behind it. Of a checkpoint unit the record names such a key only where its bytes
//!   stood in the unit ahead of the write: a key that the reader lost with no row on the unit stays unnamed.
//! - ACCOUNT-AHEAD-OF-OPEN: the tenure of a start that was given a kind of damage writes its account ahead of the
//!   start's open record, and serves no turn ahead of it. A refused open is recorded also where that write failed. A
//!   start that is refused ahead of its tenure, at its binding for one, writes none.
//! - NAMED-OR-ACCOUNTED: behind a damage record and a warm open a miss of a filled key passes only where the record
//!   names the key and no later session filled it. Behind a refused open every miss passes only where that start's
//!   account holds the reason code of the start's open record and a damage, and behind the first accepted open that
//!   follows it, a cold one, by the same account. A cycle goes no further: a later open is excused by no account.
//! - STATED-END: behind a kill the bound is the certified end that the store's shard record holds for the killed
//!   session, and not the owner's record's: the lane can certify while the owner is parked. A ledger row binds by the
//!   journal end sampled at its acknowledgment. A key whose every row's end lies at or below the stated end is owed;
//!   one with a row above it is named, and a miss of it passes while no later session filled it. No naming lifts a
//!   rule on an invalidated key.
//! - ERROR-IS-NO-HIT: behind damage above the stated end the recovery can restore a named key's earlier entry, whose
//!   extent a later fill took, and the owner then ends each read of the key in an error with no byte served. The
//!   check takes that answer as a miss of a key that [`Behind::excused`] names and of no other.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io::{self, Seek, SeekFrom, Write};
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::super::cell::binding::{Host, OwnerLock};
use super::super::cell::commands::{self, Var, own_euid, stated_as, told};
use super::super::cell::exercise::{
    Exercise, last_start, opening as opened, ordinals, record_name, reserved, serial_held,
};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::Ledger;
use super::super::cell::measure::{clock_us, read_label, tagged};
use super::super::cell::ops::{Op, key_bytes};
use super::super::cell::owner::{FORM, Opened, variant};
use super::super::cell::rules::Opening;
use super::super::cell::state;
use super::super::cell::tools::{Printed, sha256_of};
use super::super::cell::units::{Systemd, Units, named, prefix};
use super::check::failed_as;
use super::commands::{carried, usage};
use super::crash::{Interrupted, misses, scanned};
use super::instants::{Given, INSTANT, Instant, Record, line, owed, recorded};
use super::reading::{Found, node};
use super::sizing::{self, Wide};
use crate::failover::records::{
    Layout, NamedCheckpoint, ShardRecord, Suffix, VolumeRecord, delta_blocks,
};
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
use crate::storage::recovery::delta_replay::lsns;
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
/// The trace that a run lodges under its record's name ahead of its write: an object of no member, which
/// [`recorded`] refuses as a record of another form.
const TRACE: &[u8] = b"{}\n";
/// The failure of a cycle that lost a fill with no record of the loss.
pub(super) const UNACCOUNTED: &str = "check:damage-unaccounted";

/// What `damage` does: which unit it takes at rest and whether the unit then fails the check of its record header or
/// of its payload, or every journal block above the certified end behind a kill. A record holds a kind as its word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) enum Kind {
    UnitHeader,
    UnitChunk,
    BlockHeader,
    BlockChunk,
    /// `damage` alone is given this one, in a cycle whose other commands are given `prefix-uncertified`.
    BlocksUncertified,
}

impl Kind {
    pub(crate) const ALL: [Self; 5] = [
        Self::UnitHeader,
        Self::UnitChunk,
        Self::BlockHeader,
        Self::BlockChunk,
        Self::BlocksUncertified,
    ];

    pub(crate) fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.word() == word)
    }

    /// Whether the kind damages one unit at rest: every gated command of its cycle is given it.
    pub(crate) fn rests(self) -> bool {
        self != Self::BlocksUncertified
    }

    /// `resting` parses the word of a kind at rest.
    pub(crate) fn resting(word: &str) -> Option<Self> {
        Self::parse(word).filter(|kind| kind.rests())
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::UnitHeader => "checkpoint-unit-header",
            Self::UnitChunk => "checkpoint-unit-chunk",
            Self::BlockHeader => "journal-block-header",
            Self::BlockChunk => "journal-block-chunk",
            Self::BlocksUncertified => "journal-blocks-uncertified",
        }
    }

    /// The bytes that replace `unit`: zeros, but for a chunk kind `unit` with the first byte behind its record header
    /// flipped.
    fn damaged(self, unit: &[u8; UNIT_LEN]) -> [u8; UNIT_LEN] {
        match self {
            Self::UnitHeader | Self::BlockHeader | Self::BlocksUncertified => [0; UNIT_LEN],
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

/// The record `cell-damage.<ordinal>`: what `damage` wrote behind the tenure of start `ordinal`, the last start of
/// the cycle when it ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Damage {
    form: u64,
    run: String,
    cycle: u64,
    pub(crate) ordinal: u64,
    pub(crate) kind: Kind,
    /// The byte of the volume that the written unit starts at, or the first of several.
    pub(crate) offset: u64,
    /// The checkpoint slot and its unit that were written; null for a journal kind.
    pub(crate) slot: Option<u32>,
    pub(crate) unit: Option<u32>,
    /// The journal blocks that were written, by LSN; empty for a checkpoint kind.
    pub(crate) blocks: Vec<u64>,
    /// The unit count of the checkpoint that the shard record names, unit 0 and the data units together, so 2 is one
    /// data unit; null where it names none.
    pub(crate) units: Option<u32>,
    pub(crate) cut: u64,
    /// The shard record's last suffix; null where it holds none. Its certified end is the stated end of
    /// `journal-blocks-uncertified`.
    pub(crate) suffix: Option<Stated>,
    /// The pattern's keys that the record names on the unit, as PRODUCT-NAMES states them, in rising order; for
    /// `journal-blocks-uncertified` those that [`above`] names.
    pub(crate) keys: Vec<u64>,
    /// The verdict of the product's reader on the unit ahead of the write and behind it, the first of several:
    /// [`WHOLE`], or the row of the recovery's corruption table.
    pub(crate) ahead: String,
    pub(crate) behind: String,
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
/// report. The tenure of a start that was given a kind of damage writes it, whatever its open came to.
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
    fn of(owing: &Owing, report: Option<&RecoveryReport>) -> Self {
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
            run: owing.base.run.clone(),
            cycle: owing.base.cycle,
            ordinal: owing.ordinal,
            kind: owing.kind,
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

    /// Whether the account gives the loss of a refused open a cause: it holds `code`, the reason code of its
    /// start's open record, as the refusal's, and a damaged unit or a damaged suffix.
    fn accounts(&self, code: &str) -> bool {
        let damaged = |counts: Counts| {
            counts.failed_units > 0 || counts.unread_units > 0 || counts.suffix_damage > 0
        };
        let coded = self.refusal.as_deref() == Some(code);
        coded && (self.counts.is_some_and(damaged) || self.first.is_some())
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
/// other. With no account owed it reads [`OWING`] and calls neither `report` nor `publish`. The tenure ends on its
/// error ahead of its open record.
pub(super) fn served(
    report: impl FnOnce() -> RecoveryReport,
    publish: Publish<'_>,
) -> Result<(), String> {
    OWING.with_borrow_mut(|owing| {
        let Some(owing) = owing.as_mut().filter(|owing| owing.published.is_none()) else {
            return Ok(());
        };
        let account = Account::of(owing, Some(&report()));
        publish_account(&account, publish)?;
        owing.published = Some(account);
        Ok(())
    })
}

/// `refused` publishes the account of a refused open: the refusal's `code`, the word of its fall back and what the
/// recovery's report states of the load. That report is the one a bring-up short of `Live` left in [`SHORT`], or
/// the one of the account that the same tenure published at its first serving turn, which this account replaces.
/// With no account owed it reads [`OWING`] alone.
pub(super) fn refused(
    (code, fallback): (&str, Option<&str>),
    publish: Publish<'_>,
) -> Result<(), String> {
    OWING.with_borrow(|owing| {
        let Some(owing) = owing else {
            return Ok(());
        };
        let short = || Account::of(owing, SHORT.get().flatten().as_ref());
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

    /// `opened` opens the kernel's node `namespace` of `host` for reads and writes with direct I/O and an exclusive
    /// claim, following no link, and admits the opened file only as the volume `serial`, as [`node`] admits one.
    /// That node takes no byte to read: its admission alone is asked.
    pub(super) fn opened(host: &Host, namespace: &str, serial: &str) -> Result<Self, String> {
        let kept = Arc::new(OnceLock::new());
        let keep = Arc::clone(&kept);
        let open = move |path: &Path| {
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_DIRECT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)?;
            let meta = keep.get_or_init(|| file).metadata()?;
            Ok(Found {
                rdev: meta.rdev(),
                block: meta.file_type().is_block_device(),
                read: Box::new(|_, _| Ok(0)),
            })
        };
        node(host, namespace, (serial, 0), Arc::new(open))?;
        let file = Arc::into_inner(kept).and_then(OnceLock::into_inner);
        file.map(Self::over).ok_or("the node was not opened".into())
    }

    fn unit(&mut self, start: u64) -> Result<[u8; UNIT_LEN], String> {
        let aligned = &mut self.buffer[self.at..self.at + UNIT_LEN];
        match self.file.read_at(aligned, start) {
            Ok(UNIT_LEN) => Ok(std::array::from_fn(|at| aligned[at])),
            read => Err(format!("the read at byte {start}: {}", read_label(read))),
        }
    }

    /// `write` writes `unit` at byte `start` and syncs the volume.
    fn write(&mut self, start: u64, unit: &[u8; UNIT_LEN]) -> Result<(), String> {
        let aligned = &mut self.buffer[self.at..self.at + UNIT_LEN];
        aligned.copy_from_slice(unit);
        let written = self.file.write_all_at(aligned, start);
        (written.and_then(|()| self.file.sync_all()))
            .map_err(|error| format!("the write at byte {start}: {}", read_label(Err(error))))
    }

    /// `marked` holds the volume to the cell's marker: its last whole block, which lies at or above `cap`, holds
    /// the line [`MARKED`], a JSON object of the members `cell`, `marker` and `slot` whose `marker` is the text
    /// `marker`, and zeros behind it.
    fn marked(&mut self, marker: &str, cap: u64) -> Result<(), String> {
        let unit = UNIT_LEN as u64;
        let bytes = self.file.seek(SeekFrom::End(0));
        let bytes = bytes.map_err(|error| format!("the volume's size: {:?}", error.kind()))?;
        let last = (bytes / unit * unit).checked_sub(unit);
        let last = last.filter(|last| *last >= cap);
        let last = last.ok_or("the volume holds no block for a marker above the exercise's")?;
        let block = self.unit(last)?;
        let stated = std::str::from_utf8(&block).ok();
        let object = stated.and_then(|text| text.trim_end_matches('\0').strip_prefix(MARKED));
        let object = object.and_then(|text| serde_json::from_str::<Map<String, Value>>(text).ok());
        let members = ["cell", "marker", "slot"];
        let formed = object.filter(|object| object.keys().eq(members));
        let formed = formed.ok_or("the volume's last block holds no marker")?;
        match formed["marker"].as_str() == Some(marker) {
            true => Ok(()),
            false => Err("the volume's marker is another than the command's".to_owned()),
        }
    }
}

/// The unit a run writes: a data unit of the named checkpoint, or a journal block of the last suffix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Unit {
        named: NamedCheckpoint,
        unit: u32,
    },
    Block {
        suffix: Suffix,
        lsn: u64,
    },
    /// The blocks from `suffix`'s certified end through `head`, of which the owner wrote those below `written`.
    Tail {
        suffix: Suffix,
        head: u64,
        written: u64,
    },
}

/// `chosen` picks the unit that `kind` takes of the volume that `record` and `layout` describe, with its first byte:
/// the last data unit of the named checkpoint, or the middle block of the last suffix's certified blocks at or
/// above the cut. A unit that ends past `cap` is refused, and so is the kind that takes [`tail`]'s blocks.
pub(super) fn chosen(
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
            let at = layout.prefix_unit(named.slot, unit);
            (Place::Unit { named, unit }, at)
        }
        Kind::BlockHeader | Kind::BlockChunk => {
            let whole = |suffix: &Suffix| lsns(suffix, record.cut, layout).start..suffix.certified;
            let suffix = record.ancestry.as_slice().last();
            let suffix = suffix.filter(|suffix| !whole(suffix).is_empty());
            let suffix = suffix.ok_or("no journal block lies at or above the cut and certified")?;
            let (range, suffix) = (whole(suffix), *suffix);
            let lsn = range.start + (range.end - range.start) / 2;
            (Place::Block { suffix, lsn }, block_at(layout, lsn))
        }
        Kind::BlocksUncertified => return Err(format!("{} rests on no unit", kind.word())),
    };
    let ends = |unit: &u64| (unit + 1).checked_mul(UNIT_LEN as u64);
    let unit = unit.filter(|unit| ends(unit).is_some_and(|end| end <= cap));
    let unit = unit.ok_or_else(|| format!("{place:?} lies outside the exercise's {cap} bytes"))?;
    Ok((place, unit * UNIT_LEN as u64))
}

/// `tail` picks the journal blocks from the stated end, the certified end that the store holds for the session whose
/// hold `killed` records, through that record's head: the last suffix, whose certified end it is, and the byte of the
/// first block.
///
/// The killed owner's journal must satisfy `suffix.certified < journal.persisted <= journal.head`: a written block
/// lies at or above `suffix.certified`, and the range `suffix.certified..=journal.head` holds every block that the
/// owner wrote at or above `suffix.certified`. A replay reads from the cut, so the cut must lie at or below
/// `suffix.certified`. The blocks can wrap to the region's start, so the region must hold them beside each block
/// that a replay reads and end at or below `cap`.
pub(super) fn tail(
    (record, layout): (&ShardRecord, &Layout),
    killed: &Record,
    cap: u64,
) -> Result<(Suffix, u64), String> {
    let suffixes = record.ancestry.as_slice();
    let own = suffixes.last();
    let own = own.filter(|suffix| suffix.session == killed.session);
    let suffix = *own.ok_or("the store's last suffix is not the killed owner's session's")?;
    let (stated, journal) = (suffix.certified, killed.journal);
    if stated >= journal.persisted {
        return Err(format!(
            "the stated end {stated} is not below the persisted prefix {} of the killed owner",
            journal.persisted
        ));
    }
    if journal.persisted > journal.head {
        return Err(format!(
            "the persisted prefix {} of the killed owner lies above its head {}",
            journal.persisted, journal.head
        ));
    }
    let (start, head) = (suffixes[0].start.max(record.cut), journal.head);
    if start > stated || head - start >= delta_blocks(layout) {
        return Err(format!(
            "a replay reads from block {start}, which lies above the stated end {stated} or whose place the \
             blocks through {head} take again"
        ));
    }
    let inside = layout.units.checked_mul(UNIT_LEN as u64);
    let at = block_at(layout, stated).filter(|_| inside.is_some_and(|end| end <= cap));
    let at = at.ok_or_else(|| format!("the journal ends past the exercise's {cap} bytes"))?;
    Ok((suffix, at * UNIT_LEN as u64))
}

/// The prefix unit of the journal block `lsn`, in the delta region that ends the prefix; `None` for a layout with no
/// such region.
fn block_at(layout: &Layout, lsn: u64) -> Option<u64> {
    let region = delta_blocks(layout);
    lsn.checked_rem(region).map(|at| layout.units - region + at)
}

/// What the product's readers read the volume by: the shard record and the layout the store holds, and the session
/// that the next start's tenure reads under.
pub(super) struct Reads<'r> {
    pub(super) record: &'r ShardRecord,
    pub(super) layout: &'r Layout,
    pub(super) reader: u64,
}

impl Reads<'_> {
    /// `slot` is the slot reader's load of the checkpoint `named` and the suffixes behind it, as a warm attach of
    /// the next tenure builds and drives it over `storage`, which the gated sizing builds over the layout. The kind
    /// `ebs` writes the atomic block encoding alone.
    fn slot(
        &self,
        volume: &mut Volume,
        (named, storage): (NamedCheckpoint, &Storage<TestPlatform>),
    ) -> Result<SlotLoad, String> {
        let record = self.record;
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
            extents: storage.pool.image.largest.extents() as usize,
        };
        let mut slot = SlotReader::with_read_len(
            (Crc32c::detect(), BlockWrite::Atomic),
            self.layout,
            record.shard,
            (named, record.cut, record.ancestry.as_slice()),
            self.reader,
            (limits, &EngineBudget::unlimited()),
            (index.hasher.clone(), index.geometry.enabled().len()),
            (UNIT_LEN as u64, crate::storage::checkpoint::WINDOWS),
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

    /// `passed` refuses a block that fails the journal's block reader ahead of a write.
    fn passed(&self, volume: &mut Volume, (suffix, lsn): (&Suffix, u64)) -> Result<(), String> {
        match self.block(volume, (suffix, lsn), block_row)? {
            WHOLE => Ok(()),
            row => Err(format!("block {lsn} reads {row} ahead of the write")),
        }
    }

    /// `keys_on` returns the keys of each record of `suffix` with a part in block `lsn`, by the journal's record
    /// decoder. A record can span blocks, so it reads from the first block that a replay reads to the block that
    /// ends the last such record.
    fn keys_on(&self, volume: &mut Volume, (suffix, lsn): (&Suffix, u64)) -> Result<Keys, String> {
        let (mut assembler, mut keys) = (Assembler::default(), Keys::new());
        // The first block of the record that the blocks read so far leave open.
        let mut begun = None;
        for at in lsns(suffix, self.record.cut, self.layout) {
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

/// The refusal of a unit that `damage` wrote and that its reader still passes.
const PASSES: &str = "it still passes its reader";

/// `rewritten` lodges the run's trace by `trace`, writes `kind`'s damage over the unit at byte `offset` and returns
/// what `read` then reads, which takes the unit's bytes as they stood ahead of the write. A trace that does not
/// lodge leaves the unit unwritten. Every failure from the write on says that the unit was, or may be, written.
fn rewritten<T>(
    volume: &mut Volume,
    (kind, offset): (Kind, u64),
    trace: impl FnOnce() -> Result<(), String>,
    read: impl FnOnce(&mut Volume, &[u8; UNIT_LEN]) -> Result<T, String>,
) -> Result<T, String> {
    let unit = volume.unit(offset)?;
    trace()?;
    let written = volume.write(offset, &kind.damaged(&unit));
    let read = written.and_then(|()| read(volume, &unit));
    read.map_err(|why| format!("the unit at byte {offset} was written, or may be: {why}"))
}

/// The keys of `lost` whose bytes stand in `unit`. The atomic encoding holds each row's key whole, and the loss of
/// a unit costs only the entries with a row on it, so the keys that the damage of `unit` lost stand in its bytes as
/// they were ahead of the write. A key that the reader lost with no row on `unit` is none of them.
pub(super) fn lost_on(unit: &[u8; UNIT_LEN], lost: &Keys) -> Keys {
    let rows = unit.windows(32);
    rows.filter_map(|bytes| lost.get(bytes)).copied().collect()
}

/// `unit_damaged` runs the slot reader over the checkpoint `of`, lodges the run's trace by `trace`, writes `kind`'s
/// damage over the checkpoint's unit at byte `offset` and runs the reader again. It returns the reader's verdict on
/// the unit behind the write, and of the keys of the entries that it held ahead of the write and lacks behind it
/// those that [`lost_on`] finds in the unit. A checkpoint that reads damaged or does not install is refused ahead
/// of the trace.
fn unit_damaged(
    volume: &mut Volume,
    to: (Kind, u64),
    reads: &Reads<'_>,
    of: (NamedCheckpoint, &Storage<TestPlatform>),
    trace: impl FnOnce() -> Result<(), String>,
) -> Result<(String, Keys), String> {
    let load = reads.slot(volume, of)?;
    if let Some(damage) = &load.damage {
        let First { unit, row } = First::from(&damage.first);
        return Err(format!("unit {unit} reads {row} ahead of the write"));
    }
    if load.verdict.is_err() || !load.installable() {
        return Err("the named checkpoint and its suffixes do not load".to_owned());
    }
    let ahead = held(&load);
    rewritten(volume, to, trace, |volume, unit| {
        let load = reads.slot(volume, of)?;
        let damage = load.damage.as_ref().ok_or(PASSES)?;
        let lost = ahead.difference(&held(&load)).copied().collect();
        Ok((First::from(&damage.first).row, lost_on(unit, &lost)))
    })
}

/// `block_damaged` runs the journal's block reader on block `lsn` of `suffix`, lodges the run's trace by `trace`,
/// writes `kind`'s damage over the block at byte `offset` and runs the reader again. It returns the reader's verdict
/// behind the write, and the keys of the records with a part in the block. A block that fails its reader ahead of
/// the write is refused ahead of the trace.
fn block_damaged(
    volume: &mut Volume,
    to: (Kind, u64),
    reads: &Reads<'_>,
    of: (&Suffix, u64),
    trace: impl FnOnce() -> Result<(), String>,
) -> Result<(String, Keys), String> {
    reads.passed(volume, of)?;
    let keys = reads.keys_on(volume, of)?;
    Ok((block_rewritten(volume, to, reads, of, trace)?, keys))
}

/// `block_rewritten` lodges the run's trace by `trace`, writes `kind`'s damage over a journal block at byte `offset`
/// and returns the verdict of the block's reader behind the write.
fn block_rewritten(
    volume: &mut Volume,
    to: (Kind, u64),
    reads: &Reads<'_>,
    of: (&Suffix, u64),
    trace: impl FnOnce() -> Result<(), String>,
) -> Result<String, String> {
    rewritten(volume, to, trace, |volume, _| {
        match reads.block(volume, of, block_row)? {
            WHOLE => Err(PASSES.to_owned()),
            row => Ok(row.to_owned()),
        }
    })
}

/// `tail_damaged` writes `kind`'s damage over each block of `suffix` from its certified end through `head`, and
/// returns the verdict of the first one's reader behind its write. Each of them below `written` passes the reader
/// ahead of the first write, and the run's trace is lodged by `trace` once, ahead of that write. [`tail`]
/// guarantees that `head` lies at or above that certified end, so `tail_damaged` writes at least one block.
pub(super) fn tail_damaged(
    volume: &mut Volume,
    kind: Kind,
    reads: &Reads<'_>,
    (suffix, head, written): (&Suffix, u64, u64),
    trace: impl FnOnce() -> Result<(), String>,
) -> Result<String, String> {
    for lsn in suffix.certified..written {
        reads.passed(volume, (suffix, lsn))?;
    }
    let (mut trace, mut rows) = (Some(trace), Vec::new());
    for lsn in suffix.certified..=head {
        let at = block_at(reads.layout, lsn).ok_or("the layout holds no journal block")?;
        let to = (kind, at * UNIT_LEN as u64);
        let once = || trace.take().map_or(Ok(()), |trace| trace());
        rows.push(block_rewritten(volume, to, reads, (suffix, lsn), once)?);
    }
    Ok(rows.swap_remove(0))
}

/// `above` names each key with a ledger row of `session` whose sampled journal end lies above `stated`. `ends` holds
/// the samples of that session's acknowledgments, the `i`th of which wrote the session's `i`th row, so another count
/// of rows than of samples places no row and is refused.
pub(super) fn above(
    ledger: &Ledger,
    (session, ends): (u64, &[u64]),
    stated: u64,
) -> Result<BTreeSet<u64>, String> {
    let rows = ledger.lines.iter().filter(|row| row.session == session);
    let (held, acked) = (rows.clone().count(), ends.len());
    if held != acked {
        return Err(format!(
            "the ledger holds {held} rows of session {session}, and its owner acknowledged {acked} acts"
        ));
    }
    let above = rows.zip(ends).filter(|(_, end)| **end > stated);
    Ok(above.map(|(row, _)| row.key).collect())
}

pub(crate) fn damage_command(var: Var<'_>) -> i32 {
    let host = Host::system();
    let read = || {
        let kind = Kind::parse(&Reader(var).text(INSTANT)?).ok_or_else(|| {
            let words = Kind::ALL.map(Kind::word).join(", ");
            format!("{}: damage takes one of {words}", Reader::name(INSTANT))
        })?;
        let exercise = stated_as(var, (0, (own_euid(), &host)))?;
        Ok::<_, String>((kind, exercise, Reader(var).text(MARKER)?))
    };
    let (kind, exercise, marker) = match read() {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let mut units = Systemd::new(exercise.base.limit_s);
    let open = |namespace: &str, serial: &str| Volume::opened(&host, namespace, serial);
    let (given, over) = (
        (kind, marker.as_str()),
        (&mut units as _, &mut clock_us as _),
    );
    damaging(&exercise, 0, given, over, open, &mut Printed)
}

/// `damaging` runs `damage` over the cell's volume, in the directory that its hold of the state directory pins, and
/// prints `DAMAGE` with the record it published. It takes the state directory's lifecycle lock ahead of the owner
/// lock and holds it to the record's publication. A start holds the lifecycle lock from ahead of its start record
/// to behind its bind and frees the owner lock ahead of that bind, so under the owner lock alone a run could write
/// beside a start that then recovers over the unit.
///
/// It exits 2 for a state directory it cannot hold and for a lifecycle lock that another command holds, and 1 for
/// every other refusal and failure, each with its reason on the error stream and no line. A record stands behind
/// a print that failed. A run that fails from its first write on leaves its trace under the record's name, in whose
/// place a publication that failed may have put the record. A refusal ahead of the trace leaves no entry there.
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
    let cycle = match commands::lifecycle(&exercise.base.state) {
        Ok(cycle) => cycle,
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => return usage(commands::BUSY),
        Err(error) => {
            told(format_args!("{}: {:?}", commands::LIFECYCLE, error.kind()));
            return 1;
        }
    };
    let record = damaged(&exercise, given, (units, clock), open);
    drop(cycle);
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
    let read = (client.read::<ShardRecord>(Key::Shard(shard))).map_err(unread)?;
    let record = read.value();
    let volume = (client.read::<VolumeRecord>(Key::Volume(record.active))).map_err(unread)?;
    let layout = volume.value().layout;
    let mut named = BTreeSet::new();
    let (place, offset) = match kind.rests() {
        true => chosen(kind, (record, &layout), base.bytes)?,
        false => {
            let killed = Record::read(dir, base, ordinal)?;
            let held = killed.as_ref();
            let held = held.and_then(|killed| Some((killed, killed.ends.as_deref()?)));
            let (killed, ends) = held.ok_or_else(|| {
                let word = Instant::PrefixUncertified.word();
                format!("the owner of start {ordinal} left no record of a hold at {word}")
            })?;
            let (suffix, offset) = tail((record, &layout), killed, base.bytes)?;
            let session = (killed.session, ends);
            named = above(&scanned(exercise)?, session, suffix.certified)?;
            let (head, written) = (killed.journal.head, killed.journal.persisted);
            let place = Place::Tail {
                suffix,
                head,
                written,
            };
            (place, offset)
        }
    };
    let mut volume = open(namespace, &serial)?;
    volume.marked(marker, base.bytes)?;
    let attempt = (record.attempts.checked_add(1)).and_then(|next| next.checked_mul(2));
    let generation = u32::try_from(record.generation.get()).ok();
    let reader = generation.zip(attempt);
    let (generation, attempt) = reader.ok_or("the shard record's attempts are spent")?;
    let reads = Reads {
        record,
        layout: &layout,
        reader: session_of(generation, attempt),
    };
    let to = (kind, offset);
    let trace = || {
        let lodged = state::lodged_first(dir, &name, TRACE);
        lodged.map_err(|error| format!("{name} took no trace of the run: {:?}", error.kind()))
    };
    let ((behind, keys), (slot, unit), blocks) = match place {
        Place::Unit { named, unit } => {
            let storage = sized(exercise, &layout)?;
            let read = unit_damaged(&mut volume, to, &reads, (named, &storage), trace)?;
            (read, (Some(named.slot), Some(unit)), Vec::new())
        }
        Place::Block { suffix, lsn } => {
            let read = block_damaged(&mut volume, to, &reads, (&suffix, lsn), trace)?;
            (read, (None, None), vec![lsn])
        }
        Place::Tail {
            suffix,
            head,
            written,
        } => {
            let row = tail_damaged(&mut volume, kind, &reads, (&suffix, head, written), trace)?;
            let blocks = (suffix.certified..=head).collect();
            ((row, Keys::new()), (None, None), blocks)
        }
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
        suffix: record.ancestry.as_slice().last().map(|suffix| Stated {
            session: suffix.session,
            start: suffix.start,
            certified: suffix.certified,
            end: suffix.end,
        }),
        keys: (0..exercise.keys)
            .filter(|key| keys.contains(&key_bytes(*key)) || named.contains(key))
            .collect(),
        ahead: WHOLE.to_owned(),
        behind,
    };
    state::publish(dir, &name, line(&damage).as_bytes()).map_err(|error| {
        let kind = error.kind();
        format!("the unit at byte {offset} was written, and {name} did not publish: {kind:?}")
    })?;
    Ok(damage)
}

/// `sized` is the storage that the gated sizing builds over `layout` for the exercise's pattern.
fn sized(exercise: &Exercise, layout: &Layout) -> Result<Storage<TestPlatform>, String> {
    let workload = exercise.snapshot()?;
    let (pattern, width) = carried(exercise, &sha256_of(&workload), &Given::default(), None)?;
    let (_, shape) = exercise.shaped(&workload, None)?;
    let wide = Wide {
        shape: &shape,
        width,
        cut: None,
    };
    sizing::storage(&wide, pattern, layout)
}

/// What a cycle's records state of damage behind the start that `check` judged, `last`.
pub(super) struct Behind {
    /// `damages` are the cycle's records below `last`, each with the session its start opened under, if any.
    pub(super) damages: Vec<(Damage, Option<u64>)>,
    /// The account of `last`.
    pub(super) account: Option<Account>,
    /// The account of the latest start whose refused open an account gives a cause, by the reason code of that
    /// start's own open record, behind the first damage and with no accepted open between it and `last`.
    pub(super) refused: Option<Account>,
}

/// What the one interrupted session of a cycle owes the recovery behind damage above its certified end.
pub(super) struct Killed {
    session: u64,
    /// The count of the session's first ledger rows whose sampled journal end lies at or below the stated end.
    owed: u64,
    /// The keys with a row above it, by [`above`].
    above: BTreeSet<u64>,
}

impl Behind {
    /// `read` returns `None` for a cycle that this module's rule does not judge: no damage record stands below
    /// `last`, and `last` holds no account, so it was given no kind of damage. An open record that does not stand
    /// under a name it reads is an error.
    pub(super) fn read(dir: &Path, base: &Base, last: u64) -> Result<Option<Self>, String> {
        let any_launch = Base {
            launch: None,
            ..base.clone()
        };
        let account = Account::read(dir, base, last)?;
        let absent = |kind, ordinal| format!("{} does not stand", record_name(kind, ordinal));
        let open = |ordinal| {
            let open = opened(dir, ordinal, &any_launch)?.map(|(open, _)| open);
            open.ok_or_else(|| absent("open", ordinal))
        };
        // The ordinals of the records of `kind` between two starts, in rising order.
        let between = |kind, after: u64| {
            let listed = ordinals(dir, kind);
            let mut listed =
                listed.map_err(|error| format!("the {kind} records: {:?}", error.kind()))?;
            listed.retain(|ordinal| after < *ordinal && *ordinal < last);
            listed.sort_unstable();
            Ok::<_, String>(listed)
        };
        let mut damages: Vec<(Damage, _)> = Vec::new();
        for ordinal in between("damage", 0)? {
            let damage = recorded(dir, "damage", ordinal, base)?;
            let damage = damage.ok_or_else(|| absent("damage", ordinal))?;
            damages.push((damage, open(ordinal)?.session));
        }
        if damages.is_empty() && account.is_none() {
            return Ok(None);
        }
        let first = damages.first().map_or(last, |(damage, _)| damage.ordinal);
        let mut refused = None;
        for ordinal in between("open", first)? {
            let opening = open(ordinal)?;
            refused = match opening.open {
                Opened::Refused => {
                    let account = Account::read(dir, base, ordinal)?;
                    let accounts = |account: &Account| account.accounts(&opening.reason_code);
                    account.filter(accounts).or(refused)
                }
                Opened::Warm | Opened::Cold => None,
            };
        }
        Ok(Some(Self {
            damages,
            account,
            refused,
        }))
    }

    /// Why the cycle is no result: its start was given a kind of damage and none was made.
    pub(super) fn unmade(&self) -> Option<String> {
        let given = self.account.as_ref().filter(|_| self.damages.is_empty())?;
        let word = given.kind.word();
        Some(format!(
            "the start was given {word}, and no damage record of the cycle stands"
        ))
    }

    /// Whether a damage record names `key`, whose last ledger row stands under `session`, for a miss of that row:
    /// the record stands behind the tenure that wrote the row or a later one, so a fill that the owner
    /// acknowledged behind the damage is excused by no record of it.
    fn names(&self, key: u64, session: u64) -> bool {
        self.damages.iter().any(|(damage, own)| {
            damage.keys.contains(&key) && own.is_some_and(|own| session <= own)
        })
    }

    /// `killed` places the cycle's `interrupted` starts for [`Behind::ruled`]. It returns `None` where every damage
    /// was made at rest and no start was interrupted, and what the killed session owes where the cycle's one damage
    /// record is of the kind `journal-blocks-uncertified` behind its one interrupted start.
    ///
    /// # Errors
    ///
    /// An error for every other cycle: another count of either, an interrupted start beside damage at rest, and an
    /// owner that left no record of a hold at `prefix-uncertified` or one with an act in flight. [`above`]'s refusal
    /// where the session's rows are not its acknowledgments.
    pub(super) fn killed(
        &self,
        interrupted: &[Interrupted],
        ledger: &Ledger,
    ) -> Result<Option<Killed>, String> {
        let rests = self.damages.iter().all(|(damage, _)| damage.kind.rests());
        if rests && interrupted.is_empty() {
            return Ok(None);
        }
        let ([(damage, _)], [start], false) = (self.damages.as_slice(), interrupted, rests) else {
            let (made, held) = (self.damages.len(), interrupted.len());
            return Err(format!(
                "{made} damage records beside {held} interrupted starts: the rule judges one interrupted start \
                 behind one record of {}, and none beside damage at rest",
                Kind::BlocksUncertified.word()
            ));
        };
        let hold = (start.record.as_ref()).filter(|hold| hold.in_flight.is_none());
        let held = hold.and_then(|hold| Some((hold.session, hold.ends.as_deref()?)));
        let ((session, ends), suffix) = held.zip(damage.suffix).ok_or_else(|| {
            let start = start.ordinal;
            format!("start {start} left no record of its hold with no act in flight")
        })?;
        let stated = suffix.certified;
        Ok(Some(Killed {
            session,
            owed: owed(ends, stated),
            above: above(ledger, (session, ends), stated)?,
        }))
    }

    /// `excused` permits a miss for a key in `killed` only if the key's last ledger row is a fill and the damage
    /// record names both the key and that row's session. If the last row is an acknowledged invalidation, the key
    /// remains absent after the warm load.
    pub(super) fn excused(&self, killed: &Killed, ledger: &Ledger) -> BTreeSet<u64> {
        let named = |key: &&u64| {
            let row = ledger.last(**key);
            row.is_some_and(|row| row.op == Op::Fill && self.names(**key, row.session))
        };
        killed.above.iter().filter(named).copied().collect()
    }

    /// `ruled` holds the misses of the judged start to the damage and account records in the place of the standing
    /// rules on a missed fill and on the open, `check:3` and `check:open`: it sets `result` and returns the
    /// report's member. `missed` holds the keys whose first read by the standing check missed. Behind a warm open
    /// each filled key that missed must be named. Behind a refused open its own account must give the loss a cause
    /// by the open's reason code, and behind a cold one the account that [`Behind::read`] kept of the refused start
    /// ahead of it gives one, which every miss then has. Every other standing failure stays as it reads. The kind
    /// of the open is stated and not judged.
    ///
    /// Behind a kill the standing rules stay and no account is read. `killed` holds what the killed session owes and
    /// the keys that [`Behind::excused`] named ahead of the standing check's reads. A filled key that missed passes
    /// where it is excused. Another one fails: as the crash's rule on an owed fill reads it ([`misses`]) where its
    /// every row lies at or below the stated end, and else as unaccounted.
    pub(super) fn ruled(
        &self,
        opening: &Opening,
        (ledger, missed): (&Ledger, &BTreeSet<u64>),
        killed: Option<(&Killed, &BTreeSet<u64>)>,
        result: &mut Value,
    ) -> Value {
        let filled = |key: &u64| ledger.last(*key).filter(|row| row.op == Op::Fill);
        let lost = missed.iter().copied().filter(|key| filled(key).is_some());
        let named = |key: &u64| match killed {
            Some((_, excused)) => excused.contains(key),
            None => filled(key).is_some_and(|row| self.names(*key, row.session)),
        };
        let (named, unnamed): (BTreeSet<u64>, BTreeSet<u64>) = lost.partition(named);
        let covers = |account: &Account| account.accounts(&opening.reason_code);
        let Self { refused, .. } = self;
        let (account, accounted) = match opening.open {
            Opened::Warm => (&self.account, unnamed.is_empty()),
            _ if killed.is_some() => (&None, unnamed.is_empty()),
            Opened::Refused => (&self.account, self.account.as_ref().is_some_and(covers)),
            Opened::Cold => (refused, refused.is_some()),
        };
        let owes = |(killed, _): (&Killed, _)| {
            let below = unnamed.difference(&killed.above).copied().collect();
            misses(ledger, &[(killed.session, killed.owed)], &below, None).0 > 0
        };
        let rule = match killed.is_some_and(owes) {
            true => "check:missed-fill",
            false => UNACCOUNTED,
        };
        let code = result["reason_code"].as_str();
        let replaced = code.is_some_and(|code| ["check:3", "check:open"].contains(&code));
        if result["ok"] == true || (replaced && killed.is_none()) {
            match accounted {
                true => {
                    result["ok"] = true.into();
                    result["reason_code"] = opening.reason_code.as_str().into();
                }
                false => failed_as(result, rule),
            }
        }
        let records =
            |(damage, _): &(Damage, _)| json!({"ordinal": damage.ordinal, "kind": damage.kind});
        json!({
            "records": self.damages.iter().map(records).collect::<Vec<_>>(),
            "open": opening.open.word(),
            "fallback": account.as_ref().and_then(|account| account.fallback.as_deref()),
            "account": account,
            "named": named,
            "unnamed": unnamed,
        })
    }
}
