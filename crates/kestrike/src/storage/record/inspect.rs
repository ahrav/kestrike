//! A read-only scan of an image for current-format records, reporting what
//! each candidate's bytes claim and which verification step they fail.
//!
//! - Every read lies inside the caller's window `[start, end)`, which
//!   [`Window::new`] accepts only within the image length `len` the caller
//!   states: `0 <= start <= end <= len`. Offset arithmetic is
//!   checked, so a header whose lengths reach past the window is reported
//!   truncated and its bytes past the window are never read.
//! - The scan reads through [`Image`], whose only operation on the image's
//!   bytes is a read, so it leaves them unchanged.
//! - STATED-AHEAD: the scan tells the image which bytes it reads next
//!   ([`Image::ahead`]), [`STATED`] bytes a statement, until its statements
//!   end [`AHEAD`] bytes or more past the unit it stands on or at the
//!   window's end. Each statement lies inside the window and begins where the
//!   one before it ended, so the scan states each byte once, ahead of its
//!   read of it. A statement moves no finding and no count of the report: the
//!   scan makes the same reads whatever the image does with a statement, and
//!   where a device read that a statement started fails, the scan's own read
//!   of those bytes is made all the same and returns the error. The digest of
//!   a file image states its reads by the same rule ([`state`]).
//! - A candidate is a unit-aligned offset whose bytes start with the record
//!   magic. The scan verifies its header against the header's own lengths,
//!   recorded identity and extent index, compares the stored payload offset
//!   with the start `extent_span` gives that index, then
//!   verifies each chunk against the header's table. The read predicate
//!   compares a header against an index entry and a reader's session and runs
//!   on a volume read alone, so a volume read can refuse a record the scan
//!   reports valid.
//! - Each candidate verifies under the chunk length its own header states,
//!   which the header crc covers. A volume holds records of more than one
//!   chunk length: its objects under the volume's configured length, and the
//!   checkpoint units and delta blocks of its metadata area under one I/O
//!   unit. A stated length that is zero or no multiple of the I/O unit is no
//!   chunk length of a record. Its candidate is checked under one I/O unit
//!   and fails: at the chunk parameters, which name the stated length, or at
//!   an earlier check.
//! - A finding is an observation of bytes. A record that verifies is
//!   reported valid with the identity it names; whether it is live or
//!   recoverable needs the recovery owner's separate authority.

use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;

use super::super::geometry::extent_span;
use super::super::layout::IO_UNIT;
use super::super::recovery::{ROOT_AREA, Roots, checkpoint, delta, roots};
use super::crc32c::Crc32c;
use super::header::{CHUNK_LEN, EXTENT_INDEX, OFFSET};
use super::header::{
    HEADER_MAGIC, HEADER_VERSION, HeaderMismatch, RecordIdentity, claim_header, claimed_lengths,
};
use super::layout::{CHUNK_TABLE, RecordConfig, ValidRecordConfig};
use crate::bind::RELEASE_SCOPE;

const UNIT: u64 = IO_UNIT as u64;

/// The bytes of one statement to the image, 128 KiB. For one statement the
/// kernel starts reads of no more than the larger of the file's readahead
/// window and its device's largest request, and leaves the rest of a longer
/// statement unread; 128 KiB is the readahead window of a block device whose
/// host set none.
const STATED: u64 = 128 << 10;

/// How far past the place it stands on a reader's statements end at the
/// least, 4 MiB. On a device that answers slower than the reader takes the
/// bytes, the statements hold `AHEAD / STATED` of the device's reads in
/// flight, 32.
const AHEAD: u64 = 4 << 20;

/// Bytes the scan reads by offset.
pub trait Image {
    /// Fills `buf` with the image's bytes at `offset`; the caller keeps
    /// `offset + buf.len()` within the image.
    ///
    /// # Errors
    ///
    /// The I/O error that stopped the read.
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()>;

    /// Takes the scan's statement that it reads `len` bytes at `offset`
    /// soon, inside the image. An image may start reading them; it reports
    /// nothing, and what it does changes no later read's bytes or error. The
    /// provided body does nothing.
    fn ahead(&self, _offset: u64, _len: u64) {}
}

impl Image for [u8] {
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        let bytes = usize::try_from(offset)
            .ok()
            .and_then(|start| self.get(start..start.checked_add(buf.len())?))
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        buf.copy_from_slice(bytes);
        Ok(())
    }
}

