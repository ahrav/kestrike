//! The reading of the device behind an interruption: the replay of `cell-writes`, the read of each piece the
//! record states the device holds, and the report `cell-reading` that the gated `check` judges.
//!
//! Invariants:
//!
//! - READ-FIRST: A start's reading runs ahead of its driver bind, through the kernel's block node. Where that
//!   node gives no read, the start's owner reads through the driver it attached, ahead of handing that driver
//!   to the cache. On either road the reading precedes every write of the start, passes through no serving
//!   owner, and its report is replaced in one synced act before the cache opens.
//! - ONE-READ: The kernel's node, the attached driver and the simulated medium are each a [`Medium`], and one
//!   function, [`observed`], reads the settled pieces through it.
//! - NEVER-UNREAD: [`Report::fact`] passes only the report of the checked start, of its run and cycle, in which
//!   every settled piece was read and read back with its digest. A report of another start, a piece neither
//!   road read and a record that did not replay read `check:reading`, as the gated `check` reads a report that
//!   is missing or does not parse. A piece that read short or with other bytes reads `check:completed-write`.

use std::collections::BTreeMap;
use std::io;
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use serde_json::{Value, json};

use super::super::cell::binding::Host;
use super::super::cell::cap::Capped;
use super::super::cell::commands::told;
use super::super::cell::exercise::last_start;
use super::super::cell::measure::{node_serial, shown_attribute};
use super::super::cell::owner::CellRig;
use super::super::cell::rules::Composition;
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::hold::{Header, PIECE, WRITES};
use super::owner::Inside;
use crate::bind::FreshRecords;
use crate::failover::evidence::Pair;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    BufferArena, Classification, CommandToken, CompletionSink, DeviceRange, Disk, PoolKind,
    QuiesceStatus, ReservationLimits,
};

/// The name of the reading's report in the state directory.
pub(crate) const READING: &str = "cell-reading";
/// The code of a reading that does not stand as the checked start's, or that left a settled piece unread.
pub(crate) const UNREAD: &str = "check:reading";
/// The code of a settled piece that read short or with other bytes than its write's.
pub(crate) const UNSTORED: &str = "check:completed-write";
const FORM: u64 = 1;
/// The most bytes of the writes record a reading replays.
const RECORD_LIMIT: usize = 256 << 20;

/// One piece of a write that the record states the device holds: `len` bytes at `start`, of the SHA-256
/// `sha256`, from the write numbered `write`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settled {
    pub(crate) write: u64,
    pub(crate) start: u64,
    pub(crate) len: u32,
    pub(crate) sha256: String,
}

/// What the record's lines behind a write's line state of it.
enum Fate {
    /// Neither a `completed` nor a `refused` line: the write was in flight.
    Flying,
    Refused,
    /// A `completed` line, with its `ok`.
    Completed(bool),
}

struct Stated {
    start: u64,
    len: u64,
    digests: Vec<String>,
    fate: Fate,
}

fn digest(value: &Value) -> Option<String> {
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    let digest = value.as_str()?;
    (digest.len() == 64 && digest.bytes().all(hex)).then(|| digest.to_owned())
}

