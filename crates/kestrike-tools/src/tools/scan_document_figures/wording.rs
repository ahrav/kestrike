//! [`tells`] detects wording that reports a run. [`figure`] detects a number written in digits. Both take
//! text that [`bare`] and then [`plain`] returned.

use std::sync::LazyLock;

use regex::{Captures, Match, Regex};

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

/// The hyphen of a keyboard, the typographic one and the one that breaks no line, for a class of characters.
const HYPHENS: &str = r"\-\u{2010}\u{2011}";

/// What stands in the place of a comment in [`bare`]'s text. A page shows nothing there, and no name holds the sign, so it
/// ties no number to a word.
const HIDDEN: char = '\u{1}';

/// A whole that begins with a digit, to the end of its word.
const DIGITS: &str = r"\d[\w.,'’/\-\u{2010}\u{2011}]*";

/// A code span that holds a unit and nothing else.
static UNIT_SPAN: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(?i)^`(?P<unit>\s*(?:{UNIT}|\w+{PER})\s*)`$")));

static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?:^|[^\w.,-]|[^\w][.,-])(?P<number>\d[\w.,]*)"));

/// The form of an ordinal and of a version of three parts or more. [`apart`] reads it.
static APART: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"^(?:\d+(?:st|nd|rd|th)|\d+(?:\.\d+){2,})[.,]*$"));

/// A count with a point ahead of each group of three digits, as `1.234.567`.
static GROUPED: LazyLock<Regex> = LazyLock::new(|| compiled(r"^\d{1,3}(?:\.\d{3}){2,}[.,]*$"));

/// The last digit of a number ahead of `of` or `in`, and the whole of which the number is a share.
const LAST: &str = r"\d of (?:\d|a hundred\b|its\b|the\b|raw\b)|\d in (?:every )?(?:10{2,}\b|1(?:,0{3})+\b|a (?:hundred|thousand|million)\b)";

/// A number beside the unit that makes it a time, a rate or a share. A share is found by its [`LAST`] digit, so the
/// digits that end a name are found too, and [`aside`] says which of them are none.
static QUANTITY: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?i)\d[\d.,]*\s*(?:{UNIT})|\d[\d.,]*(?:\s+[^\s.;]+){{0,4}}?(?:\s+(?:a|per) second\b|{PER})|{LAST}",
    ))
});

/// A match of [`QUANTITY`] that is a share and no time or rate.
static LAST_FORM: LazyLock<Regex> = LazyLock::new(|| compiled(&format!("(?i)^(?:{LAST})$")));

/// The end of a text in digits that a hyphen, a slash, a point or a letter ties to a word ahead of them, as in
/// `SHA-256`, `slot/2`, `TLS1.3` and `P1`. The word begins with a letter, so `1e2` and `0x12` are numbers. One sign
/// stands between two parts of a name, so a dash of two hyphens ties nothing, and no more does a comma or a low line.
static TIED: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?:^|[^\w./{HYPHENS}])\p{{L}}[\p{{L}}\d]*(?:[./{HYPHENS}][\p{{L}}\d]+)*$"
    ))
});

/// The end of a text in a version of three parts or more behind the word that says so.
static RELEASED: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?i)\b(?:release|version)\s+\d+(?:\.\d+){2,}[.,]*$"));

/// The whole in digits behind a number.
static WHOLE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!("(?i)^ of (?P<whole>{DIGITS})")));

/// A number ahead of `of` or `in` and the whole of which it is a share. It begins where no word and no other number
/// stands ahead of it, so the digits that end a name, as in `SHA-256 of the file` or `slot/2 of the standby`, are none.
/// `whole` holds a whole that begins with a digit, with the letters behind it. Each blank can be more than one, since
/// [`plain`] leaves one for each sign of emphasis.
static SHARE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?i)(?:^|[^\w.,/{HYPHENS}])(?P<number>[\d.,_/{HYPHENS}]*\d|\d[\d.,]*e[+-]?\d+|0x[\da-f]+)\s+(?:of\s+(?:(?P<whole>{DIGITS})|a\s+hundred\b|(?P<words>its|the|raw)\b)|out\s+of\s+(?P<total>{DIGITS})|in\s+(?:every\s+)?(?:10{{0,2}}(?:[,\s]0{{3}})+\b|10{{2,}}\b|a\s+(?:hundred|thousand|million)\b))",
    ))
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

