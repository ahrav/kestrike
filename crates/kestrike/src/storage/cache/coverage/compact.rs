//! A compact form of a coverage page's blocked set: each key stands as a mark, the leading bits of its keyed
//! fingerprint, and the marks of a page as a Golomb-Rice coded set (Golomb, *Run-Length Encodings*, 1966; Putze,
//! Sanders and Singler, *Cache-, Hash- and Space-Efficient Bloom Filters*, 2007).
//!
//! A [`Run`] blocks the versions `low..=high` of every key whose mark it holds. Two keys chosen independently of
//! the fingerprint's key pair share a mark of `bits` bits with a probability of about `2^-bits`, and a page of
//! runs then blocks, for each of the two, the versions that the other's entries hold. So a compact page blocks a
//! superset of what the page of whole keys blocks, and a pair it blocks beyond that set costs a refused fill and
//! never a stale read. A page stores this mark in the key's place; the 32-bit mark of the fencing's key hash
//! stands in a tenure's memory alone and is another value.
//!
//! Layout of an encoded page, with every count as an unsigned LEB128 number in its shortest form:
//!
//! - Byte 0 holds `bits`, the width of a mark, 1 to 64, and byte 1 holds `k`, the Rice parameter, at most 63.
//! - Two counts follow: the distinct marks, then the bytes of the bit section.
//! - The bit section holds, for each mark in ascending order: its distance past the mark before it, less one, or
//!   the mark itself for the first, as `distance >> k` one bits, a zero bit and the distance's low `k` bits; the
//!   count of its runs less one, as that many one bits and a zero bit; and for each of its runs one bit, set
//!   where the run's `high` is `u64::MAX`. Bits fill each byte from its high bit, and the unused bits of the
//!   section's last byte are zero.
//! - The byte section holds, for each run in order: `low` less its floor, which is 0 for a mark's first run and
//!   the earlier run's `high` plus 2 for a later one; and, where `high` is below `u64::MAX`, `high` less `low`.
//!
//! The module owns:
//!
//! - SUPERSET: a caller gives each entry `(key, low..=high)` as a run of the key's mark ([`mark_of`]).
//!   [`runs_of`] joins the runs of one mark that overlap or touch into their union and drops no version, so
//!   [`blocks`] answers `true` for every version of every key that an entry holds, and `false` for a mark and a
//!   version that no entry of that mark holds.
//! - ONE-FORM: [`encode`] takes runs in the form [`runs_of`] gives: marks below `2^bits`, ascending, and in one
//!   mark runs ascending with at least one version between two of them. [`decode`] returns runs in that form
//!   alone and refuses a page whose runs stand outside it, so `decode(encode(runs))` is `runs`.
//! - BOUNDED-DECODE: [`decode`] reads each bit and each byte of its input at most once and reserves room for no
//!   more runs than the input has bytes, whatever counts the input states.

/// The versions `low..=high` of every key whose mark is `mark`. Runs order by mark, then by `low`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Run {
    pub mark: u64,
    pub low: u64,
    pub high: u64,
}

/// The largest Rice parameter: a distance's low bits are taken with a shift below the word's width.
const K_MOST: u32 = 63;

/// The mark of a key by its fingerprint: the fingerprint's leading `bits` bits, for `bits` from 1 to 64.
///
/// # Panics
///
/// For a `bits` outside 1 to 64, a width no fingerprint has.
pub fn mark_of(fingerprint: u64, bits: u32) -> u64 {
    assert!((1..=64).contains(&bits), "a mark holds 1 to 64 bits");
    fingerprint >> (64 - bits)
}

/// The runs of `entries`, each a key's mark with an inclusive interval of its versions, in the form [`encode`]
/// takes. An entry whose `low` is above its `high` holds no version and gives no run.
pub fn runs_of(entries: impl Iterator<Item = Run>) -> Vec<Run> {
    let mut runs: Vec<Run> = entries.filter(|run| run.low <= run.high).collect();
    runs.sort_unstable();
    let mut joined: Vec<Run> = Vec::with_capacity(runs.len());
    for run in runs {
        match joined.last_mut() {
            // Sorted by `low` within a mark, a run that starts at most one version past the last one's end
            // overlaps or touches it, and the two hold exactly the versions of their hull.
            Some(last) if last.mark == run.mark && run.low <= last.high.saturating_add(1) => {
                last.high = last.high.max(run.high);
            }
            _ => joined.push(run),
        }
    }
    joined
}

/// Whether `runs`, in the form [`runs_of`] gives, hold `version` under `mark`.
pub fn blocks(runs: &[Run], mark: u64, version: u64) -> bool {
    let from = runs.partition_point(|run| run.mark < mark);
    runs[from..]
        .iter()
        .take_while(|run| run.mark == mark)
        .any(|run| run.low <= version && version <= run.high)
}

