//! The rule of the tool `tracker-references`: which text names a tracker item or a code review.
//!
//! [`found`] reads one file's bytes and returns each line that holds a reference with
//! the fragments that make it one. A reference is `#` before a number; a number behind the word
//! issue, ticket, pull request, PR or merge request, with white space, `#` or, for every word but
//! issue, a colon between them; the word `blotter` before issue, pull request or PR;
//! `owner/name#N`, and the project's own repositories by their bare names; a link to an issue or a
//! pull request; and a member named `issue` or `pull_request` whose value starts with a number. A
//! reference split over two adjacent lines is reported at its second line.
//!
//! [`bare`] states where a `#` before a number opens a token at all, and [`passes`] lists the
//! tokens that are no reference by what stands around them. [`exempt`] names the
//! paths the rule leaves unread, [`known`] the paths whose `issue` member passes, and [`listing`]
//! the recorded disassembly whose `#` tokens pass.
//!
//! [`found`] reads a line only where a seed of [`seeds`](super::seeds) stands in it or the line in
//! front of it ends in a piece of a reference, and [`references`] runs the patterns that read a
//! whole line only over the line's seeded stretches. Each match of such a pattern stands inside
//! one of those stretches, so a line that is read gives the fragments the patterns return over
//! the whole of it.

use std::ffi::OsStr;
use std::ops::Range;
use std::os::unix::ffi::OsStrExt;
use std::sync::LazyLock;

use regex::Regex;

use super::seeds::{Lines, stretches};
use crate::chaos_contract::values::under;
use crate::text::Text;

/// Git reads a file as binary where a NUL byte stands in its first 8,000 bytes; [`found`] skips
/// such a file.
pub const SNIFFED: usize = 8000;

/// The bytes of a line that [`passes`] reads on either side of a token.
const NEAR: usize = 120;

/// The paths the rule leaves unread beside the tree's own frozen list: the chaos contract's
/// readiness claim, ledger, receipts, run evidence and judges' cases, and the chaos tools' two
/// directories of recorded cases. `docs/agents/comments.md`, "Tracker references", gives the
/// reason for each. An entry that ends in a slash covers every path below it; any other entry
/// covers that one path.
const HELD: [&str; 7] = [
    "chaos/READINESS.md",
    "chaos/ledger.json",
    "chaos/receipts/",
    "chaos/runs/",
    "chaos/tests/",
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

/// AArch64 mnemonics that are also English words. An immediate passes behind two operands of
/// one, as in `add x0, x1, #4`.
const WORDY: &str = "adds?|subs?|ands?";

/// The other AArch64 mnemonics whose operand list may hold an immediate. The list names the
/// instructions the tree uses and their families; an instruction outside it is written in a listing
/// file or reworded.
const MNEMONICS: &str = "cmp|cmn|ccmp|ccmn|orr|orn|eor|eon|bics?|tst|movk?|movz|movn|mvn|\
    lsl|lsr|asr|ror|ldr[bh]?|ldrs[bhw]|ldur[bh]?|ldp|str[bh]?|stur[bh]?|stp|ext|shl|ushr|sshr|usra|ssra|\
    urshr|srshr|ursra|srsra|sli|sri|ushll2?|sshll2?|shrn2?|rshrn2?|uxtl2?|ubfx|sbfx|ubfiz|sbfiz|ubfm|\
    sbfm|bfm|bfi|bfxil|extr|tbz|tbnz|prfm|dup|ins|umov|smov|movi|mvni|sqshlu?|uqshl|sqshrn2?|uqshrn2?|\
    sqrshrn2?|uqrshrn2?|sqshrun2?|sqrshrun2?|csel|csinc|cset|fmov|scvtf|ucvtf|fcvtzs|fcvtzu|adrp?|rev|\
    sha1c|sha1p|sha1m|xar|ld[1-4]r?|st[1-4]|cm(?:eq|ge|gt|le|lt|hi|hs|tst)|fcm(?:eq|ge|gt|le|lt)|fcmp";

/// A register, a template operand or a register list in braces, an immediate or a bracketed
/// memory operand.
const OPERAND: &str = r"(?:[xwvqdsbh][0-9]{1,2}(?:\.[0-9]{0,2}[bhsdq](?:\[[0-9]+\])?)?|sp|wsp|xzr|wzr|lr|\{+[^{}]*\}+(?:\.[0-9]{0,2}[bhsdq])?|#-?(?:0x)?[0-9a-f]+|\[[^\]]*\]!?)";

/// Where an instruction may start: at the line's start behind comment leaders, behind a quote, a
/// backquote or a semicolon, behind an escaped tab or line feed, and behind the address column of a
/// disassembly.
const STARTS: &str = r#"(?:^[\s/!*>]*|["'`;]\s*|\\[nt]\s*|[0-9a-f]{2,}:(?:\s|\\t)*)"#;

/// A number, or a number of three digits or more with one lowercase letter behind it, which the
/// tracker's labels of one work's parts take.
const NUMBER: &str = "(?:[1-9][0-9]{2,}(?-i:[a-z])|[0-9]+)";

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|error| panic!("{pattern}: {error}"))
}

