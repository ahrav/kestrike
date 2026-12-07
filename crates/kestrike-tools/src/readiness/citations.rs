//! This module checks the production source paths that a runbook or the README cites against the
//! tracked files of one [`Sources`]. Each offset counts bytes from the start of its source text, and a
//! line number counts the parts [`lines`](super::scan::lines) gives. On first use, each `LazyLock`
//! compiles its pattern with the `regex` crate, whose searches take time linear in the text searched.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use super::decode::{decoded, referenced, unescape, unquote, unseen};
use super::marks::{
    DESTINATION, bare, inset, joined_tagged, spans, tagged, unled, unlinked, unspanned,
    unspanned_beside,
};
use super::scan::{blocked, line_ends, lines, visible};
use crate::classes::{self, NONSPACE};
use crate::hit_gate::{Kind, Refusal};
use crate::measurement_frame::{Sources, parent_gates, test_code, tracked};
use crate::paths;
use crate::text::{Text, strip_str};

macro_rules! unit {
    () => {
        r"(?:\]\((?:[^()\n]|\([^()\n]*\))*\)|\]\[[^\]\n]*\]|[^A-Za-z0-9\s\x1c-\x1f<.])"
    };
}

macro_rules! defined {
    () => {
        r"\A[ \t>*+-]*(?:[0-9]{1,9}[.)][ \t]+)?\[[^\]]+\]:[ \t]*"
    };
}

macro_rules! spanning {
    () => {
        concat!(r"(?s:<!--.*?-->)|", spanning_tag!())
    };
}

macro_rules! spanning_tag {
    () => {
        r"<[^<>]*>"
    };
}

macro_rules! line_tag {
    () => {
        r#"<(?:[^<>"'\n]|"[^"\n]*"|'[^'\n]*')*>"#
    };
}

macro_rules! quoting {
    () => {
        r#"<!--|<(?:[^<>"']|"[^"]*"|'[^']*')*>"#
    };
}

static TAG: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(concat!(r"<!--.*?-->|", line_tag!())));
static TAG_ONLY: LazyLock<Regex> = LazyLock::new(|| classes::compiled(line_tag!()));
/// The whole-text forms of the two readings, which the cases compare with [`Reading::at`].
#[cfg(test)]
static SPANNING: LazyLock<Regex> = LazyLock::new(|| classes::compiled(spanning!()));
#[cfg(test)]
static SPANNING_TAG: LazyLock<Regex> = LazyLock::new(|| classes::compiled(spanning_tag!()));
#[cfg(test)]
static QUOTING: LazyLock<Regex> = LazyLock::new(|| classes::compiled(quoting!()));
static SPANNING_AT: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(concat!(r"\A(?:", spanning!(), ")")));
static SPANNING_TAG_AT: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(concat!(r"\A", spanning_tag!())));
static QUOTING_AT: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(concat!(r"\A(?:", quoting!(), ")")));
static EXTENSION: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(concat!(
        r"\.",
        unit!(),
        r"*(?:r",
        unit!(),
        r"*s|p",
        unit!(),
        r"*y|(?:[rp]",
        unit!(),
        r"*)?\][(\[])"
    ))
});
static SPELLED: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"(\\[!-/:-@\[-`{-~])|&#?[0-9A-Za-z]+;"));
static DEFINED: LazyLock<Regex> = LazyLock::new(|| classes::compiled(defined!()));
static LOCAL: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(&format!(
        r"\]\(({DESTINATION})\)|{}({NONSPACE}+)",
        defined!()
    ))
});
static OPENED: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"\](?:\(|:)[ \t]*\n?\z"));
/// `UNOPENED` matches at the start of a text that holds `]:` with no unescaped `[` ahead of it. A
/// backslash and the character behind it count as one escaped character.
static UNOPENED: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"\A(?:[^\[\\]|\\.)*?\]:"));
static SOURCE: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(
        r"(?:\.{1,2}/)*([A-Za-z0-9_.\-]+(?:/[A-Za-z0-9_.\-]+)+\.(?:rs|py))\.*(?:[^A-Za-z0-9_./\-]|\z)",
    )
});
static RUN: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\A {0,3}(?:`{3,}[^`]*|~{3,}.*)\z"));
/// `BLOCK` matches lines that interrupt table parsing: a line of spaces and tabs alone; a line led
/// by four spaces, or by a tab behind at most three spaces; and a line that starts, behind at most
/// three spaces, with `>`, with `<`, with a footnote definition's `[^`, label and `]:`, with one to
/// six `#` followed by a space, a tab or the line's end, or with a list marker ahead of a space, a
/// tab or the line's end. It also matches, behind at most three spaces, a thematic break (three or
/// more of one of `*`, `-` and `_`, with spaces and tabs among them, to the line's end) and a `|`
/// followed to the line's end by spaces, tabs, vertical tabs and form feeds alone.
static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(concat!(
        r"\A(?:[ \t]*\z| {4}| {0,3}(?:[\t><]|\[\^[^\] \r\n\x00\t]+\]:|#{1,6}(?:[ \t]|\z)",
        r"|(?:[-+*]|[0-9]{1,9}[.)])(?:[ \t]|\z)",
        r"|(?:(?:\*[ \t]*){3,}|(?:-[ \t]*){3,}|(?:_[ \t]*){3,})\z",
        r"|\|[ \t\x0b\x0c]*\z))",
    ))
});
/// `DELIMITER` matches a table's delimiter row: an optional leading `|` may follow up to three
/// spaces; the row contains one or more cells of hyphens, each with an optional colon on either
/// side and optional spaces, tabs, vertical tabs or form feeds around the cell. A `|` separates
/// adjacent cells. The same four characters may follow the optional trailing `|`.
static DELIMITER: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(concat!(
        r"\A {0,3}\|?[ \t\x0b\x0c]*:?-+:?[ \t\x0b\x0c]*",
        r"(?:\|[ \t\x0b\x0c]*:?-+:?[ \t\x0b\x0c]*)*\|?[ \t\x0b\x0c]*\z",
    ))
});
/// Each pair of `RAW` holds the opener of an HTML block that extends through the first line
/// matching its closer, and that closer. The openers follow up to three spaces: `<pre`, `<script`,
/// `<style` or `<textarea`, in any ASCII letter case, ahead of a space, a tab, a vertical tab, a
/// form feed, `>` or the line's end, closed by an end tag of any of the four in any ASCII letter
/// case; `<?`, closed by `?>`; `<![CDATA[` in any ASCII letter case, closed by `]]>`; and `<!` ahead
/// of an uppercase ASCII letter, closed by `>`.
static RAW: LazyLock<[(Regex, Regex); 4]> = LazyLock::new(|| {
    [
        (
            r"\A {0,3}<(?i-u:pre|script|style|textarea)(?:[ \t\x0b\x0c>]|\z)",
            r"(?i-u:</(?:pre|script|style|textarea)>)",
        ),
        (r"\A {0,3}<\?", r"\?>"),
        (r"\A {0,3}<!\[(?i-u:CDATA)\[", r"\]\]>"),
        (r"\A {0,3}<![A-Z]", ">"),
    ]
    .map(|(opener, closer)| (classes::compiled(opener), classes::compiled(closer)))
});
/// `COLUMNS` limits the number of cells in one line of a table.
const COLUMNS: usize = 65_535;
/// `PADDING` limits the total number of cells a table's rows can leave empty before the table ends.
const PADDING: usize = 524_288;

