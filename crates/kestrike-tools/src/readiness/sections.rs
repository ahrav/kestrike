//! The README anchors a runbook's text cites, the README's sections those anchors name, and the digest a
//! rehearsal records over a runbook's bytes with those sections and the sources they cite. Each function
//! derives its result from the text and bytes it is given. Line numbers count from 0 as [`lines`] cuts
//! them, and a span is a range of those line numbers.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use sha2::{Digest, Sha256};

use super::{
    Block, blocked, decoded, enclosed, heading, inset, line_ends, lines, marks, tagged, unspanned,
    visible,
};
use crate::classes;
use crate::hit_gate::Refusal;
use crate::python;
use crate::text::{Text, text};

macro_rules! target {
    () => {
        r"([^\]\[()\s\x1c-\x1f<>]{0,300}?README\.md)(?:#([^)\s\x1c-\x1f<>\\]{0,300}))?"
    };
}

macro_rules! lead {
    () => {
        r"<[^\s\x1c-\x1f<>#]{0,300}?README\.md[^\s\x1c-\x1f<>#]*#"
    };
}

macro_rules! escaped {
    () => {
        r"\\[!-/:-@\[-`{-~]"
    };
}

macro_rules! heading_word {
    () => {
        r#"(?:[A-Za-z0-9.,;()/'"?#\-]+:?|:)"#
    };
}

static CITES: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(concat!(
        r"(?:\]\(|(?m:^) {0,3}\[[^\]\n]{0,300}\]:[ \t]*)(?:<",
        target!(),
        r"(>)?|",
        target!(),
        r"([)\s\x1c-\x1f]|\z)?)",
    ))
});
static CITED: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"\A(?:(?:\./)*README\.md)\z"));
static WORD: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"\A(?:[A-Za-z0-9_-]+)\z"));
static FRAGMENT_LEAD: LazyLock<Regex> = LazyLock::new(|| classes::compiled(lead!()));
static FRAGMENT_ANGLED: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(concat!(lead!(), r"((?:[^<>\n\\]|", escaped!(), r")*)")));
static FRAGMENT_BARE: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"README\.md[^\s\x1c-\x1f<>#]*#([^\s\x1c-\x1f]*)"));
macro_rules! markers {
    () => {
        r"\A[ \t]*(?:(?:>|[\-+*]|[0-9]{1,9}[.)])[ \t]*)*"
    };
}

static MARKERS: LazyLock<Regex> = LazyLock::new(|| classes::compiled(markers!()));
static LIFTED: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(concat!(markers!(), r"#{1,6}(?:[ \t]|\n?\z)")));
static UNDERLINE: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\A(?:(?:[ \t]*>)*[ \t]*(?:=+|-+)[ \t]*)\z"));
static QUOTED: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"\A(?: {0,3}> ?)*"));
static FENCED: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"\A[ \t>]*(?:`{3,}|~{3,})"));
static ITEM: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\A[ \t>]*(?:[\-+*]|[0-9]{1,9}[.)])[ \t]"));
/// For a `LIFTED` line, `OPENS` checks whether the marker after the `QUOTED` prefix can interrupt
/// the preceding paragraph.
static OPENS: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(r"\A {0,3}(?:[\-+*][ \t]|0{0,8}1[.)][ \t]|#{1,6}(?:[ \t]|\n?\z))")
});
static WORDED: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(concat!(
        r"\A {0,3}#{1,6}(?:[ \t]+",
        heading_word!(),
        r"(?: ",
        heading_word!(),
        r")*)?[ \t]*\z",
    ))
});
static ANCHORS_ONLY: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(concat!(
        r"\A(?: {0,3}(?:> ?|[-+*] |[0-9]{1,9}[.)] ))*[ \t]*",
        r"(?:<a[ \t\x0c][^<>]*>[ \t]*(?:</a>[ \t]*)?)*\z",
    ))
});

const UNFORMED: &str =
    "resolve only while the README keeps the form its rules for changing a runbook state";

