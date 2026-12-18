//! Column packing of checkpoint rows: a run of rows as one self-contained payload in which each field is a column
//! of bit fields above the column's smallest value (frame of reference: Zukowski, Héman, Nes and Boncz,
//! *Super-Scalar RAM-CPU Cache Compression*, ICDE 2006), and a row that continues the entry of the row before it
//! carries its extent alone.
//!
//! A row has ten entry columns, the two halves of its allocation word (slot, then incarnation), the two halves
//! of its session (generation, then activated epoch), its version, deadline, lifetime, tail, extent index and
//! extent count, and three extent columns, the start, tail sectors and length of its extent's locator. A full
//! row carries its key and every column. A row whose key and entry fields equal those of the row before it in
//! the payload, but for an extent index one above that row's, is a continuation and carries the extent columns
//! alone.
//!
//! A payload of `n` rows, at most 65535, `m` of them full, every integer little-endian:
//!
//! - `0..2` holds `n` and `2..4` holds `m`; then one directory entry per column, entry columns first: the column's
//!   base, its smallest value, in the whole bytes its values' bits need, then its field width in one byte;
//! - the row flags in `ceil(n / 8)` bytes, bit `i % 8` of byte `i / 8` set when row `i` is full;
//! - the keys of the full rows in row order, 32 bytes each;
//! - each column's fields in directory order, `m` fields of an entry column and `n` of an extent column: a field
//!   is its value less the column's base in the column's width, the fields run from bit 0 of the column's first
//!   byte with no gap, and the column ends at a whole byte.
//!
//! Invariants owned by this module:
//!
//! - SELF-CONTAINED: a payload's first row is full, so [`unpack_rows`] reads every field of every row from the
//!   payload's own bytes, and losing one payload loses its own rows alone.
//! - LOSSLESS: [`unpack_rows`] of the bytes [`pack_rows`] wrote yields the rows `pack_rows` took, field for
//!   field, whatever value each field holds.
//! - ONE-ENCODING: [`unpack_rows`] admits a payload only when its bytes are what [`pack_rows`] writes for the
//!   rows it yields: each base is its column's smallest value, each width the bits of its column's widest
//!   field, every row that continues the row before it is a continuation, and every bit outside the fields is
//!   zero, through the end of the bytes the caller passes.
//! - FLOOR: every run of [`rows_floor`]`(room)` valid rows packs into `room` bytes, whatever the rows hold.

/// The fields of one checkpoint row: one extent of an entry beside the entry's fields. A valid row has an
/// `index` below its `count`, so its count is at least one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowFields {
    pub key: [u8; KEY],
    /// The record tag of the entry's allocation: its slot above its incarnation.
    pub allocation: u64,
    /// The session of the entry's record: its generation above its activated epoch.
    pub session: u64,
    pub version: u64,
    pub deadline_ns: u64,
    pub lifetime_ms: u32,
    pub tail: u16,
    /// The extent's index in its entry.
    pub index: u16,
    /// The entry's extent count.
    pub count: u16,
    /// The extent's locator bits.
    pub extent: u64,
}

/// What [`pack_rows`] wrote: the rows it took from the front of its input and the payload's length in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackedRows {
    pub rows: usize,
    pub bytes: usize,
}

/// Why [`unpack_rows`] refused a payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowsMalformed {
    /// The bytes end inside the directory, or before the end of the payload its counts and widths describe.
    Short,
    /// A count is zero, the full rows outnumber the rows, a width exceeds its column's bits or a base its
    /// column's largest value.
    Directory,
    /// The first row is a continuation, the flags count other than `m` full rows, or a bit outside the fields
    /// is set: a flag past row `n`, a column's padding, or a byte past the payload's end.
    Layout,
    /// A field's value exceeds its column's largest, or a row's index is not below its count, as with a count
    /// of zero.
    Row,
    /// The fields decode, and `pack_rows` writes other bytes for them: a base below its column's smallest
    /// value, a width above the bits of its column's widest field, or a full row that continues the row
    /// before it.
    Encoding,
    /// The allocator refused room for the rows.
    Memory,
}

/// Bytes of a row's key.
const KEY: usize = 32;

/// Bytes of the two counts that open a payload.
const COUNTS: usize = 4;

