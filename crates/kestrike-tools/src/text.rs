//! Text as Python's `str` holds it: a sequence of code points, each a Unicode scalar value or a lone
//! surrogate.
//!
//! A [`Text`] stores Unicode scalar values as UTF-8 and extends the three-byte encoding pattern to the
//! surrogates U+D800 to U+DFFF. Byte order of that encoding is code point order, so texts order and compare by
//! code point as Python's `str` does. Unix arguments, paths and environment variables carry bytes: each byte
//! outside a UTF-8 sequence becomes the surrogate U+DC80 to U+DCFF, as Python's `surrogateescape` decodes
//! it, and [`Text::to_os`] turns that surrogate back into the byte.
//!
//! A code point's encoding begins with a leading byte, which never occurs as a continuation byte, so a
//! match of one text's bytes inside another's starts and ends at code points.
//!
//! [`text!`] builds a reason from literal words, texts, paths and counts, and each value's
//! type writes itself through [`Piece`]; [`crate::json::Integer`] writes its digits.
//!
//! The whitespace rules are Python's: [`is_space`] holds for the characters `str.isspace()` takes, and
//! [`Text::strip`], [`Text::split`] and [`Text::splitlines`] apply them as `str.strip()`, `str.split()` and
//! `str.splitlines()` do with no argument.

use std::collections::TryReserveError;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::ops::Range;
use std::os::unix::ffi::OsStringExt;

#[derive(Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Text(Vec<u8>);

impl Clone for Text {
    #[inline(never)]
    fn clone(&self) -> Self {
        self.try_clone().unwrap_or_else(no_memory)
    }
}

/// A reservation error with no public allocation layout ends an infallible operation by aborting.
pub(crate) fn no_memory<T, E>(_: E) -> T {
    std::process::abort()
}

/// The assigned code points that Python 3.9.25's `str.isprintable()` classifies as nonprintable under
/// Unicode 13.0: the categories Cc, Cf, Cs, Co, Zl and Zp, and the Zs code points from U+00A0 up.
/// [`Text::repr`] writes unassigned code points verbatim. Python escapes them. The set of unassigned code
/// points varies by Unicode release.
const UNPRINTABLE: [(u32, u32); 27] = [
    (0x0, 0x1f),
    (0x7f, 0xa0),
    (0xad, 0xad),
    (0x600, 0x605),
    (0x61c, 0x61c),
    (0x6dd, 0x6dd),
    (0x70f, 0x70f),
    (0x8e2, 0x8e2),
    (0x1680, 0x1680),
    (0x180e, 0x180e),
    (0x2000, 0x200f),
    (0x2028, 0x202f),
    (0x205f, 0x2064),
    (0x2066, 0x206f),
    (0x3000, 0x3000),
    (0xd800, 0xf8ff),
    (0xfeff, 0xfeff),
    (0xfff9, 0xfffb),
    (0x110bd, 0x110bd),
    (0x110cd, 0x110cd),
    (0x13430, 0x13438),
    (0x1bca0, 0x1bca3),
    (0x1d173, 0x1d17a),
    (0xe0001, 0xe0001),
    (0xe0020, 0xe007f),
    (0xf0000, 0xffffd),
    (0x100000, 0x10fffd),
];

/// Whether `str.isspace()` holds for the code point: the Unicode `White_Space` characters and U+001C to
/// U+001F.
pub fn is_space(code: u32) -> bool {
    char::from_u32(code).is_some_and(|c| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// `newlines` reads `\r\n` and `\r` as `\n`, as Python reads a file opened as text.
pub fn newlines(text: String) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text
    }
}

/// Rust source readers report `LONE_RETURN` when [`lone_return`] returns `Some`.
pub const LONE_RETURN: &str = "a carriage return with no line feed behind it";

/// `lone_return` counts lines from 1 by LF and returns the line of the first CR whose next byte is not
/// LF, a CR at the end of `text` included. Callers pass the text with the file's own line endings. Rust
/// line comments extend across a lone CR, so treating that CR as a newline can expose text that Rust
/// treats as part of the comment.
pub fn lone_return(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let (at, _) = text
        .match_indices('\r')
        .find(|&(at, _)| bytes.get(at + 1) != Some(&b'\n'))?;
    Some(1 + bytes[..at].iter().filter(|&&byte| byte == b'\n').count())
}