impl Image for std::fs::File {
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        FileExt::read_exact_at(self, buf, offset)
    }

    /// Asks the kernel to start reading the bytes into the page cache
    /// (`POSIX_FADV_WILLNEED`), which returns once the device reads are
    /// queued. A refused request, as on a file with no page cache, is
    /// dropped: the scan's own read of the bytes follows either way.
    fn ahead(&self, offset: u64, len: u64) {
        let (Ok(offset), Ok(len)) = (libc::off_t::try_from(offset), libc::off_t::try_from(len))
        else {
            return;
        };
        // SAFETY: the borrow keeps the descriptor open through the call, which
        // takes integers alone and reads and writes no memory of the process.
        let _ = unsafe {
            libc::posix_fadvise(self.as_raw_fd(), offset, len, libc::POSIX_FADV_WILLNEED)
        };
    }
}

/// The part of an image a scan may read: `[start, end)` within `len` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    start: u64,
    end: u64,
}

/// Why a window does not lie within its image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowError {
    pub start: u64,
    pub end: u64,
    pub len: u64,
}

impl Window {
    /// Accepts `[start, end)` when `start <= end <= len`.
    ///
    /// # Errors
    ///
    /// [`WindowError`] naming the three bounds otherwise.
    pub fn new(start: u64, end: u64, len: u64) -> Result<Self, WindowError> {
        if start <= end && end <= len {
            Ok(Self { start, end })
        } else {
            Err(WindowError { start, end, len })
        }
    }
}

/// What a candidate's verification established.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The header and every chunk verified.
    Valid,
    /// A header check failed; `Truncated` here means the window ends inside the header.
    Header(HeaderMismatch),
    /// The verified header's record ends at `end`, past the window.
    Truncated { end: u64 },
    /// Chunk `index` holds bytes whose crc32c differs from the header's table.
    Chunk {
        index: u32,
        /// The image offset of the chunk's first byte.
        start: u64,
        /// The image offset one past the chunk's last byte.
        end: u64,
        stored: u32,
        computed: u32,
    },
}

/// One candidate record: its offset, the facts its header bytes claim and
/// the first verification step its bytes failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub offset: u64,
    pub verdict: Verdict,
    /// The identity a verified header names.
    pub identity: Option<RecordIdentity>,
    /// The metadata and body lengths the fixed fields claim, when the window holds them.
    pub lengths: Option<(u32, u32)>,
    /// The chunk length the fixed fields state, when the window holds them.
    pub chunk_len: Option<u32>,
    /// The record's bytes from header start to its last payload byte, once its header verified.
    pub record_len: Option<u64>,
    /// The header crc32c a verified header stores.
    pub header_crc: Option<u32>,
    /// The chunk-table crc32c of each chunk checked, in order, ending at the first mismatch.
    pub chunk_crcs: Vec<u32>,
}

/// A scan's totals over its window; each finding goes to the scan's sink.
///
/// The crate alone sets the totals, so a report a caller holds keeps `valid <= candidates`:
///
/// ```compile_fail,E0616
/// use kestrike::storage::{Crc32c, Window, inspect};
/// let image: &[u8] = &[];
/// let window = Window::new(0, 0, 0).unwrap();
/// let mut report = inspect(image, window, Crc32c::detect(), |_| Ok(())).unwrap();
/// report.valid = 1;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub(crate) window: Window,
    /// Unit-aligned offsets the scan examined.
    pub(crate) units: u64,
    /// Candidates the scan passed to its sink.
    pub(crate) candidates: u64,
    /// Candidates whose verdict is [`Verdict::Valid`].
    pub(crate) valid: u64,
    /// `Some` when the scan read the root area.
    pub(crate) roots: Option<Roots>,
}

impl Report {
    /// Whether every candidate verified.
    pub fn verified(&self) -> bool {
        self.valid == self.candidates
    }

    /// Whether the scan found a candidate, every candidate verified and, where the scan read the root slots, one
    /// of them holds a whole block.
    pub fn whole(&self) -> bool {
        self.candidates > 0 && self.verified() && self.roots.is_none_or(|roots| roots.whole())
    }
}

