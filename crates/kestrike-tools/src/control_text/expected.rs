//! [`expected_panic`] reads what the attributes of one `fn` say of the panic its test expects.
//!
//! The read takes every attribute from the scope's own text and expands no macro, so it does not
//! see a `should_panic` that only an expansion adds, and it reads a written one that an
//! expansion takes away: its answer is of the source as written. It reaches the attributes of
//! the reader's
//! item and those directly above the item's first line, and the inner attributes at the head of
//! the function's body, which opens at the first `{` behind the header that stands outside the
//! brackets of the signature and behind no macro's name. Among those, a `should_panic` in a form
//! the read does not take gives [`ExpectedPanic::Unreadable`] and never reads as no attribute,
//! and so does a search for the body that ends with none behind macro syntax, where a macro
//! makes the function from what the read holds.
//! Other code between an attribute and the function's header ends the run, and an attribute
//! above it is not read. `const` or `extern "C"` on a line of its own is such code; `pub` and
//! `async` on a line of their own belong to the header, so the attributes above them are read.
//!
//! The text is the reader's. A lookup from one root, by which the catalog reads, refuses a
//! file whose text it cannot hold as the compiler reads it: one with a carriage return that no
//! line feed follows, and one in which the compiler reads an `r` ahead of a quote into the
//! token ahead of it and the reader's mask does not. The interpreter line of each file is blank
//! in it, as the compiler discards the first line of a file that opens with `#!` and no `[`, so
//! nothing spelled on it is read and nothing opens on it. It takes a module's file and an
//! included sibling where it reads the name as the
//! compiler does, and otherwise takes no function through them. A root holds each sibling that
//! the reader splices in the place of its `include!` call, and an outer attribute on the call
//! refuses the root.
//!
//! An offset of a scope's masked code is the same offset of its text.
//!
//! [`Reader::own_text_in`] gives the part of the reader's item that is the function's own. The
//! item of a declaration with no body runs on through the first block behind it, which is a
//! later item's, and that method ends it where the declaration ends.
//!
//! [`Reader::own_text_in`]: super::Reader::own_text_in

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use unicode_ident::{is_xid_continue, is_xid_start};

use super::cfg::cfg_value;
use super::items::{attribute_run, placed_header};
use crate::classes::compiled;
use crate::production_text::closing;
use crate::rust_text::{self, Lexeme};
use crate::rust_tokens::is_white;

/// What the attributes of a test's `fn` say of the text its panic must hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpectedPanic {
    /// The read finds no `should_panic` among the attributes it reaches, or the bare
    /// `#[should_panic]`, which names no text. A reader also gives this answer for an id that
    /// selects no `fn`.
    NoText,
    /// The text of the one `#[should_panic(expected = "...")]`, as the compiler decodes its
    /// literal.
    Text(String),
    /// `should_panic` stands in another form: in an outer attribute of another shape, in two
    /// attributes, inside a `cfg_attr`, or in an inner attribute at the head of the body. The
    /// read also gives this answer where the
    /// search for the function's body ends with none behind macro syntax.
    Unreadable,
}

const SHOULD_PANIC: &str = "should_panic";

const IGNORE: &str = "ignore";

/// What one outer attribute of a test's `fn` says of `ignore`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ignore {
    /// A direct `ignore`, bare or with a reason: libtest leaves the test out of each run
    /// that selects no ignored test.
    Always,
    /// A `cfg_attr` that applies `ignore` where the predicate held here holds: the
    /// predicate as the source writes it, with each comment blank.
    Under(String),
    /// A `cfg_attr` that names `ignore` among what it applies in another form, as inside a
    /// second `cfg_attr`: the read does not say in which build the test is ignored.
    Unread,
}

/// One attribute whose path is the word alone: bare, or with `expected` and the blanked place
/// of its value, which the one group holds, and an optional comma behind it. Between two of its
/// tokens stands the white space of the compiler's lexer alone, which [`is_white`] of the token
/// reader states. The mask blanks a comment and the quoted span of a literal with two of those
/// characters, the space and the line feed; a literal's prefix and suffix stay as written, so
/// a prefix such as the `b` of a byte string breaks the shape.
static SHAPE: LazyLock<Regex> = LazyLock::new(|| {
    let class: String = ('\0'..=char::MAX)
        .filter(|c| is_white(*c))
        .map(|white| format!(r"\x{{{:x}}}", u32::from(white)))
        .collect();
    compiled(&format!(
        r"\A#{GAP}*\[{GAP}*{SHOULD_PANIC}{GAP}*(?:\({GAP}*expected{GAP}*=({GAP}*)(?:,{GAP}*)?\){GAP}*)?\]\z",
        GAP = format_args!("[{class}]")
    ))
});

