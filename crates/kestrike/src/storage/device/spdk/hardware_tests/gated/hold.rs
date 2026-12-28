//! [`HoldAt`] is a [`Disk`] that forwards each method to an inner driver and keeps `cell-writes`, the synced
//! record of the writes it passes on and of the write completions it hands to its caller. [`Recording`] puts it
//! inside the cap of the gated owner's driver.
//!
//! Invariants:
//!
//! - RECORD-AHEAD: A write reaches the inner driver only behind the synced line that states it, and a write's
//!   completion reaches the caller's sink only behind the synced line that states it. A write's line states
//!   what the persistence profile of the driver's attach gives for the write's range, and names that attach.
//!   Behind each driver's attach, ahead of every line of that driver's, one line
//!   states the attach's number, the facts the driver stated at the attach, whole, and the summary of the
//!   profile the cache derives from them. A reading that holds no attach derives the profile again from those
//!   facts, by the cache's own constructor and rule, and holds each write's line to it. A read of the
//!   caller's that starts in the root area has its line appended ahead of it, and a
//!   write the inner driver refused has one behind the refusal. The read at a hold is the wrapper's own and
//!   has no line: the hold's line, or the line of the arming's end, states what came of it.
//!   An unwind that leaves the read outstanding latches the record before either line.
//! - LATCH: Behind a line that could not be appended and synced, the wrapper refuses every later submit ahead of
//!   the inner driver, hands on no write's completion and answers the loss query as lost, so the cache sees no
//!   write taken and no write completed that the record lacks. The latch is no part of the inner driver's loss
//!   word, which the wrapper hands on as it is: a holder of the word meets the latch at its next submit. The
//!   read and the inner refusal whose own line did not
//!   sync pass on without it. A line that unwinds latches as one that fails, and so does a line due on a record
//!   whose name no longer holds its file, alone and at the length its lines left.
//! - PASS-THROUGH: With no latch, every call but a hold's reaches the inner driver unchanged, and each
//!   completion is handed on at most once, with the status and in the order the inner driver gave it. What an
//!   inner pick pushed is handed on ahead of that pick's unwind. The hold's are the one write its instant
//!   names, which a `-write` state keeps from the driver, and a write over the range of a landed write whose
//!   completion is outstanding (ONE-HOLD).
//! - ONE-RECORD-A-CYCLE: Under an instant, a tenure records only where no entry stands at the record's name, and
//!   runs unrecorded beside the record of its own run, cycle and instant; any other entry there is a refused
//!   input. A command that names no instant reads no record. The record's header binds it to the start that
//!   created it by the digest of that start's own record, which the creating owner reads ahead of the
//!   creation: a record beside another start record at its writer's ordinal is a refused input, and no
//!   reading replays it. The record's writer is the cycle's first tenure, and the cell's tenure records are
//!   the evidence of which tenure that is: a command begins the record only where no earlier start of the
//!   run and cycle entered a tenure ([`preceded`]). The cell's owner writes its other records of a start, the
//!   open, ready, took and end records and an armed gated owner's endings record, only behind that start's
//!   tenure record, so one of them that stands with no tenure record is of a tenure whose record is gone, and
//!   counts as an entered tenure too ([`ran`]). With no record behind an earlier entered tenure, that
//!   tenure's record is lost or was never begun, and the two are not told apart: the command is refused, and
//!   no reading replays a record whose writer stands behind an earlier entered tenure.
//! - ONE-HOLD: An armed record ([`Writes::arm`]) holds the first write of its tenure that the record's
//!   instant names ([`Hold::takes`]), and no other. With that write in hand the wrapper reads the write's
//!   range through the inner driver into the write's own buffer, so the bytes the range held are known and
//!   zero is never assumed, and puts the write's bytes back. A `-write` state keeps the write from the
//!   driver. A `-landed` state passes it on behind its line and withholds its completion, once the driver
//!   gives one that states a whole transfer. The hold owns its write's range: where an earlier write over
//!   the range is still with a driver the arming ends ahead of the read, since that write may land behind
//!   it, and while a landed write's completion is outstanding a later write over its range is refused as
//!   behind a full queue, ahead of the driver and of any line, so the two images the trip record states
//!   are the range's content ahead of the held write and that write's own bytes. For a landed hold the
//!   trip record states as well, from that same read at the hold, the digest of each shorter length of
//!   each piece of the range, at every multiple of a sector below the piece's length
//!   ([`Trip::prefixes`]): a completed write shorter than the held piece is so held to what the range
//!   held at the hold, at its own length.
//! - TRIP-BEHIND-HOLD: Once the hold stands the wrapper appends the hold's line, publishes `cell-trip`
//!   as a record whose publish is confirmed, and calls the hold's park, in that order. The publish makes
//!   the entry `cell-trip-pending` durable, its file and its directory's entry, replaces `cell-trip` in
//!   one synced act ([`Trip`]), and takes the mark away once that act returned: the trip record is
//!   renamed into place only behind the durable mark, and where the mark is not proven durable no trip
//!   record is installed. A trip record is taken as a hold's only beside no mark ([`Trip::confirmed`]):
//!   the start, the owner's admission, the reading and the check refuse one beside the mark, beside
//!   the mark that a removal moved aside and can still return, or beside a
//!   mark's name that does not read. No step promotes a trip record that a failed publish left, and the
//!   wrapper removes no mark but its own. The record is latched from the hold's
//!   line on: no later command reaches the inner driver and no write's completion is handed on, also behind a
//!   park that returns, as a case's does. A trip record whose publish fails has no park behind it, and the
//!   wrapper cuts the entry at its name to no byte and removes the name ([`unpublished`]). Where the removal
//!   does not return, the entry is not proven gone, and where the cut failed as well the whole record may
//!   stand at its name, beside the mark, as it does where the owner ends between the rename and the
//!   publish's return: the command says, past a deferral of its lines, that
//!   `cell-trip` must be removed ahead of the next start ([`STRANDED`]), and its tenure ends as a failure by
//!   the record's latch. A read at the hold that the driver refuses or fails, an earlier
//!   write over the held range that a driver still holds,
//!   a driver lost by the completion of that read or of the held write, a held write the
//!   driver refuses, a completion that states no whole transfer and a stop of the driver ahead of that
//!   completion end the
//!   arming behind a line of the record, with no trip record: the tenure runs on as one that holds nothing.
//!   A later submit under the held write's token, which only a submit that unwound leaves free, ends the
//!   arming behind its line as well, and then latches the record.
//!   A command submitted under the token of a write whose `passed` entry still stands latches the record
//!   ([`HoldAt::reused`]): that entry is of a write whose submit unwound, which the driver may hold (I10)
//!   and whose line the record keeps with no terminal, so a replay still admits that write's bytes at its
//!   pieces. The wrapper refuses the command ahead of the device, and the tenure ends as a failure by the
//!   record's latch. A write whose submit unwound and whose token is not submitted again keeps its
//!   entry: where the driver took it and later gives its completion, the wrapper states that completion
//!   and hands it on, and the write's line has its terminal; a submit under the token behind that is
//!   an ordinary one. The completion of the hold's own landed write is the exception: it is withheld
//!   there, as at any landing, and the hold stands.
//!   A write's submit that unwinds in the driver ahead of the hold's write voids the arming: the driver may
//!   hold that write, the hold's count of the writes ahead of its own cannot place it, and the write the
//!   hold would take then passes on behind the arming's line.

//! - FULL-TABLE: A hold armed with a count ([`Full`]) is one of a tenure whose load fills the command
//!   table. It takes the first payload write that reaches the wrapper while the read commands it passed
//!   on and has not handed back stand at the count's reads and the payload writes, that write among
//!   them, at the count's writes. Until then the wrapper answers a payload write that would complete the
//!   writes' count as behind a full queue, so the caller submits it again, and from the turn the pending
//!   reads and payload writes reach half the count it hands on no completion, so the table fills: the
//!   completions it picks wait in their order. The trip record of such a hold states the table
//!   ([`Table`]): what the wrapper passed on and has not handed back, by kind, with the held write among
//!   the writes. The stall is bounded ([`STALL`]): a table that does not fill inside it ends the arming
//!   behind an `unheld` line, and the completions flow again. They flow as well from the caller's first
//!   request for the driver's stop on, so a tenure that is stopped while its table fills drains.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};

use super::super::cell::cap::Capped;
use super::super::cell::commands::{LIFECYCLE, told};
use super::super::cell::exercise::{
    OWNER_LOCK, SCAN_ENTRIES, budgeted, entered, ordinals, record_name,
};
use super::super::cell::inputs::Base;
use super::super::cell::ledger;
use super::super::cell::owner::{CellRig, Refused};
use super::super::cell::rules::Composition;
use super::super::cell::said;
use super::super::cell::state;
use super::super::cell::tools::{hex, sha256_of};
use super::super::cell::units::digest_formed;
use super::instant::Instant;
use super::owner::{Admitting, Attacher, Gated, Inside, Restarting, Stored, Tenured};
use super::reading::{Attached, Owed};
use crate::bind::{DeviceKind, FreshRecords};
use crate::failover::evidence::Pair;
use crate::failover::records::{
    ACTIVATION_UNIT, FIRST_SLOT_UNIT, Layout, MAX_ROOT_UNIT, ROOT_UNITS,
};
use crate::net::ownership::Shard;
use crate::storage::device::{BlockWrite, ReadShare};
use crate::storage::record::{Crc32c, HeaderMismatch, framing};
use crate::storage::recovery::delta::{self, Block, BlockHole, Cause, Record};
use crate::storage::{
    AttachFacts, AttachedIdentity, Boundary, Classification, CommandToken, Completion,
    CompletionSink, DeviceGeometry, DeviceRange, DeviceStatus, Disk, DmaRange, Fenced, IO_UNIT,
    IdentifyRaw, IdentifyRecord, IdentifySnapshot, LossWord, PersistenceProfile, QuiesceStatus,
    RefusalReason, ReportError, ReservationCommand, ReservationLimits, SingleReach, SubmitRefusal,
    TransferLimits,
};

/// The name of the writes record in the state directory.
pub(crate) const WRITES: &str = "cell-writes";
/// The bytes one digest of a write's line covers; a write's last piece is shorter where its length is no multiple.
pub(crate) const PIECE: usize = IO_UNIT;
/// The record's form. Form 2 states each attach's facts whole and names each write's attach; a record of
/// form 1, which stated a profile's summary alone, is no record of this form and does not replay.
const FORM: u64 = 2;
const HEADER_LIMIT: usize = 4096;
/// The most bytes of one whole line of the writes record, its line feed apart. The wrapper appends no longer
/// line and the record's reader holds each line to it ahead of the line's decode. It is far past the longest
/// line of a write the exercise's drivers take, a write's with one digest for each piece: a line passes it
/// only for one transfer of more than about sixty mebibytes.
pub(crate) const LINE_LIMIT: usize = 1 << 20;

/// The first line of the writes record: the record's name, the start that wrote it, bound by the digest of that
/// start's own record, and the instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) ordinal: u64,
    /// The SHA-256 of the start record of the start that created the record, as that record stood at the
    /// creation. A start record states its boot and its clock readings, so the digest is one start's own,
    /// whatever ordinal another start of the directory drew.
    pub(crate) started: String,
    pub(crate) instant: Instant,
}

impl Header {
    pub(crate) fn line(&self) -> String {
        let (authority, coverage) = Composition::Cache { named: None }.words();
        let value = json!({
            "record": WRITES,
            "form": FORM,
            "run": self.run,
            "cycle": self.cycle,
            "ordinal": self.ordinal,
            "started": self.started,
            "authority": authority,
            "coverage": coverage,
            "instant": self.instant.name(),
            "piece": PIECE,
        });
        format!("{value}\n")
    }

    /// `parse` reads a header line, with its line feed: `None` for a line that is not, byte for byte, the line
    /// [`Header::line`] writes for the header it states, which refuses another record, form, composition or piece
    /// length, a repeated or foreign member and a missing line feed, and as [`Header::stated`].
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(line.strip_suffix('\n')?).ok()?;
        let header = Self::stated(&value)?;
        (header.line() == line).then_some(header)
    }

    /// `stated` is the header whose members `value` states, a writes record's first line or a trip record's
    /// line: `None` for a run outside the rule of a run's name, the ordinal 0, which no start draws, a start
    /// record's digest of another form and a word that names no state.
    fn stated(value: &Value) -> Option<Self> {
        let run = value["run"].as_str().filter(|run| ledger::named(run))?;
        let started = value["started"].as_str();
        Some(Self {
            run: run.to_owned(),
            cycle: value["cycle"].as_u64()?,
            ordinal: value["ordinal"].as_u64().filter(|ordinal| *ordinal > 0)?,
            started: started.filter(|digest| digest_formed(digest))?.to_owned(),
            instant: Instant::parse(value["instant"].as_str()?)?,
        })
    }

    /// `of` reads the header of the record whose bytes `record` opens with, under the bound of a line: the
    /// first line, with its line feed, inside the first [`LINE_LIMIT`] bytes, as [`Header::parse`] takes
    /// it. Every reader of a record's bytes takes its header here, so none decodes a first line ahead of
    /// the bound: the look for the line feed ends at the bound, and a first line that passes it is not
    /// read as text and not decoded.
    ///
    /// `None` for bytes that hold no line feed inside the bound, and as [`Header::parse`].
    pub(crate) fn of(record: &[u8]) -> Option<Self> {
        let within = &record[..record.len().min(LINE_LIMIT)];
        let feed = within.iter().position(|byte| *byte == b'\n')?;
        Self::parse(std::str::from_utf8(&within[..=feed]).ok()?)
    }

    /// `created` holds the header to the start that created its record: the start record that stands in `dir`
    /// at the header's ordinal is, by its SHA-256, the one the header states. The ordinal alone names no
    /// start: a start behind a wipe that left the record draws it again, and leaves another start record.
    ///
    /// # Errors
    ///
    /// The reason, where no start record reads at the header's ordinal and where the one that stands there
    /// has another digest than the header states.
    pub(crate) fn created(&self, dir: &Path) -> Result<(), String> {
        let writer = self.ordinal;
        match super::reading::launched(dir, writer) {
            Some(stands) if stands == self.started => Ok(()),
            Some(_) => Err(format!(
                "{WRITES} states the start {writer} by another start record than the one that stands at \
                 that ordinal: another start created it"
            )),
            None => Err(format!(
                "{WRITES} states the start {writer}, whose start record does not read"
            )),
        }
    }

    /// `first` holds the header's writer to the cycle's first tenure: no start below it entered a tenure of
    /// `base`'s run and cycle in `dir` ([`preceded`]). A record whose writer stands behind an earlier entered
    /// tenure states the later tenure's writes alone, in the place of a record that the earlier tenure
    /// began and that is lost, or beside writes of a tenure that ran under no instant: the device may hold
    /// completed writes the record does not state.
    ///
    /// # Errors
    ///
    /// The reason, with the earlier start that entered a tenure, and as [`preceded`].
    pub(crate) fn first(&self, dir: &Path, base: &Base) -> Result<(), String> {
        let writer = self.ordinal;
        match preceded(dir, base, writer)? {
            None => Ok(()),
            Some(earlier) => Err(format!(
                "the start {earlier} entered a tenure ahead of the start {writer} that {WRITES} states: the \
                 record is not the cycle's first tenure's, and the device may hold that tenure's writes"
            )),
        }
    }
}