const COLUMNS: usize = 13;

/// The columns a continuation leaves out; the extent columns follow them.
const ENTRY_COLUMNS: usize = 10;

const SLOT: usize = 0;
const INCARNATION: usize = 1;
const GENERATION: usize = 2;
const EPOCH: usize = 3;
const VERSION: usize = 4;
const DEADLINE: usize = 5;
const LIFETIME: usize = 6;
const TAIL: usize = 7;
const INDEX: usize = 8;
const COUNT: usize = 9;
const START: usize = 10;
const SECTORS: usize = 11;
const LENGTH: usize = 12;

/// Bits of each column's values, in directory order. The two allocation columns and the two session columns
/// are the halves of one word each, and the three extent columns together are the locator's 64 bits.
const BITS: [u32; COLUMNS] = [32, 32, 32, 32, 64, 64, 32, 16, 16, 16, 37, 3, 24];

const _: () = assert!(BITS[START] + BITS[SECTORS] + BITS[LENGTH] == u64::BITS);

/// Bytes of a payload's counts and directory.
const DIRECTORY: usize = {
    let (mut bytes, mut column) = (COUNTS, 0);
    while column < COLUMNS {
        bytes += base_bytes(column) + 1;
        column += 1;
    }
    bytes
};

/// Bytes of `column`'s base in the directory.
const fn base_bytes(column: usize) -> usize {
    BITS[column].div_ceil(8) as usize
}

/// The largest value of `bits` bits, for `bits` from 1 to 64.
const fn top(bits: u32) -> u64 {
    u64::MAX >> (u64::BITS - bits)
}

/// Bytes of a payload of `rows` rows, `full` of them full, whose column `column` has fields of
/// `widths[column]` bits.
const fn size(rows: usize, full: usize, widths: &[u32; COLUMNS]) -> usize {
    let mut bytes = DIRECTORY + rows.div_ceil(8) + KEY * full;
    let mut column = 0;
    while column < COLUMNS {
        let fields = if column < ENTRY_COLUMNS { full } else { rows };
        bytes += (fields * widths[column] as usize).div_ceil(8);
        column += 1;
    }
    bytes
}

/// The rows every run of valid rows packs into `room` bytes at least: the most full rows a payload of `room`
/// bytes holds when every field takes its column's whole width. A prefix of any run packs into no more bytes
/// than as many such rows, so [`pack_rows`] takes at least this many rows of a run that holds them.
pub const fn rows_floor(room: usize) -> usize {
    let mut rows = 0;
    while rows < u16::MAX as usize && size(rows + 1, rows + 1, &BITS) <= room {
        rows += 1;
    }
    rows
}

/// The row's column values in directory order.
fn values(row: &RowFields) -> [u64; COLUMNS] {
    [
        row.allocation >> 32,
        row.allocation & top(32),
        row.session >> 32,
        row.session & top(32),
        row.version,
        row.deadline_ns,
        u64::from(row.lifetime_ms),
        u64::from(row.tail),
        u64::from(row.index),
        u64::from(row.count),
        row.extent & top(BITS[START]),
        row.extent >> BITS[START] & top(BITS[SECTORS]),
        row.extent >> (BITS[START] + BITS[SECTORS]),
    ]
}

/// Whether `row` continues the entry of `before`: the key and every entry field but the extent index match,
/// and the extent index is the next one. A valid `before` has an index below `u16::MAX`, so the sum does not
/// wrap for it.
fn continues(row: &RowFields, before: &RowFields) -> bool {
    row.index == before.index.wrapping_add(1)
        && (
            row.key,
            row.allocation,
            row.session,
            row.version,
            row.deadline_ns,
            row.lifetime_ms,
            row.tail,
            row.count,
        ) == (
            before.key,
            before.allocation,
            before.session,
            before.version,
            before.deadline_ns,
            before.lifetime_ms,
            before.tail,
            before.count,
        )
}

/// The counts of a run's rows, each column's smallest and largest value over the rows that carry it, and the
/// field width those give it: the bits of the largest less the smallest.
struct Shape {
    rows: usize,
    full: usize,
    low: [u64; COLUMNS],
    high: [u64; COLUMNS],
    widths: [u32; COLUMNS],
}