/// A source that README sections cite: its path, its pairs of an anchor and a symbol, and the
/// hexadecimal digest of its file, as [`rested_digest`] reads them.
pub type Source = (Text, Vec<(Text, Text)>, Text);

/// `cited_anchors` returns the README anchors cited by `content`. The empty string represents the
/// whole README.
///
/// A link is the text `](` followed by a destination, or a reference definition followed by its
/// destination on the same line, wherever either stands in `content`, code spans, fenced blocks and
/// plain text included. A definition starts at the text's start or behind a line feed, with at most
/// three spaces, a label in brackets of at most 300 characters that holds no `]` or line feed, `]:`
/// and any spaces and tabs. A destination, plain or in angle brackets, holds at most 300 characters
/// ahead of `README.md`, none of them a bracket, a parenthesis, an angle bracket or a character
/// matching `[\s\x1c-\x1f]`, and may hold behind it `#` and an anchor of at most 300 characters, none
/// of them `)`, a backslash, an angle bracket or a character matching `[\s\x1c-\x1f]`. A link whose
/// file is `README.md` behind any run of `./`, whose anchor is not empty, and whose destination ends
/// at its own closer (a `>` in angle brackets; a character matching `[\s\x1c-\x1f]`, a `)`, or the
/// end of the text in a bare destination) cites the [`decoded`] form of its anchor, and the whole
/// README as well where decoding changes the anchor. Where `content` or its decoded form contains more
/// `README.md` occurrences than there are matched links, or a link cites no anchor this way, the
/// result also holds the whole README and each fragment written behind a `README.md` and a `#` in
/// `content` and in its decoded form, decoded, so a mention of the README that no link carries is
/// cited as well. The occurrences are also counted in the decoded form with its line feeds dropped:
/// the address in a tag's `href` resolves with each line feed dropped, so a name with a line feed
/// inside it, as written or as a character reference, cites the whole README.
///
/// # Errors
///
/// [`decoded`] returns a fault for a decimal character reference with more than 4,300 digits.
pub fn cited_anchors(content: &str) -> Result<BTreeSet<String>, Refusal> {
    let whole = decoded(content, false)?;
    let named = content
        .matches("README.md")
        .count()
        .max(whole.matches("README.md").count())
        .max(whole.replace('\n', "").matches("README.md").count());
    let mut cited = BTreeSet::new();
    if named == 0 {
        return Ok(cited);
    }
    let links: Vec<(&str, Option<&str>, bool)> = CITES
        .captures_iter(content)
        .map(|found| {
            // Groups 1 to 3 are the angled arm's file, anchor and closer, and groups 4 to 6 the bare arm's.
            let arm = if found.get(1).is_some() { 1 } else { 4 };
            let group = |at: usize| found.get(arm + at).map(|part| part.as_str());
            (group(0).unwrap_or_default(), group(1), group(2).is_some())
        })
        .collect();
    let here: Vec<&str> = links
        .iter()
        .filter(|(file, _, ended)| *ended && CITED.is_match(file))
        .filter_map(|&(_, anchor, _)| anchor.filter(|anchor| !anchor.is_empty()))
        .collect();
    for anchor in &here {
        let read = decoded(anchor, false)?;
        if read != *anchor {
            cited.insert(String::new());
        }
        cited.insert(read);
    }
    if named > links.len() || here.len() < links.len() {
        cited.insert(String::new());
        for text in [content, whole.as_str()] {
            for fragment in fragments(text) {
                if !fragment.is_empty() {
                    cited.insert(decoded(fragment, false)?);
                }
            }
        }
    }
    Ok(cited)
}

struct Fragment<'t> {
    end: usize,
    text: &'t str,
}

fn angled_at(text: &str, at: usize) -> Option<Fragment<'_>> {
    let found = FRAGMENT_ANGLED.captures_at(text, at)?;
    let (whole, fragment) = (found.get(0)?, found.get(1)?);
    Some(Fragment {
        end: whole.end(),
        text: fragment.as_str(),
    })
}