/// `lined` takes one whole line of the record behind its header into `writes`: `None` for a line that is no
/// object of the record's table, for a write out of the tenure's numbering or of a range the device cannot
/// take, and for a `completed` or `refused` line of a write that has none stated or has its line already.
fn lined(line: &Value, writes: &mut Vec<Stated>) -> Option<()> {
    let object = line.as_object()?;
    let keyed = |names: &[&str]| {
        object.len() == names.len() && names.iter().all(|name| object.contains_key(*name))
    };
    let fated = |writes: &mut Vec<Stated>, number: &Value, fate: Fate| {
        let write = writes.get_mut(usize::try_from(number.as_u64()?).ok()?)?;
        matches!(write.fate, Fate::Flying).then(|| write.fate = fate)
    };
    if keyed(&["write", "start", "len", "sha256"]) {
        let (start, len) = (line["start"].as_u64()?, line["len"].as_u64()?);
        let digests: Option<Vec<String>> = line["sha256"].as_array()?.iter().map(digest).collect();
        let digests = digests?;
        let pieces = len.div_ceil(PIECE as u64);
        let formed = line["write"].as_u64() == Some(writes.len() as u64)
            && start.is_multiple_of(PIECE as u64)
            && (1..=u64::from(u32::MAX)).contains(&len)
            && start.checked_add(len).is_some()
            && digests.len() as u64 == pieces;
        let fate = Fate::Flying;
        return formed.then(|| {
            writes.push(Stated {
                start,
                len,
                digests,
                fate,
            });
        });
    }
    if keyed(&["refused", "reason"]) {
        line["reason"].as_str()?;
        return fated(writes, &line["refused"], Fate::Refused);
    }
    if keyed(&["completed", "status", "ok"]) {
        let status = line["status"].as_object()?;
        let device = status.get("nvme").or_else(|| status.get("kernel"))?;
        let ok = line["ok"].as_bool()?;
        return (status.len() == 1 && device.is_i64())
            .then(|| fated(writes, &line["completed"], Fate::Completed(ok)))?;
    }
    let read = line.get("read").filter(|_| keyed(&["read"]))?.as_object()?;
    (read.len() == 2 && read.get("start")?.is_u64() && read.get("len")?.is_u64()).then_some(())
}

/// `settled` is the replay of `writes` in their order over pieces of [`PIECE`] bytes. A piece is settled by the
/// last write over it whose `completed` line states a whole transfer, and open, which leaves it out, where the
/// last write over it was in flight or completed short or failed. A write the device refused changes no piece.
fn settled(writes: &[Stated]) -> Vec<Settled> {
    let mut pieces = BTreeMap::new();
    for (number, write) in writes.iter().enumerate() {
        let holds = match write.fate {
            Fate::Refused => continue,
            Fate::Completed(ok) => ok,
            Fate::Flying => false,
        };
        for (index, sha256) in write.digests.iter().enumerate() {
            let offset = (index * PIECE) as u64;
            let piece = Settled {
                write: number as u64,
                start: write.start + offset,
                len: (write.len - offset).min(PIECE as u64) as u32,
                sha256: sha256.clone(),
            };
            pieces.insert(piece.start, holds.then_some(piece));
        }
    }
    pieces.into_values().flatten().collect()
}

/// `replayed` reads the bytes of a writes record by the rules of the gated guide and returns its header with the
/// pieces it settles, in the device's order. A last line without its line feed reads as absent.
///
/// # Errors
///
/// The reason, for a first line that is no header of the record and for a whole line [`lined`] refuses.
pub(crate) fn replayed(record: &[u8]) -> Result<(Header, Vec<Settled>), String> {
    let mut lines = record.split_inclusive(|byte| *byte == b'\n');
    let header = (lines.next())
        .and_then(|line| std::str::from_utf8(line).ok())
        .and_then(Header::parse)
        .ok_or_else(|| format!("{WRITES} opens with no header of the record"))?;
    let mut writes = Vec::new();
    for (at, line) in lines.enumerate() {
        let Some(line) = line.strip_suffix(b"\n") else {
            break;
        };
        let stated = serde_json::from_slice::<Value>(line).ok();
        if stated.and_then(|line| lined(&line, &mut writes)).is_none() {
            let line = at + 2;
            return Err(format!("line {line} of {WRITES} is no line of the record"));
        }
    }
    Ok((header, settled(&writes)))
}

/// One source of the device's bytes for a reading: the kernel's block node, the driver a start's owner
/// attached, or the simulated medium of a case.
pub(crate) trait Medium {
    /// `read` reads the unit of `into.len()` bytes at `start` and returns the count it read, which is below
    /// `into.len()` for a short read.
    ///
    /// # Errors
    ///
    /// The reason the source gave no read of the unit.
    fn read(&mut self, start: u64, into: &mut [u8]) -> Result<usize, String>;
}