/// Whether `runs` stand in the one form [`encode`] takes for marks of `bits` bits.
fn formed(runs: &[Run], bits: u32) -> bool {
    let within = |run: &Run| bits == 64 || run.mark >> bits == 0;
    runs.iter().all(|run| run.low <= run.high && within(run))
        && runs.windows(2).all(|pair| {
            let (before, after) = (pair[0], pair[1]);
            before.mark < after.mark
                || (before.mark == after.mark
                    && before
                        .high
                        .checked_add(2)
                        .is_some_and(|floor| floor <= after.low))
        })
}

/// Appends `value` as an unsigned LEB128 number in its shortest form.
fn put_count(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// The unsigned LEB128 number at the head of `bytes` and the bytes behind it, or `None` where the bytes end
/// inside it, where it passes a `u64` or where it is not in its shortest form.
fn take_count(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let mut value = 0u64;
    for (at, &byte) in bytes.iter().enumerate().take(10) {
        let part = u64::from(byte & 0x7f);
        // The tenth byte holds bit 63 alone.
        if at == 9 && part > 1 {
            return None;
        }
        value |= part << (7 * at);
        if byte & 0x80 == 0 {
            // A last byte of zero behind another byte states a longer form of a smaller number.
            return (at == 0 || byte != 0).then_some((value, &bytes[at + 1..]));
        }
    }
    None
}

/// A bit section under construction: bits fill each byte from its high bit.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    /// The bits no byte holds yet, in the low `held` bits.
    pending: u64,
    /// Fewer than 8 between two calls.
    held: u32,
}

impl Bits {
    /// Appends the low `count` bits of `value`, highest first, for a `count` of at most 32.
    fn push(&mut self, value: u64, count: u32) {
        debug_assert!(count <= 32 && self.held < 8);
        self.pending = (self.pending << count) | (value & ((1u64 << count) - 1));
        self.held += count;
        while self.held >= 8 {
            self.held -= 8;
            self.bytes.push((self.pending >> self.held) as u8);
        }
    }

    /// Appends the low `count` bits of `value`, highest first, for a `count` of at most 64.
    fn push_wide(&mut self, value: u64, count: u32) {
        if count > 32 {
            self.push(value >> 32, count - 32);
            self.push(value, 32);
        } else {
            self.push(value, count);
        }
    }

    /// Appends `ones` one bits and a zero bit.
    fn unary(&mut self, mut ones: u64) {
        while ones >= 32 {
            self.push(u64::MAX, 32);
            ones -= 32;
        }
        self.push(((1u64 << ones) - 1) << 1, ones as u32 + 1);
    }

    /// The section's bytes, the unused bits of the last one zero.
    fn finish(mut self) -> Vec<u8> {
        if self.held > 0 {
            self.bytes.push((self.pending << (8 - self.held)) as u8);
        }
        self.bytes
    }
}

/// The bits that the Rice code of parameter `k` takes for `distances`.
fn rice_bits(distances: &[u64], k: u32) -> u128 {
    let quotients: u128 = distances
        .iter()
        .map(|distance| u128::from(distance >> k))
        .sum();
    quotients + distances.len() as u128 * u128::from(k + 1)
}

/// The Rice parameter [`encode`] uses for `distances`: of the three parameters around the base-2 logarithm of
/// their mean, the one whose code is shortest, and the least of those that tie.
fn parameter(distances: &[u64]) -> u32 {
    let total: u128 = distances.iter().map(|&distance| u128::from(distance)).sum();
    let mean = total / (distances.len() as u128).max(1);
    let around = (127 - mean.max(1).leading_zeros()).min(K_MOST);
    (around.saturating_sub(1)..=(around + 1).min(K_MOST))
        .min_by_key(|&k| rice_bits(distances, k))
        .expect("the range holds the parameter it is built around")
}

/// The encoded page of `runs` for marks of `bits` bits, or `None` where `bits` is outside 1 to 64 or `runs` do not
/// stand in the form [`runs_of`] gives.
pub fn encode(runs: &[Run], bits: u32) -> Option<Vec<u8>> {
    if !(1..=64).contains(&bits) || !formed(runs, bits) {
        return None;
    }
    let groups = || runs.chunk_by(|before, after| before.mark == after.mark);
    let mut distances = Vec::with_capacity(runs.len());
    let mut before = None;
    for group in groups() {
        let mark = group[0].mark;
        distances.push(before.map_or(mark, |before| mark - before - 1));
        before = Some(mark);
    }
    let k = parameter(&distances);
    let (mut section, mut tail) = (Bits::default(), Vec::with_capacity(3 * runs.len()));
    for (group, &distance) in groups().zip(&distances) {
        section.unary(distance >> k);
        section.push_wide(distance, k);
        section.unary(group.len() as u64 - 1);
        let mut floor = 0;
        for run in group {
            section.push(u64::from(run.high == u64::MAX), 1);
            put_count(&mut tail, run.low - floor);
            if run.high < u64::MAX {
                put_count(&mut tail, run.high - run.low);
            }
            // The form holds a later run of the mark at this floor or above, and a run with no later one leaves
            // the floor unread.
            floor = run.high.saturating_add(2);
        }
    }
    let section = section.finish();
    let mut page = vec![bits as u8, k as u8];
    put_count(&mut page, distances.len() as u64);
    put_count(&mut page, section.len() as u64);
    page.extend(section);
    page.extend(tail);
    Some(page)
}

