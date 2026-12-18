//! Within a section, [`read`] associates each [`Place`] with the most recent path accepted by
//! [`is_path`]. A line that starts with `#` starts a section.
//!
//! Code spans and quotations each occupy a single line. The span that opens first holds the
//! marks inside it as text.

/// `CELL` marks an unspecified guarantee.
pub(super) const CELL: &str = "not stated";

/// The record's commit follows these three words. White space of any length separates them from
/// each other and from the code span, a line break included.
const READ_AT: [&str; 3] = ["read", "at", "commit"];

fn marked(before: &str) -> bool {
    let mut words = before.split_whitespace().rev();
    let [commit, at, read] = [words.next(), words.next(), words.next()];
    let read = read.and_then(|word| word.rsplit(|code: char| !code.is_alphanumeric()).next());
    [read, at, commit] == READ_AT.map(Some)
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
}

/// `tokens` reports a `”` that stands outside a quotation and continues behind it. When a span
/// lacks a closing mark, `tokens` reports the error and returns the tokens preceding the span.
fn tokens(line: &str) -> (Vec<Token<'_>>, Vec<&'static str>) {
    let (mut found, mut broken) = (Vec::new(), Vec::new());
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
                broken.push("a closing quotation mark stands outside a quotation");
                rest = inner;
                continue;
            }
        };
        let Some(end) = inner.find(close) else {
            broken.push(if code {
                "the line ends inside a code span"
            } else {
                "the line ends inside a quotation"
            });
            return (found, broken);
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
    (found, broken)
}

/// `path` satisfies [`is_path`], and `words` is nonempty and differs from [`CELL`].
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
/// since the last code span or quotation, across line breaks.
pub(super) fn read(text: &str) -> Record {
    let mut record = Record::default();
    let mut path: Option<&str> = None;
    let mut before = String::new();
    for (at, line) in text.lines().enumerate() {
        let number = at + 1;
        if line.starts_with('#') {
            path = None;
        }
        let (found, broken) = tokens(line);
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
                Token::Quoted(CELL) => record.cells += 1,
                Token::Quoted("") => {
                    let fault = "a quotation holds no words".to_owned();
                    record.faults.push((number, fault));
                }
                Token::Quoted(words) => match path {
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
        let broken = broken.into_iter().map(str::to_owned);
        record.faults.extend(broken.map(|fault| (number, fault)));
    }
    record
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