fn bare_at(text: &str, at: usize) -> Option<Fragment<'_>> {
    let found = FRAGMENT_BARE.captures_at(text, at)?;
    let (whole, fragment) = (found.get(0)?, found.get(1)?);
    Some(Fragment {
        end: whole.end(),
        text: enclosed(fragment.as_str()),
    })
}

/// `fragments` returns the fragments following `README.md` and `#` in `text`, from left to right. At
/// each place the walk takes an angled match, which starts with `<`, or else a bare match, which starts
/// with `R`, and it resumes at the end of the match it takes.
///
/// The opening bytes distinguish the two starts, so the walk takes the earlier one. The tail of an
/// angled match can be empty, so an angled match starts where a match of `FRAGMENT_LEAD` starts. A
/// lead contains `<` only as its first byte, so leads are disjoint. The scan searches for the next lead
/// from the end of any match that advances `at` past the cached lead's start. A bare match's text up to
/// its `#` holds no `<`, so a bare match that starts before the lead `before` is visible to
/// `FRAGMENT_BARE.find_at` in `text[..before]`, and `bare_at` reads the full match from `text`.
fn fragments(text: &str) -> Vec<&str> {
    let (mut found, mut at) = (Vec::new(), 0);
    let mut lead = FRAGMENT_LEAD.find_at(text, 0).map(|next| next.start());
    loop {
        if lead.is_some_and(|start| start < at) {
            lead = FRAGMENT_LEAD.find_at(text, at).map(|next| next.start());
        }
        let before = lead.unwrap_or(text.len());
        let taken = match FRAGMENT_BARE.find_at(&text[..before], at) {
            Some(next) => bare_at(text, next.start()),
            None => lead.and_then(|start| angled_at(text, start)),
        };
        let Some(taken) = taken else {
            return found;
        };
        found.push(taken.text);
        at = taken.end;
    }
}

/// `cited_sections` returns section bytes in README order and a sorted list of unresolved anchors from
/// `cited`. Every cited anchor resolved exactly where the missing list is empty, whatever the section
/// list holds.
///
/// If `cited` is empty or `readme` is `None`, the function returns an empty section list and lists
/// every cited anchor as missing. If `cited` holds the empty anchor alone, the function returns the
/// whole README as one section and no missing anchor. If `cited` contains a nonempty anchor and
/// [`sectioned`] returns false for `readme`, the function returns the whole README as one section and
/// lists every nonempty cited anchor as missing: [`sectioned`] recognizes the README format whose
/// headings and labels give the anchors that [`section_spans`] reads. Otherwise, the function lists a
/// nonempty cited anchor as missing if [`section_spans`] omits the anchor or the anchor contains a
/// character outside `[A-Za-z0-9_-]`, so an anchor whose span gives bytes can still be missing, since
/// [`cited_anchors`] ends a link's anchor at `)`, a backslash, `<`, `>` or a blank. If `cited`
/// contains the empty anchor, the function returns the whole README as one section. Otherwise, each
/// cited anchor with a span contributes its span's lines with their endings, the spans sorted by first
/// line and then end. The sections total the sizes of the cited spans: a label anchor's span holds its
/// heading's span, so citing both gives the heading's lines twice, and `k` nested cited anchors give
/// their innermost span's lines `k` times. Each section is an owned copy, and a failed allocation of
/// one aborts the process.
pub fn cited_sections(
    cited: &BTreeSet<String>,
    readme: Option<&str>,
) -> (Vec<Vec<u8>>, Vec<String>) {
    let Some(readme) = readme.filter(|_| !cited.is_empty()) else {
        return (Vec::new(), cited.iter().cloned().collect());
    };
    let named = || cited.iter().filter(|anchor| !anchor.is_empty());
    if named().next().is_none() || !sectioned(readme) {
        return (vec![readme.as_bytes().to_vec()], named().cloned().collect());
    }
    let (spans, parts, ends) = section_spans(readme);
    let missing = named()
        .filter(|anchor| !spans.contains_key(*anchor) || !WORD.is_match(anchor))
        .cloned()
        .collect();
    if cited.contains("") {
        return (vec![readme.as_bytes().to_vec()], missing);
    }
    let mut held: Vec<&Range<usize>> = cited
        .iter()
        .filter_map(|anchor| spans.get(anchor))
        .collect();
    held.sort_by_key(|span| (span.start, span.end));
    let sections = held
        .into_iter()
        .map(|span| {
            let mut bytes = Vec::new();
            for (part, end) in parts[span.clone()].iter().zip(&ends[span.clone()]) {
                bytes.extend_from_slice(part.as_bytes());
                bytes.extend_from_slice(end.as_bytes());
            }
            bytes
        })
        .collect();
    (sections, missing)
}

