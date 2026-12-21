//! The seeds of the tool `tracker-references`: the short byte strings one of which stands in every
//! line the rule reads for its own text and in every stretch of a line where one of its patterns
//! matches.
//!
//! A tree holds few references and many bytes, so the rule finds seeds first and runs its
//! patterns only around them, as a sequence search does: Altschul, Gish, Miller, Myers and Lipman,
//! "Basic local alignment search tool", Journal of Molecular Biology 215 (1990), find the short
//! exact words of a query in one pass over a database and extend an alignment only out of those
//! hits.
//!
//! Invariants owned by this module:
//!
//! - [`Lines::seeded`] returns a line exactly where one of these stands in it, each letter in
//!   either ASCII case: `#` in front of an ASCII digit; `issue`, `pull`, `ticket`,
//!   `merge request`, `blotter` or `github.com`; `pr` or `prs` with no ASCII letter, digit or
//!   underscore behind it; `report` or `reports` with ASCII white space alone between it and the
//!   line's end. No seed holds a line feed, so one pass over a file's bytes reads every line's
//!   seeds without cutting the lines first.
//! - [`stretches`] returns, in the line's order, stretches that together hold every match of the
//!   rule's whole-line patterns, each match inside one stretch with the characters beside it. A
//!   match of those patterns holds none of the bytes of [`INERT`], so it lies between two of them,
//!   and it holds `#` in front of a digit, one of the words above other than `report`, or a
//!   character outside ASCII, which a pattern that ignores case can read as a letter of a word.

use std::ops::Range;

/// A byte that starts no check and can stand in a match.
const QUIET: u8 = 0;
/// An ASCII byte that no match of the rule's whole-line patterns holds.
const INERT: u8 = 1;
/// A byte of a character outside ASCII.
const WIDE: u8 = 2;
/// `#`, which a digit follows in a seed. A kind above [`WIDE`] starts a check.
const SIGN: u8 = 3;
/// `u`, the fourth letter of `issue`, the second of `pull` and the tenth byte of `merge request`.
const U: u8 = 4;
/// `p`, the first letter of `pr`.
const P: u8 = 5;
/// `k`, the fourth letter of `ticket`.
const K: u8 = 6;
/// `b`, the first letter of `blotter` and the sixth byte of `github.com`.
const B: u8 = 7;
/// The line feed, which ends a line.
const FEED: u8 = 8;

/// The kind of each byte. The letters that start a check are rare in the tree's text, where
/// fifteen bytes in sixteen start none. The bytes of [`INERT`] are the punctuation outside `"`,
/// `#`, `-`, `.`, `/`, `:`, `=`, `\` and `_` and the control bytes that are no white space: the
/// whole-line patterns hold letters, digits, those nine signs, white space and nothing else of
/// ASCII.
static KINDS: [u8; 256] = {
    let mut table = [QUIET; 256];
    let mut byte = 0;
    while byte < 256 {
        if byte < 0x09 || (byte > 0x0d && byte < 0x20) || byte == 0x7f {
            table[byte] = INERT;
        } else if byte >= 0x80 {
            table[byte] = WIDE;
        }
        byte += 1;
    }
    let signs = b"!$%&'()*+,;<>?@[]^`{|}~";
    let mut at = 0;
    while at < signs.len() {
        table[signs[at] as usize] = INERT;
        at += 1;
    }
    table[b'#' as usize] = SIGN;
    table[b'u' as usize] = U;
    table[b'U' as usize] = U;
    table[b'p' as usize] = P;
    table[b'P' as usize] = P;
    table[b'k' as usize] = K;
    table[b'K' as usize] = K;
    table[b'b' as usize] = B;
    table[b'B' as usize] = B;
    table[b'\n' as usize] = FEED;
    table
};

/// `word` stands in `bytes` with its byte `offset` at `at`, each letter in either case.
fn stands(bytes: &[u8], at: usize, offset: usize, word: &[u8]) -> bool {
    at >= offset
        && bytes
            .get(at - offset..at - offset + word.len())
            .is_some_and(|found| found.eq_ignore_ascii_case(word))
}

/// `wordless` holds where `bytes` ends at `at` or holds there a byte that is no ASCII letter, digit
/// or underscore.
fn wordless(bytes: &[u8], at: usize) -> bool {
    bytes
        .get(at)
        .is_none_or(|&byte| !(byte.is_ascii_alphanumeric() || byte == b'_'))
}

