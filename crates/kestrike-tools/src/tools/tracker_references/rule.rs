//! The rule of the tool `tracker-references`: which text names a tracker item or a code review.
//!
//! [`found`] reads one file's bytes line by line and returns each line that holds a reference with
//! the fragments that make it one. A reference is `#` before a number, a number behind a tracker
//! word, the word `blotter` before a tracker word, `owner/repository#N`, a link to an issue or a
//! pull request, and a member named `issue` or `pull_request` that holds a number. A reference
//! split over two adjacent lines is reported at its second line.
//!
//! [`passes`] lists the uses of `#` before a number that are no reference. [`exempt`] names the
//! paths the rule leaves unread, [`known`] the paths whose `issue` member passes, and [`listing`]
//! the recorded disassembly whose `#` tokens pass.

use std::sync::LazyLock;

use regex::Regex;

/// Git reads a file as binary where a NUL byte stands in its first 8,000 bytes; [`found`] skips
/// such a file.
const SNIFFED: usize = 8000;

/// The bytes of a line that [`passes`] reads on either side of a token.
const NEAR: usize = 120;

/// The directories the rule leaves unread beside the tree's own frozen list: the chaos tree and
/// the chaos tools' recorded cases, which a chaos receipt binds by digest.
const HELD: [&str; 3] = [
    "chaos/",
    "crates/kestrike-tools/tests/chaos_recorded/",
    "crates/kestrike-tools/tests/chaos_contract_streams/",
];

/// The campaign supervisor's known-findings rows and their example, whose `issue` member a
/// frozen chaos judge reads from the sweep status.
const KNOWN: [&str; 5] = [
    "crates/campaign-supervisor/src/campaign/known.rs",
    "crates/campaign-supervisor/src/campaign/known_tests.rs",
    "crates/campaign-supervisor/src/campaign/seeds.rs",
    "crates/campaign-supervisor/src/campaign/seeds_tests.rs",
    "crates/campaign-supervisor/README.md",
];

/// The AArch64 mnemonics whose operand list may hold an immediate.
const MNEMONICS: &str = "adds?|subs?|cmp|cmn|ccmp|ccmn|ands?|orr|orn|eor|eon|bics?|tst|movk?|movz|movn|mvn|\
    lsl|lsr|asr|ror|ldr[bh]?|ldrs[bhw]|ldur[bh]?|ldp|str[bh]?|stur[bh]?|stp|ext|shl|ushr|sshr|usra|ssra|\
    sli|sri|ushll2?|sshll2?|shrn2?|rshrn2?|uxtl2?|ubfx|sbfx|ubfiz|sbfiz|bfi|bfxil|extr|tbz|tbnz|prfm|\
    dup|ins|umov|smov|movi|mvni|sqshl|uqshl|sqshrn2?|uqshrn2?|csel|csinc|cset|fmov|scvtf|ucvtf|\
    fcvtzs|fcvtzu|adrp?|rev|sha1c|sha1p|sha1m|xar|ld1r?|st1";

/// A register, a template operand or a register list in braces, an immediate or a bracketed
/// memory operand.
const OPERAND: &str = r"(?:[xwvqdsbh][0-9]{1,2}(?:\.[0-9]{0,2}[bhsdq](?:\[[0-9]+\])?)?|sp|wsp|xzr|wzr|lr|\{+[^{}]*\}+(?:\.[0-9]{0,2}[bhsdq])?|#-?(?:0x)?[0-9a-f]+|\[[^\]]*\]!?)";

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|error| panic!("{pattern}: {error}"))
}

