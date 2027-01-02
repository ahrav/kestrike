//! [`tells`] detects wording that reports a run. [`figure`] detects a number written in digits. Both take
//! text that [`bare`] and then [`plain`] returned.

use std::sync::LazyLock;

use regex::{Captures, Regex};

/// [`tells`] treats a match as a run report unless `has` or `have` immediately precedes it.
const PAST: &str = "took|was|were|had|gave|wrote|stood|ran|went|met|fell|rose|grew|came|got|saw";

/// [`tells`] treats a match as a run report when an optional colon and required whitespace separate the
/// verb from a digit, with zero or more intervening words from [`BETWEEN`]. [`tells`] rejects the match
/// if the `ahead` capture matches a [`PARTICIPLE`] word or the verb ends in `eed`, ignoring case.
const EITHER: &str = "[a-z]{2,}ed|read|held|kept|left|sent|made|lost|found|cost|spent";

const BETWEEN: &str =
    "a|an|the|some|about|only|up|to|within|for|at|in|by|after|over|under|more|than|from";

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
        r"\b\d{4}-\d{2}-\d{2}\b|\b(?:\d{1,2} )?(?:January|February|March|April|May|June|July|August|September|October|November|December)(?: \d{1,2}(?:st|nd|rd|th)?(?:,? \d{4})?\b| \d{4})?\b",
    )
});

const UNIT: &str = r"(?:ns|us|µs|ms|s|(?:nano|micro|milli)?seconds?|min|minutes?|hours?|percent|IOPS|[KMGT]i?B(?:/s| (?:a|per) second))\b|%";

const PER: &str = r"/(?:s|sec|second|min|minute|h|hour)\b";

/// A code span that holds a unit and nothing else.
static UNIT_SPAN: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(?i)^`(?P<unit>\s*(?:{UNIT}|\w+{PER})\s*)`$")));

static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?:^|[^\w.,-]|[^\w][.,-])(?P<number>\d[\w.,]*)"));

/// [`figure`] skips ordinals and versions of three parts or more.
static APART: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"^(?:\d+(?:st|nd|rd|th)|\d+(?:\.\d+){2,})[.,]*$"));

/// A number beside the unit that makes it a time, a rate or a share.
static QUANTITY: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?i)\d[\d.,]*\s*(?:{UNIT})|\d[\d.,]*(?:\s+[^\s.;]+){{0,4}}?(?:\s+(?:a|per) second\b|{PER})|\d of (?:\d|a hundred\b|its\b|the\b|raw\b)|\d in (?:every )?(?:10{{2,}}\b|1(?:,0{{3}})+\b|a (?:hundred|thousand|million)\b)",
    ))
});

/// The last digit of a number ahead of `of` or `in`, and the whole of which the number is a share. The joins take more than
/// one blank, since [`plain`] leaves one for each sign of emphasis, and a blank groups the zeros of a whole as a comma does.
const SPACED: &str = r"\d\s+of\s+(?:\d|a\s+hundred\b|its\b|the\b|raw\b)|\d\s+in\s+(?:every\s+)?(?:10{2,}\b|1(?:,0{3})+\b|10{0,2}(?:\s0{3})+\b|a\s+(?:hundred|thousand|million)\b)";

/// A share that [`QUANTITY`] misses, for a sign of emphasis at it or for a whole that a blank groups.
static SPACED_SHARE: LazyLock<Regex> = LazyLock::new(|| compiled(&format!("(?i){SPACED}")));

/// A whole match that is a share. A longer one is a time or a rate.
static SHARE: LazyLock<Regex> = LazyLock::new(|| compiled(&format!("(?i)^(?:{SPACED})$")));

/// A whole in digits behind a number.
static COUNTED: LazyLock<Regex> = LazyLock::new(|| compiled(r"(?i)^\s+of\s+\d"));

/// The end of a text in digits that a hyphen, a slash, a point or a letter ties to the `word` ahead of them, as in `SHA-256`,
/// `slot/2`, `TLS1.3` and `P1`. One sign stands between two parts of a name.
static TIED: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"(?:^|[^\w./\-\u{2010}\u{2011}])(?P<word>[\p{L}\d]+)(?:[./\-\u{2010}\u{2011}][\p{L}\d]+)*$",
    )
});

/// A word that makes a time, a rate or a share of a number that stands with no unit. [`valued`] reads the
/// numbers.
static STATISTIC: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?i)\b(?:percentile|median|ratio|fraction|(?:hit|miss) rate)\b"));

/// The end of a text whose next number counts a place in a document or names a version. Behind the plural
/// of a label the numbers of one list count alike.
static LABEL: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"(?i)\b(?:version|row|step|line|section|part|case|table|page)(?:s? +|s +(?:\d[\w.,]* +(?:(?:and|or|to) +)?)+)$",
    )
});

/// The rest of a fraction, then the word behind the number.
static BEHIND: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"^(?P<fraction>/\d[\d.,]*)?(?: +(?P<word>[A-Za-z]\w*))?"));

/// The end of a column's head that states the unit of its cells as a size.
static SIZED: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?i)(?:[(,]|\bin)\s*(?:[KMGT]i?B|bytes?)\s*\)?\s*$"));

/// The words behind a number that name no unit and no counted thing.
const FOLLOWING: [&str; 36] = [
    "in", "on", "at", "of", "for", "with", "and", "or", "to", "against", "where", "when", "while",
    "under", "over", "by", "as", "from", "but", "than", "times", "there", "here", "per", "ahead",
    "behind", "during", "after", "before", "until", "since", "across", "without", "within",
    "between", "if",
];