static BARE: LazyLock<Regex> = LazyLock::new(|| regex("#[0-9]+"));
static WORDED: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"(?i)(?:\b|\\[nt])((?:issues?|pull[ -]?requests?|prs?|tickets?|merge requests?)(?:\s*#|\s+){NUMBER})\b"
    ))
});
/// A tracker word other than `issue`, a colon and a number. `issue:` is a member, which [`MEMBER`]
/// reads.
static COLONED: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"(?i)(?:\b|\\[nt])((?:pull[ -]?requests?|prs?|tickets?|merge requests?)\s*:\s*#?{NUMBER})\b"
    ))
});
static BLOTTER: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)(?:\b|\\[nt])(blotter\s+(?:issues?|pull[ -]?requests?|prs?))\b"));
static REPOSITORY: LazyLock<Regex> =
    LazyLock::new(|| regex(&format!(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#{NUMBER}\b")));
/// The project's repositories by their bare names, joined to a number.
static PROJECT: LazyLock<Regex> =
    LazyLock::new(|| regex(&format!(r"(?i)\b(?:kestrike|blotter)#{NUMBER}\b")));
static LINK: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)github\.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/(?:issues|pulls?)/[0-9]+")
});
static MEMBER: LazyLock<Regex> = LazyLock::new(|| {
    regex(r#"(?i)(?:\b|\\[nt])((issue|pull_request)\\*"?\s*[:=]\s*\\*"?#?[0-9]+)"#)
});

static WORD_TAIL: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?i)(?:\b|\\[nt])(issues?|pull[ -]?requests?|pull|prs?|tickets?|merge requests?)(\s*:)?[\s\\]*$",
    )
});
static MEMBER_TAIL: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)(?:\b|\\[nt])(issue|pull_request)\\*"?\s*([:=]?)\s*$"#));
static WORD_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"(?i)^[\s/!*#>\\]*(:\s*)?((requests?\s+)?#?({NUMBER}))\b"
    ))
});
static MEMBER_HEAD: LazyLock<Regex> = LazyLock::new(|| regex(r#"^\s*([:=]?)\s*\\*"?(#?[0-9]+)"#));
static DATE: LazyLock<Regex> = LazyLock::new(|| regex(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}\b"));

static REPORT: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\bReports?\s+(?:#[0-9]{1,2}\s+(?:and|or)\s+)?$"));
static REPORT_WORD: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\bReports?(?:\s+#[0-9]{1,2}\s+(?:and|or))?\s*$"));
static REPORT_BARE: LazyLock<Regex> = LazyLock::new(|| regex(r"\bReports?\s*$"));
/// A first number and its conjunction at a line's start, behind a line that ends in `Report`.
static PAIRED: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^[\s/!*>]*(?:#\s+)?#[0-9]{1,2}\s+(?:and|or)\s+$"));
static REPORT_NUMBER: LazyLock<Regex> = LazyLock::new(|| regex(r"\bReports?\s+#[0-9]{1,2}\s*$"));
/// What may stand in front of a token at a line's start: white space, comment and quote leaders,
/// and a `#` of a comment behind a space.
static LEADERS: LazyLock<Regex> = LazyLock::new(|| regex(r"^[\s/!*>]*(?:#\s+)?$"));
static JOINED: LazyLock<Regex> = LazyLock::new(|| regex(r"^[\s/!*>]*(?:#\s+)?(?:and|or)\s+$"));
static NAMED: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(?:PKCS|element)\s+$"));
static BARRIER: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?:\\[nt]|\b)(?:(?i:dmb|dsb|isb)|PASS|FAIL)\s+$"));
static BUILD: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s+SMP\b"));
static FRAME_START: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?:^|["'`]|\\[nt])\s*$"#));
static QUOTED: LazyLock<Regex> = LazyLock::new(|| regex(r#"["'`]\s*$"#));
/// The rest of a frame of a Rust backtrace, or of a line of the fuzzer's log.
static FRAME: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"^\s+(?:0x[0-9a-f]+\s+in\s+|\{closure|<[A-Za-z_][A-Za-z0-9_:]*(?:::|\s+as\s)|[A-Za-z_][A-Za-z0-9_]*::|(?:NEW|REDUCE|INITED|pulse|DONE|RELOAD)\s+cov:)",
    )
});
/// The rest of a sanitizer's or a debugger's frame: a symbol and where it stands.
static LOCATED: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"^\s+[A-Za-z_][A-Za-z0-9_:~]*\s+(?:<null>|\([^()]*\)\s+at\s+[^\s:]+:[0-9]|[^\s:]*[/.][^\s:]*:[0-9])",
    )
});
/// The rest of a frame that is one symbol in snake case, closed by the quote that opened it.
static SYMBOL: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"^\s+[A-Za-z][A-Za-z0-9]*_[A-Za-z0-9_]*\\?["'`]"#));
static MEMORY: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)\[\s*(?:[xw][0-9]{1,2}|sp|\{[a-z_0-9:]+\})\s*,\s*$"));
static MEMORY_END: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*\]"));
static SHIFT: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i),\s*(?:lsl|lsr|asr|ror|msl|[us]xt[bhwx])\s+$"));
static TRAP: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"(?i){STARTS}(?:(?:svc|brk|hlt|udf|hvc|smc|hint|prfm)(?:\s|\\t)+|msr(?:\s|\\t)+[a-z][a-z0-9_]*\s*,\s*)$"
    ))
});
static INSTRUCTION: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"(?i)(?:^|[\s"'`;(]|\\[nt])(?:(?:{WORDY})(?:\s|\\t)+(?:{OPERAND}\s*,\s*){{2,}}|(?:{MNEMONICS})(?:\s|\\t)+(?:{OPERAND}\s*,\s*)+)$"#
    ))
});
/// A paint attribute of a tag, its `=` and its opening quote.
static PAINT: LazyLock<Regex> = LazyLock::new(|| {
    regex(r#"(?i)\s(?:fill|stroke|stop-color|flood-color|lighting-color|color)\s*=\s*["']\s*$"#)
});
/// A paint property and its `:` inside the value of a `style` attribute that the same line opens.
static STYLED: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"(?i)\sstyle\s*=\s*["'](?:[^"']*;)?\s*(?:fill|stroke|stop-color|flood-color|lighting-color|color)\s*:\s*$"#,
    )
});
static DESTINATION: LazyLock<Regex> = LazyLock::new(|| regex(r"\]\([^()\s]*$"));
static LISTING: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^crates/kestrike-tools/(?:src|tests)/scan_tag_compare/[A-Za-z0-9_]+_recorded\.json$")
});