/// `seed` holds where a seed stands in `bytes` with the byte of `kind` at `at`.
fn seed(bytes: &[u8], at: usize, kind: u8) -> bool {
    match kind {
        SIGN => bytes.get(at + 1).is_some_and(u8::is_ascii_digit),
        U => {
            stands(bytes, at, 3, b"issue")
                || stands(bytes, at, 1, b"pull")
                || stands(bytes, at, 9, b"merge request")
        }
        P => {
            let plural = matches!(bytes.get(at + 2), Some(b's' | b'S'));
            matches!(bytes.get(at + 1), Some(b'r' | b'R'))
                && wordless(bytes, at + 2 + usize::from(plural))
        }
        K => stands(bytes, at, 3, b"ticket"),
        B => stands(bytes, at, 0, b"blotter") || stands(bytes, at, 5, b"github.com"),
        _ => false,
    }
}

/// `reported` holds where `report` or `reports` ends `line` in front of ASCII white space alone.
fn reported(line: &[u8]) -> bool {
    let mut end = line.len();
    while end > 0 && matches!(line[end - 1], b'\t'..=b'\r' | b' ') {
        end -= 1;
    }
    // Every line of a file is read here, and few end in the last letter of either word.
    if end == 0 || !matches!(line[end - 1], b't' | b'T' | b's' | b'S') {
        return false;
    }
    let ends =
        |word: &[u8]| end >= word.len() && line[end - word.len()..end].eq_ignore_ascii_case(word);
    ends(b"report") || ends(b"reports")
}

/// The lines of one file, in order: the bytes between its line feeds, so a file that ends in a
/// line feed has an empty last line.
pub(super) struct Lines<'b> {
    bytes: &'b [u8],
    /// Where the next line starts, and `None` behind the last line.
    next: Option<usize>,
    /// The next line's number, from 0.
    number: usize,
}

impl<'b> Lines<'b> {
    pub(super) fn new(bytes: &'b [u8]) -> Self {
        Self {
            bytes,
            next: Some(0),
            number: 0,
        }
    }

    /// `taken` returns the line that starts at `start` and ends in front of `end`, and moves
    /// behind it.
    fn taken(&mut self, start: usize, end: usize) -> (usize, &'b [u8]) {
        let number = self.number;
        self.number += 1;
        self.next = (end < self.bytes.len()).then_some(end + 1);
        (number, &self.bytes[start..end])
    }

    /// `line` returns the next line with its number from 0, whatever it holds.
    pub(super) fn line(&mut self) -> Option<(usize, &'b [u8])> {
        let start = self.next?;
        let mut end = start;
        while end < self.bytes.len() && self.bytes[end] != b'\n' {
            end += 1;
        }
        Some(self.taken(start, end))
    }

    /// `seeded` returns the next line that holds a seed with its number from 0, and moves behind
    /// it; with no such line left it moves behind the last line.
    pub(super) fn seeded(&mut self) -> Option<(usize, &'b [u8])> {
        let bytes = self.bytes;
        let mut start = self.next?;
        let mut at = start;
        while at < bytes.len() {
            let kind = KINDS[bytes[at] as usize];
            if kind > WIDE {
                if kind == FEED {
                    if reported(&bytes[start..at]) {
                        return Some(self.taken(start, at));
                    }
                    self.number += 1;
                    start = at + 1;
                } else if seed(bytes, at, kind) {
                    while at < bytes.len() && bytes[at] != b'\n' {
                        at += 1;
                    }
                    return Some(self.taken(start, at));
                }
            }
            at += 1;
        }
        if reported(&bytes[start..]) {
            return Some(self.taken(start, bytes.len()));
        }
        self.next = None;
        None
    }
}

/// `stretches` returns the stretches of `line` that can hold a match of the rule's whole-line
/// patterns, in order. A stretch runs from one byte of [`INERT`] or the line's start to the next
/// such byte or the line's end, both bytes included, and holds `#` in front of a digit, a seed's
/// word other than `report`, or a character outside ASCII; stretches that share their byte of
/// [`INERT`] are returned as one.
pub(super) fn stretches(line: &str) -> Vec<Range<usize>> {
    let bytes = line.as_bytes();
    let mut found = Vec::new();
    let (mut start, mut held) = (0, false);
    let mut at = 0;
    while at < bytes.len() {
        let kind = KINDS[bytes[at] as usize];
        if kind == INERT {
            if held {
                join(&mut found, start..at + 1);
            }
            (start, held) = (at, false);
        } else if kind != QUIET && !held {
            held = kind == WIDE || seed(bytes, at, kind);
        }
        at += 1;
    }
    if held {
        join(&mut found, start..bytes.len());
    }
    found
}

/// `join` appends `stretch` to `found`, as one stretch with the last where the two share their
/// byte of [`INERT`]: a pattern then starts once over both.
fn join(found: &mut Vec<Range<usize>>, stretch: Range<usize>) {
    match found.last_mut() {
        Some(last) if last.end == stretch.start + 1 => last.end = stretch.end,
        _ => found.push(stretch),
    }
}

#[cfg(test)]
#[path = "seeds_tests.rs"]
mod tests;