/// A line that matches none of these holds no reference of its own.
static CANDIDATE: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    let pattern =
        r"(?i-u)#[0-9]|issue|pull|prs?\b|ticket|merge request|blotter|github\.com|reports?\s*$";
    regex::bytes::Regex::new(pattern).unwrap_or_else(|error| panic!("{pattern}: {error}"))
});
static BARE: LazyLock<Regex> = LazyLock::new(|| regex("#[0-9]+"));
static WORDED: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)\b(?:issues?|pull[ -]?requests?|prs?|tickets?|merge requests?)(?:\s*#|\s+)[0-9]+\b")
});
static BLOTTER: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)\bblotter\s+(?:issues?|pull[ -]?requests?|prs?)\b"));
static REPOSITORY: LazyLock<Regex> =
    LazyLock::new(|| regex(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+\b"));
static LINK: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)github\.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/(?:issues|pulls?)/[0-9]+")
});
static MEMBER: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)\b(issue|pull_request)\\*"?\s*[:=]\s*\\*"?#?[0-9]+"#));

static WORD_TAIL: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)\b(issues?|pull[ -]?requests?|pull|prs?|tickets?|merge requests?)[\s\\]*$")
});
static MEMBER_TAIL: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)\b(issue|pull_request)\\*"?\s*[:=]\s*$"#));
static REPORT_TAIL: LazyLock<Regex> = LazyLock::new(|| regex(r"\bReports?\s*$"));
static WORD_HEAD: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)^[\s/!*#]*((requests?\s+)?#?([0-9]+))\b"));
static MEMBER_HEAD: LazyLock<Regex> = LazyLock::new(|| regex(r#"^\s*\\*"?(#?[0-9]+)"#));
static LEADERS: LazyLock<Regex> = LazyLock::new(|| regex(r"^[\s/!*]*$"));
static DATE: LazyLock<Regex> = LazyLock::new(|| regex(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}\b"));

static REPORT: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\bReports?\s+(?:#[0-9]{1,2}\s+(?:and|or)\s+)?$"));
static NAMED: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(?:PKCS|element)\s+$"));
static COUNTED: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?:\\[nt]|\b)(?:DMB|DSB|ISB|PASS|FAIL)\s+$"));
static BUILD: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s+SMP\b"));
static FRAME_START: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?:^|["'`]|\\[nt])\s*$"#));
static FRAME: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"^\s+(?:0x[0-9a-f]+\s+in\s+|\{closure|<|[A-Za-z_][A-Za-z0-9_]*::|[A-Za-z][A-Za-z0-9]*_[A-Za-z0-9_]*\s*(?:$|\\?["'`(]|\\n)|(?:NEW|REDUCE|INITED|pulse|DONE)\b)"#,
    )
});
static MEMORY: LazyLock<Regex> = LazyLock::new(|| regex(r"\[[^\[\]]*,\s*$"));
static MEMORY_END: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*\]"));
static SHIFT: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i),\s*(?:lsl|lsr|asr|ror|msl)\s+$"));
static TRAP: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)(?:^|[\s"'`;(]|\\[nt])(?:svc|brk|hlt|udf|hvc|smc)\s+$"#));
static STATE: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)(?:^|[\s"'`;(]|\\[nt])msr\s+[a-z][a-z0-9_]*\s*,\s*$"#));
static INSTRUCTION: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"(?i)(?:^|[\s"'`;(]|\\[nt])(?:{MNEMONICS})\s+(?:{OPERAND}\s*,\s*)+$"#
    ))
});
static COLOUR: LazyLock<Regex> = LazyLock::new(|| regex(r#"["':=]\s*$"#));
static LISTING: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^crates/kestrike-tools/(?:src|tests)/scan_tag_compare/[A-Za-z0-9_]+_recorded\.json$")
});

/// `exempt` holds for a path under one of [`HELD`], for an entry of `frozen` that names the path,
/// and for a path under an entry of `frozen` that ends in `/`.
pub fn exempt(path: &[u8], frozen: &[Vec<u8>]) -> bool {
    HELD.iter().any(|held| path.starts_with(held.as_bytes()))
        || frozen.iter().any(|entry| match entry.last() {
            Some(b'/') => path.starts_with(entry),
            _ => path == entry.as_slice(),
        })
}

/// `known` holds for a path whose `issue` member passes.
pub fn known(path: &[u8]) -> bool {
    KNOWN.iter().any(|known| path == known.as_bytes())
}