/// `sectioned` checks whether `readme` supports anchor resolution.
///
/// It returns false where the count of `<!--` in `readme` differs from the count of lines that start
/// with `<!--`, or where a line satisfies [`inset`]. During the scan of [`blocked`], the function
/// returns false where a line of a comment block holds `<` behind its first `-->`, and at the first
/// line outside a block that fails one of three tests:
///
/// 1. A line that [`heading`] recognizes holds its run of `#`, an optional title, and then any spaces
///    and tabs. A title is one or more spaces or tabs followed by words of ASCII letters, digits and
///    the marks `.,;()/'"?#-`, with one space between two words and a colon only at a word's end or
///    as a word. Any other line fails this test where it holds, behind its leading spaces, tabs and
///    quote and list markers, a run of one to six `#` followed by a space, a tab or the line's end.
/// 2. A line that contains `<` has a text entry in `unspanned(visible(readme))` at its line index,
///    and that text satisfies [`tagged`].
/// 3. A line of `=` or `-` behind quote markers and blanks stands below the first line, directly
///    under a line that is empty once spaces, tabs and `>` are stripped from its ends.
pub fn sectioned(readme: &str) -> bool {
    formed(readme, false)
}

/// [`sectioned`] with its second test read on each code span's two sides joined, as
/// [`joined_tagged`](super::marks::joined_tagged) reads a line: a line that contains `<` has a text
/// entry in `unspanned(visible(readme))` and satisfies [`tagged`] with its spans taken out. The text
/// [`unspanned`] gives fails [`tagged`] where the joined text does, so this function accepts every
/// README that [`sectioned`] accepts, and it also accepts one whose anchor leads its line behind a
/// code span. For such a README the two answers differ, and each reader of the form keeps the answer
/// that refuses or binds the more: [`cited_sections`], [`unresolved`] and
/// [`bound_sources`](super::bound_sources) read [`sectioned`], and
/// [`check_sections`](super::check_sections) holds its rule under both.
pub fn sectioned_joined(readme: &str) -> bool {
    formed(readme, true)
}

fn formed(readme: &str, joined: bool) -> bool {
    let parts = lines(readme);
    let opened = parts.iter().filter(|line| line.starts_with("<!--")).count();
    if readme.matches("<!--").count() != opened || parts.iter().any(|line| inset(line)) {
        return false;
    }
    let rest = unspanned(visible(readme));
    for (at, line, block) in blocked(readme) {
        let behind = line.split_once("-->").map_or("", |(_, behind)| behind);
        if block == Some(Block::Comment) && behind.contains('<') {
            return false;
        }
        if block.is_some() {
            continue;
        }
        let worded = match heading(line) {
            Some(_) => WORDED.is_match(line),
            None => !LIFTED.is_match(line),
        };
        let underlined = UNDERLINE.is_match(line)
            && (at == 0 || !parts[at - 1].trim_matches([' ', '\t', '>']).is_empty());
        let shown = if joined {
            super::marks::joined_tagged([(at, line)], &rest)
        } else {
            !line.contains('<') || rest[&at].as_deref().is_some_and(tagged)
        };
        if !worded || !shown || underlined {
            return false;
        }
    }
    true
}