/// `expected_panic` reads the `fn` item at `item` of the scope text `source`, whose masked code
/// is `code`: its outer attributes, those of the item's own run of one-line attributes and each
/// attribute directly above the item's first line, and the inner attributes at the head of its
/// body. White space and comments between two attributes are passed over. The source is one the
/// strict read gives, with the interpreter line of each file blank. The read gives
/// what the one
/// outer attribute that names `should_panic` says, [`ExpectedPanic::NoText`] where none names
/// it, and [`ExpectedPanic::Unreadable`] where two name it or an inner attribute does, and
/// where the search for the body ends with none behind macro syntax ([`Body::Unresolved`]).
pub(super) fn expected_panic(source: &str, code: &str, item: Range<usize>) -> ExpectedPanic {
    let header = item.start + attribute_run(&code[item]);
    let unread = match body_open(source, code, header) {
        Body::Opens(open) => inner_names(code, open + 1),
        Body::Ends(_) => false,
        Body::Unresolved => true,
    };
    if unread {
        return ExpectedPanic::Unreadable;
    }
    // The header's line can open with the end of a block comment, which the mask blanks. The
    // scan starts at the header's first token, so each gap it reads holds its comments whole.
    let token = code.len() - code[header..].trim_start_matches(is_white).len();
    let mut said = outer_attributes(source, code, token)
        .into_iter()
        .filter_map(|span| attribute(source, code, span));
    match (said.next(), said.next()) {
        (None, _) => ExpectedPanic::NoText,
        (Some(one), None) => one,
        (Some(_), Some(_)) => ExpectedPanic::Unreadable,
    }
}

/// `ignores` reads the outer attributes of the `fn` item at `item` of the scope text
/// `source`, whose masked code is `code`, as [`expected_panic`] reaches them, and returns
/// what each one that applies `ignore` says, the nearest to the header first. The word in
/// a comment or a literal is no code, and the word as an argument of another attribute
/// than `cfg_attr` applies nothing.
pub(super) fn ignores(source: &str, code: &str, item: Range<usize>) -> Vec<Ignore> {
    let header = item.start + attribute_run(&code[item]);
    let token = code.len() - code[header..].trim_start_matches(is_white).len();
    let spans = outer_attributes(source, code, token).into_iter();
    spans
        .filter_map(|span| ignore(source, code, span))
        .collect()
}

/// What the attribute at `span` says of `ignore`, and `None` where it applies none.
fn ignore(source: &str, code: &str, span: Range<usize>) -> Option<Ignore> {
    let written = &code[span.clone()];
    if !names(written, IGNORE) {
        return None;
    }
    // The list between the attribute's brackets, and where it starts in the scope.
    let open = written.find('[')? + 1;
    let list = written[open..].strip_suffix(']')?;
    let path = list.trim_start_matches(is_white);
    let word = path.find(|c| !is_xid_continue(c)).unwrap_or(path.len());
    let behind = path[word..].trim_start_matches(is_white);
    match &path[..word] {
        IGNORE if !behind.starts_with("::") => Some(Ignore::Always),
        "cfg_attr" if behind.starts_with('(') => {
            // The list of the `cfg_attr` stands between its parentheses, which end the
            // attribute; `behind` runs from the `(` to the attribute's `]`.
            let inner = &behind[1..];
            let mut depth = 1_usize;
            let close = inner.bytes().position(|byte| {
                depth += usize::from(byte == b'(');
                depth -= usize::from(byte == b')');
                depth == 0
            });
            let whole = close.filter(|&close| inner[close + 1..].trim_matches(is_white).is_empty());
            let Some(close) = whole else {
                return Some(Ignore::Unread);
            };
            let from = span.end - 1 - inner.len();
            let mut parts = arguments(code, from..from + close).into_iter();
            let predicate = parts.next()?;
            let applied: Vec<&str> = parts
                .map(|part| code[part].trim_matches(is_white))
                .collect();
            let direct = |part: &&str| {
                part.strip_prefix(IGNORE).is_some_and(|tail| {
                    !tail.starts_with(is_xid_continue)
                        && !tail.trim_start_matches(is_white).starts_with("::")
                })
            };
            if applied.iter().any(direct) {
                let mut text = source[predicate.clone()].to_owned();
                for (kind, start, end) in rust_text::lexemes(&source[predicate]) {
                    if kind == Lexeme::Comment {
                        let blank = rust_text::blank(&text[start..end]);
                        text.replace_range(start..end, &blank);
                    }
                }
                return Some(Ignore::Under(text));
            }
            let named = applied.iter().any(|part| names(part, IGNORE));
            named.then_some(Ignore::Unread)
        }
        _ => None,
    }
}

