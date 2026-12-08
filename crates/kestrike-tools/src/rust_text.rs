//! `lexemes` locates the comments, string literals and char literals of Rust source as byte spans, and
//! `code` blanks them with one space for each byte, keeping each newline, so an offset of the view is the
//! same offset of the source.
//!
//! [`code_text`] blanks each comment and keeps every literal; [`masked_literals`] blanks each lexeme,
//! comments included, behind its first character. Both write one space for each code point, keeping
//! each newline, so a byte offset of their result matches the source's only up to the first blanked
//! character outside ASCII.
//!
//! [`utf8_text`] and [`source_text`] read a file and decode it; [`utf8_decoded`] and
//! [`source_decoded`] decode bytes already read. The crate's `source_file` reads and closes a supplied
//! descriptor. The source readers and decoder convert CRLF to LF and keep lone carriage returns.

use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::str::Utf8Error;
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, WORD, compiled, is_digit, is_word};
use crate::fixtures::close;
use crate::ownership::PathError;
use crate::text::{Text, text};

pub static IGNORE: LazyLock<Regex> = LazyLock::new(|| {
    // `edge` matches a Python `\W` separator beside `ignore` within the attribute, a character outside
    // [`WORD`] and other than `]`, which ends the attribute.
    let edge = format!(r"[^\]{WORD}]");
    let after = format!(r"ignore(?:\]|{edge}[^\]]*\])");
    compiled(&format!(
        r"#\[{after}|#\[cfg_attr\((?:[^\]]*{edge})?{after}"
    ))
});

pub static FUNCTION: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?:#\[[^\]]*\]{SPACE}*)*(?:pub(?:\([^)]*\))?{SPACE}+)?(?:async{SPACE}+)?fn{SPACE}+(?:r#)?{WORD}+"
    ))
});

static BLOCK_EDGE: LazyLock<Regex> = LazyLock::new(|| compiled(r"/\*|\*/"));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lexeme {
    Comment,
    String,
    Char,
    Unclosed,
}

#[derive(Clone, Copy)]
enum Token {
    LineComment,
    BlockOpen,
    String,
    Char,
    Code,
}

/// `lexemes` returns each comment, string literal and char literal of `text` in order. Block comments nest,
/// and one that never closes is [`Lexeme::Unclosed`] and ends at the end of `text`.
pub fn lexemes(text: &str) -> Vec<(Lexeme, usize, usize)> {
    let mut found = Vec::new();
    let mut start = 0;
    while let Some((token, at, end)) = next_token(text, start) {
        start = end;
        let kind = match token {
            Token::BlockOpen => match block_comment_end(text, end) {
                Some(close) => {
                    start = close;
                    Lexeme::Comment
                }
                None => {
                    start = text.len();
                    Lexeme::Unclosed
                }
            },
            Token::LineComment => Lexeme::Comment,
            Token::String => Lexeme::String,
            Token::Char => Lexeme::Char,
            Token::Code => continue,
        };
        found.push((kind, at, start));
    }
    found
}

fn block_comment_end(text: &str, mut at: usize) -> Option<usize> {
    let mut depth = 1_usize;
    while depth > 0 {
        let edge = BLOCK_EDGE.find_at(text, at)?;
        depth = if edge.as_str() == "/*" {
            depth + 1
        } else {
            depth - 1
        };
        at = edge.end();
    }
    Some(at)
}

pub fn blank(text: &str) -> String {
    text.bytes()
        .map(|byte| if byte == b'\n' { '\n' } else { ' ' })
        .collect()
}

/// The offset `count` code points of `source` before `at`, or 0 when fewer stand there. `at` is a code
/// point boundary of `source`.
pub fn back(source: &str, at: usize, count: usize) -> usize {
    match count.checked_sub(1) {
        None => at,
        Some(last) => source[..at]
            .char_indices()
            .rev()
            .nth(last)
            .map_or(0, |(offset, _)| offset),
    }
}

/// The offset `count` code points of `source` after `at`, or the end of `source` when fewer stand there.
/// `at` is a code point boundary of `source`.
pub fn ahead(source: &str, at: usize, count: usize) -> usize {
    source[at..]
        .char_indices()
        .nth(count)
        .map_or(source.len(), |(offset, _)| at + offset)
}