/// `preceded` is the lowest start below `ordinal` that entered a tenure of `base`'s run and cycle, by the
/// cell's owner records in `dir` ([`ran`]), or `None` where no start below it did. The cell's owner
/// publishes its tenure record ahead of its first device step, so a start that left none of an owner's
/// records passed no write to the device, and the lowest start that left one is the cycle's first tenure.
/// The records are the cell's own: this reads them and writes no entry of its own.
///
/// # Errors
///
/// The reason, where the directory's owner records do not list, and as [`ran`] for a start below
/// `ordinal`: such an entry states a tenure this cycle cannot place.
pub(crate) fn preceded(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<u64>, String> {
    let mut below = Vec::new();
    for kind in ["tenure"].into_iter().chain(OWNED) {
        let listed = ordinals(dir, kind);
        let listed = listed.map_err(|error| format!("the {kind} records: {:?}", error.kind()))?;
        below.extend(listed.into_iter().filter(|start| *start < ordinal));
    }
    below.sort_unstable();
    below.dedup();
    for start in below {
        if ran(dir, start, base)? {
            return Ok(Some(start));
        }
    }
    Ok(None)
}

/// Kinds of records that the cell's owner of a start writes behind that start's tenure record, and that no
/// other command of the cell writes: the open record, accepted or refused; the ready record, behind an
/// accepted open; the took record, once the owner holds the device; the end record, behind the tenure's
/// return; and the endings record, which a gated owner whose start's words arm it creates behind its open
/// record, at the first fill or invalidation it ends. An entry at such a name counts by its presence alone,
/// whatever it holds, and its absence shows nothing. The cell's admission of an owner reads the same five beside
/// the tenure record. The list is not every record that an owner alone writes: the gated start's record
/// `cell-gated.<n>` stands outside it, as it stands outside the cell's.
const OWNED: [&str; 5] = ["open", "ready", "took", "end", "endings"];

/// `left` is the name of the first record of [`OWNED`] at which an entry stands in `dir` for the start
/// `ordinal`, or `None` where none stands. It looks each name up and opens no entry, so an entry of any
/// type counts, whatever it holds.
///
/// # Errors
///
/// The reason, where the lookup of one of the names fails for another cause than that no entry stands.
pub(crate) fn left(dir: &Path, ordinal: u64) -> Result<Option<String>, String> {
    for kind in OWNED {
        let name = record_name(kind, ordinal);
        match std::fs::symlink_metadata(dir.join(&name)) {
            Ok(_) => return Ok(Some(name)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{name}: {:?}", error.kind())),
        }
    }
    Ok(None)
}

/// `ran` is whether an owner of the start `ordinal` entered a tenure of `base`'s run and cycle, by the
/// cell's records in `dir`: the start's tenure record stands, or, with no tenure record, an entry stands at
/// the name of one of the records of [`OWNED`], which only an owner that entered its tenure writes. The cell's
/// owner publishes its tenure record first, under the owner lock, and each of those records behind it, so
/// such an entry with no tenure record is what stands of a tenure whose own record is gone: the device may
/// hold that tenure's writes as it may behind a tenure record. An entry of any kind at such a name counts,
/// as it does for the cell's own admission of an owner.
///
/// # Errors
///
/// The reason, where the tenure record does not read or is not the run's and cycle's, and as [`left`].
pub(crate) fn ran(dir: &Path, ordinal: u64, base: &Base) -> Result<bool, String> {
    Ok(entered(dir, ordinal, base)? || left(dir, ordinal)?.is_some())
}

/// `standing` returns the header of the writes record in `dir`, or `None` where no entry stands at its name. It
/// opens the entry without following a link or waiting on a FIFO's writer, and reads at most `HEADER_LIMIT`
/// bytes of it.
///
/// # Errors
///
/// The reason, for a first line that is no header of the record, which a creation cut ahead of the header's line
/// feed leaves, and for an entry that is no regular file or does not open or read.
pub(crate) fn standing(dir: &Path) -> Result<Option<Header>, String> {
    let read = state::read_bounded(dir, WRITES, HEADER_LIMIT - 1)
        .map_err(|error| format!("{WRITES} does not read: {:?}", error.kind()))?;
    let Some(bytes) = read else {
        return Ok(None);
    };
    Header::of(&bytes)
        .map(Some)
        .ok_or_else(|| format!("{WRITES} opens with no header of the record"))
}

pub(crate) fn pointing(dir: &Path) -> Result<Option<bool>, String> {
    let read = state::read_bounded(dir, WRITES, HEADER_LIMIT - 1)
        .map_err(|error| format!("{WRITES} does not read: {:?}", error.kind()))?;
    let second = read.as_deref().and_then(|bytes| {
        let mut lines = bytes.split_inclusive(|byte| *byte == b'\n').skip(1);
        lines.next()?.strip_suffix(b"\n")
    });
    let armed = second.and_then(|line| serde_json::from_slice::<Value>(line).ok());
    let armed = armed.as_ref().and_then(super::reading::armed_by);
    Ok(armed.map(|(_, _, arm)| arm.behind))
}

/// `created_by` holds the writes record that stands in `dir` to the start `writer`: its header states that
/// start and binds it, by the digest it states, to the start record that stands at that ordinal
/// ([`Header::created`]). A command that armed beside the record reads the header again here, so a record
/// replaced behind that first read is held as it stands now.
///
/// # Errors
///
/// The reason, as [`standing`] and [`Header::created`], and for a record that no longer stands or states
/// another start than `writer`.
pub(crate) fn created_by(dir: &Path, writer: u64) -> Result<(), String> {
    match standing(dir)? {
        Some(header) if header.ordinal == writer => header.created(dir),
        Some(header) => Err(format!("{WRITES} now states the start {}", header.ordinal)),
        None => Err(format!("{WRITES} no longer stands")),
    }
}

/// What a command's tenure does with the writes record of its state directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Armed {
    /// The command names no instant: the tenure runs unrecorded.
    Nothing,
    /// No writes record stands: the tenure of this start is the cycle's first under the instant, and records,
    /// where the command's admission finds no earlier start that entered a tenure ([`preceded`]).
    First(Instant),
    Pointed(Instant),
    /// The cycle's writes record stands, written by the start of this ordinal: a later tenure of the cycle,
    /// which runs unrecorded.
    Later(Instant, u64),
}

impl Armed {
    pub(crate) fn instant(self) -> Option<Instant> {
        match self {
            Self::Nothing => None,
            Self::First(instant) | Self::Pointed(instant) | Self::Later(instant, _) => {
                Some(instant)
            }
        }
    }
}

/// `armed` reads what a command that names `named` arms beside the writes record of `dir`, for the command's
/// `(run, cycle)`. A command that names no instant reads no record. A cycle arms once: a tenure arms only
/// where neither record of an earlier arming stands, and a trip record is taken only as the hold of the
/// tenure the writes record states.
///
/// # Errors
///
/// The reason, as [`standing`] and for a record of another run or cycle or of another instant than `named`;
/// as [`Trip::standing`], a trip record beside the mark of a pending publish among it, for a trip record
/// that stands beside no writes record, and for one of another
/// tenure than the writes record's header states, by its run, cycle, start, start record and instant.
pub(crate) fn armed(
    named: Option<Instant>,
    dir: &Path,
    (run, cycle): (&str, u64),
) -> Result<Armed, String> {
    let Some(instant) = named else {
        return Ok(Armed::Nothing);
    };
    let trip = Trip::standing(dir)?;
    let wiped = format!(
        "a wipe removes it ahead of a cycle's first start, only {}",
        super::authority::QUIET
    );
    match standing(dir)? {
        None if trip.is_some() => Err(format!("{TRIP} stands and no {WRITES} does: {wiped}")),
        None => Ok(Armed::First(instant)),
        Some(header) if (header.run.as_str(), header.cycle) != (run, cycle) => Err(format!(
            "{WRITES} is of run {} and cycle {}: {wiped}",
            header.run, header.cycle,
        )),
        Some(header) if header.instant != instant => Err(format!(
            "{WRITES} states the instant {}: both starts of a cycle take the same words",
            header.instant.name()
        )),
        Some(header) if trip.is_some_and(|trip| trip.of != header) => Err(format!(
            "{TRIP} is of another tenure than {WRITES} states: {wiped}"
        )),
        Some(header) => Ok(Armed::Later(instant, header.ordinal)),
    }
}

/// The file of a writes record as [`Writes`] drives it. `sync` returns once every appended byte is on stable
/// storage. [`Writes::line`] calls both while the wrapper holds the record's one borrow, so an implementation
/// reads nothing of the wrapper or its adapter.
pub(crate) trait Journal {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()>;

    fn sync(&mut self) -> io::Result<()>;
}

/// The record's file, with the name it was created at and the count of the bytes appended to it.
struct Filed {
    file: File,
    path: PathBuf,
    len: u64,
}

impl Journal for Filed {
    /// An append first holds the record's name to this file, alone and at the length its appends left, so a
    /// record that was moved, unlinked, linked again or resized since its last line takes no further line. The
    /// check reads the name once, ahead of the append: a change behind it shows at the next line.
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        state::installed(&self.path, &self.file)?;
        let held = self.file.metadata()?;
        if (held.nlink(), held.len()) != (1, self.len) {
            return Err(io::Error::other(format!(
                "{WRITES} is linked again or resized"
            )));
        }
        self.file.write_all(bytes)?;
        self.len += bytes.len() as u64;
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        self.file.sync_data()
    }
}

/// The writes record of one tenure. A line is on stable storage before [`Writes::line`] returns `true` for it; a
/// latched record may end in a line that did not sync, whole or in part. No line of the record passes `limit`
/// bytes, the bound the record's reader holds a whole line to ([`LINE_LIMIT`]), and no hold stands whose
/// trip record's line would pass it.
pub(crate) struct Writes {
    journal: Box<dyn Journal>,
    next: u64,
    /// The number the next attach's line states: the count of the attaches' lines appended so far.
    attaches: u64,
    latched: bool,
    limit: usize,
    /// The directory the record was begun in and its header, which name the tenure's trip record, until the
    /// record's one arming takes them.
    of: Option<(PathBuf, Header)>,
    /// The hold the record arms, until its arming ends or its hold stands.
    hold: Option<Box<Hold>>,
    /// Whether a hold stands: the trip record's publish returned and the mark of that publish came
    /// away. It is set ahead of the park's call.
    parked: bool,
    /// The writes a driver of the tenure was handed whose end no wrapper has seen, by number, start and
    /// length: a write leaves the list at its refusal, once its completion is handed on, at a proven stop
    /// of its driver and where its token is submitted again.
    flying: Vec<(u64, u64, u32)>,
    pointed: bool,
}

/// Whether two device ranges, each a start and a length in bytes, share a byte.
fn overlap((start, len): (u64, u32), (other, span): (u64, u32)) -> bool {
    start < other + u64::from(span) && other < start + u64::from(len)
}

/// The first byte of the delta region and the first byte of the payload under `layout`: the delta region
/// stands behind the checkpoint slots and the payload behind the layout's units. `None` where an edge is
/// no byte a device range can state: a volume record's layout is stored text, and a count of units whose
/// bytes pass the range of an offset names no region.
fn regions(layout: &Layout) -> Option<(u64, u64)> {
    let unit = IO_UNIT as u64;
    let slots = u64::from(layout.slots).checked_mul(u64::from(layout.slot_units))?;
    let delta = FIRST_SLOT_UNIT.checked_add(slots)?.checked_mul(unit)?;
    let payload = { layout.units }.checked_mul(unit)?;
    Some((delta, payload))
}

impl Writes {
    /// `begin` creates the record in `dir` with `header` as its first line. The header's line feed is appended
    /// and synced behind the sync of the file and of the directory's entry, so a creation cut ahead of either
    /// leaves a first line that [`Header::parse`] refuses. The line feed is appended only where the record's name
    /// still holds the created file.
    ///
    /// # Errors
    ///
    /// `AlreadyExists` where an entry stands at the record's name, and the error of the open, of a write or of a
    /// sync; a record created ahead of a failed step stays.
    pub(crate) fn begin(dir: &Path, header: &Header) -> io::Result<Self> {
        let path = dir.join(WRITES);
        let file = std::fs::OpenOptions::new()
            .append(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(&path)?;
        let mut filed = Filed { file, path, len: 0 };
        let line = header.line();
        let (stated, feed) = line.split_at(line.len() - 1);
        filed.append(stated.as_bytes())?;
        filed.file.sync_all()?;
        state::sync_directory(dir)?;
        filed.append(feed.as_bytes())?;
        filed.sync()?;
        Ok(Self {
            of: Some((dir.to_path_buf(), header.clone())),
            ..Self::over(Box::new(filed))
        })
    }

    /// `over` is the record of the lines appended to `journal` behind a header that stands there.
    pub(crate) fn over(journal: Box<dyn Journal>) -> Self {
        Self {
            journal,
            next: 0,
            attaches: 0,
            latched: false,
            limit: LINE_LIMIT,
            of: None,
            hold: None,
            parked: false,
            flying: Vec::new(),
            pointed: false,
        }
    }

    pub(crate) fn pointed(&mut self) {
        self.pointed = true;
    }

    /// `arm` arms the hold of the record's instant for the tenure, whose regions `layout` states, and
    /// returns it: `park` runs once the hold stands. A record arms only ahead of its first attach: the
    /// hold names its write by the writes a driver took ahead of it, and counts them from its arming on,
    /// so behind a wrapped driver, which may have passed a write on, it arms nothing and returns `None`.
    /// A record arms once: the call takes the record's
    /// directory and header with it, so a second call arms nothing, returns `None` and leaves the hold as it
    /// stands, a landed write that waits for its completion included, and ended as it ended. A record that
    /// was begun in no directory names no trip record, arms nothing and returns `None`. A layout whose
    /// regions are no bytes of a device ([`regions`]) arms nothing either: the call spends the record's one
    /// arming and returns `None`.
    pub(crate) fn arm(&mut self, layout: &Layout, park: Box<dyn FnMut()>) -> Option<&mut Hold> {
        if self.attaches > 0 {
            return None;
        }
        let (dir, of) = self.of.take()?;
        let (delta, payload) = regions(layout)?;
        self.hold = Some(Box::new(Hold {
            dir,
            of,
            delta,
            payload,
            void: None,
            first_root: None,
            filled: None,
            landing: None,
            behind: self.pointed.then(Behind::default),
            full: None,
            stalled: 0,
            clock: Box::new(|| None),
            turn: Box::new(std::hint::spin_loop),
            park,
        }));
        self.hold.as_deref_mut()
    }

    /// Whether a hold of the record stands: its trip record's publish returned and the mark of that
    /// publish came away, which a park that returns shows.
    pub(crate) fn parked(&self) -> bool {
        self.parked
    }

    /// `regioned` appends and syncs the line that states the regions the record's hold was armed by:
    /// the hold's instant, the first byte of the delta region and the first byte of the payload, as
    /// [`regions`] gave them for the layout of the arming ([`Writes::arm`]). The command that armed the
    /// hold calls it once, behind the arming and ahead of the tenure's first driver, so the line is the
    /// record's first behind its header and stands ahead of the first attach's line. A replay holds the
    /// hold to the write its state names by these two bytes ([`refuted`]), and takes no record of a hold
    /// that lacks the line: the record states the regions itself, bound to its tenure by its header,
    /// and no reader sizes them again from its own words. It returns whether the line is on stable
    /// storage. A line that does not sync latches the record, as any line does, so no write of the
    /// tenure passes on behind an arming the record does not state; a record that arms no hold states
    /// nothing and returns `false`.
    pub(crate) fn regioned(&mut self) -> bool {
        let Some(hold) = self.hold.as_deref() else {
            return false;
        };
        let mut armed = json!({
            "instant": hold.of.instant.name(),
            "delta": hold.delta,
            "payload": hold.payload,
        });
        if hold.behind.is_some() {
            armed["behind"] = PUBLICATION.into();
        }
        if let Some(full) = hold.full {
            armed["full"] =
                json!({ "reads": full.reads, "writes": full.writes, "depth": full.depth });
        }
        self.line(&json!({ "armed": armed }))
    }

    /// `laid` holds the hold's regions to `layout`, the layout of the volume record that the tenure's
    /// sizing read and that the tenure's storage is built over. The hold was armed by the layout the
    /// owner sizes, which is the tenure's where the tenure seeds its store; a store that stands with a
    /// longer prefix puts the payload further out, and a write into its delta region would then count as
    /// a payload write. Where the regions differ the arming is void: the hold takes no write, and the
    /// first write it would take passes on behind an `unheld` line that says so. A layout whose regions
    /// are no bytes of a device ([`regions`]) differs from every layout a hold was armed by.
    pub(crate) fn laid(&mut self, layout: &Layout) {
        if let Some(hold) = self.hold.as_mut()
            && Some((hold.delta, hold.payload)) != regions(layout)
        {
            hold.void = Some("the volume record's layout is not the layout the hold was armed by");
        }
    }

    /// Whether the hold owns a byte of `range`: a landed write of that range was passed on and the hold
    /// waits for its completion.
    fn owns(&self, range: (u64, u32)) -> bool {
        let landing = self.hold.as_ref().and_then(|hold| hold.landing.as_ref());
        landing.is_some_and(|(_, _, trip)| overlap((trip.start, trip.len), range))
    }

    /// Whether a write that a driver of the tenure may still hold shares a byte with `range`.
    fn contended(&self, range: (u64, u32)) -> bool {
        let over = |&(_, start, len): &(u64, u64, u32)| overlap((start, len), range);
        self.flying.iter().any(over)
    }

    /// `within` holds each line appended from here on to `limit` bytes where that is below [`LINE_LIMIT`]: a
    /// case reaches the bound with a write of a few pieces, behind its attach's line, which is longer.
    pub(crate) fn within(&mut self, limit: usize) {
        self.limit = limit.min(LINE_LIMIT);
    }

    pub(crate) fn latched(&self) -> bool {
        self.latched
    }

    /// `line` appends `value` as one line and syncs it. It returns `false`, and latches, where the record is
    /// latched or the append or the sync fails. The latch stands while the journal runs, so an append or a sync
    /// that unwinds leaves the record latched. A line longer than the record's bound is not appended: the
    /// record's reader refuses a record from such a line on, so the record latches with its reason told, ahead
    /// of the command the line would state, and stays readable up to its last line.
    #[must_use = "a write or a write's completion passes on only behind its synced line"]
    fn line(&mut self, value: &Value) -> bool {
        if self.latched {
            return false;
        }
        self.latched = true;
        let line = format!("{value}\n");
        if line.len() - 1 > self.limit {
            let (len, limit) = (line.len() - 1, self.limit);
            told(format_args!(
                "{WRITES}: a line of {len} bytes passes the {limit} its reader takes; the record latches"
            ));
            return false;
        }
        let synced = (self.journal.append(line.as_bytes())).and_then(|()| self.journal.sync());
        self.latched = synced.is_err();
        !self.latched
    }
}

fn status(status: DeviceStatus) -> Value {
    match status {
        DeviceStatus::Nvme(raw) => json!({ "nvme": raw }),
        DeviceStatus::Kernel(result) => json!({ "kernel": result }),
    }
}

const LATCHED: SubmitRefusal = SubmitRefusal {
    reason: RefusalReason::DeviceGone,
    code: None,
};

/// The refusal of a write over the range of a landed write the hold waits on: the caller keeps the write
/// and submits it again, as behind a full queue.
const RANGE_HELD: SubmitRefusal = SubmitRefusal {
    reason: RefusalReason::QueueFull,
    code: None,
};

/// Why an arming is void behind a write's submit that unwound in the driver, as the arming's `unheld`
/// line states it.
const UNWOUND: &str = "the submit of an earlier write unwound, and the driver may hold that write";

/// If the driver loses its device while the read at the hold is outstanding, the owner reports `LOST` and the
/// held write's submit unwinds with `LOST` as the payload.
const LOST: &str = "the driver lost its device with the read at the hold outstanding";

/// One write the wrapper passed on whose completion it has not handed to its caller.
#[derive(Debug, Clone, Copy)]
struct Passed {
    token: CommandToken,
    number: u64,
    len: u32,
}

/// The read at the hold: the held write's token, under which the read goes out, that write's buffer,
/// which the read fills, and the write's own bytes, which the wrapper keeps until the read has ended.
struct Probe {
    token: CommandToken,
    memory: DmaRange,
    saved: Vec<u8>,
}

/// The name of the trip record in the state directory.
pub(crate) const TRIP: &str = "cell-trip";
/// The form of the trip record.
const TRIP_FORM: u64 = 2;
/// Device commands address whole sectors ([`DeviceRange::new`]).
pub(crate) const SHORTEST_PIECE: usize = crate::storage::SECTOR;

/// For a landed hold, `sha256` covers the first `len` bytes read at the hold from the piece that begins
/// `offset` bytes into the held range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Prefix {
    pub(crate) offset: u64,
    pub(crate) len: u32,
    pub(crate) sha256: String,
}