impl Shape {
    const EMPTY: Self = Self {
        rows: 0,
        full: 0,
        low: [u64::MAX; COLUMNS],
        high: [0; COLUMNS],
        widths: [0; COLUMNS],
    };

    /// Adds a row of `values`, which carries its entry columns when `full`, when the payload of the grown run
    /// fits `room` bytes, and returns whether it did; a refused row leaves the shape as it was. A run's first
    /// row is full, so a shape with a row has a value in every column.
    fn admit(&mut self, values: &[u64; COLUMNS], full: bool, room: usize) -> bool {
        let first = if full { 0 } else { ENTRY_COLUMNS };
        let mut widths = self.widths;
        for column in first..COLUMNS {
            let high = self.high[column].max(values[column]);
            let spread = high - self.low[column].min(values[column]);
            widths[column] = u64::BITS - spread.leading_zeros();
        }
        let (rows, full_rows) = (self.rows + 1, self.full + usize::from(full));
        // The payload is at most `most` bytes, since the flags and each column round up by less than a byte,
        // so the exact size is computed only for a run within those bytes of the room.
        let bits = |columns: &[u32]| columns.iter().sum::<u32>() as usize;
        let (entry, extent) = widths.split_at(ENTRY_COLUMNS);
        let fields = full_rows * bits(entry) + rows * bits(extent);
        let most = DIRECTORY + rows / 8 + 1 + KEY * full_rows + fields / 8 + COLUMNS;
        if most > room && size(rows, full_rows, &widths) > room {
            return false;
        }
        let carried = self.low.iter_mut().zip(&mut self.high).zip(values);
        for ((low, high), &value) in carried.skip(first) {
            *low = (*low).min(value);
            *high = (*high).max(value);
        }
        (self.rows, self.full, self.widths) = (rows, full_rows, widths);
        true
    }

    fn bytes(&self) -> usize {
        size(self.rows, self.full, &self.widths)
    }
}

/// The bit at which each column's fields start in a payload of `rows` rows, `full` of them full.
fn starts(rows: usize, full: usize, widths: &[u32; COLUMNS]) -> [usize; COLUMNS] {
    let mut byte = DIRECTORY + rows.div_ceil(8) + KEY * full;
    std::array::from_fn(|column| {
        let start = 8 * byte;
        let fields = if column < ENTRY_COLUMNS { full } else { rows };
        byte += (fields * widths[column] as usize).div_ceil(8);
        start
    })
}

/// The `width` bits of `bytes` from bit `bit` on, which lie inside `bytes`; zero for no bits.
#[inline(always)]
fn get(bytes: &[u8], bit: usize, width: u32) -> u64 {
    if width == 0 {
        return 0;
    }
    let (byte, shift) = (bit / 8, (bit % 8) as u32);
    match bytes[byte..].first_chunk::<8>() {
        Some(word) if shift + width <= u64::BITS => u64::from_le_bytes(*word) >> shift & top(width),
        // The field ends in a ninth byte, or `bytes` ends inside the eight.
        _ => {
            let rest = &bytes[byte..];
            let len = rest.len().min(16);
            let mut wide = [0; 16];
            wide[..len].copy_from_slice(&rest[..len]);
            (u128::from_le_bytes(wide) >> shift) as u64 & top(width)
        }
    }
}

/// Whether bit `row` of the row flags is set: the row is full.
#[inline(always)]
fn flagged(flags: &[u8], row: usize) -> bool {
    flags[row / 8] >> (row % 8) & 1 == 1
}

/// One column of a payload: where its fields lie and what they hold.
#[derive(Clone, Copy)]
struct Column {
    /// The bit at which the column's fields start.
    start: usize,
    width: u32,
    base: u64,
    /// The largest field whose value the column holds, the column's largest value less the base; a decode
    /// checks it and an encode leaves it zero.
    limit: u64,
}