/// `strip_str` trims leading and trailing whitespace, including U+001C through U+001F.
pub fn strip_str(text: &str) -> &str {
    text.trim_matches(|c: char| is_space(u32::from(c)))
}

pub fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| is_space(u32::from(c)))
        .filter(|word| !word.is_empty())
}

/// Whether `str.splitlines()` ends a line at the code point.
pub(crate) fn is_line_break(code: u32) -> bool {
    matches!(code, 0xa..=0xd | 0x1c..=0x1e | 0x85 | 0x2028 | 0x2029)
}

fn is_surrogate(code: u32) -> bool {
    (0xd800..=0xdfff).contains(&code)
}

fn is_unprintable(code: u32) -> bool {
    let at = UNPRINTABLE.partition_point(|&(_, high)| high < code);
    UNPRINTABLE.get(at).is_some_and(|&(low, _)| low <= code)
}

/// Appends `code`, at most U+10FFFF, to `bytes` in the encoding [`Text`] keeps.
fn encode(code: u32, bytes: &mut Vec<u8>) {
    match char::from_u32(code) {
        Some(scalar) => bytes.extend_from_slice(scalar.encode_utf8(&mut [0; 4]).as_bytes()),
        None => bytes.extend([
            0xe0 | (code >> 12) as u8,
            0x80 | ((code >> 6) & 0x3f) as u8,
            0x80 | (code & 0x3f) as u8,
        ]),
    }
}

/// The first code point of `bytes`, which hold whole code points in the encoding [`Text`] keeps, and its
/// length in bytes.
fn decode(bytes: &[u8]) -> (u32, usize) {
    let tail = |count: usize| {
        bytes[1..count]
            .iter()
            .fold(0, |code, &byte| (code << 6) | u32::from(byte & 0x3f))
    };
    match bytes[0] {
        lead @ 0..0x80 => (u32::from(lead), 1),
        lead @ 0xc0..0xe0 => ((u32::from(lead & 0x1f) << 6) | tail(2), 2),
        lead @ 0xe0..0xf0 => ((u32::from(lead & 0x0f) << 12) | tail(3), 3),
        lead => ((u32::from(lead & 0x07) << 18) | tail(4), 4),
    }
}

/// `push_repr` appends `code` as [`Text::repr`] writes it inside the quotes. The caller escapes the quote
/// character.
pub(crate) fn push_repr(code: u32, out: &mut String) {
    write_repr_code(code, out, false).expect("a string takes every write");
}

fn write_repr_code(code: u32, out: &mut dyn fmt::Write, unassigned: bool) -> fmt::Result {
    match code {
        0x5c => out.write_str("\\\\"),
        0x9 => out.write_str("\\t"),
        0xa => out.write_str("\\n"),
        0xd => out.write_str("\\r"),
        _ if !is_unprintable(code) && !unassigned => {
            out.write_char(char::from_u32(code).expect("surrogates are nonprintable"))
        }
        0..0x100 => write!(out, "\\x{code:02x}"),
        0x100..0x1_0000 => write!(out, "\\u{code:04x}"),
        _ => write!(out, "\\U{code:08x}"),
    }
}

pub(crate) fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for code in text.chars() {
        if is_unprintable(u32::from(code)) {
            push_repr(u32::from(code), &mut out);
        } else {
            out.push(code);
        }
    }
    out
}

/// `push_backslashed` matches Python's UTF-8 `backslashreplace` handler: it appends a scalar value as it is
/// and a surrogate as `\udXXX`.
pub(crate) fn push_backslashed(code: u32, out: &mut String) {
    match char::from_u32(code) {
        Some(scalar) => out.push(scalar),
        None => out.push_str(&format!("\\u{code:04x}")),
    }
}

impl Text {
    pub fn new() -> Self {
        Self::default()
    }