/// `exempt` holds for a path that an entry of [`HELD`] covers, the entry itself or a path below
/// an entry that ends in a slash, and for a path that an entry of `frozen` covers as [`under`]
/// reads it: the entry without its trailing slashes names the path or a directory above it.
pub fn exempt(path: &[u8], frozen: &[Text]) -> bool {
    HELD.iter().any(|held| match held.as_bytes() {
        [.., b'/'] => path.starts_with(held.as_bytes()),
        file => path == file,
    }) || under(&Text::from_os(OsStr::from_bytes(path)), frozen)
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

/// What the end of one line holds for the start of the next.
#[derive(Default)]
struct Tail {
    /// A tracker word that ends the line, and whether a colon follows it there.
    word: Option<(String, bool)>,
    /// A member name of [`MEMBER`] that ends the line, and whether its separator follows it there.
    member: Option<(String, bool)>,
    /// `Report` ends the line, alone or behind a number and `and` or `or`.
    report: bool,
    /// `Report` alone ends the line.
    bare: bool,
    /// `Report` and its number end the line.
    numbered: bool,
}

impl Tail {
    fn carries(&self) -> bool {
        self.word.is_some() || self.member.is_some() || self.report || self.numbered
    }
}

fn ending(line: &str) -> Tail {
    let cut = tail(line);
    Tail {
        word: WORD_TAIL
            .captures(cut)
            .map(|found| (found[1].to_owned(), found.get(2).is_some())),
        member: MEMBER_TAIL
            .captures(cut)
            .map(|found| (found[1].to_ascii_lowercase(), !found[2].is_empty())),
        report: REPORT_WORD.is_match(cut),
        bare: REPORT_BARE.is_match(cut),
        numbered: REPORT_NUMBER.is_match(cut),
    }
}

/// `passes` holds where the `#` and `digits` between `before` and `after` are no reference:
///
/// - the number of a protocol Report, of one or two digits, alone or joined to a first by `and`
///   or `or`, also where the phrase wraps onto this line from `last` behind `Report`, behind the
///   first number or behind the conjunction;
/// - a number behind `PKCS` or `element`, and one in front of `SMP`;
/// - a barrier's option or a checker's count of one or two digits (`DMB #0`, `PASS #0`);
/// - the number of a frame of a Rust backtrace or of a line of the fuzzer's log, of a sanitizer's
///   or a debugger's frame of one or two digits, and of a quoted frame of one symbol;
/// - an AArch64 immediate: in a memory operand that opens with a register, behind a shift or an
///   extend, behind a trap mnemonic or `msr` and its field where an instruction may start, and in
///   the operand list of one of [`MNEMONICS`] or, behind two operands, of [`WORDY`].
fn passes(before: &str, after: &str, digits: &str, last: &Tail) -> bool {
    let (before, after) = (tail(before), head(after));
    let short = digits.len() <= 2;
    (short && REPORT.is_match(before))
        || (short && last.report && LEADERS.is_match(before))
        || (short && last.numbered && JOINED.is_match(before))
        || (short && last.bare && PAIRED.is_match(before))
        || NAMED.is_match(before)
        || BUILD.is_match(after)
        || (short && BARRIER.is_match(before))
        || (FRAME_START.is_match(before)
            && (FRAME.is_match(after) || (short && LOCATED.is_match(after))))
        || (QUOTED.is_match(before) && SYMBOL.is_match(after))
        || (MEMORY.is_match(before) && MEMORY_END.is_match(after))
        || SHIFT.is_match(before)
        || TRAP.is_match(before)
        || INSTRUCTION.is_match(before)
}

/// `colour` holds where the `#` at `at` opens a colour value of an SVG file: a paint attribute of
/// a tag, or a paint property in the value of a `style` attribute, stands in front of it within
/// [`NEAR`] bytes on the line, with no comment opened there, and 3, 4, 6 or 8 hexadecimal digits
/// follow it and end there. A colour in a `<style>` element is reported.
fn colour(line: &str, at: usize) -> bool {
    let run = line[at + 1..]
        .bytes()
        .take_while(u8::is_ascii_hexdigit)
        .count();
    let ends = !line[at + 1 + run..].chars().next().is_some_and(is_word);
    let before = tail(&line[..at]);
    matches!(run, 3 | 4 | 6 | 8)
        && ends
        && !before.contains("<!--")
        && (PAINT.is_match(before) || STYLED.is_match(before))
}

/// `anchored` holds where the number sign at the end of `before` opens the fragment of a Markdown
/// link's destination and `after`, the text behind the number, continues a heading's slug.
fn anchored(before: &str, after: &str) -> bool {
    let mut next = after.chars();
    DESTINATION.is_match(tail(before))
        && next.next() == Some('-')
        && next.next().is_some_and(is_word)
}

/// `tokens` returns where `pattern` matches in `stretches` of `line`, in the line's order.
fn tokens<'l>(
    pattern: &'l Regex,
    line: &'l str,
    stretches: &'l [Range<usize>],
) -> impl Iterator<Item = Range<usize>> + 'l {
    stretches.iter().flat_map(move |stretch| {
        pattern
            .find_iter(&line[stretch.clone()])
            .map(move |token| stretch.start + token.start()..stretch.start + token.end())
    })
}