pub(super) fn raised<'a>(parts: &[&'a str]) -> Vec<(usize, &'a str)> {
    let ends = |line: &str| {
        let quoted = QUOTED.find(line).map_or(0, |marks| marks.end());
        line.trim_matches([' ', '\t', '>']).is_empty()
            || UNDERLINE.is_match(line)
            || LIFTED.is_match(line) && OPENS.is_match(&line[quoted..])
            || FENCED.is_match(line)
            || line.trim_end_matches([' ', '\t']).ends_with("-->")
    };
    let depth = |line: &str| {
        let lead = line.len() - line.trim_start_matches([' ', '\t', '>']).len();
        line[..lead].matches('>').count()
    };
    let mut found = Vec::new();
    for (at, line) in parts.iter().enumerate() {
        if let Some(lead) = LIFTED.find(line) {
            found.push((at, &line[lead.end()..]));
        }
        if UNDERLINE.is_match(line) {
            let run = (parts[..at].iter().rev())
                .take_while(|text| !ends(text))
                .count();
            for above in at - run..at {
                let text = parts[above];
                let deeper = above > at - run && depth(text) > depth(parts[above - 1]);
                if above == at - run || deeper || ITEM.is_match(text) {
                    let lead = MARKERS.find(text).map_or(0, |lead| lead.end());
                    found.push((above, &text[lead..]));
                }
            }
        }
    }
    found
}

/// `section_spans` returns each anchor of `readme` that [`marks`] gives with its span, the lines
/// [`lines`] gives, and each line's ending with one empty ending appended.
///
/// A heading's span runs to the next heading of its level or above. A run of lines directly above a
/// heading that hold only quote and list markers, blanks and `<a ...>` tags labels that heading. An
/// anchor takes the span of its first occurrence: a heading, or an explicit anchor on a label line, runs
/// to its heading's close, and any other explicit anchor runs to the next heading or the text's end.
pub fn section_spans(readme: &str) -> (BTreeMap<String, Range<usize>>, Vec<&str>, Vec<&str>) {
    let parts = lines(readme);
    let found = marks(readme);
    let headings: Vec<(usize, u8)> = found
        .iter()
        .filter(|(_, _, level)| *level > 0)
        .map(|&(line, _, level)| (line, level))
        .collect();
    let starts: Vec<usize> = headings.iter().map(|&(line, _)| line).collect();
    let mut closes = vec![parts.len(); headings.len()];
    let mut pending: Vec<usize> = Vec::new();
    for (at, &(line, level)) in headings.iter().enumerate() {
        while let Some(&open) = pending.last()
            && headings[open].1 >= level
        {
            closes[open] = line;
            pending.pop();
        }
        pending.push(at);
    }
    let labels: Vec<usize> = starts
        .iter()
        .enumerate()
        .map(|(at, &line)| {
            let low = at.checked_sub(1).map_or(0, |before| starts[before] + 1);
            let mut first = line;
            while first > low && ANCHORS_ONLY.is_match(parts[first - 1]) {
                first -= 1;
            }
            first
        })
        .collect();
    let mut spans = BTreeMap::new();
    for (line, anchor, level) in found {
        let at = starts.partition_point(|&start| start < line);
        let end = if level > 0 || labels.get(at).is_some_and(|&label| label <= line) {
            closes[at]
        } else {
            starts.get(at).copied().unwrap_or(parts.len())
        };
        spans.entry(anchor).or_insert(line..end);
    }
    let mut ends: Vec<&str> = line_ends(readme)
        .into_iter()
        .map(|end| &readme[end])
        .collect();
    ends.push("");
    (spans, parts, ends)
}