/// The count a hold of a loaded tenure waits for (FULL-TABLE): the read commands of the attach shape's read
/// share and the writes its PUTs hold open, over a table of `depth` slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Full {
    pub(crate) reads: u32,
    pub(crate) writes: u32,
    pub(crate) depth: u32,
}

/// The picks a wrapper answers with no completion while it waits for a full table. A unit's poll picks many
/// thousand times a second, so the bound is some minutes of an idle device.
pub(crate) const STALL: u64 = 1 << 24;

/// The command table at a hold, as the wrapper counts it: the commands it passed to the driver and has not
/// handed back to the cache, by kind, with a kept write among the writes, which holds its slot though no
/// driver took it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Table {
    pub(crate) depth: u32,
    pub(crate) reads: u32,
    /// Writes that start in the payload.
    pub(crate) writes: u32,
    /// Writes that start ahead of the payload: checkpoint units, delta blocks and root slots.
    pub(crate) metadata: u32,
    pub(crate) reservations: u32,
    /// `depth` less the four counts.
    pub(crate) free: u32,
    /// The cell clock's reading at the hold, in microseconds, or `None` where the clock gave none.
    pub(crate) at_us: Option<u64>,
}

impl Table {
    fn stated(value: &Value) -> Option<Self> {
        let object = value.as_object().filter(|object| object.len() == 7)?;
        let count = |name: &str| u32::try_from(object.get(name)?.as_u64()?).ok();
        let at_us = match object.get("at_us")? {
            Value::Null => None,
            at => Some(at.as_u64()?),
        };
        Some(Self {
            depth: count("depth")?,
            reads: count("reads")?,
            writes: count("writes")?,
            metadata: count("metadata")?,
            reservations: count("reservations")?,
            free: count("free")?,
            at_us,
        })
    }

    fn value(&self) -> Value {
        json!({
            "depth": self.depth,
            "reads": self.reads,
            "writes": self.writes,
            "metadata": self.metadata,
            "reservations": self.reservations,
            "free": self.free,
            "at_us": self.at_us,
        })
    }
}

/// The trip record: the one line that states a hold that stands. It names the tenure as the header of that
/// tenure's writes record does, so a reader holds the two records to each other by their members.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Trip {
    pub(crate) of: Header,
    /// Whether the write was kept from the device. A landed write was passed on, and its completion, which
    /// stated a whole transfer, was withheld from the cache.
    pub(crate) kept: bool,
    pub(crate) start: u64,
    pub(crate) len: u32,
    /// One SHA-256 for each piece of the bytes the write's range held at the hold, as the read through the
    /// driver gave them, and one for each piece of the write's own bytes.
    pub(crate) old: Vec<String>,
    pub(crate) new: Vec<String>,
    /// For a landed hold, `prefixes` stores a digest for each shorter prefix of each piece read at the
    /// hold. For a kept hold, `prefixes` stays empty because the medium retains the range's contents.
    pub(crate) prefixes: Vec<Prefix>,
    pub(crate) removed: Vec<Removed>,
    /// The command table at the hold, for a hold that waited for a full table (FULL-TABLE), and `None` for
    /// every other hold.
    pub(crate) table: Option<Table>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Removed {
    pub(crate) key: String,
    pub(crate) version: u64,
}

fn removes(instant: Instant) -> bool {
    matches!(
        instant,
        Instant::InvalidationWrite | Instant::InvalidationLanded
    )
}

fn removals(unit: &[u8]) -> Vec<Removed> {
    let Some((key, session, ..)) = framing(unit) else {
        return Vec::new();
    };
    let named = u32::from_be_bytes([key[8], key[9], key[10], key[11]]);
    let Some(shard) = Shard::new(named) else {
        return Vec::new();
    };
    let write = match key {
        key if key == delta::key(shard) => BlockWrite::Atomic,
        key if key == delta::sectored_key(shard) => BlockWrite::Sealed,
        _ => return Vec::new(),
    };
    let crc = Crc32c::detect();
    let block = |lsn| Block {
        shard,
        session,
        lsn,
    };
    let (mut first, mut again) = (unit.to_vec(), unit.to_vec());
    let parts = match delta::open(crc, write, block(0), session, &mut first, Vec::new()) {
        Ok(parts) => parts,
        Err(BlockHole::Header(HeaderMismatch::Allocation { found, .. })) => {
            let Ok(parts) = delta::open(crc, write, block(found), session, &mut again, Vec::new())
            else {
                return Vec::new();
            };
            parts
        }
        Err(_) => return Vec::new(),
    };
    let removed = |(head, body): &delta::Part<'_>| match Record::decode(head.kind, body)? {
        Record::Remove {
            identity,
            cause: Cause::Invalidate,
        } => Some(Removed {
            key: hex(&identity.key),
            version: identity.version,
        }),
        _ => None,
    };
    parts.iter().filter_map(removed).collect()
}

impl Trip {
    pub(crate) fn line(&self) -> String {
        let (authority, coverage) = Composition::Cache { named: None }.words();
        let of = &self.of;
        let prefix = |prefix: &Prefix| {
            let (offset, len) = (prefix.offset, prefix.len);
            json!({ "offset": offset, "len": len, "sha256": prefix.sha256 })
        };
        let prefixes: Vec<Value> = self.prefixes.iter().map(prefix).collect();
        let mut value = json!({
            "record": TRIP,
            "form": TRIP_FORM,
            "run": of.run,
            "cycle": of.cycle,
            "ordinal": of.ordinal,
            "started": of.started,
            "authority": authority,
            "coverage": coverage,
            "instant": of.instant.name(),
            "kept": self.kept,
            "start": self.start,
            "len": self.len,
            "old": self.old,
            "new": self.new,
            "prefixes": prefixes,
        });
        if removes(of.instant) {
            let removed =
                |removed: &Removed| json!({ "key": removed.key, "version": removed.version });
            value["removed"] = self.removed.iter().map(removed).collect();
        }
        if let Some(table) = &self.table {
            value["table"] = table.value();
        }
        format!("{value}\n")
    }

    /// Each `(offset, len)` identifies a piece prefix recorded for a landed hold of `held` bytes. Each
    /// piece contributes one prefix for each positive multiple of [`SHORTEST_PIECE`] strictly below its
    /// length. `places` orders prefixes by increasing `offset`, then by increasing `len`.
    fn places(held: usize) -> impl Iterator<Item = (usize, usize)> {
        (0..held).step_by(PIECE).flat_map(move |offset| {
            let piece = (held - offset).min(PIECE);
            let shorter = (SHORTEST_PIECE..piece).step_by(SHORTEST_PIECE);
            shorter.map(move |len| (offset, len))
        })
    }

    /// `bytes` must contain the held range as read at the hold. `prefixes` returns one [`Prefix`] for each
    /// place of [`Trip::places`], in that order.
    pub(crate) fn prefixes(bytes: &[u8]) -> Vec<Prefix> {
        let digest = |(offset, len): (usize, usize)| Prefix {
            offset: offset as u64,
            len: len as u32,
            sha256: sha256_of(&bytes[offset..offset + len]),
        };
        Self::places(bytes.len()).map(digest).collect()
    }

    /// `parse` reads a trip record's line, with its line feed: `None` for a line that is not, byte for byte,
    /// the line [`Trip::line`] writes for the hold it states. So it refuses a header's member that
    /// [`Header::stated`] refuses, a range no device command names (a start or a length off the device's
    /// sector, a length of no byte, an end past the last byte a start can state), a range that is not
    /// the shape of its state's write ([`shaped`]), lists that are not one digest for each piece of the
    /// range, and a `kept` that is not its instant's.
    /// A landed hold's `prefixes` must match [`Trip::places`] for the range's length, entry for entry,
    /// each with a formed digest. A kept hold requires an empty `prefixes` list. The line's `form` must
    /// match the value emitted by [`Trip::line`] because `parse` requires a byte-for-byte round trip.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(line.strip_suffix('\n')?).ok()?;
        let digests = |member: &Value| -> Option<Vec<String>> {
            let formed = |text: &&str| digest_formed(text);
            let text = |digest: &Value| Some(digest.as_str().filter(formed)?.to_owned());
            member.as_array()?.iter().map(text).collect()
        };
        let prefix = |entry: &Value| -> Option<Prefix> {
            let entry = entry.as_object().filter(|entry| entry.len() == 3)?;
            let sha256 = entry.get("sha256")?.as_str()?;
            Some(Prefix {
                offset: entry.get("offset")?.as_u64()?,
                len: u32::try_from(entry.get("len")?.as_u64()?).ok()?,
                sha256: digest_formed(sha256).then(|| sha256.to_owned())?,
            })
        };
        let prefixes = value["prefixes"].as_array()?.iter().map(prefix);
        let removed = |entry: &Value| -> Option<Removed> {
            let entry = entry.as_object().filter(|entry| entry.len() == 2)?;
            let key = entry.get("key")?.as_str()?;
            Some(Removed {
                key: digest_formed(key).then(|| key.to_owned())?,
                version: entry.get("version")?.as_u64()?,
            })
        };
        let of = Header::stated(&value)?;
        let removed = match removes(of.instant) {
            true => {
                (value["removed"].as_array()?.iter().map(removed)).collect::<Option<Vec<_>>>()?
            }
            false => Vec::new(),
        };
        let trip = Self {
            of,
            kept: value["kept"].as_bool()?,
            start: value["start"].as_u64()?,
            len: u32::try_from(value["len"].as_u64()?).ok()?,
            old: digests(&value["old"])?,
            new: digests(&value["new"])?,
            prefixes: prefixes.collect::<Option<_>>()?,
            removed,
            table: match value.get("table") {
                None => None,
                Some(table) => Some(Table::stated(table)?),
            },
        };
        let pieces = (trip.len as usize).div_ceil(PIECE);
        let whole = trip.len > 0 && (trip.old.len(), trip.new.len()) == (pieces, pieces);
        let whole = whole && trip.removed.is_empty() != removes(trip.of.instant);
        // The range is one a device command names, of the shape of the state's write.
        let ranged = DeviceRange::new(trip.start, trip.len).is_ok();
        let whole = whole && ranged && shaped(trip.of.instant, (trip.start, trip.len));
        // Whether a write is kept is its instant's: a record that states the other is none of the wrapper's.
        let whole = whole && trip.kept == trip.of.instant.keeps();
        // The wrapper records the prefixes of a landed hold's whole range, in the order of
        // `Trip::places`, and records an empty `prefixes` list for a kept hold.
        let due = Self::places(if trip.kept { 0 } else { trip.len as usize });
        let due = due.map(|(offset, len)| (offset as u64, len as u32));
        let stated = (trip.prefixes.iter()).map(|prefix| (prefix.offset, prefix.len));
        let whole = whole && stated.eq(due);
        (whole && trip.line() == line).then_some(trip)
    }

    /// `found` is the entry at the trip record's name in `dir` as one read gives it, or `None` where no
    /// entry stands: the SHA-256 of its bytes, and the trip record they state, `None` for bytes that are
    /// no trip record's line. A reader that holds a later look to an earlier one compares the digests.
    ///
    /// # Errors
    ///
    /// The reason, for an entry that does not read.
    pub(crate) fn found(dir: &Path) -> Result<Option<(String, Option<Self>)>, String> {
        let text = state::read(dir, TRIP)
            .map_err(|error| format!("{TRIP} does not read: {:?}", error.kind()))?;
        Ok(text.map(|text| (sha256_of(text.as_bytes()), Self::parse(&text))))
    }

    /// `stated` is the trip record that `found`, one look at the record's name ([`Trip::found`]), gave,
    /// or `None` where no entry stood.
    ///
    /// # Errors
    ///
    /// The reason, as [`Trip::found`] and for an entry that is no trip record's line.
    pub(crate) fn stated(
        found: Result<Option<(String, Option<Self>)>, String>,
    ) -> Result<Option<Self>, String> {
        let stated = |(_, trip): (String, Option<Self>)| {
            trip.ok_or(format!("{TRIP} is no record of a hold"))
        };
        found?.map(stated).transpose()
    }

    /// `standing` is the trip record of `dir` as a reader takes it, or `None` where no entry stands at
    /// its name: the record one look at its name gives ([`Trip::found`]), held to the mark of a pending
    /// publish ([`Trip::confirmed`]).
    ///
    /// # Errors
    ///
    /// The reason, for an entry that does not read, for one that is no trip record's line, and for a
    /// trip record whose publish is not confirmed.
    pub(crate) fn standing(dir: &Path) -> Result<Option<Self>, String> {
        Self::confirmed(dir, Self::found(dir))
    }

    /// `confirmed` is the trip record that `found`, one look at the record's name in `dir`, gave
    /// ([`Trip::stated`]), taken only as a record whose publish is confirmed: no entry stands at the
    /// name of the pending mark ([`PENDING`]), and none is that mark moved aside. The wrapper makes
    /// the mark durable ahead of the trip
    /// record's rename and takes it away only behind a publish that returned, so a trip record beside
    /// it is one whose publish failed, was cut by the owner's end, or is still under way: it is no
    /// proof of a hold that stands, and the start, the owner's admission, the reading and the check
    /// each refuse it here. The mark is looked for behind the look that gave `found`: a trip record
    /// that stood at that look, beside no mark now, is one whose publish returned in between. An owner
    /// that ends inside the mark's removal, behind the unlink of the mark, leaves
    /// such a record with no call of the park behind it; the device stands as the hold left it.
    ///
    /// The record is taken where three looks agree, in this order: no entry stands at the mark's
    /// name; no entry of `dir` is the mark moved aside ([`moved_aside`]); and again no entry stands
    /// at the mark's name. The cell's removal of the mark renames it aside ahead of its comparison,
    /// and returns an entry to the mark's name where that comparison fails, so the mark's name is
    /// empty from that rename until the entry is unlinked aside or returned. A reader that saw the
    /// name empty and no entry aside looked behind the unlink, where nothing can be returned, or
    /// behind the return, where the name holds an entry again and the third look refuses. So no
    /// reader takes a trip record while a removal of its mark can still return the mark, and an
    /// owner that sees an entry at the mark's name behind a removal that failed withdraws a record
    /// that no reader took ([`unmarked`]).
    /// A mark left aside, by an owner that ended inside its removal or by a removal whose unlink
    /// failed, holds the record out of every reader until that entry is taken away.
    ///
    /// # Errors
    ///
    /// The reason, as [`Trip::stated`], and for a trip record beside an entry at the mark's name,
    /// beside the mark moved aside, beside a name or a directory that does not read, or in a
    /// directory of more entries than the cell's scans admit ([`moved_aside`]): a publish
    /// that is not shown as confirmed is taken as pending.
    pub(crate) fn confirmed(
        dir: &Path,
        found: Result<Option<(String, Option<Self>)>, String>,
    ) -> Result<Option<Self>, String> {
        let Some(trip) = Self::stated(found)? else {
            return Ok(None);
        };
        let unmarked = || match pending(dir) {
            Ok(false) => Ok(()),
            Ok(true) => Err(format!(
                "{TRIP} stands beside {PENDING}: its publish is not confirmed, and it is no record \
                 of a hold that stands"
            )),
            Err(why) => Err(format!(
                "{TRIP} stands and the name of {PENDING} does not read ({why}): its publish is not \
                 shown as confirmed"
            )),
        };
        unmarked()?;
        match moved_aside(dir) {
            Ok(None) => {}
            Ok(Some(entry)) => {
                return Err(format!(
                    "{TRIP} stands beside {entry}, the entry of {PENDING} that a removal moved \
                     aside and can still return: its publish is not confirmed, and it is no \
                     record of a hold that stands"
                ));
            }
            Err(why) => {
                return Err(format!(
                    "{TRIP} stands and the state directory does not list whole ({why}), so no \
                     entry of {PENDING} moved aside is ruled out: its publish is not shown as \
                     confirmed"
                ));
            }
        }
        unmarked()?;
        Ok(Some(trip))
    }
}

