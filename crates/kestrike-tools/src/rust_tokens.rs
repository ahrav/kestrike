//! `read` gives a Rust text's tokens as one flat table, or one refusal of the whole text with a line and
//! a reason.
//!
//! Entries stand in source order, each group before its contents. Each holds its byte range and line in
//! the text as given, a leading U+FEFF counted, the index of the group that holds it and its place there.
//! `read` takes the table of a text from `scan`, one forward pass over the text's bytes, where that pass
//! reads the text, and from the walk over `proc-macro2`'s parse otherwise: for each text the walk refuses
//! and each form `scan` declines. A table from `scan` is the walk's table of that text.
//! In the walk a byte range and a line come from the line and column of the token's span through `Lines`,
//! which the walk builds from the text `proc-macro2` parses. `read` needs `proc-macro2`'s own parser.
//! Inside a procedural macro's expansion, where the compiler's parser is active, `read` panics at entry on
//! any text. Under `cfg(fuzzing)` that own parser gives spans no place in the text: for a text that `scan`
//! declines, `read` refuses a text that holds a token, or panics where the walk reaches a group.
//! `read` clears the calling thread's source map of `proc-macro2` on every return.

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use proc_macro2::{Delimiter, LineColumn, TokenStream, TokenTree};

mod scan;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tokens {
    entries: Vec<Entry>,
}

