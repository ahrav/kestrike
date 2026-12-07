//! [`member`] reads one named member of a zip archive held whole in memory: the end record, the
//! central directory it names, the member's local header and the member's data, stored or deflated.
//! The method, the flags, the sizes and the CRC-32 come from the central entry, so a member written
//! with a data descriptor can be read. [`member`] checks each stated length, offset and count against
//! the slice's end before it reads the bytes they name.

use std::fmt;

use crate::text::Text;

/// The largest stated or decoded member that [`member`] reads.
const MEMBER_BOUND: usize = 1 << 20;
/// The largest stated central directory that [`member`] reads.
const DIRECTORY_BOUND: usize = 16 << 20;

const END_RECORD: usize = 22;
const END_SIGNATURE: &[u8] = b"PK\x05\x06";
const SEARCHED: usize = (1 << 16) + END_RECORD;
const LOCATOR: usize = 20;
const LOCATOR_SIGNATURE: &[u8] = b"PK\x06\x07";
const CENTRAL: usize = 46;
const CENTRAL_SIGNATURE: &[u8] = b"PK\x01\x02";
const LOCAL: usize = 30;
const LOCAL_SIGNATURE: &[u8] = b"PK\x03\x04";
const NEWEST_VERSION: u8 = 63;
const WIDE: u32 = u32::MAX;
const WIDE_EXTRA: u16 = 1;
const ENCRYPTED: u16 = 1;
const PATCHED: u16 = 1 << 5;
const STRONG: u16 = 1 << 6;
const UTF8_NAME: u16 = 1 << 11;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;
const BZIP2: u16 = 12;
const LZMA: u16 = 14;

/// The error [`member`] returns, with its message on one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Archive {
    /// A missing end record, a truncated or mislabelled header, a corrupt extra field, a central name
    /// that differs from the local header's name, overlapping entries or a CRC-32 mismatch.
    Bad(String),
    /// No central entry holds the name.
    Missing(String),
    /// An offset before the archive's first byte: the central directory's start, or the member's
    /// local header once the directory's shift is added.
    Os(String),
    /// A 64-bit end record locator, an extra block of id 1 on an entry that states a size or an offset
    /// of 0xFFFFFFFF, method 12 or 14, a member's central or local name with a byte above 0x7F, a
    /// stated directory above 16 MiB, or a member that states or inflates to more than 1 MiB.
    Refused(String),
    /// An extract version above 63, invalid UTF-8 in a central name under flag bit 11, flag bit 0, 5
    /// or 6 of the member, a method other than 0, 8, 12 and 14, an invalid deflate stream, or data that
    /// passes the archive's end and gives fewer bytes than the member's stated size.
    Uncaught(String),
}

impl fmt::Display for Archive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bad(line)
            | Self::Missing(line)
            | Self::Os(line)
            | Self::Refused(line)
            | Self::Uncaught(line) => f.write_str(line),
        }
    }
}

impl std::error::Error for Archive {}

/// One central entry: `name` is the whole name as the directory holds it, cut at the directory's end,
/// and `offset` is the local header's offset with the directory's shift added.
struct Entry<'a> {
    name: &'a [u8],
    flags: u16,
    method: u16,
    crc: u32,
    compressed: u32,
    size: u32,
    offset: i64,
}

fn le16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn le32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn bad(line: &str) -> Archive {
    Archive::Bad(line.to_owned())
}

fn uncaught(line: &str) -> Archive {
    Archive::Uncaught(line.to_owned())
}

fn repr(bytes: &[u8]) -> String {
    Text::from(String::from_utf8_lossy(bytes).into_owned()).repr()
}