/// Packs the longest prefix of `rows` that is valid, holds at most `u16::MAX` rows and fits `out`, as one
/// payload at the start of `out`, and returns the rows it took and the payload's length. The call writes the
/// payload's bytes alone, so a caller that needs ONE-ENCODING's zeros behind them clears the rest of `out`.
/// `None`, with `out` as it was, when the first row is invalid, `rows` is empty or `out` holds no one-row
/// payload.
pub fn pack_rows(rows: &[RowFields], out: &mut [u8]) -> Option<PackedRows> {
    let mut shape = Shape::EMPTY;
    for (at, row) in rows.iter().enumerate().take(usize::from(u16::MAX)) {
        if row.index >= row.count {
            break;
        }
        let full = at == 0 || !continues(row, &rows[at - 1]);
        if !shape.admit(&values(row), full, out.len()) {
            break;
        }
    }
    if shape.rows == 0 {
        return None;
    }
    let (rows, bytes) = (&rows[..shape.rows], shape.bytes());
    let out = &mut out[..bytes];
    out.fill(0);
    out[..2].copy_from_slice(&(shape.rows as u16).to_le_bytes());
    out[2..COUNTS].copy_from_slice(&(shape.full as u16).to_le_bytes());
    let mut at = COUNTS;
    for column in 0..COLUMNS {
        let base = base_bytes(column);
        out[at..at + base].copy_from_slice(&shape.low[column].to_le_bytes()[..base]);
        out[at + base] = shape.widths[column] as u8;
        at += base + 1;
    }
    let flags_end = DIRECTORY + shape.rows.div_ceil(8);
    let (lead, columns) = out.split_at_mut(flags_end + KEY * shape.full);
    let (lead, keys) = lead.split_at_mut(flags_end);
    let mut keys = keys.as_chunks_mut::<KEY>().0.iter_mut();
    for (at, row) in rows.iter().enumerate() {
        if at == 0 || !continues(row, &rows[at - 1]) {
            lead[DIRECTORY + at / 8] |= 1 << (at % 8);
            // The shape counted this row full, so the keys have a place for it.
            if let Some(key) = keys.next() {
                *key = row.key;
            }
        }
    }
    let flags = &lead[DIRECTORY..];
    // The columns start where the keys end, and `starts` counts from the payload's start.
    let place = starts(shape.rows, shape.full, &shape.widths);
    let at = |column: usize| Column {
        start: place[column] - 8 * (flags_end + KEY * shape.full),
        width: shape.widths[column],
        base: shape.low[column],
        limit: 0,
    };
    let full = || {
        let carried = rows.iter().enumerate();
        carried.filter_map(|(at, row)| flagged(flags, at).then_some(row))
    };
    lay(columns, at(SLOT), full().map(|row| row.allocation >> 32));
    lay(
        columns,
        at(INCARNATION),
        full().map(|row| row.allocation & top(32)),
    );
    lay(columns, at(GENERATION), full().map(|row| row.session >> 32));
    lay(columns, at(EPOCH), full().map(|row| row.session & top(32)));
    lay(columns, at(VERSION), full().map(|row| row.version));
    lay(columns, at(DEADLINE), full().map(|row| row.deadline_ns));
    lay(
        columns,
        at(LIFETIME),
        full().map(|row| u64::from(row.lifetime_ms)),
    );
    lay(columns, at(TAIL), full().map(|row| u64::from(row.tail)));
    lay(columns, at(INDEX), full().map(|row| u64::from(row.index)));
    lay(columns, at(COUNT), full().map(|row| u64::from(row.count)));
    let all = || rows.iter().map(|row| row.extent);
    lay(
        columns,
        at(START),
        all().map(|extent| extent & top(BITS[START])),
    );
    let sectors = |extent: u64| extent >> BITS[START] & top(BITS[SECTORS]);
    lay(columns, at(SECTORS), all().map(sectors));
    let length = |extent: u64| extent >> (BITS[START] + BITS[SECTORS]);
    lay(columns, at(LENGTH), all().map(length));
    Some(PackedRows {
        rows: shape.rows,
        bytes,
    })
}

