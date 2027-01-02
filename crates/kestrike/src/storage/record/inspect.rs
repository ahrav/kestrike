//! A read-only scan of an image for current-format records, reporting what
//! each candidate's bytes claim and which verification step they fail.
//!
//! - Every read lies inside the caller's window `[start, end)`, which
//!   [`Window::new`] accepts only within the image length `len` the caller
//!   states: `0 <= start <= end <= len`. Offset arithmetic is
//!   checked, so a header whose lengths reach past the window is reported
//!   truncated and its bytes past the window are never read.
//! - The scan reads through [`Image`], whose only operation is a read, so it
//!   leaves the image's bytes unchanged.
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
//! - For a record that shares a tail page, the scan computes the last chunk's
//!   crc32c over the chunk bytes in the record's own units followed by the
//!   bytes in its row. The first such record starts a pass over the window
//!   that lists the rows of its tail pages.
//! - A compact header that verifies and whose record shares no tail page fails
//!   at its version. A compact header that fails an earlier check names that
//!   check.
//! - A finding is an observation of bytes. A record that verifies is
//!   reported valid with the identity it names; whether it is live or
//!   recoverable needs the recovery owner's separate authority.

use std::io;
use std::os::unix::fs::FileExt;

use super::super::geometry::extent_span;
use super::super::layout::IO_UNIT;
use super::super::recovery::{ROOT_AREA, Roots, checkpoint, delta, roots};
use super::super::tail_page::{names_page, shares_tail, stated_rows};
use super::crc32c::Crc32c;
use super::header::{ALLOCATION, CHUNK_LEN, EXTENT_INDEX, KEY, OFFSET, VERSION};
use super::header::{
    COMPACT_VERSION, HEADER_MAGIC, HEADER_VERSION, HeaderMismatch, RecordIdentity, claim_header,
    claimed_lengths,
};
use super::layout::{CHUNK_TABLE, RecordConfig, ValidRecordConfig};
use crate::bind::RELEASE_SCOPE;

const UNIT: u64 = IO_UNIT as u64;

