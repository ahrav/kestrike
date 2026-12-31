//! A root-run inspector records which executable maps the bounded-clock segment. [`Writer`] checks the recorded digest against [`AUDITED_WRITERS`] at admission and rechecks the recorded process through `/proc` at each sample.
//!
//! The segment reader relies on every CPU observing the odd generation store before the body stores and the body stores before the even generation store. Only then do two equal even generations validate the intervening body. x86-64 preserves this order for ordinary stores to write-back memory. On AArch64, an audited writer orders the odd store before the body with a barrier and publishes the even generation with a release store. [`AUDITED_WRITERS`] identifies audited executables by SHA-256; [`WriterRecord`] binds a process to its executable digest and mapped segment file.
//!
//! [`Writer::ordered`] admits a process when every clause below holds. It checks the clauses in this order and reports the first that fails:
//! - the record's file is a regular file, its owner is the record owner (root in production), and its mode grants write access to the owner alone;
//! - the record is one line in the form [`WriterRecord`] states, and its boot id equals the running kernel's;
//! - the record's device and inode numbers equal those of the segment file the reader holds open, that file's owner is the record's effective user, and its mode grants write access to the owner alone;
//! - `/proc/<pid>/stat` opens, its state field is neither `Z` nor `X`, and its start time equals the record's;
//! - the record's digest matches the `sha256` field of an entry in [`AUDITED_WRITERS`].
//!
//! The digest is checked last, so [`ClockWriter::Unaudited`] names a living process whose record passes every other clause. Admission keeps the descriptor of the process's `stat` file open. The kernel binds that descriptor to the process: a read through it fails once the process is reaped, whichever process holds the number afterwards, and returns state `Z` or `X` between the process's exit and its reaping. Each later call of [`Writer::ordered`] reads the state and the start time through that descriptor and the segment file's owner and mode through the segment's descriptor, and compares the device and inode numbers of the file at the record's path with those of the record it admitted. A call whose check fails closes the `stat` descriptor. While no process is admitted, [`Writer::ordered`] reads the record at most once in [`RECORD_SPACING_NS`] of the monotonic clock and calls [`Facts::reopen`] before each such read.
//!
//! The kernel prints the start time of a `stat` line in the time namespace of the reading process. The start-time clause therefore requires the inspector that writes a record and the reader that checks it to run in the daemon's time namespace. A process that replaces its executable keeps its process id and its start time, so a call site that replaces the executable disqualifies it in the audit.
//!
//! [`Writer`] requires the admitted process to be the segment's only writer. If two writers start from the same even generation, one can publish the next even generation while the other still updates the body. A reader can then observe equal even generations around a body containing parts of both updates.

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::super::os::{clock_ticks, read_at};

/// The audit verifies the writer's machine instructions in order: odd generation store, barrier ordering that store before every body store, body stores, then a release store of the even generation. A call or non-temporal store between the generation stores disqualifies the executable, as does a call site that starts a thread or process or replaces the executable. The audit also verifies single-threaded writing, initialization of a fresh segment, restart with an existing segment, generation rollover that skips zero, and segment layout. An entry also requires that the writer takes an exclusive `flock` on the segment file before its first read or write of the segment and holds it until the process ends, and that the executable is statically linked with no interpreter and no dynamic section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditedWriter {
    /// 64 lowercase hexadecimal digits; a constant assertion rejects an entry in another form.
    pub sha256: &'static str,
    pub version: &'static str,
    pub commit: &'static str,
}

/// On AArch64, the reader requires the writer's executable digest to match an `AUDITED_WRITERS` entry's `sha256` before trusting a reading.
pub const AUDITED_WRITERS: &[AuditedWriter] = &[AuditedWriter {
    sha256: "1bfd26ab3d8e509336e78ceca26ac4d777a1183c36f4a05573a983e81795af4b",
    version: "2.0.3",
    commit: "75b754b234c7001021300a3ee10876e98cdfbc71",
}];

const _: () = assert!(
    digests_well_formed(AUDITED_WRITERS),
    "each entry's digest is 64 lowercase hexadecimal digits"
);

const fn digests_well_formed(entries: &[AuditedWriter]) -> bool {
    let mut entry = 0;
    while entry < entries.len() {
        let digest = entries[entry].sha256.as_bytes();
        if digest.len() != DIGEST_LEN {
            return false;
        }
        let mut at = 0;
        while at < DIGEST_LEN {
            if !is_lower_hex(digest[at]) {
                return false;
            }
            at += 1;
        }
        entry += 1;
    }
    true
}

