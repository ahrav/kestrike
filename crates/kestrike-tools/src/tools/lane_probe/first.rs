//! [`First`] finds, in a stream that arrives in pieces, the first line that starts with a prefix
//! and says whether that line is the expected one ([`Wanted`]): a given line, or a given opening
//! with a pair of digests behind it. A line ends at a line feed or, where it holds a byte, at the
//! stream's end. The reader keeps the first bytes of one line at a time, one byte more than the
//! longer of the prefix and the longest expected line, so a line of any length costs that much
//! memory and a longer line is never the expected one.

use std::sync::LazyLock;

use regex::bytes::Regex;

use crate::classes::compiled_bytes;

/// What the first line that starts with the prefix is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wanted<'a> {
    /// The line, whole and by its bytes.
    Line(&'a [u8]),
    /// The line's opening by its bytes and, behind it to the line's end, a pair of digests
    /// ([`PAIR`]).
    Pair(&'a [u8]),
}

/// A digest in a pair: 64 lowercase hexadecimal digits in double quotes.
const DIGEST: &str = r#""[0-9a-f]{64}""#;

/// A pair of digests, whole: `{"install":H,"commit":H}` with no space, each `H` a digest
/// ([`DIGEST`]), or `null` in the first one's place for a build that handed no digest of its
/// install on. It is the form in which a lab-built owner program states, at the end of its lab
/// line, two digests of the native patch set: the linked install's and the one of the checkout
/// the build read. These texts state the same form in words and no case holds them to this
/// pattern, so a change of the form changes them with it: the tool's fault for a pair (`PAIRED`
/// of `command.rs`), the module's text, the doc comment of `pair` in the owner program's `lab.rs`
/// (a case holds that function's text, from its signature on, and not its comment), the lane
/// script's comment on its lane case and the tools guide, `docs/agents/tools.md`, in its passage
/// on the tool and in its row of this file.
static PAIR: LazyLock<Regex> = LazyLock::new(|| {
    compiled_bytes(&format!(
        r#"\A\{{"install":(?:null|{DIGEST}),"commit":{DIGEST}\}}\z"#
    ))
});

/// The bytes of the longest pair, the one that states both digests.
const PAIR_BYTES: usize = r#"{"install":"","commit":""}"#.len() + 2 * 64;

/// What [`First`] found in a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Found {
    /// No line of the stream starts with the prefix.
    None,
    /// The first line that starts with the prefix is another line than the expected one.
    Other,
    /// The first line that starts with the prefix is the expected line, byte for byte and, for
    /// a pair, by its form.
    Line,
}

pub(super) struct First<'a> {
    prefix: &'a [u8],
    wanted: Wanted<'a>,
    /// The first bytes of the line being read, at most [`First::kept`] of them.
    head: Vec<u8>,
    /// Whether the line being read holds a byte.
    begun: bool,
    /// Whether the first line that starts with the prefix is the expected one; `None` ahead of
    /// it.
    equal: Option<bool>,
}

impl<'a> First<'a> {
    pub(super) fn new(prefix: &'a [u8], wanted: Wanted<'a>) -> Self {
        Self {
            prefix,
            wanted,
            head: Vec::new(),
            begun: false,
            equal: None,
        }
    }

    /// One byte more than the longer of the prefix and the longest expected line: a head of
    /// this length shows whether its line starts with the prefix and differs from each expected
    /// line by its length alone.
    fn kept(&self) -> usize {
        let line = match self.wanted {
            Wanted::Line(line) => line.len(),
            Wanted::Pair(opening) => opening.len() + PAIR_BYTES,
        };
        self.prefix.len().max(line) + 1
    }

    /// `take` reads the next `bytes` of the stream. Behind the first line that starts with the
    /// prefix it reads nothing.
    pub(super) fn take(&mut self, bytes: &[u8]) {
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self.equal.is_some() {
                return;
            }
            let (body, ended) = match piece.split_last() {
                Some((b'\n', body)) => (body, true),
                _ => (piece, false),
            };
            let room = self.kept().saturating_sub(self.head.len());
            self.head.extend_from_slice(&body[..body.len().min(room)]);
            self.begun |= !body.is_empty();
            if ended {
                self.close();
            }
        }
    }

    /// `close` ends the line being read and judges it where it starts with the prefix.
    fn close(&mut self) {
        if self.head.starts_with(self.prefix) {
            self.equal = Some(match self.wanted {
                Wanted::Line(line) => self.head == line,
                Wanted::Pair(opening) => self
                    .head
                    .strip_prefix(opening)
                    .is_some_and(|pair| PAIR.is_match(pair)),
            });
        }
        self.head.clear();
        self.begun = false;
    }

    /// `end` closes the stream: a last line with no line feed counts where it holds a byte.
    pub(super) fn end(mut self) -> Found {
        if self.equal.is_none() && self.begun {
            self.close();
        }
        match self.equal {
            None => Found::None,
            Some(false) => Found::Other,
            Some(true) => Found::Line,
        }
    }
}

#[cfg(test)]
#[path = "first_tests.rs"]
mod tests;