/// `member` extracts `name` from the complete archive bytes. The member is the last central entry
/// whose name, cut at its first NUL byte, equals `name` byte for byte; its data follows the local
/// header that the entry's offset, adjusted by the directory's shift, locates. `member` truncates the
/// stored or inflated data to the entry's size and verifies the result against the entry's CRC-32.
/// `member` operates entirely in memory.
///
/// # Errors
///
/// The checks run in this order, and the first that fails gives the error: the end record, the
/// locator, the directory's bound and its start; every central entry, whichever entry holds the
/// name, ahead of `Missing`; the member's stated sizes; the local header's offset, its 30 bytes, its
/// signature, flag bits 5 and 6, the names' bytes outside ASCII, the names' comparison, the overlap
/// check and flag bit 0; the method; inflation for method 8; the truncated-data check; the CRC-32.
/// The shift is the directory's start in the slice less the start the end record states.
pub fn member(archive: &[u8], name: &str) -> Result<Vec<u8>, Archive> {
    let location = end_record(archive).ok_or_else(|| bad("File is not a zip file"))?;
    if location >= LOCATOR && archive[location - LOCATOR..].starts_with(LOCATOR_SIGNATURE) {
        return Err(Archive::Refused(
            "the archive holds a 64-bit end record locator".to_owned(),
        ));
    }
    let record = &archive[location..];
    let stated = le32(record, 12) as usize;
    if stated > DIRECTORY_BOUND {
        return Err(Archive::Refused(format!(
            "the central directory states {stated} bytes, past the bound of {DIRECTORY_BOUND}"
        )));
    }
    let Some(start) = location.checked_sub(stated) else {
        return Err(Archive::Os(format!(
            "the central directory of {stated} bytes starts before the archive's first byte"
        )));
    };
    let shift = start as i64 - i64::from(le32(record, 16));
    let entries = directory(&archive[start..location], shift)?;
    let at = entries
        .iter()
        .rposition(|entry| key(entry.name) == name.as_bytes())
        .ok_or_else(|| {
            Archive::Missing(format!(
                "There is no item named {} in the archive",
                Text::from(name).repr()
            ))
        })?;
    let entry = &entries[at];
    if entry.compressed as usize > MEMBER_BOUND || entry.size as usize > MEMBER_BOUND {
        return Err(Archive::Refused(format!(
            "the member states {} compressed and {} whole bytes, past the bound of {MEMBER_BOUND}",
            entry.compressed, entry.size
        )));
    }
    let data = local(archive, entry, bound(&entries, at, start))?;
    let size = entry.size as usize;
    let (mut bytes, finished) = match entry.method {
        STORED => (data[..data.len().min(size)].to_vec(), false),
        DEFLATED => inflate(data)?,
        BZIP2 | LZMA => {
            return Err(Archive::Refused(format!(
                "the member's method {} is left unread",
                entry.method
            )));
        }
        method => {
            return Err(Archive::Uncaught(format!(
                "the method {method} is unsupported"
            )));
        }
    };
    let whole = data.len() == entry.compressed as usize;
    if !whole && !finished && (data.is_empty() || bytes.len() < size) {
        return Err(uncaught("the member's data passes the archive's end"));
    }
    bytes.truncate(size);
    if crc32(&bytes) != entry.crc {
        return Err(Archive::Bad(format!(
            "Bad CRC-32 for file {}",
            Text::from(name).repr()
        )));
    }
    Ok(bytes)
}

fn end_record(archive: &[u8]) -> Option<usize> {
    let last = archive.len().checked_sub(END_RECORD)?;
    let tail = &archive[last..];
    if tail.starts_with(END_SIGNATURE) && tail[20..] == [0, 0] {
        return Some(last);
    }
    let from = archive.len().saturating_sub(SEARCHED);
    let found = archive[from..]
        .windows(END_SIGNATURE.len())
        .rposition(|window| window == END_SIGNATURE)?;
    Some(from + found).filter(|&at| at <= last)
}

fn key(name: &[u8]) -> &[u8] {
    name.iter()
        .position(|&byte| byte == 0)
        .map_or(name, |at| &name[..at])
}

fn directory(directory: &[u8], shift: i64) -> Result<Vec<Entry<'_>>, Archive> {
    let cut = |from: usize, length: usize| {
        &directory[from.min(directory.len())..from.saturating_add(length).min(directory.len())]
    };
    let mut entries = Vec::new();
    let mut at = 0;
    while at < directory.len() {
        let header = at
            .checked_add(CENTRAL)
            .and_then(|end| directory.get(at..end))
            .ok_or_else(|| bad("Truncated central directory"))?;
        if !header.starts_with(CENTRAL_SIGNATURE) {
            return Err(bad("Bad magic number for central directory"));
        }
        let flags = le16(header, 8);
        let [named, extended, commented] =
            [28, 30, 32].map(|field| usize::from(le16(header, field)));
        let name = cut(at + CENTRAL, named);
        let extra = cut(at + CENTRAL + named, extended);
        if flags & UTF8_NAME != 0 && std::str::from_utf8(name).is_err() {
            return Err(uncaught("a name under the UTF-8 flag is no UTF-8"));
        }
        if header[6] > NEWEST_VERSION {
            return Err(Archive::Uncaught(format!(
                "an entry needs the extract version {}",
                header[6]
            )));
        }
        let [crc, compressed, size, offset] = [16, 20, 24, 42].map(|field| le32(header, field));
        let wide = [compressed, size, offset].contains(&WIDE);
        extra_blocks(extra, wide)?;
        entries.push(Entry {
            name,
            flags,
            method: le16(header, 10),
            crc,
            compressed,
            size,
            offset: i64::from(offset) + shift,
        });
        at += CENTRAL + named + extended + commented;
    }
    Ok(entries)
}