/// The first settled piece a reading found other than its write states it: `read` is the count of the piece's
/// bytes the medium gave, below `len` for a short read and `len` for a piece that read whole with other bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failed {
    pub(crate) write: u64,
    pub(crate) start: u64,
    pub(crate) len: u32,
    pub(crate) read: u32,
}

/// What one road read of the settled pieces: the count the medium gave a read of, the first of them that read
/// short or with other bytes, and the reason the reads ended ahead of the last piece.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Observed {
    pub(crate) read: u64,
    pub(crate) failed: Option<Failed>,
    pub(crate) unread: Option<String>,
}

impl Observed {
    fn unread(why: String) -> Self {
        Self {
            unread: Some(why),
            ..Self::default()
        }
    }
}

/// `observed` reads each piece of `settled` through `medium`, one unit of [`PIECE`] bytes a read, and compares
/// the piece's bytes with its digest. A short read counts as a piece the device does not hold. The reads end at
/// the first unit the medium gives no read of.
pub(crate) fn observed(medium: &mut dyn Medium, settled: &[Settled]) -> Observed {
    let mut observed = Observed::default();
    let mut unit = vec![0_u8; PIECE];
    for piece in settled {
        let len = piece.len as usize;
        let read = match medium.read(piece.start, &mut unit) {
            Ok(read) => read.min(len),
            Err(why) => {
                observed.unread = Some(format!("the piece at byte {}: {why}", piece.start));
                break;
            }
        };
        observed.read += 1;
        let stored = read == len && sha256_of(&unit[..len]) == piece.sha256;
        if !stored && observed.failed.is_none() {
            observed.failed = Some(Failed {
                write: piece.write,
                start: piece.start,
                len: piece.len,
                read: read as u32,
            });
        }
    }
    observed
}

/// The road a reading took to the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Road {
    /// The kernel's block node, ahead of the start's driver bind.
    Kernel,
    /// The driver the start's owner attached, ahead of the cache's first command.
    Attach,
}

impl Road {
    const ALL: [Self; 2] = [Self::Kernel, Self::Attach];

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Kernel => "kernel",
            Self::Attach => "attach",
        }
    }
}

/// The start that makes a reading, or the start a check judges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Start {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) ordinal: u64,
}

/// The reading's report, the one line of `cell-reading`: the start that read and its road, the start whose
/// tenure the replayed record states, the count of the pieces that record settles, and what the road read of
/// them. `writes` is `None` where the record did not replay; `observed.unread` then holds the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) by: Start,
    pub(crate) road: Road,
    pub(crate) writes: Option<u64>,
    pub(crate) settled: u64,
    pub(crate) observed: Observed,
}

impl Report {
    pub(crate) fn line(&self) -> String {
        let (authority, coverage) = Composition::Cache { named: None }.words();
        let failed = self.observed.failed.as_ref().map(|failed| {
            json!({
                "write": failed.write,
                "start": failed.start,
                "len": failed.len,
                "read": failed.read,
            })
        });
        let value = json!({
            "record": READING,
            "form": FORM,
            "run": self.by.run,
            "cycle": self.by.cycle,
            "ordinal": self.by.ordinal,
            "authority": authority,
            "coverage": coverage,
            "road": self.road.word(),
            "writes": self.writes,
            "settled": self.settled,
            "read": self.observed.read,
            "failed": failed,
            "unread": self.observed.unread,
        });
        format!("{value}\n")
    }