    /// `from_code_points` returns `None` if any code point exceeds U+10FFFF.
    pub fn from_code_points(codes: impl IntoIterator<Item = u32>) -> Option<Self> {
        let mut text = Self::new();
        for code in codes {
            text.push_code_point(code)?;
        }
        Some(text)
    }

    /// If `code` exceeds U+10FFFF, `push_code_point` returns `None` and preserves the text.
    #[must_use]
    pub fn push_code_point(&mut self, code: u32) -> Option<()> {
        (code <= 0x10_ffff).then(|| encode(code, &mut self.0))
    }

    pub fn push_str(&mut self, text: &str) {
        self.try_push_str(text).unwrap_or_else(no_memory);
    }

    pub fn push_text(&mut self, text: &Text) {
        self.try_push_text(text).unwrap_or_else(no_memory);
    }

    /// `try_reserve` reserves capacity for `bytes` additional encoded bytes. Capacity overflow or
    /// allocation failure returns `TryReserveError` and preserves the text. After a successful
    /// reservation, a push of up to `bytes` encoded bytes uses the available capacity.
    pub(crate) fn try_reserve(&mut self, bytes: usize) -> Result<(), TryReserveError> {
        self.0.try_reserve(bytes)
    }

    pub(crate) fn try_clone(&self) -> Result<Self, TryReserveError> {
        self.try_slice(0..self.0.len())
    }

    fn try_slice(&self, range: Range<usize>) -> Result<Self, TryReserveError> {
        let mut copy = Vec::new();
        copy.try_reserve_exact(range.len())?;
        copy.extend_from_slice(&self.0[range]);
        Ok(Self(copy))
    }

    /// Copies bytes `0..end`. `end` must equal the byte length or mark the start of a code point.
    pub(crate) fn try_byte_prefix(&self, end: usize) -> Result<Self, TryReserveError> {
        assert!(
            self.0.get(end).is_none_or(|b| b & 0xc0 != 0x80),
            "a code point boundary"
        );
        self.try_slice(0..end)
    }

    pub(crate) fn try_prefix(&self, count: usize) -> Result<Self, TryReserveError> {
        let end = self.spans().take(count).last().map_or(0, |(_, end, _)| end);
        self.try_slice(0..end)
    }

    #[inline(never)]
    pub(crate) fn try_push_text(&mut self, piece: &Text) -> Result<(), TryReserveError> {
        self.try_reserve(piece.0.len())?;
        self.0.extend_from_slice(&piece.0);
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn try_push_str(&mut self, piece: &str) -> Result<(), TryReserveError> {
        self.try_reserve(piece.len())?;
        self.0.extend_from_slice(piece.as_bytes());
        Ok(())
    }

    /// `push_range` appends the bytes `range` of `text`, which holds whole code points.
    ///
    /// # Panics
    ///
    /// `push_range` panics in every build if `range` starts or ends inside a code point of `text`,
    /// reaches past its end, or starts behind its own end. Each code point starts with an ASCII byte
    /// or a multibyte leading byte.
    pub(crate) fn push_range(&mut self, text: &Text, range: Range<usize>) {
        let between = |at: usize| text.0.get(at).is_none_or(|byte| byte & 0xc0 != 0x80);
        assert!(
            between(range.start) && between(range.end),
            "the range starts and ends between two code points"
        );
        self.0.extend_from_slice(&text.0[range]);
    }

    /// `from_os` decodes as Python's `os.fsdecode` does under a UTF-8 locale with `surrogateescape`: each
    /// valid UTF-8 sequence becomes its scalar value and each other byte the surrogate U+DC00 plus the byte.
    pub fn from_os(bytes: &OsStr) -> Self {
        try_text!(bytes).unwrap_or_else(no_memory)
    }

    /// `to_os` encodes as Python's `os.fsencode` does under a UTF-8 locale with `surrogateescape`: each
    /// scalar value becomes its UTF-8 bytes and each surrogate U+DC80 to U+DCFF its low byte. It returns
    /// `None` for a text that holds another surrogate, which `os.fsencode` refuses.
    pub fn to_os(&self) -> Option<OsString> {
        let mut bytes = Vec::with_capacity(self.0.len());
        for code in self.code_points() {
            match code {
                0xdc80..=0xdcff => bytes.push((code & 0xff) as u8),
                _ if is_surrogate(code) => return None,
                _ => encode(code, &mut bytes),
            }
        }
        Some(OsString::from_vec(bytes))
    }

    /// `to_str` returns `None` when the text holds a surrogate.
    pub fn to_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.0).ok()
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// `partition` returns the text before the first `separator` and the text after it, or the whole text and
    /// an empty text when `separator` is absent.
    ///
    /// # Panics
    ///
    /// `partition` panics if `separator` is not ASCII. A byte of 0x80 or more stands inside the encoding of a
    /// code point, and an ASCII byte is a whole code point.
    pub fn partition(&self, separator: u8) -> (Self, Self) {
        self.try_partition(separator).unwrap_or_else(no_memory)
    }