const fn is_lower_hex(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'a'..=b'f')
}

const DIGEST_LEN: usize = 64;
const BOOT_LEN: usize = 36;
/// A record line occupies at most 235 bytes, including the line feed: `pid` and `euid` take up to 10 digits each; `start`, `dev`, and `ino` take up to 20 each. The reader rejects a read that fills the buffer.
pub(crate) const RECORD_MAX: usize = 256;
/// The reader rejects a `stat` read that fills the buffer.
pub(crate) const STAT_MAX: usize = 1024;
/// While no process is admitted, two reads of the record are at least this far apart on the monotonic clock.
pub(crate) const RECORD_SPACING_NS: u64 = 100_000_000;

/// `kestrike-inspect clock-writer` prints this record of one running clock daemon and [`Writer`] reads it.
///
/// [`parse`](Self::parse) accepts exactly `clock-writer boot=<boot id> pid=<n> euid=<n> start=<n> dev=<n> ino=<n> sha256=<digest>` followed by one line feed. Each `n` is `0` or a nonzero decimal digit followed by decimal digits. The boot id uses the kernel's 36-byte form; the digest consists of 64 lowercase hexadecimal digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriterRecord {
    /// The kernel's id of the boot in which the record was written, as `/proc/sys/kernel/random/boot_id` prints it.
    pub boot: [u8; BOOT_LEN],
    pub pid: u32,
    pub euid: u32,
    /// Field 22 of the process's `stat` line, as the recording process's time namespace shows it.
    pub start: u64,
    pub dev: u64,
    pub ino: u64,
    /// The SHA-256 of the process's running executable, read through `/proc/<pid>/exe`, in lowercase hexadecimal.
    pub sha256: [u8; DIGEST_LEN],
}

/// `count` accepts ASCII decimal integers that fit in `u64`; only `0` may start with zero.
fn count(text: &[u8]) -> Option<u64> {
    let canonical = match text {
        [b'0'] => true,
        [b'1'..=b'9', rest @ ..] => rest.iter().all(u8::is_ascii_digit),
        _ => false,
    };
    if !canonical {
        return None;
    }
    text.iter().try_fold(0_u64, |sum, digit| {
        sum.checked_mul(10)?.checked_add(u64::from(digit - b'0'))
    })
}

/// `member` matches `line` as `name` followed by a value, an ASCII space, and a remainder. It returns `(value, remainder)`; the first space after `name` ends the value.
fn member<'l>(line: &'l [u8], name: &[u8]) -> Option<(&'l [u8], &'l [u8])> {
    let rest = line.strip_prefix(name)?;
    let end = rest.iter().position(|byte| *byte == b' ')?;
    Some((&rest[..end], &rest[end + 1..]))
}

impl WriterRecord {
    pub fn parse(line: &[u8]) -> Option<Self> {
        let rest = line.strip_prefix(b"clock-writer ")?;
        let (boot, rest) = member(rest, b"boot=")?;
        let (pid, rest) = member(rest, b"pid=")?;
        let (euid, rest) = member(rest, b"euid=")?;
        let (start, rest) = member(rest, b"start=")?;
        let (dev, rest) = member(rest, b"dev=")?;
        let (ino, rest) = member(rest, b"ino=")?;
        let sha256 = rest.strip_prefix(b"sha256=")?.strip_suffix(b"\n")?;
        let hyphens = [8, 13, 18, 23];
        let boot: [u8; BOOT_LEN] = boot.try_into().ok()?;
        let boot_formed = boot.iter().enumerate().all(|(at, byte)| {
            if hyphens.contains(&at) {
                *byte == b'-'
            } else {
                is_lower_hex(*byte)
            }
        });
        let sha256: [u8; DIGEST_LEN] = sha256.try_into().ok()?;
        if !boot_formed || !sha256.iter().all(|byte| is_lower_hex(*byte)) {
            return None;
        }
        let pid = u32::try_from(count(pid)?).ok().filter(|pid| *pid > 0)?;
        Some(Self {
            boot,
            pid,
            euid: u32::try_from(count(euid)?).ok()?,
            start: count(start)?,
            dev: count(dev)?,
            ino: count(ino)?,
            sha256,
        })
    }
}

