//! Offsets, slices and counts are in code points. A word character is a letter, a number or `_`
//! ([`is_word`]), and `word` classifies a surrogate code point as a nonword character.

use crate::classes::is_word;
use crate::text::Text;

const STRUCTURE: &str = " \t\n()[]";

pub(super) fn points(text: &Text) -> Vec<u32> {
    text.code_points().collect()
}

/// `text_of` expects `points` to hold code points that were read from a [`Text`].
pub(super) fn text_of(points: &[u32]) -> Text {
    Text::from_code_points(points.iter().copied()).expect("each code point came from a text")
}

fn word(code: Option<&u32>) -> bool {
    code.and_then(|&code| char::from_u32(code))
        .is_some_and(is_word)
}

fn opens(points: &[u32], at: usize, needle: &str) -> bool {
    let mut codes = points.get(at..).unwrap_or_default().iter();
    needle.chars().all(|c| codes.next() == Some(&u32::from(c)))
}

const QUOTE: u32 = '"' as u32;
const BACKSLASH: u32 = '\\' as u32;

pub(super) fn unquoted(body: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(body.len());
    let mut at = 0;
    while at < body.len() {
        if body[at] == QUOTE {
            match closing(body, at + 1) {
                Ok(close) => {
                    out.push(u32::from(' '));
                    at = close + 1;
                }
                Err(failed) => {
                    out.extend_from_slice(&body[at..failed]);
                    at = failed;
                }
            }
            continue;
        }
        out.push(body[at]);
        at += 1;
    }
    out
}

/// `closing` returns `Ok` with the offset of the closing `"`, with `at` just past the opening one,
/// or `Err` with the offset where the scan stopped: a backslash before a line feed, or the end of
/// `body`.
fn closing(body: &[u32], mut at: usize) -> Result<usize, usize> {
    loop {
        let Some(&code) = body.get(at) else {
            return Err(body.len());
        };
        if code == QUOTE {
            return Ok(at);
        }
        if code == BACKSLASH {
            match body.get(at + 1) {
                None => return Err(body.len()),
                Some(&escaped) if escaped == u32::from('\n') => return Err(at),
                Some(_) => at += 2,
            }
        } else {
            at += 1;
        }
    }
}

fn quantifiers(body: &[u32]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < body.len() {
        if (opens(body, at, "\\E") || opens(body, at, "\\A")) && !word(body.get(at + 2)) {
            found.push(at);
            at += 2;
        } else {
            at += 1;
        }
    }
    found
}

fn depth_of(code: u32) -> i64 {
    match char::from_u32(code) {
        Some('(' | '[' | '{') => 1,
        Some(')' | ']' | '}') => -1,
        _ => 0,
    }
}

pub(super) fn unbound(body: &[u32]) -> Option<Vec<u32>> {
    let mut pieces: Vec<&[u32]> = Vec::new();
    let mut at = 0;
    for start in quantifiers(body) {
        if start < at {
            continue;
        }
        let (mut depth, mut end) = (0_i64, start + 2);
        while end < body.len() && (depth > 0 || body[end] != u32::from(':')) {
            if opens(body, end, "<<") || opens(body, end, ">>") {
                depth += if body[end] == u32::from('<') { 1 } else { -1 };
                end += 2;
                continue;
            }
            depth += depth_of(body[end]);
            end += 1;
        }
        if end == body.len() {
            return None;
        }
        pieces.push(&body[at..start]);
        at = end + 1;
    }
    pieces.push(&body[at..]);
    Some(pieces.join(&u32::from(' ')))
}

/// `disjuncts` splits `body` at each `\/`, each `\lor` followed by a word boundary and each `∨`,
/// leftmost first without overlap, and keeps empty pieces.
pub(super) fn disjuncts(body: &[u32]) -> Vec<&[u32]> {
    let mut pieces = Vec::new();
    let (mut from, mut at) = (0, 0);
    while at < body.len() {
        let length = if opens(body, at, "\\/") {
            2
        } else if opens(body, at, "\\lor") && !word(body.get(at + 4)) {
            4
        } else if body[at] == u32::from('∨') {
            1
        } else {
            at += 1;
            continue;
        };
        pieces.push(&body[from..at]);
        at += length;
        from = at;
    }
    pieces.push(&body[from..]);
    pieces
}

pub(super) fn structured(piece: &[u32]) -> bool {
    piece
        .iter()
        .any(|&code| !STRUCTURE.chars().any(|c| u32::from(c) == code))
}

pub(super) fn steps(piece: &[u32]) -> bool {
    piece.contains(&u32::from('\''))
        || (0..piece.len()).any(|at| {
            opens(piece, at, "UNCHANGED")
                && !(at > 0 && word(piece.get(at - 1)))
                && !word(piece.get(at + 9))
        })
}

pub(super) fn collapsed(piece: &[u32]) -> Text {
    Text::join(" ", &text_of(piece).split())
}
