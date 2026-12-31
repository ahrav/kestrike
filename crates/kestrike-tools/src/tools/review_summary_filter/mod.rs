//! `review-summary-filter FILE` rewrites `FILE`, the summary that the hosted review posts, to the text
//! that the review action's inline comment tool would post for it:
//! `redactSecrets(sanitizeContent(text))` of `src/github/utils/sanitizer.ts` at
//! <https://github.com/anthropics/claude-code-action/tree/92108e372b32161ccd627db3f850fe4b36e58a10>.
//! It exits 0 where it wrote the text, 1 where a read or the write fails or the file is no UTF-8, which
//! leaves the file as it was, and 2 for a usage error. No line it prints holds a byte of the file.
//!
//! The rules run in the action's order, each over the text that the one ahead of it left. An expression
//! of the action stands here as written where the `regex` crate reads it as JavaScript does. The crate
//! has no look-around and reads `\s`, `\d`, `\b` and a match without case by Unicode, where JavaScript
//! without its `u` flag reads the last three by ASCII and counts in UTF-16 code units.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::fd::AsFd;
use std::path::Path;

use regex::{Captures, Match, Regex};

use crate::classes::compiled;
use crate::stream::emit;

#[cfg(test)]
mod tests;

pub const NAME: &str = "review-summary-filter";

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let said = |line: String, code: u8| {
        let _ = emit(io::stderr().as_fd(), &format!("{NAME}: {line}\n"));
        code
    };
    let [file] = args else {
        return said("usage: review-summary-filter FILE".to_owned(), 2);
    };
    let file = Path::new(file);
    match fs::read_to_string(file).and_then(|text| fs::write(file, filtered(&text))) {
        Ok(()) => 0,
        Err(error) => said(format!("{}: {error}", file.display()), 1),
    }
}

fn filtered(text: &str) -> String {
    redacted(&sanitized(text))
}

/// The members of JavaScript's `\s`, for use inside a class.
const SPACE: &str = r"\t\n\x0B\x0C\r \u{A0}\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}\u{FEFF}";

/// JavaScript's `\b`: the edge of a run of ASCII letters, digits and `_`.
const EDGE: &str = r"(?-u:\b)";

/// `Default_Ignorable_Code_Point` of Unicode 17.0.0 without U+FE0F, which emoji use, in sorted ranges.
const IGNORABLE: [(char, char); 17] = [
    ('\u{AD}', '\u{AD}'),
    ('\u{34F}', '\u{34F}'),
    ('\u{61C}', '\u{61C}'),
    ('\u{115F}', '\u{1160}'),
    ('\u{17B4}', '\u{17B5}'),
    ('\u{180B}', '\u{180F}'),
    ('\u{200B}', '\u{200F}'),
    ('\u{202A}', '\u{202E}'),
    ('\u{2060}', '\u{206F}'),
    ('\u{3164}', '\u{3164}'),
    ('\u{FE00}', '\u{FE0E}'),
    ('\u{FEFF}', '\u{FEFF}'),
    ('\u{FFA0}', '\u{FFA0}'),
    ('\u{FFF0}', '\u{FFF8}'),
    ('\u{1BCA0}', '\u{1BCA3}'),
    ('\u{1D173}', '\u{1D17A}'),
    ('\u{E0000}', '\u{E0FFF}'),
];

/// Whether the action drops `c` as a character that displays as nothing: a control character other than
/// the tab, the line feed and the carriage return, an interlinear annotation mark, or one of
/// [`IGNORABLE`].
fn invisible(c: char) -> bool {
    matches!(c, '\0'..='\x08' | '\x0B' | '\x0C' | '\x0E'..='\x1F' | '\x7F'..='\u{9F}')
        || matches!(c, '\u{FFF9}'..='\u{FFFB}')
        || IGNORABLE
            .iter()
            .any(|&(low, high)| (low..=high).contains(&c))
}

fn replaced(text: &str, pattern: &str, with: &str) -> String {
    compiled(pattern).replace_all(text, with).into_owned()
}