/// Writes the fields of `column` behind each other into `out`, where the column's start counts from: each of
/// `values`, in order, less the column's base. The fields gather in one word that is written once it is
/// full, so no write reads back bytes an earlier field wrote.
#[inline(always)]
fn lay(out: &mut [u8], column: Column, values: impl Iterator<Item = u64>) {
    if column.width == 0 {
        return;
    }
    // A column starts at a whole byte. `bits` of `held`, fewer than 64, wait for their word.
    let (mut at, mut held, mut bits) = (column.start / 8, 0u64, 0);
    for value in values {
        let field = value - column.base;
        held |= field << bits;
        bits += column.width;
        if bits >= u64::BITS {
            out[at..at + 8].copy_from_slice(&held.to_le_bytes());
            at += 8;
            bits -= u64::BITS;
            // The field's top `bits` bits found no room in the word.
            held = match bits {
                0 => 0,
                _ => field >> (column.width - bits),
            };
        }
    }
    let rest = bits.div_ceil(8) as usize;
    out[at..at + rest].copy_from_slice(&held.to_le_bytes()[..rest]);
}

/// Gives each of `rows`, in order, its value of `column` through `set`, for a column whose fields have a width;
/// a column of none holds its base in every row and reads nothing. Returns whether a field's value passed the
/// column's largest, and whether the base or the width is other than [`pack_rows`]'s: no field is zero, or the
/// widest field has other bits than the width.
#[inline(always)]
fn spread(
    packed: &[u8],
    column: Column,
    rows: &mut [RowFields],
    set: impl Fn(&mut RowFields, u64),
) -> (bool, bool) {
    if column.width == 0 {
        return (false, false);
    }
    let (mut bit, mut union, mut zero, mut over) = (column.start, 0, false, false);
    for row in rows {
        let field = get(packed, bit, column.width);
        bit += column.width as usize;
        union |= field;
        zero |= field == 0;
        over |= field > column.limit;
        set(row, column.base.wrapping_add(field));
    }
    (
        over,
        !zero || u64::BITS - union.leading_zeros() != column.width,
    )
}