#[cfg(test)]
thread_local! {
    /// Per thread, `MARKS_READ` counts the readings tried at a `<`, `TAILS_READ` counts the tails
    /// that [`Tails::continued`] reads, `TAILS_COPIED` counts the tails whose kept range it copies,
    /// and `TAIL_BYTES` counts the bytes it returns.
    /// `COMMENT_SEARCHES` counts the searches of [`matched`] and of [`Reading::at`] with a pattern
    /// that holds the comment alternative. `CLOSER_SEARCHES` counts the calls of [`last_closer`]
    /// and `CLOSER_BYTES` the bytes of the texts those calls search. `STARTS_BUILT` counts the lists of line starts
    /// that [`hidden`] builds, and `STOPS_BUILT` the calls of [`Stops::of`]. `PATHS_TAKEN` counts the
    /// listed paths each call of [`fits`] and of [`suffixed`] takes and the listed paths whose
    /// lengths [`named_sources`] reads for the longest. `PARTS_WALKED` counts the
    /// components of a citation that [`width`] walks, that [`fits`] walks for its literal text,
    /// that [`named_sources`] steps over ahead of each shorter tail, and that [`suffixed`] walks for
    /// an offset.
    /// `PATH_BYTES` counts the bytes of the literal text [`fits`] builds and the bytes of each
    /// listed path that [`fits`] or [`suffixed`] compares or matches after its length, range and
    /// boundary tests, an upper bound on the bytes that comparison reads. The cases that bound
    /// this module's work read these counters.
    static MARKS_READ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static TAILS_READ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static TAILS_COPIED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static TAIL_BYTES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static COMMENT_SEARCHES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static CLOSER_SEARCHES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static CLOSER_BYTES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static STARTS_BUILT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static STOPS_BUILT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static PATHS_TAKEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static PARTS_WALKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static PATH_BYTES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn counted(count: &'static std::thread::LocalKey<std::cell::Cell<u64>>, more: usize) {
    count.with(|held| held.set(held.get() + more as u64));
}

/// [`Tails`] uses two readings: [`Reading::Spanning`] reads a comment through its first `-->`,
/// line ends included, and a tag through its first `>`; [`Reading::Quoting`] reads a tag with its
/// quoted values whole and returns `None` at `<!--`.
#[derive(Clone, Copy)]
enum Reading {
    Spanning,
    Quoting,
}

/// The two orders in which [`hidden`] tries the readings of [`Tails`].
const READINGS: [[Reading; 2]; 2] = [
    [Reading::Spanning, Reading::Quoting],
    [Reading::Quoting, Reading::Spanning],
];

impl Reading {
    /// `at` returns the byte length of the reading's match at offset `at` of `content`, or `None` where
    /// the reading finds no match at `at`. `last` is `content.rfind("-->")`. A comment that opens at
    /// `at` ends at a `-->` that starts at `at + 4` or later; when `last` is `None` or less than
    /// `at + 4`, [`Reading::Spanning`] uses [`SPANNING_TAG_AT`], whose search ends at the next `<` or `>`.
    fn at(self, content: &str, at: usize, last: Option<usize>) -> Option<usize> {
        #[cfg(test)]
        counted(&MARKS_READ, 1);
        let text = &content[at..];
        match self {
            Self::Spanning if last.is_some_and(|last| last >= at + 4) => {
                #[cfg(test)]
                counted(&COMMENT_SEARCHES, 1);
                SPANNING_AT.find(text).map(|found| found.end())
            }
            Self::Spanning => SPANNING_TAG_AT.find(text).map(|found| found.end()),
            Self::Quoting => QUOTING_AT
                .find(text)
                .filter(|found| found.as_str() != "<!--")
                .map(|found| found.end()),
        }
    }
}

/// `matched` returns the ranges of the matches of `full` in `text`, searched from the left, each search
/// starting at the end of the previous match. `full` is a comment alternative, which opens with `<!--`
/// and ends with `-->`, ahead of `tags`, and `tags` is its other alternative alone. A comment that
/// opens at `from` ends at a `-->` that starts at `from + 4` or later, so from the first `from` past
/// that bound for `last`, which is `text.rfind("-->")`, the search uses `tags`, which gives the same
/// matches.
fn matched(
    text: &str,
    full: &Regex,
    tags: &Regex,
    last: Option<usize>,
) -> Vec<std::ops::Range<usize>> {
    let (mut ranges, mut from) = (Vec::new(), 0);
    while from < text.len() {
        let form = if last.is_some_and(|last| last >= from + 4) {
            #[cfg(test)]
            counted(&COMMENT_SEARCHES, 1);
            full
        } else {
            tags
        };
        let Some(found) = form.find_at(text, from) else {
            break;
        };
        from = found.end();
        ranges.push(found.range());
    }
    ranges
}

fn last_closer(text: &str) -> Option<usize> {
    #[cfg(test)]
    counted(&CLOSER_SEARCHES, 1);
    #[cfg(test)]
    counted(&CLOSER_BYTES, text.len());
    text.rfind("-->")
}

/// `untagged` preserves every line feed and removes the `TAG` matches that `matched` finds within
/// each line.
pub fn untagged(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    for (at, part) in text.split('\n').enumerate() {
        if at > 0 {
            kept.push('\n');
        }
        let mut from = 0;
        for range in matched(part, &TAG, &TAG_ONLY, last_closer(part)) {
            kept.push_str(&part[from..range.start]);
            from = range.end;
        }
        kept.push_str(&part[from..]);
    }
    kept
}

/// `urlsplit` returns `None` if `target` has a scheme or a host, and otherwise its path. It strips
/// leading U+0000 to U+0020 and then removes every tab, line feed and carriage return. A scheme is the
/// prefix before the first `:` if it starts with an ASCII letter and contains only ASCII letters,
/// digits, `+`, `-` and `.`. After a leading `//`, the host ends at the first `/`, `?` or `#`. The
/// path ends at the first `?` or `#`, whichever comes earlier.
/// [`linked_source`] writes each character from U+0000 through U+0020 as a percent escape before
/// calling `urlsplit`, so every input from the runbook and README checks passes the strip and the
/// filter unchanged. Both steps apply to unescaped destinations passed directly to `urlsplit`. The
/// recorded rows of `citations_recorded.json` call `urlsplit` directly, exercise both steps and
/// specify the expected results.
fn urlsplit(target: &str) -> Option<String> {
    let url: String = target
        .trim_start_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    if let Some(colon) = url.find(':')
        && url.starts_with(|c: char| c.is_ascii_alphabetic())
        && url[..colon]
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte))
    {
        return None;
    }
    let mut rest = url.as_str();
    if let Some(after) = rest.strip_prefix("//") {
        let host = after.find(['/', '?', '#']).unwrap_or(after.len());
        if host > 0 {
            return None;
        }
        rest = after;
    }
    let rest = rest.split_once('#').map_or(rest, |(path, _)| path);
    Some(
        rest.split_once('?')
            .map_or(rest, |(path, _)| path)
            .to_owned(),
    )
}

/// `spelled` processes escapes from left to right. A backslash ahead of one ASCII punctuation
/// character consumes both and emits the punctuation; a character reference emits what [`unescape`]
/// decodes it to. `spelled` resumes the scan after the input it consumed.
fn spelled(target: &str) -> Result<Cow<'_, str>, Refusal> {
    if !target.contains(['\\', '&']) {
        return Ok(Cow::Borrowed(target));
    }
    let (mut read, mut from) = (String::with_capacity(target.len()), 0);
    for found in SPELLED.captures_iter(target) {
        let whole = found.get_match();
        read.push_str(&target[from..whole.start()]);
        if found.get(1).is_some() {
            read.push_str(&whole.as_str()[1..]);
        } else {
            read.push_str(&unescape(whole.as_str())?);
        }
        from = whole.end();
    }
    read.push_str(&target[from..]);
    Ok(Cow::Owned(read))
}

/// `unopened` returns whether a code span of `line` holds `]:` with no unescaped `[` of that span
/// ahead of it ([`UNOPENED`]). The page reads a link definition ahead of the code spans of its line, so
/// a label that opens ahead of the span's first backtick can end there. A label holds no unescaped `[`,
/// so none ends behind one inside the span, and a span that holds the bracket and the `]:` stays code.
fn unopened(line: &str) -> bool {
    unopened_ahead(line, line.len())
}

/// `unopened_ahead` returns whether a code span of `line` that starts ahead of the offset `end` holds
/// `]:` with no unescaped `[` of that span ahead of it ([`UNOPENED`]).
fn unopened_ahead(line: &str, end: usize) -> bool {
    line.contains('`')
        && spans(line)
            .into_iter()
            .any(|span| span.start < end && UNOPENED.is_match(&line[span]))
}

/// `unescaped` returns, in order, the byte offset of each `mark` of `text` that has no backslash
/// directly ahead of it.
fn unescaped<'a>(text: &'a str, mark: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(mark)
        .map(|(at, _)| at)
        .filter(move |&at| !text[..at].ends_with('\\'))
}

