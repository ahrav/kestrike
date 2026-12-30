//! `scan` places the tokens of a Rust text in one forward pass over its bytes and gives the table that the
//! walk over `proc-macro2`'s parse gives for the text, or `None` for a text it leaves to that walk.
//!
//! The pass holds one cursor and one line count. It places each token by the bytes it stands on, writes
//! each entry once in source order and writes a group's close bracket where it reaches it. It builds no
//! tree, looks no position up and allocates the table and the stack of open groups alone.
//!
//! Invariants owned by this module:
//!
//! - THE SCAN DECLINES WHAT IT DOES NOT PLACE AS THE WALK DOES: `scan` returns `None` for every text the
//!   walk refuses, so each refusal keeps the walk's line and reason, and for each form listed below, whose
//!   reading rests on a rule this pass does not hold. A table it returns is the walk's table.
//! - The forms it declines:
//!   - a text of `LIMIT` bytes or more, a carriage return anywhere, and at the head a byte order mark,
//!     an interpreter line or a frontmatter fence;
//!   - a character that opens no token: a backslash, a backquote or a control character that is no white
//!     space, and a character outside ASCII wherever it stands outside a comment, a character literal
//!     and a string that is no byte string;
//!   - a number with an exponent that has no digit directly behind its `e` or its sign, with a fraction
//!     or an exponent behind a base prefix, with a digit its base does not hold, or with a base prefix
//!     and no digit;
//!   - a quoted literal with a suffix behind its close quote, with an escape other than the ones its
//!     kind takes, with a NUL in a C string, with more than 255 hashes, or with a control character or
//!     a bare quote as the character of a character or a byte literal;
//!   - an identifier directly before `#`, `"` or `'` that opens no raw identifier and no literal, a raw
//!     identifier of `_`, `crate`, `self`, `Self` or `super`, and a lifetime directly before `'` or `#`;
//!   - a `#` directly before `#` or `"`;
//!   - a comment, a literal or a group that does not close, and a close bracket without its partner.

use std::ops::Range;

use super::{
    Bracket, Entry, Kind, LIMIT, LiteralKind, OPERATORS, Tokens, is_white, line_feeds, shebang_end,
};

pub(super) fn scan(text: &str) -> Option<Tokens> {
    let bytes = text.as_bytes();
    if bytes.len() >= LIMIT
        || bytes.contains(&b'\r')
        || shebang_end(text) != 0
        || text.trim_start_matches(is_white).starts_with("---")
    {
        return None;
    }
    let mut pass = Pass {
        bytes,
        entries: Vec::with_capacity(bytes.len() / 8),
        open: Vec::new(),
        group: None,
        places: 0,
        line: 1,
    };
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        at = match byte {
            b'\n' => {
                pass.line += 1;
                at + 1
            }
            b' ' | b'\t' | 0x0b | 0x0c => at + 1,
            b'/' if bytes.get(at + 1) == Some(&b'/') => pass.line_comment(at),
            b'/' if bytes.get(at + 1) == Some(&b'*') => pass.block_comment(at)?,
            b'(' | b'[' | b'{' => pass.opened(at, byte),
            b')' | b']' | b'}' => pass.closed(at, byte)?,
            b'"' => pass.cooked(at, at, LiteralKind::Str)?,
            b'\'' => pass.quote(at)?,
            b'0'..=b'9' => pass.number(at)?,
            _ if starts_word(byte) => pass.word(at)?,
            _ if is_sign(byte) => pass.signs(at)?,
            _ => return None,
        };
    }
    pass.open.is_empty().then_some(Tokens {
        entries: pass.entries,
    })
}

struct Pass<'a> {
    bytes: &'a [u8],
    entries: Vec<Entry>,
    /// Each open group's entry, with the group and the count of places of the frame that holds it.
    open: Vec<(usize, Option<usize>, usize)>,
    /// The innermost open group, or none at the top, and the count of entries that the group or the top
    /// holds directly so far.
    group: Option<usize>,
    places: usize,
    /// 1 plus the count of line feeds before the cursor.
    line: usize,
}

