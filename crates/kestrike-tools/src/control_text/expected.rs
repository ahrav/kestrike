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
//! The text is the reader's. A root holds each included sibling that the reader splices in the
//! place of its `include!` call, with no mark of where the file starts or ends: an attribute on
//! the call reads as one of the file's first function where no other code stands between them,
//! the file's own interpreter line stands as a line of the root and at no file's head, so an
//! attribute spelled on it is read and a comment it opens runs on, and a
//! line comment that ends the file with no line feed runs on
//! through the rest of the call's line. A carriage return with no line feed behind it, of a root
//! or a module file, stands in the text as a line feed, where the compiler ends no line comment
//! at one. The read rests on the case
//! `no_rust_source_of_the_workspace_s_crates_holds_a_lone_carriage_return`, which fails where a
//! Rust source below `crates` holds such a byte. The case also fails where a `#[path]` attribute
//! of such a source names another file than a `.rs` file below `crates` or spells its path with
//! a backslash, which the compiler can decode and the reader takes as written, where a Rust
//! source other than the root of a crate opens with an interpreter line, where the interpreter
//! line of a crate's root opens a comment or a literal that runs on below it, and where a link
//! to a directory stands there, so a root or a module file that those sources name is a source
//! the case reads. Two kinds of module file stay outside it: one that a `#[path]` attribute of
//! an included sibling of another extension names, and one below an inline module whose own
//! `#[path]` names a directory. An offset of a scope's masked code is the same offset of its
//! text.
//!
//! [`Reader::own_text`] gives the part of the reader's item that is the function's own. The
//! item of a declaration with no body runs on through the first block behind it, which is a
//! later item's, and that method ends it where the declaration ends.

use std::ffi::OsStr;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use unicode_ident::{is_xid_continue, is_xid_start};

use super::Reader;
use super::cfg::cfg_value;
use super::items::{attribute_run, headers};
use crate::classes::compiled;
use crate::ownership::PathError;
use crate::production_text::closing;
use crate::rust_text::{self, Lexeme};
use crate::rust_tokens::{interpreted, is_white, shebang_end};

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
    /// attributes, inside a `cfg_attr`, or in an inner attribute at the head of the body. A
    /// reader also gives this answer for one definition that stands at several places where
    /// this read gives two answers, as a text at one place and none at another, behind an
    /// interpreter line where the read cannot place the selected function in the text the
    /// compiler reads, and where the search for the function's body ends with none behind
    /// macro syntax.
    Unreadable,
}

const SHOULD_PANIC: &str = "should_panic";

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
/// body. White space and comments between two attributes are passed over. The compiler
/// discards the interpreter line of a file's head ahead of its lexer, where the reader's mask
/// reads the line, so a comment or a literal that the line opens runs on through the lines
/// below in that mask alone. Behind such a line the read masks the text again and blanks the
/// line, which then holds no attribute and ends the run. The interpreter line of an included
/// file stands at no file's head in its root, so the read takes it for a line of the root; the
/// case of the workspace's sources fails where a Rust source that is no root of a crate opens
/// with one. It gives what the one
/// outer attribute that names `should_panic` says, [`ExpectedPanic::NoText`] where none names
/// it, and [`ExpectedPanic::Unreadable`] where two name it or an inner attribute does, and
/// where the search for the body ends with none behind macro syntax ([`Body::Unresolved`]). The
/// reader selects the item in its own mask. Behind an interpreter line the read also gives
/// [`ExpectedPanic::Unreadable`] where the two masks differ on the item from its header on, or
/// where the run of attributes ends at code that the reader's mask shows blank in a part, from
/// the last `;`, `{`, `}` or `]` ahead of it on: the function
/// the compiler reads there is then not known to be the one the reader selected. It gives the
/// same answer where one of the two masks shows an `fn` or a `mod` keyword or the word
/// `include` below that line that
/// the other blanks: such a keyword can open a place of the function or a module on the way
/// to it that the reader did not take or took alone, and the word can open an `include!` call
/// of a root that the reader did not take. A call that the reader took is spliced ahead of this
/// read and leaves the word in neither mask, so a call that the reader alone takes is not seen
/// here. The read
/// holds the text of the selected
/// scope: a place that such a line hides in the text of a module above it, behind a `mod` line
/// or an `include!` call there, is not seen here.
/// The rule of a file's head holds for a `source` that opens a file, which `opens_file` says:
/// the body of an inline module opens none, so the compiler discards no line of it.
pub(super) fn expected_panic(
    source: &str,
    code: &str,
    item: Range<usize>,
    opens_file: bool,
) -> ExpectedPanic {
    // The reader's mask made the item's span, so the item's run of one-line attributes is
    // counted in that mask. Behind an interpreter line the second mask can show a line of that
    // run blank, as the end of a comment, and the attributes are read there from the header up.
    let header = item.start + attribute_run(&code[item.clone()]);
    let line = shebang_end(source);
    let behind = (opens_file && interpreted(source))
        .then(|| " ".repeat(line) + &rust_text::code(&source[line..]));
    let read = behind.as_deref().unwrap_or(code);
    if behind.is_some()
        && (read[header..item.end] != code[header..item.end]
            || !same_items(&read[line..], &code[line..]))
    {
        return ExpectedPanic::Unreadable;
    }
    let unread = match body_open(source, read, header) {
        Body::Opens(open) => inner_names(read, open + 1),
        Body::Ends(_) => false,
        Body::Unresolved => true,
    };
    if unread {
        return ExpectedPanic::Unreadable;
    }
    // The header's line can open with the end of a block comment, which the mask blanks. The
    // scan starts at the header's first token, so each gap it reads holds its comments whole.
    let token = read.len() - read[header..].trim_start_matches(is_white).len();
    let spans = outer_attributes(source, read, token);
    // Code that ends the run can be a qualifier of the header, which the reader did not take
    // into the item where its mask shows a part of it blank. A qualifier holds no `;`, `{`, `}`
    // or `]`, so behind an interpreter line the two masks are compared from the last of those
    // ahead of the run's end, and at the byte that ends the run, which can be such a `]`.
    let above = spans.last().map_or(token, |span| span.start);
    let ended = read[..above].trim_end_matches(is_white).len();
    if behind.is_some() && ended > 0 {
        let last = read[line..ended].rfind([';', '{', '}', ']']);
        let from = last.map_or(line, |at| line + at + 1);
        let end = ended - 1;
        if read[from..ended] != code[from..ended] || read.as_bytes()[end] != code.as_bytes()[end] {
            return ExpectedPanic::Unreadable;
        }
    }
    let mut said = spans
        .into_iter()
        .filter_map(|span| attribute(source, read, span));
    match (said.next(), said.next()) {
        (None, _) => ExpectedPanic::NoText,
        (Some(one), None) => one,
        (Some(_), Some(_)) => ExpectedPanic::Unreadable,
    }
}

