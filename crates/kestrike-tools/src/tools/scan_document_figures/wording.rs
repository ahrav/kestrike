//! [`tells`] detects wording that reports a run. [`figure`] detects a number written in digits. Both take
//! text that [`bare`] returned.

use std::sync::LazyLock;

use regex::{Captures, Regex};

/// [`tells`] treats a match as a run report unless `has` or `have` immediately precedes it.
const PAST: &str = "took|was|were|had|gave|wrote|stood|ran|went|met|fell|rose|grew|came|got|saw";

/// [`tells`] treats a match as a run report when an optional colon and required whitespace separate the
/// verb from a digit, with zero or more intervening words from [`BETWEEN`]. [`tells`] rejects the match
/// if the `ahead` capture matches a [`PARTICIPLE`] word or the verb ends in `eed`, ignoring case.
const EITHER: &str = "[a-z]{2,}ed|read|held|kept|left|sent|made|lost|found|cost|spent";

const BETWEEN: &str =
    "a|an|the|some|about|only|up|to|within|for|at|in|by|after|over|under|more|than";

const PARTICIPLE: [&str; 23] = [
    "is", "are", "be", "been", "being", "has", "have", "a", "an", "the", "its", "each", "no",
    "not", "to", "can", "may", "must", "that", "and", "or", "of", "with",
];

/// [`tells`] treats each match as a run report.
const NAMED: &str = r"readings?|measured|percentile|median|as read|plan at most|on one (?:\w+ )?(?:drive|host|volume|disk|instance)";

static PAST_FORM: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(?i)(?:(?P<ahead>\w+)\s+)?\b(?:{PAST})\b")));

static EITHER_FORM: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?i)(?:(?P<ahead>\w+)[,;]?\s+)?\b(?P<verb>{EITHER}):?\s+(?:(?:{BETWEEN})\s+)*\d"
    ))
});

static NAMED_FORM: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"(?i)\b(?:{NAMED})\b")));

static CODE: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"``[^`].*?``|`[^`]*`|\]\([^)\s]*\)|<!--.*?-->|https?://\S+"));

static DATE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"\b\d{4}-\d{2}-\d{2}\b|\b(?:\d{1,2} )?(?:January|February|March|April|May|June|July|August|September|October|November|December)(?: \d{4})?\b",
    )
});

static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?:^|[^\w.,-]|[^\w][.,-])(?P<number>\d[\w.,]*)"));

/// [`figure`] skips ordinals and versions of three parts or more.
static APART: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"^(?:\d+(?:st|nd|rd|th)|\d+(?:\.\d+){2,})[.,]*$"));

static QUANTITY: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"(?i)\d[\d.,]*\s*(?:(?:ns|us|µs|ms|s|(?:nano|micro|milli)?seconds?|min|minutes?|hours?|percent|IOPS|[KMGT]i?B(?:/s| (?:a|per) second))\b|%)|\d[\d.,]*(?:\s+[^\s.;]+){0,4}?\s+(?:a|per) second\b|\d of (?:\d|a hundred\b|its\b|the\b|raw\b)|\d in (?:every )?(?:10{2,}\b|1(?:,0{3})+\b|a (?:hundred|thousand|million)\b)|\bpercentile\b|\bmedian\b",
    )
});

static AHEAD: LazyLock<Regex> = LazyLock::new(|| compiled(r"^\s*[~<>]?\s*\d[\w.,]*"));

pub(super) fn compiled(pattern: &str) -> Regex {
    Regex::new(pattern).expect("each pattern of this tool is a constant that its cases compile")
}

/// `bare` replaces each byte of a code span, link target, HTML comment, web address and date in `text`
/// with `X`. Byte offsets in the result are byte offsets in `text`.
pub fn bare(text: &str) -> String {
    let mut out = text.to_owned();
    for pattern in [&CODE, &DATE] {
        let read = std::mem::take(&mut out);
        let mut at = 0;
        for found in pattern.find_iter(&read) {
            out.push_str(&read[at..found.start()]);
            out.extend(std::iter::repeat_n('X', found.len()));
            at = found.end();
        }
        out.push_str(&read[at..]);
    }
    out
}

pub fn figure(bare: &str) -> bool {
    NUMBER
        .captures_iter(bare)
        .any(|found| !APART.is_match(&found["number"]))
}

/// When `figure(bare)` is true, a time, a rate, a share, or the whole word `percentile` or `median`
/// anywhere in `bare` qualifies as a quantity.
pub fn quantity(bare: &str) -> bool {
    figure(bare) && QUANTITY.is_match(bare)
}

pub fn opens(bare: &str) -> bool {
    AHEAD.find(bare).is_some_and(|found| figure(found.as_str()))
}

pub fn tells(bare: &str) -> bool {
    let ahead = |found: &Captures<'_>, words: &[&str]| {
        found
            .name("ahead")
            .is_some_and(|ahead| words.contains(&ahead.as_str().to_lowercase().as_str()))
    };
    NAMED_FORM.is_match(bare)
        || PAST_FORM
            .captures_iter(bare)
            .any(|found| !ahead(&found, &["has", "have"]))
        || EITHER_FORM.captures_iter(bare).any(|found| {
            !ahead(&found, &PARTICIPLE) && !found["verb"].to_lowercase().ends_with("eed")
        })
}

#[cfg(test)]
#[path = "wording_tests.rs"]
mod tests;