impl Tokens {
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn direct_entries(
        &self,
        group: Option<usize>,
    ) -> Option<impl Iterator<Item = (usize, &Entry)>> {
        let (from, end) = match group {
            None => (0, usize::MAX),
            Some(index) => match self.entries.get(index) {
                Some(entry) if matches!(entry.kind, Kind::Group { .. }) => {
                    (index + 1, entry.range.end)
                }
                _ => return None,
            },
        };
        let mut at = from;
        Some(std::iter::from_fn(move || {
            let entry = self
                .entries
                .get(at)
                .filter(|entry| entry.range.start < end)?;
            let index = at;
            at = match entry.kind {
                Kind::Group { .. } => self
                    .entries
                    .partition_point(|next| next.range.start < entry.range.end),
                _ => at + 1,
            };
            Some((index, entry))
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    kind: Kind,
    range: Range<usize>,
    line: usize,
    group: Option<usize>,
    place: usize,
}

impl Entry {
    pub fn kind(&self) -> &Kind {
        &self.kind
    }

    /// A group's range runs from its open bracket to its close bracket.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// 1 plus the count of line feeds before the entry's first byte.
    pub fn line(&self) -> usize {
        self.line
    }

    /// The index in [`Tokens::entries`] of the group that holds this entry directly, or `None` at the top.
    pub fn group(&self) -> Option<usize> {
        self.group
    }

    /// The index of this entry among the direct entries of its group, or of the top.
    pub fn place(&self) -> usize {
        self.place
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Keywords and `_` are identifiers.
    Ident {
        raw: bool,
    },
    /// A lifetime or a label, from the quote to the end of the name.
    Lifetime,
    /// `content` is the byte range between the quotes, and `None` for a number; a suffix lies outside it.
    Literal {
        kind: LiteralKind,
        content: Option<Range<usize>>,
    },
    Punct,
    /// `open` and `close` are the byte offsets of the two brackets.
    Group {
        bracket: Bracket,
        open: usize,
        close: usize,
    },
    /// A line or block doc comment, outer or inner.
    DocComment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiteralKind {
    Str,
    RawStr,
    ByteStr,
    RawByteStr,
    CStr,
    RawCStr,
    Char,
    Byte,
    Integer,
    Float,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bracket {
    Parenthesis,
    Square,
    Brace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    line: usize,
    reason: Reason,
}

impl Refusal {
    pub fn line(&self) -> usize {
        self.line
    }

    pub fn reason(&self) -> Reason {
        self.reason
    }
}

/// Each `Reason` names the cause of a [`Refusal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Lex,
    Frontmatter,
    Gap,
    Prefix,
    GuardedPrefix,
    EmptyExponent,
    BasedFloat,
    TooLong,
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Reason::Lex => {
                "a token does not lex: an unpaired or mismatched bracket, an unclosed comment, a doc comment or a literal that is unclosed or malformed, a malformed identifier or lifetime, a number that ends elsewhere than the compiler's lexer ends it, or a character that starts no token"
            }
            Reason::Frontmatter => "a frontmatter block opens the text",
            Reason::Gap => "a character outside every token is neither white space nor inside a comment",
            Reason::Prefix => "an identifier stands directly before `#`, `\"` or `'`",
            Reason::GuardedPrefix => "a `#` stands directly before `#` or `\"`",
            Reason::EmptyExponent => "a number's exponent holds no digit",
            Reason::BasedFloat => {
                "a number with a base prefix stands directly before a fraction's `.` or an exponent's `e` or `E`"
            },
            Reason::TooLong => "the text holds 2^32 - 1 bytes or more",
        })
    }
}

/// For a text shorter than `LIMIT` bytes, the character count plus one fits in a `u32`.
const LIMIT: usize = u32::MAX as usize;

const ERROR_MARKER: &str = "(/*ERROR*/)";

#[rustfmt::skip]
const OPERATORS: &[(&str, bool)] = &[
    ("<<=", false), (">>=", false), ("...", false), ("..=", false), ("::", true), ("->", true),
    ("=>", true), ("..", true), ("&&", false), ("||", false), ("<<", false), (">>", false),
    ("+=", false), ("-=", false), ("*=", false), ("/=", false), ("%=", false), ("^=", false),
    ("&=", false), ("|=", false), ("==", false), ("!=", false), (">=", false), ("<=", false),
    ("<-", false),
];

/// `read` needs `proc-macro2`'s own parser. Inside a procedural macro's expansion, where the
/// compiler's parser is active, `read` panics at entry on any text. Under `cfg(fuzzing)` that own
/// parser gives spans no place in the text: for a text that `scan` declines, `read` refuses a text
/// that holds a token, or panics where the walk reaches a group.
pub fn read(text: &str) -> Result<Tokens, Refusal> {
    let _clear = ClearSpans::new();
    if let Some(tokens) = scan::scan(text) {
        return Ok(tokens);
    }
    walked(text)
}

/// The table of `text` by a walk over `proc-macro2`'s parse, or the refusal of `text`. `scan` returns
/// this table for each text it reads, and this function names the line and the reason of each refusal.
fn walked(text: &str) -> Result<Tokens, Refusal> {
    if text.len() >= LIMIT {
        return Err(Refusal {
            line: 1,
            reason: Reason::TooLong,
        });
    }
    let start = shebang_end(text);
    let code = text[start..].trim_start_matches(is_white);
    if code.starts_with("---") {
        return Err(refusal(text, text.len() - code.len(), Reason::Frontmatter));
    }
    let (stream, lines) = parsed(text, start, Lines::new).map_err(|error| Refusal {
        // `text[..start]` holds no line feed, so a line of the parsed slice is that line of `text`.
        // Under `cfg(fuzzing)`, every span reports line 0, so lex refusals use line 1. Each span of a
        // text that lexes maps to the empty range in that build.
        line: error.span().start().line.max(1),
        reason: Reason::Lex,
    })?;
    let mut walk = Walk {
        text,
        lines,
        entries: Vec::new(),
        end: start,
        refused: None,
    };
    walk.run(stream);
    match walk
        .refused
        .or_else(|| gap(text, walk.end, text.len()).err())
    {
        Some((at, reason)) => Err(refusal(text, at, reason)),
        None => Ok(Tokens {
            entries: walk.entries,
        }),
    }
}

/// `index` receives the view `proc-macro2` parsed, so each span's line and column refer to the text
/// the table indexes. `parsed` calls `index` once, after a successful parse. A stream without a token
/// has no span to place, so its table indexes the empty slice.
fn parsed<T>(
    text: &str,
    start: usize,
    index: impl FnOnce(&str, usize) -> T,
) -> Result<(TokenStream, T), proc_macro2::LexError> {
    let view = view(&text[start..]);
    let stream: TokenStream = view.parse()?;
    let indexed = if stream.is_empty() { "" } else { &*view };
    Ok((stream, index(indexed, start)))
}

fn refusal(text: &str, at: usize, reason: Reason) -> Refusal {
    Refusal {
        line: 1 + line_feeds(&text.as_bytes()[..at]),
        reason,
    }
}

fn line_feeds(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&byte| byte == b'\n').count()
}

struct ClearSpans;

impl ClearSpans {
    fn new() -> Self {
        proc_macro2::extra::invalidate_current_thread_spans();
        ClearSpans
    }
}

impl Drop for ClearSpans {
    fn drop(&mut self) {
        proc_macro2::extra::invalidate_current_thread_spans();
    }
}

enum Check {
    Plain,
    Word,
    Pound,
    Refuse(Reason),
}

struct Frame {
    trees: std::iter::Peekable<proc_macro2::token_stream::IntoIter>,
    group: Option<usize>,
    places: usize,
    close: Option<usize>,
}

struct Walk<'a> {
    text: &'a str,
    lines: Lines,
    entries: Vec<Entry>,
    end: usize,
    refused: Option<(usize, Reason)>,
}

impl Walk<'_> {
    fn run(&mut self, stream: TokenStream) {
        let mut stack = vec![Frame {
            trees: stream.into_iter().peekable(),
            group: None,
            places: 0,
            close: None,
        }];
        while self.refused.is_none()
            && let Some(frame) = stack.last_mut()
        {
            let Some(tree) = frame.trees.next() else {
                if let Some(close) = frame.close {
                    self.leaf(close..close + 1, Check::Plain);
                }
                stack.pop();
                continue;
            };
            // Each entry pushed for this tree starts on `line`, since the signs of a run stand side
            // by side. The parsed view keeps the line feeds of `self.text`, so `line` is a line of it.
            let (range, line) = self.lines.placed(tree.span());
            match tree {
                TokenTree::Group(group) => {
                    let bracket = match group.delimiter() {
                        Delimiter::Parenthesis => Bracket::Parenthesis,
                        Delimiter::Bracket => Bracket::Square,
                        Delimiter::Brace => Bracket::Brace,
                        Delimiter::None => unreachable!("a group lexed from text has brackets"),
                    };
                    let (index, close) = self.group(frame, bracket, range, line);
                    let children = group.stream();
                    drop(group);
                    stack.push(Frame {
                        trees: children.into_iter().peekable(),
                        group: Some(index),
                        places: 0,
                        close: Some(close),
                    });
                }
                TokenTree::Ident(_) => {
                    let raw = self.text[range.clone()].starts_with("r#");
                    let check = if raw { Check::Plain } else { Check::Word };
                    self.token(frame, Kind::Ident { raw }, range, line, check);
                }
                TokenTree::Literal(_) if &self.text[range.clone()] == ERROR_MARKER => {
                    let (_, close) = self.group(frame, Bracket::Parenthesis, range, line);
                    self.leaf(close..close + 1, Check::Plain);
                }
                TokenTree::Literal(_) => self.literal(frame, range, line),
                TokenTree::Punct(_) if heads_doc_comment(&range) => {
                    self.doc_comment(frame, range, line)
                }
                TokenTree::Punct(sign) if sign.as_char() == '\'' => {
                    self.lifetime(frame, range, line)
                }
                TokenTree::Punct(_) => self.signs(frame, range.start, line),
            }
        }
    }

