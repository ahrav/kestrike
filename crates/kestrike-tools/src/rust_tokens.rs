//! `read` gives a Rust text's tokens as one flat table, or one refusal of the whole text with a line and
//! a reason.
//!
//! Entries stand in source order, each group before its contents. Each holds its byte range and line in
//! the text as given, a leading U+FEFF counted, the index of the group that holds it and its place there.
//! `read` clears the calling thread's source map of `proc-macro2` on every return.

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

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
        Some(
            self.entries[from..]
                .iter()
                .enumerate()
                .take_while(move |(_, entry)| entry.range.start < end)
                .filter(move |(_, entry)| entry.group == group)
                .map(move |(offset, entry)| (from + offset, entry)),
        )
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
                "an unpaired or mismatched bracket, an unclosed comment or literal, or a character that starts no token"
            }
            Reason::Frontmatter => "a frontmatter block opens the text",
            Reason::Gap => "a character between tokens is neither white space nor inside a comment",
            Reason::Prefix => "an identifier stands directly before `#`, `\"` or `'`",
            Reason::GuardedPrefix => "a `#` stands directly before `#` or `\"`",
            Reason::EmptyExponent => "a number's exponent holds no digit",
            Reason::BasedFloat => {
                "a number with a base prefix stands directly before a fraction's `.` or an exponent's `e`"
            },
            Reason::TooLong => "the text holds 2^32 - 1 bytes or more",
        })
    }
}

/// For a text shorter than `LIMIT` bytes, the character count plus one fits in a `u32`.
const LIMIT: usize = u32::MAX as usize;

const ERROR_MARKER: &str = "(/*ERROR*/)";

const GLUED: [&str; 4] = ["::", "=>", "->", ".."];

const TWO_SIGNS: [&str; 21] = [
    "&&", "||", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "^=", "&=", "|=", "==", "!=", ">=", "<=",
    "..", "::", "->", "=>", "<-",
];

const THREE_SIGNS: [&str; 4] = ["<<=", ">>=", "...", "..="];

pub fn read(text: &str) -> Result<Tokens, Refusal> {
    let _clear = ClearSpans::new();
    if text.len() >= LIMIT {
        return Err(Refusal {
            line: 1,
            reason: Reason::TooLong,
        });
    }
    let lines = Lines::new(text);
    let start = shebang_end(text);
    let first = skip_white(text, start);
    if text[first..].starts_with("---") {
        return Err(lines.refusal(first, Reason::Frontmatter));
    }
    let stream: TokenStream =
        view(&text[start..])
            .parse()
            .map_err(|error: proc_macro2::LexError| {
                lines.refusal(start + error.span().byte_range().start, Reason::Lex)
            })?;
    let mut walk = Walk {
        text,
        base: start,
        lines: &lines,
        entries: Vec::new(),
        leaves: Vec::new(),
    };
    walk.run(stream);
    check(text, start, &walk.leaves).map_err(|(at, reason)| lines.refusal(at, reason))?;
    Ok(Tokens {
        entries: walk.entries,
    })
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

struct Lines {
    feeds: Vec<usize>,
}

impl Lines {
    fn new(text: &str) -> Self {
        let feeds = text
            .bytes()
            .enumerate()
            .filter(|&(_, byte)| byte == b'\n')
            .map(|(at, _)| at)
            .collect();
        Lines { feeds }
    }

    fn line(&self, at: usize) -> usize {
        1 + self.feeds.partition_point(|&feed| feed < at)
    }

    fn refusal(&self, at: usize, reason: Reason) -> Refusal {
        Refusal {
            line: self.line(at),
            reason,
        }
    }
}

#[derive(Clone, Copy)]
enum Check {
    Plain,
    Word,
    Pound,
    Refuse(Reason),
}

struct Leaf {
    range: Range<usize>,
    check: Check,
}

struct Frame {
    trees: std::iter::Peekable<proc_macro2::token_stream::IntoIter>,
    group: Option<usize>,
    places: usize,
    close: Option<usize>,
}

struct Walk<'a> {
    text: &'a str,
    base: usize,
    lines: &'a Lines,
    entries: Vec<Entry>,
    leaves: Vec<Leaf>,
}