/// `fmt` writes the record's fields on one line and escapes each byte of `boot` and `sha256` outside printable ASCII.
impl fmt::Display for WriterRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "clock-writer boot={} pid={} euid={} start={} dev={} ino={} sha256={}",
            self.boot.escape_ascii(),
            self.pid,
            self.euid,
            self.start,
            self.dev,
            self.ino,
            self.sha256.escape_ascii(),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordRefusal {
    Owner,
    Malformed,
    Boot,
    Segment,
    SegmentOwner,
    Process,
}

impl RecordRefusal {
    const fn word(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Malformed => "malformed",
            Self::Boot => "boot",
            Self::Segment => "segment",
            Self::SegmentOwner => "segment-owner",
            Self::Process => "process",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockWriter {
    Target,
    Admitted,
    NoRecord,
    RecordRefused(RecordRefusal),
    Unseen,
    Unaudited,
    Gone,
}

impl fmt::Display for ClockWriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Target => f.write_str("target"),
            Self::Admitted => f.write_str("admitted"),
            Self::NoRecord => f.write_str("no-record"),
            Self::RecordRefused(refusal) => write!(f, "record-refused:{}", refusal.word()),
            Self::Unseen => f.write_str("unseen"),
            Self::Unaudited => f.write_str("unaudited"),
            Self::Gone => f.write_str("gone"),
        }
    }
}

impl ClockWriter {
    /// The member that ends a reading's line with this word: one space and `writer=<word>`, or nothing for
    /// [`Self::Target`], the word of a reader that rests on no record. The third line of
    /// `kestrike-inspect clock-probe` and the reading's line of an owner's `clock-reading` both end with it.
    pub fn member(self) -> String {
        match self {
            Self::Target => String::new(),
            writer => format!(" writer={writer}"),
        }
    }
}