/// `cells` returns the count of cells of a table's line: one more than its count of `|` with no
/// backslash directly ahead, less one where a `|` leads the line and less one where such a `|` ends
/// it. The spaces that lead the line and the spaces, tabs, vertical tabs and form feeds that end it
/// stand outside the count.
fn cells(line: &str) -> usize {
    let line = line
        .trim_start_matches(' ')
        .trim_end_matches([' ', '\t', '\x0b', '\x0c']);
    let (pipes, last) =
        unescaped(line, "|").fold((0usize, None), |(pipes, _), at| (pipes + 1, Some(at)));
    let ends = last.is_some_and(|last| last + 1 == line.len());
    (pipes + 1).saturating_sub(usize::from(line.starts_with('|')) + usize::from(ends))
}

#[cfg(test)]
thread_local! {
    /// Per thread, `TABLE_SCANS` counts the calls of [`table_rows`].
    static TABLE_SCANS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// `table_rows` returns the zero-based numbers of the lines of `content` that the page reads as
/// rows of a table: the header row and the rows below the delimiter row. A table opens at a header
/// line and the delimiter row ([`DELIMITER`]) directly below it when both have the same cell count
/// ([`cells`]), at most [`COLUMNS`], and the delimiter row holds a `|` or a `:`; a row of hyphens
/// alone below a paragraph's line makes that line a heading. The header starts at its line's first
/// byte, and stands first in `content` or directly below a line of spaces and tabs alone, so it
/// starts a paragraph outside each block quote and each list item. Each line below the delimiter
/// row counts as a row until a line interrupts the table. A line interrupts the table when
/// [`blocked`] assigns it a block, [`BLOCK`] matches it, it holds more than [`COLUMNS`] cells, the
/// rows above it leave more than [`PADDING`] cells of the table's columns empty, or it falls inside
/// a raw HTML block: such a block opens at a line an opener of [`RAW`] matches where [`blocked`]
/// assigns that line no block, and lasts through the first line, from that line on, that holds its
/// closer. The header and delimiter row must pass the same tests of [`blocked`], [`BLOCK`] and the
/// raw HTML block as a row. One byte order mark that leads `content` stands outside its first line.
///
/// `table_rows` stops before the first line where the blocks of [`blocked`] and of this scan can
/// differ from the page's. These are a line that [`blocked`] assigns a block inside a raw HTML
/// block, whose lines the page reads as text; a line of either kind of block in a run of nonblank
/// lines below a line led by `<` after at most three spaces, provided that earlier line lies
/// outside both kinds of block and its `<` does not start `<!--`, where the page can read an HTML
/// block that a blank line ends; and a line that starts at its first byte inside a block whose
/// fence run or `<` stands behind spaces, where the page can end a list item and its block.
fn table_rows(content: &str) -> BTreeSet<usize> {
    #[cfg(test)]
    counted(&TABLE_SCANS, 1);
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut rows = BTreeSet::new();
    let mut raw: Option<&Regex> = None;
    // `open` holds the open table's count of columns and the cells its rows leave empty.
    let mut open: Option<(usize, usize)> = None;
    // `header` holds the previous line if it qualifies as a table header; `blank` is true at the
    // start of input or after a line containing only spaces and tabs.
    let (mut header, mut blank): (Option<&str>, bool) = (None, true);
    // An uncoded line sets `html` when `<` follows zero to three leading spaces, except when
    // `<!--` starts there. A blank line clears `html`. `inset` is true inside a block whose fence
    // run or `<` stands behind spaces.
    let (mut html, mut inset) = (false, false);
    for (at, line, block) in blocked(content) {
        let lead = line.trim_start_matches(' ');
        let indented = lead.len() < line.len();
        let empty = lead.trim_matches([' ', '\t']).is_empty();
        let closer = raw.or_else(|| {
            let pair = RAW
                .iter()
                .find(|(opener, _)| block.is_none() && opener.is_match(line))?;
            Some(&pair.1)
        });
        let coded = block.is_some() || closer.is_some();
        if coded && (raw.is_some() && block.is_some() || html || inset && !empty && !indented) {
            break;
        }
        raw = closer.filter(|closer| !closer.is_match(line));
        inset = coded && (inset || indented && (RUN.is_match(line) || lead.starts_with('<')));
        let led = line.len() - lead.len() <= 3 && lead.starts_with('<');
        html = !empty && (html || !coded && led && !lead.starts_with("<!--"));
        let plain = !coded && !BLOCK.is_match(line);
        let width = if plain { cells(line) } else { 0 };
        open = match open {
            Some((columns, padding)) if plain && width <= COLUMNS && padding <= PADDING => {
                rows.insert(at);
                Some((columns, padding + columns.saturating_sub(width)))
            }
            _ if plain
                && width <= COLUMNS
                && line.contains(['|', ':'])
                && DELIMITER.is_match(line)
                && header.is_some_and(|header| cells(header) == width) =>
            {
                rows.insert(at - 1);
                Some((width, 0))
            }
            _ => None,
        };
        header = (plain && blank && !indented).then_some(line);
        blank = empty;
    }
    rows
}

/// `crossed` returns whether line `at` of `content`, whose text is `line`, is a row of a table
/// ([`table_rows`]) with an inline link that the span scan reads as code and the page reads as a
/// link: a `]` directly followed by `(`, behind an even count of backslashes, that stands inside a
/// span [`spans`] gives for the line and outside every span it gives for the link's own cell. A
/// cell ends at a `|` with no backslash directly ahead of it. The page splits a table's row into
/// its cells ahead of the code spans, so it pairs the backtick runs of each cell by themselves.
/// `rows` holds the rows of `content` after the first scan; subsequent calls reuse the cached set.
fn crossed(line: &str, at: usize, content: &str, rows: &mut Option<BTreeSet<usize>>) -> bool {
    if !(line.contains('`') && line.contains('|') && line.contains("](")) {
        return false;
    }
    let within = |spans: &[Range<usize>], at: usize| {
        let next = spans.partition_point(|span| span.end <= at);
        spans.get(next).is_some_and(|span| span.start <= at)
    };
    let whole = spans(line);
    let links: Vec<usize> = line
        .match_indices("](")
        .map(|(at, _)| at)
        .filter(|&at| {
            let ahead = line[..at].bytes().rev();
            ahead.take_while(|&byte| byte == b'\\').count() % 2 == 0 && within(&whole, at)
        })
        .collect();
    if links.is_empty()
        || !rows
            .get_or_insert_with(|| table_rows(content))
            .contains(&at)
    {
        return false;
    }
    let (mut from, mut link) = (0, 0);
    for end in unescaped(line, "|").chain([line.len()]) {
        let own = spans(&line[from..end]);
        while let Some(&at) = links.get(link).filter(|&&at| at < end) {
            if !within(&own, at - from) {
                return true;
            }
            link += 1;
        }
        from = end + 1;
    }
    false
}

/// `escaped` writes each character of `target` from U+0000 to U+0020 as a percent escape of two
/// uppercase hexadecimal digits, as the page writes it into a link's address.
fn escaped(target: &str) -> Cow<'_, str> {
    if !target.contains(|c: char| c <= ' ') {
        return Cow::Borrowed(target);
    }
    let mut written = String::with_capacity(target.len());
    for c in target.chars() {
        if c <= ' ' {
            written.push_str(&format!("%{:02X}", u32::from(c)));
        } else {
            written.push(c);
        }
    }
    Cow::Owned(written)
}