/// The spans of the arguments of a list, the part `within` of the masked code `code`
/// between the list's parentheses: the text between two commas that stand outside every
/// group of the list.
fn arguments(code: &str, within: Range<usize>) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let (mut depth, mut start) = (0_usize, within.start);
    for (at, byte) in code[within.clone()].bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                found.push(start..within.start + at);
                start = within.start + at + 1;
            }
            _ => {}
        }
    }
    found.push(start..within.end);
    found
}

/// `own_text` gives the part of `item`, the reader's item of the `fn` that libtest lists as `name`,
/// that is the function's own. The item is masked on its own. The answer is empty where that mask does not
/// show the function's header at the item's start, the item up to the end of the declaration
/// where the search for the body ends with none behind a header of plain tokens
/// ([`Body::Ends`]), and the whole item where the body opens or the search ends behind macro
/// syntax.
pub(super) fn own_text(mut item: String, name: &str) -> String {
    let code = rust_text::code(&item);
    let header = attribute_run(&code);
    let shown = placed_header(&item, &code, header).and_then(|(_, listed)| listed);
    if shown.as_deref() != Some(name) {
        item.clear();
    } else if let Body::Ends(end) = body_open(&item, &code, header) {
        item.truncate(end);
    }
    item
}

/// Where the search for the body of a `fn` ends.
enum Body {
    /// At the `{` that opens the body.
    Opens(usize),
    /// At this offset with no body, behind a header of plain tokens: the declaration has none,
    /// and its own text ends ahead of the offset.
    Ends(usize),
    /// With no body, behind macro syntax: a macro makes the function from what the search
    /// read, so neither a body nor its absence is known.
    Unresolved,
}

/// Where the search for the body of the `fn` whose header starts at `from` in `code`, the
/// masked code of `source`, ends. The body opens at the first `{` behind the header that stands
/// outside every `(..)`, `[..]` and `<..>` of the signature and behind no macro's name. A `{`
/// inside one of those groups, as the block of an array's length or of a const argument, and
/// the input of a macro call are passed over with what they hold. The item's span ends with the
/// first block of all, so the body can open behind its end.
///
/// The search ends with no body where a `;` outside every `(..)` and `[..]` ends the
/// declaration, where a `)`, a `]` or a `}` that the header did not open closes what holds the
/// declaration, as the input of a macro call, where the header of another named function stands
/// outside every `(..)` and `[..]` ahead of a body, where a `,` outside every `(..)`, `[..]`
/// and `<..>` ends the declaration, as one of a macro's input that a comma ends, and where
/// the text ends first. The end is the offset of that delimiter or keyword, or the length of
/// the text.
///
/// Ahead of the word `where` a signature holds a comma inside its groups alone, so one outside
/// them ends the declaration. Behind it a comma is the clause's own where a bound follows, a
/// `:` outside those groups that is no half of a `::` and stands ahead of the next such comma
/// and of the `{`, or where white space alone parts it from the `{`, which then opens the
/// body. Every other comma behind `where` ends the declaration, and the end is that comma:
/// the search does not take the block of what follows it for the body. The test is of the `:`
/// alone, so an item of a macro's input whose header holds one outside its groups, as a trait
/// with a supertrait, reads as a bound behind such a comma.
///
/// Such an end shows a declaration with no body ([`Body::Ends`]) behind a header of plain
/// tokens alone. Where a `$` stands ahead of it, as of a metavariable or of a repetition, whose
/// separator can be the comma that ends the search, or where the `fn` of a named function is
/// the suffix of a literal or the name of a lifetime, a macro reads the header and can make the
/// function's body of what stands behind the end: the answer is [`Body::Unresolved`].
fn body_open(source: &str, code: &str, from: usize) -> Body {
    let bytes = code.as_bytes();
    let (mut groups, mut angles) = (0_usize, 0_usize);
    let (mut named, mut clause, mut unresolved) = (false, false, false);
    // The comma of the `where` clause that no bound stands behind yet.
    let mut comma = None;
    // Whether a body can open at `at`: behind such a comma, across white space alone.
    let direct = |comma: Option<usize>, at: usize| {
        comma.is_none_or(|comma| code[comma + 1..at].trim_start_matches(is_white).is_empty())
    };
    let mut at = from;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'$' => unresolved = true,
            b'(' | b'[' => groups += 1,
            b')' | b']' if groups == 0 => break,
            b')' | b']' => groups -= 1,
            // Each `{` of the header is passed over with its block, so this one closes another.
            b'}' => break,
            b';' if groups == 0 => break,
            // Ahead of a `where` clause a signature holds a comma inside its groups alone, and
            // behind one that no bound follows a second comma is no comma of the clause.
            b',' if groups == 0 && angles == 0 => {
                if !clause || comma.is_some() {
                    break;
                }
                comma = Some(at);
            }
            // A bound behind a comma of the clause; the `:` of a path's `::` is none.
            b':' if groups == 0 && angles == 0 => {
                if !code[..at].ends_with(':') && !code[at + 1..].starts_with(':') {
                    comma = None;
                }
            }
            b'w' if groups == 0 && word_at(code, at, "where") => clause = true,
            // The header's own `fn` and name come first; a second names another function. The
            // mask blanks a literal up to its suffix and shows a lifetime whole, so the text
            // says whether the word ends one of the two, which is no keyword.
            b'f' if groups == 0 && named_fn(code, at) => {
                unresolved |= source[..at].ends_with(['"', '\'', '#']);
                if named {
                    break;
                }
                named = true;
            }
            b'<' if groups == 0 => angles += 1,
            // The `>` of the arrow ahead of a return type closes no `<`.
            b'>' if groups == 0 && !code[..at].ends_with('-') => angles = angles.saturating_sub(1),
            b'{' if groups > 0 || angles > 0 || macro_call(&code[..at]) => {
                at = closing(code, at).unwrap_or(code.len());
                continue;
            }
            b'{' if direct(comma, at) => return Body::Opens(at),
            b'{' => break,
            _ => {}
        }
        at += 1;
    }
    if unresolved {
        Body::Unresolved
    } else {
        Body::Ends(comma.unwrap_or(at))
    }
}