/// Calls `sink` with each candidate's finding in offset order, before
/// reading the next unit.
///
/// A candidate whose bytes verify advances the scan past the record's
/// units; any other candidate advances it by one unit, so a damaged record
/// cannot hide a later one.
///
/// # Errors
///
/// The scan returns the first read or `sink` error; `sink` has received
/// every preceding finding.
pub fn inspect<I: Image + ?Sized>(
    image: &I,
    window: Window,
    crc: Crc32c,
    mut sink: impl FnMut(Finding) -> io::Result<()>,
) -> io::Result<Report> {
    let mut report = Report {
        window,
        units: 0,
        candidates: 0,
        valid: 0,
        roots: None,
    };
    let Some(mut offset) = window.start.checked_next_multiple_of(UNIT) else {
        return Ok(report);
    };
    let mut stated = offset;
    while offset < window.end {
        stated = state(image, window.end, offset, stated);
        report.units += 1;
        let room = window.end - offset;
        let mut fixed = vec![0; CHUNK_TABLE.min(room as usize)];
        image.read_into(&mut fixed, offset)?;
        if fixed.get(..8) != Some(&HEADER_MAGIC.to_le_bytes()[..]) {
            let Some(next) = offset.checked_add(UNIT) else {
                break;
            };
            offset = next;
            continue;
        }
        let finding = candidate(image, offset, room, fixed, crc)?;
        let advance = match (finding.verdict, finding.record_len) {
            (Verdict::Valid, Some(len)) => len.div_ceil(UNIT) * UNIT,
            _ => UNIT,
        };
        report.candidates += 1;
        report.valid += u64::from(finding.verdict == Verdict::Valid);
        sink(finding)?;
        let Some(next) = offset.checked_add(advance) else {
            break;
        };
        offset = next;
    }
    if window.start == 0 && window.end >= ROOT_AREA as u64 {
        let mut area = [0; ROOT_AREA];
        image.read_into(&mut area, 0)?;
        report.roots = Some(roots(crc, &area));
    }
    Ok(report)
}

/// States to `image` what a reader at `offset` reads next of the bytes below
/// `end` (STATED-AHEAD): statements of [`STATED`] bytes from `stated`, where
/// the reader's statements ended, until they end [`AHEAD`] bytes or more past
/// `offset` or at `end`, the last one cut there. Returns where they end now.
/// A reader that stands past `stated` states from `offset` on.
pub(super) fn state<I: Image + ?Sized>(image: &I, end: u64, offset: u64, stated: u64) -> u64 {
    let mut stated = stated.max(offset);
    while stated < end && stated - offset < AHEAD {
        let len = STATED.min(end - stated);
        image.ahead(stated, len);
        stated += len;
    }
    stated
}

/// The chunk length the fixed fields at the start of `fixed` state, or `None`
/// when `fixed` ends before the fixed fields.
fn stated_chunk_len(fixed: &[u8]) -> Option<u32> {
    let field = fixed.get(..CHUNK_TABLE)?[CHUNK_LEN..].first_chunk::<4>()?;
    Some(u32::from_le_bytes(*field))
}

/// The configuration a candidate that states `stated` verifies under: the
/// stated chunk length where it is a chunk length of a record, else one I/O
/// unit.
fn stated_config(stated: Option<u32>) -> ValidRecordConfig {
    let admitted = |chunk_len| RecordConfig { chunk_len }.validate().ok();
    stated
        .and_then(admitted)
        .or_else(|| admitted(IO_UNIT as u32))
        .expect("one I/O unit is a chunk length of a record")
}