    pub(crate) fn try_partition(&self, separator: u8) -> Result<(Self, Self), TryReserveError> {
        assert!(separator.is_ascii(), "the separator is one ASCII byte");
        Ok(match self.0.iter().position(|&byte| byte == separator) {
            Some(at) => (
                self.try_slice(0..at)?,
                self.try_slice(at + 1..self.0.len())?,
            ),
            None => (self.try_clone()?, Self::new()),
        })
    }

    /// `rpartition` returns the text before the last `separator` and the text after it, or an empty text and
    /// the whole text when `separator` is absent.
    ///
    /// # Panics
    ///
    /// `rpartition` panics if `separator` is not ASCII. A byte of 0x80 or more stands inside the encoding of a
    /// code point, and an ASCII byte is a whole code point.
    pub fn rpartition(&self, separator: u8) -> (Self, Self) {
        assert!(separator.is_ascii(), "the separator is one ASCII byte");
        match self.0.iter().rposition(|&byte| byte == separator) {
            Some(at) => (self.slice(0, at), self.slice(at + 1, self.0.len())),
            None => (Self::new(), self.clone()),
        }
    }

    pub fn code_points(&self) -> impl Iterator<Item = u32> + '_ {
        self.spans().map(|(_, _, code)| code)
    }

    /// `spans` yields each code point with its start and end byte offsets.
    fn spans(&self) -> impl Iterator<Item = (usize, usize, u32)> + '_ {
        let mut at = 0;
        std::iter::from_fn(move || {
            let rest = self.0.get(at..).filter(|rest| !rest.is_empty())?;
            let (code, length) = decode(rest);
            at += length;
            Some((at - length, at, code))
        })
    }

    /// `len` counts code points, as Python's `len` does.
    pub fn len(&self) -> usize {
        self.code_points().count()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn slice(&self, start: usize, end: usize) -> Self {
        self.try_slice(start..end).unwrap_or_else(no_memory)
    }

    /// `strip` matches `str.strip()`: it keeps the text from its first to its last code point for which
    /// [`is_space`] is false.
    pub fn strip(&self) -> Self {
        let mut kept = self.spans().filter(|&(_, _, code)| !is_space(code));
        let Some((start, mut end, _)) = kept.next() else {
            return Self::new();
        };
        if let Some((_, last, _)) = kept.last() {
            end = last;
        }
        self.slice(start, end)
    }

    /// `split` matches `str.split()`: it returns the maximal runs of code points for which [`is_space`] is
    /// false, in order.
    pub fn split(&self) -> Vec<Self> {
        let mut words = Vec::new();
        let mut start = None;
        for (at, _, code) in self.spans() {
            match (is_space(code), start) {
                (true, Some(first)) => {
                    words.push(self.slice(first, at));
                    start = None;
                }
                (false, None) => start = Some(at),
                _ => {}
            }
        }
        if let Some(first) = start {
            words.push(self.slice(first, self.0.len()));
        }
        words
    }

    /// `splitlines` follows Python's `str.splitlines()`: `\r\n` counts as one terminator, and
    /// `is_line_break` identifies the single-code-point terminators. Each line excludes its terminator.
    pub fn splitlines(&self) -> Vec<Self> {
        self.lines().collect()
    }

    /// `lines` yields the lines of [`Text::splitlines`] in order, slicing each line on demand.
    pub(crate) fn lines(&self) -> impl Iterator<Item = Self> + '_ {
        self.line_ranges()
            .map(|line| self.slice(line.start, line.end))
    }

    /// `lines_within` returns the lines of [`Text::splitlines`] for a text of at most `most` lines and
    /// `None` for a longer text. It counts up to `most + 1` lines before it slices the first.
    pub(crate) fn lines_within(&self, most: usize) -> Option<Vec<Self>> {
        let fits = self.line_ranges().nth(most).is_none();
        fits.then(|| self.splitlines())
    }

    /// `line_ranges` yields the byte range of each line that [`Text::splitlines`] returns, in order.
    pub(crate) fn line_ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        let mut codes = self.spans();
        let mut start = 0;
        let mut after_cr = false;
        std::iter::from_fn(move || {
            for (at, end, code) in codes.by_ref() {
                let joined = after_cr && code == 0xa;
                after_cr = code == 0xd;
                if joined {
                    start = end;
                } else if is_line_break(code) {
                    let line = start..at;
                    start = end;
                    return Some(line);
                }
            }
            let last = start..self.0.len();
            start = self.0.len();
            (!last.is_empty()).then_some(last)
        })
    }

    /// `join` writes `items` in order with `separator` between each two.
    pub fn join<'a>(separator: &str, items: impl IntoIterator<Item = &'a Text>) -> Self {
        Self::try_join(separator, items).unwrap_or_else(no_memory)
    }

    pub(crate) fn try_join<'a>(
        separator: &str,
        items: impl IntoIterator<Item = &'a Text>,
    ) -> Result<Self, TryReserveError> {
        let mut joined = Self::new();
        for (at, item) in items.into_iter().enumerate() {
            if at > 0 {
                joined.try_push_str(separator)?;
            }
            joined.try_push_text(item)?;
        }
        Ok(joined)
    }

    /// `is_printable` holds when [`Text::repr`] writes every code point of the text as it is, apart from the
    /// backslash and the quote it escapes: no code point is one the Unicode 13.0 data marks nonprintable, and
    /// an empty text is printable.
    pub fn is_printable(&self) -> bool {
        self.code_points().all(|code| !is_unprintable(code))
    }

    /// `starts_with` holds when the code points of `prefix` begin the text, as `str.startswith` holds.
    pub fn starts_with(&self, prefix: &Self) -> bool {
        self.0.starts_with(&prefix.0)
    }

    /// `contains` holds when the code points of `needle` stand side by side in the text, as Python's `in`
    /// holds between two strings; an empty `needle` stands in every text.
    pub fn contains(&self, needle: &Self) -> bool {
        needle.0.is_empty()
            || self
                .0
                .windows(needle.0.len())
                .any(|window| window == needle.0)
    }

    /// `ends_with` holds when the code points of `suffix` end the text, as `str.endswith` holds.
    pub fn ends_with(&self, suffix: &Self) -> bool {
        self.0.ends_with(&suffix.0)
    }

    /// `replace` writes `to` in place of each occurrence of `from`, a nonempty text, from the left without
    /// overlaps, as `str.replace` does; an empty `from` leaves the text as it is.
    pub fn replace(&self, from: &Self, to: &Self) -> Self {
        if from.0.is_empty() {
            return self.clone();
        }
        let mut replaced = Vec::with_capacity(self.0.len());
        let mut rest = self.0.as_slice();
        while let Some(at) = rest
            .windows(from.0.len())
            .position(|window| window == from.0)
        {
            replaced.extend_from_slice(&rest[..at]);
            replaced.extend_from_slice(&to.0);
            rest = &rest[at + from.0.len()..];
        }
        replaced.extend_from_slice(rest);
        Self(replaced)
    }

    /// `repr` writes the text between single quotes, or between double quotes when it holds `'` and no `"`;
    /// it writes a backslash, a tab, a line feed and a carriage return as their backslash escapes, and each
    /// code point that the Unicode 13.0 data marks nonprintable as `\xXX`, `\uXXXX` or `\UXXXXXXXX`. An
    /// unassigned code point, such as U+0378, is written as it is.
    pub fn repr(&self) -> String {
        self.repr_prefix(usize::MAX)
    }

    /// `repr_prefix` returns the first `limit` code points of [`Text::repr`]. It chooses the quote from the
    /// whole text. The returned prefix ends inside an escape if the escape crosses `limit`.
    pub fn repr_prefix(&self, limit: usize) -> String {
        struct Prefix {
            text: String,
            remaining: usize,
        }
        impl fmt::Write for Prefix {
            fn write_str(&mut self, s: &str) -> fmt::Result {
                if self.remaining >= s.len() {
                    self.text.push_str(s);
                    self.remaining -= s.chars().count();
                } else {
                    for c in s.chars() {
                        if self.remaining == 0 {
                            return Err(fmt::Error);
                        }
                        self.text.push(c);
                        self.remaining -= 1;
                    }
                }
                Ok(())
            }
        }
        let mut prefix = Prefix {
            text: String::new(),
            remaining: limit,
        };
        let _filled = self.write_repr(&mut prefix, |_| false);
        prefix.text
    }

    fn quote(&self) -> char {
        if self.0.contains(&b'\'') && !self.0.contains(&b'"') {
            '"'
        } else {
            '\''
        }
    }

    pub(crate) fn write_repr(
        &self,
        out: &mut dyn fmt::Write,
        unassigned: fn(char) -> bool,
    ) -> fmt::Result {
        let quote = self.quote();
        out.write_char(quote)?;
        for code in self.code_points() {
            if code == u32::from(quote) {
                out.write_char('\\')?;
                out.write_char(quote)?;
            } else {
                write_repr_code(code, out, char::from_u32(code).is_some_and(unassigned))?;
            }
        }
        out.write_char(quote)
    }
}