/// Whether `word` stands at `at` of `code` as a word of its own, plain and not raw.
fn word_at(code: &str, at: usize, word: &str) -> bool {
    let head = &code[..at];
    code[at..].strip_prefix(word).is_some_and(|tail| {
        !head.ends_with(is_xid_continue)
            && !head.ends_with('#')
            && !tail.starts_with(is_xid_continue)
    })
}

/// Whether the keyword `fn` stands at `at` of `code` with a name behind it: the word on its
/// own, plain and not raw, white space, and the first character of an identifier. The type of
/// a function pointer is `fn` with a `(` behind it and names none.
fn named_fn(code: &str, at: usize) -> bool {
    word_at(code, at, "fn") && {
        let tail = &code[at + 2..];
        let name = tail.trim_start_matches(is_white);
        name.len() < tail.len() && name.starts_with(|first| first == '_' || is_xid_start(first))
    }
}

/// Whether `head` ends in the name and the `!` of a macro call, whose input follows. The name
/// is a run of characters that continue an identifier, plain or behind `r#`; the test asks no
/// first character of an identifier. The `!` of the never type follows none: it stands behind an
/// arrow, behind the `&` of a reference, behind a lifetime, plain or raw, or behind the `const`
/// or `mut` of a pointer or a reference.
fn macro_call(head: &str) -> bool {
    let Some(path) = head.trim_end_matches(is_white).strip_suffix('!') else {
        return false;
    };
    let path = path.trim_end_matches(is_white);
    let ahead = path.trim_end_matches(is_xid_continue);
    let name = &path[ahead.len()..];
    let raw = ahead.strip_suffix("r#");
    let qualifier = ["const", "mut"].contains(&name) && raw.is_none();
    !name.is_empty() && !qualifier && !raw.unwrap_or(ahead).ends_with('\'')
}

/// Each string and char literal of `source`, as its kind and its span there. The mask blanks
/// the quoted span of a literal as it blanks a comment, so a gap of the masked code can hold
/// either.
fn literals(source: &str) -> impl Iterator<Item = (Lexeme, usize, usize)> {
    let lexemes = rust_text::lexemes(source).into_iter();
    lexemes.filter(|(kind, ..)| *kind != Lexeme::Comment)
}