/// Verifies the candidate at `offset`, whose first bytes `header` holds and
/// after which the window has `room` bytes.
fn candidate<I: Image + ?Sized>(
    image: &I,
    offset: u64,
    room: u64,
    mut header: Vec<u8>,
    crc: Crc32c,
) -> io::Result<Finding> {
    let lengths = claimed_lengths(&header);
    let chunk_len = stated_chunk_len(&header);
    let config = &stated_config(chunk_len);
    let mut finding = Finding {
        offset,
        verdict: Verdict::Valid,
        identity: None,
        lengths,
        chunk_len,
        record_len: None,
        header_crc: None,
        chunk_crcs: Vec::new(),
    };
    // The finding and its header verdict use the same fixed-field bytes from the first read.
    let mut claim = claim_header(crc, config, &header);
    if let Err(HeaderMismatch::Truncated { needed, .. }) = claim {
        let len = (needed as u64).min(room) as usize;
        if header.len() == CHUNK_TABLE && len > CHUNK_TABLE {
            header.resize(len, 0);
            image.read_into(&mut header[CHUNK_TABLE..], offset + CHUNK_TABLE as u64)?;
            claim = claim_header(crc, config, &header);
        }
    }
    let claimed = match claim {
        Ok(claimed) => claimed,
        Err(mismatch) => {
            finding.verdict = Verdict::Header(mismatch);
            return Ok(finding);
        }
    };
    let layout = claimed.layout;
    finding.identity = Some(claimed.identity);
    finding.header_crc = Some(claimed.header_crc);
    finding.record_len = Some(layout.record_len());
    if let Some(mismatch) = misplaced(&header) {
        finding.verdict = Verdict::Header(mismatch);
        return Ok(finding);
    }
    if layout.record_len() > room {
        finding.verdict = Verdict::Truncated {
            end: offset.saturating_add(layout.record_len()),
        };
        return Ok(finding);
    }
    let payload = offset + layout.header_bytes() as u64;
    // A claimed layout's payload is one extent's coverage, at most
    // `EXTENT_PAYLOAD` bytes, so every chunk fits one read.
    let mut buf = vec![0; layout.payload_len().min(u64::from(layout.chunk_len())) as usize];
    for index in 0..layout.chunk_count() {
        let range = layout.chunks(index, index + 1);
        let chunk = &mut buf[..(range.end - range.start) as usize];
        image.read_into(chunk, payload + range.start)?;
        let (stored, computed) = (claimed.verified.chunk_crc(index), crc.checksum(chunk));
        finding.chunk_crcs.push(stored);
        if stored != computed {
            finding.verdict = Verdict::Chunk {
                index,
                start: payload + range.start,
                end: payload + range.end,
                stored,
                computed,
            };
            return Ok(finding);
        }
    }
    Ok(finding)
}

/// `misplaced` returns `Offset` when the stored payload offset differs from the `extent_span` start for the
/// recorded extent index. `header` has passed `claim_header`, which bounds the index by the lengths' extent
/// count.
fn misplaced(header: &[u8]) -> Option<HeaderMismatch> {
    let fields = || {
        let (metadata_len, body_len) = claimed_lengths(header)?;
        let index = u32::from_le_bytes(*header[EXTENT_INDEX..].first_chunk()?);
        let found = u64::from_le_bytes(*header[OFFSET..].first_chunk()?);
        Some((u64::from(metadata_len) + u64::from(body_len), index, found))
    };
    let Some((len, index, found)) = fields() else {
        return Some(HeaderMismatch::Truncated {
            len: header.len(),
            needed: CHUNK_TABLE,
        });
    };
    let (expected, _) = extent_span(len, u64::from(index));
    (found != expected).then_some(HeaderMismatch::Offset { expected, found })
}

/// The authority the report's findings carry, printed with every report.
pub(super) const AUTHORITY: &str = "findings are observations of these bytes; a valid record has no live or \
recoverable status, which only the recovery owner's separate authority grants";

pub(super) const UNSEEN: &str = "the scan reads headers at unit boundaries and no index, and steps over \
the units of a record that reads valid: a record whose first unit lost its header is not found; a write \
that landed wrong leaves no header at its place, or a whole older record that reads valid; a valid record \
can be one the cache replaced or freed; a valid record was checked under the chunk length its line prints, \
and a volume read holds an object to the volume's own length; hold this report against an earlier one of \
the volume at rest";

pub(super) const FAILED: &str = "a record the cache freed keeps its bytes until its units are written \
again, so it can fail behind a fill that ended early; the scan cannot tell it from a damaged record in \
service; a volume read checks every record it serves; a line with `header version` is of a record under \
another header version than this inspector reads, as another build's format writes it: the scan checked \
none of that record's bytes, so it shows no damage there and rules none out, and an inspector's --version \
prints the version it reads behind family=RecordHeader";

fn kind(key: &[u8; 32]) -> &'static str {
    let shaped = key[8..12] != [0; 4] && key[12..].iter().all(|&byte| byte == 0);
    let named =
        |prefixes: &[[u8; 8]; 2]| shaped && prefixes.iter().any(|prefix| key.starts_with(prefix));
    if named(&checkpoint::KEY_PREFIXES) {
        "checkpoint-unit"
    } else if named(&delta::KEY_PREFIXES) {
        "delta-block"
    } else {
        "object"
    }
}

