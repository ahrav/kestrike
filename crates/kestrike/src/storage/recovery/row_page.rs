//! A row page: checkpoint rows of [`ROW`] bytes packed into one buffer as a column-store page, and the unpacking that
//! returns the same bytes.
//!
//! A row is eleven little-endian words: the key in four, the allocation, the session, the cache version, the
//! deadline, the lifetime with the tail and the extent's index above it, the extent count, and the extent's locator.
//! A page keeps each key whole and every other field as a column under a frame of reference (Goldstein, Ramakrishnan
//! and Shaft, *Compressing Relations and Indexes*, ICDE 1998): the page's header holds the column's least value, and
//! each row holds its offset from that value in the bits the column's largest offset needs, zero bits where every
//! row holds the least value. A row that continues the entry of the row before it, with every entry field equal and
//! the next extent index, holds one flag bit and its locator's columns and takes its entry fields from that row, as
//! a repeated field holds its values once under its record (Melnik et al., *Dremel: Interactive Analysis of
//! Web-Scale Datasets*, VLDB 2010).
//!
//! Invariants owned by this module:
//!
//! - LOSSLESS: [`unpack`] of the page [`pack`] wrote appends the bytes of exactly the rows `pack` counted, whatever
//!   those bytes are.
//! - LONGEST-PREFIX: `pack` counts the longest prefix of its rows, of at most 65,535, whose page fits the buffer. A
//!   page of more rows is at least as long: a further row keeps or widens every column and keeps every key.
//! - FLOOR: a buffer of `len` bytes takes any [`floor_rows`]`(len)` rows, so a unit's payload room of either
//!   block-write encoding takes at least the rows a unit of fixed rows holds.
//! - ONE-PAGE: `unpack` admits a buffer only when it is, byte for byte, the page `pack` writes for the rows it
//!   returns: each column's base is the least value among its rows, its width the bits of its largest offset, a row
//!   is elided exactly when it continues the row before it, and every bit behind the last row is zero. A refused
//!   buffer appends nothing.
//!
//! Layout, every multibyte field little-endian:
//!
//! - `0..2` the row count and `2..4` the count of rows that open an entry in the page, both nonzero;
//! - `4` the flag's width, one bit when some row continues an entry and zero bits otherwise, then at `5..18` the
//!   width in bits of each of the thirteen columns in [`NATURAL`]'s order;
//! - `18..75` the columns' bases, each in the whole bytes of its natural width;
//! - the keys of the rows that open an entry, [`KEY`] bytes each, in row order;
//! - the rows' bits, least significant bit first: for each row its flag, the three locator columns' offsets and, in
//!   a row that opens an entry, the ten entry columns' offsets;
//! - zeros to the buffer's end.

/// Bytes of one row: eleven little-endian words.
pub(crate) const ROW: usize = 88;

/// Bytes of a row's key, its first four words.
const KEY: usize = 32;

/// Columns kept under a frame of reference: the locator's three, which every row holds, then the entry's ten.
const COLUMNS: usize = 13;

/// The locator's columns: its start, its tail sectors and its length.
const LOCATOR: usize = 3;

/// Bits of each column's field in a row: the locator's 37-bit start, 3-bit tail and 24-bit length; the allocation's
/// slot and incarnation; the session's generation and its epoch word; the cache version and the deadline; the
/// lifetime, the tail and the extent count's word; and the extent's index.
const NATURAL: [u32; COLUMNS] = [37, 3, 24, 32, 32, 32, 32, 64, 64, 32, 16, 64, 16];

/// Offset of the columns' widths, behind the two counts and the flag's width.
const WIDTHS_AT: usize = 5;

/// Offset of the columns' bases.
const BASES_AT: usize = WIDTHS_AT + COLUMNS;

/// Bytes of a page's header.
const HEADER: usize = BASES_AT + base_bytes(COLUMNS);

const _: () = assert!(HEADER == 75);

/// Bits of a row that opens an entry in a page where some row continues one, with every column at its natural width.
const WORST_ROW_BITS: usize = 8 * KEY + 1 + natural_bits();

const _: () = assert!(WORST_ROW_BITS == 705);

/// Bytes of the bases of the first `columns` columns.
const fn base_bytes(columns: usize) -> usize {
    let (mut at, mut bytes) = (0, 0);
    while at < columns {
        bytes += NATURAL[at].div_ceil(8) as usize;
        at += 1;
    }
    bytes
}

/// Bits of the thirteen columns at their natural widths.
const fn natural_bits() -> usize {
    let (mut at, mut bits) = (0, 0);
    while at < COLUMNS {
        bits += NATURAL[at] as usize;
        at += 1;
    }
    bits
}

/// Rows, up to the 65,535 a page counts, that a buffer of `len` bytes takes whatever their bytes are: each costs at
/// most [`WORST_ROW_BITS`] behind the header.
pub(crate) const fn floor_rows(len: usize) -> usize {
    let rows = len.saturating_sub(HEADER).saturating_mul(8) / WORST_ROW_BITS;
    if rows < u16::MAX as usize {
        rows
    } else {
        u16::MAX as usize
    }
}

/// Why [`unpack`] refused a buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Malformed {
    /// The buffer ends inside the header, a count is zero, more rows open an entry than the page holds, the flag's
    /// width disagrees with the counts, or a column is wider than its field.
    Header,
    /// The counts and widths describe a page longer than the buffer.
    Length,
    /// A bit behind the last row is set.
    Padding,
    /// A value exceeds its field, or a continuing row's extent index does.
    Value,
    /// The page's first row continues an entry, the rows that open an entry differ in number from the header's
    /// count, or a row that continues the row before it holds its entry fields.
    Rows,
    /// A column's base differs from its least value, or its width from the bits of its largest offset.
    Frame,
}