/// `linked_source` resolves a local link to a `.rs` or `.py` file against `folder`, the directory
/// that holds the document. It applies [`spelled`] to `target`, then [`escaped`], so a space and a
/// control character of the destination each stay a character of the path, where [`urlsplit`] strips
/// them at the head and drops a tab, a line feed and a carriage return anywhere. It then calls
/// [`urlsplit`]. It returns
/// `Ok(None)` for a destination with a scheme or a host, or when the path decoded by [`unquote`] lacks
/// a `.rs` or `.py` suffix. Otherwise it joins the path to `folder` and normalizes the result, which
/// can be root-relative or point outside the repository.
///
/// # Errors
///
/// `linked_source` propagates errors from [`unescape`].
pub fn linked_source(target: &str, folder: &str) -> Result<Option<String>, Refusal> {
    let Some(path) = urlsplit(&escaped(&spelled(target)?)) else {
        return Ok(None);
    };
    let path = unquote(&path);
    if !(path.ends_with(".rs") || path.ends_with(".py")) {
        return Ok(None);
    }
    let joined = paths::normalize(paths::joined(folder, &path).as_bytes());
    Ok(Some(
        String::from_utf8(joined).expect("a normalized UTF-8 path is UTF-8"),
    ))
}

/// `rendered` processes the escapes of `target` in one pass from left to right, as [`spelled`] does.
/// A backslash ahead of one ASCII punctuation character consumes both and emits the punctuation; a
/// character reference emits what [`referenced`] decodes it to, and stays as written where
/// [`referenced`] returns `None`.
fn rendered(target: &str) -> Cow<'_, str> {
    if !target.contains(['\\', '&']) {
        return Cow::Borrowed(target);
    }
    let (mut read, mut from) = (String::with_capacity(target.len()), 0);
    for found in SPELLED.captures_iter(target) {
        let whole = found.get_match();
        read.push_str(&target[from..whole.start()]);
        if found.get(1).is_some() {
            read.push_str(&whole.as_str()[1..]);
        } else {
            match referenced(whole.as_str()) {
                Some(text) => read.push_str(&text),
                None => read.push_str(whole.as_str()),
            }
        }
        from = whole.end();
    }
    read.push_str(&target[from..]);
    Cow::Owned(read)
}

/// `rendered_source` returns what [`linked_source`] returns for `target` with its escapes read as
/// [`rendered`] reads them. It writes each `&` and each backslash of the rendered text as a percent
/// escape, which [`spelled`] passes over and [`unquote`] turns back into the character of the path.
///
/// # Errors
///
/// `rendered_source` always returns `Ok`: percent-encoding both escape introducers makes [`spelled`]
/// take its borrowed-input path.
fn rendered_source(target: &str, folder: &str) -> Result<Option<String>, Refusal> {
    let read = rendered(target).replace('&', "%26").replace('\\', "%5C");
    linked_source(&read, folder)
}

/// `named` returns `true` where [`EXTENSION`] matches `text` as written, or, where `text` holds `<`,
/// after [`untagged`] removes its tags and comments. A `true` result shows where a `.rs` or `.py` name
/// can appear on the line; citation recognition and tracked-file lookup are separate checks.
pub fn named(text: &str) -> bool {
    EXTENSION.is_match(text) || text.contains('<') && EXTENSION.is_match(&untagged(text))
}

/// `Stops` holds the byte offsets of the `<` bytes of one text and of its `\r` and `\n` bytes, each
/// list in ascending order.
struct Stops {
    opens: Vec<usize>,
    ends: Vec<usize>,
}

impl Stops {
    fn of(content: &str) -> Self {
        #[cfg(test)]
        counted(&STOPS_BUILT, 1);
        let (mut opens, mut ends) = (Vec::new(), Vec::new());
        for (at, byte) in content.bytes().enumerate() {
            match byte {
                b'<' => opens.push(at),
                b'\r' | b'\n' => ends.push(at),
                _ => {}
            }
        }
        Self { opens, ends }
    }

    /// `end` returns the offset of the first `\r` or `\n` at or after `from`, or `length`, the
    /// text's length, where none follows.
    fn end(&self, from: usize, length: usize) -> usize {
        let at = self.ends.partition_point(|&end| end < from);
        self.ends.get(at).copied().unwrap_or(length)
    }

    /// `next` returns the offset of the first `<`, `\r` or `\n` at or after `from`, or `length`, the
    /// text's length, where none follows, and whether that byte is a `<`.
    fn next(&self, from: usize, length: usize) -> (usize, bool) {
        let end = self.end(from, length);
        let at = self.opens.partition_point(|&open| open < from);
        match self.opens.get(at) {
            Some(&open) if open < end => (open, true),
            _ => (end, false),
        }
    }
}

/// A `Tail` is what one order of the readings keeps from a `<` to the end of its logical line, held
/// as ranges of the text. `kept` is the first range: the text between the match at the `<` and the
/// next `<` or line end, or, where no reading matches at the `<`, the text from the `<` to the line
/// end. `next` is the index of the tail at the `<` that ends `kept`, and `None` where `kept` ends the
/// logical line. `solid` is the index of the first tail, from this one on along `next`, whose `kept`
/// is not empty, and `None` where each of them is empty.
struct Tail {
    kept: Range<usize>,
    next: Option<usize>,
    solid: Option<usize>,
}

/// `Tails` reads logical lines of `content` under one order of the two readings and keeps a [`Tail`]
/// for each `<` it has read. `known` maps the offset of such a `<` to the index of its tail in
/// `tails`, so a `<` is read once however many logical lines' reads reach it, and the tails hold
/// ranges of `content` and indexes alone. `last` is `content.rfind("-->")`.
struct Tails<'a> {
    content: &'a str,
    readings: [Reading; 2],
    last: Option<usize>,
    known: HashMap<usize, usize>,
    tails: Vec<Tail>,
}

impl<'a> Tails<'a> {
    fn new(content: &'a str, readings: [Reading; 2], last: Option<usize>) -> Self {
        Self {
            content,
            readings,
            last,
            known: HashMap::new(),
            tails: Vec::new(),
        }
    }

    /// `tail` returns the index of the tail at `open`, the offset of a `<`. It reads that `<` and
    /// each `<` the logical line resumes at until it reaches one in `known` or the line's end, and
    /// then links the new tails from the last to the first. At a `<` it takes the first of the
    /// readings that matches there; the line resumes after the match, even if the match spans a line
    /// ending.
    fn tail(&mut self, stops: &Stops, open: usize) -> usize {
        let (first, length) = (self.tails.len(), self.content.len());
        let mut at = open;
        let mut next = loop {
            if let Some(&index) = self.known.get(&at) {
                break Some(index);
            }
            self.known.insert(at, self.tails.len());
            let read = self
                .readings
                .iter()
                .find_map(|reading| reading.at(self.content, at, self.last));
            let (kept, resumed) = match read {
                Some(read) => {
                    let (stop, open) = stops.next(at + read, length);
                    (at + read..stop, open.then_some(stop))
                }
                None => (at..stops.end(at, length), None),
            };
            self.tails.push(Tail {
                kept,
                next: None,
                solid: None,
            });
            let Some(resumed) = resumed else {
                break None;
            };
            at = resumed;
        };
        for index in (first..self.tails.len()).rev() {
            let solid = if self.tails[index].kept.is_empty() {
                next.and_then(|next| self.tails[next].solid)
            } else {
                Some(index)
            };
            let tail = &mut self.tails[index];
            (tail.next, tail.solid) = (next, solid);
            next = Some(index);
        }
        next.expect("the loop ends at a known tail or pushes one")
    }

    /// `continued` reads a logical line from `content` at byte offset `start`, removing matched
    /// comments and tags. It keeps the text before the first `<` ahead of a line ending and then the
    /// ranges of the [`Tail`] at that `<`: the text after each match up to the next `<` or the end
    /// of the logical line, and, from a `<` that no reading matches, the remaining text up to the
    /// line ending or end of input. It passes over the tails that keep nothing, so one call costs two
    /// binary searches of `stops`, the reading of each `<` that no earlier call reached, and the
    /// bytes of the text it returns.
    fn continued(&mut self, stops: &Stops, start: usize) -> String {
        let (stop, open) = stops.next(start, self.content.len());
        let mut kept = self.content[start..stop].to_owned();
        let mut at = if open {
            let index = self.tail(stops, stop);
            #[cfg(test)]
            counted(&TAILS_READ, 1);
            self.tails[index].solid
        } else {
            None
        };
        while let Some(index) = at {
            #[cfg(test)]
            counted(&TAILS_COPIED, 1);
            let tail = &self.tails[index];
            #[cfg(test)]
            counted(&TAILS_READ, 1 + usize::from(tail.next.is_some()));
            kept.push_str(&self.content[tail.kept.clone()]);
            at = tail.next.and_then(|next| self.tails[next].solid);
        }
        #[cfg(test)]
        counted(&TAIL_BYTES, kept.len());
        kept
    }
}

