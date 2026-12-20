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
//!   facts, by the cache's own constructor and rule, and holds each write's line to it. A read
//!   that starts in the root area has its line appended ahead of it, and a
//!   write the inner driver refused has one behind the refusal.
//! - LATCH: Behind a line that could not be appended and synced, the wrapper refuses every later submit ahead of
//!   the inner driver, hands on no write's completion and answers the loss query as lost, so the cache sees no
//!   write taken and no write completed that the record lacks. The latch is no part of the inner driver's loss
//!   word, which the wrapper hands on as it is: a holder of the word meets the latch at its next submit. The
//!   read and the inner refusal whose own line did not
//!   sync pass on without it. A line that unwinds latches as one that fails, and so does a line due on a record
//!   whose name no longer holds its file, alone and at the length its lines left.
//! - PASS-THROUGH: With no latch, every call reaches the inner driver unchanged, and each completion is handed on
//!   at most once, with the status and in the order the inner driver gave it. What an inner pick pushed is handed
//!   on ahead of that pick's unwind.
//! - ONE-RECORD-A-CYCLE: Under an instant, a tenure records only where no entry stands at the record's name, and
//!   runs unrecorded beside the record of its own run, cycle and instant; any other entry there is a refused
//!   input. A command that names no instant reads no record. The record's header binds it to the start that
//!   created it by the digest of that start's own record, which the creating owner reads ahead of the
//!   creation: a record beside another start record at its writer's ordinal is a refused input, and no
//!   reading replays it. The record's writer is the cycle's first tenure, and the cell's tenure records are
//!   the evidence of which tenure that is: a command begins the record only where no earlier start of the
//!   run and cycle entered a tenure ([`preceded`]). The cell's owner writes its other records of a start, the
//!   open, ready, took and end records, only behind that start's tenure record, so one of them that stands
//!   with no tenure record is of a tenure whose record is gone, and counts as an entered tenure too
//!   ([`ran`]). With no record behind an earlier entered tenure, that
//!   tenure's record is lost or was never begun, and the two are not told apart: the command is refused, and
//!   no reading replays a record whose writer stands behind an earlier entered tenure.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};

use super::super::cell::cap::Capped;
use super::super::cell::commands::told;
use super::super::cell::exercise::{entered, ordinals, record_name};
use super::super::cell::inputs::Base;
use super::super::cell::ledger;
use super::super::cell::owner::{CellRig, Refused};
use super::super::cell::rules::Composition;
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::super::cell::units::digest_formed;
use super::instant::Instant;
use super::owner::{Gated, Inside, Tenured};
use super::reading::{Attached, Owed};
use crate::bind::FreshRecords;
use crate::failover::evidence::Pair;
use crate::failover::records::ROOT_UNITS;
use crate::storage::device::{BlockWrite, ReadShare};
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
    /// length, a repeated or foreign member and a missing line feed. A run outside the rule of a run's name,
    /// the ordinal 0, which no start draws, and a start record's digest of another form read as `None` too.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(line.strip_suffix('\n')?).ok()?;
        let run = value["run"].as_str().filter(|run| ledger::named(run))?;
        let started = value["started"].as_str();
        let header = Self {
            run: run.to_owned(),
            cycle: value["cycle"].as_u64()?,
            ordinal: value["ordinal"].as_u64().filter(|ordinal| *ordinal > 0)?,
            started: started.filter(|digest| digest_formed(digest))?.to_owned(),
            instant: Instant::parse(value["instant"].as_str()?)?,
        };
        (header.line() == line).then_some(header)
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

/// The kinds of the records that the cell's owner of a start writes behind that start's tenure record, and
/// that no other command of the cell writes: the open record, accepted or refused; the ready record, behind
/// an accepted open; the took record, once the owner holds the device; and the end record, behind the
/// tenure's return.
const OWNED: [&str; 4] = ["open", "ready", "took", "end"];