/// Word `at` of `row`.
#[inline]
fn word(row: &[u8; ROW], at: usize) -> u64 {
    let mut bytes = [0; 8];
    bytes.copy_from_slice(&row[8 * at..8 * at + 8]);
    u64::from_le_bytes(bytes)
}

/// The columns' values of `row`, in [`NATURAL`]'s order.
#[inline]
fn columns(row: &[u8; ROW]) -> [u64; COLUMNS] {
    let (allocation, expiry, locator) = (word(row, 4), word(row, 8), word(row, 10));
    let session = word(row, 5);
    [
        locator & ((1 << 37) - 1),
        (locator >> 37) & 0b111,
        locator >> 40,
        allocation >> 32,
        allocation & 0xFFFF_FFFF,
        session >> 32,
        session & 0xFFFF_FFFF,
        word(row, 6),
        word(row, 7),
        expiry & 0xFFFF_FFFF,
        (expiry >> 32) & 0xFFFF,
        word(row, 9),
        expiry >> 48,
    ]
}

/// Writes into `row` the row of `key` and `values`, each value inside its field.
#[inline]
fn put_row(row: &mut [u8; ROW], key: &[u8; KEY], values: &[u64; COLUMNS]) {
    let [
        start,
        sectors,
        len,
        slot,
        incarnation,
        generation,
        epoch,
        version,
        deadline,
        lifetime,
        tail,
        count,
        index,
    ] = *values;
    let words = [
        (slot << 32) | incarnation,
        (generation << 32) | epoch,
        version,
        deadline,
        lifetime | (tail << 32) | (index << 48),
        count,
        start | (sectors << 37) | (len << 40),
    ];
    row[..KEY].copy_from_slice(key);
    for (bytes, word) in row[KEY..].as_chunks_mut().0.iter_mut().zip(words) {
        *bytes = word.to_le_bytes();
    }
}

/// Whether `row` continues the entry of `before`: the key, the allocation, the session, the cache version, the
/// deadline, the lifetime, the tail and the extent count are equal, and the extent index is the next one.
#[inline]
fn continues(before: &[u8; ROW], row: &[u8; ROW]) -> bool {
    // Two entries' keys differ in their first word but for a rare pair, so that word decides most rows.
    word(before, 0) == word(row, 0)
        && before[8..64] == row[8..64]
        && word(before, 9) == word(row, 9)
        && word(before, 8).checked_add(1 << 48) == Some(word(row, 8))
}

/// The eight bytes of `bytes` from `at`, zero where `bytes` ends first.
#[inline]
fn window(bytes: &[u8], at: usize) -> u64 {
    match bytes.get(at..).and_then(|rest| rest.first_chunk::<8>()) {
        Some(whole) => u64::from_le_bytes(*whole),
        None => short(bytes, at),
    }
}

/// [`window`] where fewer than eight bytes of `bytes` follow `at`.
#[cold]
fn short(bytes: &[u8], at: usize) -> u64 {
    let mut window = [0; 8];
    let rest = bytes.get(at..).unwrap_or(&[]);
    window[..rest.len()].copy_from_slice(rest);
    u64::from_le_bytes(window)
}

/// The low `width` bits set, for a width of at most 64.
#[inline]
const fn mask(width: u32) -> u64 {
    if width == u64::BITS {
        u64::MAX
    } else {
        (1 << width) - 1
    }
}

/// A cursor that writes fields into zeroed bytes, least significant bit first.
struct Writer<'a> {
    bytes: &'a mut [u8],
    /// Bits written.
    at: usize,
}

impl Writer<'_> {
    /// Writes the low `width` bits of `value`, which holds no higher bit; the bytes have room for them.
    #[inline]
    fn put(&mut self, value: u64, width: u32) {
        if width == 0 {
            return;
        }
        let (byte, shift) = (self.at / 8, (self.at % 8) as u32);
        let low = (window(self.bytes, byte) | (value << shift)).to_le_bytes();
        let end = self.bytes.len().min(byte + 8);
        if byte < end {
            self.bytes[byte..end].copy_from_slice(&low[..end - byte]);
        }
        if shift + width > u64::BITS {
            self.bytes[byte + 8] |= (value >> (u64::BITS - shift)) as u8;
        }
        self.at += width as usize;
    }
}

/// A cursor that reads fields, least significant bit first; bits behind the bytes read as zero.
struct Reader<'a> {
    bytes: &'a [u8],
    /// Bits read.
    at: usize,
}

impl Reader<'_> {
    /// The next `width` bits, from 1 to 64.
    #[inline]
    fn take(&mut self, width: u32) -> u64 {
        let (byte, shift) = (self.at / 8, (self.at % 8) as u32);
        let mut value = window(self.bytes, byte) >> shift;
        if shift + width > u64::BITS {
            let spill = self.bytes.get(byte + 8).copied().unwrap_or(0);
            value |= u64::from(spill) << (u64::BITS - shift);
        }
        self.at += width as usize;
        value & (u64::MAX >> (u64::BITS - width))
    }
}

/// The rows' bits of a page, and each column's least and largest offset among the rows read. A column of no width
/// holds no bit and, in every row, offset zero.
struct Offsets<'a> {
    reader: Reader<'a>,
    widths: [u32; COLUMNS],
    floor: [u64; COLUMNS],
    most: [u64; COLUMNS],
}

impl Offsets<'_> {
    /// Adds the next row's offset in `column` to `value`.
    #[inline(always)]
    fn add(&mut self, column: usize, value: &mut u64) {
        let width = self.widths[column];
        if width > 0 {
            let offset = self.reader.take(width);
            self.floor[column] = self.floor[column].min(offset);
            self.most[column] = self.most[column].max(offset);
            *value = value.wrapping_add(offset);
        }
    }
}