impl Pass<'_> {
    /// Enters a token that starts on the cursor's line.
    fn push(&mut self, kind: Kind, range: Range<usize>) {
        self.entries.push(Entry {
            kind,
            range,
            line: self.line,
            group: self.group,
            place: self.places,
        });
        self.places += 1;
    }

    /// A line comment ends before its line feed; one that opens `//!`, or `///` with no fourth slash, is
    /// a doc comment.
    fn line_comment(&mut self, at: usize) -> usize {
        let rest = &self.bytes[at..];
        let end = at
            + rest
                .iter()
                .position(|&byte| byte == b'\n')
                .unwrap_or(rest.len());
        let doc = match rest.get(2) {
            Some(b'!') => true,
            Some(b'/') => rest.get(3) != Some(&b'/'),
            _ => false,
        };
        if doc {
            self.push(Kind::DocComment, at..end);
        }
        end
    }

    /// A block comment nests and ends at the close of its first open; one that opens `/*!`, or `/**`
    /// with neither a third star nor its close behind it, is a doc comment.
    fn block_comment(&mut self, at: usize) -> Option<usize> {
        let bytes = self.bytes;
        let (mut depth, mut end) = (0usize, at);
        loop {
            match (*bytes.get(end)?, *bytes.get(end + 1)?) {
                (b'/', b'*') => {
                    depth += 1;
                    end += 2;
                }
                (b'*', b'/') => {
                    depth -= 1;
                    end += 2;
                    if depth == 0 {
                        break;
                    }
                }
                _ => end += 1,
            }
        }
        // A closed comment holds four bytes or more.
        if bytes[at + 2] == b'!' || (bytes[at + 2] == b'*' && !matches!(bytes[at + 3], b'*' | b'/'))
        {
            self.push(Kind::DocComment, at..end);
        }
        self.line += line_feeds(&bytes[at..end]);
        Some(end)
    }

    /// The entry of a group stands before its contents, so its close bracket is written by `closed`.
    fn opened(&mut self, at: usize, byte: u8) -> usize {
        let bracket = match byte {
            b'(' => Bracket::Parenthesis,
            b'[' => Bracket::Square,
            _ => Bracket::Brace,
        };
        let index = self.entries.len();
        let (open, close) = (at, at);
        self.push(
            Kind::Group {
                bracket,
                open,
                close,
            },
            at..at + 1,
        );
        self.open.push((index, self.group, self.places));
        (self.group, self.places) = (Some(index), 0);
        at + 1
    }

    fn closed(&mut self, at: usize, byte: u8) -> Option<usize> {
        let (index, group, places) = self.open.pop()?;
        let entry = &mut self.entries[index];
        let Kind::Group { bracket, close, .. } = &mut entry.kind else {
            unreachable!("an open entry is a group")
        };
        let partner = match bracket {
            Bracket::Parenthesis => b')',
            Bracket::Square => b']',
            Bracket::Brace => b'}',
        };
        if partner != byte {
            return None;
        }
        *close = at;
        entry.range.end = at + 1;
        (self.group, self.places) = (group, places);
        Some(at + 1)
    }

    /// A string, a byte string or a C string from `start`, whose open quote stands at `quote`. A byte
    /// string holds ASCII alone and a C string no NUL.
    fn cooked(&mut self, start: usize, quote: usize, kind: LiteralKind) -> Option<usize> {
        let bytes = self.bytes;
        let mut at = quote + 1;
        loop {
            match *bytes.get(at)? {
                b'"' => break,
                b'\\' => at = escape(bytes, at, kind)?,
                byte if !holds(kind, byte) => return None,
                _ => at += 1,
            }
        }
        self.quoted(kind, start, quote + 1..at, at + 1)
    }

    /// A raw string of one of the three kinds from `start`, whose hashes, if it has any, begin at `at`.
    /// It closes at the first quote with as many hashes behind it. A raw byte string holds ASCII alone
    /// and a raw C string no NUL.
    fn raw(&mut self, start: usize, at: usize, kind: LiteralKind) -> Option<usize> {
        let bytes = self.bytes;
        let hashes = bytes[at..].iter().take_while(|&&byte| byte == b'#').count();
        let open = at + hashes;
        if hashes > 255 || bytes.get(open) != Some(&b'"') {
            return None;
        }
        let mut close = open + 1;
        loop {
            match *bytes.get(close)? {
                b'"' if bytes[close + 1..]
                    .iter()
                    .take(hashes)
                    .filter(|&&byte| byte == b'#')
                    .count()
                    == hashes =>
                {
                    break;
                }
                byte if !holds(kind, byte) => return None,
                _ => close += 1,
            }
        }
        self.quoted(kind, start, open + 1..close, close + 1 + hashes)
    }

    /// Enters a quoted literal of `start..end` whose `content` stands between its quotes, unless a
    /// suffix stands behind its close.
    fn quoted(
        &mut self,
        kind: LiteralKind,
        start: usize,
        content: Range<usize>,
        end: usize,
    ) -> Option<usize> {
        if self
            .bytes
            .get(end)
            .is_some_and(|&next| starts_word(next) || next >= 0x80)
        {
            return None;
        }
        let content = Some(content);
        self.push(Kind::Literal { kind, content }, start..end);
        self.line += line_feeds(&self.bytes[start..end]);
        Some(end)
    }

    /// A quote opens a character literal where a quote closes it behind one character or one escape,
    /// and a lifetime otherwise.
    fn quote(&mut self, at: usize) -> Option<usize> {
        let bytes = self.bytes;
        let first = *bytes.get(at + 1)?;
        let close = match first {
            b'\\' => escape(bytes, at + 1, LiteralKind::Char)?,
            b'\'' | 0..0x20 | 0x7f => return None,
            _ => at + 1 + width(first),
        };
        if bytes.get(close) == Some(&b'\'') {
            return self.quoted(LiteralKind::Char, at, at + 1..close, close + 1);
        }
        if !starts_word(first) {
            return None;
        }
        let end = word_end(bytes, at + 1);
        if bytes
            .get(end)
            .is_some_and(|&next| matches!(next, b'\'' | b'#') || next >= 0x80)
        {
            return None;
        }
        self.push(Kind::Lifetime, at..end);
        Some(end)
    }

    /// A byte literal from its `b` at `at`: one printable ASCII character or one escape between quotes.
    fn byte(&mut self, at: usize) -> Option<usize> {
        let bytes = self.bytes;
        let close = match *bytes.get(at + 2)? {
            b'\\' => escape(bytes, at + 2, LiteralKind::Byte)?,
            b'\'' => return None,
            0x20..=0x7e => at + 3,
            _ => return None,
        };
        if bytes.get(close) != Some(&b'\'') {
            return None;
        }
        self.quoted(LiteralKind::Byte, at, at + 2..close, close + 1)
    }

    /// A number is an integer of one base, or decimal digits with a fraction, an exponent or both, and
    /// a suffix or none behind either. A dot behind the digits opens a fraction unless a second dot or a
    /// name's first character follows, and an exponent is `e` or `E`, a sign or none, and digits that
    /// open with a digit.
    fn number(&mut self, at: usize) -> Option<usize> {
        let bytes = self.bytes;
        let base = match bytes.get(at..at + 2) {
            Some([b'0', base @ (b'b' | b'o' | b'x')]) => Some(*base),
            _ => None,
        };
        let mut end = match base {
            Some(base) => based_end(bytes, at + 2, base)?,
            None => digits_end(bytes, at),
        };
        let mut kind = LiteralKind::Integer;
        if bytes.get(end) == Some(&b'.') {
            let behind = bytes.get(end + 1).copied();
            if !behind.is_some_and(|next| next == b'.' || starts_word(next)) {
                if base.is_some() || behind.is_some_and(|next| next >= 0x80) {
                    return None;
                }
                kind = LiteralKind::Float;
                end = digits_end(bytes, end + 1);
            }
        }
        if matches!(bytes.get(end), Some(b'e' | b'E')) {
            let signed = matches!(bytes.get(end + 1), Some(b'+' | b'-'));
            let digits = end + 1 + usize::from(signed);
            if base.is_some() || !bytes.get(digits).is_some_and(u8::is_ascii_digit) {
                return None;
            }
            kind = LiteralKind::Float;
            end = digits_end(bytes, digits);
        }
        if bytes.get(end).is_some_and(|&next| starts_word(next)) {
            end = word_end(bytes, end);
        }
        if bytes.get(end).is_some_and(|&next| next >= 0x80) {
            return None;
        }
        let content = None;
        self.push(Kind::Literal { kind, content }, at..end);
        Some(end)
    }

    /// A name, or the literal or raw identifier that its letters open.
    fn word(&mut self, at: usize) -> Option<usize> {
        let bytes = self.bytes;
        let end = word_end(bytes, at);
        let behind = bytes.get(end).copied();
        match (&bytes[at..end], behind) {
            (_, Some(next)) if next >= 0x80 => None,
            (b"r", Some(b'#')) if bytes.get(end + 1).is_some_and(|&next| starts_word(next)) => {
                self.raw_word(at, end + 1)
            }
            (b"r", Some(b'"' | b'#')) => self.raw(at, end, LiteralKind::RawStr),
            (b"br", Some(b'"' | b'#')) => self.raw(at, end, LiteralKind::RawByteStr),
            (b"cr", Some(b'"' | b'#')) => self.raw(at, end, LiteralKind::RawCStr),
            (b"b", Some(b'"')) => self.cooked(at, end, LiteralKind::ByteStr),
            (b"c", Some(b'"')) => self.cooked(at, end, LiteralKind::CStr),
            (b"b", Some(b'\'')) => self.byte(at),
            (_, Some(b'"' | b'#' | b'\'')) => None,
            _ => {
                self.push(Kind::Ident { raw: false }, at..end);
                Some(end)
            }
        }
    }

    /// A raw identifier from its `r` at `at`, whose name begins at `name`.
    fn raw_word(&mut self, at: usize, name: usize) -> Option<usize> {
        let bytes = self.bytes;
        let end = word_end(bytes, name);
        if matches!(
            &bytes[name..end],
            b"_" | b"super" | b"self" | b"Self" | b"crate"
        ) || bytes.get(end).is_some_and(|&next| next >= 0x80)
        {
            return None;
        }
        self.push(Kind::Ident { raw: true }, at..end);
        Some(end)
    }

    /// A run of signs that stand side by side ends before a quote and before a comment. It is cut from
    /// its first sign on by the first operator of `OPERATORS` that opens the rest, or by one sign where
    /// none does: a cut is one entry where the table joins the operator, and one entry a sign otherwise.
    fn signs(&mut self, at: usize) -> Option<usize> {
        let bytes = self.bytes;
        let mut end = at + 1;
        while bytes.get(end).is_some_and(|&next| is_sign(next))
            && !(bytes[end] == b'/' && matches!(bytes.get(end + 1), Some(b'/' | b'*')))
        {
            end += 1;
        }
        let mut from = at;
        while from < end {
            let rest = &bytes[from..end];
            let (width, joined) = OPERATORS
                .iter()
                .find(|(operator, _)| rest.starts_with(operator.as_bytes()))
                .map_or((1, false), |&(operator, joined)| (operator.len(), joined));
            if joined {
                self.push(Kind::Punct, from..from + width);
            } else {
                for sign in from..from + width {
                    if bytes[sign] == b'#' && matches!(bytes.get(sign + 1), Some(b'#' | b'"')) {
                        return None;
                    }
                    self.push(Kind::Punct, sign..sign + 1);
                }
            }
            from += width;
        }
        Some(end)
    }
}

