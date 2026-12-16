//! Item ranges share byte offsets with the source, including attributes and closing braces.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use super::declarations::{inline_spans, masked_name_end, outermost, spaces};
use super::generated::KEYWORDS;
use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::{production_text::closing, rust_text};

fn prefix() -> String {
    format!(r"\A[ \t]*(?:pub(?:\([^)]*\))?{SPACE}+)?(?:async{SPACE}+)?fn")
}

fn indented(bytes: &[u8], mut at: usize) -> usize {
    while bytes
        .get(at)
        .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        at += 1;
    }
    at
}

/// When `bytes[open..]` starts with `#[`, `balancing` returns the byte offset of the matching
/// `]`, or `None` if the slice ends with the `[` still open.
fn balancing(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0_usize;
    let closed = bytes[open..].iter().position(|byte| {
        depth += usize::from(*byte == b'[');
        depth -= usize::from(*byte == b']' && depth > 0);
        *byte == b']' && depth == 0
    });
    closed.map(|closed| open + closed)
}

/// The run of outer attributes at the head of `mask`, a masked code from one line start on: the
/// span of each, from its line's start to its closing bracket. An attribute opens with `#[`
/// behind spaces and tabs and ends its line: either the line it opens on ends with `]`, or its
/// brackets balance on a later line and a line feed follows the closing one. The run ends ahead
/// of the first line that opens no such attribute, and of an attribute that never closes.
pub(super) fn attributes(mask: &str) -> Vec<Range<usize>> {
    let bytes = mask.as_bytes();
    let mut run = Vec::new();
    let mut at = 0;
    loop {
        let open = indented(bytes, at);
        if !bytes[open..].starts_with(b"#[") {
            return run;
        }
        let Some(line) = mask[open..].find('\n') else {
            return run;
        };
        let close = if bytes[open + line - 1] == b']' {
            open + line - 1
        } else {
            match balancing(bytes, open) {
                Some(close) if bytes.get(close + 1) == Some(&b'\n') => close,
                _ => return run,
            }
        };
        run.push(at..close + 1);
        at = close + 2;
    }
}

static NAMED: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"{}{SPACE}+({WORD}+)", prefix())));
static LITERAL: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"{}({SPACE}+)", prefix())));

fn literal_end(source: &str, code: &str, name: &str) -> Option<usize> {
    let gap = LITERAL.captures(code)?.get(1)?;
    let matches = |start| {
        let at = masked_name_end(code, source, start, name)?;
        let left = code[..at].chars().next_back().is_some_and(is_word);
        let right = code[at..].chars().next().is_some_and(is_word);
        (left != right).then_some(at)
    };
    matches(gap.end()).or_else(|| {
        if !name.starts_with(spaces) {
            return None;
        }
        source[gap.range()]
            .char_indices()
            .rev()
            .take_while(|(i, _)| *i > 0)
            .find_map(|(i, _)| matches(gap.start() + i))
    })
}

/// `opens` holds where a header can start at the head of `tail`: behind its leading spaces and
/// tabs stands `#[`, `pub`, `async` or `fn`, the four starts the pattern of [`prefix`] takes.
fn opens(tail: &str) -> bool {
    let bytes = tail.as_bytes();
    let rest = &bytes[indented(bytes, 0)..];
    rest.starts_with(b"#[")
        || rest.starts_with(b"pub")
        || rest.starts_with(b"async")
        || rest.starts_with(b"fn")
}

pub(super) fn headers(source: &str, code: &str, name: &str) -> Vec<Range<usize>> {
    let word = !name.is_empty() && name.chars().all(is_word);
    let mut ranges = Vec::new();
    let mut ended = 0;
    for start in std::iter::once(0).chain(code.match_indices('\n').map(|(i, _)| i + 1)) {
        if start < ended {
            continue;
        }
        let tail = &code[start..];
        if !opens(tail) {
            continue;
        }
        if let Some(offset) = header_end(&source[start..], tail, name, word) {
            ended = start + offset;
            ranges.push(start..ended);
        }
    }
    ranges
}

/// `header_end` gives the end of the header of `name` that starts at the head of `tail`, the masked
/// code of `source` from one line start on, and `None` where no such header starts there. `word`
/// says that `name` holds word characters alone.
pub(super) fn header_end(source: &str, tail: &str, name: &str, word: bool) -> Option<usize> {
    header_behind(source, tail, tail, name, word)
}