    fn literal(&mut self, frame: &mut Frame, range: Range<usize>, line: usize) {
        let (kind, content) = match quoted(self.text, range.clone()) {
            Some((kind, content)) => (kind, Some(content)),
            None => match number(self.text, range.start) {
                Ok((end, kind)) if end == range.end => (kind, None),
                Ok(_) => return self.leaf(range, Check::Refuse(Reason::Lex)),
                Err(reason) => return self.leaf(range, Check::Refuse(reason)),
            },
        };
        let raw = matches!(
            kind,
            LiteralKind::RawStr | LiteralKind::RawByteStr | LiteralKind::RawCStr
        );
        let check = if raw && lone_return(self.text, range.clone()) {
            Check::Refuse(Reason::Lex)
        } else {
            Check::Plain
        };
        self.token(frame, Kind::Literal { kind, content }, range, line, check);
    }

    fn doc_comment(&mut self, frame: &mut Frame, range: Range<usize>, line: usize) {
        // Each tree behind the `#` whose range equals the `#`'s is part of the same doc comment.
        while frame
            .trees
            .peek()
            .is_some_and(|next| self.lines.range(next.span()) == range)
        {
            frame.trees.next();
        }
        let check = if lone_return(self.text, range.clone()) {
            Check::Refuse(Reason::Lex)
        } else {
            Check::Plain
        };
        self.token(frame, Kind::DocComment, range, line, check);
    }