    /// `parse` reads a report's line, with its line feed: `None` for a line that is not, byte for byte, the line
    /// [`Report::line`] writes for the report it states.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(line.strip_suffix('\n')?).ok()?;
        let optional = |member: &Value| match member {
            Value::Null => Some(None),
            stated => stated.as_u64().map(Some),
        };
        let failed = match &value["failed"] {
            Value::Null => None,
            failed => Some(Failed {
                write: failed["write"].as_u64()?,
                start: failed["start"].as_u64()?,
                len: u32::try_from(failed["len"].as_u64()?).ok()?,
                read: u32::try_from(failed["read"].as_u64()?).ok()?,
            }),
        };
        let unread = match &value["unread"] {
            Value::Null => None,
            why => Some(why.as_str()?.to_owned()),
        };
        let road = value["road"].as_str()?;
        let report = Self {
            by: Start {
                run: value["run"].as_str()?.to_owned(),
                cycle: value["cycle"].as_u64()?,
                ordinal: value["ordinal"].as_u64()?,
            },
            road: (Road::ALL.into_iter()).find(|known| known.word() == road)?,
            writes: optional(&value["writes"])?,
            settled: value["settled"].as_u64()?,
            observed: Observed {
                read: value["read"].as_u64()?,
                failed,
                unread,
            },
        };
        (report.line() == line).then_some(report)
    }

    /// `fact` is the first fact of this report that fails the start `checked`, or `None` where every settled
    /// piece read back: [`UNREAD`] for a report of another run, cycle or start, [`UNSTORED`] for a piece that
    /// read short or with other bytes, and [`UNREAD`] again for a record that did not replay and a settled
    /// piece no read was given of.
    pub(crate) fn fact(&self, checked: &Start) -> Option<&'static str> {
        if self.by != *checked {
            return Some(UNREAD);
        }
        if self.observed.failed.is_some() {
            return Some(UNSTORED);
        }
        let whole = self.writes.is_some()
            && self.observed.unread.is_none()
            && self.observed.read == self.settled;
        (!whole).then_some(UNREAD)
    }
}

/// `standing` returns the report in `dir`, or `None` where no entry stands at its name.
///
/// # Errors
///
/// The reason, for an entry that does not read through the cell's bounded reader or is no report's line.
pub(crate) fn standing(dir: &Path) -> Result<Option<Report>, String> {
    let read = state::read(dir, READING)
        .map_err(|error| format!("{READING} does not read: {:?}", error.kind()))?;
    let Some(text) = read else {
        return Ok(None);
    };
    Report::parse(&text)
        .map(Some)
        .ok_or_else(|| format!("{READING} is no report of a reading"))
}

/// `record` replays the writes record of `dir` for the start `by`.
///
/// # Errors
///
/// The reason, where no record stands, where it does not read inside [`RECORD_LIMIT`] bytes or does not
/// replay, and where it is of another run or cycle than `by`.
fn record(dir: &Path, by: &Start) -> Result<(Header, Vec<Settled>), String> {
    let bytes = state::read_bounded(dir, WRITES, RECORD_LIMIT)
        .map_err(|error| format!("{WRITES} does not read: {:?}", error.kind()))?
        .ok_or_else(|| format!("no {WRITES} stands"))?;
    if bytes.len() > RECORD_LIMIT {
        return Err(format!("{WRITES} passes {RECORD_LIMIT} bytes"));
    }
    let (header, settled) = replayed(&bytes)?;
    if (header.run.as_str(), header.cycle) != (by.run.as_str(), by.cycle) {
        let (run, cycle) = (&header.run, header.cycle);
        return Err(format!("{WRITES} is of run {run} and cycle {cycle}"));
    }
    Ok((header, settled))
}

/// `taken` makes one reading for the start `by`: it replays the writes record of `dir`, has `read` read the
/// pieces the record settles, and replaces the report in one synced act, the cell's publish, which syncs the
/// report's file ahead of its rename and the directory behind it. A record that settles no piece asks `read`
/// for nothing, and one that does not replay leaves a report that states why.
///
/// # Errors
///
/// The publish's error; the report of an earlier reading, or none, then stands.
pub(crate) fn taken(
    dir: &Path,
    by: &Start,
    road: Road,
    read: impl FnOnce(&[Settled]) -> Observed,
) -> io::Result<Report> {
    let (writes, settled, observed) = match record(dir, by) {
        Ok((header, settled)) => {
            let observed = match settled.is_empty() {
                true => Observed::default(),
                false => read(&settled),
            };
            (Some(header.ordinal), settled.len() as u64, observed)
        }
        Err(why) => (None, 0, Observed::unread(why)),
    };
    let report = Report {
        by: by.clone(),
        road,
        writes,
        settled,
        observed,
    };
    state::publish(dir, READING, report.line().as_bytes())?;
    Ok(report)
}