/// `Display` follows Python's UTF-8 `backslashreplace` policy: it writes each scalar value verbatim and each
/// surrogate as `\udXXX`.
impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut start = 0;
        for (at, end, code) in self.spans().filter(|&(_, _, code)| is_surrogate(code)) {
            f.write_str(std::str::from_utf8(&self.0[start..at]).expect("scalar values"))?;
            write!(f, "\\u{code:04x}")?;
            start = end;
        }
        f.write_str(std::str::from_utf8(&self.0[start..]).expect("scalar values"))
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.repr())
    }
}

impl From<&str> for Text {
    #[inline(never)]
    fn from(text: &str) -> Self {
        try_text!(text).unwrap_or_else(no_memory)
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Self(text.into_bytes())
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.0 == other.as_bytes()
    }
}

/// Returns the recorded reservation error when `write` propagates the sink's `fmt::Error`.
pub(crate) fn try_written(
    write: impl FnOnce(&mut dyn fmt::Write) -> fmt::Result,
) -> Result<String, TryReserveError> {
    #[derive(Default)]
    struct Sink {
        text: String,
        refused: Option<TryReserveError>,
    }
    impl fmt::Write for Sink {
        fn write_str(&mut self, piece: &str) -> fmt::Result {
            self.text.try_reserve(piece.len()).map_err(|error| {
                self.refused = Some(error);
                fmt::Error
            })?;
            self.text.push_str(piece);
            Ok(())
        }
    }
    let mut sink = Sink::default();
    match write(&mut sink) {
        Ok(()) => Ok(sink.text),
        Err(_) => Err(sink
            .refused
            .expect("the formatter propagates a write error")),
    }
}