    fn lifetime(&mut self, frame: &mut Frame, mut range: Range<usize>, line: usize) {
        if let Some(TokenTree::Ident(name)) = frame.trees.peek() {
            let name = self.lines.range(name.span());
            if name.start == range.end {
                range.end = name.end;
                frame.trees.next();
                return self.token(frame, Kind::Lifetime, range, line, Check::Plain);
            }
        }
        self.leaf(range, Check::Refuse(Reason::Lex));
    }

    fn signs(&mut self, frame: &mut Frame, start: usize, line: usize) {
        let mut end = start + 1;
        while let Some(TokenTree::Punct(next)) = frame.trees.peek() {
            let range = self.lines.range(next.span());
            if next.as_char() == '\'' || heads_doc_comment(&range) || range.start != end {
                break;
            }
            end = range.end;
            frame.trees.next();
        }
        let text = self.text;
        let mut at = start;
        while at < end && self.refused.is_none() {
            let rest = &text[at..end];
            let (width, joined) = OPERATORS
                .iter()
                .find(|(operator, _)| rest.starts_with(operator))
                .map_or((1, false), |&(operator, joined)| (operator.len(), joined));
            if joined {
                self.token(frame, Kind::Punct, at..at + width, line, Check::Plain);
            } else {
                for sign in at..at + width {
                    let check = if text.as_bytes()[sign] == b'#' {
                        Check::Pound
                    } else {
                        Check::Plain
                    };
                    self.token(frame, Kind::Punct, sign..sign + 1, line, check);
                }
            }
            at += width;
        }
    }

    fn group(
        &mut self,
        frame: &mut Frame,
        bracket: Bracket,
        range: Range<usize>,
        line: usize,
    ) -> (usize, usize) {
        let (open, close) = (range.start, range.end - 1);
        let index = self.push(
            frame,
            Kind::Group {
                bracket,
                open,
                close,
            },
            range,
            line,
        );
        self.leaf(open..open + 1, Check::Plain);
        (index, close)
    }

    fn token(
        &mut self,
        frame: &mut Frame,
        kind: Kind,
        range: Range<usize>,
        line: usize,
        check: Check,
    ) {
        if self.refused.is_some() {
            return;
        }
        self.push(frame, kind, range.clone(), line);
        self.leaf(range, check);
    }

    fn push(&mut self, frame: &mut Frame, kind: Kind, range: Range<usize>, line: usize) -> usize {
        self.entries.push(Entry {
            kind,
            line,
            range,
            group: frame.group,
            place: frame.places,
        });
        frame.places += 1;
        self.entries.len() - 1
    }

    /// Callers pass leaves in ascending byte order, so the bytes from `self.end` to `range.start`
    /// are the ones no token covers.
    fn leaf(&mut self, range: Range<usize>, check: Check) {
        if self.refused.is_some() {
            return;
        }
        if let Err(refused) = gap(self.text, self.end, range.start) {
            self.refused = Some(refused);
            return;
        }
        let next = self.text.as_bytes().get(range.end);
        let reason = match check {
            Check::Plain => None,
            Check::Word => matches!(next, Some(b'#' | b'"' | b'\'')).then_some(Reason::Prefix),
            Check::Pound => matches!(next, Some(b'#' | b'"')).then_some(Reason::GuardedPrefix),
            Check::Refuse(reason) => Some(reason),
        };
        match reason {
            Some(reason) => self.refused = Some((range.start, reason)),
            None => self.end = range.end,
        }
    }
}