/// `header_behind` gives [`header_end`]'s answer where the run of attributes is read from `mask`
/// and the header behind the run from `tail`: both stand for `source` from one line start on,
/// and `mask` is its masked code, so a bracket in a literal or a comment of an attribute closes
/// nothing.
pub(super) fn header_behind(
    source: &str,
    tail: &str,
    mask: &str,
    name: &str,
    word: bool,
) -> Option<usize> {
    let run = attributes(mask).last().map_or(0, |last| last.end + 1);
    let end = if word {
        NAMED
            .captures(&tail[run..])
            .and_then(|c| c.get(1))
            .filter(|m| m.as_str() == name)
            .map(|m| m.end())
    } else {
        literal_end(&source[run..], &tail[run..], name)
    };
    end.map(|end| run + end)
}

pub(super) fn fn_spans(source: &str, code: &str, name: &str) -> Vec<Range<usize>> {
    headers(source, code, name)
        .into_iter()
        .filter_map(|header| {
            let open = header.end + code[header.end..].find('{')?;
            Some(header.start..closing(code, open)?)
        })
        .collect()
}

pub(super) fn direct_items<'a>(source: &'a str, name: &str) -> Vec<&'a str> {
    let code = rust_text::code(source);
    let modules = inline_spans(&code);
    coded_items(source, &code, &modules, name)
}

pub(super) fn coded_items<'a>(
    source: &'a str,
    code: &str,
    modules: &[Range<usize>],
    name: &str,
) -> Vec<&'a str> {
    let spans = coded_spans(source, code, modules, name);
    spans.into_iter().map(|span| &source[span]).collect()
}

/// The spans of [`coded_items`]' items in `source`.
pub(super) fn coded_spans(
    source: &str,
    code: &str,
    modules: &[Range<usize>],
    name: &str,
) -> Vec<Range<usize>> {
    let mut outside = outside(modules);
    fn_spans(source, code, name)
        .into_iter()
        .filter(|span| outside(span.start))
        .collect()
}

/// Call the predicate with offsets in nondecreasing order. It holds for an offset outside
/// every range in `modules` whose start is strictly less than the offset. Supply `modules` in
/// nondecreasing start order.
fn outside(modules: &[Range<usize>]) -> impl FnMut(usize) -> bool {
    let mut modules = modules.iter().peekable();
    let mut module_end = 0;
    move |start| {
        while let Some(module) = modules.next_if(|module| module.start < start) {
            module_end = module_end.max(module.end);
        }
        start >= module_end
    }
}

/// `Placed` records a function's source span and test status.
pub(super) struct Placed {
    pub span: Range<usize>,
    pub test: bool,
}

static NEVER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"#\[{SPACE}*cfg{SPACE}*\({SPACE}*(?:any{SPACE}*\({SPACE}*\)|false){SPACE}*\){SPACE}*\]"
    ))
});

/// `disabled` checks the masked attribute text in `run` for `#[cfg(any())]` or
/// `#[cfg(false)]`, allowing white space between tokens. Both conditions evaluate to `false`
/// in every build, so Rust excludes the annotated item.
pub(super) fn disabled(run: &str) -> bool {
    NEVER.is_match(run)
}

