//! The line-by-line scan of a Markdown text: its lines, the lines outside fenced and comment blocks, and
//! the anchors those lines define. Each function derives its result from the text it is given and
//! returns a value for every text. Line numbers count from 0 in the order [`lines`] returns the lines,
//! and every offset is a byte offset into the text passed.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::classes;
use crate::python;
use crate::text;

static FENCE: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"\A {0,3}(`{3,}|~{3,})(.*)"));
static COMMENT: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"\A {0,3}<!--"));
static LINE_END: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"\r\n?|\n"));
static LINK: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"!?\[([^\[\]]*)\]\([^()]*(?:\([^()]*\)[^()]*)*\)"));
static HEADING: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\A {0,3}(#{1,6})(?:[ \t]|\n?\z)"));
static LEADING: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(concat!(
        r#"\A(?: {0,3}(?:> ?|[-+*] |[0-9]{1,9}[.)] ))* {0,3}<a[ \t\x0c]+(?:id|name)="([^"&\x00]+)""#,
        r#"(?:[ \t\x0c]+[A-Za-z_:][A-Za-z0-9_.:-]*"#,
        r#"(?:[ \t\x0c]*=[ \t\x0c]*(?:[^\t\n\x0b\x0c\r "'=<>`]+|'[^']*'|"[^"]*"))?)*"#,
        r"[ \t\x0c]*/?>",
    ))
});
static UNWORDED: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"[^{}\- ]", *python::WORD)));

/// The parts of `content` between its line ends (CRLF, CR or LF), the part behind the last end kept even
/// when it is empty, so a text of `n` ends has `n + 1` lines.
pub fn lines(content: &str) -> Vec<&str> {
    LINE_END.split(content).collect()
}

/// The span of each line end of `content`, in order: the ends that separate the parts [`lines`] gives.
pub fn line_ends(content: &str) -> Vec<Range<usize>> {
    LINE_END.find_iter(content).map(|end| end.range()).collect()
}

/// The block a line of a Markdown text stands in, as [`blocked`] reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Fence,
    Comment,
}

/// `(number, line, block)` for each line of `content`, `block` being `None` for a line outside fenced
/// blocks and HTML comment blocks; a line that opens or closes a block is a line of that block.
///
/// A fence opens on a line that starts, behind at most three spaces, with a run of three or more
/// backticks or tildes, unless the run is of backticks and a backtick stands later on the line; it
/// closes on such a run of its own character at least as long, followed by spaces and tabs alone. A
/// comment block opens on a line that starts with `<!--` behind at most three spaces where the text
/// from that `<!--`'s dashes on holds no `-->`, and closes on the next line that holds `-->` anywhere.
pub fn blocked(content: &str) -> Vec<(usize, &str, Option<Block>)> {
    walk(content).collect()
}