/// `Lines` gives the byte offset in a text of a line and column that `proc-macro2` reports for a span
/// of the slice it parsed, which starts at byte `base` of the text. The text holds no line feed
/// before `base` and the slice keeps the line feeds of the text behind it, so a line of the slice is
/// that line of the text.
///
/// Each line feed starts a new line at the following position, and columns count characters from
/// zero, so line `l` and column `c` denote character offset `starts[l - 1] + c` of the slice, which
/// can equal the slice's character count. `wide` holds, in ascending order, the character offset of
/// each character longer than one byte, once for each byte the character holds beyond one. The byte
/// offset in the slice of a character offset is that offset plus the count of `wide` entries with a
/// smaller character offset. `starts` takes one word per line and `wide` one word per byte beyond a
/// character's first, so `wide` is empty for an ASCII slice.
struct Lines {
    base: usize,
    starts: Vec<usize>,
    wide: Vec<usize>,
}

impl Lines {
    fn new(slice: &str, base: usize) -> Self {
        let mut lines = Lines {
            base,
            starts: Vec::new(),
            wide: Vec::new(),
        };
        // The slice-wide ASCII check skips per-line UTF-8 checks because each ASCII character
        // occupies one byte.
        let plain = slice.is_ascii();
        let mut from = 0;
        for line in slice.split('\n') {
            lines.starts.push(from - lines.wide.len());
            if !plain && !line.is_ascii() {
                for (at, c) in line.char_indices().filter(|(_, c)| c.len_utf8() > 1) {
                    let offset = from + at - lines.wide.len();
                    lines
                        .wide
                        .extend(std::iter::repeat_n(offset, c.len_utf8() - 1));
                }
            }
            from += line.len() + 1;
        }
        lines
    }

    fn range(&self, span: proc_macro2::Span) -> Range<usize> {
        self.placed(span).0
    }

    /// The byte range of `span` and the line of its start in the text, line 1 for a span that
    /// reports line 0.
    ///
    /// The pinned `proc-macro2` reports a span's end as the position directly after the span's last
    /// character, so the end's byte offset is the exclusive end of the range. A span from no source
    /// reports column 0 at both ends on line 1, or on line 0 under `cfg(fuzzing)`, and either gives
    /// the empty range at `base`. Under `cfg(fuzzing)`, every span maps to that range.
    fn placed(&self, span: proc_macro2::Span) -> (Range<usize>, usize) {
        let start = span.start();
        (self.byte(start)..self.byte(span.end()), start.line.max(1))
    }

    /// `at` must be a place in the slice `self` was built for. Line 0, which `proc-macro2` reports for
    /// every span when built under `cfg(fuzzing)`, gives `base`, the start of the empty range.
    fn byte(&self, at: LineColumn) -> usize {
        let Some(line) = at.line.checked_sub(1) else {
            return self.base;
        };
        let offset = self.starts[line] + at.column;
        // Through the first wide character's start, character offsets equal byte offsets within the
        // slice.
        if self.wide.first().is_none_or(|&first| offset <= first) {
            return self.base + offset;
        }
        self.base + offset + self.wide.partition_point(|&wide| wide < offset)
    }
}

fn quoted(text: &str, range: Range<usize>) -> Option<(LiteralKind, Range<usize>)> {
    let token = &text[range.clone()];
    let kind = match token.as_bytes() {
        [b'"', ..] => LiteralKind::Str,
        [b'r', ..] => LiteralKind::RawStr,
        [b'b', b'\'', ..] => LiteralKind::Byte,
        [b'b', b'"', ..] => LiteralKind::ByteStr,
        [b'b', b'r', ..] => LiteralKind::RawByteStr,
        [b'c', b'"', ..] => LiteralKind::CStr,
        [b'c', b'r', ..] => LiteralKind::RawCStr,
        [b'\'', ..] => LiteralKind::Char,
        _ => return None,
    };
    let quote = if matches!(kind, LiteralKind::Char | LiteralKind::Byte) {
        '\''
    } else {
        '"'
    };
    let (Some(open), Some(close)) = (token.find(quote), token.rfind(quote)) else {
        unreachable!("a quoted literal lexed from text holds its two quotes")
    };
    Some((kind, range.start + open + 1..range.start + close))
}