/// `identifier` returns the `r#` flag and the leading identifier text after the optional
/// prefix: `(XID_Start | _) XID_Continue*`.
pub(super) fn identifier(text: &str) -> Option<(bool, &str)> {
    let (raw, rest) = match text.strip_prefix("r#") {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let mut letters = rest.char_indices();
    let (_, first) = letters.next()?;
    if first != '_' && !unicode_ident::is_xid_start(first) {
        return None;
    }
    let end = letters
        .find(|(_, letter)| !unicode_ident::is_xid_continue(*letter))
        .map_or(rest.len(), |(end, _)| end);
    Some((raw, &rest[..end]))
}

/// `lists` compares `name` with libtest's spelling of `word`: its NFC form, with `r#` kept
/// where `raw` is set and the word is one of [`KEYWORDS`].
fn lists(raw: bool, word: &str, name: &str) -> bool {
    let (kept, bare) = match name.strip_prefix("r#") {
        Some(bare) => (true, bare),
        None => (false, name),
    };
    kept == (raw && KEYWORDS.contains(&bare)) && word.nfc().eq(bare.chars())
}

/// `feed` matches `[ \t\r]*\n` starting at byte offset `at` and returns the offset of the
/// line feed.
fn feed(bytes: &[u8], mut at: usize) -> Option<usize> {
    while bytes
        .get(at)
        .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
    {
        at += 1;
    }
    (bytes.get(at) == Some(&b'\n')).then_some(at)
}

/// `placed_run` scans outer attributes from line start `at` in masked `code`. It returns the
/// start of the line behind the run and whether one attribute is `#[test]`. An attribute
/// opens with `#[` behind spaces and tabs and runs to its matching `]`, and [`feed`] must
/// match behind that bracket. A line that [`feed`] matches from its start belongs to the run.
/// `placed_run` returns `None` if [`balancing`] fails or [`feed`] fails at `close + 1`.
fn placed_run(code: &str, mut at: usize) -> Option<(usize, bool)> {
    let bytes = code.as_bytes();
    let mut test = false;
    loop {
        let open = indented(bytes, at);
        if bytes[open..].starts_with(b"#[") {
            let close = balancing(bytes, open)?;
            test |= &bytes[open..=close] == b"#[test]";
            at = feed(bytes, close + 1)? + 1;
        } else if let Some(blank) = feed(bytes, at) {
            at = blank + 1;
        } else {
            return Some((at, test));
        }
    }
}

/// `placed_header` matches a function header at line start `at` of masked `code` and returns
/// the end of its name when [`lists`] accepts the name's token in `source` for `name`.
fn placed_header(source: &str, code: &str, at: usize, name: &str) -> Option<usize> {
    let word = at + LITERAL.find(&code[at..])?.end();
    let (raw, written) = identifier(source.get(word..)?)?;
    lists(raw, written, name).then(|| word + 2 * usize::from(raw) + written.len())
}

/// `body_end` returns the offset behind the body of the function whose name ends at `named`
/// in masked `code`. The body opens at the first `{` outside every `()`, `[]` and `<>` group
/// of the signature. `->` preserves the group stack. A `)` or `]` pops consecutive `<`
/// openers and then the next `(` or `[` opener. `body_end` skips each brace block inside a
/// group. It returns `None` at a `;` outside every group, at a `)` or `]` on an empty stack
/// and for an unclosed block.
fn body_end(code: &str, named: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut opened = Vec::new();
    let mut at = named;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'{' if opened.is_empty() => return closing(code, at),
            b'{' => {
                at = closing(code, at)?;
                continue;
            }
            b';' if opened.is_empty() => return None,
            b'(' | b'[' | b'<' => opened.push(byte),
            b'>' if opened.last() == Some(&b'<') && !code[..at].ends_with('-') => {
                opened.pop();
            }
            b')' | b']' => while opened.pop()? == b'<' {},
            _ => (),
        }
        at += 1;
    }
    None
}

/// `placed_items` returns spans and test flags for the functions that match `name` in
/// `source`, in source order. `code` is the masked code of `source`, `modules` its inline
/// module spans and `groups` its outermost delimiter groups. A function starts at a line
/// start outside every group and module span. Its span runs from that line start to the
/// byte offset immediately after its body. `placed_items` skips functions whose runs satisfy
/// [`disabled`].
pub(super) fn placed_items(
    source: &str,
    code: &str,
    modules: &[Range<usize>],
    groups: &[Range<usize>],
    name: &str,
) -> Vec<Placed> {
    let mut outside = outside(modules);
    let mut items = Vec::new();
    let mut ended = 0;
    for start in std::iter::once(0).chain(code.match_indices('\n').map(|(i, _)| i + 1)) {
        if start < ended || !opens(&code[start..]) || !outermost(groups, start) || !outside(start) {
            continue;
        }
        let Some((header, test)) = placed_run(code, start) else {
            continue;
        };
        let Some(named) = placed_header(source, code, header, name) else {
            continue;
        };
        ended = named;
        if let Some(end) = body_end(code, named) {
            ended = end;
            if !disabled(&code[start..header]) {
                items.push(Placed {
                    span: start..end,
                    test,
                });
            }
        }
    }
    items
}