/// The name of the entry that marks a trip record's publish as pending in the state directory. It
/// stands from ahead of the trip record's rename until the publish has returned, and behind a publish
/// that failed or that the owner's end cut: a trip record beside it is none a reader takes
/// ([`Trip::confirmed`]). A wipe removes it with every entry of the directory.
pub(crate) const PENDING: &str = "cell-trip-pending";

/// The end of the name that the cell's removal gives the mark while it holds it aside,
/// `cell-trip-pending.<pid>.aside`, behind the mark's name, a point and the removing process's id. The
/// cell names no such entry for its callers, so the end is stated here, and a case holds it to the
/// name the removal makes.
const ASIDE: &str = ".aside";

/// `moved_aside` is the name of an entry of `dir` that is the pending mark moved aside by a removal
/// of any process ([`ASIDE`]), or `None` where a whole listing of `dir` holds none. The whole name of
/// the mark is matched ahead of the point, so the trip record's own entry moved aside is none.
///
/// The listing is counted as the cell counts a scan of the state directory: the directory's two lock
/// files are left out, and the walk ends with the quota's error at the first counted entry past
/// [`SCAN_ENTRIES`] ([`budgeted`]). So the look reads no more of a directory than a scan of the cell
/// does. The cell's own filter of the lock files is private to its file, and no file of the cell
/// changes here, so the filter is restated from the two names the cell gives.
///
/// # Errors
///
/// The kind of the error, where the directory does not list, an entry does not read, or the
/// directory holds more counted entries than the cell's scans admit (`QuotaExceeded`). A listing that
/// was cut is none that shows no mark.
fn moved_aside(dir: &Path) -> Result<Option<String>, String> {
    let kind = |error: io::Error| format!("{:?}", error.kind());
    let locks = [LIFECYCLE, OWNER_LOCK];
    let counted = std::fs::read_dir(dir).map_err(kind)?.filter(|entry| {
        let lock = |entry: &std::fs::DirEntry| locks.iter().any(|lock| entry.file_name() == *lock);
        !entry.as_ref().is_ok_and(lock)
    });
    for entry in budgeted(counted, SCAN_ENTRIES) {
        let name = entry.map_err(kind)?.file_name();
        let pid = name.to_str().and_then(|name| {
            let behind = name.strip_prefix(PENDING)?.strip_prefix('.')?;
            behind.strip_suffix(ASIDE)
        });
        if pid.is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())) {
            return Ok(name.to_str().map(str::to_owned));
        }
    }
    Ok(None)
}

/// `pending` is whether an entry stands at the name of the pending mark in `dir`, of any kind and
/// whatever its bytes: the wrapper's own mark, and any other entry there, which no reader can tell from
/// one.
///
/// # Errors
///
/// The kind of the error, where the look at the name fails for another cause than that no entry stands.
pub(crate) fn pending(dir: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(dir.join(PENDING)) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("{:?}", error.kind())),
    }
}

/// `marked` makes the mark of a pending publish durable in `dir` for the trip record of the tenure
/// `of`, the file and the directory's entry, and returns whether it stands there as this process's own.
/// The entry states the tenure as the trip record does, and is installed only where no entry stands at
/// its name: an entry another writer left there stays as it stands, and the trip record is then not
/// published. Where the install does not return, the mark may stand or not, and the trip record is not
/// published either: the caller renames a trip record into place only behind a mark that is proven
/// durable.
fn marked(dir: &Path, of: &Header) -> bool {
    let value = json!({
        "record": PENDING,
        "run": of.run,
        "cycle": of.cycle,
        "ordinal": of.ordinal,
        "started": of.started,
        "instant": of.instant.name(),
    });
    match state::lodged_held(dir, PENDING, format!("{value}\n").as_bytes()) {
        Ok(true) => true,
        Ok(false) => {
            told(format_args!(
                "{TRIP} is not published: an entry stands at the name of {PENDING}, which marks a \
                 publish as pending, and stays; the owner does not park"
            ));
            false
        }
        Err(state::Unlodged { error, .. }) => {
            told(format_args!(
                "{TRIP} is not published: {PENDING}, which marks its publish as pending, is not \
                 proven durable: {:?}; the owner does not park",
                error.kind()
            ));
            false
        }
    }
}

/// `unmarked` takes the mark of a pending publish away from `dir`, behind a publish of the trip record
/// that returned, and returns whether the owner parks behind that record. It removes the entry only
/// where it is the file [`marked`] installed in this process. Behind a removal that returned, by the
/// directory's sync, the owner parks.
///
/// Behind a removal that did not return it looks at the mark's name, the first fact a reader takes a
/// trip record by ([`Trip::confirmed`]): the cell's removal moves the entry from its name ahead of the
/// steps that can fail. Where an entry stands there, the owner does not park: the entry holds the
/// record out of every reader, and the caller withdraws the record ([`withdrawn`]). No reader took the
/// record while that removal held the mark aside, ahead of the entry's return to the name: a reader
/// refuses a trip record beside the mark moved aside. Where no entry is seen there,
/// or the look fails, a reader may take the record, so the owner parks behind it: a record that a
/// reader takes has a park behind it, and an owner that does not park leaves an entry at the mark's
/// name. Where the removal's unlink left the mark aside, the owner has parked and a reader refuses the
/// record until that entry is taken away.
/// A removal that the directory's sync did not confirm may be undone by a power loss: the trip record
/// then stands beside its mark again, and every reader refuses it.
/// Either way the owner says at once, past a deferral of its lines, which of the two it found: where it
/// parks, here; where it does not, behind the withdrawal ([`withdrawn`]).
fn unmarked(dir: &Path) -> bool {
    let Err(error) = state::remove_own(dir, PENDING) else {
        return true;
    };
    let kind = error.kind();
    match pending(dir) {
        Ok(true) => {
            told(format_args!(
                "{PENDING} did not come away behind the publish of {TRIP}: {kind:?}; an entry stands \
                 at the mark's name, so the owner does not park"
            ));
            false
        }
        seen => {
            said::written(&format_args!(
                "cell: {TRIP} is published and the removal of {PENDING} did not return: {kind:?}; \
                 no entry is seen at the mark's name ({seen:?}), so a reader may take the trip \
                 record and the owner parks behind it"
            ));
            true
        }
    }
}

/// `published` is the file that a publish of the trip record just installed at the record's name in
/// `dir`, held open from behind the publish's return: the withdrawal of that record acts on this file
/// alone ([`withdrawn`]). It opens the entry through its name, creating nothing, following no link and
/// waiting on no pipe.
///
/// # Errors
///
/// The open's error. An entry that took the name between the publish's return and this open is held
/// in the published file's place.
fn published(dir: &Path) -> io::Result<File> {
    let entry = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(TRIP))?;
    Ok(entry)
}

/// `withdrawn` takes the trip record that this hold published out of `dir`, where it can, behind a
/// publish that returned and a mark whose removal did not return and that still stands at its name
/// ([`unmarked`]), and then says at once, past a deferral of the owner's lines, what each step gave and
/// that both entries must be removed ahead of the next start. The owner does not park there, and the
/// entry at the mark's name holds the record out of every reader whatever these steps give
/// ([`Trip::confirmed`]). The steps run ahead of the line, so an owner whose error stream is not
/// drained has withdrawn before it waits on that stream.
///
/// It acts on `published` alone, the file its publish installed ([`published`]). It cuts that file to
/// no byte only while the record's name still holds it, at one link, and removes the name only where
/// it still holds that file, by the cell's removal of a held file. An entry of another writer at the
/// record's name stays as it is, and the line says so. A file that was cut and not removed is no trip
/// record. Both steps are best effort: where neither took effect, the whole record stands beside the
/// entry at the mark's name, as it may behind a publish that failed.
fn withdrawn(dir: &Path, published: &io::Result<File>) {
    let name = dir.join(TRIP);
    let gave = match published {
        Err(error) => format!(
            "the file its publish installed did not open ({:?}), and the entry at the record's name \
             stays as it is",
            error.kind()
        ),
        Ok(file) => {
            // Whether the record's name still holds the published file, at one link.
            let own = match state::installed(&name, file) {
                Ok(()) => file.metadata().map(|held| held.nlink() == 1),
                Err(error) if state::replaced(&error) => Ok(false),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
                Err(error) => Err(error),
            };
            let cut = own.and_then(|own| match own {
                true => file
                    .set_len(0)
                    .and_then(|()| file.sync_all())
                    .map(|()| true),
                false => Ok(false),
            });
            let removed = state::unlinked(dir, TRIP, file);
            let other = removed.as_ref().is_err_and(state::replaced);
            let (cut, removed) = (cut.map_err(|e| e.kind()), removed.map_err(|e| e.kind()));
            let stays = match other {
                true => "; the entry at the record's name is another writer's and stays as it is",
                false => "",
            };
            format!(
                "the cut of the file its publish installed gave {cut:?} and the removal of its \
                 name {removed:?}{stays}"
            )
        }
    };
    said::written(&format_args!(
        "cell: {TRIP} is published and an entry stands at the name of {PENDING} behind a removal \
         that did not return; the owner does not park and withdraws the trip record: {gave}. \
         Remove {TRIP} and {PENDING} from the state directory ahead of the next start"
    ));
}

/// `unpublished` leaves no trip record behind a publish of one that failed with `error`, where it can,
/// tells what each step gave, and returns whether the entry at the record's name is proven gone: the
/// removal of the name returned, behind its directory's sync. A park is called only behind a published
/// trip record, and the owner that meets this
/// failure calls none, so a trip record that stood on would state a hold whose owner did not stay at it.
/// The cell's publish renames ahead of its directory sync: behind any failure but the ones below, the
/// record may stand at its name, whole. The entry there is first cut to no byte, in place, so that it is
/// no trip record whatever the removal of its name then gives; an entry cut and not removed is a refused
/// input of the next start and of the reading. Where the failure shows that the entry at the name is not
/// the file this publish wrote, an entry of another kind that the publish refused ahead of its write, a
/// foreign entry at the staging name or another file behind the rename, that entry stays as it stands.
///
/// A reader that looks between the rename and this removal sees the record: its name alone is no proof
/// of a synced publish, and the mark of the pending publish beside it says so ([`PENDING`]).
///
/// Both steps are best effort, and the answer `false` covers what they can leave. An entry that was cut
/// and not removed is no trip record. An entry that is not this publish's stays as it stands. Where the
/// cut and the removal both failed, the whole record this publish wrote may stand at its name, beside
/// the synced hold's line and with no park behind it. The mark of the pending publish stands beside
/// each of them, which the caller takes away only behind a publish that returned, so no start, reading
/// or check takes such a record as the tenure's hold ([`Trip::confirmed`]). The caller says as well,
/// for each of them, that `cell-trip` must be removed ahead of the next start ([`STRANDED`]).
pub(crate) fn unpublished(dir: &Path, error: &io::Error) -> bool {
    let kind = error.kind();
    let foreign = state::replaced(error) || state::foreign_staging(error);
    if foreign || kind == io::ErrorKind::AlreadyExists {
        told(format_args!(
            "{TRIP} did not publish: {kind:?}; the owner does not park, and the entry at the record's \
             name, which is not this publish's, stays"
        ));
        return false;
    }
    let cut = cut(dir, TRIP).map_err(|error| error.kind());
    let removed = state::remove(dir, TRIP).map_err(|error| error.kind());
    told(format_args!(
        "{TRIP} did not publish: {kind:?}; the owner does not park; the cut of the entry at the record's \
         name gave {cut:?} and the removal of the name {removed:?}"
    ));
    removed.is_ok()
}

/// What the command says behind a failed publish of a trip record whose entry is not proven gone
/// ([`unpublished`]), by the record's name. The mark of the pending publish stands beside such an
/// entry, and no reader takes a trip record beside it ([`Trip::confirmed`]).
pub(crate) const STRANDED: &str = "an entry stands or may stand at the name of cell-trip with no park \
                                   behind it, beside cell-trip-pending, which marks its publish as not \
                                   confirmed, so the next start, the reading and the check refuse a \
                                   trip record there: remove cell-trip from the state directory ahead \
                                   of the next start";