/// Bytes the scan reads by offset.
pub trait Image {
    /// Fills `buf` with the image's bytes at `offset`; the caller keeps
    /// `offset + buf.len()` within the image.
    ///
    /// # Errors
    ///
    /// The I/O error that stopped the read.
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()>;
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
    /// The scan found zero tail-page rows in the window that complete chunk `index`.
    Tail {
        index: u32,
        /// The image offset of the chunk's first byte.
        start: u64,
        /// The image offset one past the last byte in the record's own units.
        end: u64,
        /// The length of the row in bytes.
        tail: u8,
        stored: u32,
        /// The number of rows with the record's allocation, session and `tail` length.
        rows: u32,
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
    let mut pages = Pages(None);
    while offset < window.end {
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
        let (finding, units) = candidate(image, window, offset, fixed, crc, &mut pages)?;
        let advance = match finding.verdict {
            Verdict::Valid => units * UNIT,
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

/// The chunk length the fixed fields at the start of `fixed` state, or `None`
/// when `fixed` ends before the fixed fields.
fn stated_chunk_len(fixed: &[u8]) -> Option<u32> {
    let fixed = fixed.get(..CHUNK_TABLE)?;
    if let Some(word) = compact_word(fixed) {
        return Some((word >> 16) * IO_UNIT as u32);
    }
    let field = fixed[CHUNK_LEN..].first_chunk::<4>()?;
    Some(u32::from_le_bytes(*field))
}

fn compact_word(fixed: &[u8]) -> Option<u32> {
    let word = u32::from_le_bytes(*fixed.get(VERSION..)?.first_chunk()?);
    (word & 0xFFFF == COMPACT_VERSION).then_some(word)
}

type Row = (u64, u64, u64);

/// Each row is `(allocation, session, page offset)`, in ascending order.
struct Pages(Option<Vec<Row>>);

impl Pages {
    fn of<I: Image + ?Sized>(
        &mut self,
        image: &I,
        window: Window,
        crc: Crc32c,
        named: (u64, u64),
    ) -> io::Result<&[Row]> {
        if self.0.is_none() {
            self.0 = Some(listed(image, window, crc)?);
        }
        let rows = self.0.as_deref().unwrap_or_default();
        let from = rows.partition_point(|row| (row.0, row.1) < named);
        let to = rows.partition_point(|row| (row.0, row.1) <= named);
        Ok(&rows[from..to])
    }
}

fn listed<I: Image + ?Sized>(image: &I, window: Window, crc: Crc32c) -> io::Result<Vec<Row>> {
    let mut rows = Vec::new();
    let mut next = window.start.checked_next_multiple_of(UNIT);
    while let Some(offset) = next.filter(|&at| at < window.end && window.end - at >= UNIT) {
        next = offset.checked_add(UNIT);
        let mut fixed = [0; ALLOCATION];
        image.read_into(&mut fixed, offset)?;
        if fixed.starts_with(&HEADER_MAGIC.to_le_bytes()) && names_page(&fixed[KEY..]) {
            page_at(image, offset, crc, |session, allocation, _| {
                rows.push((allocation, session, offset));
            })?;
        }
    }
    rows.sort_unstable();
    rows.dedup();
    Ok(rows)
}

fn page_at<I: Image + ?Sized>(
    image: &I,
    offset: u64,
    crc: Crc32c,
    mut each: impl FnMut(u64, u64, &[u8]),
) -> io::Result<()> {
    let mut page = [0; IO_UNIT];
    image.read_into(&mut page, offset)?;
    if let Ok(claimed) = claim_header(crc, &stated_config(None), &page) {
        let session = claimed.identity.session;
        let _ = stated_rows(crc, &page, &claimed.identity, |allocation, tail| {
            each(session, allocation, tail);
        });
    }
    Ok(())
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

/// Verifies the candidate at `offset`, whose first bytes `header` holds, and
/// returns its finding with the number of units it occupies.
fn candidate<I: Image + ?Sized>(
    image: &I,
    window: Window,
    offset: u64,
    mut header: Vec<u8>,
    crc: Crc32c,
    pages: &mut Pages,
) -> io::Result<(Finding, u64)> {
    let room = window.end - offset;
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
            return Ok((finding, 1));
        }
    };
    let layout = claimed.layout;
    finding.identity = Some(claimed.identity);
    finding.header_crc = Some(claimed.header_crc);
    finding.record_len = Some(layout.record_len());
    let compact = compact_word(&header);
    let member = shares_tail(config, (layout.metadata_len(), layout.body_len()));
    let (own, mismatch) = match (compact, member) {
        (Some(_), Some((_, units))) => (u64::from(units) * UNIT, None),
        (Some(found), None) => (UNIT, Some(HeaderMismatch::Version { found })),
        (None, _) => (layout.record_len(), misplaced(&header)),
    };
    let units = own.div_ceil(UNIT);
    if let Some(mismatch) = mismatch {
        finding.verdict = Verdict::Header(mismatch);
        return Ok((finding, units));
    }
    if own > room {
        finding.verdict = Verdict::Truncated {
            end: offset.saturating_add(own),
        };
        return Ok((finding, units));
    }
    let payload = offset + layout.header_bytes() as u64;
    // A claimed layout's payload is one extent's coverage, at most
    // `EXTENT_PAYLOAD` bytes, so every chunk fits one read.
    let mut buf = vec![0; layout.payload_len().min(u64::from(layout.chunk_len())) as usize];
    for index in 0..layout.chunk_count() {
        let range = layout.chunks(index, index + 1);
        let chunk = &mut buf[..(range.end - range.start) as usize];
        let stored = claimed.verified.chunk_crc(index);
        finding.chunk_crcs.push(stored);
        let (start, end) = (payload + range.start, offset + own);
        if payload + range.end > end {
            let (held, tail) = chunk.split_at_mut((end - start) as usize);
            if !held.is_empty() {
                image.read_into(held, start)?;
            }
            let named = (claimed.identity.allocation, claimed.identity.session);
            let (mut rows, mut whole) = (0, false);
            for &(_, _, page) in pages.of(image, window, crc, named)? {
                page_at(image, page, crc, |session, allocation, row| {
                    if (allocation, session) == named && row.len() == tail.len() {
                        rows += 1;
                        let mut sum = crc.start();
                        sum.update(held);
                        sum.update(row);
                        whole |= sum.finish() == stored;
                    }
                })?;
            }
            if !whole {
                finding.verdict = Verdict::Tail {
                    index,
                    start,
                    end,
                    tail: tail.len() as u8,
                    stored,
                    rows,
                };
            }
            return Ok((finding, units));
        }
        image.read_into(chunk, start)?;
        let computed = crc.checksum(chunk);
        if stored != computed {
            finding.verdict = Verdict::Chunk {
                index,
                start,
                end: payload + range.end,
                stored,
                computed,
            };
            return Ok((finding, units));
        }
    }
    Ok((finding, units))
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

/// The kind that the shape of `key` gives a record, and the words of its allocation word's high and low halves:
/// `capture` and `unit` for a record of the kind `checkpoint-unit`, and `slot` and `incarnation` for every other. The
/// shape shows no writer: the storage takes any 32 bytes as an object's key, so an object filled under a key of a
/// checkpoint unit's shape reads as that kind, and its slot and incarnation print as `capture` and `unit`.
fn kind(key: &[u8; 32]) -> (&'static str, &'static str, &'static str) {
    let shaped = key[8..12] != [0; 4] && key[12..].iter().all(|&byte| byte == 0);
    let named =
        |prefixes: &[[u8; 8]; 2]| shaped && prefixes.iter().any(|prefix| key.starts_with(prefix));
    if named(&checkpoint::KEY_PREFIXES) {
        ("checkpoint-unit", "capture", "unit")
    } else if named(&delta::KEY_PREFIXES) {
        ("delta-block", "slot", "incarnation")
    } else {
        ("object", "slot", "incarnation")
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
            Self::Tail {
                index,
                start,
                end,
                tail,
                stored,
                rows,
            } => {
                return write!(
                    f,
                    "failed chunk {index} bytes [{start}, {end}) and {tail} in a tail page stored-crc {stored:08x} rows-in-window {rows} none-matches"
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
            let (kind, high, low) = kind(&identity.key);
            write!(f, " kind {kind} key ")?;
            for byte in identity.key {
                write!(f, "{byte:02x}")?;
            }
            write!(
                f,
                " {high} {} {low} {} session {} version {}",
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
