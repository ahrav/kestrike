//! Within a section, [`read`] associates each [`Place`] with the most recent path accepted by
//! [`is_path`]. A line that starts with `#` starts a section.
//!
//! Code spans and quotations each occupy a single line. The span that opens first holds the
//! marks inside it as text.
//!
//! A line whose first character behind its indentation is `|` is a row of a table. GitHub's
//! Markdown ends a cell of the row at each bar that no backslash precedes, inside a code span or
//! a quotation too, and leaves each cell beyond the header's count off the rendered page, so
//! [`read`] reports a row whose code span or quotation holds such a bar.

/// `CELL` marks an unspecified guarantee.
pub(super) const CELL: &str = "not stated";

/// The fault of a table row whose code span or quotation holds a bar that no backslash precedes.
const BAR: &str =
    "a bar inside a quotation or a code span ends the table cell on the rendered page";

/// The record's commit follows these three words. White space of any length separates them from
/// each other and from the code span, a line break included.
const READ_AT: [&str; 3] = ["read", "at", "commit"];

fn marked(before: &str) -> bool {
    let before = before.trim_end();
    let before = before.strip_suffix([':', ',', '(']).unwrap_or(before);
    let mut words = before
        .split_whitespace()
        .rev()
        .map(|word| word.trim_matches('*'));
    let [commit, at, read] = [words.next(), words.next(), words.next()];
    let inside = |code: char| code.is_alphanumeric() || code == '_';
    let read = read.and_then(|word| word.rsplit(|code: char| !inside(code)).next());
    let same = |(word, expected): (Option<&str>, &str)| {
        word.is_some_and(|word| word.eq_ignore_ascii_case(expected))
    };
    [read, at, commit].into_iter().zip(READ_AT).all(same)
}

/// `is_path` accepts a code span of two or more parts joined by `/`. Each part consists of one
/// or more ASCII letters, digits, `.`, `_` and `-`, and `is_path` refuses the parts `.` and
/// `..`. An accepted path is lexically relative to the directory it is joined to.
fn is_path(span: &str) -> bool {
    let plain = |part: &str| {
        !matches!(part, "" | "." | "..")
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    };
    span.contains('/') && span.split('/').all(plain)
}

/// The text of `Code` and of `Quoted` excludes the marks around it.
enum Token<'a> {
    Plain(&'a str),
    Code(&'a str),
    Quoted(&'a str),
    Fault(&'static str),
}

/// `tokens` reports a `”` that stands outside a quotation and continues behind it. When a span
/// lacks a closing mark, `tokens` reports the error and returns the tokens preceding the span.
fn tokens(line: &str) -> Vec<Token<'_>> {
    let mut found = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find(['`', '"', '“', '”']) {
        if at > 0 {
            found.push(Token::Plain(&rest[..at]));
        }
        let mark = rest[at..].chars().next().unwrap_or('`');
        let inner = &rest[at + mark.len_utf8()..];
        let (close, code) = match mark {
            '`' => ('`', true),
            '"' => ('"', false),
            '“' => ('”', false),
            _ => {
                found.push(Token::Fault(
                    "a closing quotation mark stands outside a quotation",
                ));
                rest = inner;
                continue;
            }
        };
        let Some(end) = inner.find(close) else {
            found.push(Token::Fault(if code {
                "the line ends inside a code span"
            } else {
                "the line ends inside a quotation"
            }));
            return found;
        };
        let text = &inner[..end];
        found.push(if code {
            Token::Code(text)
        } else {
            Token::Quoted(text)
        });
        rest = &inner[end + close.len_utf8()..];
    }
    if !rest.is_empty() {
        found.push(Token::Plain(rest));
    }
    found
}

/// `barred` holds where `span` holds a bar that no backslash precedes.
fn barred(span: &str) -> bool {
    let mut before = span.split('|');
    before.next_back();
    before.any(|text| !text.ends_with('\\'))
}

/// `path` satisfies [`is_path`] and differs from the record's own path, and `words` is nonempty
/// and differs from [`CELL`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Place {
    /// The record's line that holds the quotation, counted from 1.
    pub(super) line: usize,
    pub(super) path: String,
    /// The words between the quotation's marks.
    pub(super) words: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Record {
    /// Each entry pairs a code span’s line number with its text when the span follows [`READ_AT`].
    pub(super) commits: Vec<(usize, String)>,
    pub(super) places: Vec<Place>,
    /// The number of quotations that read [`CELL`].
    pub(super) cells: usize,
    /// Each fault records the line number and a diagnostic.
    pub(super) faults: Vec<(usize, String)>,
}

/// A heading line starts with `#` and clears the path. Commit-prefix matching uses plain text
/// since the last code span or quotation, across line breaks. A quotation whose path equals
/// `own`, the record's own path, is a fault. A table row with a [`barred`] code span or quotation
/// is the fault [`BAR`], once for the row and ahead of the row's other faults.
pub(super) fn read(own: &str, text: &str) -> Record {
    let mut record = Record::default();
    let mut path: Option<&str> = None;
    let mut before = String::new();
    for (at, line) in text.lines().enumerate() {
        let number = at + 1;
        if line.starts_with('#') {
            path = None;
        }
        let found = tokens(line);
        let cut = |token: &Token<'_>| match token {
            Token::Code(span) | Token::Quoted(span) => barred(span),
            Token::Plain(_) | Token::Fault(_) => false,
        };
        if line.trim_start().starts_with('|') && found.iter().any(cut) {
            record.faults.push((number, BAR.to_owned()));
        }
        for token in found {
            match token {
                Token::Plain(words) => {
                    before.push_str(words);
                    continue;
                }
                Token::Code(span) => {
                    if marked(&before) {
                        record.commits.push((number, span.to_owned()));
                    }
                    if is_path(span) {
                        path = Some(span);
                    }
                }
                Token::Fault(fault) => record.faults.push((number, fault.to_owned())),
                Token::Quoted(CELL) => record.cells += 1,
                Token::Quoted("") => {
                    let fault = "a quotation holds no words".to_owned();
                    record.faults.push((number, fault));
                }
                Token::Quoted(words) => match path {
                    Some(path) if path == own => {
                        let fault = format!("\"{words}\" follows the record's own path");
                        record.faults.push((number, fault));
                    }
                    Some(path) => record.places.push(Place {
                        line: number,
                        path: path.to_owned(),
                        words: words.to_owned(),
                    }),
                    None => {
                        let fault = format!("\"{words}\" follows no path in its section");
                        record.faults.push((number, fault));
                    }
                },
            }
            before.clear();
        }
        before.push(' ');
    }
    record
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