/// `source_files` maps the name of each tracked file that ends in `.rs` or `.py` to its sorted
/// repository paths. [`tracked`] keeps the first successful listing of a `Sources` instance and runs
/// Git again after a failed listing. Each run uses the limit from `sources`, counted from the first
/// clock reading after the spawn. [`tracked`] refuses a listing where an output stream of Git is
/// still open at that limit, which includes a Git that has exited while a descendant still holds a
/// stream open. After both streams end, the runner looks for Git's exit before it reads the clock:
/// it accepts an exit that a look finds in the turn that reaches the limit, and [`tracked`] refuses
/// a listing where a clock reading reaches the limit before a look has found Git ended. Until
/// the call returns, the caller is the one waiter of the Git child and keeps SIGCHLD at its default
/// disposition or at a handler, with `SA_NOCLDWAIT` clear in both cases.
///
/// # Errors
///
/// `source_files` propagates errors from [`tracked`].
pub fn source_files(sources: &mut Sources) -> Result<BTreeMap<Text, Vec<Text>>, Refusal> {
    let (rust, python, slash) = (Text::from(".rs"), Text::from(".py"), Text::from("/"));
    let mut found: BTreeMap<Text, Vec<Text>> = BTreeMap::new();
    for (folder, names) in tracked(sources)?.iter() {
        for name in names {
            if !(name.ends_with(&rust) || name.ends_with(&python)) {
                continue;
            }
            let path = if folder.is_empty() {
                name.clone()
            } else {
                Text::join("", [folder, &slash, name])
            };
            found.entry(name.clone()).or_default().push(path);
        }
    }
    for paths in found.values_mut() {
        paths.sort();
    }
    Ok(found)
}

/// `components` returns the POSIX root first for absolute paths: `//` for exactly two leading slashes,
/// `/` for one or three or more. It then returns each nonempty name other than `.` in path order.
fn components(path: &Text) -> Vec<Text> {
    let root = paths::root(path.as_bytes());
    let mut parts = Vec::new();
    if !root.is_empty() {
        parts.push(Text::from(root));
    }
    let slash = u32::from('/');
    let mut name = Vec::new();
    for code in path.code_points().chain([slash]) {
        if code != slash {
            name.push(code);
            continue;
        }
        let part = Text::from_code_points(name.drain(..))
            .expect("each code point of a text is at most U+10FFFF");
        if !part.is_empty() && part != "." {
            parts.push(part);
        }
    }
    parts
}

/// `production` returns `true` when both conditions hold: [`test_code`] returns `false` for the
/// components of `path`, and if `path` ends in `.rs`, [`parent_gates`] returns `false` at the root of
/// `sources` joined with `path`. `path` is a path of the repository's tracked listing, and
/// `production` joins it to the root as given. For a `.rs` path outside test code, a call can start
/// Git's listing of the tracked files, the Cargo build of the lister and the lister,
/// each under the limit of `sources` and under the runner's conditions: the call is each child's only
/// waiter until the child is reaped, SIGCHLD stays at its default disposition or at a handler, with
/// `SA_NOCLDWAIT` clear in both cases, and SIGPIPE stays ignored until the call returns.
///
/// # Errors
///
/// `production` propagates errors from [`test_code`] and [`parent_gates`]. It also returns a fault if
/// [`test_code`] returns `false`, `path` ends in `.rs`, and `path.to_os()` returns `None`.
pub fn production(path: &Text, sources: &mut Sources) -> Result<bool, Refusal> {
    if test_code(&components(path))? {
        return Ok(false);
    }
    if !path.ends_with(&Text::from(".rs")) {
        return Ok(true);
    }
    let Some(name) = path.to_os() else {
        return Err(Refusal::fault(Text::from(
            "a source path holds a surrogate that no file name encodes",
        )));
    };
    let target = sources.root().join(name);
    Ok(!parent_gates(sources, &target)?)
}

const ANY: &str = r"(?-u:[^\n])+";

fn part_width(part: &str) -> usize {
    if part == "..." { 1 } else { part.len() }
}

/// `width` returns the fewest bytes of a path that matches `tail`: one for a component `...`, the byte
/// length of every other component, and one for each `/` between two components.
fn width(tail: &[&str]) -> usize {
    #[cfg(test)]
    counted(&PARTS_WALKED, tail.len());
    tail.iter().map(|part| part_width(part)).sum::<usize>() + tail.len().saturating_sub(1)
}

/// `fits` returns paths in `listed` that match `tail` in full, with one or more leading directories
/// where `below` holds. A component `...` matches one or more bytes other than a line feed; every other
/// component matches literally. `fits` keeps the paths at least [`width`] of `tail` bytes long, two
/// more where `below` holds, and builds a pattern only where one remains, so the pattern's size stays
/// below a constant times the longest listed path. For a literal `tail`, `fits` compares bytes
/// directly. For a `tail` containing `...`, `fits` lifts the pattern size limit during compilation.
fn fits(listed: &[Text], tail: &[&str], below: bool) -> Vec<Text> {
    #[cfg(test)]
    counted(&PATHS_TAKEN, listed.len());
    let fewest = width(tail) + if below { 2 } else { 0 };
    let candidates = listed.iter().filter(|path| path.as_bytes().len() >= fewest);
    if !tail.contains(&"...") {
        let literal = tail.join("/");
        #[cfg(test)]
        counted(&PARTS_WALKED, tail.len());
        #[cfg(test)]
        counted(&PATH_BYTES, literal.len());
        return candidates
            .filter(|path| {
                let bytes = path.as_bytes();
                #[cfg(test)]
                counted(&PATH_BYTES, bytes.len());
                if !below {
                    return bytes == literal.as_bytes();
                }
                bytes
                    .strip_suffix(literal.as_bytes())
                    .and_then(|lead| lead.strip_suffix(b"/"))
                    .is_some_and(|lead| !lead.is_empty() && !lead.contains(&b'\n'))
            })
            .cloned()
            .collect();
    }
    let candidates: Vec<&Text> = candidates.collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let shape: Vec<String> = tail
        .iter()
        .map(|part| {
            if *part == "..." {
                ANY.to_owned()
            } else {
                regex::escape(part)
            }
        })
        .collect();
    let lead = if below {
        format!("(?:{ANY}/)")
    } else {
        String::new()
    };
    let shape = regex::bytes::RegexBuilder::new(&format!(r"\A(?:{lead}{})\z", shape.join("/")))
        .size_limit(usize::MAX)
        .build()
        .unwrap_or_else(|error| panic!("the shape of a citation compiles: {error}"));
    candidates
        .into_iter()
        .filter(|path| {
            #[cfg(test)]
            counted(&PATH_BYTES, path.as_bytes().len());
            shape.is_match(path.as_bytes())
        })
        .cloned()
        .collect()
}