/// `cut` empties the entry at `name` in `dir` to no byte, in place, and syncs it: it opens the entry
/// through its name, creating nothing and following no link, looks at what it opened, cuts the file to
/// no byte and syncs it. Behind it the entry is no record of its form, whatever a removal of the name
/// then gives, and whichever publish wrote it. The cut is the file's own, and needs no sync of the
/// directory to hold. No entry at the name needs nothing. It is the one cut behind a failed publish of
/// the gated module's records: of the trip record ([`unpublished`]) and of the reading's report.
///
/// The cut is made only of a regular file that the name holds alone, by the opened descriptor's own kind
/// and link count. A file that another name holds too is not the caller's alone to empty: a record that
/// an operator kept by a hard link would lose its bytes under the kept name. Such an entry, and one of
/// another kind, stays as it stands, and the caller rests on the removal of the name, as it does where
/// the open fails.
///
/// # Errors
///
/// The error of the open, other than that no entry stands, of the look at the opened file, of the cut or
/// of the file's sync; and `InvalidInput`, with nothing cut, for an opened entry that is no regular file
/// of exactly one link.
pub(crate) fn cut(dir: &Path, name: &str) -> io::Result<()> {
    let opened = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(name));
    match opened {
        Ok(file) => {
            let held = file.metadata()?;
            if !held.is_file() || held.nlink() != 1 {
                let links = held.nlink();
                let why =
                    format!("{name} is no regular file of one link, and is not cut: {links} links");
                return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
            }
            file.set_len(0).and_then(|()| file.sync_all())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// The hold a recorded tenure arms: the first write of the tenure that the record's instant names, by the
/// regions of the tenure's layout and the writes stated ahead of it.
pub(crate) struct Hold {
    dir: PathBuf,
    of: Header,
    /// The first byte of the delta region and the first byte of the payload.
    delta: u64,
    payload: u64,
    /// Why the arming is void: the tenure's layout is not the one the regions were told by
    /// ([`Writes::laid`]), or the submit of a write ahead of the hold's unwound, so that the driver may
    /// hold a write the hold's count lacks ([`UNWOUND`]). The write the hold would take passes on behind
    /// an `unheld` line that states the reason.
    void: Option<&'static str>,
    /// The start and length of the first root-slot-shaped write a driver of the tenure took, and the
    /// start of the last payload write one took.
    first_root: Option<(u64, u32)>,
    filled: Option<u64>,
    /// The landed write a driver passed on, by that driver's attach and the write's token, with the trip
    /// record its withheld completion leaves.
    landing: Option<(u64, CommandToken, Trip)>,
    behind: Option<Behind>,
    /// The count the hold waits for (FULL-TABLE), or `None` for a hold that takes the first write its
    /// state names.
    pub(crate) full: Option<Full>,
    /// The picks the wrapper answered with no completion while it waited for the count.
    stalled: u64,
    /// The cell clock, which a trip record's table states the reading of.
    pub(crate) clock: Box<dyn Fn() -> Option<u64>>,
    /// Runs between two looks for the completion of the read at the hold, with that read outstanding. The
    /// record is latched while it runs: it calls into no driver of the tenure, which would read the
    /// latch as the record's loss.
    pub(crate) turn: Box<dyn Fn()>,
    /// Runs once the trip record stands. A unit's never returns.
    park: Box<dyn FnMut()>,
}

/// Whether the range `(start, len)` is the shape of the write the state `instant` names, as far as the
/// state's name tells it with no layout. The activation record is one unit at its unit. A root slot's
/// write is one block of the persistence unit, of at most [`MAX_ROOT_UNIT`] bytes: slot A's at byte 0,
/// and slot B's behind it, at the byte of its own length. A write of a fill starts at or past
/// [`FIRST_SLOT_UNIT`], behind the root area and the activation record's unit, where the checkpoint
/// slots, the delta region and the payload stand; a suffix block is one unit there, and a segment's and
/// a header's write are of any length. The hold takes no write of another shape, and no reader takes a
/// trip record of one.
fn shaped(instant: Instant, (start, len): (u64, u32)) -> bool {
    let (unit, len) = (IO_UNIT as u64, u64::from(len));
    let filled = start >= FIRST_SLOT_UNIT * unit;
    match instant {
        Instant::ActivationWrite => (start, len) == (ACTIVATION_UNIT * unit, unit),
        Instant::RootSlotWrite | Instant::RootSlotLanded => {
            len <= MAX_ROOT_UNIT && (start == 0 || start == len)
        }
        Instant::SuffixWrite
        | Instant::SuffixLanded
        | Instant::InvalidationWrite
        | Instant::InvalidationLanded => filled && len == unit,
        Instant::SegmentWrite
        | Instant::SegmentLanded
        | Instant::HeaderWrite
        | Instant::HeaderLanded
        | Instant::CheckpointWrite
        | Instant::CheckpointLanded => filled,
    }
}

/// Whether the write of `range`, its start and its length, lies where the state `instant` names its
/// write under the regions `delta` and `payload`, the first byte of the delta region and the first
/// byte of the payload: the part of [`Hold::takes`] that the regions decide, whatever writes stand
/// ahead. A segment's and a header's write is a payload write, and a suffix block lies inside the
/// delta region. The activation record's write and a root slot's are told by their shape alone
/// ([`shaped`]), which no region bounds. A hold takes no write that lies elsewhere, so a record that
/// states the hold of one is no history of a hold ([`refuted`]).
pub(crate) fn placed(instant: Instant, (delta, payload): (u64, u64), range: (u64, u32)) -> bool {
    let (start, end) = (range.0, range.0.saturating_add(u64::from(range.1)));
    match instant {
        Instant::ActivationWrite | Instant::RootSlotWrite | Instant::RootSlotLanded => true,
        Instant::SegmentWrite
        | Instant::SegmentLanded
        | Instant::HeaderWrite
        | Instant::HeaderLanded => start >= payload,
        Instant::SuffixWrite
        | Instant::SuffixLanded
        | Instant::InvalidationWrite
        | Instant::InvalidationLanded => start >= delta && end <= payload,
        Instant::CheckpointWrite | Instant::CheckpointLanded => end <= delta,
    }
}

impl Hold {
    fn replaying(
        of: &Header,
        (delta, payload): (u64, u64),
        behind: Option<Behind>,
        full: Option<Full>,
    ) -> Self {
        Self {
            dir: PathBuf::new(),
            of: of.clone(),
            delta,
            payload,
            void: None,
            first_root: None,
            filled: None,
            landing: None,
            behind,
            full,
            stalled: 0,
            clock: Box::new(|| None),
            turn: Box::new(|| {}),
            park: Box::new(|| {}),
        }
    }

    /// Whether the hold, armed with a count and behind its publication, still waits for its write: the
    /// state in which the wrapper holds the table to the count (FULL-TABLE).
    fn fills(&self) -> Option<Full> {
        let waits = self.void.is_none() && self.landing.is_none();
        let published = (self.behind.as_ref()).is_none_or(|behind| behind.published > 0);
        self.full.filter(|_| waits && published)
    }

    /// `takes` is whether the write of `range`, its start and its length, the tenure's next, is the one
    /// the hold's instant names, by the writes a driver took ahead of it ([`Hold::passed`]) and the shape
    /// of the state's write ([`shaped`]). The activation record is the
    /// write at its unit. `root-slot-write` takes the first write of a root slot's shape. `root-slot-landed`
    /// takes the first write of that shape that starts elsewhere than the first one a driver took,
    /// and that matches the first root write's width,
    /// which is the other slot's: a first slot's write that the cache submits again at its start, behind
    /// a refusal or a failed completion, is not the second slot's. The segment's take the tenure's first
    /// payload write, which is a later segment of a fill's record, since a fill submits its first buffer
    /// last. The header's take the first payload write that starts below the payload write before it. The
    /// suffix's take the first write of one unit inside the delta region behind a payload write.
    /// A point's hold ([`Behind`]) requires `Behind::published` to be nonzero before it can take a write.
    fn takes(&self, range: (u64, u32)) -> bool {
        if self.landing.is_some() {
            // A landed write is passed on and the hold waits for its completion: no later write is held.
            return false;
        }
        if (self.behind.as_ref()).is_some_and(|behind| behind.published == 0) {
            return false;
        }
        let (start, end) = (range.0, range.0 + u64::from(range.1));
        let payload = start >= self.payload;
        let (first, filled) = (self.first_root, self.filled);
        let behind = self.behind.as_ref();
        let named = match self.of.instant {
            Instant::ActivationWrite => true,
            Instant::RootSlotWrite => first.is_none(),
            Instant::RootSlotLanded => {
                first.is_some_and(|(at, width)| at != start && width == range.1)
            }
            // A hold that waits for a full table takes a payload write at the count, whichever it is.
            Instant::SegmentWrite | Instant::SegmentLanded => {
                payload && (filled.is_none() || self.full.is_some())
            }
            Instant::HeaderWrite | Instant::HeaderLanded => {
                payload && filled.is_some_and(|last| start < last)
            }
            Instant::SuffixWrite | Instant::SuffixLanded => {
                filled.is_some() && start >= self.delta && end <= self.payload
            }
            Instant::CheckpointWrite | Instant::CheckpointLanded => {
                end <= self.delta && behind.is_some_and(|behind| behind.captured)
            }
            Instant::InvalidationWrite | Instant::InvalidationLanded => {
                start >= self.delta && end <= self.payload
            }
        };
        named && shaped(self.of.instant, range)
    }

    /// `passed` counts the write of `range`, its start and its length, among the writes ahead of the
    /// hold's. The wrapper calls it once
    /// a driver took the write's submit: a write the driver refused reached no device, and counts for
    /// nothing. A write whose submit unwound may be with the driver or not and is not counted: the
    /// wrapper voids the arming there. The first root slot's write is the first of a root slot's shape
    /// ([`shaped`]), the shape [`Hold::takes`] holds a root state's write to: a write of another shape
    /// that starts in the root area, one that crosses the area's end among them, is no slot's write,
    /// and leaves the first slot's still to come.
    /// [`Hold::takes`] tells the other slot's write by the first slot's recorded start and length.
    fn passed(&mut self, number: u64, range: (u64, u32)) {
        let start = range.0;
        if shaped(Instant::RootSlotWrite, range) {
            self.first_root.get_or_insert(range);
        }
        if start >= self.payload {
            self.filled = Some(start);
        }
        let block = shaped(Instant::SuffixWrite, range)
            && placed(Instant::SuffixWrite, (self.delta, self.payload), range);
        let end = start.saturating_add(u64::from(range.1));
        let delta = start < self.payload && end > self.delta;
        if let Some(behind) = self.behind.as_mut() {
            behind.fed |= start >= self.payload;
            if block && behind.fed {
                behind.blocks.push(number);
            }
            behind.fed &= !delta;
        }
    }

    fn landed(&mut self, number: u64, range: (u64, u32), whole: bool) {
        let regions = (self.delta, self.payload);
        let Some(behind) = self.behind.as_mut() else {
            return;
        };
        let slot = Instant::CheckpointWrite;
        behind.slotted |= whole && shaped(slot, range) && placed(slot, regions, range);
        let Some(at) = behind.blocks.iter().position(|block| *block == number) else {
            return;
        };
        behind.blocks.swap_remove(at);
        if !whole {
            return;
        }
        behind.published += 1;
        if behind.published == 1 {
            behind.captured = behind.slotted;
            (self.first_root, self.filled) = (None, None);
        }
    }
}

pub(crate) const PUBLICATION: &str = "publication";

#[derive(Debug, Default)]
struct Behind {
    /// A payload write sets `fed`; the next write that shares a byte with the delta region clears `fed`.
    fed: bool,
    /// `landed` matches the `number` that `passed` stored in `blocks`.
    blocks: Vec<u64>,
    published: u64,
    slotted: bool,
    captured: bool,
}

/// `refuted` is whether the regions and the writes stated ahead of a hold's write prove that the hold
/// of the tenure `of`, armed by the regions `delta` and `payload` that the record states
/// ([`Writes::regioned`]), did not take the write of `held`, its start and its length, as the first its
/// state names. `ahead` holds,
/// in the record's order, which is the order of the submits, the range of each write stated ahead of
/// the held one with a completion's line. Only such a write is one a driver took for sure: a refused
/// write reached no device and counts for nothing ([`Hold::passed`]), and a write's line alone does not
/// show that a driver took it.
///
/// The rule is the wrapper's own. A hold armed by the record's regions is given each of those writes in
/// its order, as the wrapper's hold is given each write a driver took: where it would have taken one
/// ([`Hold::takes`]), that write was the one the state names, or the state's first was ahead of it,
/// and the hold of a later write is refuted; the write then counts as the wrapper counts it
/// ([`Hold::passed`]). So an activation record's write and a first root slot's are the first of their
/// shape; a segment's is the tenure's first payload write; a header's is the first payload write that
/// starts below the payload write before it; and a suffix block's is the first write of one unit in
/// the delta region behind a payload write. A write's line with no terminal counts for nothing here,
/// so the writes given are a part, in their order, of the writes a driver took, and each of those
/// rules, which a write ahead of the held one in that part meets, was met by it among them all.
///
/// The held write is itself held to the regions first: a write that lies elsewhere than its state names
/// its write under them ([`placed`]) is none a hold armed by those regions takes, whatever stands
/// ahead of it, and its hold is refuted. What the writes ahead must have been for the held write to be
/// the state's, a payload write ahead of a suffix block or of a header, is not asked of them: a write
/// a driver took may stand in the record with no terminal.
///
/// The other root slot's write is the one rule that names its write by the first write a driver took
/// of a root slot's shape, which a line with no terminal may state. It is held by what the completed
/// writes alone show: the root slots' writes of the held write's width ahead of it all start where the
/// first of them did, and elsewhere than the held write. One of them at the held start, or two of them
/// at two starts, refute the hold, and a root slot's write of another width is none the state names.
pub(crate) fn refuted(
    of: &Header,
    (delta, payload): (u64, u64),
    ahead: &[(u64, u32)],
    held: (u64, u32),
) -> bool {
    let instant = of.instant;
    if !placed(instant, (delta, payload), held) {
        return true;
    }
    if instant == Instant::RootSlotLanded {
        let slots = (ahead.iter()).filter(|range| shaped(instant, **range) && range.1 == held.1);
        let mut starts = slots.map(|(start, _)| *start);
        let first = starts.next();
        return first.is_some_and(|first| first == held.0 || starts.any(|start| start != first));
    }
    let mut hold = Hold::replaying(of, (delta, payload), None, None);
    ahead.iter().enumerate().any(|(number, range)| {
        let named = hold.takes(*range);
        hold.passed(number as u64, *range);
        named
    })
}

/// A write that a driver accepted.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taken {
    pub(crate) range: (u64, u32),
    pub(crate) number: usize,
    /// `done` counts `write` lines and `completed` lines, respectively, before this write's `completed`
    /// line. `None` means the write has no `completed` line.
    pub(crate) done: Option<(usize, usize)>,
    pub(crate) whole: bool,
}

/// `publications` counts the publications the record states ahead of the hold of `held` and holds the
/// hold to its rule: the held write is the first its state names behind the first publication. Under
/// `full`, the count a hold of a loaded tenure waited for (FULL-TABLE), the held write is one its state
/// names behind a publication, and a named write ahead of it is none the rule refuses: the record states
/// no read, so it does not show which write stood at the count.
pub(crate) fn publications(
    of: &Header,
    regions: (u64, u64),
    taken: &[Taken],
    (held, bound): ((u64, u32), usize),
    full: Option<Full>,
) -> Option<u64> {
    let mut hold = Hold::replaying(of, regions, Some(Behind::default()), full);
    let mut events = Vec::with_capacity(taken.len().saturating_mul(2));
    for write in taken.iter().filter(|write| write.number < bound) {
        events.push(((write.number, true, 0), write));
        if let Some((place, order)) = write.done.filter(|(place, _)| *place <= bound) {
            events.push(((place, false, order), write));
        }
    }
    events.sort_by_key(|(at, _)| *at);
    for ((_, submitted, _), write) in events {
        let number = write.number as u64;
        if !submitted {
            hold.landed(number, write.range, write.whole);
        } else if hold.takes(write.range) && !removes(of.instant) && full.is_none() {
            return None;
        } else {
            hold.passed(number, write.range);
        }
    }
    let published = hold.behind.as_ref().map_or(0, |behind| behind.published);
    hold.takes(held).then_some(published)
}

/// The wrapper of one driver. Drivers of one tenure share the tenure's record, which numbers their writes in one
/// sequence and their attaches in another.
pub(crate) struct HoldAt<D> {
    disk: D,
    /// The number the record states for the driver's attach, which each line of a write of the driver names.
    attach: u64,
    /// The persistence profile the cache derives for the driver's attach: `None` where the driver states no
    /// attach facts or its facts support no profile, and then no write is qualified.
    profile: Option<PersistenceProfile>,
    writes: Rc<RefCell<Writes>>,
    passed: Vec<Passed>,
    /// The reads and the reservation commands the wrapper passed on whose completions it has not handed to
    /// its caller, by their tokens.
    reads: Vec<CommandToken>,
    reserved: Vec<CommandToken>,
    /// Whether the caller asked the driver to stop. The wrapper then withholds no completion for a full table.
    quiesced: bool,
    /// Completions the inner driver gave that the caller's sink has not taken, in the inner driver's order: a
    /// write's completion whose line did not sync or unwound, one the sink had no room for, and each one
    /// picked while the wrapper waits for a full table (FULL-TABLE).
    picked: VecDeque<Completion>,
    /// The buffer of one pick from the inner driver, of the queue depth's capacity. It is empty between picks.
    fresh: Vec<Completion>,
    /// The read at the hold while that read may be with the inner driver: from ahead of its submit until
    /// the driver refuses it, its completion is picked or the driver's stop is proven. An unwind out of
    /// the read leaves it set, so a later pick takes the read's completion as the wrapper's own, and the
    /// write's bytes go back into its buffer only once the read has ended.
    probe: Option<Probe>,
}

/// `summary` states the facts of a persistence profile as [`PersistenceProfile::derive`] gave them, or null
/// for no profile. The unit, the granularity, the two boundaries and the stripe are in
/// logical blocks of `sector` bytes; a boundary is null where its source reports none, and the stripe, the
/// boundary the driver splits its commands at, is 0 for none. A reading repeats the summary in its report,
/// where a reader of a cycle's report holds the writes the reading compared whole against it and the
/// device's own report.
pub(crate) fn summary(profile: Option<&PersistenceProfile>) -> Value {
    let bounded = |boundary: Option<Boundary>| {
        boundary.map(|boundary| json!({ "offset": boundary.offset, "period": boundary.period }))
    };
    let profile = profile.map(|profile| {
        json!({
            "sector": profile.sector_size(),
            "unit": profile.unit(),
            "granularity": profile.granularity(),
            "boundary": bounded(profile.standard_boundary()),
            "vendor_boundary": bounded(profile.vendor_boundary()),
            "stripe": profile.limits().boundary,
        })
    });
    json!(profile)
}

/// The names of the two rules of [`BlockWrite`] as a record states them.
const BLOCK_WRITES: [(&str, BlockWrite); 2] = [
    ("atomic", BlockWrite::Atomic),
    ("sealed", BlockWrite::Sealed),
];

/// The `read_share` encoder and parser share these record spellings.
const READ_SHARES: [(&str, ReadShare); 2] = [("lent", ReadShare::Lent), ("kept", ReadShare::Kept)];

/// `evidence` states `facts` whole, as a driver states them at its attach: the identity the attach verified
/// (the serial, the namespace, the sector's bytes and the capacity in bytes), the namespace the Identify data
/// describe with both structures in lowercase hexadecimal, the three transfer limits, the block-write
/// rule, the read share and the kind. Readers can recompute the profile with [`PersistenceProfile::derive`] from the
/// recorded identity, Identify data, three transfer limits and block-write rule. The line is about 16,700
/// bytes, below [`LINE_LIMIT`].
pub(crate) fn evidence(facts: &AttachFacts) -> Value {
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|byte| format!("{byte:02x}")).collect() };
    let (identity, raw) = (&facts.identity, facts.identify.raw());
    let transfer = facts.identify.transfer();
    let rule = match facts.block_write {
        BlockWrite::Atomic => BLOCK_WRITES[0].0,
        BlockWrite::Sealed => BLOCK_WRITES[1].0,
    };
    let share = match facts.read_share {
        ReadShare::Lent => READ_SHARES[0].0,
        ReadShare::Kept => READ_SHARES[1].0,
    };
    json!({
        "serial": identity.serial,
        "nsid": identity.nsid,
        "sector_size": identity.sector_size,
        "capacity": identity.capacity,
        "identified": raw.record().nsid,
        "controller": hex(raw.controller()),
        "namespace": hex(raw.namespace()),
        "namespace_max": transfer.namespace_max,
        "boundary": transfer.boundary,
        "command": transfer.command,
        "block_write": rule,
        "read_share": share,
        "kind": facts.kind.name(),
    })
}