/// `told_of` tells one line of a reading: what it read, or that its report did not publish.
fn told_of(taken: &io::Result<Report>) {
    match taken {
        Ok(report) => {
            let (read, settled, road) = (report.observed.read, report.settled, report.road);
            let failed = (report.observed.failed.as_ref()).map_or_else(String::new, |failed| {
                format!("; a piece failed: {failed:?}")
            });
            let unread = (report.observed.unread.as_ref())
                .map_or_else(String::new, |why| format!("; unread: {why}"));
            let road = road.word();
            told(format_args!(
                "{READING}: {read} of {settled} settled pieces read by the road {road}{failed}{unread}"
            ));
        }
        Err(error) => told(format_args!(
            "{READING} did not publish: {:?}; check reads {UNREAD}",
            error.kind()
        )),
    }
}

/// A reader of an opened node: it reads into the unit it is given at a byte offset.
pub(crate) type NodeRead = Box<dyn FnMut(&mut [u8], u64) -> io::Result<usize> + Send>;

/// A block node as its opener found it: the numbers and the kind of the opened file, and its reader.
pub(crate) struct Opened {
    pub(crate) rdev: u64,
    pub(crate) block: bool,
    pub(crate) read: NodeRead,
}

/// How a reading opens the kernel's node; [`direct`] on a cell.
pub(crate) type Opener = Arc<dyn Fn(&Path) -> io::Result<Opened> + Send + Sync>;

/// `direct` opens `path` as the cell's own read of the kernel's node opens it: for reading, with direct I/O,
/// following no link and waiting on nothing.
///
/// # Errors
///
/// The error of the open or of the opened file's metadata.
pub(crate) fn direct(path: &Path) -> io::Result<Opened> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECT | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    Ok(Opened {
        rdev: meta.rdev(),
        block: meta.file_type().is_block_device(),
        read: Box::new(move |into, start| file.read_at(into, start)),
    })
}

/// The kernel's block node of one namespace, read through a unit aligned for direct I/O.
struct Node {
    read: NodeRead,
    bounce: Vec<u8>,
    at: usize,
}

/// `node` opens the block node `namespace` of `host` and admits it only where the opened file is a block
/// device whose numbers are the namespace's and whose serial is `serial`, as the cell's own read does.
fn node(host: &Host, namespace: &str, serial: &str, open: Opener) -> Result<Node, String> {
    let opened = open(&host.dev().join(namespace))
        .map_err(|error| format!("the node {namespace} does not open: {:?}", error.kind()))?;
    let number = format!("{}:{}", libc::major(opened.rdev), libc::minor(opened.rdev));
    let sys = host.sys();
    let numbered = shown_attribute(sys, &sys.join("block").join(namespace).join("dev"));
    let own = shown_attribute(sys, &node_serial(sys, opened.rdev));
    if !opened.block || numbered != Some(number) || own.as_deref() != Some(serial) {
        return Err(format!(
            "the node {namespace} is no block device of the namespace's numbers and the volume's serial"
        ));
    }
    let bounce = vec![0_u8; 2 * PIECE];
    let at = bounce.as_ptr().align_offset(PIECE);
    Ok(Node {
        read: opened.read,
        bounce,
        at,
    })
}

impl Medium for Node {
    fn read(&mut self, start: u64, into: &mut [u8]) -> Result<usize, String> {
        let aligned = (self.bounce)
            .get_mut(self.at..self.at.saturating_add(into.len()))
            .ok_or("no aligned unit")?;
        let read = (self.read)(aligned, start).map_err(|error| match error.raw_os_error() {
            Some(code) => format!("{:?} errno {code}", error.kind()),
            None => format!("{:?}", error.kind()),
        })?;
        let read = read.min(into.len());
        into[..read].copy_from_slice(&aligned[..read]);
        Ok(read)
    }
}