/// `ran` is whether an owner of the start `ordinal` entered a tenure of `base`'s run and cycle, by the
/// cell's records in `dir`: the start's tenure record stands, or, with no tenure record, an entry stands at
/// the name of one of the records that only an owner that entered its tenure writes ([`OWNED`]). The cell's
/// owner publishes its tenure record first, under the owner lock, and each of those records behind it, so
/// such an entry with no tenure record is what stands of a tenure whose own record is gone: the device may
/// hold that tenure's writes as it may behind a tenure record. An entry of any kind at such a name counts,
/// as it does for the cell's own admission of an owner.
///
/// # Errors
///
/// The reason, where the tenure record does not read or is not the run's and cycle's, and where the lookup
/// of one of the other names fails for another cause than that no entry stands.
pub(crate) fn ran(dir: &Path, ordinal: u64, base: &Base) -> Result<bool, String> {
    if entered(dir, ordinal, base)? {
        return Ok(true);
    }
    for kind in OWNED {
        let name = record_name(kind, ordinal);
        match std::fs::symlink_metadata(dir.join(&name)) {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{name}: {:?}", error.kind())),
        }
    }
    Ok(false)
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
    /// The cycle's writes record stands, written by the start of this ordinal: a later tenure of the cycle,
    /// which runs unrecorded.
    Later(Instant, u64),
}

impl Armed {
    pub(crate) fn instant(self) -> Option<Instant> {
        match self {
            Self::Nothing => None,
            Self::First(instant) | Self::Later(instant, _) => Some(instant),
        }
    }
}