/// `attested` requires the value forms that [`evidence`] writes, over its 13 members or over the 12 without `kind`.
/// `attested` uses [`IdentifyRaw::from_record`] and [`IdentifySnapshot::new`] to decode Identify data the same way
/// the driver does at attach.
pub(crate) fn attested(stated: &Value) -> Option<AttachFacts> {
    let stated = stated.as_object()?;
    let whole = |name: &str| stated.get(name)?.as_u64();
    let narrow = |name: &str| u32::try_from(whole(name)?).ok();
    let unhex = |name: &str| -> Option<Vec<u8>> {
        let text = stated.get(name)?.as_str()?.as_bytes();
        let lower = |digit: &u8| matches!(digit, b'0'..=b'9' | b'a'..=b'f');
        if !text.len().is_multiple_of(2) || !text.iter().all(lower) {
            return None;
        }
        let digit = |digit: u8| (digit as char).to_digit(16).map(|value| value as u8);
        let byte = |pair: &[u8]| Some(digit(pair[0])? << 4 | digit(pair[1])?);
        text.chunks(2).map(byte).collect()
    };
    let (controller, namespace) = (unhex("controller")?, unhex("namespace")?);
    let record = IdentifyRecord {
        nsid: narrow("identified")?,
        controller: Some(&controller),
        namespace: Some(&namespace),
    };
    let transfer = TransferLimits {
        namespace_max: narrow("namespace_max")?,
        boundary: narrow("boundary")?,
        command: narrow("command")?,
    };
    let rule = stated.get("block_write")?.as_str()?;
    let (_, block_write) = BLOCK_WRITES.iter().find(|(name, _)| *name == rule)?;
    let share = stated.get("read_share")?.as_str()?;
    let (_, read_share) = READ_SHARES.iter().find(|(name, _)| *name == share)?;
    let (kind, members) = match stated.get("kind") {
        Some(kind) => (DeviceKind::parse(kind.as_str()?)?, 13),
        None => (DeviceKind::Ebs, 12),
    };
    let facts = AttachFacts {
        identity: AttachedIdentity {
            serial: stated.get("serial")?.as_str()?.to_owned(),
            nsid: narrow("nsid")?,
            sector_size: narrow("sector_size")?,
            capacity: whole("capacity")?,
        },
        identify: IdentifySnapshot::new(IdentifyRaw::from_record(record)?, transfer),
        kind,
        block_write: *block_write,
        read_share: *read_share,
    };
    (stated.len() == members).then_some(facts)
}

/// The line a wrapper states behind its driver's attach, the attach numbered `number` of the record: the
/// facts the driver stated at the attach, whole ([`evidence`]), or null where the driver states none, and the
/// [`summary`] of the persistence profile the cache derives from them, null where the driver states no facts
/// or its facts support no profile.
pub(crate) fn attached(number: u64, facts: Option<&AttachFacts>) -> Value {
    let profile = facts.and_then(|facts| PersistenceProfile::derive(facts).ok());
    json!({
        "attach": number,
        "facts": facts.map(evidence),
        "profile": summary(profile.as_ref()),
    })
}

impl<D: Disk> HoldAt<D> {
    /// `new` wraps `disk` behind its attach and states that attach in the record's next line: its number, its
    /// facts and the summary of its profile. A
    /// line that does not sync latches the record, as any line does, so no write of the driver passes on
    /// behind an attach the record does not state.
    pub(crate) fn new(disk: D, writes: Rc<RefCell<Writes>>) -> Self {
        let depth = disk.geometry().queue_depth as usize;
        let facts = disk.attach_facts();
        let profile = facts.and_then(|facts| PersistenceProfile::derive(facts).ok());
        let attach = {
            let mut record = writes.borrow_mut();
            let attach = record.attaches;
            let _latched_where_unsynced = record.line(&attached(attach, facts));
            record.attaches += 1;
            attach
        };
        Self {
            disk,
            attach,
            profile,
            writes,
            passed: Vec::new(),
            reads: Vec::new(),
            reserved: Vec::new(),
            quiesced: false,
            picked: VecDeque::new(),
            fresh: Vec::with_capacity(depth.max(1)),
            probe: None,
        }
    }

    /// The commands this wrapper passed on and has not handed back, by kind: the reads, the writes that
    /// start at or past `payload`, the other writes, and the reservation commands.
    fn pending(&self, payload: u64) -> (u32, u32, u32, u32) {
        let writes = self.writes.borrow();
        let starts = |passed: &Passed| {
            let flying = (writes.flying.iter()).find(|(number, ..)| *number == passed.number);
            flying.map(|&(_, start, _)| start)
        };
        let data = |passed: &&Passed| starts(passed).is_some_and(|start| start >= payload);
        let data = self.passed.iter().filter(data).count();
        let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
        (
            count(self.reads.len()),
            count(data),
            count(self.passed.len() - data),
            count(self.reserved.len()),
        )
    }

    /// What the hold's count asks of the write of `range` (FULL-TABLE): `None` for a hold with no count, a
    /// hold that does not wait, and a write its state does not name. Otherwise whether the table stands at
    /// the count with that write, and whether the write would complete the writes' count.
    fn counted(&self, range: (u64, u32)) -> Option<(bool, bool)> {
        let (full, payload) = {
            let writes = self.writes.borrow();
            let hold = writes.hold.as_ref().filter(|_| !writes.latched)?;
            (hold.fills().filter(|_| hold.takes(range))?, hold.payload)
        };
        let (reads, data, ..) = self.pending(payload);
        let last = data.saturating_add(1) >= full.writes;
        Some((last && reads >= full.reads, last))
    }

    /// Whether the wrapper hands on no completion (FULL-TABLE): a hold with a count waits, the pending reads
    /// and payload writes reached half the count, and the caller asked for no stop of the driver. It counts
    /// the pick, and ends the arming behind an `unheld` line once the picks pass [`STALL`].
    fn stalls(&mut self) -> bool {
        if self.quiesced {
            return false;
        }
        let waiting = {
            let writes = self.writes.borrow();
            let hold = writes.hold.as_ref().filter(|_| !writes.latched);
            hold.and_then(|hold| Some((hold.fills()?, hold.payload)))
        };
        let Some((full, payload)) = waiting else {
            return false;
        };
        let (reads, data, ..) = self.pending(payload);
        if reads.saturating_add(data) < full.reads.saturating_add(full.writes) / 2 {
            return false;
        }
        let spent = {
            let mut writes = self.writes.borrow_mut();
            let hold = writes.hold.as_mut();
            hold.is_some_and(|hold| {
                hold.stalled += 1;
                hold.stalled > STALL
            })
        };
        if spent {
            let hold = self.writes.borrow_mut().hold.take();
            if let Some(hold) = hold {
                let why =
                    "the command table did not fill to the hold's count inside the stall's bound";
                self.unheld(hold.of.instant, (0, 0), why);
            }
        }
        !spent
    }

    /// The table a hold with a count states in its trip record, with the kept write of the hold among the
    /// writes.
    fn table(&self, hold: &Hold) -> Option<Table> {
        let full = hold.full?;
        let (reads, data, metadata, reservations) = self.pending(hold.payload);
        let writes = data.saturating_add(u32::from(hold.of.instant.keeps()));
        let held = (reads.saturating_add(writes))
            .saturating_add(metadata)
            .saturating_add(reservations);
        Some(Table {
            depth: full.depth,
            reads,
            writes,
            metadata,
            reservations,
            free: full.depth.saturating_sub(held),
            at_us: (hold.clock)(),
        })
    }

    /// `into_inner` gives the inner driver up for its stop. The caller extracts it only once every command it
    /// submitted through the wrapper has had its completion handed on, or a quiesce returned `Stopped`, and then
    /// neither wraps the driver again nor submits to it or picks from it: the writes the wrapper passed on and
    /// the completions it picked are known to it alone, so another wrapper over the driver would hand a write's
    /// completion on with no line. The wrapper checks the part of that rule it can see; a read or a reservation
    /// command still with the inner driver is the caller's to exclude.
    ///
    /// # Panics
    ///
    /// Where the wrapper holds a write it passed on whose completion it has not handed on, a completion it
    /// picked, or a read at the hold that may still be with the driver: a caller that released its driver
    /// idle, or stopped it, leaves none.
    pub(crate) fn into_inner(self) -> D {
        let idle = self.passed.is_empty() && self.picked.is_empty() && self.fresh.is_empty();
        assert!(
            idle && self.probe.is_none(),
            "a wrapper that owes a write's line or a picked completion gives up no driver"
        );
        self.disk
    }

    /// `stated` appends the line of the write `memory` carries to `device` and returns the write's number, or
    /// `None` where the record latched.
    ///
    /// # Safety
    ///
    /// The caller holds `submit_write`'s preconditions for `memory`: its bytes are mapped, no reference to them is
    /// live and no other path writes them during the call.
    unsafe fn stated(&mut self, device: DeviceRange, memory: DmaRange) -> Option<u64> {
        let len = memory.byte_len() as usize;
        // SAFETY: A `DmaRange` is the prefix of one arena buffer, so `len` bytes at `memory.addr()` lie in one
        // mapped allocation, and arena bytes are initialized. The caller's preconditions keep them free of a
        // writer and of a live reference for this call, and the slice ends before the inner driver receives the
        // range.
        let bytes = unsafe { std::slice::from_raw_parts(memory.addr().as_ptr(), len) };
        let digests: Vec<String> = bytes.chunks(PIECE).map(sha256_of).collect();
        // Whether the write carries the profile's claim of one unit that lands whole or not at all.
        let qualified = (self.profile.as_ref()).is_some_and(|profile| profile.qualifies(device));
        let mut writes = self.writes.borrow_mut();
        let number = writes.next;
        let line = json!({
            "write": number,
            "attach": self.attach,
            "start": device.start(),
            "len": device.byte_len(),
            "sha256": digests,
            "qualified": qualified,
        });
        writes.line(&line).then(|| {
            writes.next += 1;
            writes
                .flying
                .push((number, device.start(), device.byte_len()));
            number
        })
    }

    /// `forget` drops each write the wrapper passed on that `gone` names: a write that is no longer with
    /// the driver, by its refusal, its handed completion or a proven stop, and a write whose token is
    /// submitted again, which the driver may still hold: the record is latched there and passes no
    /// later command on. Such a write
    /// leaves the tenure's list of the writes a driver may still hold.
    fn forget(&mut self, gone: impl Fn(&Passed) -> bool) {
        let mut writes = self.writes.borrow_mut();
        self.passed.retain(|passed| {
            let gone = gone(passed);
            if gone {
                (writes.flying).retain(|(number, ..)| *number != passed.number);
            }
            !gone
        });
    }