fn number(text: &str, start: usize) -> Result<(usize, LiteralKind), Reason> {
    let bytes = text.as_bytes();
    let base = match bytes.get(start..start + 2) {
        Some([b'0', base @ (b'b' | b'o' | b'x')]) => Some(*base),
        _ => None,
    };
    let mut at = match base {
        Some(b'x') => digits(bytes, start + 2, u8::is_ascii_hexdigit),
        Some(_) => digits(bytes, start + 2, u8::is_ascii_digit),
        None => digits(bytes, start, u8::is_ascii_digit),
    };
    let mut kind = LiteralKind::Integer;
    if bytes.get(at) == Some(&b'.')
        && !text[at + 1..].starts_with(|c: char| c == '.' || is_id_start(c))
    {
        if base.is_some() {
            return Err(Reason::BasedFloat);
        }
        kind = LiteralKind::Float;
        at = digits(bytes, at + 1, u8::is_ascii_digit);
    }
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        if base.is_some() {
            return Err(Reason::BasedFloat);
        }
        at += 1;
        if matches!(bytes.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        let end = digits(bytes, at, u8::is_ascii_digit);
        if !bytes[at..end].iter().any(u8::is_ascii_digit) {
            return Err(Reason::EmptyExponent);
        }
        (at, kind) = (end, LiteralKind::Float);
    }
    if text[at..].starts_with(is_id_start) {
        at += text[at..]
            .find(|c: char| !unicode_ident::is_xid_continue(c))
            .unwrap_or(text.len() - at);
    }
    Ok((at, kind))
}

fn heads_doc_comment(sign: &Range<usize>) -> bool {
    sign.len() != 1
}

fn lone_return(text: &str, range: Range<usize>) -> bool {
    let bytes = text.as_bytes();
    range
        .filter(|&at| bytes[at] == b'\r')
        .any(|at| bytes.get(at + 1) != Some(&b'\n'))
}

fn digits(bytes: &[u8], mut at: usize, digit: fn(&u8) -> bool) -> usize {
    while bytes
        .get(at)
        .is_some_and(|byte| digit(byte) || *byte == b'_')
    {
        at += 1;
    }
    at
}

fn gap(text: &str, from: usize, to: usize) -> Result<(), (usize, Reason)> {
    let at = trivia_end(text, from, to);
    if at < to {
        Err((at, Reason::Gap))
    } else {
        Ok(())
    }
}

fn trivia_end(text: &str, from: usize, to: usize) -> usize {
    let mut at = from;
    while let Some(c) = text[at..to].chars().next() {
        let rest = &text[at..to];
        at += if is_white(c) {
            c.len_utf8()
        } else if plain_line_comment(rest) {
            rest.find('\n').unwrap_or(rest.len())
        } else if plain_block_comment(rest) {
            block_comment_len(rest)
        } else {
            break;
        };
    }
    at
}

/// The end of what the compiler discards at the head of `text`, a file's source: one leading
/// U+FEFF and, behind it, the first line where it opens with `#!` and no `[` follows as the next
/// token, so an inner attribute at the head of a file is kept.
pub(crate) fn shebang_end(text: &str) -> usize {
    let bom = if text.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let rest = &text[bom..];
    match rest.strip_prefix("#!") {
        Some(tail) if !tail[trivia_end(tail, 0, tail.len())..].starts_with('[') => {
            bom + rest.find('\n').unwrap_or(rest.len())
        }
        _ => bom,
    }
}