pub fn code(text: &str) -> String {
    let mut view = String::with_capacity(text.len());
    let mut index = 0;
    for (_, start, end) in lexemes(text) {
        view.push_str(&text[index..start]);
        view.push_str(&blank(&text[start..end]));
        index = end;
    }
    view.push_str(&text[index..]);
    view
}

/// A block comment that never closes in the source at `path`, opening on the 1-based `line`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnclosedComment {
    path: PathBuf,
    line: usize,
}

impl UnclosedComment {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn line(&self) -> usize {
        self.line
    }

    /// Names the comment with the cited text’s code points and its one-based line.
    pub(crate) fn at_name(&self, name: &Text) -> Text {
        text!(
            name,
            ":",
            self.line,
            " opens a block comment that never closes"
        )
    }
}

/// `Display` keeps the caller's spelling of the path and writes each byte outside UTF-8 as Python's
/// `backslashreplace` writes it.
impl fmt::Display for UnclosedComment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.at_name(&Text::from_os(self.path.as_os_str())).fmt(f)
    }
}

impl std::error::Error for UnclosedComment {}

fn push_spaced(view: &mut String, span: &str) {
    view.extend(span.chars().map(|c| if c == '\n' { '\n' } else { ' ' }));
}

/// `text` with each comment of [`lexemes`] blanked and every other byte kept, so line numbers of the
/// result are the source's. A byte offset of the result matches `text`'s only up to the first blanked
/// character outside ASCII.
///
/// # Errors
///
/// `code_text` refuses a block comment that never closes with [`UnclosedComment`], whose line is 1
/// more than the line feeds ahead of the comment.
pub fn code_text(text: &str, path: &Path) -> Result<String, UnclosedComment> {
    let mut view = String::with_capacity(text.len());
    let mut index = 0;
    for (kind, start, end) in lexemes(text) {
        match kind {
            Lexeme::Unclosed => {
                return Err(UnclosedComment {
                    path: path.to_path_buf(),
                    line: text[..start].matches('\n').count() + 1,
                });
            }
            Lexeme::Comment => {
                view.push_str(&text[index..start]);
                push_spaced(&mut view, &text[start..end]);
                index = end;
            }
            Lexeme::String | Lexeme::Char => {}
        }
    }
    view.push_str(&text[index..]);
    Ok(view)
}

/// `masked_literals` blanks each lexeme of `code`, comments included, from its second character through
/// its end. A lexeme opens with one ASCII byte, so `start + 1` is a character boundary. A byte offset of
/// the result matches `code`'s only up to the first blanked character outside ASCII.
pub fn masked_literals(code: &str) -> String {
    let mut view = String::with_capacity(code.len());
    let mut index = 0;
    for (_, start, end) in lexemes(code) {
        view.push_str(&code[index..=start]);
        push_spaced(&mut view, &code[start + 1..end]);
        index = end;
    }
    view.push_str(&code[index..]);
    view
}

/// `NotUtf8` names the source's path and carries the decoding error, whose offset is the byte where
/// valid UTF-8 ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotUtf8 {
    path: PathBuf,
    error: Utf8Error,
}

impl NotUtf8 {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn error(&self) -> Utf8Error {
        self.error
    }
}

impl fmt::Display for NotUtf8 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} is not UTF-8: {}",
            Text::from_os(self.path.as_os_str()),
            self.error
        )
    }
}

impl std::error::Error for NotUtf8 {}

/// A read, close or UTF-8 decode failure from a file-based source reader.
#[derive(Debug)]
pub enum Unreadable {
    /// An open, a read or the close failed. The error is the operating system's, or one with no errno,
    /// as the standard library's `InvalidInput` for a path that holds a NUL byte.
    Io(PathError),
    NotUtf8(NotUtf8),
}

impl Unreadable {
    /// The path as the caller spelled it.
    pub fn path(&self) -> &Path {
        match self {
            Self::Io(error) => error.path(),
            Self::NotUtf8(refusal) => refusal.path(),
        }
    }
}

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => error.fmt(f),
            Self::NotUtf8(refusal) => refusal.fmt(f),
        }
    }
}