/// `bare` appends each `#N` in `stretches` of `line` that is a reference. A token starts behind a
/// character that
/// is no word character and none of `&`, `$`, `#` and `/`, or behind an escaped tab or line feed;
/// `&amp;` in front of it makes it a character reference. It ends in front of a character that is
/// no word character, and a single lowercase letter behind three digits or more counts as part of
/// it. These are no token: a version or an address (`#10.0.1.5`), the tail of a character
/// reference inside a word (`[#91;x`), the length of a positional parameter (`${#1}`), the
/// fragment of a Markdown link to a numbered heading, and a colour value of an SVG file.
fn bare(path: &[u8], line: &str, stretches: &[Range<usize>], last: &Tail, found: &mut Vec<String>) {
    if listing(path) {
        return;
    }
    let svg = path.ends_with(b".svg");
    for token in tokens(&BARE, line, stretches) {
        let (before, mut after) = (&line[..token.start], &line[token.end..]);
        let escaped = before.ends_with("\\n") || before.ends_with("\\t");
        let previous = before.chars().next_back();
        if !escaped
            && (previous.is_some_and(|c| is_word(c) || "&$#/".contains(c))
                || before.ends_with("&amp;"))
        {
            continue;
        }
        if (svg && colour(line, token.start))
            || (before.ends_with("${") && after.starts_with('}'))
            || anchored(before, after)
        {
            continue;
        }
        let digits = &line[token.start + 1..token.end];
        let mut next = after.chars();
        let (first, second) = (next.next(), next.next());
        let mut text = line[token.clone()].to_owned();
        match first {
            Some('.') if second.is_some_and(|c| c.is_ascii_digit()) => continue,
            Some(';')
                if second.is_some_and(is_word) && previous.is_some_and(|c| !c.is_whitespace()) =>
            {
                continue;
            }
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
        if !passes(before, after, digits, last) {
            found.push(text);
        }
    }
}

/// `split` appends the reference that `last`'s end and the start of `line` make: a tracker word
/// and a number, with one colon between them at either line's edge for a word other than `issue`,
/// or a member name, one separator and a number. A bare `pull` takes `request` at
/// the line's start, and `request` completes no other word. A date makes no reference, and neither
/// does a number of one or two digits that opens a list item: `.` or `)` behind it, then white
/// space and text. A sentence that wraps in front of such a number reads the same and passes.
fn split(path: &[u8], last: &Tail, line: &str, found: &mut Vec<String>) {
    if let Some((word, coloned)) = &last.word
        && let Some(start) = WORD_HEAD.captures(line)
    {
        let whole = start.get(0).map_or(line.len(), |m| m.end());
        let rest = &line[whole..];
        let number = start.get(4).map_or("", |m| m.as_str());
        let number_at = start.get(4).map_or(0, |m| m.start());
        let requested = start.get(3).is_some();
        let pull = word.eq_ignore_ascii_case("pull");
        let colons = usize::from(*coloned) + usize::from(start.get(1).is_some());
        let issue = word.to_ascii_lowercase().starts_with("issue");
        let marker = !requested
            && colons == 0
            && number.len() <= 2
            && (rest.starts_with('.') || rest.starts_with(')'))
            && rest[1..].starts_with(char::is_whitespace)
            && !rest[1..].trim().is_empty();
        let joined = match colons {
            0 => pull == requested,
            1 => !pull && !requested && !issue,
            _ => false,
        };
        if joined && !marker && !DATE.is_match(&line[number_at..]) {
            found.push(format!("{word} {}", &start[2]));
        }
    }
    if let Some((member, separated)) = &last.member
        && !(member == "issue" && known(path))
        && let Some(start) = MEMBER_HEAD.captures(line)
        && *separated == start[1].is_empty()
    {
        found.push(format!("{member}: {}", &start[2]));
    }
}

/// `references` returns the fragments of `line` that are references, with `last` the end of the
/// line in front of it in the same file.
fn references(path: &[u8], last: &Tail, line: &str) -> Vec<String> {
    read(path, last, line, &stretches(line))
}

/// `read` returns the fragments that `stretches` of `line` hold, and the fragment that `last`'s
/// end and the line's start make. Over the one stretch of the whole line it returns every
/// fragment of the line.
fn read(path: &[u8], last: &Tail, line: &str, stretches: &[Range<usize>]) -> Vec<String> {
    let mut found = Vec::new();
    bare(path, line, stretches, last, &mut found);
    let pieces = || stretches.iter().map(|stretch| &line[stretch.clone()]);
    for pattern in [&WORDED, &COLONED, &BLOTTER] {
        for piece in pieces() {
            found.extend(pattern.captures_iter(piece).map(|m| m[1].to_owned()));
        }
    }
    // A package id ends in a version: `path#0.1.0` is no reference.
    let versioned = |after: &str| {
        let mut next = after.chars();
        next.next() == Some('.') && next.next().is_some_and(|c| c.is_ascii_digit())
    };
    for token in tokens(&REPOSITORY, line, stretches) {
        let (before, after) = (&line[..token.start], &line[token.end..]);
        let previous = before.chars().next_back();
        let text = &line[token.clone()];
        let sign = text.rfind('#').unwrap_or(0);
        let fragment = anchored(&line[..token.start + sign], after);
        if !previous.is_some_and(|c| is_word(c) || "/.-".contains(c))
            && !versioned(after)
            && !fragment
        {
            found.push(text.to_owned());
        }
    }
    for token in tokens(&PROJECT, line, stretches) {
        let previous = line[..token.start].chars().next_back();
        let text = &line[token.clone()];
        let sign = text.rfind('#').unwrap_or(0);
        let fragment = anchored(&line[..token.start + sign], &line[token.end..]);
        if previous != Some('/') && !versioned(&line[token.end..]) && !fragment {
            found.push(text.to_owned());
        }
    }
    found.extend(tokens(&LINK, line, stretches).map(|token| line[token].to_owned()));
    for piece in pieces() {
        for member in MEMBER.captures_iter(piece) {
            if !(member[2].eq_ignore_ascii_case("issue") && known(path)) {
                found.push(member[1].to_owned());
            }
        }
    }
    split(path, last, line, &mut found);
    found
}

/// `found` returns, for each line of `bytes` that holds a reference, its number from 1 and its
/// fragments. A file with a NUL byte in its first 8,000 bytes has none. A line is read as UTF-8
/// with each other byte as U+FFFD, and a carriage return in front of the line's end is no part of
/// it. A reference split over two lines is read where the lines are adjacent.
pub fn found(path: &[u8], bytes: &[u8]) -> Vec<(usize, Vec<String>)> {
    if binary(bytes) {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut unread = Lines::new(bytes);
    let mut last = Tail::default();
    // The number, from 0, of the line behind the last one read.
    let mut behind = 0;
    loop {
        let next = if last.carries() {
            unread.line()
        } else {
            unread.seeded()
        };
        let Some((at, raw)) = next else {
            return lines;
        };
        if at != behind {
            last = Tail::default();
        }
        behind = at + 1;
        let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
        let line = String::from_utf8_lossy(raw);
        let fragments = references(path, &last, &line);
        if !fragments.is_empty() {
            lines.push((at + 1, fragments));
        }
        last = ending(&line);
    }
}

/// `binary` holds for bytes with a NUL among their first [`SNIFFED`], the rule by which Git reads
/// a file as binary.
pub fn binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(SNIFFED)].contains(&0)
}

#[cfg(test)]
#[path = "rule_tests.rs"]
mod tests;