/// Whether `text`, a file's source, opens with an interpreter line, which the compiler discards:
/// whether what [`shebang_end`] passes over holds more than a byte order mark.
pub(crate) fn interpreted(text: &str) -> bool {
    text[..shebang_end(text)].contains('#')
}

/// `proc-macro2` parses the text `view` returns. `lifetimes` and `continued` replace single ASCII
/// bytes with ASCII bytes, so the copy keeps the byte length and character boundaries of `text`, and
/// a span of the copy names the same range of `text`. Both functions preserve line feeds, so a line
/// and column of the copy name the same line and column of `text`.
fn view(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut copy: Option<Vec<u8>> = None;
    lifetimes(bytes, &mut copy);
    continued(bytes, &mut copy);
    match copy {
        Some(copy) => Cow::Owned(
            String::from_utf8(copy).expect("an ASCII byte in place of an ASCII byte keeps UTF-8"),
        ),
        None => Cow::Borrowed(text),
    }
}

/// The crate reads `'b"x"` as a quote sign and a byte string, where the compiler reads the
/// lifetime `'b` and the plain string `"x"`; with `a` as the name's first letter the crate reads
/// a lifetime and a plain string of the same widths. A match behind a quote that closes a character
/// or byte literal is that literal's suffix, and a match inside a string, a raw string or a comment
/// keeps that token's end.
fn lifetimes(bytes: &[u8], copy: &mut Option<Vec<u8>>) {
    for at in 0..bytes.len() {
        if bytes[at] == b'\''
            && matches!(
                &bytes[at + 1..],
                [b'b' | b'r' | b'c', b'"', ..] | [b'b' | b'c', b'r', b'"', ..]
            )
        {
            copy.get_or_insert_with(|| bytes.to_vec())[at + 1] = b'a';
        }
    }
}

fn continued(bytes: &[u8], copy: &mut Option<Vec<u8>>) {
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'\\' {
            at += 1;
            continue;
        }
        let run = bytes[at..]
            .iter()
            .take_while(|&&byte| byte == b'\\')
            .count();
        at += run;
        let feed = match &bytes[at..] {
            [b'\n', ..] => 1,
            [b'\r', b'\n', ..] => 2,
            _ => 0,
        };
        if run % 2 == 0 || feed == 0 {
            continue;
        }
        at += feed;
        while let Some(&byte) = bytes.get(at) {
            match byte {
                b' ' | b'\t' | b'\n' => {}
                b'\r' if bytes.get(at + 1) != Some(&b'\n') => {
                    copy.get_or_insert_with(|| bytes.to_vec())[at] = b' ';
                }
                b'\r' => {}
                _ => break,
            }
            at += 1;
        }
    }
}

/// Whether `c` is white space to the compiler's lexer, which passes over it between two tokens:
/// the tab, the line feed, the vertical tab, the form feed, the carriage return, the space, the
/// next line, the two direction marks and the two separators of lines and paragraphs.
pub(crate) fn is_white(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n'
            | '\u{b}'
            | '\u{c}'
            | '\r'
            | ' '
            | '\u{85}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

fn is_id_start(c: char) -> bool {
    c == '_' || unicode_ident::is_xid_start(c)
}

fn plain_line_comment(rest: &str) -> bool {
    rest.starts_with("//")
        && !rest.starts_with("//!")
        && (!rest.starts_with("///") || rest.starts_with("////"))
}

fn plain_block_comment(rest: &str) -> bool {
    rest.starts_with("/*")
        && !rest.starts_with("/*!")
        && (!rest.starts_with("/**") || rest.starts_with("/***") || rest.starts_with("/**/"))
}

fn block_comment_len(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    let mut depth = 0usize;
    let mut at = 0;
    while at + 1 < bytes.len() {
        match &bytes[at..at + 2] {
            b"/*" => {
                depth += 1;
                at += 2;
            }
            b"*/" => {
                depth -= 1;
                at += 2;
                if depth == 0 {
                    return at;
                }
            }
            _ => at += 1,
        }
    }
    bytes.len()
}

#[cfg(test)]
#[path = "rust_tokens_tests.rs"]
mod tests;