pub(crate) fn try_join_str(
    separator: &str,
    items: impl IntoIterator<Item = impl AsRef<str>>,
) -> Result<String, TryReserveError> {
    try_written(|out| {
        for (at, item) in items.into_iter().enumerate() {
            if at > 0 {
                out.write_str(separator)?;
            }
            out.write_str(item.as_ref())?;
        }
        Ok(())
    })
}

pub(crate) fn try_format(args: fmt::Arguments<'_>) -> Result<String, TryReserveError> {
    try_written(|out| out.write_fmt(args))
}

/// The reason builder `text!` and the values it writes.
mod pieces {
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    use super::Text;

    /// A value `text!` writes into a [`Text`]: a string as its code points, a path or an operating-system
    /// string as [`Text::from_os`] decodes it, and a number as its decimal digits.
    pub(crate) trait Piece {
        fn push_to(&self, text: &mut Text);
    }

    impl<T: Piece + ?Sized> Piece for &T {
        fn push_to(&self, text: &mut Text) {
            (**self).push_to(text);
        }
    }

    macro_rules! infallible_pieces {
        ($($kind:ty),+) => {$(
            impl Piece for $kind {
                fn push_to(&self, text: &mut Text) {
                    self.try_push_to(text).unwrap_or_else(super::no_memory);
                }
            }
        )+};
    }
    infallible_pieces!(str, String, Text, OsStr, Path, PathBuf, i32, usize);