/// What a page of some rows holds: its counts and each column's least and greatest value.
#[derive(Clone, Copy)]
struct Shape {
    rows: usize,
    /// Rows that open an entry in the page.
    heads: usize,
    least: [u64; COLUMNS],
    most: [u64; COLUMNS],
}

impl Shape {
    const EMPTY: Self = Self {
        rows: 0,
        heads: 0,
        least: [u64::MAX; COLUMNS],
        most: [0; COLUMNS],
    };

    /// Counts a row of `values`, which holds its entry columns unless it `continues` the row before it.
    #[inline]
    fn add(&mut self, values: &[u64; COLUMNS], continues: bool) {
        let held = if continues { LOCATOR } else { COLUMNS };
        for (at, &value) in values.iter().enumerate().take(held) {
            self.least[at] = self.least[at].min(value);
            self.most[at] = self.most[at].max(value);
        }
        self.rows += 1;
        self.heads += usize::from(!continues);
    }

    /// Bits of column `at`'s offsets: those of its largest one. The shape holds a row.
    #[inline]
    fn width(&self, at: usize) -> u32 {
        u64::BITS - (self.most[at] - self.least[at]).leading_zeros()
    }

    /// Bits of the flag: one where some row continues an entry.
    #[inline]
    fn flag(&self) -> u32 {
        u32::from(self.heads < self.rows)
    }

    /// Bytes of the page.
    #[inline]
    fn len(&self) -> usize {
        let wide = |columns: std::ops::Range<usize>| -> usize {
            columns.map(|at| self.width(at) as usize).sum()
        };
        let bits = self.rows * (self.flag() as usize + wide(0..LOCATOR))
            + self.heads * wide(LOCATOR..COLUMNS);
        HEADER + KEY * self.heads + bits.div_ceil(8)
    }
}

/// Packs into `page` the longest prefix of `rows`' whole rows whose page fits it, at most `u16::MAX` rows, and
/// returns the prefix's row count; a `page` too short for the first row is left as it is and counts none.
pub(crate) fn pack(rows: &[u8], page: &mut [u8]) -> usize {
    let mut shape = Shape::EMPTY;
    let mut fit = shape;
    let mut before: Option<&[u8; ROW]> = None;
    for row in rows.as_chunks().0.iter().take(usize::from(u16::MAX)) {
        let elided = before.is_some_and(|before| continues(before, row));
        shape.add(&columns(row), elided);
        if shape.len() > page.len() {
            break;
        }
        fit = shape;
        before = Some(row);
    }
    if fit.rows > 0 {
        write(&fit, rows, page);
    }
    fit.rows
}

/// Writes the page of `shape`, the shape of `rows`' first `shape.rows` rows, over the whole of `page`.
fn write(shape: &Shape, rows: &[u8], page: &mut [u8]) {
    page.fill(0);
    page[..2].copy_from_slice(&(shape.rows as u16).to_le_bytes());
    page[2..4].copy_from_slice(&(shape.heads as u16).to_le_bytes());
    let flag = shape.flag();
    page[4] = flag as u8;
    let mut widths = [0; COLUMNS];
    let mut base_at = BASES_AT;
    for at in 0..COLUMNS {
        widths[at] = shape.width(at);
        page[WIDTHS_AT + at] = widths[at] as u8;
        let bytes = NATURAL[at].div_ceil(8) as usize;
        page[base_at..base_at + bytes].copy_from_slice(&shape.least[at].to_le_bytes()[..bytes]);
        base_at += bytes;
    }
    let (keys, bits) = page[HEADER..].split_at_mut(KEY * shape.heads);
    let mut writer = Writer { bytes: bits, at: 0 };
    let mut head = 0;
    let mut before: Option<&[u8; ROW]> = None;
    for row in rows.as_chunks().0.iter().take(shape.rows) {
        let elided = before.is_some_and(|before| continues(before, row));
        writer.put(u64::from(elided), flag);
        let held = if elided { LOCATOR } else { COLUMNS };
        for (at, value) in columns(row).into_iter().enumerate().take(held) {
            writer.put(value - shape.least[at], widths[at]);
        }
        if !elided {
            keys[KEY * head..KEY * (head + 1)].copy_from_slice(&row[..KEY]);
            head += 1;
        }
        before = Some(row);
    }
}

/// Appends to `rows` the rows of the page `page` holds from its first byte and returns their count.
///
/// # Errors
///
/// The first [`Malformed`] check `page` fails, with `rows` as it was.
pub(crate) fn unpack(page: &[u8], rows: &mut Vec<u8>) -> Result<usize, Malformed> {
    let kept = rows.len();
    let unpacked = append(page, rows);
    if unpacked.is_err() {
        rows.truncate(kept);
    }
    unpacked
}

/// A page's header: its counts, the flag's width, and each column's width and base.
struct Frame {
    rows: usize,
    /// Rows that open an entry in the page.
    heads: usize,
    flag: u32,
    widths: [u32; COLUMNS],
    least: [u64; COLUMNS],
}