/// `named_sources` returns the files of `listing` (from [`source_files`]) that the citation `cite`
/// names. It tries matches in order: the normalized path from the repository root; for two or more
/// remaining components, paths under `crates/` or `scripts/` that match those components as a suffix;
/// then the longest matching proper suffix with at least two components and a first component other
/// than `...`, matched from the root. A leading `...` combines the first two searches when at least two
/// components follow it. The exception is when exactly one component follows the leading `...`, in
/// which case `named_sources` returns an empty vector. In every search, an inner component `...`
/// matches one or more bytes other than a line feed, which can span several directories, as
/// `crates/.../lib.rs` names `crates/x/src/lib.rs`.
pub fn named_sources(cite: &str, listing: &BTreeMap<Text, Vec<Text>>) -> Vec<Text> {
    let normal = String::from_utf8(paths::normalize(cite.as_bytes()))
        .expect("a normalized UTF-8 path is UTF-8");
    let parts: Vec<&str> = normal.split('/').collect();
    let last = parts[parts.len() - 1];
    let listed = listing
        .get(&Text::from(last))
        .map_or(&[][..], Vec::as_slice);
    let led = parts[0] == "...";
    let rest = &parts[usize::from(led)..];
    if listed.is_empty() || led && rest.len() == 1 {
        return Vec::new();
    }
    let mut found = fits(listed, rest, false);
    if (led || found.is_empty()) && rest.len() > 1 {
        let (crates, scripts) = (Text::from("crates/"), Text::from("scripts/"));
        let mut all: BTreeSet<Text> = found.into_iter().collect();
        all.extend(
            fits(listed, rest, true)
                .into_iter()
                .filter(|path| path.starts_with(&crates) || path.starts_with(&scripts)),
        );
        found = all.into_iter().collect();
    }
    if !found.is_empty() {
        return found;
    }
    #[cfg(test)]
    counted(&PATHS_TAKEN, listed.len());
    let longest = listed
        .iter()
        .map(|path| path.as_bytes().len())
        .max()
        .expect("`listed` is not empty past the early return");
    let end = rest.len().saturating_sub(1);
    let literal = rest
        .iter()
        .rposition(|part| *part == "...")
        .map_or(1, |dots| dots + 1);
    let mut fewest = width(rest);
    for at in 1..end.min(literal) {
        #[cfg(test)]
        counted(&PARTS_WALKED, 1);
        fewest -= part_width(rest[at - 1]) + 1;
        if rest[at] == "..." || fewest > longest {
            continue;
        }
        let tails = fits(listed, &rest[at..], false);
        if !tails.is_empty() {
            return tails;
        }
    }
    suffixed(listed, &normal, rest, literal..end)
}

/// `suffixed` returns the paths of `listed` equal to `rest[at..].join("/")` for the least `at` in `ats`
/// where any path is, in the order of `listed`. `rest` holds the last components of `normal`, which ends
/// in `rest.join("/")`. A path of `n` bytes can equal only the suffix of `normal` that starts `n` bytes
/// before its end, so `suffixed` compares each listed path with at most one slice of `normal`: the
/// slice whose start lies from the first byte of `rest[ats.start]` through the first byte of
/// `rest[ats.end - 1]` and follows a `/`, which is where a component in `ats` starts.
fn suffixed(listed: &[Text], normal: &str, rest: &[&str], ats: Range<usize>) -> Vec<Text> {
    #[cfg(test)]
    counted(&PATHS_TAKEN, listed.len());
    if ats.is_empty() {
        return Vec::new();
    }
    let offset = |at: usize| {
        #[cfg(test)]
        counted(&PARTS_WALKED, rest.len() - at);
        normal.len() + 1 - rest[at..].iter().map(|part| part.len() + 1).sum::<usize>()
    };
    let (first, last) = (offset(ats.start), offset(ats.end - 1));
    let (mut least, mut kept) = (usize::MAX, Vec::new());
    for path in listed {
        let bytes = path.as_bytes();
        let Some(start) = normal.len().checked_sub(bytes.len()) else {
            continue;
        };
        if start < first
            || start > last.min(least)
            || start > 0 && normal.as_bytes()[start - 1] != b'/'
        {
            continue;
        }
        #[cfg(test)]
        counted(&PATH_BYTES, bytes.len());
        if bytes != &normal.as_bytes()[start..] {
            continue;
        }
        if start < least {
            least = start;
            kept.clear();
        }
        kept.push(path.clone());
    }
    kept
}

/// [`source_citations`] collects citations for one text. `found` maps each citation that names one
/// production source to that file's repository path and the zero-based line numbers that hold it,
/// sorted. `shared` holds the citations that name more than one production source, `unread` the
/// one-based numbers of lines that name a source file outside plain text, hold a link whose
/// destination [`rendered_source`] resolves otherwise than [`linked_source`], or are rows of a table
/// with an inline link that stands inside a code span of the line and outside the code spans of its
/// own cell ([`crossed`]), `unplaced` the
/// refusal messages from [`production`], and `links` the local link paths that name no tracked file.
/// Each list is sorted.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Citations {
    pub found: BTreeMap<String, (Text, Vec<usize>)>,
    pub shared: Vec<String>,
    pub unread: Vec<usize>,
    pub unplaced: Vec<Text>,
    pub links: Vec<String>,
}

fn decodable(line: &str) -> bool {
    line.contains(['%', '&', '\\']) || unseen(line)
}

fn sourced(text: &str, held: &mut Vec<String>) {
    held.extend(SOURCE.captures_iter(text).map(|found| found[1].to_owned()));
}

/// `hidden` adds to `unread` the one-based number of a line on which a comment or a tag that holds a
/// line end opens, where the comment's or the tag's own text names a source file, or where the text
/// ahead of it on that line and the text behind it name one together.
///
/// `hidden` reads each `<` of `content`. For a `<` whose offset is in `coded`, which is sorted and
/// holds the marks inside code spans, the reading's own text is left untested, as the page shows a
/// span as code; the test of the prefix and the suffix still runs, as it ran before a span was
/// read as code, since a span of the scan may be no code on the page. A `<`
/// that opens `<!--` with a `-->` at four bytes behind it or later is read as that comment, through
/// its first such `-->`, and one with no such `-->` by [`Reading::Spanning`] alone. Every other `<`
/// is read twice, by [`Reading::Spanning`] to its first `>` and by [`Reading::Quoting`] with its
/// quoted values whole, so a `<` inside a quoted value of an earlier tag is read for itself; two
/// readings that end at one byte count once. A reading counts where it ends at or behind the start of the next line and
/// the opening line's number is absent from `unread`. Its own text is read [`decoded`] with its line
/// feeds dropped. Where that names no source file and the prefix on the opening line is nonblank,
/// `hidden` takes the suffix under each order from one [`Tails`] of that order, tries the distinct
/// nonblank suffixes in code point order, each joined to the prefix as written and then as decoded
/// with blanks, and stops at the first that names a source file. `hidden` returns the first fault of
/// [`decoded`].
///
/// For a text of `n` bytes the line starts and the [`Stops`] cost O(n), and each `<` costs O(log n)
/// for its searches of them and of `coded`. One search for `-->` serves every comment opener ahead
/// of the closer it finds, so those searches read O(n) bytes together. A reading by
/// [`Reading::Spanning`] ends at the next `<` or `>`. A reading by [`Reading::Quoting`] reads its
/// match, or to the `<` or the end of the text that fails it, and passes a later `<` only inside a
/// quoted value. Each order of [`Tails`] reads a `<` once, with at most two searches, however many
/// suffixes pass that `<`. For `k` readings with a line end on one logical line of `m` bytes,
/// decoding the own text and copying, joining and testing the suffixes can each scan `m` bytes, so
/// together they read O(k·m) bytes. `hidden` holds the line starts, the `Stops`, the two `Tails`, up
/// to two suffixes, and one text with its decoding at a time, O(n) bytes.
fn hidden(content: &str, coded: &[usize], unread: &mut BTreeSet<usize>) -> Result<(), Refusal> {
    #[cfg(test)]
    counted(&STARTS_BUILT, 1);
    let starts: Vec<usize> = std::iter::once(0)
        .chain(line_ends(content).into_iter().map(|end| end.end))
        .collect();
    let mut stops: Option<Stops> = None;
    let last = last_closer(content);
    let mut tails = READINGS.map(|readings| Tails::new(content, readings, last));
    // The first `-->` at or behind the offset the last search started from, and `None` once a search
    // found none.
    let mut shut = Some(0);
    for (opened, _) in content.match_indices('<') {
        let own = coded.binary_search(&opened).is_err();
        let comment = content[opened..].starts_with("<!--");
        if comment && shut.is_some_and(|shut| shut < opened + 4) {
            shut = content[opened + 4..]
                .find("-->")
                .map(|found| opened + 4 + found);
        }
        let read = |reading: Reading| {
            reading
                .at(content, opened, last)
                .map(|length| opened + length)
        };
        let ends = match shut {
            Some(shut) if comment => [Some(shut + 3), None],
            _ if comment => [read(Reading::Spanning), None],
            _ => {
                let spanning = read(Reading::Spanning);
                let quoting = read(Reading::Quoting).filter(|&end| Some(end) != spanning);
                [spanning, quoting]
            }
        };
        let at = starts.partition_point(|&start| start <= opened) - 1;
        for end in ends.into_iter().flatten() {
            if starts.get(at + 1).is_none_or(|&next| next > end) || unread.contains(&(at + 1)) {
                continue;
            }
            let mut names = own && named(&decoded(&content[opened..end], false)?.replace('\n', ""));
            let before = &content[starts[at]..opened];
            if !names && !strip_str(before).is_empty() {
                let stops = stops.get_or_insert_with(|| Stops::of(content));
                let afters: BTreeSet<String> = tails
                    .iter_mut()
                    .map(|tails| tails.continued(stops, end))
                    .collect();
                for after in afters {
                    if strip_str(&after).is_empty() {
                        continue;
                    }
                    let joined = format!("{before}{after}");
                    if named(&joined) || named(&decoded(&joined, true)?) {
                        names = true;
                        break;
                    }
                }
            }
            if names {
                unread.insert(at + 1);
            }
        }
    }
    Ok(())
}