/// `within` runs `work` on a thread of its own and waits `bound` for its answer, so a read the device holds
/// leaves the caller's thread free. A thread that has not answered by then is left to end by itself.
fn within<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    bound: Duration,
) -> Result<T, String> {
    let (answers, answer) = mpsc::sync_channel(1);
    let thread = std::thread::Builder::new().name("cell-reading".to_owned());
    thread
        .spawn(move || drop(answers.send(work())))
        .map_err(|error| format!("the reading's thread: {:?}", error.kind()))?;
    answer.recv_timeout(bound).map_err(|_| {
        let bound = bound.as_secs();
        format!("the node's reads gave no answer inside {bound} s")
    })
}

/// What a start that finds its cycle's writes record hands the reading it makes ahead of its bind.
#[derive(Clone)]
pub(crate) struct Prebind {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    /// The name of the kernel's block node under the host's device directory.
    pub(crate) namespace: String,
    /// The longest the start waits for the node's reads.
    pub(crate) bound: Duration,
    pub(crate) open: Opener,
}

impl Prebind {
    /// `read` makes the start's reading through the kernel's block node of the volume `serial` and replaces the
    /// report in `dir`. The reader is the start whose record stands last in `dir`: a start publishes its own
    /// record ahead of its bind. A node that does not open, is another device's, refuses a read or gives no
    /// answer inside the bound leaves a report that states the reason; nothing here ends the start.
    pub(crate) fn read(&self, host: &Host, dir: &Path, serial: &str) {
        let Some(ordinal) = last_start(dir).ok().filter(|ordinal| *ordinal > 0) else {
            told(format_args!(
                "{READING}: the start's own record does not read; check reads {UNREAD}"
            ));
            return;
        };
        let by = Start {
            run: self.run.clone(),
            cycle: self.cycle,
            ordinal,
        };
        let (host, namespace, serial) = (host.clone(), self.namespace.clone(), serial.to_owned());
        let (open, bound) = (Arc::clone(&self.open), self.bound);
        let read = move |settled: &[Settled]| {
            let settled = settled.to_vec();
            let reading = move || match node(&host, &namespace, &serial, open) {
                Ok(mut node) => observed(&mut node, &settled),
                Err(why) => Observed::unread(why),
            };
            within(reading, bound).unwrap_or_else(Observed::unread)
        };
        told_of(&taken(dir, &by, Road::Kernel, read));
    }
}

/// A reading owed through the driver a start's owner attaches: that start's report stands, made through the
/// kernel's node, with something unread. `turn` runs between two looks for a read's completion.
pub(crate) struct Owed {
    dir: PathBuf,
    by: Start,
    pub(crate) turn: Box<dyn Fn()>,
}

/// `owed` returns the reading the owner of the start `by` makes through its driver, or `None` where the report
/// in `dir` is not that start's, was not made through the kernel's node, or leaves nothing unread.
pub(crate) fn owed(dir: &Path, by: &Start) -> Option<Owed> {
    let report = standing(dir).ok().flatten()?;
    let unread = report.by == *by && report.road == Road::Kernel && report.fact(by) == Some(UNREAD);
    unread.then(|| Owed {
        dir: dir.to_path_buf(),
        by: by.clone(),
        turn: Box::new(std::hint::spin_loop),
    })
}

/// The driver a start's owner attached, read one unit a call into a maintenance buffer of the tenure's arena.
struct Driven<'d, D> {
    disk: &'d mut D,
    arena: &'d BufferArena<TestPlatform>,
    turn: &'d dyn Fn(),
}