    /// `held` runs the tenure's hold where the write `memory` carries to `device` is the one its instant
    /// names, and returns whether the write is kept from the inner driver. It reads the write's range through
    /// the inner driver into the write's own buffer, digests what stood there and puts the write's bytes
    /// back. A kept write's hold then stands: its line, the trip record and the park ([`HoldAt::tripped`]).
    /// A landed write is noted with the trip record its completion leaves, and passes on behind its line.
    /// The arming ends behind its `unheld` line, and the write passes on, where the tenure's layout is
    /// not the one the hold was armed by, where the submit of an earlier write unwound in the driver,
    /// where an earlier write over the range is still with a driver,
    /// where the read's completion finds the driver lost,
    /// where the driver refuses the read or the device fails it, and where the trip record's line would
    /// pass the bytes its readers take. The
    /// record is latched while the read is outstanding: a pick that unwinds there leaves a record that
    /// passes no later command on, with no line of a hold, and the read's token with the wrapper, which
    /// takes that read's completion as its own at a later pick ([`HoldAt::handed`]).
    /// If a look finds the driver lost before the read completes, the wait unwinds with [`LOST`].
    ///
    /// # Safety
    ///
    /// The caller holds `submit_write`'s preconditions for `token` and for `memory`, whose length is the
    /// length of `device`: the bytes are mapped, no reference to them is live, no other path reads or
    /// writes them during the call, and no command of the driver holds `token`. Where the call unwinds, the
    /// read may still be with the device under `token` and the buffer holds what the device left: the
    /// caller keeps the buffer as one of a submit that unwound (I10 of [`Disk`]), and the wrapper puts
    /// the write's bytes back at the pick that takes the read's completion or at the driver's proven
    /// stop ([`HoldAt::restored`]).
    unsafe fn held(&mut self, token: CommandToken, device: DeviceRange, memory: DmaRange) -> bool {
        let hold = {
            let mut writes = self.writes.borrow_mut();
            match writes.latched {
                true => None,
                false => {
                    let range = (device.start(), device.byte_len());
                    writes.hold.take_if(|hold| hold.takes(range))
                }
            }
        };
        let Some(mut hold) = hold else {
            return false;
        };
        let table = self.table(&hold);
        let range = (device.start(), device.byte_len());
        let removed = match removes(hold.of.instant) {
            true => {
                let len = memory.byte_len() as usize;
                // SAFETY: As in `stated`: the range is the prefix of one mapped arena buffer, whose bytes are
                // initialized, and the caller keeps them free of a writer and of a live reference for this call. The
                // slice ends with this arm, before the inner driver receives the range.
                let block = unsafe { std::slice::from_raw_parts(memory.addr().as_ptr(), len) };
                removals(block)
            }
            false => Vec::new(),
        };
        if removes(hold.of.instant) && removed.is_empty() {
            self.writes.borrow_mut().hold = Some(hold);
            return false;
        }
        if let Some(why) = hold.void {
            // The regions are not the tenure's: the write may be none the instant names.
            self.unheld(hold.of.instant, range, why);
            return false;
        }
        if self.writes.borrow().contended(range) {
            // An earlier write over the range may land behind the read: what the range held at the hold
            // would not be known, so the arming ends and the write passes on.
            let why = "an earlier write over the range is still with a driver";
            self.unheld(hold.of.instant, range, why);
            return false;
        }
        let len = memory.byte_len() as usize;
        // SAFETY: As in `stated`: the range is the prefix of one mapped arena buffer, whose bytes are
        // initialized, and the caller keeps them free of a writer and of a live reference for this call. The
        // slice ends at the copy, before the inner driver receives the range.
        let saved = unsafe { std::slice::from_raw_parts(memory.addr().as_ptr(), len) }.to_vec();
        let new: Vec<String> = saved.chunks(PIECE).map(sha256_of).collect();
        self.writes.borrow_mut().latched = true;
        // The wrapper keeps the write's bytes beside the read's token: an unwind out of the read leaves
        // both, and the bytes go back once that read has ended ([`HoldAt::restored`]).
        self.probe = Some(Probe {
            token,
            memory,
            saved,
        });
        let kept = hold.of.instant.keeps();
        // SAFETY: The caller's preconditions for `token`, `device` and `memory` are those of the read.
        let stood = unsafe { self.stood(token, device, memory, kept, &*hold.turn) };
        self.writes.borrow_mut().latched = false;
        // SAFETY: The read above has ended, by its refusal or its picked completion, so no driver holds
        // the buffer, whose bytes are mapped and the caller's alone for this call. The write's bytes
        // stand in its buffer again whatever the read left there.
        unsafe { self.restored() };
        let instant = hold.of.instant;
        let (old, prefixes) = match stood {
            Ok(read) => read,
            Err(why) => {
                self.unheld(instant, (device.start(), device.byte_len()), &why);
                return false;
            }
        };
        let trip = Trip {
            of: hold.of.clone(),
            kept: instant.keeps(),
            start: device.start(),
            len: device.byte_len(),
            old,
            new,
            prefixes,
            removed,
            table,
        };
        // The trip record's readers take a record's text of the state directory, and no line of the
        // tenure's records passes the record's own bound: a hold whose trip record no reader could read
        // would stand unread, so the arming ends ahead of the hold's line and the write passes on.
        let bound = self.writes.borrow().limit.min(state::TEXT_LIMIT);
        if trip.line().len() > bound {
            let why = "the hold's trip record would pass the bytes its readers take";
            self.unheld(instant, (trip.start, trip.len), why);
            return false;
        }
        if trip.kept {
            self.tripped(&trip, None, hold);
            return true;
        }
        hold.landing = Some((self.attach, token, trip));
        self.writes.borrow_mut().hold = Some(hold);
        false
    }

    /// `restored` puts the held write's bytes back into its buffer, where the wrapper keeps them for a
    /// read at the hold, and forgets that read. It runs once the read has ended and at no other time: a
    /// copy while the read may still be with the driver would race the device's own transfer.
    ///
    /// # Safety
    ///
    /// The read at the hold has ended: the driver refused it, its completion is picked or the driver's
    /// stop is proven, so no driver holds the buffer. The caller of the held write's submit keeps the
    /// buffer mapped, unreferenced and free of another reader or writer: through that submit, and behind a
    /// submit that unwound until the command's completion reaches it or a stop is proven.
    unsafe fn restored(&mut self) {
        if let Some(probe) = self.probe.take() {
            let (saved, buffer) = (probe.saved.as_ptr(), probe.memory.addr().as_ptr());
            // SAFETY: `saved` holds as many bytes as the buffer's range, which the caller keeps mapped
            // and reached by nothing else, and no driver holds it.
            unsafe { std::ptr::copy_nonoverlapping(saved, buffer, probe.saved.len()) };
        }
    }

    /// `stood` reads the bytes `device` holds into `memory` through the inner driver and returns one digest
    /// for each piece of them. It returns once the driver refused the read or its completion is picked, so no
    /// command of the hold is outstanding behind it; `turn` runs between two looks for that completion. A
    /// completion of another command that a look picks is queued for the caller's next pick, in its order.
    /// If a look finds the driver lost before the read completes, `stood` unwinds with [`LOST`], and the read
    /// stays outstanding until a later pick takes its completion or the driver's stop is proven.
    ///
    /// With `kept` unset the hold is a landed one, and `stood` also returns [`Trip::prefixes`] of the
    /// bytes read. `stood` derives both lists from the buffer before `held` restores the write's bytes.
    ///
    /// # Errors
    ///
    /// The reason, for a read the driver refuses and for one whose completion states no whole transfer.
    /// If the read's completion finds the driver lost, the reason says so.
    ///
    /// # Safety
    ///
    /// As [`HoldAt::held`].
    unsafe fn stood(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
        kept: bool,
        turn: &dyn Fn(),
    ) -> Result<(Vec<String>, Vec<Prefix>), String> {
        // SAFETY: The caller holds the inner driver's `submit_read` preconditions for `token`, `device` and
        // `memory`, and the buffer stays the caller's, unreferenced, until the loop below has picked the
        // read's completion.
        if let Err(refusal) = unsafe { self.disk.submit_read(token, device, memory) } {
            let reason = refusal.reason;
            return Err(format!("the driver refused the read: {reason:?}"));
        }
        let status = loop {
            let mut inner = CompletionSink::new(&mut self.fresh, 1);
            self.disk.pick_completions(&mut inner);
            match self.fresh.pop() {
                Some(read) if read.token == token => break read.status,
                Some(other) => self.picked.push_back(other),
                None if self.disk.lost() => {
                    told(format_args!("{WRITES}: {LOST}; the record stays latched"));
                    std::panic::resume_unwind(Box::new(LOST));
                }
                None => turn(),
            }
        };
        if status.classify(device.byte_len()) != Classification::Success {
            return Err(format!("the device failed the read: {status:?}"));
        }
        if self.disk.lost() {
            return Err("the driver lost its device by the read's completion".to_owned());
        }
        // SAFETY: The read's completion is picked, so the driver no longer holds the buffer, whose mapped
        // and initialized bytes are the caller's alone for this call. The slice ends with this function.
        let bytes = unsafe {
            std::slice::from_raw_parts(memory.addr().as_ptr(), memory.byte_len() as usize)
        };
        let prefixes = if kept {
            Vec::new()
        } else {
            Trip::prefixes(bytes)
        };
        Ok((bytes.chunks(PIECE).map(sha256_of).collect(), prefixes))
    }

    /// `tripped` makes the hold of `trip` stand: it appends the hold's line, with the status of a landed
    /// write's withheld completion, latches the record, publishes the trip record as one whose publish
    /// is confirmed, and calls the park. The publish is three steps in their order: the mark of a
    /// pending publish is made durable ([`marked`]), the trip record is replaced in one synced act, the
    /// cell's publish, and the mark is taken away behind that publish's return ([`unmarked`]). A trip
    /// record is renamed into place only behind a durable mark, and a reader takes one only beside no
    /// mark ([`Trip::confirmed`]), so a record that a failed publish left, or one that stands where the
    /// owner ended between the rename and the publish's return, is taken by no start, reading or check.
    /// Where the mark's removal does not return, the owner parks exactly where no entry is seen at the
    /// mark's name, since a reader may then take the record; where an entry stands there, the trip record
    /// is withdrawn ([`withdrawn`]) and the owner does not park ([`unmarked`]).
    /// The record is latched from the hold's line on, so no later
    /// command reaches the inner driver and no write's completion is handed on, whatever the trip record's
    /// publish gives and also behind a park that returns. A trip record that does not publish leaves a
    /// latched record and no park: the tenure ends as one whose record lacks a line. The cell's publish
    /// renames ahead of its directory sync, so behind a failure the trip record may stand at its name,
    /// whole, with no park behind it: the wrapper then leaves none where it can ([`unpublished`]), and
    /// where the entry is not proven gone it says that the record must be removed ahead of the next
    /// start ([`STRANDED`]). It says so at once, past a deferral of the owner's lines: the cell's owner
    /// queues its lines until its tenure returns, and an owner that is ended inside its tenure prints no
    /// queued line.
    fn tripped(&mut self, trip: &Trip, withheld: Option<DeviceStatus>, mut hold: Box<Hold>) {
        let line = json!({ "held": {
            "instant": trip.of.instant.name(),
            "kept": trip.kept,
            "start": trip.start,
            "len": trip.len,
            "status": withheld.map(status),
        } });
        {
            let mut writes = self.writes.borrow_mut();
            if !writes.line(&line) {
                return;
            }
            writes.latched = true;
            if !marked(&hold.dir, &trip.of) {
                return;
            }
            if let Err(error) = state::publish(&hold.dir, TRIP, trip.line().as_bytes()) {
                if !unpublished(&hold.dir, &error) {
                    said::written(&format_args!("cell: {TRIP} did not publish: {STRANDED}"));
                }
                return;
            }
            // The withdrawal of this record acts on the file this publish installed, and on no other.
            let installed = published(&hold.dir);
            if !unmarked(&hold.dir) {
                withdrawn(&hold.dir, &installed);
                return;
            }
            writes.parked = true;
        }
        (hold.park)();
    }

    /// `unheld` states in the record that the arming of `instant` ended with no hold at the write of
    /// `range`, its start and its length, and why. A line that does not sync latches the record, as any does.
    fn unheld(&mut self, instant: Instant, (start, len): (u64, u32), why: &str) {
        let line = json!({ "unheld": {
            "instant": instant.name(),
            "start": start,
            "len": len,
            "why": why,
        } });
        let _latched_where_unsynced = self.writes.borrow_mut().line(&line);
    }

    /// `landing` takes the tenure's hold where it waits for the completion of the landed write this driver
    /// passed on, under `token` or under any, with the trip record that completion leaves.
    fn landing(&mut self, token: Option<CommandToken>) -> Option<(Trip, Box<Hold>)> {
        let attach = self.attach;
        let waits = |hold: &mut Box<Hold>| {
            let own = |(at, held, _): &(u64, CommandToken, Trip)| {
                *at == attach && token.is_none_or(|token| token == *held)
            };
            hold.landing.as_ref().is_some_and(own)
        };
        let mut hold = self.writes.borrow_mut().hold.take_if(waits)?;
        let (_, _, trip) = hold.landing.take()?;
        Some((trip, hold))
    }

    /// `ended` ends the arming where the hold waits for a completion of this driver's landed write, under
    /// `token` or under any, that will not come, and states `why` in the record.
    fn ended(&mut self, token: Option<CommandToken>, why: &str) {
        if let Some((trip, _)) = self.landing(token) {
            self.unheld(trip.of.instant, (trip.start, trip.len), why);
        }
    }

    /// `handed` moves picked completions into `sink` in their order while it has room. A write's completion
    /// moves only behind its synced line; one whose line did not sync stays in the queue. Each completion stays
    /// there until the sink has taken it, so a line that unwinds loses none. The completion of a landed
    /// write that states a whole transfer is withheld: the hold stands there ([`HoldAt::tripped`]), and the
    /// latched record hands on nothing behind it. The completion of a read at the hold that an unwind left
    /// with the driver is the wrapper's own: it leaves the queue, the held write's bytes go back into its
    /// buffer ([`HoldAt::restored`]), and nothing is handed on for it.
    fn handed(&mut self, sink: &mut CompletionSink<'_>) {
        let mut at = 0;
        while sink.remaining() > 0 && at < self.picked.len() {
            let completion = self.picked[at];
            if (self.probe.as_ref()).is_some_and(|probe| probe.token == completion.token) {
                // The read at the hold, which an unwind left with the driver under the held write's token.
                // The latched record passed no command on behind it, so the completion is that read's: it
                // is the wrapper's own and no completion of the caller's write.
                self.picked.remove(at);
                // SAFETY: The read's completion is picked, so no driver holds the buffer. The caller of
                // the submit that unwound keeps the buffer mapped, unreferenced and free of another
                // reader or writer until that command's completion reaches it or a stop is proven (I10),
                // and this completion reaches no caller.
                unsafe { self.restored() };
                continue;
            }
            if let Some((trip, hold)) = self.landing(Some(completion.token)) {
                let why = match completion.status.classify(trip.len) {
                    Classification::Success if !self.disk.lost() => {
                        return self.tripped(&trip, Some(completion.status), hold);
                    }
                    Classification::Success => {
                        "the driver lost its device by the held write's completion".to_owned()
                    }
                    _ => format!(
                        "the held write's completion states no whole transfer: {:?}",
                        completion.status
                    ),
                };
                self.unheld(trip.of.instant, (trip.start, trip.len), &why);
            }
            let entry = (self.passed.iter()).find(|passed| passed.token == completion.token);
            let entry = entry.copied();
            let lined = match entry {
                None => true,
                Some(Passed { number, len, .. }) => {
                    let ok = completion.status.classify(len) == Classification::Success;
                    let line = json!({
                        "completed": number,
                        "status": status(completion.status),
                        "ok": ok,
                    });
                    self.writes.borrow_mut().line(&line)
                }
            };
            if !lined {
                at += 1;
                continue;
            }
            // A sink's remaining room never passes its vector's spare capacity, so a sink with room takes the push.
            let pushed = sink.push(completion);
            debug_assert!(pushed.is_ok(), "a sink with room refused a completion");
            self.picked.remove(at);
            if entry.is_none() {
                self.reads.retain(|token| *token != completion.token);
                self.reserved.retain(|token| *token != completion.token);
            }
            if let Some(handed) = entry {
                let whole = completion.status.classify(handed.len) == Classification::Success;
                self.landed(handed.number, whole);
                self.forget(|passed| passed.number == handed.number);
            }
        }
    }

    fn landed(&mut self, number: u64, whole: bool) {
        let mut writes = self.writes.borrow_mut();
        let flying = (writes.flying.iter()).find(|(flying, ..)| *flying == number);
        let range = flying.map(|&(_, start, len)| (start, len));
        if let (Some(range), Some(hold)) = (range, writes.hold.as_mut()) {
            hold.landed(number, range, whole);
        }
    }