/// Whether a string of `kind` holds `byte` outside an escape: a byte string holds ASCII alone, and a C
/// string holds no NUL.
fn holds(kind: LiteralKind, byte: u8) -> bool {
    match kind {
        LiteralKind::ByteStr | LiteralKind::RawByteStr => byte < 0x80,
        LiteralKind::CStr | LiteralKind::RawCStr => byte != 0,
        _ => true,
    }
}

/// The end of the escape whose backslash stands at `at` in a literal of `kind`. Each kind takes
/// `\n`, `\r`, `\t`, `\\`, `\'` and `\"`, each but a C string `\0`, and each string a backslash before a
/// line feed. `\x` takes two hexadecimal digits: up to 7f in a string and a character, and not 00 in
/// a C string. A string, a character and a C string take `\u{...}`, a C string not that of NUL.
fn escape(bytes: &[u8], at: usize, kind: LiteralKind) -> Option<usize> {
    use LiteralKind::{ByteStr, CStr, Char, Str};
    match *bytes.get(at + 1)? {
        b'n' | b'r' | b't' | b'\\' | b'\'' | b'"' => Some(at + 2),
        b'0' if kind != CStr => Some(at + 2),
        b'\n' if matches!(kind, Str | ByteStr | CStr) => Some(at + 2),
        b'x' => {
            let (high, low) = (*bytes.get(at + 2)?, *bytes.get(at + 3)?);
            let held = match kind {
                Str | Char => matches!(high, b'0'..=b'7'),
                CStr => high.is_ascii_hexdigit() && (high, low) != (b'0', b'0'),
                _ => high.is_ascii_hexdigit(),
            };
            (held && low.is_ascii_hexdigit()).then_some(at + 4)
        }
        b'u' if matches!(kind, Str | Char | CStr) => {
            let (end, value) = unicode(bytes, at + 2)?;
            (kind != CStr || value != '\0').then_some(end)
        }
        _ => None,
    }
}