/// The span of each outer attribute of the run that ends at `at` in `code`, the masked code of
/// `source`, the nearest first. White space and comments between two attributes are passed
/// over. An inner attribute, a literal and every other code end the run, and so does a literal
/// between a `#` and the list behind it, which then make no attribute.
pub(crate) fn outer_attributes(source: &str, code: &str, mut at: usize) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    loop {
        let end = code[..at].trim_end_matches(is_white).len();
        if !code[..end].ends_with(']') || literals(&source[end..at]).next().is_some() {
            return found;
        }
        let Some(open) = pair(code.as_bytes(), end - 1) else {
            return found;
        };
        let sign = code[..open].trim_end_matches(is_white);
        if !sign.ends_with('#') || literals(&source[sign.len()..open]).next().is_some() {
            return found;
        }
        at = sign.len() - 1;
        found.push(at..end);
    }
}

/// Whether an inner attribute of the run that starts at `at` in `code`, the head of a block,
/// names `should_panic`.
fn inner_names(code: &str, at: usize) -> bool {
    let mut rest = code[at..].trim_start_matches(is_white);
    loop {
        let list = rest
            .strip_prefix('#')
            .and_then(|sign| sign.trim_start_matches(is_white).strip_prefix('!'))
            .map(|mark| mark.trim_start_matches(is_white))
            .filter(|list| list.starts_with('['));
        let Some(list) = list else {
            return false;
        };
        let Some(close) = pair(list.as_bytes(), 0) else {
            return false;
        };
        if names(&list[..close], SHOULD_PANIC) {
            return true;
        }
        rest = list[close + 1..].trim_start_matches(is_white);
    }
}

/// The index of the bracket that pairs with the one `bytes` holds at `at`: behind a `[`, ahead
/// of a `]`. `None` where the text ends first.
fn pair(bytes: &[u8], at: usize) -> Option<usize> {
    let forward = bytes[at] == b'[';
    let mut depth = 0_isize;
    let mut index = at;
    loop {
        match *bytes.get(index)? {
            b'[' => depth += 1,
            b']' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(index);
        }
        index = if forward {
            index + 1
        } else {
            index.checked_sub(1)?
        };
    }
}

/// Whether `code`, the masked code of an attribute, holds `word`, `should_panic` or `ignore`,
/// as an identifier of its
/// own that no `::` precedes, plain or raw. A path that only ends in the word, as
/// `kani::should_panic` or `kani::r#should_panic`, names another attribute, and so does a longer
/// identifier that holds the word. The word counts at every place of the attribute, since an
/// attribute inside `cfg_attr` is one of its arguments: so it also counts as an argument of
/// another attribute, as in `cfg(not(should_panic))`, which the read then calls unreadable. The
/// test is of the word's edges in the masked text, where the quoted span of a string or a char
/// literal is blank and its suffix is not: the word as the suffix of such a literal counts as
/// well, and behind the digits of a number, which the mask shows, it does not.
fn names(code: &str, word: &str) -> bool {
    code.match_indices(word).any(|(at, word)| {
        let head = &code[..at];
        let head = head.strip_suffix("r#").unwrap_or(head);
        !head.ends_with(is_xid_continue)
            && !code[at + word.len()..].starts_with(is_xid_continue)
            && !head.trim_end_matches(is_white).ends_with("::")
    })
}

/// What the attribute at `span` says, and `None` where it does not name `should_panic`: the
/// bare attribute names no text, and every shape other than [`SHAPE`] is unreadable. The one
/// literal of an attribute that names a text is a string in the place of the value, which the
/// compiler decodes as `cfg_value` does; a literal at another place of the attribute, which the
/// mask shows as a gap, makes it unreadable.
fn attribute(source: &str, code: &str, span: Range<usize>) -> Option<ExpectedPanic> {
    let written = &code[span.clone()];
    if !names(written, SHOULD_PANIC) {
        return None;
    }
    let Some(found) = SHAPE.captures(written) else {
        return Some(ExpectedPanic::Unreadable);
    };
    let own = &source[span];
    let mut held = literals(own);
    Some(match (found.get(1), held.next(), held.next()) {
        (None, None, _) => ExpectedPanic::NoText,
        (Some(value), Some((Lexeme::String, start, end)), None)
            if value.start() <= start && end <= value.end() =>
        {
            cfg_value(&own[start..end]).map_or(ExpectedPanic::Unreadable, ExpectedPanic::Text)
        }
        _ => ExpectedPanic::Unreadable,
    })
}