impl std::error::Error for Unreadable {}

/// `utf8_decoded` decodes `bytes` as UTF-8 and keeps a leading byte order mark as U+FEFF; `path` names
/// the source in the refusal.
pub fn utf8_decoded(path: &Path, bytes: Vec<u8>) -> Result<String, NotUtf8> {
    String::from_utf8(bytes).map_err(|error| NotUtf8 {
        path: path.to_path_buf(),
        error: error.utf8_error(),
    })
}

/// `source_decoded` writes each `\r\n` of the text [`utf8_decoded`] gives as `\n`, as rustc reads a
/// source, and keeps a lone `\r`.
pub fn source_decoded(path: &Path, bytes: Vec<u8>) -> Result<String, NotUtf8> {
    utf8_decoded(path, bytes).map(crlf_as_lf)
}

fn crlf_as_lf(text: String) -> String {
    if text.contains("\r\n") {
        text.replace("\r\n", "\n")
    } else {
        text
    }
}

/// `utf8_text` reads the file at `path` whole, following links, and decodes its bytes with
/// [`utf8_decoded`]. The open and both refusals name `path` as the caller spelled it, so `a.rs/` names
/// no file and the empty path fails with `ENOENT`. Opening a FIFO waits for a writer. `utf8_text`
/// closes the file after the read, and a close error takes precedence over the read's result.
///
/// # Errors
///
/// `utf8_text` returns [`Unreadable::Io`] for a failed open, read or close and [`Unreadable::NotUtf8`]
/// for invalid UTF-8.
pub fn utf8_text(path: &Path) -> Result<String, Unreadable> {
    utf8_closed(path, close)
}