/// The end and the character of the braces at `at` that hold one to six hexadecimal digits of a
/// character's number, with underscores behind the first digit.
fn unicode(bytes: &[u8], mut at: usize) -> Option<(usize, char)> {
    if *bytes.get(at)? != b'{' {
        return None;
    }
    let (mut value, mut digits) = (0u32, 0);
    loop {
        at += 1;
        let byte = *bytes.get(at)?;
        let digit = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => 10 + byte - b'a',
            b'A'..=b'F' => 10 + byte - b'A',
            b'_' if digits > 0 => continue,
            b'}' if digits > 0 => return char::from_u32(value).map(|value| (at + 1, value)),
            _ => return None,
        };
        if digits == 6 {
            return None;
        }
        value = value * 16 + u32::from(digit);
        digits += 1;
    }
}

/// The end of the digits and underscores at `at` behind a base prefix, where one digit or more stands
/// and each is a digit of the base.
fn based_end(bytes: &[u8], mut at: usize, base: u8) -> Option<usize> {
    let mut digits = 0;
    while let Some(&byte) = bytes.get(at) {
        let digit = match (base, byte) {
            (_, b'_') => false,
            (b'x', _) if byte.is_ascii_hexdigit() => true,
            (b'b', b'0' | b'1') | (b'o', b'0'..=b'7') => true,
            (b'b' | b'o', b'0'..=b'9') => return None,
            _ => break,
        };
        digits += usize::from(digit);
        at += 1;
    }
    (digits > 0).then_some(at)
}

fn digits_end(bytes: &[u8], mut at: usize) -> usize {
    while bytes
        .get(at)
        .is_some_and(|&byte| byte.is_ascii_digit() || byte == b'_')
    {
        at += 1;
    }
    at
}

fn word_end(bytes: &[u8], mut at: usize) -> usize {
    while bytes
        .get(at)
        .is_some_and(|&byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        at += 1;
    }
    at
}

fn starts_word(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

/// The signs `proc-macro2` reads as punctuation, but for the quote.
fn is_sign(byte: u8) -> bool {
    matches!(
        byte,
        b'~' | b'!'
            | b'@'
            | b'#'
            | b'$'
            | b'%'
            | b'^'
            | b'&'
            | b'*'
            | b'-'
            | b'='
            | b'+'
            | b'|'
            | b';'
            | b':'
            | b','
            | b'<'
            | b'.'
            | b'>'
            | b'/'
            | b'?'
    )
}

/// The bytes of the character whose first byte is `first`.
fn width(first: u8) -> usize {
    match first {
        0..0x80 => 1,
        0x80..0xe0 => 2,
        0xe0..0xf0 => 3,
        _ => 4,
    }
}