    /// `reused` latches the record where a write that an earlier submit passed on under `token` still
    /// has its `passed` entry, and then forgets that write. A completed write's entry left when its
    /// completion was handed on, and a refused write's at its refusal, so an entry that stands at the
    /// token's next submit is of a write whose submit unwound: its line
    /// stays in the record with no terminal, where a replay admits its bytes beside what a completed
    /// write left at the same piece. A tenure that goes on behind it could so pass a check over a device
    /// that lost that completed write, so the record latches (LATCH): the command submitted now is
    /// refused ahead of the device, and the tenure ends as a failure. A landed write the hold waits on
    /// under the token is such a write too: its arming ends first, behind its `unheld` line, which the
    /// latch would keep from the record. A token submitted again behind a handed completion or a refusal
    /// finds no entry and latches nothing.
    ///
    /// The guard holds no more than that. It forgets the unwound write's entry, so where a driver took
    /// that write ahead of the unwind (I10) and gives its completion behind the reuse, the wrapper finds
    /// no entry that names the completion as a write's, and states no line of it. The guard's case
    /// unwinds the submit ahead of the driver's acceptance, where no such completion comes.
    fn reused(&mut self, token: CommandToken) {
        self.ended(
            Some(token),
            "the held write's submit unwound, and its token is submitted again",
        );
        if self.passed.iter().any(|passed| passed.token == token) {
            let mut writes = self.writes.borrow_mut();
            if !writes.latched {
                told(format_args!(
                    "{WRITES}: a token is submitted again over a write whose submit unwound; the record \
                     latches"
                ));
                writes.latched = true;
            }
        }
        self.forget(|passed| passed.token == token);
    }
}

// SAFETY: `HoldAt<D>` passes each submission's arguments unchanged to the inner driver, whose contract covers the
// call, and but for the one write a hold takes it reads a write's memory only inside `submit_write`, ahead of the
// inner call (I3). Its own refusal returns ahead of the inner call of the refused command and keeps nothing of
// that command (I1). It reports a token only from a
// completion the inner driver pushed, at most once, and drops what it holds at a proven stop (I6). It pushes within
// the sink's room and keeps each completion the inner driver pushed, what an unwound pick or an unwound line left
// included, until the sink has taken it or a stop is proven (I5); a submit that unwinds leaves its `passed` entry,
// so its completion is still stated before it is handed on (I10), and a later submit under the same token drops
// the entry and latches the record, so that submit is refused ahead of the inner driver (I1) and no command goes
// out under a token that a write whose submit unwound may hold. Behind a latch it never reports a
// write's completion, which leaves I2's one completion unreported until a proven stop: a completion that is not
// picked leaves its buffer with the caller and frees none. The wrapper then reports the device lost and refuses
// every submit, so its caller admits no further command and keeps each unreported one until a proven stop.
//
// The one write a hold takes is handled inside that write's `submit_write`, where the caller's preconditions give
// the wrapper the write's buffer alone. The wrapper submits one read of the write's range into that buffer under
// the write's token, which no command holds yet, and picks that read's completion before it goes on; the picks
// queue every other completion they take, in the inner driver's order, for the caller's next pick (I5). It then
// puts the write's bytes back, so the buffer holds what the caller lent at the call's return: the write's memory is
// written in between, by the hold's own read, and by nothing behind the return (I3). The read's completion is
// reported to no caller, whose one completion under the token is the write's (I2). A kept write is refused
// behind that read: the inner driver never received the write, and the read that touched its memory has ended
// (I1). A landed write's completion is withheld behind the hold's latch, as the latch withholds any (I2). An
// unwind inside the hold leaves the read possibly with the device and the buffer holding what the device
// left, which the caller keeps as the buffer of a submit that unwound (I10). The wrapper keeps the write's
// bytes beside the read's token and puts them back once the read has ended, at the pick that takes its
// completion or at a proven stop, and not before, so the buffer the caller takes back at that stop holds what
// it lent (I3). The record stays latched behind the unwind, so no later command goes out under the
// token, and the wrapper keeps the token until the driver refuses the read, its completion is picked or a stop
// is proven: a later pick takes that completion as the wrapper's own, and none reaches the caller under the
// token of a write the device never received (I2).
unsafe impl<D: Disk> Disk for HoldAt<D> {
    fn geometry(&self) -> DeviceGeometry {
        self.disk.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        if self.writes.borrow().latched() {
            return Err(LATCHED);
        }
        self.reused(token);
        // The end of an arming under the token has a line of its own, which may not have synced.
        if self.writes.borrow().latched() {
            return Err(LATCHED);
        }
        if device.start() < ROOT_UNITS * IO_UNIT as u64 {
            // The read whose own line does not sync still passes on: it changes nothing on the device.
            let line = json!({ "read": { "start": device.start(), "len": device.byte_len() } });
            let _ = self.writes.borrow_mut().line(&line);
        }
        // SAFETY: The caller must satisfy the inner driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
        let submitted = unsafe { self.disk.submit_read(token, device, memory) };
        if submitted.is_ok() {
            self.reads.push(token);
        }
        submitted
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.reused(token);
        let range = (device.start(), device.byte_len());
        let owned = {
            let writes = self.writes.borrow();
            !writes.latched && writes.owns(range)
        };
        if owned {
            // The hold owns the range of the landed write it waits on: a later write over it would
            // replace the bytes the trip record states as that write's. It reaches no driver, takes no
            // line and counts for nothing; the caller submits it again, behind the hold or its end.
            return Err(RANGE_HELD);
        }
        let under = match self.counted(range) {
            // The write would complete the count's writes while the reads stand under theirs: the hold
            // takes a write only at the whole count, so this one waits as behind a full queue. It
            // reaches no driver and takes no line, and the caller submits it again (FULL-TABLE).
            Some((false, true)) => return Err(RANGE_HELD),
            // A named write under the count passes on, and the hold stays armed.
            Some((false, false)) => true,
            Some((true, _)) | None => false,
        };
        // SAFETY: The caller holds `submit_write`'s preconditions for `token` and `memory` through this call.
        if !under && unsafe { self.held(token, device, memory) } {
            // The write is kept, and the record is latched behind the hold's line.
            return Err(LATCHED);
        }
        // SAFETY: The caller holds `submit_write`'s preconditions for `memory` through this call.
        let Some(number) = (unsafe { self.stated(device, memory) }) else {
            return Err(LATCHED);
        };
        // The write counts as passed on before the inner call, so a submit that unwinds leaves its completion's
        // line owed.
        let len = device.byte_len();
        self.passed.push(Passed { token, number, len });
        let disk = &mut self.disk;
        // SAFETY: The caller must satisfy the inner driver's `submit_write` preconditions for the unchanged `token`, `device`, and `memory`.
        let inner = || unsafe { disk.submit_write(token, device, memory) };
        let submitted = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(inner)) {
            Ok(submitted) => submitted,
            Err(unwound) => {
                // The driver may hold a write whose submit unwound (I10), and the wrapper cannot tell:
                // the write may count among the writes ahead of the hold's or not, so the hold can no
                // longer name its write by them. An arming that has taken no write is void; the unwind
                // is the caller's, unchanged, and the write's entry stays for its completion's line.
                let mut writes = self.writes.borrow_mut();
                let armed = writes.hold.as_mut().filter(|hold| hold.landing.is_none());
                if let Some(hold) = armed {
                    hold.void.get_or_insert(UNWOUND);
                }
                drop(writes);
                std::panic::resume_unwind(unwound);
            }
        };
        match submitted {
            // The driver took the write: it counts among the writes ahead of a hold that is still armed.
            Ok(()) => {
                if let Some(hold) = self.writes.borrow_mut().hold.as_mut() {
                    hold.passed(number, (device.start(), device.byte_len()));
                }
            }
            Err(refusal) => {
                self.forget(|passed| passed.number == number);
                // The device's refusal passes on unchanged whether or not its line synced.
                let line = json!({ "refused": number, "reason": format!("{:?}", refusal.reason) });
                let _ = self.writes.borrow_mut().line(&line);
                // A landed write the driver refused has no completion to withhold: the arming ends.
                let why = format!("the driver refused the held write: {:?}", refusal.reason);
                self.ended(Some(token), &why);
            }
        }
        submitted
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.disk.reservation_limits()
    }

    fn single_reach(&self) -> Option<SingleReach<'_>> {
        self.disk.single_reach()
    }

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        if self.writes.borrow().latched() {
            return Err(LATCHED);
        }
        self.reused(token);
        // The end of an arming under the token has a line of its own, which may not have synced.
        if self.writes.borrow().latched() {
            return Err(LATCHED);
        }
        // SAFETY: The caller must satisfy the inner driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
        let submitted = unsafe { self.disk.submit_reservation(token, command, memory) };
        if submitted.is_ok() {
            self.reserved.push(token);
        }
        submitted
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        // What a pick of the read at the hold pushed ahead of its unwind joins the queue in its place.
        self.picked.extend(self.fresh.drain(..));
        if self.stalls() {
            // The table fills toward the hold's count: what the driver gives waits in its order, and
            // the caller is handed nothing (FULL-TABLE).
            let mut inner = CompletionSink::new(&mut self.fresh, sink.remaining());
            self.disk.pick_completions(&mut inner);
            self.picked.extend(self.fresh.drain(..));
            return;
        }
        // What an earlier pick left queued goes first, so no unwind of the inner driver keeps it back.
        self.handed(sink);
        let unwound = {
            let mut inner = CompletionSink::new(&mut self.fresh, sink.remaining());
            let disk = &mut self.disk;
            let pick = std::panic::AssertUnwindSafe(|| disk.pick_completions(&mut inner));
            std::panic::catch_unwind(pick).err()
        };
        // What the inner pick pushed is handed on, each write's completion behind its synced line, whether or not
        // the pick then unwound: a caller that catches the unwind finds in its sink what a bare driver left there.
        self.picked.extend(self.fresh.drain(..));
        let Some(payload) = unwound else {
            return self.handed(sink);
        };
        // The caller is handed the inner pick's own unwind. A line that unwinds while that pick's pushes are handed
        // on has latched the record and left its completion queued, and its payload gives way.
        let _ = crate::storage::contain(|| self.handed(sink));
        std::panic::resume_unwind(payload);
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        // A driver that is asked to stop fills no table: the completions flow to the stop (FULL-TABLE).
        self.quiesced = true;
        let status = self.disk.quiesce();
        if status == QuiesceStatus::Stopped {
            self.fresh.clear();
            self.picked.clear();
            self.reads.clear();
            self.reserved.clear();
            // SAFETY: The stop is proven, so no driver holds the buffer of a read at the hold that an
            // unwind left, and the caller of that submit keeps the buffer mapped, unreferenced and free
            // of another reader or writer until this call returns the stop to it (I10).
            unsafe { self.restored() };
            self.forget(|_| true);
            self.ended(
                None,
                "the driver stopped ahead of the held write's completion",
            );
        }
        status
    }

    fn service(&mut self) {
        self.disk.service();
    }

    fn lost(&self) -> bool {
        self.disk.lost() || self.writes.borrow().latched()
    }

    /// The inner driver's word. The record's latch is no part of it: the latch shows in [`Disk::lost`] and
    /// refuses every later submit ahead of the inner driver.
    fn loss_word(&self) -> Option<LossWord> {
        self.disk.loss_word()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.disk.attach_facts()
    }
}

/// The gated owner's second adapter. It hands the cache the driver of its inner adapter with [`HoldAt`] inside the
/// cap, and gives the inner adapter that driver back, capped as it came, ahead of the rig's stop.
pub(crate) struct Recording<W> {
    inner: W,
    writes: Rc<RefCell<Writes>>,
}

impl<W> Recording<W> {
    pub(crate) fn new(inner: W, writes: Writes) -> Self {
        Self {
            inner,
            writes: Rc::new(RefCell::new(writes)),
        }
    }

    /// Whether the tenure's record latched with no hold standing. It then lacks a line of something the
    /// tenure did, or its hold's trip record did not publish, or that record was withdrawn behind a
    /// mark that did not come away, or a token was submitted again over a write whose submit unwound.
    /// A record latched behind the line of a hold that stands lacks none.
    pub(crate) fn latched(&self) -> bool {
        let writes = self.writes.borrow();
        writes.latched() && !writes.parked()
    }

    /// The inner adapter.
    pub(crate) fn into_inner(self) -> W {
        self.inner
    }
}

fn recapped<D: Disk>(disk: D, bytes: u64) -> Capped<D> {
    Capped::new(disk, bytes).unwrap_or_else(|_| panic!("the cap of a capped disk"))
}

impl<'a, R: CellRig<'a>, W: Inside<'a, R>> Inside<'a, R> for Recording<W> {
    type Inner = HoldAt<W::Inner>;

    fn limits(&self) -> ReservationLimits {
        self.inner.limits()
    }

    fn issued(&self, rig: &R, caller: Pair) -> Pair {
        self.inner.issued(rig, caller)
    }

    fn gated(&mut self, rig: &mut R) -> Result<R::Disk, Refused> {
        self.inner.gated(rig)
    }

    fn fresh(
        &mut self,
        rig: &mut R,
        local: &FreshRecords<'_>,
        admitted: Admitting,
        storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused> {
        self.inner.fresh(rig, local, admitted, storage)
    }

    fn restart(
        &mut self,
        rig: &mut R,
        local: &FreshRecords<'_>,
        held: Restarting<'_>,
        storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused> {
        self.inner.restart(rig, local, held, storage)
    }

    fn binds(&self, rig: &R, local: &FreshRecords<'_>) -> Result<(), String> {
        self.inner.binds(rig, local)
    }

    fn unproven(&self, rig: &R) -> bool {
        self.inner.unproven(rig)
    }

    fn wrap(&mut self, capped: R::Disk, pair: Pair) -> Capped<Self::Inner> {
        let capped = self.inner.wrap(capped, pair);
        let bytes = capped.geometry().capacity;
        let held = HoldAt::new(capped.into_inner(), Rc::clone(&self.writes));
        recapped(held, bytes)
    }

    /// `unwrap` takes the wrapper off a driver the gated owner hands back for its stop: one its table released
    /// idle or stopped, as [`HoldAt::into_inner`] requires and, for the wrapper's own state, checks.
    fn unwrap(&mut self, disk: Capped<Self::Inner>) -> R::Disk {
        let bytes = disk.geometry().capacity;
        let inner = recapped(disk.into_inner().into_inner(), bytes);
        self.inner.unwrap(inner)
    }

    fn single<'s>(
        &self,
        rig: &R,
        local: &FreshRecords<'s>,
    ) -> Result<Option<crate::host::incarnation::Single<'s>>, String> {
        self.inner.single(rig, local)
    }

    /// `laid` holds the record's hold to the layout the tenure runs over ([`Writes::laid`]).
    fn laid(&mut self, layout: &Layout) {
        self.inner.laid(layout);
        self.writes.borrow_mut().laid(layout);
    }
}

/// What runs one gated tenure over a rig and the adapter [`tenured`] chose for it. A command's is the gated
/// owner's own tenure, under the values it built. The adapter's inner one hands out each driver with no
/// command outstanding, which the reading through a tenure's first driver relies on.
pub(crate) trait Tenure<'a, R: CellRig<'a>> {
    fn over<W: Inside<'a, R>>(self, rig: &mut R, inside: &mut W) -> Tenured;
}

impl<'a, R: CellRig<'a>> Tenure<'a, R> for Gated<'_> {
    fn over<W: Inside<'a, R>>(self, rig: &mut R, inside: &mut W) -> Tenured {
        super::owner::tenure(rig, inside, self)
    }
}

/// What a tenure runs under, beside the adapter its command built.
pub(crate) enum Arming {
    /// No record and no reading: the tenure runs through its adapter alone.
    Plain,
    /// The cycle's first tenure under an instant: the wrapper stands inside the cap and keeps this record.
    Recorded(Writes),
    /// A later tenure whose start's reading left something unread: its first driver is read ahead of the cache.
    Owed(Owed),
}

/// `tenured` runs one gated tenure over `rig` under the adapter `arming` calls for: the recording wrapper
/// inside the cap of each driver `inside` hands out, the reading of the tenure's first driver ahead of its
/// hand-over to the cache, or `inside` alone. It returns the tenure's outcome and whether a record latched.
pub(crate) fn tenured<'a, R, W, T>(
    rig: &mut R,
    inside: W,
    arming: Arming,
    tenure: T,
) -> (Tenured, bool)
where
    R: CellRig<'a>,
    W: Inside<'a, R>,
    T: Tenure<'a, R>,
{
    match arming {
        Arming::Recorded(writes) => {
            let mut recording = Recording::new(inside, writes);
            let tenured = tenure.over(rig, &mut recording);
            (tenured, recording.latched())
        }
        Arming::Owed(owed) => {
            let mut attached = Attached::new(inside, owed, rig.arena());
            (tenure.over(rig, &mut attached), false)
        }
        Arming::Plain => {
            let mut inside = inside;
            (tenure.over(rig, &mut inside), false)
        }
    }
}