/// `listing` holds for a recorded disassembly, whose operands and branch targets hold `#` before
/// a number in forms no instruction context marks, so every such token of the file passes.
pub fn listing(path: &[u8]) -> bool {
    std::str::from_utf8(path).is_ok_and(|path| LISTING.is_match(path))
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// `tail` cuts `text` to its last `NEAR` bytes at a character boundary.
fn tail(text: &str) -> &str {
    let mut at = text.len().saturating_sub(NEAR);
    while !text.is_char_boundary(at) {
        at += 1;
    }
    &text[at..]
}

/// `head` cuts `text` to its first `NEAR` bytes at a character boundary.
fn head(text: &str) -> &str {
    let mut at = text.len().min(NEAR);
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    &text[..at]
}

/// `passes` holds where the `#` and `digits` between `before` and `after` are no reference: a
/// protocol message (`Report #1`, also behind a line that ends in `Report`), a standard's name
/// (`PKCS #8`), a sequence element, a kernel build count (`#1 SMP`), a barrier option or a
/// checker's count (`DMB #0`, `PASS #0`), a stack frame or fuzzer log line, and an AArch64
/// immediate in a memory operand, behind a shift, behind a trap mnemonic, behind `msr` and its
/// field, or in the operand list of one of [`MNEMONICS`].
fn passes(before: &str, after: &str, digits: &str, wrapped_report: bool) -> bool {
    let (before, after) = (tail(before), head(after));
    let short = digits.len() <= 2;
    (short && REPORT.is_match(before))
        || (short && wrapped_report && LEADERS.is_match(before))
        || NAMED.is_match(before)
        || BUILD.is_match(after)
        || (short && COUNTED.is_match(before))
        || (FRAME_START.is_match(before) && FRAME.is_match(after))
        || (MEMORY.is_match(before) && MEMORY_END.is_match(after))
        || SHIFT.is_match(before)
        || TRAP.is_match(before)
        || STATE.is_match(before)
        || INSTRUCTION.is_match(before)
}

/// `bare` appends each `#N` of `line` that is a reference. A token starts behind a character that
/// is no word character and none of `&`, `$`, `#` and `/`, or behind an escaped tab or line feed;
/// `&amp;` in front of it makes it a character reference. It ends in front of a character that is
/// no word character, and a single lowercase letter behind three digits or more counts as part of
/// it. A version or an address (`#10.0.1.5`) and the tail of a character reference in front of
/// text (`#91;x`) are no token.
fn bare(path: &[u8], line: &str, wrapped_report: bool, found: &mut Vec<String>) {
    if listing(path) {
        return;
    }
    let svg = path.ends_with(b".svg");
    for token in BARE.find_iter(line) {
        let (before, mut after) = (&line[..token.start()], &line[token.end()..]);
        let escaped = before.ends_with("\\n") || before.ends_with("\\t");
        let previous = before.chars().next_back();
        if !escaped
            && (previous.is_some_and(|c| is_word(c) || "&$#/".contains(c))
                || before.ends_with("&amp;"))
        {
            continue;
        }
        if svg && COLOUR.is_match(before) {
            continue;
        }
        let digits = &token.as_str()[1..];
        let mut next = after.chars();
        let (first, second) = (next.next(), next.next());
        let mut text = token.as_str().to_owned();
        match first {
            Some('.') if second.is_some_and(|c| c.is_ascii_digit()) => continue,
            Some(';') if second.is_some_and(is_word) => continue,
            Some(letter) if is_word(letter) => {
                let labelled = letter.is_ascii_lowercase()
                    && !second.is_some_and(is_word)
                    && digits.len() >= 3
                    && !digits.starts_with('0')
                    && !previous.is_some_and(|c| c == ':' || c == '{');
                if !labelled {
                    continue;
                }
                text.push(letter);
                after = &after[letter.len_utf8()..];
            }
            _ => {}
        }
        if !passes(before, after, digits, wrapped_report) {
            found.push(text);
        }
    }
}

/// What the end of one line holds for the start of the next.
#[derive(Default)]
struct Tail {
    /// A tracker word that ends the line.
    word: Option<String>,
    /// A member name of [`MEMBER`] and its separator that end the line.
    member: Option<String>,
    /// `Report` or `Reports` ends the line.
    report: bool,
}

fn ending(line: &str) -> Tail {
    let cut = tail(line);
    Tail {
        word: WORD_TAIL.captures(cut).map(|found| found[1].to_owned()),
        member: MEMBER_TAIL
            .captures(cut)
            .map(|found| found[1].to_ascii_lowercase()),
        report: REPORT_TAIL.is_match(cut),
    }
}

/// `split` appends the reference that `last`'s end and the start of `line` make: a tracker word
/// and a number, or a member name and a number. A bare `pull` takes `request` at the line's
/// start, and a number that opens a list item (`2.`, `2)`) or a date makes no reference.
fn split(path: &[u8], last: &Tail, line: &str, found: &mut Vec<String>) {
    if let Some(word) = &last.word
        && let Some(start) = WORD_HEAD.captures(line)
    {
        let whole = start.get(0).map_or(line.len(), |m| m.end());
        let rest = &line[whole..];
        let number_at = start.get(3).map_or(0, |m| m.start());
        let marker = (rest.starts_with('.') || rest.starts_with(')'))
            && rest[1..].chars().next().is_none_or(char::is_whitespace);
        let lone_pull = word.eq_ignore_ascii_case("pull") && start.get(2).is_none();
        if !marker && !lone_pull && !DATE.is_match(&line[number_at..]) {
            found.push(format!("{word} {}", &start[1]));
        }
    }
    if let Some(member) = &last.member
        && !(member == "issue" && known(path))
        && let Some(start) = MEMBER_HEAD.captures(line)
    {
        found.push(format!("{member}: {}", &start[1]));
    }
}

/// `references` returns the fragments of `line` that are references, with `last` the end of the
/// line in front of it in the same file.
fn references(path: &[u8], last: &Tail, line: &str) -> Vec<String> {
    let mut found = Vec::new();
    bare(path, line, last.report, &mut found);
    found.extend(WORDED.find_iter(line).map(|m| m.as_str().to_owned()));
    found.extend(BLOTTER.find_iter(line).map(|m| m.as_str().to_owned()));
    for token in REPOSITORY.find_iter(line) {
        let previous = line[..token.start()].chars().next_back();
        let mut next = line[token.end()..].chars();
        let version = next.next() == Some('.') && next.next().is_some_and(|c| c.is_ascii_digit());
        if !previous.is_some_and(|c| is_word(c) || "/.-".contains(c)) && !version {
            found.push(token.as_str().to_owned());
        }
    }
    found.extend(LINK.find_iter(line).map(|m| m.as_str().to_owned()));
    for member in MEMBER.captures_iter(line) {
        if !(member[1].eq_ignore_ascii_case("issue") && known(path)) {
            found.push(member[0].to_owned());
        }
    }
    split(path, last, line, &mut found);
    found
}

/// `found` returns, for each line of `bytes` that holds a reference, its number from 1 and its
/// fragments. A file with a NUL byte in its first 8,000 bytes has none. A line is read as UTF-8
/// with each other byte as U+FFFD, and a carriage return in front of the line's end is no part of
/// it.
pub fn found(path: &[u8], bytes: &[u8]) -> Vec<(usize, Vec<String>)> {
    if bytes[..bytes.len().min(SNIFFED)].contains(&0) {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut last = Tail::default();
    for (at, raw) in bytes.split(|&byte| byte == b'\n').enumerate() {
        let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
        let carried = last.word.is_some() || last.member.is_some() || last.report;
        if !carried && !CANDIDATE.is_match(raw) {
            last = Tail::default();
            continue;
        }
        let line = String::from_utf8_lossy(raw);
        let fragments = references(path, &last, &line);
        if !fragments.is_empty() {
            lines.push((at + 1, fragments));
        }
        last = ending(&line);
    }
    lines
}

#[cfg(test)]
#[path = "rule_tests.rs"]
mod tests;