impl std::fmt::Display for Verdict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use HeaderMismatch as H;
        let mismatch = match *self {
            Self::Valid => return f.write_str("valid"),
            Self::Truncated { end } => return write!(f, "failed truncated record-end {end}"),
            Self::Chunk {
                index,
                start,
                end,
                stored,
                computed,
            } => {
                return write!(
                    f,
                    "failed chunk {index} bytes [{start}, {end}) stored-crc {stored:08x} computed-crc {computed:08x}"
                );
            }
            Self::Header(mismatch) => mismatch,
        };
        f.write_str("failed header ")?;
        match mismatch {
            H::Truncated { len, needed } => write!(f, "truncated len {len} needed {needed}"),
            H::Magic { found } => write!(f, "magic found {found:016x}"),
            H::Version { found } => write!(f, "version expected {HEADER_VERSION} found {found}"),
            H::Lengths {
                metadata_len,
                body_len,
            } => write!(f, "lengths metadata-len {metadata_len} body-len {body_len}"),
            H::ExtentLength { expected, found } => {
                write!(f, "extent-length expected {expected} found {found}")
            }
            H::ChunkParameters {
                chunk_len,
                chunk_count,
            } => write!(
                f,
                "chunk-parameters chunk-len {chunk_len} chunk-count {chunk_count}"
            ),
            H::HeaderCrc { stored, computed } => {
                write!(
                    f,
                    "header-crc stored-crc {stored:08x} computed-crc {computed:08x}"
                )
            }
            H::Key => f.write_str("key"),
            H::Allocation { expected, found } => {
                write!(f, "allocation expected {expected} found {found}")
            }
            H::Session { expected, found } => {
                write!(f, "session expected {expected} found {found}")
            }
            H::CacheVersion { expected, found } => {
                write!(f, "cache-version expected {expected} found {found}")
            }
            H::ForeignSession { found, reader } => {
                write!(f, "foreign-session found {found} reader {reader}")
            }
            H::ExtentIndex { expected, found } => {
                write!(f, "extent-index expected {expected} found {found}")
            }
            H::Offset { expected, found } => write!(f, "offset expected {expected} found {found}"),
            H::ContextCrc { stored, computed } => {
                write!(
                    f,
                    "context-crc stored-crc {stored:08x} computed-crc {computed:08x}"
                )
            }
        }
    }
}

impl std::fmt::Display for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "record at {}", self.offset)?;
        if let Some((metadata, body)) = self.lengths {
            write!(f, " metadata {metadata} body {body}")?;
        }
        if let Some(chunk_len) = self.chunk_len {
            write!(f, " chunk-len {chunk_len}")?;
        }
        if let Some(len) = self.record_len {
            write!(f, " len {len}")?;
        }
        if let Some(identity) = self.identity {
            write!(f, " kind {} key ", kind(&identity.key))?;
            for byte in identity.key {
                write!(f, "{byte:02x}")?;
            }
            write!(
                f,
                " slot {} incarnation {} session {} version {}",
                identity.allocation >> 32,
                identity.allocation & u64::from(u32::MAX),
                identity.session,
                identity.version
            )?;
        }
        if let Some(crc) = self.header_crc {
            write!(f, " header-crc {crc:08x}")?;
        }
        f.write_str(" chunk-crcs [")?;
        for (index, crc) in self.chunk_crcs.iter().enumerate() {
            let gap = if index == 0 { "" } else { " " };
            write!(f, "{gap}{crc:08x}")?;
        }
        f.write_str("]")?;
        write!(f, " {}", self.verdict)
    }
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            f,
            "scanned [{}, {}) read-only: {} units, {} records found, {} valid, {} failed",
            self.window.start,
            self.window.end,
            self.units,
            self.candidates,
            self.valid,
            self.candidates - self.valid,
        )?;
        match self.roots {
            Some(roots) => writeln!(f, "roots: {roots}")?,
            None => writeln!(
                f,
                "roots: not read: the window leaves out bytes of [0, {ROOT_AREA})"
            )?,
        }
        writeln!(f, "unseen: {UNSEEN}")?;
        if self.valid < self.candidates {
            writeln!(f, "failed: {FAILED}")?;
        }
        writeln!(f, "authority: {AUTHORITY}")?;
        write!(f, "mapper: {RELEASE_SCOPE}")
    }
}