pub fn living_start(line: &[u8]) -> Option<u64> {
    let line = line.strip_suffix(b"\n")?;
    let close = line.iter().rposition(|byte| *byte == b')')?;
    let mut fields = line[close + 1..].split(|byte| *byte == b' ');
    if fields.next() != Some(&[][..]) {
        return None;
    }
    let &[state] = fields.next()? else {
        return None;
    };
    let start = count(fields.nth(18)?)?;
    (state != b'Z' && state != b'X').then_some(start)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileOwner {
    pub(crate) uid: u32,
    pub(crate) mode: u32,
    pub(crate) regular: bool,
}

impl FileOwner {
    fn sole_writer(&self, uid: u32) -> bool {
        self.regular && self.uid == uid && self.mode & 0o022 == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SegmentFile {
    pub(crate) dev: u64,
    pub(crate) ino: u64,
    pub(crate) owner: FileOwner,
}

/// The device number and the inode number of a file, as its status gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileId {
    pub dev: u64,
    pub ino: u64,
}

pub(crate) trait Facts {
    fn monotonic(&mut self) -> Option<u64>;
    /// Before each admission, a host with input paths refreshes the segment descriptor by device and inode and retries any missing marker descriptor.
    fn reopen(&mut self);
    fn record(
        &mut self,
        bytes: &mut [u8; RECORD_MAX],
    ) -> Option<(FileOwner, FileId, Option<usize>)>;
    fn record_named(&mut self) -> Option<FileId>;
    fn boot(&mut self, bytes: &mut [u8; BOOT_LEN + 1]) -> Option<usize>;
    fn segment(&mut self) -> Option<SegmentFile>;
    fn open(&mut self, pid: u32) -> bool;
    fn stat(&mut self, bytes: &mut [u8; STAT_MAX]) -> Option<usize>;
    fn close(&mut self);
}

#[derive(Debug, Clone, Copy)]
struct Admitted {
    start: u64,
    euid: u32,
    record: FileId,
}

pub(crate) struct Writer {
    owner: u32,
    audited: Vec<[u8; DIGEST_LEN]>,
    admitted: Option<Admitted>,
    standing: ClockWriter,
    read_at: Option<u64>,
    /// `seen` holds `record.sha256` if the latest `admit` call parsed a writer record, and `None` otherwise.
    seen: Option<[u8; DIGEST_LEN]>,
}

fn living(facts: &mut impl Facts) -> Option<u64> {
    let mut line = [0; STAT_MAX];
    let len = facts.stat(&mut line).filter(|len| *len < STAT_MAX)?;
    living_start(&line[..len])
}

impl Writer {
    pub(crate) fn new(owner: u32, audited: impl IntoIterator<Item = [u8; DIGEST_LEN]>) -> Self {
        Self {
            owner,
            audited: audited.into_iter().collect(),
            admitted: None,
            standing: ClockWriter::NoRecord,
            read_at: None,
            seen: None,
        }
    }

    /// `seen()` returns the `sha256` value that `admit` stores as soon as parsing succeeds.
    pub(crate) fn seen(&self) -> Option<[u8; DIGEST_LEN]> {
        self.seen
    }

    pub(crate) fn production() -> Self {
        let digests = AUDITED_WRITERS
            .iter()
            .filter_map(|entry| entry.sha256.as_bytes().try_into().ok());
        Self::new(0, digests)
    }

    pub(crate) fn standing(&self) -> ClockWriter {
        self.standing
    }

    pub(crate) fn admits_none(&self) -> bool {
        self.audited.is_empty()
    }

    pub(crate) fn ordered(&mut self, facts: &mut impl Facts) -> bool {
        if let Some(admitted) = self.admitted {
            let Err(standing) = Self::held(facts, admitted) else {
                return true;
            };
            facts.close();
            self.admitted = None;
            self.seen = None;
            self.standing = standing;
            self.read_at = facts.monotonic().or(self.read_at);
            return false;
        }
        let Some(now) = facts.monotonic() else {
            return false;
        };
        if self
            .read_at
            .is_some_and(|at| now.saturating_sub(at) < RECORD_SPACING_NS)
        {
            return false;
        }
        self.read_at = Some(now);
        facts.reopen();
        match self.admit(facts) {
            Ok(admitted) => {
                self.admitted = Some(admitted);
                self.standing = ClockWriter::Admitted;
                true
            }
            Err(standing) => {
                facts.close();
                self.standing = standing;
                false
            }
        }
    }

    fn held(facts: &mut impl Facts, admitted: Admitted) -> Result<(), ClockWriter> {
        if living(facts) != Some(admitted.start) {
            return Err(ClockWriter::Gone);
        }
        if facts.record_named() != Some(admitted.record) {
            return Err(ClockWriter::NoRecord);
        }
        match facts.segment() {
            Some(segment) if segment.owner.sole_writer(admitted.euid) => Ok(()),
            _ => Err(ClockWriter::RecordRefused(RecordRefusal::SegmentOwner)),
        }
    }

    fn admit(&mut self, facts: &mut impl Facts) -> Result<Admitted, ClockWriter> {
        self.seen = None;
        let refused = ClockWriter::RecordRefused;
        let mut bytes = [0; RECORD_MAX];
        let Some((owner, file, len)) = facts.record(&mut bytes) else {
            return Err(ClockWriter::NoRecord);
        };
        if !owner.sole_writer(self.owner) {
            return Err(refused(RecordRefusal::Owner));
        }
        let Some(record) = len
            .filter(|len| *len < RECORD_MAX)
            .and_then(|len| WriterRecord::parse(&bytes[..len]))
        else {
            return Err(refused(RecordRefusal::Malformed));
        };
        self.seen = Some(record.sha256);
        let mut boot = [0; BOOT_LEN + 1];
        if facts.boot(&mut boot) != Some(BOOT_LEN + 1)
            || boot[..BOOT_LEN] != record.boot
            || boot[BOOT_LEN] != b'\n'
        {
            return Err(refused(RecordRefusal::Boot));
        }
        let segment = facts
            .segment()
            .filter(|segment| segment.dev == record.dev && segment.ino == record.ino)
            .ok_or(refused(RecordRefusal::Segment))?;
        if !segment.owner.sole_writer(record.euid) {
            return Err(refused(RecordRefusal::SegmentOwner));
        }
        if !facts.open(record.pid) {
            return Err(ClockWriter::Unseen);
        }
        let start = living(facts).ok_or(ClockWriter::Unseen)?;
        if start != record.start {
            return Err(refused(RecordRefusal::Process));
        }
        if !self.audited.contains(&record.sha256) {
            return Err(ClockWriter::Unaudited);
        }
        Ok(Admitted {
            start: record.start,
            euid: record.euid,
            record: file,
        })
    }
}

fn owner_of(meta: &std::fs::Metadata) -> FileOwner {
    use std::os::unix::fs::MetadataExt;
    FileOwner {
        uid: meta.uid(),
        mode: meta.mode(),
        regular: meta.is_file(),
    }
}

pub(crate) struct LinuxFacts<'h> {
    pub(crate) segment: &'h mut Option<File>,
    pub(crate) marker: &'h mut Option<File>,
    /// `reopen` uses the paths in `(segment, marker)` order.
    pub(crate) paths: Option<&'h (PathBuf, PathBuf)>,
    pub(crate) record: &'h Path,
    pub(crate) process: &'h mut Option<File>,
}

pub(crate) fn file_id(file: &File) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().ok()?;
    Some(FileId {
        dev: meta.dev(),
        ino: meta.ino(),
    })
}