/// `linked` returns a copy of `line` with destinations removed from [`LOCAL`] matches that start
/// outside code spans and whose destinations [`linked_source`] resolves. `linked` visits the matches
/// from right to left, collects the destination ranges to remove, and builds the copy once from the
/// ranges between them. `linked` appends paths in `listing` to `held` and inserts the rest into
/// `links`. Each bucket of `listing` is sorted, as [`source_files`] returns it. `linked` returns
/// `None`, with `held` and `links` as it found them, where a match outside the code spans has a
/// destination that [`rendered_source`] resolves otherwise than [`linked_source`]: to another path,
/// or to a path where the other resolves none.
fn linked(
    line: &str,
    folder: &str,
    listing: &BTreeMap<Text, Vec<Text>>,
    held: &mut Vec<String>,
    links: &mut BTreeSet<String>,
) -> Result<Option<String>, Refusal> {
    let spans = spans(line);
    let found: Vec<_> = LOCAL.captures_iter(line).collect();
    let (mut cuts, mut span) = (Vec::new(), spans.len());
    let (mut tracked, mut untracked) = (Vec::new(), BTreeSet::new());
    for link in found.iter().rev() {
        let start = link.get_match().start();
        let part = link
            .get(1)
            .or_else(|| link.get(2))
            .expect("a match of LOCAL holds one of its two groups");
        let read = linked_source(part.as_str(), folder)?;
        let escapes = part.as_str().contains(['\\', '&']);
        let differs = escapes && rendered_source(part.as_str(), folder)? != read;
        while span > 0 && spans[span - 1].start > start {
            span -= 1;
        }
        if span > 0 && start < spans[span - 1].end {
            continue;
        }
        if differs {
            return Ok(None);
        }
        let Some(path) = read else {
            continue;
        };
        cuts.push(part.range());
        let name = path.rsplit('/').next().expect("a split yields one part");
        let listed = listing
            .get(&Text::from(name))
            .is_some_and(|paths| paths.binary_search(&Text::from(path.as_str())).is_ok());
        if listed {
            tracked.push(path);
        } else {
            untracked.insert(path);
        }
    }
    held.extend(tracked);
    links.extend(untracked);
    let mut cut = String::with_capacity(line.len());
    let mut from = 0;
    for range in cuts.into_iter().rev() {
        cut.push_str(&line[from..range.start]);
        from = range.end;
    }
    cut.push_str(&line[from..]);
    Ok(Some(cut))
}

fn built(
    path: &Text,
    sources: &mut Sources,
    unplaced: &mut BTreeSet<Text>,
) -> Result<bool, Refusal> {
    match production(path, sources) {
        Err(refusal) if refusal.kind() == Kind::Refused => {
            unplaced.insert(refusal.sentence().clone());
            Ok(false)
        }
        other => other,
    }
}

/// `source_citations` resolves local links in `content` relative to `folder`, the document's
/// directory. A citation found in text is a match of [`SOURCE`]: a path of two or more components that
/// ends in `.rs` or `.py`. A local link that [`linked`] resolves gives the normalized path it names.
/// [`linked`] appends a tracked link's normalized path to `held` and inserts an untracked link's
/// normalized path into `links`. `reading` passes each entry of `held` to [`named_sources`]. A line
/// with a link whose destination [`rendered_source`] resolves otherwise than [`linked_source`]
/// gives no citation and no link, and its one-based number goes to `unread`. So does a row of a
/// table with an inline link inside a code span of the line and outside the code spans of its own
/// cell ([`crossed`]).
/// A fence run enables fence handling; `<!--` or an inset fence run disables it. On a visible line
/// containing `<`, fence handling requires [`tagged`] to accept the text left after removing code
/// spans. `source_citations` checks both the written and decoded forms of fenced lines. Every other
/// line that names a source file holds citations only where it is ASCII, its text with the letter `x`
/// in place of each code span satisfies [`bare`], the line above it ends in no open link ([`OPENED`]),
/// and it passes one of two label checks. Where [`DEFINED`] matches at the line's start, either no code
/// span that starts inside the match holds a label end ([`unopened_ahead`]), or the line as written
/// satisfies [`bare`]: the page reads such a definition ahead of that span, so the span is no code and
/// a destination in angle brackets leaves the line unread. On every other line, neither that text
/// holds `]:` nor [`unopened`] holds for the line.
/// A line that fails these checks,
/// or whose entry from [`unspanned_beside`] is `None`, gives no citation, and its one-based number goes
/// to `unread`. Where fence handling is off, a line that a fence run leads ([`RUN`]) is read as
/// written and continues the run of lines it stands in, so a code span behind it still stands behind
/// a tag or a comment opener of the lines above it. There, where `content` holds `<`, [`hidden`]
/// adds to `unread` the one-based opening line number of a comment or a tag that holds a line end,
/// where its own text names a source file, or where the prefix on the opening line and the suffix
/// through the logical line's end are both nonblank and together name one. A `<` inside a code span
/// of a line whose spans [`unspanned_beside`] can tell is tried by the second test alone.
/// `source_citations` checks the remainder of a plain line as written, after decoding, and
/// after stripping plain links and emphasis marks. Of the files a citation names, `source_citations`
/// keeps those [`production`] accepts where there are several. One file left counts as production
/// where `anchored` holds it, and otherwise where [`production`] accepts it. A call can start Git's
/// listing of the tracked files, the Cargo build of the lister and the lister, under the conditions
/// [`production`] states.
/// The runbook and README checks hold a document to each reading of [`source_readings`], which they
/// take through [`cited_readings`] and [`check_sections`](super::check_sections). `source_citations`
/// returns the first reading alone, which the recorded rows of `citations_recorded.json` exercise.
///
/// # Errors
///
/// `source_citations` propagates the refusal and the fault of [`source_files`], the fault of [`decoded`] and of
/// [`linked_source`], and each fault of [`production`].
pub fn source_citations(
    content: &str,
    anchored: &[Text],
    folder: &str,
    sources: &mut Sources,
) -> Result<Citations, Refusal> {
    let (reading, _) = source_readings(content, anchored, folder, sources)?;
    Ok(reading)
}

/// `source_readings` returns the citations of `content` as [`source_citations`] reads them, and a
/// second reading where the fence gate changed with the letter: the visible lines handle fences
/// with each span's two sides joined ([`joined_tagged`]) and fence handling is off with the letter
/// in each span's place. The second reading handles fences, so a line that [`visible`] leaves out
/// gives the citations of its literal text, as it did before a span took the letter. A caller
/// holds its rule under both readings: a document passes where it passes under each.
///
/// # Errors
///
/// `source_readings` propagates each refusal and fault of [`source_citations`].
pub fn source_readings(
    content: &str,
    anchored: &[Text],
    folder: &str,
    sources: &mut Sources,
) -> Result<(Citations, Option<Citations>), Refusal> {
    let lines = lines(content);
    let gate = (content.contains("```") || content.contains("~~~"))
        && !content.contains("<!--")
        && !lines.iter().any(|line| inset(line));
    let shown = if gate { visible(content) } else { Vec::new() };
    let rest = unspanned(shown.iter().copied());
    let joined = gate && joined_tagged(shown.iter().copied(), &rest);
    let fenced = gate
        && shown.iter().all(|&(at, line)| {
            !line.contains('<') || rest.get(&at).and_then(Option::as_deref).is_some_and(tagged)
        });
    let fences = (shown.iter().map(|&(at, _)| at).collect(), rest);
    if fenced {
        let reading = reading(content, &lines, Some(fences), anchored, folder, sources)?;
        return Ok((reading, None));
    }
    let first = reading(content, &lines, None, anchored, folder, sources)?;
    let second = match joined {
        true => Some(reading(
            content,
            &lines,
            Some(fences),
            anchored,
            folder,
            sources,
        )?),
        false => None,
    };
    Ok((first, second))
}