fn extra_blocks(mut extra: &[u8], wide: bool) -> Result<(), Archive> {
    while extra.len() >= 4 {
        let (id, length) = (le16(extra, 0), usize::from(le16(extra, 2)));
        if length + 4 > extra.len() {
            return Err(Archive::Bad(format!(
                "Corrupt extra field {id:04x} (size={length})"
            )));
        }
        if id == WIDE_EXTRA && wide {
            return Err(Archive::Refused(
                "an entry holds a 64-bit extra block".to_owned(),
            ));
        }
        extra = &extra[4 + length..];
    }
    Ok(())
}

/// `bound` gives the offset the member's data must end at or ahead of: the smallest local offset above
/// the member's, or the directory's start where none stands above it. Where an earlier entry stands at
/// the member's offset, the bound is that offset, so a member whose header an earlier entry shares
/// reads as overlapped.
fn bound(entries: &[Entry<'_>], at: usize, start: usize) -> i64 {
    let offset = entries[at].offset;
    if entries[..at].iter().any(|entry| entry.offset == offset) {
        return offset;
    }
    entries
        .iter()
        .map(|entry| entry.offset)
        .filter(|&other| other > offset)
        .min()
        .unwrap_or(start as i64)
}

fn local<'a>(archive: &'a [u8], entry: &Entry<'_>, bound: i64) -> Result<&'a [u8], Archive> {
    if entry.offset < 0 {
        return Err(Archive::Os(format!(
            "the member's local header stands {} bytes before the archive's first byte",
            entry.offset.unsigned_abs()
        )));
    }
    let header = usize::try_from(entry.offset)
        .ok()
        .and_then(|offset| archive.get(offset..offset.checked_add(LOCAL)?))
        .ok_or_else(|| bad("Truncated file header"))?;
    let offset = entry.offset as usize;
    if !header.starts_with(LOCAL_SIGNATURE) {
        return Err(bad("Bad magic number for file header"));
    }
    let named = offset + LOCAL + usize::from(le16(header, 26));
    let name = &archive[offset + LOCAL..named.min(archive.len())];
    let start = (named + usize::from(le16(header, 28))).min(archive.len());
    if entry.flags & PATCHED != 0 {
        return Err(uncaught(
            "the member holds compressed patched data (flag bit 5)",
        ));
    }
    if entry.flags & STRONG != 0 {
        return Err(uncaught("the member holds strong encryption (flag bit 6)"));
    }
    if !entry.name.is_ascii() || !name.is_ascii() {
        return Err(Archive::Refused(format!(
            "the member's names {} and {} hold a byte outside ASCII",
            repr(entry.name),
            repr(name)
        )));
    }
    if name != entry.name {
        return Err(Archive::Bad(format!(
            "File name in directory {} and header b{} differ.",
            repr(entry.name),
            repr(name)
        )));
    }
    let end = start as i64 + i64::from(entry.compressed);
    if end > bound {
        return Err(Archive::Bad(format!(
            "Overlapped entries: {} (possible zip bomb)",
            repr(entry.name)
        )));
    }
    if entry.flags & ENCRYPTED != 0 {
        return Err(uncaught("the member is encrypted (flag bit 0)"));
    }
    let stop = usize::try_from(end).map_or(archive.len(), |end| end.min(archive.len()));
    Ok(&archive[start..stop])
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut at = 0;
    while at < 256 {
        let mut value = at as u32;
        let mut turn = 0;
        while turn < 8 {
            value = if value & 1 == 0 {
                value >> 1
            } else {
                0xEDB8_8320 ^ (value >> 1)
            };
            turn += 1;
        }
        table[at] = value;
        at += 1;
    }
    table
};

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |crc, &byte| {
        CRC_TABLE[((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8)
    })
}

/// `Ended` is the input's end inside the stream; the bytes decoded up to it stand as the output.
enum Stop {
    Ended,
    Invalid(&'static str),
    Bound,
}

/// `inflate` decodes a raw deflate stream with a window of 32 KiB and returns its bytes with `true`
/// where the final block ends inside `input`, or the bytes decoded up to the input's end with `false`.
fn inflate(input: &[u8]) -> Result<(Vec<u8>, bool), Archive> {
    let mut output = Vec::new();
    let mut bits = Bits {
        input,
        at: 0,
        hold: 0,
        held: 0,
    };
    match blocks(&mut bits, &mut output) {
        Ok(()) => Ok((output, true)),
        Err(Stop::Ended) => Ok((output, false)),
        Err(Stop::Invalid(why)) => Err(Archive::Uncaught(format!(
            "the member's deflate stream is invalid: {why}"
        ))),
        Err(Stop::Bound) => Err(Archive::Refused(format!(
            "the member inflates past the bound of {MEMBER_BOUND} bytes"
        ))),
    }
}

/// Bits in the order a deflate stream packs them: each byte's low bit first.
struct Bits<'a> {
    input: &'a [u8],
    at: usize,
    hold: u32,
    held: u32,
}

impl Bits<'_> {
    fn bit(&mut self) -> Result<u32, Stop> {
        if self.held == 0 {
            self.hold = u32::from(*self.input.get(self.at).ok_or(Stop::Ended)?);
            self.at += 1;
            self.held = 8;
        }
        let bit = self.hold & 1;
        self.hold >>= 1;
        self.held -= 1;
        Ok(bit)
    }

    fn bits(&mut self, count: u32) -> Result<usize, Stop> {
        let mut value = 0;
        for shift in 0..count {
            value |= (self.bit()? as usize) << shift;
        }
        Ok(value)
    }

    /// `byte` reads the next whole byte; a stored block calls it once `held` is 0.
    fn byte(&mut self) -> Result<u8, Stop> {
        let byte = *self.input.get(self.at).ok_or(Stop::Ended)?;
        self.at += 1;
        Ok(byte)
    }
}