#[cfg(test)]
thread_local! {
    /// Per thread, `LINES_WALKED` counts the lines that [`walk`] gives.
    pub(crate) static LINES_WALKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// `walk` gives the lines that [`blocked`] collects one at a time, and reads `content` no further
/// than the line it gives.
pub fn walk(content: &str) -> impl Iterator<Item = (usize, &str, Option<Block>)> {
    let mut fence: Option<&str> = None;
    let mut comment = false;
    LINE_END
        .split(content)
        .enumerate()
        .map(move |(number, line)| {
            #[cfg(test)]
            LINES_WALKED.with(|count| count.set(count.get() + 1));
            if comment {
                comment = !line.contains("-->");
                return (number, line, Some(Block::Comment));
            }
            let marker = FENCE.captures(line).map(|captures| {
                let (_, [run, rest]) = captures.extract();
                (run, rest)
            });
            if let Some(open) = fence {
                if let Some((run, rest)) = marker
                    && run.as_bytes()[0] == open.as_bytes()[0]
                    && run.len() >= open.len()
                    && rest.trim_matches([' ', '\t']).is_empty()
                {
                    fence = None;
                }
                return (number, line, Some(Block::Fence));
            }
            if let Some((run, rest)) = marker
                && !(run.starts_with('`') && rest.contains('`'))
            {
                fence = Some(run);
                return (number, line, Some(Block::Fence));
            }
            if let Some(opener) = COMMENT.find(line)
                && !line[opener.end() - 2..].contains("-->")
            {
                comment = true;
                return (number, line, Some(Block::Comment));
            }
            (number, line, None)
        })
}

/// `(number, line)` for each line that [`blocked`] gives with no block, so the lines that open and
/// close a block are left out with the lines between them.
pub fn visible(content: &str) -> Vec<(usize, &str)> {
    walk(content)
        .filter_map(|(number, line, block)| block.is_none().then_some((number, line)))
        .collect()
}

/// `(number, anchor, level)` for each anchor the visible lines of `content` define, in line order.
///
/// A line led by a whole `<a id="...">` or `<a name="...">` open tag, behind quote and list markers,
/// defines its id or name at level 0; the open tag may hold further attributes and may end in `/>`,
/// and an id or name that is empty or holds `&` or U+0000 defines nothing. A line [`heading`] reads
/// defines the heading's slug at its level: the text behind the run
/// of `#`, stripped of Unicode white space and U+001C to U+001F, without a closing run of `#` that
/// stands first or behind a space or a tab and stripped again, each link replaced by its text,
/// lowercased, with each character outside `python::WORD`, `-` and the space removed, and each
/// space read as `-`. A slug
/// already given to an earlier heading takes the suffix `-N`, `N` counted for its base until the
/// result is new. Anchors of level 0 stand outside that count.
pub fn marks(content: &str) -> Vec<(usize, String, u8)> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut found = Vec::new();
    for (number, line) in visible(content) {
        if let Some(lead) = LEADING.captures(line) {
            found.push((number, lead[1].to_owned(), 0));
        }
        if let Some((end, level)) = heading(line) {
            found.push((number, slug(&line[end..], &mut seen), level));
        }
    }
    found
}

pub fn anchors(content: &str) -> BTreeSet<String> {
    marks(content)
        .into_iter()
        .map(|(_, anchor, _)| anchor)
        .collect()
}

/// The end of the run of `#` that opens an ATX heading on `line`, with the run's length as the level: a
/// run of one to six `#` behind at most three spaces, followed by a space, a tab, the line's end, or one
/// line feed that ends `line`. The returned end stands before that space, tab or line feed.
pub fn heading(line: &str) -> Option<(usize, u8)> {
    let run = HEADING
        .captures(line)?
        .get(1)
        .expect("every match of HEADING sets its group 1, which stands outside each alternative");
    let level = u8::try_from(run.len()).expect("group 1 of HEADING holds one to six #");
    Some((run.end(), level))
}

fn slug(words: &str, seen: &mut HashMap<String, usize>) -> String {
    let mut words = text::strip_str(words);
    let closed = words.trim_end_matches('#');
    if closed.len() != words.len() && (closed.is_empty() || closed.ends_with([' ', '\t'])) {
        words = text::strip_str(closed);
    }
    let title = LINK.replace_all(words, "${1}").to_lowercase();
    let base = UNWORDED.replace_all(&title, "").replace(' ', "-");
    let mut anchor = base.clone();
    while seen.contains_key(&anchor) {
        let count = seen.entry(base.clone()).or_insert(0);
        *count += 1;
        anchor = format!("{base}-{count}");
    }
    seen.insert(anchor.clone(), 0);
    anchor
}

/// `fragment` up to the first `)` that no `(` before it opens, or the whole of `fragment` where every
/// `)` has its opener. A backslash and the ASCII punctuation character behind it form an escape, read
/// as one mark from the left, so an escaped parenthesis leaves the depth as it is.
pub fn enclosed(fragment: &str) -> &str {
    let bytes = fragment.as_bytes();
    let (mut depth, mut at) = (0usize, 0);
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'\\' if bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation) => at += 1,
            b'(' => depth += 1,
            b')' if depth == 0 => return &fragment[..at],
            b')' => depth -= 1,
            _ => {}
        }
        at += 1;
    }
    fragment
}

#[cfg(test)]
#[path = "scan_tests.rs"]
mod tests;