fn sanitized(text: &str) -> String {
    let mut text = replaced(text, "(?s)<!--.*?-->", "");
    text.retain(|c| !invisible(c));
    text = replaced(&text, r"!\[[^\]]*\]\(", "![](");
    text = replaced(&text, r"!\[[^\]]*\](\[[^\]]*\])", "![]$1");
    for quote in ['"', '\''] {
        let title = format!(r"(\[[^\]]*\]\([^)]+)[{SPACE}]+{quote}[^{quote}]*{quote}");
        text = replaced(&text, &title, "$1");
    }
    let bare = format!("[^{SPACE}>]+");
    for name in [
        "alt",
        "title",
        "aria-label",
        "data-[a-z0-9-]+",
        "placeholder",
    ] {
        for value in [r#""[^"]*""#, "'[^']*'", &bare] {
            let attribute = format!("[{SPACE}](?i-u:{name})[{SPACE}]*=[{SPACE}]*{value}");
            text = replaced(&text, &attribute, "");
        }
    }
    text = dereferenced(&text, "&#([0-9]+);", 10);
    text = dereferenced(&text, "&#x([0-9a-fA-F]+);", 16);
    without_github_tokens(&text)
}

/// `dereferenced` writes the character of each numeric reference to printable ASCII and drops every other
/// one. A number that overflows `u8` lies outside that range at any length.
fn dereferenced(text: &str, reference: &str, radix: u32) -> String {
    let character = |found: &Captures| {
        let code = u8::from_str_radix(&found[1], radix).ok();
        let code = code.filter(|code| (32..=126).contains(code));
        code.map_or_else(String::new, |code| char::from(code).to_string())
    };
    let reference = compiled(reference);
    reference.replace_all(text, character).into_owned()
}

/// Each expression runs over what the one ahead of it left: a redaction puts an [`EDGE`] behind a token
/// that touched the redacted one, so the order and the second run in [`redacted`] change the result.
fn without_github_tokens(text: &str) -> String {
    let classic = |kind: &str| format!("{kind}_[A-Za-z0-9]{{36}}{EDGE}");
    let stateless =
        r"ghs_[A-Za-z0-9]{1,40}_eyJ[A-Za-z0-9_-]{10,2000}(?:\.[A-Za-z0-9_-]{1,4000}){0,2}";
    let tokens = [
        classic("ghp"),
        classic("gho"),
        classic("ghu"),
        classic("ghs"),
        stateless.to_owned(),
        classic("ghr"),
        format!("github_pat_[A-Za-z0-9_]{{11,221}}{EDGE}"),
    ];
    tokens.iter().fold(text.to_owned(), |text, token| {
        replaced(&text, token, "[REDACTED_GITHUB_TOKEN]")
    })
}

fn redacted(text: &str) -> String {
    let anthropic = "sk-ant-[A-Za-z0-9_-]{20,}";
    let slack = "xox[abpsr]-[A-Za-z0-9-]{10,}";
    let jwt = format!(
        r"eyJ[A-Za-z0-9_-]{{10,2000}}\.eyJ[A-Za-z0-9_-]{{10,4000}}\.[A-Za-z0-9_-]{{10,2000}}{EDGE}"
    );
    let mut text = without_github_tokens(text);
    text = replaced(&text, anthropic, "[REDACTED_ANTHROPIC_KEY]");
    text = without_aws_key_ids(&text);
    text = without_private_keys(&text);
    text = replaced(&text, slack, "[REDACTED_SLACK_TOKEN]");
    replaced(&text, &jwt, "[REDACTED_JWT]")
}

/// `rewritten` replaces each match of an expression that `regex` cannot carry. `start` matches how the
/// expression starts, with an ASCII character first. For a match of `start`, `whole` gives the offset
/// where the whole match ends and whether `mark` replaces it, or `None` where the expression has no match
/// that starts there: the search then goes on one character behind that start.
fn rewritten(
    text: &str,
    start: &Regex,
    mark: &str,
    whole: impl Fn(Match) -> Option<(usize, bool)>,
) -> String {
    let mut written = String::with_capacity(text.len());
    let (mut copied, mut at) = (0, 0);
    while let Some(found) = start.find_at(text, at) {
        let Some((end, replace)) = whole(found) else {
            at = found.start() + 1;
            continue;
        };
        if replace {
            written.push_str(&text[copied..found.start()]);
            written.push_str(mark);
            copied = end;
        }
        at = end;
    }
    written.push_str(&text[copied..]);
    written
}