/// The numbers of the visible lines of a text that handles fences, with their plain-form texts.
type Fences<'a> = (BTreeSet<usize>, BTreeMap<usize, Option<Cow<'a, str>>>);

/// One reading of `content`, whose lines are `lines`: with fence handling where `fences` holds the
/// visible lines, and else with every line read as plain text and the tag scan of [`hidden`].
fn reading<'a>(
    content: &'a str,
    lines: &[&'a str],
    fences: Option<Fences<'a>>,
    anchored: &[Text],
    folder: &str,
    sources: &mut Sources,
) -> Result<Citations, Refusal> {
    let (outside, rest) = match fences {
        Some((visible, rest)) => (Some(visible), rest),
        None => {
            let runs: BTreeSet<usize> = (0..lines.len())
                .filter(|&at| RUN.is_match(lines[at]))
                .collect();
            let rest = unspanned_beside(lines.iter().copied().enumerate(), &runs);
            (None, rest)
        }
    };
    let listing = source_files(sources)?;
    let mut unread = BTreeSet::new();
    if outside.is_none() && content.contains('<') {
        // The offset of each `<` inside a code span of a line whose spans `rest` can tell.
        let ends = line_ends(content);
        let starts = std::iter::once(0).chain(ends.iter().map(|end| end.end));
        let mut coded = Vec::new();
        for (at, (line, start)) in lines.iter().zip(starts).enumerate() {
            if line.contains('<') && rest.get(&at).is_some_and(Option::is_some) {
                for span in spans(line) {
                    let marks = line[span.clone()].match_indices('<');
                    coded.extend(marks.map(|(inner, _)| start + span.start + inner));
                }
            }
        }
        hidden(content, &coded, &mut unread)?;
    }
    let (mut cites, mut first) = (Vec::<(String, BTreeSet<usize>)>::new(), HashMap::new());
    let mut links = BTreeSet::new();
    let mut rows = None;
    for (at, &line) in lines.iter().enumerate() {
        // Decoding precedes the `unread` test, so a line that `hidden` marked still returns the fault
        // of `decoded`.
        let whole = if line.is_ascii() && !decodable(line) {
            None
        } else {
            Some(decoded(line, true)?)
        };
        if unread.contains(&(at + 1)) {
            continue;
        }
        let shows = named(line)
            || match &whole {
                Some(whole) => named(whole) || named(&decoded(line, false)?.replace('\n', "")),
                None => false,
            };
        if !shows {
            continue;
        }
        let stripped = match rest.get(&at) {
            None => Some(line),
            Some(entry) => entry.as_deref(),
        };
        let mut held = Vec::new();
        if outside
            .as_ref()
            .is_some_and(|outside| !outside.contains(&at))
        {
            sourced(line, &mut held);
            if let Some(whole) = &whole {
                sourced(whole, &mut held);
            }
        } else if let Some(stripped) = stripped
            && line.is_ascii()
            && bare(stripped)
            && !(at > 0
                && outside
                    .as_ref()
                    .is_none_or(|outside| outside.contains(&(at - 1)))
                && OPENED.is_match(lines[at - 1]))
            && match DEFINED.find(line) {
                Some(label) => !unopened_ahead(line, label.end()) || bare(line),
                None => !(stripped.contains("]:") || unopened(line)),
            }
        {
            // A row of a table with an inline link that the span scan alone reads as code is unread.
            if crossed(line, at, content, &mut rows) {
                unread.insert(at + 1);
                continue;
            }
            // A destination that the two readings resolve differently leaves its line unread.
            let Some(cut) = linked(line, folder, &listing, &mut held, &mut links)? else {
                unread.insert(at + 1);
                continue;
            };
            let whole = if decodable(&cut) {
                Cow::Owned(decoded(&cut, true)?)
            } else {
                Cow::Borrowed(cut.as_str())
            };
            let mut forms = if cut.contains('<') {
                vec![unled(&cut), unled(&whole).into_owned().into()]
            } else {
                vec![Cow::Borrowed(cut.as_str()), whole.clone()]
            };
            forms.dedup();
            for form in forms {
                sourced(&form, &mut held);
                sourced(&unlinked(&form), &mut held);
            }
        } else {
            unread.insert(at + 1);
            continue;
        }
        for cite in held {
            let index = *first.entry(cite.clone()).or_insert_with(|| {
                cites.push((cite, BTreeSet::new()));
                cites.len() - 1
            });
            cites[index].1.insert(at);
        }
    }
    let (mut found, mut shared, mut unplaced) = (BTreeMap::new(), BTreeSet::new(), BTreeSet::new());
    for (cite, held) in cites {
        let mut files = named_sources(&cite, &listing);
        if files.len() > 1 {
            let mut kept = Vec::new();
            for file in files {
                if built(&file, sources, &mut unplaced)? {
                    kept.push(file);
                }
            }
            files = kept;
        }
        if files.len() > 1 {
            shared.insert(cite);
        } else if let Some(file) = files.first()
            && (anchored.contains(file) || built(file, sources, &mut unplaced)?)
        {
            found.insert(cite, (file.clone(), held.into_iter().collect()));
        }
    }
    Ok(Citations {
        found,
        shared: shared.into_iter().collect(),
        unread: unread.into_iter().collect(),
        unplaced: unplaced.into_iter().collect(),
        links: links.into_iter().collect(),
    })
}

/// `cited_sources` returns two values: the sorted keys from `found` whose paths are absent from
/// `anchored`, and the unchanged [`Citations`] from [`source_citations`]. A call can start Git's
/// listing of the tracked files, the Cargo build of the lister and the lister, under the conditions
/// [`production`] states.
/// The runbook and README checks hold a document to each reading of [`source_readings`], which they
/// take through [`cited_readings`] and [`check_sections`](super::check_sections). `cited_sources`
/// returns the unanchored citation keys of the first reading paired with that reading. The rows of
/// `citations_recorded.json` exercise this result.
///
/// # Errors
///
/// `cited_sources` propagates each refusal and fault of [`source_citations`].
pub fn cited_sources(
    content: &str,
    anchored: &[Text],
    folder: &str,
    sources: &mut Sources,
) -> Result<(Vec<String>, Citations), Refusal> {
    let citations = source_citations(content, anchored, folder, sources)?;
    let loose = citations
        .found
        .iter()
        .filter(|(_, (path, _))| !anchored.contains(path))
        .map(|(cite, _)| cite.clone())
        .collect();
    Ok((loose, citations))
}

/// `cited_readings` returns, for each reading of [`source_readings`], what [`cited_sources`]
/// returns for the first: the citations whose paths are absent from `anchored`, and the reading.
///
/// # Errors
///
/// `cited_readings` propagates each refusal and fault of [`source_readings`].
pub fn cited_readings(
    content: &str,
    anchored: &[Text],
    folder: &str,
    sources: &mut Sources,
) -> Result<Vec<(Vec<String>, Citations)>, Refusal> {
    let (first, second) = source_readings(content, anchored, folder, sources)?;
    let loose = |citations: &Citations| -> Vec<String> {
        let unanchored = |(_, (path, _)): &(&String, &(Text, Vec<usize>))| !anchored.contains(path);
        let cites = citations.found.iter().filter(unanchored);
        cites.map(|(cite, _)| cite.clone()).collect()
    };
    let readings = std::iter::once(first).chain(second);
    Ok(readings
        .map(|citations| (loose(&citations), citations))
        .collect())
}

#[cfg(test)]
#[path = "citations_tests.rs"]
mod tests;