    /// `text!(a, b, ...)` is the [`Text`] of each [`Piece`] in order.
    macro_rules! text {
        ($($piece:expr),+ $(,)?) => {{
            let mut text = $crate::text::Text::new();
            $( $crate::text::Piece::push_to(&$piece, &mut text); )+
            text
        }};
    }

    use std::collections::TryReserveError;

    pub(crate) trait TryPiece {
        fn try_push_to(&self, text: &mut Text) -> Result<(), TryReserveError>;
    }

    impl<T: TryPiece + ?Sized> TryPiece for &T {
        fn try_push_to(&self, text: &mut Text) -> Result<(), TryReserveError> {
            (**self).try_push_to(text)
        }
    }

    impl TryPiece for Text {
        fn try_push_to(&self, text: &mut Text) -> Result<(), TryReserveError> {
            text.try_push_text(self)
        }
    }

    impl TryPiece for str {
        fn try_push_to(&self, text: &mut Text) -> Result<(), TryReserveError> {
            text.try_push_str(self)
        }
    }

    impl TryPiece for String {
        fn try_push_to(&self, text: &mut Text) -> Result<(), TryReserveError> {
            text.try_push_str(self)
        }
    }

    impl TryPiece for OsStr {
        fn try_push_to(&self, text: &mut Text) -> Result<(), TryReserveError> {
            use std::os::unix::ffi::OsStrExt as _;
            for chunk in self.as_bytes().utf8_chunks() {
                text.try_push_str(chunk.valid())?;
                for &byte in chunk.invalid() {
                    text.try_reserve(3)?;
                    super::encode(0xdc00 | u32::from(byte), &mut text.0);
                }
            }
            Ok(())
        }
    }

    impl TryPiece for Path {
        fn try_push_to(&self, text: &mut Text) -> Result<(), TryReserveError> {
            self.as_os_str().try_push_to(text)
        }
    }

    impl TryPiece for PathBuf {
        fn try_push_to(&self, text: &mut Text) -> Result<(), TryReserveError> {
            self.as_os_str().try_push_to(text)
        }
    }

    macro_rules! decimal_pieces {
        ($($kind:ty),+) => {$(
            impl TryPiece for $kind {
                fn try_push_to(&self, text: &mut Text) -> Result<(), TryReserveError> {
                    text.try_push_str(&super::try_format(format_args!("{self}"))?)
                }
            }
        )+};
    }
    decimal_pieces!(
        i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize
    );

    macro_rules! try_text {
        ($($piece:expr),+ $(,)?) => {{
            'built: {
                let mut text = $crate::text::Text::new();
                $(if let Err(error) = $crate::text::TryPiece::try_push_to(&$piece, &mut text) {
                    break 'built Err(error);
                })+
                Ok::<_, std::collections::TryReserveError>(text)
            }
        }};
    }

    pub(crate) use {text, try_text};
}

pub(crate) use pieces::{Piece, TryPiece, text, try_text};

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