fn push(output: &mut Vec<u8>, byte: u8) -> Result<(), Stop> {
    if output.len() == MEMBER_BOUND {
        return Err(Stop::Bound);
    }
    output.push(byte);
    Ok(())
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

fn fixed_codes() -> (Code, Code) {
    let mut literals = [8; 288];
    literals[144..256].fill(9);
    literals[256..280].fill(7);
    let lengths = Code::new(&literals, Alphabet::Data)
        .expect("the fixed literal lengths form a complete code");
    let distances = Code::new(&[5; 32], Alphabet::Data)
        .expect("the fixed distance lengths form a complete code");
    (lengths, distances)
}

fn blocks(bits: &mut Bits<'_>, output: &mut Vec<u8>) -> Result<(), Stop> {
    let mut fixed = None;
    loop {
        let last = bits.bit()? == 1;
        match bits.bits(2)? {
            0 => stored(bits, output)?,
            1 => {
                let (lengths, distances) = fixed.get_or_insert_with(fixed_codes);
                codes(bits, output, lengths, distances)?;
            }
            2 => {
                let (lengths, distances) = tables(bits)?;
                codes(bits, output, &lengths, &distances)?;
            }
            _ => return Err(Stop::Invalid("invalid block type")),
        }
        if last {
            return Ok(());
        }
    }
}

fn stored(bits: &mut Bits<'_>, output: &mut Vec<u8>) -> Result<(), Stop> {
    bits.held = 0;
    let mut header = [0; 4];
    for byte in &mut header {
        *byte = bits.byte()?;
    }
    let length = u16::from_le_bytes([header[0], header[1]]);
    if length != !u16::from_le_bytes([header[2], header[3]]) {
        return Err(Stop::Invalid("invalid stored block lengths"));
    }
    for _ in 0..length {
        push(output, bits.byte()?)?;
    }
    Ok(())
}

fn codes(
    bits: &mut Bits<'_>,
    output: &mut Vec<u8>,
    lengths: &Code,
    distances: &Code,
) -> Result<(), Stop> {
    loop {
        let symbol = usize::from(lengths.decode(bits, "invalid literal/length code")?);
        if symbol < 256 {
            push(output, symbol as u8)?;
            continue;
        }
        if symbol == 256 {
            return Ok(());
        }
        let index = symbol - 257;
        if index >= LENGTH_BASE.len() {
            return Err(Stop::Invalid("invalid literal/length code"));
        }
        let length = usize::from(LENGTH_BASE[index]) + bits.bits(LENGTH_EXTRA[index].into())?;
        let code = usize::from(distances.decode(bits, "invalid distance code")?);
        if code >= DISTANCE_BASE.len() {
            return Err(Stop::Invalid("invalid distance code"));
        }
        let distance = usize::from(DISTANCE_BASE[code]) + bits.bits(DISTANCE_EXTRA[code].into())?;
        if distance > output.len() {
            return Err(Stop::Invalid("invalid distance too far back"));
        }
        for _ in 0..length {
            let byte = output[output.len() - distance];
            push(output, byte)?;
        }
    }
}

fn tables(bits: &mut Bits<'_>) -> Result<(Code, Code), Stop> {
    let literals = bits.bits(5)? + 257;
    let distances = bits.bits(5)? + 1;
    let counted = bits.bits(4)? + 4;
    if literals > 286 || distances > 30 {
        return Err(Stop::Invalid("too many length or distance symbols"));
    }
    let mut order = [0; 19];
    for &symbol in &LENGTH_ORDER[..counted] {
        order[symbol] = bits.bits(3)? as u8;
    }
    let code = Code::new(&order, Alphabet::CodeLength);
    let code = code.ok_or(Stop::Invalid("invalid code lengths set"))?;
    let total = literals + distances;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let symbol = if code.longest == 0 {
            bits.bit()?;
            0
        } else {
            code.decode(bits, "invalid code lengths set")?
        };
        let (repeat, length) = match symbol {
            0..=15 => (1, symbol as u8),
            16 => {
                let repeat = 3 + bits.bits(2)?;
                let previous = lengths.last().copied();
                (
                    repeat,
                    previous.ok_or(Stop::Invalid("invalid bit length repeat"))?,
                )
            }
            17 => (3 + bits.bits(3)?, 0),
            _ => (11 + bits.bits(7)?, 0),
        };
        if lengths.len() + repeat > total {
            return Err(Stop::Invalid("invalid bit length repeat"));
        }
        lengths.resize(lengths.len() + repeat, length);
    }
    if lengths[256] == 0 {
        return Err(Stop::Invalid("invalid code -- missing end-of-block"));
    }
    let literal = Code::new(&lengths[..literals], Alphabet::Data);
    let literal = literal.ok_or(Stop::Invalid("invalid literal/lengths set"))?;
    let distance = Code::new(&lengths[literals..], Alphabet::Data);
    Ok((
        literal,
        distance.ok_or(Stop::Invalid("invalid distances set"))?,
    ))
}