/// A bit section being read from its first bit.
struct Reader<'b> {
    bytes: &'b [u8],
    /// The bits read, at most the section's.
    at: usize,
}

impl Reader<'_> {
    fn left(&self) -> usize {
        self.bytes.len() * 8 - self.at
    }

    /// The unread bits from the high bit of a word down, 57 of them or more, with zero bits behind the section's
    /// end.
    fn window(&self) -> u64 {
        let rest = &self.bytes[self.at / 8..];
        let mut word = [0; 8];
        let held = rest.len().min(8);
        word[..held].copy_from_slice(&rest[..held]);
        u64::from_be_bytes(word) << (self.at % 8)
    }

    /// The next `count` bits as a number, highest first, for a `count` of at most 32, or `None` where the section
    /// ends ahead of them.
    fn take(&mut self, count: u32) -> Option<u64> {
        if count as usize > self.left() {
            return None;
        }
        if count == 0 {
            return Some(0);
        }
        let value = self.window() >> (64 - count);
        self.at += count as usize;
        Some(value)
    }

    /// The next `count` bits as a number, highest first, for a `count` of at most 64.
    fn take_wide(&mut self, count: u32) -> Option<u64> {
        if count > 32 {
            let high = self.take(count - 32)?;
            Some(high << 32 | self.take(32)?)
        } else {
            self.take(count)
        }
    }

    /// The count of one bits ahead of the next zero bit, with that zero bit read, or `None` where the section
    /// ends ahead of a zero bit.
    fn unary(&mut self) -> Option<u64> {
        let mut ones = 0;
        loop {
            let span = self.left().min(57) as u32;
            if span == 0 {
                return None;
            }
            // A zero bit behind the section's end stands at or behind `span`, so it ends no count.
            let run = (!self.window()).leading_zeros().min(span);
            ones += u64::from(run);
            self.at += run as usize;
            if run < span {
                self.at += 1;
                return Some(ones);
            }
        }
    }
}

/// The runs that `page` encodes, in the form [`runs_of`] gives, or `None` where `page` is no encoded page: it
/// ends early or holds a byte or a set bit behind its last run, a count is not in its shortest form, a mark does
/// not fit its width, a run starts below its floor, or a run that ends at `u64::MAX` is not marked so. `decode`
/// takes every Rice parameter up to 63, also one that [`encode`] would not choose for the runs.
pub fn decode(page: &[u8]) -> Option<Vec<Run>> {
    let (&[bits, k], rest) = page.split_first_chunk::<2>()?;
    let (bits, k) = (u32::from(bits), u32::from(k));
    if !(1..=64).contains(&bits) || k > K_MOST {
        return None;
    }
    let (marks, rest) = take_count(rest)?;
    let (section, rest) = take_count(rest)?;
    let (section, mut tail) = rest.split_at_checked(usize::try_from(section).ok()?)?;
    let mut reader = Reader {
        bytes: section,
        at: 0,
    };
    // Each run takes a byte of the byte section or more, so the section's length bounds the runs.
    let room = usize::try_from(marks).map_or(tail.len(), |marks| marks.min(tail.len()));
    let mut runs = Vec::with_capacity(room);
    let mut before = None;
    for _ in 0..marks {
        let quotient = reader.unary()?;
        if quotient > u64::MAX >> k {
            return None;
        }
        let distance = quotient << k | reader.take_wide(k)?;
        let mark = match before {
            None => distance,
            Some(before) => distance.checked_add(before)?.checked_add(1)?,
        };
        if bits < 64 && mark >> bits != 0 {
            return None;
        }
        before = Some(mark);
        let mut floor = Some(0u64);
        for _ in 0..reader.unary()?.checked_add(1)? {
            let open = reader.take(1)? == 1;
            let (above, rest) = take_count(tail)?;
            let low = floor?.checked_add(above)?;
            let (high, rest) = if open {
                (u64::MAX, rest)
            } else {
                let (span, rest) = take_count(rest)?;
                // A run that ends at `u64::MAX` has one form, the marked one.
                (low.checked_add(span).filter(|&high| high < u64::MAX)?, rest)
            };
            tail = rest;
            floor = high.checked_add(2);
            runs.push(Run { mark, low, high });
        }
    }
    let ended = reader.at.div_ceil(8) == section.len() && reader.take(reader.left() as u32)? == 0;
    (ended && tail.is_empty()).then_some(runs)
}