/// `bare` replaces each byte of a code span, link target, web address and date in `text` with `X`, and each of an HTML
/// comment with [`HIDDEN`]. Of a code span that holds a unit alone it replaces the two backticks, with spaces, so the unit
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
                let comment = found.as_str().starts_with("<!--");
                let mask = if comment { HIDDEN } else { 'X' };
                out.extend(std::iter::repeat_n(mask, found.len()));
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

/// `apart` is true for an ordinal, for a version and for an [`address`], which are no count. A number that is [`GROUPED`]
/// has the form of a version as well. It is a count where it is no address and no [`RELEASED`] version.
fn apart(plain: &str, number: &Match<'_>) -> bool {
    let text = number.as_str();
    APART.is_match(text)
        && (!GROUPED.is_match(text) || address(text) || RELEASED.is_match(&plain[..number.end()]))
}

/// `address` is true for four groups of 0 to 255 each, the form of a host's address.
fn address(number: &str) -> bool {
    let parts = number.trim_end_matches(['.', ',']).split('.');
    let parts: Vec<_> = parts.map(str::parse::<u8>).collect();
    parts.len() == 4 && parts.iter().all(Result::is_ok)
}

pub fn figure(plain: &str) -> bool {
    NUMBER.captures_iter(plain).any(|found| {
        found
            .name("number")
            .is_some_and(|number| !apart(plain, &number))
    })
}

/// `valued` is true where a [`STATISTIC`] word stands in `plain` beside a fraction, or beside a number that
/// has no unit and counts nothing. A [`LABEL`]'s number is neither.
fn valued(plain: &str) -> bool {
    STATISTIC.is_match(plain)
        && NUMBER.captures_iter(plain).any(|found| {
            let number = found.name("number").expect("each match holds the group");
            if apart(plain, &number) || LABEL.is_match(&plain[..number.start()]) {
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
    figure(plain) && (beside(plain) || share(plain) || valued(plain))
}

/// `beside` is true where a [`QUANTITY`] stands in `plain` that is a time or a rate, or a share that is not set [`aside`].
fn beside(plain: &str) -> bool {
    let mut at = 0;
    while let Some(found) = QUANTITY.find_at(plain, at) {
        let digit = found.as_str().chars().next().map_or(1, char::len_utf8);
        at = found.start() + digit;
        if !LAST_FORM.is_match(found.as_str()) || !aside(&plain[..at], &plain[at..]) {
            return true;
        }
    }
    false
}

/// `aside` is true for the digits at the end of `ahead` that are no share of the whole that `behind` begins with. There
/// are three reasons and no fourth: no whole in digits stands behind `of` and the digits are [`TIED`] to a word, the
/// whole is a [`name`], or the digits end a [`RELEASED`] version.
fn aside(ahead: &str, behind: &str) -> bool {
    let whole = WHOLE.captures(behind);
    whole.map_or_else(|| TIED.is_match(ahead), |found| name(&found["whole"]))
        || RELEASED.is_match(ahead)
}

/// `share` is true where a [`SHARE`] stands in `plain` that is not passed over. Ahead of a whole in digits the number is
/// a share whatever its form, unless the whole is a [`name`]. Ahead of the other wholes an ordinal and a version
/// ([`apart`]) are none, and another count in the sentence makes no share of them. The number of a [`LABEL`] is none ahead
/// of a whole in words.
fn share(plain: &str) -> bool {
    let mut at = 0;
    while let Some(found) = SHARE.captures_at(plain, at) {
        let number = found.name("number").expect("each match holds the group");
        let passed = match found.name("whole").or(found.name("total")) {
            Some(whole) => name(whole.as_str()),
            None => {
                let label = || LABEL.is_match(&plain[..number.start()]);
                apart(plain, &number) || found.name("words").is_some() && label()
            }
        };
        if !passed {
            return true;
        }
        at = number.end();
    }
    false
}

/// `name` is true for the two names that begin with a digit and are known to stand behind `of`. Every other word that
/// begins with a digit counts as a whole, `10M` and `5PB` among them, so a form that this rule does not know is refused
/// and not passed over.
fn name(whole: &str) -> bool {
    matches!(whole.trim_end_matches(['.', ',']), "2FA" | "3DES")
}

/// `opens` is true for a cell that begins with a number. The cell of a version is passed over, also where its form is a
/// [`GROUPED`] count's.
pub fn opens(plain: &str) -> bool {
    AHEAD.find(plain).is_some_and(|found| {
        NUMBER
            .captures_iter(found.as_str())
            .any(|found| !APART.is_match(&found["number"]))
    })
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
