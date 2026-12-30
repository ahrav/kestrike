//! Item ranges share byte offsets with the source, including attributes and closing braces.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use super::declarations::{
    blank, blanks, inline_spans, masked_name_end, outermost, spaces, visibility,
};
use super::generated::{KEYWORDS, item_starts_at};
use super::walk::Gate;
#[cfg(target_os = "linux")]
use crate::classes::word_edges;
use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::{production_text::closing, rust_text};

/// The head of a function's header through `fn`, behind spaces and tabs. The blanks between
/// a visibility and the next keyword are the lexer's, as in a module's header.
fn prefix() -> String {
    format!(
        r"\A[ \t]*(?:{}{}+)?(?:async{SPACE}+)?fn",
        visibility(),
        blank()
    )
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
/// behind spaces and tabs and ends the line it opens on with `]`. The run ends ahead of the
/// first line that opens no such attribute, and of an attribute that runs over several lines.
pub(super) fn attributes(mask: &str) -> Vec<Range<usize>> {
    let mut run = Vec::new();
    let mut at = 0;
    while let Some(close) = closed(mask, at) {
        run.push(at..close + 1);
        at = close + 2;
    }
    run
}

/// `run_end` returns the byte offset of the line after the last attribute, or 0 for an empty
/// run.
pub(super) fn run_end(mask: &str) -> usize {
    let mut at = 0;
    while let Some(close) = closed(mask, at) {
        at = close + 2;
    }
    at
}

/// `closed` returns the byte offset of `]` for an attribute that opens on the line starting
/// at `at` in `mask` and ends that line.
fn closed(mask: &str, at: usize) -> Option<usize> {
    let bytes = mask.as_bytes();
    let open = indented(bytes, at);
    if !bytes[open..].starts_with(b"#[") {
        return None;
    }
    let line = mask[open..].find('\n')?;
    (bytes[open + line - 1] == b']').then_some(open + line - 1)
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

/// Whether the line at the head of `tail` is a candidate for the head of a function's item:
/// behind spaces and tabs it opens with `#[`, `pub`, `async` or `fn`. The check sorts out
/// the lines a header cannot start at and proves nothing of the ones it passes: a line that
/// opens with `#[` need hold no attribute of a function, and [`attributes`] reads the run.
fn opens(tail: &str) -> bool {
    let bytes = tail.as_bytes();
    let rest = &bytes[indented(bytes, 0)..];
    rest.starts_with(b"#[")
        || rest.starts_with(b"pub")
        || rest.starts_with(b"async")
        || rest.starts_with(b"fn")
}

/// The length of the run of one-line attributes that `item`, the masked code of an item, starts
/// with: the lines the pattern of [`prefix`] takes ahead of the line of the `fn` header.
pub(super) fn attribute_run(item: &str) -> usize {
    item.split_inclusive('\n')
        .take_while(|line| {
            let line = line.trim_start_matches([' ', '\t']);
            line.starts_with("#[") && line.ends_with("]\n")
        })
        .map(str::len)
        .sum()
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
    let run = run_end(mask);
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
    let spans = coded_spans(source, &code, &modules, name).into_iter();
    spans.map(|span| &source[span]).collect()
}

/// The span in `source` of each `fn` item named `name` that stands outside every span of
/// `modules`, the closed inline modules of `code`, the masked code of `source`.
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

/// The words whose keyword status differs among the editions 2015 to 2024: `async`, `await`,
/// `dyn` and `try` are no reserved words of the first, and `gen` of none ahead of the last.
/// libtest lists a raw identifier of one with `r#` in an edition that reserves the word and
/// without it in the others.
const EDITION_WORDS: &[&str] = &["async", "await", "dyn", "gen", "try"];

/// `lists` compares `name` with libtest's spelling of `word`: its NFC form, with `r#` kept
/// where `raw` is set and the word is one of [`KEYWORDS`]. A raw identifier of one of
/// [`EDITION_WORDS`] lists as no name: its spelling depends on the crate's edition, which the
/// reader does not hold, so neither spelling is certified. [`listed_name`] gives the spelling
/// itself by the same rule.
pub(super) fn lists(raw: bool, word: &str, name: &str) -> bool {
    if raw && EDITION_WORDS.contains(&word) {
        return false;
    }
    let (kept, bare) = match name.strip_prefix("r#") {
        Some(bare) => (true, bare),
        None => (false, name),
    };
    kept == (raw && KEYWORDS.contains(&bare)) && word.nfc().eq(bare.chars())
}

/// libtest's spelling of the name that the source token `written` holds, with its `r#` where
/// it is raw: the identifier's NFC form, with `r#` kept ahead of a word of [`KEYWORDS`] alone,
/// so `r#probe` lists as `probe` and `r#type` as `r#type`. `None` where `written` is no one
/// identifier, and for a raw identifier of one of [`EDITION_WORDS`], which [`lists`] certifies
/// under no spelling.
pub(crate) fn listed_name(written: &str) -> Option<String> {
    let (raw, word) = identifier(written)?;
    let whole = 2 * usize::from(raw) + word.len() == written.len();
    if !whole || raw && EDITION_WORDS.contains(&word) {
        return None;
    }
    let listed: String = word.nfc().collect();
    if raw && KEYWORDS.contains(&listed.as_str()) {
        return Some(format!("r#{listed}"));
    }
    Some(listed)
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

/// The offset in `mask`, the masked code of an item from the first line of the run of
/// attributes a reader from one root owns, of the line that opens the run of one-line
/// attributes directly ahead of the header, as [`attributes`] reads a run. An attribute over
/// several lines, an attribute with a token or blanks behind its closing bracket and a blank
/// line each stand ahead of that line.
pub(super) fn one_line_start(mask: &str) -> usize {
    let bytes = mask.as_bytes();
    let (mut at, mut start) = (0, 0);
    loop {
        let open = indented(bytes, at);
        if bytes[open..].starts_with(b"#[") {
            let Some(line) = mask[open..].find('\n') else {
                return start;
            };
            if bytes[open + line - 1] == b']' {
                at = open + line + 1;
                continue;
            }
            let behind = balancing(bytes, open).and_then(|close| {
                let rest = mask[close..].find('\n')?;
                Some(close + rest + 1)
            });
            let Some(behind) = behind else {
                return start;
            };
            at = behind;
            start = behind;
        } else if let Some(blank) = feed(bytes, at) {
            at = blank + 1;
            start = at;
        } else {
            return start;
        }
    }
}

/// What stands at a line start that opens an item of a placed scope.
enum Run {
    /// A run the reader owns whole: the start of the line behind it, and whether one of its
    /// direct attributes is `#[test]`.
    Owned(usize, bool),
    /// A run in a form the reader does not read, with the offset of the item behind its
    /// attributes, or the text's end where an attribute never closes.
    Unread(usize),
}

/// The offset of what stands behind the attributes from `at` on in masked `code`: each `#`
/// and `[`, with blanks between them, is read to its matching `]`, and blanks between the
/// attributes are passed over. The text's end where an attribute never closes.
fn behind_attributes(code: &str, mut at: usize) -> usize {
    loop {
        let rest = code[at..].trim_start_matches(blanks);
        let bracket = rest
            .strip_prefix('#')
            .map(|rest| rest.trim_start_matches(blanks));
        let Some(bracket) = bracket.filter(|rest| rest.starts_with('[')) else {
            return code.len() - rest.len();
        };
        match balancing(code.as_bytes(), code.len() - bracket.len()) {
            Some(close) => at = close + 1,
            None => return code.len(),
        }
    }
}

/// `placed_run` reads the run of outer attributes that one item owns, from line start `at` in
/// masked `code`. The run is whole where an item may start at `at` ([`item_starts_at`]), each of
/// its attributes opens with `#[` behind spaces and tabs and runs to its matching `]`, and
/// [`feed`] matches behind that bracket, so an attribute may span lines and ends its last
/// line. A line that [`feed`] matches from its start belongs to the run. Every other run is
/// [`Run::Unread`]: one whose head stands ahead of `at`, behind an attribute or a qualifier
/// there, one with an attribute that never
/// closes, and one with a token behind an attribute's closing bracket on its line.
fn placed_run(code: &str, mut at: usize) -> Run {
    let bytes = code.as_bytes();
    if !item_starts_at(code, at) {
        return Run::Unread(behind_attributes(code, at));
    }
    let mut test = false;
    loop {
        let open = indented(bytes, at);
        if bytes[open..].starts_with(b"#[") {
            let Some(close) = balancing(bytes, open) else {
                return Run::Unread(code.len());
            };
            test |= &bytes[open..=close] == b"#[test]";
            match feed(bytes, close + 1) {
                Some(end) => at = end + 1,
                None => return Run::Unread(behind_attributes(code, close + 1)),
            }
        } else if let Some(blank) = feed(bytes, at) {
            at = blank + 1;
        } else {
            return Run::Owned(at, test);
        }
    }
}

/// `placed_header` matches a function header at offset `at` of masked `code`, behind spaces
/// and tabs, and returns the end of its name and the spelling [`listed_name`] gives the
/// name's token in `source`: the one name [`lists`] accepts that token for, or `None` for a
/// token it accepts under no name.
fn placed_header(source: &str, code: &str, at: usize) -> Option<(usize, Option<String>)> {
    let word = at + LITERAL.find(code.get(at..)?)?.end();
    let (raw, written) = identifier(source.get(word..)?)?;
    let end = word + 2 * usize::from(raw) + written.len();
    Some((end, listed_name(&source[word..end])))
}

/// `body_of` returns the offset of the brace that opens the body of the function whose name
/// ends at `named` in masked `code`, and the offset behind the body. The body opens at the
/// first `{` outside every `()`, `[]` and `<>` group
/// of the signature that opens no macro's input ([`macro_input`]): the braces of a type
/// macro's call in the signature are passed over as one block. `->` preserves the group stack. A `)` or `]` pops consecutive `<`
/// openers and then the next `(` or `[` opener. `body_of` skips each brace block inside a
/// group. It returns `None` at a `;` outside every group, at a `)` or `]` on an empty stack
/// and for an unclosed block.
fn body_of(code: &str, named: usize) -> Option<(usize, usize)> {
    let bytes = code.as_bytes();
    let mut opened = Vec::new();
    let mut at = named;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'{' if opened.is_empty() && !macro_input(code, at) => {
                return Some((at, closing(code, at)?));
            }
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

/// One function at the outer depth of a placed scope, as [`placed_functions`] reads it.
pub(super) struct Function {
    /// The line start the function's run of attributes opens at.
    start: usize,
    /// The start of the header's line behind an owned run, and the offset of the item behind
    /// a run the reader does not read.
    header: usize,
    /// Whether an owned run holds a direct `#[test]`.
    test: bool,
    /// Whether [`placed_run`] reads the run whole.
    owned: bool,
    /// The brace that opens the body and the offset behind the body, where one stands.
    body: Option<(usize, usize)>,
}

/// The functions of a placed scope under the name libtest lists each by.
pub(super) type Functions = HashMap<String, Vec<Function>>;

/// `placed_functions` reads each function at the outer depth of `source` once and returns
/// them by the name [`listed_name`] gives each, in source order under a name. `code` is the
/// masked code of `source`, `modules` its inline module spans and `groups` its outermost
/// delimiter groups. A function starts at a line start outside every group and module span,
/// and the read goes on behind its body. A function whose name token lists under no spelling
/// stands under no name.
pub(super) fn placed_functions(
    source: &str,
    code: &str,
    modules: &[Range<usize>],
    groups: &[Range<usize>],
) -> Functions {
    let mut outside = outside(modules);
    let mut functions = Functions::new();
    let mut ended = 0;
    for start in std::iter::once(0).chain(code.match_indices('\n').map(|(i, _)| i + 1)) {
        if start < ended || !opens(&code[start..]) || !outermost(groups, start) || !outside(start) {
            continue;
        }
        let (header, test, owned) = match placed_run(code, start) {
            Run::Owned(header, test) => (header, test, true),
            Run::Unread(behind) => (behind, false, false),
        };
        let Some((named, listed)) = placed_header(source, code, header) else {
            ended = header + 1;
            continue;
        };
        let body = body_of(code, named);
        ended = body.map_or(named, |(_, end)| end);
        if let Some(listed) = listed {
            functions.entry(listed).or_default().push(Function {
                start,
                header,
                test,
                owned,
                body,
            });
        }
    }
    functions
}

/// `placed_items` returns spans and test flags for the functions that libtest lists as `name`
/// among `functions`, which [`placed_functions`] read from `source` with its masked `code`, in
/// source order. A function's span runs from the line start of its run to the
/// byte offset immediately after its body. `placed_items` hands `gate` the run of attributes
/// each function of the name owns, as the source writes it, and passes over a function the
/// gate's build does not compile.
///
/// One item owns one whole run of attributes. `placed_items` returns `None`, which refuses the
/// name for its test status and for its text, where a function that matches `name` stands
/// behind a run that [`placed_run`] does not read, or behind a run `gate` has no meaning for:
/// no later line of that run and no bare
/// header behind it is read as the item, and no other function of the name answers in its
/// place. A function of another name behind such a run is passed over whole. The same refusal
/// holds for a function of the name whose body opens with an inner attribute: an attribute
/// there can take the function out of a build, and the reader weighs none.
pub(super) fn placed_items(
    source: &str,
    code: &str,
    functions: &Functions,
    name: &str,
    gate: &mut Gate<'_>,
) -> Option<Vec<Placed>> {
    let mut items = Vec::new();
    for function in functions.get(name).into_iter().flatten() {
        if !function.owned {
            return None;
        }
        let Some((open, end)) = function.body else {
            continue;
        };
        let run = &source[function.start..function.header];
        match if run.trim().is_empty() {
            Some(true)
        } else {
            gate(run)
        } {
            Some(true) => {}
            Some(false) => continue,
            None => return None,
        }
        if inner_attributed(code, open) {
            return None;
        }
        items.push(Placed {
            span: function.start..end,
            test: function.test,
        });
    }
    Some(items)
}

/// Whether the brace at `open` in masked `code` opens the input of a macro's call: behind
/// blanks, `!` stands ahead of the brace, and ahead of the `!` the last character of the
/// name that ends the macro's path. A `!` behind anything else, as the never type behind
/// `->`, calls no macro.
fn macro_input(code: &str, open: usize) -> bool {
    let Some(path) = code[..open].trim_end_matches(spaces).strip_suffix('!') else {
        return false;
    };
    let name = path.trim_end_matches(spaces).chars().next_back();
    name.is_some_and(|last| last == '_' || unicode_ident::is_xid_continue(last))
}

/// Whether the first tokens behind the brace at `open` in masked `code`, blanks aside, open an
/// inner attribute: `#` and `!`, with blanks between them.
fn inner_attributed(code: &str, open: usize) -> bool {
    let rest = code[open + 1..].trim_start_matches(blanks);
    let marked = rest.strip_prefix('#');
    marked.is_some_and(|rest| rest.trim_start_matches(blanks).starts_with('!'))
}

/// Whether the function whose name ends at `named` in masked `code` has a body that opens
/// with an inner attribute: `#` and `!` behind the body's brace, with blanks between them.
/// An attribute there can take the function out of a build, and the run above the header
/// does not hold it.
pub(crate) fn body_opens_inner(code: &str, named: usize) -> bool {
    body_of(code, named).is_some_and(|(open, _)| inner_attributed(code, open))
}

/// `live_text` returns `item`, the text of one function from the line start of its run of
/// attributes through its body, as the build reads it for a control's violation: each
/// comment is blank, so a violation's words in a comment are no text of the function, and a
/// string literal keeps its text, as an assertion's message does. The answer keeps the
/// length and the line feeds of `item`.
///
/// `None` where the body holds an attribute that names `cfg` behind the run the header
/// owns, on a statement, an expression or a nested item: what stands below such an attribute
/// is compiled in some builds alone, the reader weighs no attribute of a body, and a text
/// taken from the function could be one the lane's build never compiles. The blanks between
/// the tokens that open an attribute are the lexer's ([`blanks`]).
#[cfg(target_os = "linux")]
pub(crate) fn live_text(item: &str) -> Option<String> {
    let masked = rust_text::code(item);
    let body = run_end(&masked);
    let mut at = body;
    while let Some(found) = masked[at..].find('#') {
        let open = at + found;
        let rest = masked[open + 1..].trim_start_matches(blanks);
        let rest = rest.strip_prefix('!').unwrap_or(rest);
        let rest = rest.trim_start_matches(blanks);
        at = open + 1;
        if !rest.starts_with('[') {
            continue;
        }
        let bracket = masked.len() - rest.len();
        let close = balancing(masked.as_bytes(), bracket).unwrap_or(masked.len() - 1);
        let inside = &masked[bracket..=close];
        let gated = |word: &str| {
            let mut named = inside.match_indices(word);
            named.any(|(start, _)| word_edges(inside, start, start + word.len()))
        };
        if gated("cfg") || gated("cfg_attr") {
            return None;
        }
    }
    let mut live = item.to_owned();
    for (kind, start, end) in rust_text::lexemes(item) {
        if kind == rust_text::Lexeme::Comment {
            live.replace_range(start..end, &rust_text::blank(&item[start..end]));
        }
    }
    Some(live)
}