/// Whether two masks of one text show the keywords `fn` and `mod` and the word `include` at the
/// same offsets: whether
/// each of them that one mask shows as a word of its own stands in the other as well.
fn same_items(read: &str, code: &str) -> bool {
    let shown = |mask: &str, other: &str| {
        ["fn", "mod", "include"].into_iter().all(|word| {
            mask.match_indices(word).all(|(at, _)| {
                let end = at + word.len();
                other.as_bytes()[at..end] == *word.as_bytes()
                    || mask[..at].ends_with(is_xid_continue)
                    || mask[end..].starts_with(is_xid_continue)
            })
        })
    };
    shown(read, code) && shown(code, read)
}

impl Reader<'_> {
    /// `own_text` gives the part of the item that [`Reader::control_text`] gives for `test` in
    /// `crate_name` which is the function's own: the whole item where the function's body
    /// opens in it, and the item up to the end of the declaration where the search for the body
    /// ends in it with none. The item of such a declaration runs on through
    /// the first block behind it, which is a later item's, and this text holds no part of that
    /// item. Behind macro syntax the end is not known and the item
    /// stays whole; [`Reader::expected_panic`] gives the unreadable answer for it.
    ///
    /// The item is masked on its own, where the reader selected it in the mask of its scope.
    /// The two differ where the item's first line opens with the end of a block comment or of
    /// a literal that opens above it, which the scope's mask blanks: the search could start in
    /// that text and pass the declaration's end. So the text is empty where the item's own
    /// mask does not show the function's header at the item's start, and a `violation` stands
    /// in no part of it; [`Reader::declares_test`] reads such an item as no test.
    ///
    /// # Errors
    ///
    /// Propagates the path and error of a failed [module lookup](super::module_scopes).
    pub fn own_text(&mut self, test: &str, crate_name: &OsStr) -> Result<String, PathError> {
        let mut item = self.control_text(test, crate_name)?;
        let name = test.rsplit("::").next().unwrap_or(test);
        let code = rust_text::code(&item);
        let shown = headers(&item, &code, name);
        if shown.first().is_none_or(|header| header.start > 0) {
            item.clear();
        } else if let Body::Ends(end) = body_open(&item, &code, attribute_run(&code)) {
            item.truncate(end);
        }
        Ok(item)
    }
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
fn outer_attributes(source: &str, code: &str, mut at: usize) -> Vec<Range<usize>> {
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
        if names(&list[..close]) {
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

/// Whether `code`, the masked code of an attribute, holds `should_panic` as an identifier of its
/// own that no `::` precedes, plain or raw. A path that only ends in the word, as
/// `kani::should_panic` or `kani::r#should_panic`, names another attribute, and so does a longer
/// identifier that holds the word. The word counts at every place of the attribute, since an
/// attribute inside `cfg_attr` is one of its arguments: so it also counts as an argument of
/// another attribute, as in `cfg(not(should_panic))`, which the read then calls unreadable. The
/// test is of the word's edges in the masked text, where the quoted span of a string or a char
/// literal is blank and its suffix is not: the word as the suffix of such a literal counts as
/// well, and behind the digits of a number, which the mask shows, it does not.
fn names(code: &str) -> bool {
    code.match_indices(SHOULD_PANIC).any(|(at, word)| {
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
    if !names(written) {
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