impl Frame {
    /// The header `page` starts with.
    ///
    /// # Errors
    ///
    /// [`Malformed::Header`].
    fn read(page: &[u8]) -> Result<Self, Malformed> {
        let header = page.get(..HEADER).ok_or(Malformed::Header)?;
        let rows = usize::from(u16::from_le_bytes([header[0], header[1]]));
        let heads = usize::from(u16::from_le_bytes([header[2], header[3]]));
        let flag = u32::from(header[4]);
        if heads == 0 || heads > rows || flag != u32::from(heads < rows) {
            return Err(Malformed::Header);
        }
        let mut widths = [0; COLUMNS];
        let mut least = [0; COLUMNS];
        let mut base_at = BASES_AT;
        for at in 0..COLUMNS {
            widths[at] = u32::from(header[WIDTHS_AT + at]);
            if widths[at] > NATURAL[at] {
                return Err(Malformed::Header);
            }
            let bytes = NATURAL[at].div_ceil(8) as usize;
            let mut base = [0; 8];
            base[..bytes].copy_from_slice(&header[base_at..base_at + bytes]);
            least[at] = u64::from_le_bytes(base);
            base_at += bytes;
        }
        Ok(Self {
            rows,
            heads,
            flag,
            widths,
            least,
        })
    }

    /// Bits of the page's rows.
    fn bits(&self) -> usize {
        let wide = |columns: std::ops::Range<usize>| -> usize {
            columns.map(|at| self.widths[at] as usize).sum()
        };
        self.rows * (self.flag as usize + wide(0..LOCATOR)) + self.heads * wide(LOCATOR..COLUMNS)
    }
}

/// [`unpack`], except that a refused page may leave bytes behind `rows`' former end.
fn append(page: &[u8], rows: &mut Vec<u8>) -> Result<usize, Malformed> {
    let frame = Frame::read(page)?;
    let bits = frame.bits();
    let len = HEADER + KEY * frame.heads + bits.div_ceil(8);
    let body = page.get(HEADER..len).ok_or(Malformed::Length)?;
    let (keys, packed) = body.split_at(KEY * frame.heads);
    let keys = keys.as_chunks::<KEY>().0;
    let spare = bits % 8 != 0 && packed[bits / 8] >> (bits % 8) != 0;
    if spare || page[len..].iter().any(|&byte| byte != 0) {
        return Err(Malformed::Padding);
    }
    // A page inside the buffer holds at most eight rows a byte, so the buffer's length bounds the rows' bytes.
    let kept = rows.len();
    rows.resize(kept + frame.rows * ROW, 0);
    let mut offsets = Offsets {
        reader: Reader {
            bytes: packed,
            at: 0,
        },
        widths: frame.widths,
        floor: frame
            .widths
            .map(|width| if width == 0 { 0 } else { u64::MAX }),
        most: [0; COLUMNS],
    };
    let mut head = 0;
    let mut before: Option<&[u8; ROW]> = None;
    for row in rows[kept..].as_chunks_mut::<ROW>().0 {
        let elided = frame.flag == 1 && offsets.reader.take(1) == 1;
        let mut values = frame.least;
        for (column, value) in values.iter_mut().enumerate().take(LOCATOR) {
            offsets.add(column, value);
        }
        if !elided {
            for (column, value) in values.iter_mut().enumerate().skip(LOCATOR) {
                offsets.add(column, value);
            }
        }
        if elided {
            *row = *before.ok_or(Malformed::Rows)?;
            let next = word(row, 8).checked_add(1 << 48).ok_or(Malformed::Value)?;
            row[64..72].copy_from_slice(&next.to_le_bytes());
            let locator = values[0] | (values[1] << 37) | (values[2] << 40);
            row[80..].copy_from_slice(&locator.to_le_bytes());
        } else {
            let key = keys.get(head).ok_or(Malformed::Rows)?;
            head += 1;
            put_row(row, key, &values);
            if before.is_some_and(|before| continues(before, row)) {
                return Err(Malformed::Rows);
            }
        }
        before = Some(row);
    }
    if head != frame.heads {
        return Err(Malformed::Rows);
    }
    // A column's largest value is its base and its largest offset, so one comparison holds every row's value
    // inside the field; the rows built from a value outside it are refused here.
    let inside = |at: usize| {
        frame.least[at]
            .checked_add(offsets.most[at])
            .is_some_and(|value| value <= mask(NATURAL[at]))
    };
    if !(0..COLUMNS).all(inside) {
        return Err(Malformed::Value);
    }
    let framed = |at: usize| {
        offsets.floor[at] == 0
            && (frame.widths[at] == 0 || offsets.most[at] >> (frame.widths[at] - 1) != 0)
    };
    if (0..COLUMNS).all(framed) {
        Ok(frame.rows)
    } else {
        Err(Malformed::Frame)
    }
}

#[cfg(test)]
mod tests {
    use crate::failover::records::{UNIT_ENTRIES, UNIT_OVERHEAD};
    use crate::storage::seeded::SplitMix64;

    use super::super::checkpoint::{ROW_LEN, UNIT_LEN};
    use super::super::sector;
    use super::{Malformed, ROW, floor_rows, pack, unpack};