/// The alphabet a [`Code`] decodes: code-length symbols, or literal, length and distance symbols,
/// whose sets may hold one code of one bit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Alphabet {
    CodeLength,
    Data,
}

/// A canonical Huffman code: `counts[n]` codes of `n` bits for `n` from 1 to 15, `counts[0]` the
/// number of symbols with length zero, and `symbols` in canonical code order.
struct Code {
    counts: [u16; 16],
    symbols: Vec<u16>,
    longest: usize,
}

impl Code {
    /// `new` builds the code of `lengths`, each below 16. It returns `None` for an over-subscribed
    /// set, and for an incomplete set other than an empty one and, under [`Alphabet::Data`], one code
    /// of one bit.
    fn new(lengths: &[u8], alphabet: Alphabet) -> Option<Self> {
        let mut counts = [0; 16];
        for &length in lengths {
            counts[usize::from(length)] += 1;
        }
        let longest = (1..16).rev().find(|&n| counts[n] != 0).unwrap_or(0);
        let mut left = 1_i32;
        for &count in &counts[1..] {
            left = (left << 1) - i32::from(count);
            if left < 0 {
                return None;
            }
        }
        if longest > 0 && left > 0 && !(alphabet == Alphabet::Data && longest == 1) {
            return None;
        }
        let mut symbols = Vec::with_capacity(lengths.len());
        for n in 1..16 {
            for (symbol, &length) in lengths.iter().enumerate() {
                if usize::from(length) == n {
                    symbols.push(symbol as u16);
                }
            }
        }
        Some(Self {
            counts,
            symbols,
            longest,
        })
    }

    /// `decode` reads at most `longest.max(1)` bits. If the bits match no code, it returns
    /// `Err(Stop::Invalid(invalid))`.
    fn decode(&self, bits: &mut Bits<'_>, invalid: &'static str) -> Result<u16, Stop> {
        let (mut code, mut first, mut index) = (0_i32, 0_i32, 0_usize);
        for n in 1..=self.longest.max(1) {
            code |= bits.bit()? as i32;
            let count = i32::from(self.counts[n]);
            if code - count < first {
                return Ok(self.symbols[index + (code - first) as usize]);
            }
            index += count as usize;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(Stop::Invalid(invalid))
    }
}

#[cfg(test)]
#[path = "archive_tests.rs"]
mod tests;