impl Walk<'_> {
    fn run(&mut self, stream: TokenStream) {
        let mut stack = vec![Frame {
            trees: stream.into_iter().peekable(),
            group: None,
            places: 0,
            close: None,
        }];
        while let Some(frame) = stack.last_mut() {
            let Some(tree) = frame.trees.next() else {
                if let Some(close) = frame.close {
                    self.leaf(close..close + 1, Check::Plain);
                }
                stack.pop();
                continue;
            };
            let range = self.range(tree.span());
            match tree {
                TokenTree::Group(group) => {
                    let bracket = match group.delimiter() {
                        Delimiter::Parenthesis => Bracket::Parenthesis,
                        Delimiter::Bracket => Bracket::Square,
                        Delimiter::Brace => Bracket::Brace,
                        Delimiter::None => unreachable!("a group lexed from text has brackets"),
                    };
                    let (index, close) = self.group(frame, bracket, range);
                    stack.push(Frame {
                        trees: group.stream().into_iter().peekable(),
                        group: Some(index),
                        places: 0,
                        close: Some(close),
                    });
                }
                TokenTree::Ident(_) => {
                    let raw = self.text[range.clone()].starts_with("r#");
                    self.push(frame, Kind::Ident { raw }, range.clone());
                    self.leaf(range, if raw { Check::Plain } else { Check::Word });
                }
                TokenTree::Literal(_) if &self.text[range.clone()] == ERROR_MARKER => {
                    let (_, close) = self.group(frame, Bracket::Parenthesis, range);
                    self.leaf(close..close + 1, Check::Plain);
                }
                TokenTree::Literal(_) => self.literal(frame, range),
                TokenTree::Punct(_) if range.len() != 1 => self.doc_comment(frame, range),
                TokenTree::Punct(sign) if sign.as_char() == '\'' => self.lifetime(frame, range),
                TokenTree::Punct(sign) => self.signs(frame, sign.as_char(), range.start),
            }
        }
    }

    fn literal(&mut self, frame: &mut Frame, range: Range<usize>) {
        let (kind, content, check) = match quoted(self.text, range.clone()) {
            Some((kind, content)) => (kind, Some(content), Check::Plain),
            None => {
                let number = number(self.text, range.start);
                let check = match number.refusal {
                    Some(reason) => Check::Refuse(reason),
                    None if number.end != range.end => Check::Refuse(Reason::Lex),
                    None => Check::Plain,
                };
                let kind = if number.float {
                    LiteralKind::Float
                } else {
                    LiteralKind::Integer
                };
                (kind, None, check)
            }
        };
        self.push(frame, Kind::Literal { kind, content }, range.clone());
        self.leaf(range, check);
    }

    fn doc_comment(&mut self, frame: &mut Frame, range: Range<usize>) {
        while frame
            .trees
            .peek()
            .is_some_and(|next| self.range(next.span()) == range)
        {
            frame.trees.next();
        }
        self.push(frame, Kind::DocComment, range.clone());
        self.leaf(range, Check::Plain);
    }

    fn lifetime(&mut self, frame: &mut Frame, mut range: Range<usize>) {
        if let Some(TokenTree::Ident(name)) = frame.trees.peek() {
            let name = self.range(name.span());
            if name.start == range.end {
                range.end = name.end;
                frame.trees.next();
                self.push(frame, Kind::Lifetime, range.clone());
                self.leaf(range, Check::Plain);
                return;
            }
        }
        self.leaf(range, Check::Refuse(Reason::Lex));
    }

    fn signs(&mut self, frame: &mut Frame, first: char, start: usize) {
        let mut run = String::from(first);
        let mut end = start + 1;
        while let Some(TokenTree::Punct(next)) = frame.trees.peek() {
            let range = self.range(next.span());
            if next.as_char() == '\'' || range.len() != 1 || range.start != end {
                break;
            }
            run.push(next.as_char());
            end = range.end;
            frame.trees.next();
        }
        let mut at = 0;
        while at < run.len() {
            let rest = &run[at..];
            let width = if THREE_SIGNS.iter().any(|sign| rest.starts_with(sign)) {
                3
            } else if TWO_SIGNS.iter().any(|sign| rest.starts_with(sign)) {
                2
            } else {
                1
            };
            let chunk = &rest[..width];
            if GLUED.contains(&chunk) {
                self.push(frame, Kind::Punct, start + at..start + at + 2);
                self.leaf(start + at..start + at + 2, Check::Plain);
            } else {
                for (offset, sign) in chunk.char_indices() {
                    let range = start + at + offset..start + at + offset + 1;
                    let check = if sign == '#' {
                        Check::Pound
                    } else {
                        Check::Plain
                    };
                    self.push(frame, Kind::Punct, range.clone());
                    self.leaf(range, check);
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
        );
        self.leaf(open..open + 1, Check::Plain);
        (index, close)
    }

    fn push(&mut self, frame: &mut Frame, kind: Kind, range: Range<usize>) -> usize {
        self.entries.push(Entry {
            kind,
            line: self.lines.line(range.start),
            range,
            group: frame.group,
            place: frame.places,
        });
        frame.places += 1;
        self.entries.len() - 1
    }

    fn leaf(&mut self, range: Range<usize>, check: Check) {
        self.leaves.push(Leaf { range, check });
    }

    fn range(&self, span: proc_macro2::Span) -> Range<usize> {
        let range = span.byte_range();
        self.base + range.start..self.base + range.end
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

struct Number {
    end: usize,
    float: bool,
    refusal: Option<Reason>,
}

fn number(text: &str, start: usize) -> Number {
    let bytes = text.as_bytes();
    let base = match bytes.get(start..start + 2) {
        Some([b'0', base @ (b'b' | b'o' | b'x')]) => Some(*base),
        _ => None,
    };
    let refused = |reason| Number {
        end: start,
        float: false,
        refusal: Some(reason),
    };
    let mut at = match base {
        Some(b'x') => digits(bytes, start + 2, u8::is_ascii_hexdigit),
        Some(_) => digits(bytes, start + 2, u8::is_ascii_digit),
        None => digits(bytes, start, u8::is_ascii_digit),
    };
    let mut float = false;
    if bytes.get(at) == Some(&b'.')
        && !text[at + 1..].starts_with(|c: char| c == '.' || is_id_start(c))
    {
        if base.is_some() {
            return refused(Reason::BasedFloat);
        }
        float = true;
        at += 1;
        if !bytes.get(at).is_some_and(u8::is_ascii_digit) {
            return Number {
                end: at,
                float,
                refusal: None,
            };
        }
        at = digits(bytes, at, u8::is_ascii_digit);
    }
    if matches!(bytes.get(at), Some(b'e' | b'E')) && base != Some(b'x') {
        if base.is_some() {
            return refused(Reason::BasedFloat);
        }
        at += 1;
        if matches!(bytes.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        let end = digits(bytes, at, u8::is_ascii_digit);
        if !bytes[at..end].iter().any(u8::is_ascii_digit) {
            return refused(Reason::EmptyExponent);
        }
        (at, float) = (end, true);
    }
    if text[at..].starts_with(is_id_start) {
        at += text[at..]
            .find(|c: char| !unicode_ident::is_xid_continue(c))
            .unwrap_or(text.len() - at);
    }
    Number {
        end: at,
        float,
        refusal: None,
    }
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

fn check(text: &str, start: usize, leaves: &[Leaf]) -> Result<(), (usize, Reason)> {
    let bytes = text.as_bytes();
    let mut end = start;
    for leaf in leaves {
        gap(text, end, leaf.range.start)?;
        let next = bytes.get(leaf.range.end);
        let reason = match leaf.check {
            Check::Plain => None,
            Check::Word => matches!(next, Some(b'#' | b'"' | b'\'')).then_some(Reason::Prefix),
            Check::Pound => matches!(next, Some(b'#' | b'"')).then_some(Reason::GuardedPrefix),
            Check::Refuse(reason) => Some(reason),
        };
        if let Some(reason) = reason {
            return Err((leaf.range.start, reason));
        }
        end = leaf.range.end;
    }
    gap(text, end, text.len())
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

fn shebang_end(text: &str) -> usize {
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

fn skip_white(text: &str, mut at: usize) -> usize {
    while let Some(c) = text[at..].chars().next().filter(|&c| is_white(c)) {
        at += c.len_utf8();
    }
    at
}

fn is_white(c: char) -> bool {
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