/// `armed` reads what a command that names `named` arms beside the writes record of `dir`, for the command's
/// `(run, cycle)`. A command that names no instant reads no record.
///
/// # Errors
///
/// The reason, as [`standing`] and for a record of another run or cycle or of another instant than `named`.
pub(crate) fn armed(
    named: Option<Instant>,
    dir: &Path,
    (run, cycle): (&str, u64),
) -> Result<Armed, String> {
    let Some(instant) = named else {
        return Ok(Armed::Nothing);
    };
    match standing(dir)? {
        None => Ok(Armed::First(instant)),
        Some(header) if (header.run.as_str(), header.cycle) != (run, cycle) => Err(format!(
            "{WRITES} is of run {} and cycle {}: a wipe removes it ahead of a cycle's first start, only {}",
            header.run,
            header.cycle,
            super::authority::QUIET
        )),
        Some(header) if header.instant != instant => Err(format!(
            "{WRITES} states the instant {}: both starts of a cycle take the same words",
            header.instant.name()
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
/// bytes, the bound the record's reader holds a whole line to ([`LINE_LIMIT`]).
pub(crate) struct Writes {
    journal: Box<dyn Journal>,
    next: u64,
    /// The number the next attach's line states: the count of the attaches' lines appended so far.
    attaches: u64,
    latched: bool,
    limit: usize,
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
        Ok(Self::over(Box::new(filed)))
    }

    /// `over` is the record of the lines appended to `journal` behind a header that stands there.
    pub(crate) fn over(journal: Box<dyn Journal>) -> Self {
        Self {
            journal,
            next: 0,
            attaches: 0,
            latched: false,
            limit: LINE_LIMIT,
        }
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

/// One write the wrapper passed on whose completion it has not handed to its caller.
#[derive(Debug, Clone, Copy)]
struct Passed {
    token: CommandToken,
    number: u64,
    len: u32,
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
    /// Completions the inner driver gave that the caller's sink has not taken, in the inner driver's order: a
    /// write's completion whose line did not sync or unwound, and one the sink had no room for.
    picked: VecDeque<Completion>,
    /// The buffer of one pick from the inner driver, of the queue depth's capacity. It is empty between picks.
    fresh: Vec<Completion>,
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
/// rule and the read share. Readers can recompute the profile with [`PersistenceProfile::derive`] from the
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
    })
}

/// `attested` is the attach facts that `stated` holds in the form [`evidence`] writes: `None` for a value of
/// another form, a member more or fewer, a number past its field, a structure that is not whole or not in
/// lowercase hexadecimal, and an unknown block-write rule or read share. It builds the facts through the cache's own
/// constructors, [`IdentifyRaw::from_record`] and [`IdentifySnapshot::new`], so the decoding of the
/// structures is the one a driver's attach gives.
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
    let facts = AttachFacts {
        identity: AttachedIdentity {
            serial: stated.get("serial")?.as_str()?.to_owned(),
            nsid: narrow("nsid")?,
            sector_size: narrow("sector_size")?,
            capacity: whole("capacity")?,
        },
        identify: IdentifySnapshot::new(IdentifyRaw::from_record(record)?, transfer),
        block_write: *block_write,
        read_share: *read_share,
    };
    (stated.len() == 12).then_some(facts)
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
            picked: VecDeque::new(),
            fresh: Vec::with_capacity(depth.max(1)),
        }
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
    /// Where the wrapper holds a write it passed on whose completion it has not handed on, or a completion it
    /// picked: a caller that released its driver idle, or stopped it, leaves neither.
    pub(crate) fn into_inner(self) -> D {
        assert!(
            self.passed.is_empty() && self.picked.is_empty() && self.fresh.is_empty(),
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
            number
        })
    }

    /// `handed` moves picked completions into `sink` in their order while it has room. A write's completion
    /// moves only behind its synced line; one whose line did not sync stays in the queue. Each completion stays
    /// there until the sink has taken it, so a line that unwinds loses none.
    fn handed(&mut self, sink: &mut CompletionSink<'_>) {
        let mut at = 0;
        while sink.remaining() > 0 && at < self.picked.len() {
            let completion = self.picked[at];
            let entry = (self.passed.iter()).position(|passed| passed.token == completion.token);
            let lined = match entry {
                None => true,
                Some(entry) => {
                    let Passed { number, len, .. } = self.passed[entry];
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
            if let Some(entry) = entry {
                self.passed.swap_remove(entry);
            }
        }
    }

    /// `reused` forgets the write an earlier submit passed on under `token`. A caller submits a token only while
    /// no command holds it, so such an entry is one a submit that unwound ahead of the device left, and a
    /// completion under the token states the command submitted now.
    fn reused(&mut self, token: CommandToken) {
        self.passed.retain(|passed| passed.token != token);
    }
}

// SAFETY: `HoldAt<D>` passes each submission's arguments unchanged to the inner driver, whose contract covers the
// call, and reads a write's memory only inside `submit_write`, ahead of the inner call (I3). Its own refusal, behind
// a latch, returns ahead of the inner call and keeps nothing of the command (I1). It reports a token only from a
// completion the inner driver pushed, at most once, and drops what it holds at a proven stop (I6). It pushes within
// the sink's room and keeps each completion the inner driver pushed, what an unwound pick or an unwound line left
// included, until the sink has taken it or a stop is proven (I5); a submit that unwinds leaves its `passed` entry,
// so its completion is still stated before it is handed on (I10), and a later submit under the same token drops
// the entry, so a completion is stated under the write its token holds. Behind a latch it never reports a
// write's completion, which leaves I2's one completion unreported until a proven stop: a completion that is not
// picked leaves its buffer with the caller and frees none. The wrapper then reports the device lost and refuses
// every submit, so its caller admits no further command and keeps each unreported one until a proven stop.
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
        if device.start() < ROOT_UNITS * IO_UNIT as u64 {
            // The read whose own line does not sync still passes on: it changes nothing on the device.
            let line = json!({ "read": { "start": device.start(), "len": device.byte_len() } });
            let _ = self.writes.borrow_mut().line(&line);
        }
        // SAFETY: The caller must satisfy the inner driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.disk.submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller holds `submit_write`'s preconditions for `memory` through this call.
        let Some(number) = (unsafe { self.stated(device, memory) }) else {
            return Err(LATCHED);
        };
        self.reused(token);
        // The write counts as passed on before the inner call, so a submit that unwinds leaves its completion's
        // line owed.
        let len = device.byte_len();
        self.passed.push(Passed { token, number, len });
        // SAFETY: The caller must satisfy the inner driver's `submit_write` preconditions for the unchanged `token`, `device`, and `memory`.
        let submitted = unsafe { self.disk.submit_write(token, device, memory) };
        if let Err(refusal) = submitted {
            self.passed.retain(|passed| passed.number != number);
            // The device's refusal passes on unchanged whether or not its line synced.
            let line = json!({ "refused": number, "reason": format!("{:?}", refusal.reason) });
            let _ = self.writes.borrow_mut().line(&line);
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
        // SAFETY: The caller must satisfy the inner driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
        unsafe { self.disk.submit_reservation(token, command, memory) }
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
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
        let status = self.disk.quiesce();
        if status == QuiesceStatus::Stopped {
            self.fresh.clear();
            self.picked.clear();
            self.passed.clear();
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

    /// Whether the tenure's record latched: it then lacks a line of something the tenure did.
    pub(crate) fn latched(&self) -> bool {
        self.writes.borrow().latched()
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
