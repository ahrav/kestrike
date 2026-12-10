//! The marks that the scans of a runbook, a guide and the README share: link destinations and the
//! markup a page hides, code spans, a leading explicit anchor, a comment, and fence runs inside a line.
//! Each `LazyLock` compiles its pattern on first access.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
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
static ADDRESS: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"(?i)(?:://|www\.)[^ \t\n\x0b\x0c\r]*\z"));
static FOOTNOTE: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"\[\^[^\]]*\z"));

/// `text` with every match of [`UNSHOWN`] removed.
pub fn unlinked(text: &str) -> Cow<'_, str> {
    LINKED.replace_all(text, "")
}

/// `line` with its first match of [`CLOSED`] removed, the match taking up to three spaces and the
/// quote and list markers, each with up to three spaces behind it, that stand ahead of the tag.
pub fn unled(line: &str) -> Cow<'_, str> {
    LED.replacen(line, 1, "")
}

/// Whether every `<` of `text` stands in a match of [`CLOSED`] that leads `text` behind up to three
/// spaces and the quote and list markers, or in a `<!--` to `-->` comment that starts `text` and whose
/// body holds no line feed. The comment ends at its first `-->`.
pub fn tagged(text: &str) -> bool {
    TAGGED.is_match(text)
}

/// Whether `text`, behind the leading anchor [`unled`] removes where one stands, holds no `<`, each
/// `](` of it opens a [`DESTINATION`] match followed by `)`, and it holds no `][` and no `![` outside
/// those matches.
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

/// The parts of `line` outside the spans [`spans`] gives, in order, so there is one part more than
/// there are spans.
fn outside(line: &str) -> Vec<&str> {
    let (mut parts, mut from) = (Vec::new(), 0);
    for span in spans(line) {
        parts.push(&line[from..span.start]);
        from = span.end;
    }
    parts.push(&line[from..]);
    parts
}

/// Of a line's text with its spans' sides joined (`older`) and its text with the letter in each
/// span's place (`lettered`), the one whose answers are the stricter for each user of the plain
/// form: the first of the two that fails [`tagged`], else the first that fails [`bare`], else the
/// one that holds `]:` where the other holds none, and `lettered` where the two agree. A text that
/// satisfies [`bare`] satisfies [`tagged`], so the text returned fails each of the two that either
/// text fails, and where both satisfy [`bare`] it holds `]:` where either does.
fn stricter<'a>(older: String, lettered: Cow<'a, str>) -> Cow<'a, str> {
    let older_stands = if !tagged(&lettered) {
        false
    } else if !tagged(&older) {
        true
    } else if !bare(&lettered) {
        false
    } else {
        !bare(&older) || older.contains("]:") && !lettered.contains("]:")
    };
    if older_stands {
        Cow::Owned(older)
    } else {
        lettered
    }
}

/// Whether each line of `shown` that holds `<` has an entry of text in `rest`, the map
/// [`unspanned`] gives for `shown`, and satisfies [`tagged`] with each span's two sides joined: the
/// reading of a text's visible lines before a span took the letter.
pub fn joined_tagged<'a>(
    shown: impl IntoIterator<Item = (usize, &'a str)>,
    rest: &BTreeMap<usize, Option<Cow<'a, str>>>,
) -> bool {
    shown.into_iter().all(|(at, line)| {
        !line.contains('<')
            || rest.get(&at).is_some_and(Option::is_some) && tagged(&outside(line).concat())
    })
}

/// [`unspanned_beside`] over `shown` with no line led by a fence run.
pub fn unspanned<'a>(
    shown: impl IntoIterator<Item = (usize, &'a str)>,
) -> BTreeMap<usize, Option<Cow<'a, str>>> {
    unspanned_beside(shown, &BTreeSet::new())
}

/// For each `(number, line)` of `shown` whose number is outside `runs`, the line's parts outside
/// [`spans`] joined by the letter `x`, one for each span, or `None` where the line's code spans
/// cannot be told; a later pair of a number replaces the earlier entry. The page shows a span as
/// code between the texts on its two sides, and the letter keeps them apart: the two form no link
/// and no definition across the span, and an anchor behind a span that leads a line leads nothing.
///
/// A line whose number is in `runs` gets no entry. It continues the run of lines it stands in,
/// makes that run read again, and keeps what the run holds of [`bare`] for the lines above it.
///
/// A line is read only where both readings of its spans read it. What [`spans`] takes for a code
/// span may be no code on the page, where a definition, a table's cells or a raw HTML block is read
/// ahead of it, and there the texts on its two sides meet. So where the text with the letter and the
/// text with the span's two sides joined differ in plain form, the line's entry is the stricter of
/// the two ([`stricter`]): a user that asks [`bare`], [`tagged`] or whether the text holds `]:`
/// gets the refusal of either reading.
///
/// A run of lines ends ahead of a line whose number does not follow the previous number by one, and
/// at a line of spaces and tabs alone, which starts the next run. Once a run is unread, each of its
/// later lines maps to `None` as well. A line makes its run unread where its joined parts hold a
/// backtick, where it holds a span behind a line of the run whose last part [`bare`] rejects, where
/// [`bare`] rejects a part before a span, or where such a part ends inside a web address (`://` or
/// `www.` in any case, followed by no space, tab, line feed, vertical tab, form feed or carriage
/// return) or inside a footnote's label (`[^` followed by no `]`).
pub fn unspanned_beside<'a>(
    shown: impl IntoIterator<Item = (usize, &'a str)>,
    runs: &BTreeSet<usize>,
) -> BTreeMap<usize, Option<Cow<'a, str>>> {
    let mut rest = BTreeMap::new();
    let (mut last, mut loose, mut plain): (Option<usize>, bool, bool) = (None, false, true);
    for (at, line) in shown {
        if runs.contains(&at) {
            (last, loose) = (Some(at), false);
            continue;
        }
        if last.and_then(|last| last.checked_add(1)) != Some(at)
            || line.trim_matches([' ', '\t']).is_empty()
        {
            (loose, plain) = (false, true);
        }
        last = Some(at);
        let parts = if line.contains('`') {
            outside(line)
        } else {
            vec![line]
        };
        let (ahead, behind) = parts.split_at(parts.len() - 1);
        let text = if ahead.is_empty() {
            Cow::Borrowed(line)
        } else {
            Cow::Owned(parts.join("x"))
        };
        loose = loose
            || text.contains('`')
            || !ahead.is_empty() && !plain
            || ahead
                .iter()
                .any(|part| !bare(part) || ADDRESS.is_match(part) || FOOTNOTE.is_match(part));
        plain = plain && behind.iter().all(|part| bare(part));
        let text = if ahead.is_empty() {
            text
        } else {
            stricter(parts.concat(), text)
        };
        rest.insert(at, (!loose).then_some(text));
    }
    rest
}

#[cfg(test)]
#[path = "marks_tests.rs"]
mod tests;