fn without_aws_key_ids(text: &str) -> String {
    let id = compiled(&format!("(?:AKIA|ASIA)[A-Z0-9]{{16}}{EDGE}"));
    rewritten(text, &id, "[REDACTED_AWS_KEY_ID]", |found| {
        key_id_may_follow(text[..found.start()].as_bytes()).then_some((found.end(), true))
    })
}

/// The action's look-behinds: a key id follows no word character, or a JSON escape, whose last character
/// can be one, or an ANSI color code, which ends in `m`.
fn key_id_may_follow(before: &[u8]) -> bool {
    match before {
        [.., b'\\', b'n' | b'r' | b't' | b'b' | b'f'] => true,
        [.., b'\\', b'u', a, b, c, d] if [a, b, c, d].iter().all(|x| x.is_ascii_hexdigit()) => true,
        [code @ .., b'm'] => {
            let color = code.iter().rposition(|x| !matches!(x, b'0'..=b'9' | b';'));
            color.is_some_and(|at| code[at] == b'[')
        }
        [.., last] => !last.is_ascii_alphanumeric() && *last != b'_',
        [] => true,
    }
}

/// What the first and the last line of a private key hold behind `BEGIN` or `END`.
const KEY: &str = "(?:[A-Z0-9]+ ){0,3}PRIVATE KEY(?: BLOCK)?-----";

fn base64(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=')
}

/// JavaScript's length of `text`: a character above U+FFFF counts as two.
fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `without_private_keys` redacts each whole key and then each one that was cut short.
fn without_private_keys(text: &str) -> String {
    let mark = "[REDACTED_PRIVATE_KEY]";
    let header = compiled(&format!("-----BEGIN {KEY}"));
    let footer = compiled(&format!(r"\A-----END {KEY}"));
    let text = rewritten(text, &header, mark, |found| {
        let (length, is_key) = whole_key(&text[found.end()..], &footer)?;
        Some((found.end() + length, is_key))
    });
    rewritten(&text, &header, mark, |found| {
        let mut end = found.end();
        while let Some(length) = key_line(&text[end..]) {
            end += length;
        }
        (end > found.end()).then_some((end, true))
    })
}

/// `whole_key` reads what follows a header: a body of 1 to 20,000 units that holds the start of no
/// further header, up to the first `footer`. It returns the length of both and whether the body is mostly
/// base64: runs of 32 or more characters make up over 30 percent of it. A text that only mentions a key
/// is matched and kept.
fn whole_key(text: &str, footer: &Regex) -> Option<(usize, bool)> {
    let room = &text[..text.find("-----BEGIN ").unwrap_or(text.len())];
    let mut ends = room.match_indices("-----END ").filter(|(at, _)| *at > 0);
    let (body, footer) = ends.find_map(|(at, _)| Some((&text[..at], footer.find(&text[at..])?)))?;
    let runs = body.split(|c| !base64(c)).map(str::len);
    let keyed: usize = runs.filter(|run| *run >= 32).sum();
    let length = units(body);
    let is_key = keyed as f64 > length as f64 * 0.3;
    (length <= 20_000).then_some((body.len() + footer.len(), is_key))
}

/// `key_line` returns the length of one line of a key that was cut short: at most 40 units outside
/// base64 and 16 or more base64 characters, where a line number of 1 to 6 digits and 1 to 10 further
/// units outside base64 may stand ahead of those characters.
fn key_line(text: &str) -> Option<usize> {
    let run = |from: usize, most: usize| {
        let start = from + text[from..].find(base64)?;
        let length = text[start..].find(|c| !base64(c));
        let end = length.map_or(text.len(), |length| start + length);
        (units(&text[from..start]) <= most).then_some(start..end)
    };
    let first = run(0, 40)?;
    let digits = text[first.clone()].bytes().all(|b| b.is_ascii_digit());
    let line = if first.len() <= 6 && digits {
        run(first.end, 10)?
    } else {
        first
    };
    (line.len() >= 16).then_some(line.end)
}