/// `O_NONBLOCK` lets `open_input` open a FIFO for reading even when no writer is present. After `open` and `metadata` succeed, `open_input` accepts regular files and, when `device` is true, character devices. It returns `InvalidInput` for other file types.
pub(crate) fn open_input(path: &Path, flags: i32, device: bool) -> io::Result<File> {
    use std::os::unix::fs::FileTypeExt;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags | libc::O_NONBLOCK)
        .open(path)?;
    let kind = file.metadata()?.file_type();
    if kind.is_file() || (device && kind.is_char_device()) {
        Ok(file)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the file is of another type than its reader takes",
        ))
    }
}

impl Facts for LinuxFacts<'_> {
    fn monotonic(&mut self) -> Option<u64> {
        clock_ticks(libc::CLOCK_MONOTONIC)
    }

    fn reopen(&mut self) {
        let Some((segment, marker)) = self.paths else {
            return;
        };
        // `reopen` retains the held segment descriptor if both opens fail or `file_id(&opened)` returns `None`.
        if let Ok(opened) =
            open_input(segment, libc::O_NOATIME, false).or_else(|_| open_input(segment, 0, false))
            && let Some(named) = file_id(&opened)
            && self.segment.as_ref().and_then(file_id) != Some(named)
        {
            *self.segment = Some(opened);
        }
        if self.marker.is_none() {
            *self.marker = open_input(marker, 0, true).ok();
        }
    }

    fn record(
        &mut self,
        bytes: &mut [u8; RECORD_MAX],
    ) -> Option<(FileOwner, FileId, Option<usize>)> {
        use std::os::unix::fs::MetadataExt;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(self.record)
            .ok()?;
        let meta = file.metadata().ok()?;
        let owner = owner_of(&meta);
        let id = FileId {
            dev: meta.dev(),
            ino: meta.ino(),
        };
        let len = owner.regular.then(|| read_at(&file, bytes, 0)).flatten();
        Some((owner, id, len))
    }

    fn record_named(&mut self) -> Option<FileId> {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::symlink_metadata(self.record).ok()?;
        Some(FileId {
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }

    fn boot(&mut self, bytes: &mut [u8; BOOT_LEN + 1]) -> Option<usize> {
        let file = File::open("/proc/sys/kernel/random/boot_id").ok()?;
        read_at(&file, bytes, 0)
    }

    fn segment(&mut self) -> Option<SegmentFile> {
        use std::os::unix::fs::MetadataExt;
        let meta = self.segment.as_ref()?.metadata().ok()?;
        Some(SegmentFile {
            dev: meta.dev(),
            ino: meta.ino(),
            owner: owner_of(&meta),
        })
    }

    fn open(&mut self, pid: u32) -> bool {
        use std::io::Write;
        use std::os::unix::ffi::OsStrExt;
        let mut path = [0_u8; 32];
        let mut rest = &mut path[..];
        let written = write!(rest, "/proc/{pid}/stat").is_ok();
        let left = rest.len();
        let len = path.len() - left;
        *self.process = written
            .then(|| File::open(std::ffi::OsStr::from_bytes(&path[..len])).ok())
            .flatten();
        self.process.is_some()
    }

    fn stat(&mut self, bytes: &mut [u8; STAT_MAX]) -> Option<usize> {
        read_at(self.process.as_ref()?, bytes, 0)
    }

    fn close(&mut self) {
        *self.process = None;
    }
}
