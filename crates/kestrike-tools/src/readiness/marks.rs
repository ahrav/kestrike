//! The marks that the scans of a runbook, a guide and the README share: link destinations and the
//! markup a page hides, code spans, a leading explicit anchor, a comment, and fence runs inside a line.
//! Each `LazyLock` compiles its pattern on first access, and every function accepts any `&str`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::classes;

macro_rules! destination {
    () => {
        r#"[^\s\x1c-\x1f()<>"'\\%&]*"#
    };
}

macro_rules! closed {
    () => {
        r#"<a[ \t\x0c]+(?:id|name)="[^"&\x00<>]+"[ \t\x0c]*>[ \t]*</a>"#
    };
}

macro_rules! anchored {
    () => {
        concat!(
            r#" {0,3}(?:(?:> ?|[-+*] |[0-9]{1,9}[.)] ) {0,3})*"#,
            closed!()
        )
    };
}

/// Zero or more characters other than white space, U+001C to U+001F, a parenthesis, an angle bracket,
/// a quote, a backslash, `%` and `&`.
pub const DESTINATION: &str = destination!();

pub const UNSHOWN: &str = concat!(r"\]\(", destination!(), r"\)|[*_~`\[\]]");

/// An `<a>` open tag with a double-quoted `id` or `name` whose nonempty value excludes `"`, `&`, NUL,
/// `<` and `>`, and the `</a>` behind it after zero or more spaces or tabs.
pub const CLOSED: &str = closed!();

static LINKED: LazyLock<Regex> = LazyLock::new(|| classes::compiled(UNSHOWN));
static LED: LazyLock<Regex> = LazyLock::new(|| classes::compiled(anchored!()));
static TAGGED: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(concat!(
        r"\A(?:",
        anchored!(),
        r"|<!--(?:[^\-\n]|-[^\-\n]|--+[^\->\n])*-*-->)?[^<]*\z",
    ))
});
static BARE: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(concat!(
        r"\A(?:",
        anchored!(),
        r")?(?:[^<\]!]|[\]!]*\](?:\(",
        destination!(),
        r"\)|[^<\]!\[(]|\z)|[\]!]*!(?:[^<\]!\[]|\z))*\z",
    ))
});
static INSET: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"[^`]`{3}|[^~]~{3}"));

/// `text` with every match of [`UNSHOWN`] removed.
pub fn unlinked(text: &str) -> Cow<'_, str> {
    LINKED.replace_all(text, "")
}

/// `line` with its first match of an `<a id="...">` or `<a name="...">` tag closed by `</a>` removed,
/// the match taking up to three spaces and the quote and list markers, each with up to three spaces
/// behind it, that stand ahead of the tag. The value holds one character or more, none of them `"`,
/// `&`, U+0000, `<` or `>`, and spaces and tabs may stand between the open tag and `</a>`.
pub fn unled(line: &str) -> Cow<'_, str> {
    LED.replacen(line, 1, "")
}

/// Whether every `<` of `text` stands in a leading closed `<a id="...">` or `<a name="...">` tag or in
/// a leading `<!--` to `-->` comment whose body holds no line feed. The comment ends at its first
/// `-->`.
pub fn tagged(text: &str) -> bool {
    TAGGED.is_match(text)
}

pub fn bare(text: &str) -> bool {
    BARE.is_match(text)
}

/// Whether three backticks follow a character other than a backtick in `line`, or three tildes follow a
/// character other than a tilde.
pub fn inset(line: &str) -> bool {
    INSET.is_match(line)
}

/// A maximal run of backticks in a line: its start, its length, whether a backslash or a line feed
/// stands directly ahead of it, and the count of line feeds ahead of it.
struct Run {
    start: usize,
    length: usize,
    escaped: bool,
    fed: bool,
    segment: usize,
}

fn runs(line: &str) -> Vec<Run> {
    let bytes = line.as_bytes();
    let (mut found, mut segment, mut at) = (Vec::new(), 0, 0);
    while at < bytes.len() {
        match bytes[at] {
            b'`' => {
                let length = bytes[at..].iter().take_while(|&&byte| byte == b'`').count();
                let escaped = at > 0 && bytes[at - 1] == b'\\';
                let fed = at > 0 && bytes[at - 1] == b'\n';
                found.push(Run {
                    start: at,
                    length,
                    escaped,
                    fed,
                    segment,
                });
                at += length;
            }
            b'\n' => {
                segment += 1;
                at += 1;
            }
            _ => at += 1,
        }
    }
    found
}

/// The walk reads the maximal runs of backticks from the left. A run with no backslash directly ahead
/// of it opens; `k` is its length. The first later run of exactly `k` backticks closes it, a run behind
/// a backslash included, where no line feed stands between the two runs or one line feed stands
/// directly ahead of the closing run; the byte range runs from the opening run's start to the closing
/// run's end. The walk goes on behind the closing run, or behind the opening run where none closes.
pub fn spans(line: &str) -> Vec<Range<usize>> {
    let runs = runs(line);
    let mut later: HashMap<usize, usize> = HashMap::new();
    let mut next = vec![None; runs.len()];
    for (index, run) in runs.iter().enumerate().rev() {
        next[index] = later.insert(run.length, index);
    }
    let (mut found, mut index) = (Vec::new(), 0);
    while let Some(open) = runs.get(index) {
        let closing = next[index].filter(|_| !open.escaped);
        index += 1;
        if let Some(close) = closing
            && (runs[close].segment == open.segment
                || runs[close].fed && runs[close].segment == open.segment + 1)
        {
            found.push(open.start..runs[close].start + open.length);
            index = close + 1;
        }
    }
    found
}

/// `line` with each span [`spans`] gives removed.
pub fn unspanned(line: &str) -> Cow<'_, str> {
    let spans = spans(line);
    if spans.is_empty() {
        return Cow::Borrowed(line);
    }
    let (mut kept, mut from) = (String::with_capacity(line.len()), 0);
    for span in spans {
        kept.push_str(&line[from..span.start]);
        from = span.end;
    }
    kept.push_str(&line[from..]);
    Cow::Owned(kept)
}

#[cfg(test)]
#[path = "marks_tests.rs"]
mod tests;