fn utf8_closed(
    path: &Path,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<String, Unreadable> {
    let file = File::open(path).map_err(|error| Unreadable::Io(PathError::new(path, error)))?;
    decoded_file(path, file, close)
}

fn decoded_file(
    path: &Path,
    mut file: File,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<String, Unreadable> {
    let failed = |error| Unreadable::Io(PathError::new(path, error));
    let read = read_whole(&mut file);
    close(file).map_err(failed)?;
    utf8_decoded(path, read.map_err(failed)?).map_err(Unreadable::NotUtf8)
}

const BLOCK: usize = 1 << 16;

/// `read_whole` reads `file` to its end through one block of [`BLOCK`] bytes, so each read offers a
/// pipe in packet mode room for a whole packet: a packet holds at most one page, and 64 KiB is the
/// largest page a Linux kernel is built with.
fn read_whole(file: &mut File) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut block = vec![0; BLOCK];
    loop {
        match file.read(&mut block) {
            Ok(0) => return Ok(bytes),
            Ok(count) => bytes.extend_from_slice(&block[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// `source_text` is the text of [`utf8_text`] with each `\r\n` read as `\n` and a lone `\r` kept.
///
/// # Errors
///
/// `source_text` returns [`Unreadable::Io`] for a failed open, read or close and
/// [`Unreadable::NotUtf8`] for invalid UTF-8.
pub fn source_text(path: &Path) -> Result<String, Unreadable> {
    let file = File::open(path).map_err(|error| Unreadable::Io(PathError::new(path, error)))?;
    source_file(path, file)
}

/// Reads and closes an already opened Rust source, with the same decoding as [`source_text`].
/// `path` names the source in I/O and encoding errors.
pub(crate) fn source_file(path: &Path, file: File) -> Result<String, Unreadable> {
    decoded_file(path, file, close).map(crlf_as_lf)
}

fn next_token(text: &str, start: usize) -> Option<(Token, usize, usize)> {
    let bytes = text.as_bytes();
    let mut at = start;
    while at < bytes.len() {
        let found = match bytes[at] {
            b'/' => match bytes.get(at + 1) {
                Some(b'/') => {
                    let end = text[at..]
                        .find('\n')
                        .map_or(text.len(), |offset| at + offset);
                    Some((Token::LineComment, end))
                }
                Some(b'*') => Some((Token::BlockOpen, at + 2)),
                _ => None,
            },
            b'r' => raw_string(text, at)
                .map(|end| (Token::String, end))
                .or_else(|| raw_identifier(text, at).map(|end| (Token::Code, end))),
            b'"' => cooked_string(text, at).map(|end| (Token::String, end)),
            b'\'' => char_literal(text, at)
                .map(|end| (Token::Char, end))
                .or_else(|| lifetime(text, at).map(|end| (Token::Code, end))),
            _ => None,
        };
        if let Some((token, end)) = found {
            return Some((token, at, end));
        }
        at += text[at..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

fn before(text: &str, at: usize) -> Option<char> {
    text[..at].chars().next_back()
}

fn word_run(text: &str, at: usize) -> usize {
    text[at..]
        .char_indices()
        .find(|&(_, c)| !is_word(c))
        .map_or(text.len(), |(offset, _)| at + offset)
}

fn raw_string(text: &str, at: usize) -> Option<usize> {
    let hashes = text[at + 1..]
        .bytes()
        .take_while(|&byte| byte == b'#')
        .count();
    let open = at + 1 + hashes;
    if text.as_bytes().get(open) != Some(&b'"') {
        return None;
    }
    let prev = before(text, at);
    if prev.is_some_and(|c| is_word(c) && c != 'b' && c != 'c') {
        return None;
    }
    if matches!(prev, Some('b' | 'c')) && before(text, at - 1).is_some_and(is_word) {
        return None;
    }
    let mut close = open + 1;
    loop {
        close += text.get(close..)?.find('"')?;
        let end = close + 1 + hashes;
        if text
            .as_bytes()
            .get(close + 1..end)
            .is_some_and(|run| run.iter().all(|&b| b == b'#'))
        {
            return Some(end);
        }
        close += 1;
    }
}

fn raw_identifier(text: &str, at: usize) -> Option<usize> {
    if before(text, at).is_some_and(is_word) || text.as_bytes().get(at + 1) != Some(&b'#') {
        return None;
    }
    let end = word_run(text, at + 2);
    (end > at + 2).then_some(end)
}

fn cooked_string(text: &str, at: usize) -> Option<usize> {
    let mut chars = text[at + 1..].char_indices();
    while let Some((offset, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next()?;
            }
            '"' => return Some(at + 1 + offset + 1),
            _ => {}
        }
    }
    None
}

fn char_literal(text: &str, at: usize) -> Option<usize> {
    let rest = &text[at + 1..];
    let closed = |length: usize| {
        rest[length..]
            .starts_with('\'')
            .then_some(at + 1 + length + 1)
    };
    let hex = |byte: &u8| byte.is_ascii_hexdigit();
    let bytes = rest.as_bytes();
    if bytes.starts_with(b"\\x")
        && bytes.get(2..4).is_some_and(|pair| pair.iter().all(hex))
        && let Some(end) = closed(4)
    {
        return Some(end);
    }
    if bytes.starts_with(b"\\u{") && bytes.get(3).is_some_and(hex) {
        let digits = bytes[4..]
            .iter()
            .take_while(|&&byte| hex(&byte) || byte == b'_')
            .count();
        if bytes.get(4 + digits) == Some(&b'}')
            && let Some(end) = closed(5 + digits)
        {
            return Some(end);
        }
    }
    let mut chars = rest.chars();
    match chars.next()? {
        '\\' => closed(1 + chars.next()?.len_utf8()),
        '\'' | '\n' => None,
        c => closed(c.len_utf8()),
    }
}

fn lifetime(text: &str, at: usize) -> Option<usize> {
    let start = at + 1;
    if text[start..].chars().next().is_none_or(is_digit) {
        return None;
    }
    let open = |from: usize| {
        let end = word_run(text, from);
        (end > from && !text[end..].starts_with('\'')).then_some(end)
    };
    if text[start..].starts_with("r#")
        && let Some(end) = open(start + 2)
    {
        return Some(end);
    }
    open(start)
}

#[cfg(test)]
#[path = "rust_text_tests.rs"]
mod tests;