    /// A row's fields, with the locator's three and the allocation's two apart.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Fields {
        key: [u8; 32],
        slot: u32,
        incarnation: u32,
        session: u64,
        version: u64,
        deadline: u64,
        lifetime: u32,
        tail: u16,
        index: u16,
        count: u64,
        start: u64,
        sectors: u64,
        len: u64,
    }

    impl Fields {
        /// The fields' row, written at the checkpoint row's offsets: the key at 0, the allocation at 32, the
        /// session at 40, the cache version at 48, the deadline at 56, the lifetime at 64, the tail at 68, the
        /// extent's index at 70, the extent count's word at 72 and the locator at 80.
        fn row(&self) -> [u8; ROW] {
            let mut row = [0; ROW];
            row[..32].copy_from_slice(&self.key);
            row[32..36].copy_from_slice(&self.incarnation.to_le_bytes());
            row[36..40].copy_from_slice(&self.slot.to_le_bytes());
            row[40..48].copy_from_slice(&self.session.to_le_bytes());
            row[48..56].copy_from_slice(&self.version.to_le_bytes());
            row[56..64].copy_from_slice(&self.deadline.to_le_bytes());
            row[64..68].copy_from_slice(&self.lifetime.to_le_bytes());
            row[68..70].copy_from_slice(&self.tail.to_le_bytes());
            row[70..72].copy_from_slice(&self.index.to_le_bytes());
            row[72..80].copy_from_slice(&self.count.to_le_bytes());
            let locator = self.start | (self.sectors << 37) | (self.len << 40);
            row[80..].copy_from_slice(&locator.to_le_bytes());
            row
        }

        /// The fields of `row`.
        fn of(row: &[u8]) -> Self {
            let word = |at: usize| u64::from_le_bytes(row[at..at + 8].try_into().unwrap());
            Self {
                key: row[..32].try_into().unwrap(),
                slot: (word(32) >> 32) as u32,
                incarnation: word(32) as u32,
                session: word(40),
                version: word(48),
                deadline: word(56),
                lifetime: word(64) as u32,
                tail: (word(64) >> 32) as u16,
                index: (word(64) >> 48) as u16,
                count: word(72),
                start: word(80) & ((1 << 37) - 1),
                sectors: (word(80) >> 37) & 7,
                len: word(80) >> 40,
            }
        }

        /// Whether a row of these fields continues the entry of a row of `before`'s.
        fn continues(&self, before: &Self) -> bool {
            let next = Self {
                index: before.index.wrapping_add(1),
                start: self.start,
                sectors: self.sectors,
                len: self.len,
                ..*before
            };
            before.index < u16::MAX && *self == next
        }

        /// The ten entry columns' values and the three locator columns' values.
        fn columns(&self) -> ([u64; 10], [u64; 3]) {
            (
                [
                    u64::from(self.slot),
                    u64::from(self.incarnation),
                    self.session >> 32,
                    self.session & 0xFFFF_FFFF,
                    self.version,
                    self.deadline,
                    u64::from(self.lifetime),
                    u64::from(self.tail),
                    self.count,
                    u64::from(self.index),
                ],
                [self.start, self.sectors, self.len],
            )
        }
    }

    /// Bits of the offsets of a column whose rows hold `values`: those of the largest one, none for no row.
    fn width(values: impl Iterator<Item = u64> + Clone) -> usize {
        let least = values.clone().min().unwrap_or(0);
        let most = values.max().unwrap_or(0);
        (u64::BITS - (most - least).leading_zeros()) as usize
    }

    /// Bytes of the page of `rows`, counted from the layout: the 75-byte header, a 32-byte key for each row that
    /// opens an entry, and the rows' bits rounded up to whole bytes.
    fn page_len(rows: &[u8]) -> usize {
        let fields: Vec<Fields> = rows
            .as_chunks::<ROW>()
            .0
            .iter()
            .map(|row| Fields::of(row))
            .collect();
        let opens = |at: usize| at == 0 || !fields[at].continues(&fields[at - 1]);
        let heads: Vec<&Fields> = (0..fields.len())
            .filter(|&at| opens(at))
            .map(|at| &fields[at])
            .collect();
        let flag = usize::from(heads.len() < fields.len());
        let locator: usize = (0..3)
            .map(|at| width(fields.iter().map(|row| row.columns().1[at])))
            .sum();
        let entry: usize = (0..10)
            .map(|at| width(heads.iter().map(|row| row.columns().0[at])))
            .sum();
        let bits = fields.len() * (flag + locator) + heads.len() * entry;
        75 + 32 * heads.len() + bits.div_ceil(8)
    }

    /// `rows` rows whose every byte is drawn.
    fn drawn(rng: &mut SplitMix64, rows: usize) -> Vec<u8> {
        (0..rows * ROW).map(|_| rng.next_u64() as u8).collect()
    }

    /// At least `rows` rows of whole entries of one to five extents, their slots rising, their other fields drawn
    /// from narrow ranges.
    fn entries(rng: &mut SplitMix64, rows: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut slot = rng.below(1 << 20) as u32;
        while out.len() < rows * ROW {
            slot += 1 + rng.below(3) as u32;
            let count = 1 + rng.below(5);
            let mut fields = Fields {
                key: std::array::from_fn(|_| rng.next_u64() as u8),
                slot,
                incarnation: 1 + rng.below(4) as u32,
                session: (3 << 32) + 2 * rng.below(3),
                version: rng.below(1000),
                deadline: 1_798_300_000_000_000_000 + rng.below(86_400_000_000_000),
                lifetime: [300_000, 3_600_000, 86_400_000][rng.below(3) as usize],
                tail: rng.below(4096) as u16,
                index: 0,
                count,
                start: 0,
                sectors: 0,
                len: 0,
            };
            for index in 0..count {
                fields.index = index as u16;
                fields.start = rng.below(1 << 28);
                fields.sectors = rng.below(8);
                fields.len = 1 + rng.below(64);
                out.extend_from_slice(&fields.row());
            }
        }
        out
    }

    /// Bytes of each column's base, in the header's order.
    const BASE_BYTES: [usize; 13] = [5, 1, 3, 4, 4, 4, 4, 8, 8, 4, 2, 8, 2];

    /// A buffer of `len` bytes assembled from the layout: the two counts, the flag's width, the columns' widths
    /// and bases in the header's order, the keys, and the rows' bits.
    fn assembled(
        counts: [u16; 2],
        flag: u8,
        widths: [u8; 13],
        bases: [u64; 13],
        keys: &[[u8; 32]],
        bits: &[u8],
        len: usize,
    ) -> Vec<u8> {
        let mut page = Vec::new();
        page.extend_from_slice(&counts[0].to_le_bytes());
        page.extend_from_slice(&counts[1].to_le_bytes());
        page.push(flag);
        page.extend_from_slice(&widths);
        for (base, bytes) in bases.iter().zip(BASE_BYTES) {
            page.extend_from_slice(&base.to_le_bytes()[..bytes]);
        }
        assert_eq!(page.len(), 75, "the header's length");
        page.extend(keys.iter().flatten());
        page.extend_from_slice(bits);
        assert!(page.len() <= len, "the parts fit the buffer");
        page.resize(len, 0);
        page
    }

    /// The fields the hand-built pages hold, and their bases in the header's order.
    const ONE: Fields = Fields {
        key: [0xC3; 32],
        slot: 7,
        incarnation: 1,
        session: (3 << 32) + 2,
        version: 3,
        deadline: 1_798_300_000_000_000_000,
        lifetime: 3_600_000,
        tail: 100,
        index: 0,
        count: 2,
        start: 9,
        sectors: 2,
        len: 5,
    };
    const ONE_BASES: [u64; 13] = [
        9,
        2,
        5,
        7,
        1,
        3,
        2,
        3,
        1_798_300_000_000_000_000,
        3_600_000,
        100,
        2,
        0,
    ];

    /// A row is the checkpoint's fixed row without its last word, which the fixed row holds at zero.
    #[test]
    fn a_row_is_the_fixed_row_without_its_zero_word() {
        assert_eq!(ROW, ROW_LEN - 8);
    }

    /// LOSSLESS: over drawn rows and over entries of several extents, and buffers from the header's length to a
    /// unit's, the page returns the bytes of the rows `pack` counted behind what the vector held, and a buffer
    /// that takes no row stays as it was. A codec that misplaced a field's bits, dropped a continuing row's
    /// locator or carried an entry field across entries would return other bytes.
    #[test]
    fn a_page_returns_the_bytes_of_the_rows_it_counted() {
        let mut rng = SplitMix64::new(0x0b0e);
        let (mut none, mut continuing, mut above_fixed) = (0, 0, 0);
        for round in 0..400 {
            let rows = if round % 2 == 0 {
                drawn(&mut rng, 120)
            } else {
                entries(&mut rng, 700)
            };
            let mut page = vec![0xA5; 60 + rng.below(4037) as usize];
            let packed = pack(&rows, &mut page);
            if packed == 0 {
                none += 1;
                assert!(page.iter().all(|&byte| byte == 0xA5));
                continue;
            }
            continuing += usize::from(page[4] == 1);
            above_fixed += usize::from(packed > UNIT_ENTRIES as usize);
            let mut back = vec![7; 3];
            assert_eq!(unpack(&page, &mut back), Ok(packed), "round {round}");
            assert_eq!(back[..3], [7; 3]);
            assert!(back[3..] == rows[..packed * ROW], "round {round}");
        }
        assert!(
            none > 0 && continuing > 50 && above_fixed > 50,
            "premise: the rounds reach a buffer too short for a row, pages with continuing rows and pages of \
             more rows than a fixed unit holds: {none}, {continuing}, {above_fixed}"
        );
    }

    /// LONGEST-PREFIX, by hand. Five rows that differ in their keys alone need the header and five keys, 235
    /// bytes, and no bit. Eight extents of one entry whose starts lie 64 apart need the header, one key and, for
    /// each row, the flag's bit and a nine-bit start offset: 117 bytes for eight rows, 116 for seven, 115 for six.
    #[test]
    fn a_page_counts_the_rows_its_layout_fits() {
        let keyed: Vec<u8> = (0..6)
            .flat_map(|key| {
                Fields {
                    key: [key; 32],
                    ..ONE
                }
                .row()
            })
            .collect();
        for (len, rows) in [(74, 0), (106, 0), (107, 1), (234, 4), (235, 5), (266, 5)] {
            assert_eq!(pack(&keyed, &mut vec![0; len]), rows, "{len} bytes");
        }
        let extents: Vec<u8> = (0..8)
            .flat_map(|index| {
                let (index, start) = (index as u16, 9 + 64 * index);
                Fields {
                    index,
                    start,
                    count: 8,
                    ..ONE
                }
                .row()
            })
            .collect();
        for (len, rows) in [(114, 5), (115, 6), (116, 7), (117, 8), (4096, 8)] {
            assert_eq!(pack(&extents, &mut vec![0; len]), rows, "{len} bytes");
        }
    }

    /// LONGEST-PREFIX, against the layout's own arithmetic: the rows `pack` counts need at most the buffer, and
    /// one row more needs more than it, where the length of a page is counted field by field from the rows.
    #[test]
    fn a_page_stops_at_the_first_row_that_does_not_fit() {
        let mut rng = SplitMix64::new(0x10e6);
        let mut stopped = 0;
        for round in 0..300 {
            let rows = if round % 2 == 0 {
                drawn(&mut rng, 60)
            } else {
                entries(&mut rng, 300)
            };
            let len = 75 + rng.below(4022) as usize;
            let packed = pack(&rows, &mut vec![0; len]);
            assert!(
                packed == 0 || page_len(&rows[..packed * ROW]) <= len,
                "round {round}"
            );
            if packed * ROW < rows.len() {
                stopped += 1;
                assert!(page_len(&rows[..(packed + 1) * ROW]) > len, "round {round}");
            }
        }
        assert!(
            stopped > 100,
            "premise: most rounds leave rows behind the page, {stopped}"
        );
    }

    /// FLOOR: the payload room of a unit of the atomic encoding, 3,968 bytes, takes any 44 rows and that of the
    /// sealed encoding, 3,856 bytes, any 42, since (3,968 - 75) * 8 / 705 = 44.2 and (3,856 - 75) * 8 / 705 =
    /// 42.9; both are at least the 41 rows of a unit of fixed rows, and rows whose every byte is drawn fill the
    /// floor of each room and of shorter buffers.
    #[test]
    fn a_unit_of_either_encoding_takes_at_least_the_rows_a_fixed_unit_holds() {
        let rooms = [UNIT_LEN - UNIT_OVERHEAD, sector::room(UNIT_OVERHEAD)];
        assert_eq!(rooms, [3968, 3856]);
        assert_eq!(rooms.map(floor_rows), [44, 42]);
        assert_eq!(UNIT_ENTRIES, 41);
        assert_eq!(
            [0, 74, 75, 163, 164, 252].map(floor_rows),
            [0, 0, 0, 0, 1, 2]
        );
        let mut rng = SplitMix64::new(0xf100);
        for len in [164, 252, 1024, rooms[1], rooms[0]] {
            for _ in 0..50 {
                let rows = drawn(&mut rng, floor_rows(len));
                assert_eq!(
                    pack(&rows, &mut vec![0; len]),
                    floor_rows(len),
                    "{len} bytes"
                );
            }
        }
    }

    /// ONE-PAGE: of the buffers one flipped bit away from a page, each that `unpack` admits is the page `pack`
    /// writes for the rows it returned, and each that it refuses appends nothing. An `unpack` that passed a
    /// base above a column's least value, a width above its largest offset's, a set bit behind the rows or an
    /// entry row in a continuing row's place would admit a buffer `pack` never writes.
    #[test]
    fn a_buffer_unpack_admits_is_the_page_of_the_rows_it_returns() {
        let mut rng = SplitMix64::new(0x09a6e);
        let (mut admitted, mut refused) = (0, 0);
        for round in 0..200 {
            let rows = if round % 2 == 0 {
                drawn(&mut rng, 3)
            } else {
                entries(&mut rng, 30)
            };
            let mut page = vec![0; 400 + rng.below(600) as usize];
            assert!(pack(&rows, &mut page) > 0);
            for _ in 0..300 {
                let mut changed = page.clone();
                let bit = rng.below(8 * page.len() as u64) as usize;
                changed[bit / 8] ^= 1 << (bit % 8);
                let mut back = Vec::new();
                match unpack(&changed, &mut back) {
                    Ok(rows) => {
                        admitted += 1;
                        let mut again = vec![0xFF; changed.len()];
                        assert_eq!(pack(&back, &mut again), rows, "round {round}, bit {bit}");
                        assert!(again == changed, "round {round}, bit {bit}");
                    }
                    Err(_) => {
                        refused += 1;
                        assert!(back.is_empty(), "round {round}, bit {bit}");
                    }
                }
            }
        }
        assert!(
            admitted > 1000 && refused > 1000,
            "premise: the flips reach admitted and refused buffers: {admitted}, {refused}"
        );
    }

    /// The layout, by hand in both directions. A page of one row holds its fields as the bases and no bit. A page
    /// of an entry's two extents, whose starts are 9 and 73, holds one key and two bytes of bits: the first
    /// row's clear flag and seven-bit offset 0, then the second row's set flag and offset 64, `0x00 0x81`.
    #[test]
    fn a_page_is_its_layouts_bytes() {
        let one = assembled([1, 1], 0, [0; 13], ONE_BASES, &[ONE.key], &[], 107);
        let mut widths = [0; 13];
        widths[0] = 7;
        let two = assembled([2, 1], 1, widths, ONE_BASES, &[ONE.key], &[0x00, 0x81], 109);
        let second = Fields {
            index: 1,
            start: 73,
            ..ONE
        };
        let two_rows = [ONE.row(), second.row()].concat();
        for (page, rows) in [(one, ONE.row().to_vec()), (two, two_rows)] {
            let mut back = Vec::new();
            assert_eq!(unpack(&page, &mut back), Ok(rows.len() / ROW));
            assert_eq!(back, rows);
            let mut packed = vec![0xFF; page.len()];
            assert_eq!(pack(&rows, &mut packed), rows.len() / ROW);
            assert_eq!(packed, page);
        }
    }

    /// A row continues the row before it only as that entry's next extent. A pair of rows that differs in one
    /// entry field, or whose second extent index is not the next one (the same index, the one after next, or 0
    /// behind the last index 65,535), packs as two rows that open an entry; the next extent of the same entry
    /// packs as one, the control; and each pair unpacks to its own bytes. A `pack` that left a field out of the
    /// comparison, or let the index wrap, would drop that field's second value.
    #[test]
    fn a_row_that_is_no_next_extent_of_the_row_before_keeps_its_entry_fields() {
        let next = Fields {
            index: 1,
            start: 73,
            ..ONE
        };
        let last = Fields {
            index: u16::MAX,
            ..ONE
        };
        let pairs = [
            (ONE, next, 1),
            (ONE, Fields { count: 3, ..next }, 2),
            (ONE, Fields { index: 0, ..next }, 2),
            (ONE, Fields { index: 2, ..next }, 2),
            (last, Fields { index: 0, ..next }, 2),
            (
                ONE,
                Fields {
                    key: [0xC4; 32],
                    ..next
                },
                2,
            ),
            (ONE, Fields { slot: 8, ..next }, 2),
            (
                ONE,
                Fields {
                    incarnation: 2,
                    ..next
                },
                2,
            ),
            (
                ONE,
                Fields {
                    session: ONE.session + 2,
                    ..next
                },
                2,
            ),
            (ONE, Fields { version: 4, ..next }, 2),
            (
                ONE,
                Fields {
                    deadline: ONE.deadline + 1,
                    ..next
                },
                2,
            ),
            (
                ONE,
                Fields {
                    lifetime: 1,
                    ..next
                },
                2,
            ),
            (ONE, Fields { tail: 101, ..next }, 2),
        ];
        for (at, (first, second, heads)) in pairs.into_iter().enumerate() {
            let rows = [first.row(), second.row()].concat();
            let mut page = vec![0; 512];
            assert_eq!(pack(&rows, &mut page), 2, "pair {at}");
            assert_eq!(u16::from_le_bytes([page[2], page[3]]), heads, "pair {at}");
            let mut back = Vec::new();
            assert_eq!(unpack(&page, &mut back), Ok(2), "pair {at}");
            assert_eq!(back, rows, "pair {at}");
        }
    }

    /// A page counts its rows in sixteen bits. Of 65,536 rows that differ in their keys alone, in a buffer with
    /// room for every one, `pack` takes 65,535 and the page returns exactly those; and the floor of the longest
    /// buffer is that count.
    #[test]
    fn a_page_counts_at_most_65535_rows() {
        let rows: Vec<u8> = (0..=u16::MAX)
            .flat_map(|row| {
                let mut key = [0; 32];
                key[..2].copy_from_slice(&row.to_le_bytes());
                Fields { key, ..ONE }.row()
            })
            .collect();
        let mut page = vec![0; 75 + 32 * 65_536];
        assert_eq!(pack(&rows, &mut page), 65_535);
        let mut back = Vec::new();
        assert_eq!(unpack(&page, &mut back), Ok(65_535));
        assert!(back == rows[..65_535 * ROW]);
        assert_eq!(floor_rows(usize::MAX), 65_535);
    }

    /// Each refusal, on buffers assembled by hand around the page of one row, and each leaves the vector as it
    /// was.
    #[test]
    fn a_buffer_that_is_no_page_is_refused_by_its_first_failed_check_and_appends_nothing() {
        let page = |counts, flag, widths, bases, keys: &[[u8; 32]], bits: &[u8]| {
            let len = 75 + 32 * keys.len() + bits.len();
            assembled(counts, flag, widths, bases, keys, bits, len)
        };
        let wide = |column: usize, width: u8| {
            let mut widths = [0; 13];
            widths[column] = width;
            widths
        };
        let based = |column: usize, base: u64| {
            let mut bases = ONE_BASES;
            bases[column] = base;
            bases
        };
        let whole = page([1, 1], 0, [0; 13], ONE_BASES, &[ONE.key], &[]);
        let mut trailed = whole.clone();
        trailed.push(1);
        let cases = [
            // The buffer ends inside the header, or inside the key.
            (whole[..74].to_vec(), Malformed::Header),
            (whole[..106].to_vec(), Malformed::Length),
            // No row; more rows that open an entry than rows; a flag's bit in a page whose every row opens one.
            (
                page([0, 0], 0, [0; 13], ONE_BASES, &[], &[]),
                Malformed::Header,
            ),
            (
                page([1, 2], 0, [0; 13], ONE_BASES, &[ONE.key; 2], &[]),
                Malformed::Header,
            ),
            (
                page([1, 1], 1, [0; 13], ONE_BASES, &[ONE.key], &[0]),
                Malformed::Header,
            ),
            // A 38-bit start, a field of 37 bits.
            (
                page([1, 1], 0, wide(0, 38), ONE_BASES, &[ONE.key], &[0; 5]),
                Malformed::Header,
            ),
            // A set byte behind the page, and a set bit behind the one-bit offset of the row.
            (trailed, Malformed::Padding),
            (
                page([1, 1], 0, wide(0, 1), based(0, 8), &[ONE.key], &[0b11]),
                Malformed::Padding,
            ),
            // The start 2^37, one above its field; and a row continuing an entry at its last extent index.
            (
                page(
                    [1, 1],
                    0,
                    wide(0, 1),
                    based(0, (1 << 37) - 1),
                    &[ONE.key],
                    &[1],
                ),
                Malformed::Value,
            ),
            (
                page([2, 1], 1, [0; 13], based(12, 0xFFFF), &[ONE.key], &[0b10]),
                Malformed::Value,
            ),
            // The first row continues an entry; two rows open an entry where the header counts one; and a row
            // with its entry fields that continues the row before it, extent index 1 behind index 0.
            (
                page([2, 1], 1, [0; 13], ONE_BASES, &[ONE.key], &[0b01]),
                Malformed::Rows,
            ),
            (
                page([2, 1], 1, [0; 13], ONE_BASES, &[ONE.key], &[0b00]),
                Malformed::Rows,
            ),
            (
                page([2, 2], 0, wide(12, 1), ONE_BASES, &[ONE.key; 2], &[0b10]),
                Malformed::Rows,
            ),
            // The start 9 as base 8 and offset 1; and as base 9 and a two-bit offset 0.
            (
                page([1, 1], 0, wide(0, 1), based(0, 8), &[ONE.key], &[1]),
                Malformed::Frame,
            ),
            (
                page([1, 1], 0, wide(0, 2), ONE_BASES, &[ONE.key], &[0]),
                Malformed::Frame,
            ),
        ];
        for (at, (buffer, refusal)) in cases.into_iter().enumerate() {
            let mut back = vec![7; 3];
            assert_eq!(unpack(&buffer, &mut back), Err(refusal), "case {at}");
            assert_eq!(back, [7; 3], "case {at}");
        }
        let mut back = Vec::new();
        assert_eq!(
            unpack(&whole, &mut back),
            Ok(1),
            "control: the page the cases change is admitted"
        );
    }
}
