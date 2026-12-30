//! Landings of a held write chosen by design: rows of one class a part that give every two parts each pair of classes.
//!
//! The simulated device's unqualified landing draws each 512-byte sector old, new or garbage on its own, so the mixes
//! that a list of seeds lands are a sample of them, and a mix of two sectors that a defect needs can stay undrawn. A
//! row of [`pair_cover`] names one class for each part of a write, and the rows are a covering array of strength two
//! over the three classes, built one row at a time from drawn candidates (Cohen, Dalal, Fredman and Patton, *The AETG
//! System: An Approach to Testing Based on Combinatorial Design*, IEEE Transactions on Software Engineering 23(7),
//! 1997). A part is the span that the caller lands under one class, a sector or a whole unit, so a cover of a
//! write's units gives every two of them each pair of old, new and garbage, where a draw by the sector lands a unit
//! of eight sectors whole once in 6,561 draws.
//!
//! Invariants owned by this module:
//!
//! - PAIRS: for every two parts and every two classes, one row of `pair_cover(parts)` gives the lower part the first
//!   class and the higher part the second.
//! - WHOLE-ROWS: the first three rows give every part one class, old, new and garbage in that order: the landing
//!   that changes nothing, the whole landing and the one that leaves no byte of either image.
//! - FIXED: the rows are a function of `parts` alone.
//! - IMAGE-BYTES: [`landed`] keeps every byte of an old part, gives a new part the write's bytes and gives a garbage
//!   part, at each place, a byte that neither image holds there.

use super::super::seeded::SplitMix64;
use super::CommandToken;
use super::sim::{Fault, SimControl};

/// What a landing leaves in one part of its write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Class {
    /// The bytes the device held before the write.
    Old,
    /// The write's bytes.
    New,
    /// Bytes of neither image.
    Garbage,
}

/// The classes in the order of the whole rows.
pub(crate) const CLASSES: [Class; 3] = [Class::Old, Class::New, Class::Garbage];

/// The rows drawn for each row behind the whole ones; the one that gives the most pairs no earlier row gave is kept.
const CANDIDATES: usize = 128;

/// The bit of the class pair `(first, second)` in a word of the pairs two parts still lack.
fn bit(first: Class, second: Class) -> u16 {
    1 << (3 * first as usize + second as usize)
}

/// The rows of a cover of `parts` parts, each `parts` classes long (PAIRS, WHOLE-ROWS, FIXED).
///
/// Each row behind the whole ones is the best of [`CANDIDATES`] drawn rows. Every candidate holds the first pair
/// that the rows lack, so it adds one pair at the least and the cover ends.
pub(crate) fn pair_cover(parts: usize) -> Vec<Vec<Class>> {
    let mut rows: Vec<Vec<Class>> = CLASSES.iter().map(|&class| vec![class; parts]).collect();
    let pairs = || (0..parts).flat_map(|b| (0..b).map(move |a| (a, b)));
    // The pairs that no row gives parts `a < b` yet, at `a * parts + b`: all nine, less those of the whole rows.
    let mut lacked = vec![0u16; parts * parts];
    for (a, b) in pairs() {
        lacked[a * parts + b] = (1 << 9) - 1;
    }
    let gives = |row: &[Class], lacked: &mut [u16]| {
        for (a, b) in pairs() {
            lacked[a * parts + b] &= !bit(row[a], row[b]);
        }
    };
    rows.iter().for_each(|row| gives(row, &mut lacked));
    let mut draws = SplitMix64::new(parts as u64);
    while let Some(at) = lacked.iter().position(|&word| word != 0) {
        let (a, b) = (at / parts, at % parts);
        let pair = lacked[at].trailing_zeros() as usize;
        let mut best: Option<(usize, Vec<Class>)> = None;
        for _ in 0..CANDIDATES {
            let mut row: Vec<Class> = (0..parts)
                .map(|_| CLASSES[draws.below(3) as usize])
                .collect();
            (row[a], row[b]) = (CLASSES[pair / 3], CLASSES[pair % 3]);
            let gain = pairs()
                .filter(|&(a, b)| lacked[a * parts + b] & bit(row[a], row[b]) != 0)
                .count();
            if best.as_ref().is_none_or(|(most, _)| gain > *most) {
                best = Some((gain, row));
            }
        }
        let (_, row) = best.expect("a row has candidates");
        gives(&row, &mut lacked);
        assert_eq!(
            lacked[at] >> pair & 1,
            0,
            "the kept row gives the pair it was drawn around"
        );
        rows.push(row);
    }
    rows
}

/// The bytes that a landing of `new` over `old` leaves where part `p`, the bytes `p * part..(p + 1) * part`, takes
/// the class `row[p]` (IMAGE-BYTES). The garbage of a part is a function of its place in the row.
///
/// # Panics
///
/// When the two images differ in length or the row's parts are not that length.
pub(crate) fn landed(old: &[u8], new: &[u8], row: &[Class], part: usize) -> Vec<u8> {
    assert!(
        old.len() == new.len() && row.len() * part == old.len(),
        "a row names each part of both images"
    );
    let mut bytes = old.to_vec();
    for (at, class) in row.iter().enumerate() {
        let span = at * part..(at + 1) * part;
        match class {
            Class::Old => {}
            Class::New => bytes[span.clone()].copy_from_slice(&new[span]),
            Class::Garbage => {
                let mut draws = SplitMix64::new(at as u64);
                for place in span {
                    let mut byte = draws.next_u64() as u8;
                    while byte == old[place] || byte == new[place] {
                        byte = byte.wrapping_add(1);
                    }
                    bytes[place] = byte;
                }
            }
        }
    }
    bytes
}

/// Lands the pending write `token`, whose range starts at device byte `start`, by `row` and leaves it unreported:
/// the media takes [`landed`] of the bytes it holds there and the write's, and the command is dropped at its next
/// execution, so the device moves no byte of it and posts no completion. Returns the write's bytes.
///
/// # Panics
///
/// When the device holds no pending write `token`, or `row` and `part` do not name the write's length.
pub(crate) fn land(
    control: &SimControl,
    token: CommandToken,
    start: usize,
    row: &[Class],
    part: usize,
) -> Vec<u8> {
    let new = control
        .submitted(token)
        .expect("the write is pending with its bytes");
    let old = control.device(start, new.len());
    control.write_device(start, &landed(&old, &new, row, part));
    control.fault(token, Fault::DropCommand);
    control.release(token);
    new
}