impl<D: Disk> Medium for Driven<'_, D> {
    /// A read returns once its completion is picked or a quiesce proved the driver's stop, so no command of the
    /// reading is outstanding when the driver passes on. A driver that reports its device lost and proves no
    /// stop holds the call; the start's limit then ends the owner's unit.
    fn read(&mut self, start: u64, into: &mut [u8]) -> Result<usize, String> {
        let len = u32::try_from(into.len()).map_err(|_| "a unit past the driver's range")?;
        let range = DeviceRange::new(start, len).map_err(|error| format!("{error:?}"))?;
        let buffer = (self.arena.acquire(PoolKind::Maintenance))
            .map_err(|_| "no maintenance buffer is free")?;
        let memory = buffer.range(len).map_err(|error| format!("{error:?}"))?;
        let token = CommandToken::from_raw(0);
        // SAFETY: `memory` is a prefix of `buffer`, an arena buffer this call holds until it returns, so it
        // stays mapped, and no reference to its bytes is formed until the completion is picked or a stop is
        // proven below. `range` and `memory` are both `len` bytes, one unit. The reading runs ahead of the
        // cache's first command and one read at a time, so no other token is outstanding on this driver, and
        // the command has ended before this function returns the driver to its caller.
        let submitted = unsafe { self.disk.submit_read(token, range, memory) };
        if let Err(refusal) = submitted {
            return Err(format!("the driver refused the read: {:?}", refusal.reason));
        }
        let mut picked = Vec::with_capacity(1);
        let status = loop {
            let mut sink = CompletionSink::new(&mut picked, 1);
            self.disk.pick_completions(&mut sink);
            if let Some(completion) = picked.pop() {
                break completion.status;
            }
            if self.disk.lost() && self.disk.quiesce() == QuiesceStatus::Stopped {
                return Err("the driver lost its device under the read".to_owned());
            }
            (self.turn)();
        };
        let read = match status.classify(len) {
            Classification::Success => into.len(),
            Classification::Short { transferred } => (transferred as usize).min(into.len()),
            Classification::Failed => {
                return Err(format!("the device failed the read: {status:?}"));
            }
        };
        into[..read].copy_from_slice(&buffer.bytes()[..read]);
        Ok(read)
    }
}

/// The gated owner's adapter for a tenure that owes a reading. It reads through the first driver its inner
/// adapter hands out, ahead of handing that driver to the cache, and gives every driver on and back unchanged.
pub(crate) struct Attached<'a, W> {
    inner: W,
    owed: Option<Owed>,
    arena: &'a BufferArena<TestPlatform>,
}

impl<'a, W> Attached<'a, W> {
    pub(crate) fn new(inner: W, owed: Owed, arena: &'a BufferArena<TestPlatform>) -> Self {
        Self {
            inner,
            owed: Some(owed),
            arena,
        }
    }
}

impl<'a, R: CellRig<'a>, W: Inside<'a, R>> Inside<'a, R> for Attached<'a, W> {
    type Inner = W::Inner;

    fn limits(&self) -> ReservationLimits {
        self.inner.limits()
    }

    fn issued(&self, rig: &R, caller: Pair) -> Pair {
        self.inner.issued(rig, caller)
    }

    fn binds(&self, rig: &R, local: &FreshRecords<'_>) -> Result<(), String> {
        self.inner.binds(rig, local)
    }

    fn unproven(&self, rig: &R) -> bool {
        self.inner.unproven(rig)
    }

    fn wrap(&mut self, capped: R::Disk, pair: Pair) -> Capped<Self::Inner> {
        let mut capped = self.inner.wrap(capped, pair);
        if let Some(owed) = self.owed.take() {
            let read = |settled: &[Settled]| {
                let mut driven = Driven {
                    disk: &mut capped,
                    arena: self.arena,
                    turn: &*owed.turn,
                };
                observed(&mut driven, settled)
            };
            told_of(&taken(&owed.dir, &owed.by, Road::Attach, read));
        }
        capped
    }

    fn unwrap(&mut self, disk: Capped<Self::Inner>) -> R::Disk {
        self.inner.unwrap(disk)
    }
}