/// `rested_digest` returns the lowercase hexadecimal digest a rehearsal records for a runbook. `data`
/// holds the runbook bytes, `sections` holds the README sections the runbook cites, and `sources` holds
/// the sources those sections cite, each as its path, its pairs of an anchor and a symbol, and its
/// file's hexadecimal digest.
///
/// When `sections` is empty, `rested_digest` returns SHA-256(`data`). Otherwise, it computes a base
/// digest by hashing the 32-byte digests of `data` and of each section in order, so bytes moved across
/// a part's boundary change it. When `sections` and `sources` are both nonempty, `rested_digest` hashes
/// the base digest followed by each source in input order. For each source, the hash includes the path,
/// then each anchor and symbol in pair order, with one NUL byte after every field, then the bytes its
/// digest names. A NUL byte inside a field adds the same byte to the hash as the NUL behind a field:
/// the path `a\0b\0x` with no pair and the path `a` with the pair (`b`, `x`) give one digest.
///
/// # Errors
///
/// When `sections` is nonempty, `rested_digest` returns a fault if a path, anchor, or symbol contains a
/// lone surrogate or a source digest fails hexadecimal decoding. `rested_digest` reports the first
/// error in source order.
pub fn rested_digest(
    data: &[u8],
    sections: &[Vec<u8>],
    sources: &[Source],
) -> Result<String, Refusal> {
    if sections.is_empty() {
        return Ok(python::hexdigest(data));
    }
    let mut parts = Sha256::new();
    for part in std::iter::once(data).chain(sections.iter().map(Vec::as_slice)) {
        parts.update(Sha256::digest(part));
    }
    let rested = parts.finalize();
    if sources.is_empty() {
        return Ok(python::hex(&rested));
    }
    let mut bound = Sha256::new();
    bound.update(rested);
    for (path, pairs, digest) in sources {
        let named =
            std::iter::once(path).chain(pairs.iter().flat_map(|(anchor, symbol)| [anchor, symbol]));
        for part in named {
            let Some(part) = part.to_str() else {
                return Err(Refusal::fault(text!(
                    "the source part ",
                    part.repr(),
                    " holds a lone surrogate"
                )));
            };
            bound.update(part.as_bytes());
            bound.update(b"\0");
        }
        bound.update(from_hex(digest)?);
    }
    Ok(python::hex(&bound.finalize()))
}

/// `from_hex` reads `digest` as pairs of hexadecimal digits of either case, skipping the ASCII spaces,
/// tabs, line feeds, U+000B, form feeds and carriage returns that stand ahead of a pair or at the end.
fn from_hex(digest: &Text) -> Result<Vec<u8>, Refusal> {
    let bytes = digest.as_bytes();
    let digit = |at: usize| {
        bytes
            .get(at)
            .and_then(|&byte| char::from(byte).to_digit(16))
            .and_then(|digit| u8::try_from(digit).ok())
    };
    let (mut read, mut at) = (Vec::with_capacity(bytes.len() / 2), 0);
    loop {
        while bytes
            .get(at)
            .is_some_and(|byte| b" \t\n\x0b\x0c\r".contains(byte))
        {
            at += 1;
        }
        if at == bytes.len() {
            return Ok(read);
        }
        let (Some(high), Some(low)) = (digit(at), digit(at + 1)) else {
            return Err(Refusal::fault(text!(
                "the source digest ",
                digest.repr(),
                " is no hexadecimal text of whole bytes"
            )));
        };
        read.push(high << 4 | low);
        at += 2;
    }
}

/// `unresolved` returns the reason a cited anchor failed to resolve: `absent` if `readme` is `None` or
/// passes [`sectioned`], and otherwise "resolve only while the README keeps the form its rules for
/// changing a runbook state", since [`cited_sections`] reports every cited named anchor as missing
/// for a README that [`sectioned`] refuses.
pub fn unresolved<'a>(readme: Option<&str>, absent: &'a str) -> &'a str {
    match readme {
        Some(readme) if !sectioned(readme) => UNFORMED,
        _ => absent,
    }
}

#[cfg(test)]
#[path = "sections_tests.rs"]
mod tests;