/// Appends the rows of the payload at the start of `payload` to `rows` and returns their count. The payload
/// ends where its counts and widths put its last column's end, and every byte of `payload` behind it is zero.
///
/// # Errors
///
/// A [`RowsMalformed`] for bytes that are no payload of [`pack_rows`] followed by zeros, by the first class
/// that applies in this order: `Short` or `Directory` for the counts and the directory in their byte order,
/// `Short` for the payload's length, `Layout`, `Memory`, `Row`, `Encoding`. A refusal leaves `rows` as it
/// was.
pub fn unpack_rows(payload: &[u8], rows: &mut Vec<RowFields>) -> Result<usize, RowsMalformed> {
    let directory = payload.get(..DIRECTORY).ok_or(RowsMalformed::Short)?;
    let count = |at: usize| usize::from(u16::from_le_bytes([directory[at], directory[at + 1]]));
    let (total, full) = (count(0), count(2));
    if full == 0 || full > total {
        return Err(RowsMalformed::Directory);
    }
    let (mut base, mut widths) = ([0; COLUMNS], [0; COLUMNS]);
    let mut at = COUNTS;
    for column in 0..COLUMNS {
        let len = base_bytes(column);
        let mut word = [0; 8];
        word[..len].copy_from_slice(&directory[at..at + len]);
        base[column] = u64::from_le_bytes(word);
        widths[column] = u32::from(directory[at + len]);
        at += len + 1;
        if widths[column] > BITS[column] || base[column] > top(BITS[column]) {
            return Err(RowsMalformed::Directory);
        }
    }
    let (packed, unused) = payload
        .split_at_checked(size(total, full, &widths))
        .ok_or(RowsMalformed::Short)?;
    let flags = &packed[DIRECTORY..DIRECTORY + total.div_ceil(8)];
    let set: usize = flags.iter().map(|byte| byte.count_ones() as usize).sum();
    // The last flag byte's bits past row `total` belong to no row.
    let past = total % 8 != 0 && flags[flags.len() - 1] >> (total % 8) != 0;
    let place = starts(total, full, &widths);
    // A column's fields end inside its last byte, and the bits behind them are its padding.
    let padded = (0..COLUMNS).any(|column| {
        let fields = if column < ENTRY_COLUMNS { full } else { total };
        let end = place[column] + fields * widths[column] as usize;
        get(packed, end, (end.next_multiple_of(8) - end) as u32) != 0
    });
    if !flagged(flags, 0) || set != full || past || padded || unused.iter().any(|&byte| byte != 0) {
        return Err(RowsMalformed::Layout);
    }
    rows.try_reserve(total).map_err(|_| RowsMalformed::Memory)?;
    let from = rows.len();
    // A column of no width holds its base in every row, so each full row starts from those bases and the
    // columns with a width add their values to it.
    let held = |column: usize| if widths[column] == 0 { base[column] } else { 0 };
    let blank = RowFields {
        key: [0; KEY],
        allocation: held(SLOT) << 32 | held(INCARNATION),
        session: held(GENERATION) << 32 | held(EPOCH),
        version: held(VERSION),
        deadline_ns: held(DEADLINE),
        lifetime_ms: held(LIFETIME) as u32,
        tail: held(TAIL) as u16,
        index: held(INDEX) as u16,
        count: held(COUNT) as u16,
        extent: held(START)
            | held(SECTORS) << BITS[START]
            | held(LENGTH) << (BITS[START] + BITS[SECTORS]),
    };
    let keys = &packed[DIRECTORY + flags.len()..][..KEY * full];
    rows.extend(
        keys.as_chunks::<KEY>()
            .0
            .iter()
            .map(|key| RowFields { key: *key, ..blank }),
    );
    let column = |column: usize| Column {
        start: place[column],
        width: widths[column],
        base: base[column],
        limit: top(BITS[column]) - base[column],
    };
    // The full rows first, side by side: the entry columns hold one field for each.
    let heads = &mut rows[from..];
    let entry = [
        spread(packed, column(SLOT), heads, |row, slot| {
            row.allocation |= slot << 32
        }),
        spread(packed, column(INCARNATION), heads, |row, incarnation| {
            row.allocation |= incarnation
        }),
        spread(packed, column(GENERATION), heads, |row, generation| {
            row.session |= generation << 32
        }),
        spread(packed, column(EPOCH), heads, |row, epoch| {
            row.session |= epoch
        }),
        spread(packed, column(VERSION), heads, |row, value| {
            row.version = value
        }),
        spread(packed, column(DEADLINE), heads, |row, value| {
            row.deadline_ns = value
        }),
        spread(packed, column(LIFETIME), heads, |row, value| {
            row.lifetime_ms = value as u32
        }),
        spread(packed, column(TAIL), heads, |row, value| {
            row.tail = value as u16
        }),
        spread(packed, column(INDEX), heads, |row, value| {
            row.index = value as u16
        }),
        spread(packed, column(COUNT), heads, |row, value| {
            row.count = value as u16
        }),
    ];
    if full < total {
        // Each full row moves to its place with its continuations behind it, last entry first: the entry of
        // full row `head` starts at a row at or after `head`, so no move covers a full row still to move.
        rows.resize(from + total, blank);
        let fresh = &mut rows[from..];
        let (mut end, mut head) = (total, full);
        while end > 0 {
            let mut first = end - 1;
            while !flagged(flags, first) {
                first -= 1;
            }
            head -= 1;
            let opening = fresh[head];
            for (step, row) in fresh[first..end].iter_mut().enumerate() {
                *row = RowFields {
                    index: opening.index.wrapping_add(step as u16),
                    ..opening
                };
            }
            end = first;
        }
    }
    let fresh = &mut rows[from..];
    let extent = [
        spread(packed, column(START), fresh, |row, start| {
            row.extent |= start
        }),
        spread(packed, column(SECTORS), fresh, |row, sectors| {
            row.extent |= sectors << BITS[START];
        }),
        spread(packed, column(LENGTH), fresh, |row, length| {
            row.extent |= length << (BITS[START] + BITS[SECTORS]);
        }),
    ];
    let mut over = entry.iter().chain(&extent).any(|&(over, _)| over);
    let mut loose = entry.iter().chain(&extent).any(|&(_, loose)| loose);
    for at in 0..total {
        let row = &fresh[at];
        over |= row.index >= row.count;
        loose |= at > 0 && flagged(flags, at) && continues(row, &fresh[at - 1]);
    }
    if over || loose {
        rows.truncate(from);
        return Err(if over {
            RowsMalformed::Row
        } else {
            RowsMalformed::Encoding
        });
    }
    Ok(total)
}