static AHEAD: LazyLock<Regex> = LazyLock::new(|| compiled(r"^\s*[~<>]?\s*\d[\w.,]*"));

/// Signs of emphasis with a letter or a digit on both sides belong to a name.
static EMPHASIS: LazyLock<Regex> = LazyLock::new(|| compiled(r"[*_]+"));

pub(super) fn compiled(pattern: &str) -> Regex {
    Regex::new(pattern).expect("each pattern of this tool is a constant that its cases compile")
}

/// `bare` replaces each byte of a code span, link target, HTML comment, web address and date in `text`
/// with `X`. Of a code span that holds a unit alone it replaces the two backticks, with spaces, so the unit
/// stays beside its number. Byte offsets in the result are byte offsets in `text`.
pub fn bare(text: &str) -> String {
    let mut out = text.to_owned();
    for pattern in [&CODE, &DATE] {
        let read = std::mem::take(&mut out);
        let mut at = 0;
        for found in pattern.find_iter(&read) {
            out.push_str(&read[at..found.start()]);
            if let Some(span) = UNIT_SPAN.captures(found.as_str()) {
                out.push_str(&format!(" {} ", &span["unit"]));
            } else {
                out.extend(std::iter::repeat_n('X', found.len()));
            }
            at = found.end();
        }
        out.push_str(&read[at..]);
    }
    out
}

/// `comments` returns each HTML comment of the line `text` that stands in no code span.
pub fn comments(text: &str) -> impl Iterator<Item = &str> {
    let found = CODE.find_iter(text).map(|found| found.as_str());
    found.filter(|found| found.starts_with("<!--"))
}

/// `plain` replaces each sign of emphasis in `bare` with a space.
pub fn plain(bare: &str) -> String {
    let named = |sign: Option<char>| sign.is_some_and(char::is_alphanumeric);
    let mut out = bare.to_owned();
    for signs in EMPHASIS.find_iter(bare) {
        let (ahead, behind) = (&bare[..signs.start()], &bare[signs.end()..]);
        if !(named(ahead.chars().next_back()) && named(behind.chars().next())) {
            out.replace_range(signs.range(), &" ".repeat(signs.len()));
        }
    }
    out
}

pub fn figure(plain: &str) -> bool {
    NUMBER
        .captures_iter(plain)
        .any(|found| !APART.is_match(&found["number"]))
}

/// `valued` is true where a [`STATISTIC`] word stands in `plain` beside a fraction, or beside a number that
/// has no unit and counts nothing. A [`LABEL`]'s number is neither.
fn valued(plain: &str) -> bool {
    STATISTIC.is_match(plain)
        && NUMBER.captures_iter(plain).any(|found| {
            let number = found.name("number").expect("each match holds the group");
            if APART.is_match(number.as_str()) || LABEL.is_match(&plain[..number.start()]) {
                return false;
            }
            BEHIND
                .captures(&plain[number.end()..])
                .is_none_or(|behind| {
                    let word = behind.name("word").map(|word| word.as_str().to_lowercase());
                    behind.name("fraction").is_some()
                        || word.is_none_or(|word| FOLLOWING.contains(&word.as_str()))
                })
        })
}

/// `quantity` is true for a number in digits that is a time, a rate or a share: by the unit beside it, or
/// by a word such as `percentile` or `ratio` in the text where the number has no unit.
pub fn quantity(plain: &str) -> bool {
    figure(plain) && (beside(&QUANTITY, plain) || beside(&SPACED_SHARE, plain) || valued(plain))
}

/// `beside` is true where `pattern` finds a time or a rate in `plain`, or a share whose number is not [`named`].
fn beside(pattern: &Regex, plain: &str) -> bool {
    let mut at = 0;
    while let Some(found) = pattern.find_at(plain, at) {
        let digit = found.as_str().chars().next().map_or(1, char::len_utf8);
        at = found.start() + digit;
        if !SHARE.is_match(found.as_str()) || !named(&plain[..at], &plain[at..]) {
            return true;
        }
    }
    false
}

/// `named` is true for the digits at the end of `ahead` that are [`TIED`] to a word and have no whole in digits `behind` an
/// `of`: they end a name and count nothing. A word begins with a letter, so `1e2-3` is a number, and the `X` that [`bare`]
/// writes over a text is none.
fn named(ahead: &str, behind: &str) -> bool {
    let word = TIED.captures(ahead);
    let word = word.as_ref().map_or("", |found| &found["word"]);
    !COUNTED.is_match(behind)
        && word
            .trim_start_matches('X')
            .starts_with(char::is_alphabetic)
}

pub fn opens(plain: &str) -> bool {
    AHEAD
        .find(plain)
        .is_some_and(|found| figure(found.as_str()))
}

/// `sized` is true for the head of a column whose cells are sizes.
pub fn sized(plain: &str) -> bool {
    SIZED.is_match(plain)
}

pub fn tells(plain: &str) -> bool {
    let ahead = |found: &Captures<'_>, words: &[&str]| {
        found
            .name("ahead")
            .is_some_and(|ahead| words.contains(&ahead.as_str().to_lowercase().as_str()))
    };
    NAMED_FORM.is_match(plain)
        || PAST_FORM
            .captures_iter(plain)
            .any(|found| !ahead(&found, &["has", "have"]))
        || EITHER_FORM.captures_iter(plain).any(|found| {
            !ahead(&found, &PARTICIPLE) && !found["verb"].to_lowercase().ends_with("eed")
        })
}

#[cfg(test)]
#[path = "wording_tests.rs"]
mod tests;
