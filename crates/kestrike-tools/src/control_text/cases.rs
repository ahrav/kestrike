//! The table of cases of a target that runs its own harness. Such a target declares no `#[test]`
//! function for libtest: its root holds one table, `const CASES`, whose entries pair a case's
//! name with the function that runs it, and the target lists and runs those names itself. A
//! reader that asks whether such a target holds a cited case asks this table for the case
//! itself, and not the source for the same spelling.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::{UnicodeNormalization, is_nfc};

use crate::classes::{SPACE, compiled, word_edges};
use crate::rust_text::code;

use super::declarations::{VISIBLE, blank, blanks, inline_modules, visibility};
use super::generated::{KEYWORDS, attributed, starts_item};
use super::items::{identifier, listed_name};
use super::roots::LIMIT;

/// The head of the table's declaration in masked code, through its name, in the one
/// spelling the reader takes a table in. [`table`] counts the tables by their tokens.
static TABLE: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\bconst{SPACE}+CASES\b")));

/// A string literal that is the whole of a text: group 1 holds the marks of a raw literal, group
/// 2 the literal's text and group 3 the marks behind its closing quote.
static LITERAL: LazyLock<Regex> = LazyLock::new(|| compiled(r##"\A(?:r(#*))?"([^"\\]*)"(#*)\z"##));

const IDENTIFIER: &str = "[A-Za-z_][A-Za-z0-9_]*";

/// A name that is the whole of a text.
static NAME: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\A{IDENTIFIER}\z")));

/// The head of a `const` or `static` declaration in masked code, from its visibility through
/// the blanks ahead of its name. Group 1 holds the keyword, and the name is the identifier
/// behind the match, which [`declared`] takes as a token. The blanks between a
/// visibility and the keyword, behind the keyword and behind `mut` are the lexer's, so the
/// item starts at its visibility, and its name follows its keyword, in each spelling the
/// build reads as one.
static DECLARED: LazyLock<Regex> = LazyLock::new(|| {
    let blank = blank();
    compiled(&format!(
        r"(?:\b{}{blank}*)?\b(const|static){blank}+(?:mut{blank}+)?",
        visibility()
    ))
});

/// The head of a string constant's declaration at the start of a text of masked code, through
/// its `=`. Group 1 holds the constant's name. Masked code blanks the literal behind the `=`,
/// so [`constant`] reads the right-hand side from the match's end and trims it.
static STRING: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\Aconst{SPACE}+({IDENTIFIER}){SPACE}*:{SPACE}*&{SPACE}*(?:'static{SPACE}+)?str{SPACE}*="
    ))
});

/// `PATH_HEAD` matches a plain path at the start of masked input with what opens behind
/// it: group 1 holds the path and group 2 the `(` of its call or the `.` of a method call
/// on it, at the match's last byte.
static PATH_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A((?:::)?{IDENTIFIER}(?:::{IDENTIFIER})*){SPACE}*([(.])"
    ))
});

/// A `let` statement at the start of masked input.
static LET: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\Alet{SPACE}")));

/// The plain path at the start of masked `text` with what opens behind it, as
/// [`PATH_HEAD`] reads them; `None` where the path's first segment is a keyword other than
/// `crate`, `self` and `super`, which open a path. Such a keyword ahead of a `(` opens a
/// loop, a `match` or a restricted visibility and no call: behind the block or in the item
/// it opens, a statement that binds a name can stand with no `;` between them.
fn path_head(text: &str) -> Option<regex::Captures<'_>> {
    let head = PATH_HEAD.captures(text)?;
    let first = head[1].trim_start_matches("::").split("::").next()?;
    let opens = ["crate", "self", "super"].contains(&first) || !KEYWORDS.contains(&first);
    opens.then_some(head)
}

static WORD_CASES: LazyLock<Regex> = LazyLock::new(|| compiled(r"\bCASES\b"));

/// The offset behind the delimiter group that opens at `open` in masked `code`, where `open` is
/// a `(`, a `[` or a `{`: every delimiter between counts, so the group ends at its own closer.
/// `None` where no opener stands at `open` or the group never closes.
fn group_end(code: &str, open: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, byte) in code.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// `parts` returns half-open byte spans in masked `code[from..to]`, splitting on `separator`
/// at delimiter depth zero. `parts` includes the final span only if it contains a nonblank
/// character.
fn parts(code: &str, from: usize, to: usize, separator: u8) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let (mut depth, mut start) = (0_usize, from);
    for (at, byte) in code.bytes().enumerate().take(to).skip(from) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ if byte == separator && depth == 0 => {
                found.push((start, at));
                start = at + 1;
            }
            _ => {}
        }
    }
    if !code[start..to].trim().is_empty() {
        found.push((start, to));
    }
    found
}

/// The text of the string literal `written`, a cooked literal with no escape or a raw literal
/// that closes with the marks it opens with.
fn literal(written: &str) -> Option<&str> {
    let found = LITERAL.captures(written)?;
    let opened = found.get(1).map_or(0, |marks| marks.len());
    let closed = found.get(3).map_or(0, |marks| marks.len());
    (opened == closed).then(|| found.get(2).map_or("", |text| text.as_str()))
}

#[cfg(test)]
thread_local! {
    /// The bytes of masked code that [`declared`] has been handed on this thread: each
    /// call is one scan of a text for its declarations.
    static SCANNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `Declared` records the lookup state for one `const` or `static` name.
enum Declared<'a> {
    /// The name's single declaration: the offsets of its item and of its keyword, and the
    /// delimiter group open at the keyword.
    Once {
        item: usize,
        at: usize,
        group: usize,
    },
    Repeated,
    Bound(Option<&'a str>),
}

/// Each `const` or `static` declaration of `masked`, a text's masked code, in source order:
/// the name the compiler gives it, the identifier behind the keyword without its `r#` and
/// in NFC, the offset its item starts at, at its visibility, and its keyword. So
/// `static r#NAME` and a name that U+212A spells for `K` are declarations of the plain name.
///
/// A keyword heads a declaration where the declaration's colon follows its name. The
/// `const` of a pointer type has a type behind it and no colon: `*const r#NAME` declares
/// nothing, and a type of the name stands in another namespace than a constant of it. A
/// plain name behind the keyword and spaces counts without the colon as well, as it did
/// while a name was read as ASCII letters behind spaces, so no text that was refused for
/// such a name is taken for it: a constant beside a plain pointee of its name stays one
/// that is declared twice.
fn declared(masked: &str) -> impl Iterator<Item = (Cow<'_, str>, usize, regex::Match<'_>)> {
    #[cfg(test)]
    SCANNED.with(|read| read.set(read.get() + masked.len()));
    DECLARED.captures_iter(masked).filter_map(|declared| {
        let head = declared.get_match();
        let keyword = declared.get(1)?;
        let (raw, word) = identifier(&masked[head.end()..])?;
        let named = head.end() + 2 * usize::from(raw) + word.len();
        let behind = masked[named..].trim_start_matches(blanks);
        let declares = behind.starts_with(':') && !behind.starts_with("::");
        let marked = masked[keyword.end()..head.end()].contains(['\u{200e}', '\u{200f}']);
        let plain = !raw && !marked && word.is_ascii();
        if !declares && !plain {
            return None;
        }
        let name = match is_nfc(word) {
            true => Cow::Borrowed(word),
            false => Cow::Owned(word.nfc().collect()),
        };
        Some((name, head.start(), keyword))
    })
}

/// One declaration as [`declared`] gives it: its name, the offset of its item and its keyword.
type Named<'m> = (Cow<'m, str>, usize, regex::Match<'m>);

/// The head of the one table of `masked`, a text's masked code, as [`TABLE`] matches it:
/// the one declaration that the compiler names `CASES`, among `declarations`, the
/// declarations of [`declared`] for the code, where it is a `const` in the plain spelling.
/// A second one under the raw
/// name, or behind a blank of the lexer's that is no space, is a second table, and so is a
/// `static` of the name, which the compiler holds in the same namespace: beside either,
/// the text has no one table.
///
/// # Errors
///
/// A sentence for a text with no such table or with two.
fn table<'m>(masked: &'m str, declarations: &[Named<'m>]) -> Result<regex::Match<'m>, String> {
    let mut tables = declarations.iter().filter(|(name, ..)| name == "CASES");
    let plain = match (tables.next(), tables.next()) {
        (Some((_, _, keyword)), None) => {
            let at = keyword.start();
            TABLE
                .find_at(masked, at)
                .filter(|table| table.start() == at)
        }
        _ => None,
    };
    plain.ok_or_else(|| "declares no one table `const CASES`".to_owned())
}

/// `Constants` indexes one scope's `const` and `static` declarations by the name the
/// compiler gives each, from the one scan of [`declared`] that also found the scope's table.
struct Constants<'a> {
    text: &'a str,
    masked: &'a str,
    /// The delimiter group open at the table's `const`.
    group: usize,
    named: HashMap<Cow<'a, str>, Declared<'a>>,
}

/// `groups_at` returns one group id for each offset: the offset of the innermost opener
/// still open there, or a counter for depth zero that steps at each unmatched closer.
fn groups_at(code: &str, offsets: &[usize]) -> Vec<usize> {
    debug_assert!(offsets.is_sorted(), "the offsets ascend");
    let mut found = Vec::with_capacity(offsets.len());
    let mut open = Vec::new();
    let mut outer = usize::MAX;
    let mut wanted = offsets.iter().peekable();
    for (at, byte) in code.bytes().enumerate() {
        while wanted.next_if(|&&asked| asked <= at).is_some() {
            found.push(open.last().copied().unwrap_or(outer));
        }
        if wanted.peek().is_none() {
            break;
        }
        match byte {
            b'(' | b'[' | b'{' => open.push(at),
            b')' | b']' | b'}' if open.pop().is_none() => outer -= 1,
            _ => {}
        }
    }
    found.resize(offsets.len(), outer);
    found
}

fn constant<'a>(text: &'a str, masked: &str, at: usize, name: &str) -> Option<&'a str> {
    let head = STRING.captures(&masked[at..])?;
    if head.get(1)?.as_str() != name {
        return None;
    }
    let from = at + head.get_match().end();
    let end = from + masked[from..].find(';')?;
    literal(text[from..end].trim())
}

impl<'a> Constants<'a> {
    fn read(text: &'a str, masked: &'a str, table: usize, declarations: &[Named<'a>]) -> Self {
        let mut found = Vec::new();
        for (name, item, keyword) in declarations {
            found.push((name.clone(), *item, keyword.start()));
        }
        let slot = found.partition_point(|&(_, _, at)| at < table);
        let mut offsets: Vec<usize> = found.iter().map(|&(_, _, at)| at).collect();
        offsets.insert(slot, table);
        let groups = groups_at(masked, &offsets);
        let mut named = HashMap::new();
        for (index, (name, item, at)) in found.into_iter().enumerate() {
            let group = groups[index + usize::from(index >= slot)];
            named
                .entry(name)
                .and_modify(|held| *held = Declared::Repeated)
                .or_insert(Declared::Once { item, at, group });
        }
        Self {
            text,
            masked,
            group: groups[slot],
            named,
        }
    }

    /// `text_of` returns the text of the string constant named `name`.
    fn text_of(&mut self, name: &str) -> Option<&'a str> {
        let declared = self.named.get_mut(name)?;
        let Declared::Once { item, at, group } = *declared else {
            return match declared {
                Declared::Bound(text) => *text,
                _ => None,
            };
        };
        let plain = group == self.group && starts_item(&self.masked[..item]);
        let bound = plain
            .then(|| constant(self.text, self.masked, at, name))
            .flatten();
        *declared = Declared::Bound(bound);
        bound
    }
}

/// `Place` identifies the unique `const CASES` table in the source text.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Place {
    /// The names of the inline modules that enclose the table, outermost first and as
    /// libtest lists them. A root-level table has an empty `modules` path.
    pub modules: Vec<String>,
    /// The span of the scope that holds the table: the text between the braces of the
    /// innermost enclosing module, or the whole text for a root-level table.
    pub scope: Range<usize>,
}

/// `table_place` returns where the one table `const CASES` of `text` stands: the names of the
/// inline modules that enclose it, outermost first and as libtest lists them, and none for a
/// table at the text's outer depth. A reader follows those modules from the root for one
/// build and weighs each one's gate, so a table in a module that the build leaves out gives
/// that build no case. `text` is one that [`lexed`](super::lexed) gave: code on an interpreter line
/// left in it would be read.
///
/// # Errors
///
/// A sentence that says what the reader does not read: a text with no table or with two, a
/// table inside a function's body, a macro's input or another group that is no inline
/// module, a module whose name no listing spells, a table whose own item carries an
/// attribute, which can take the table out of a build and which no reader weighs, and a
/// table whose item starts behind a token that neither ends an item nor opens a scope
/// ([`starts_item`]), such as a qualifier that hides an attribute ahead of it.
pub(crate) fn table_place(text: &str) -> Result<Place, String> {
    let masked = code(text);
    let declarations: Vec<Named<'_>> = declared(&masked).collect();
    let table = table(&masked, &declarations)?;
    let ahead = &masked[..table.start()];
    let item = VISIBLE.find(ahead).map_or(ahead.len(), |seen| seen.start());
    if attributed(&masked[..item]) {
        let words = "declares its table `const CASES` behind an attribute of its own, which \
                     the reader does not weigh";
        return Err(words.to_owned());
    }
    if !starts_item(&masked[..item]) {
        let words = "declares its table `const CASES` behind a token that neither ends an item \
                     nor opens a scope, so the reader does not read the table's item whole";
        return Err(words.to_owned());
    }
    let headers = inline_modules(&masked);
    let mut open = Vec::new();
    for (at, byte) in ahead.bytes().enumerate() {
        match byte {
            b'{' => open.push(headers.binary_search_by_key(&at, |(brace, _)| *brace).ok()),
            b'(' | b'[' => open.push(None),
            b'}' | b')' | b']' => {
                open.pop();
            }
            _ => {}
        }
    }
    let unread = || "declares its table `const CASES` inside a group that is no inline module";
    let mut modules = Vec::new();
    let mut scope = 0..text.len();
    for header in open {
        let (brace, named) = &headers[header.ok_or_else(unread)?];
        let name = listed_name(&text[named.clone()]);
        modules.push(name.ok_or_else(unread)?);
        scope = brace + 1..group_end(&masked, *brace).ok_or_else(unread)? - 1;
    }
    Ok(Place { modules, scope })
}

/// `main` must contain the root `fn main` item. Its body names `CASES` once, in a
/// statement at the body's own depth that is a call by a plain path, such as
/// `cases::run(..)`. The table's path from the root, `<modules>::CASES` with an optional
/// leading `&`, is one whole argument of that call, or of a call by a plain path that is
/// itself one whole argument, at any nesting depth, in a statement that holds no `<`: a
/// type named `CASES` between the angle brackets of a generic argument list is no table.
/// The answer is the path of the call that takes the table as its argument, as the body
/// writes it: the function that runs the cases, which a reader resolves from the root.
///
/// The paths of the call resolve from the root only where the body binds no name of its
/// own, so every other statement of the body is one of two forms that bind none a path
/// could resolve to: a `let`, which binds values alone, and an expression that opens with
/// a plain path and its call or a method call on it, where the path opens with no keyword
/// but `crate`, `self` or `super`. An import, an item, a macro's call, a block and an
/// attributed statement are refused, since each can give the table's path or the callee's
/// another meaning. A callee of one segment is a value's name, which a `let` can bind, so
/// it stands once in the body, and the body's code is ASCII: the build reads a name in its
/// normal form, in which U+212A spells `K`.
///
/// # Errors
///
/// `table_dispatch` returns an error containing the expected table path if the body fails
/// any requirement.
pub(crate) fn table_dispatch(main: &str, modules: &[String]) -> Result<String, String> {
    let masked = code(main);
    let segments = modules.iter().map(String::as_str).chain(["CASES"]);
    let path = segments.collect::<Vec<_>>().join("::");
    let unread = || {
        format!(
            "declares a `fn main` that passes its table to no call the reader reads: the \
             body names `CASES` once, and `{path}`, with or without a `&`, is a whole \
             argument of a call by a plain path that is a statement of the body, or of such \
             a call that is a whole argument of one, in a statement that holds no `<`; each \
             other statement of the body is a `let` or opens with a plain path and its call \
             or a method call on it, where the path opens with no keyword but `crate`, \
             `self` or `super`; and a callee of one segment stands once in the body, whose \
             code is ASCII"
        )
    };
    // The final `}` closes the function body, so its matching `{` marks the body start.
    let mut depth = 0_usize;
    let opened = masked.bytes().enumerate().rev().find(|&(_, byte)| {
        depth += usize::from(byte == b'}');
        depth -= usize::from(byte == b'{' && depth > 0);
        byte == b'{' && depth == 0
    });
    let Some((open, _)) = opened.filter(|_| masked.ends_with('}')) else {
        return Err(unread());
    };
    let body = open + 1..masked.len() - 1;
    let mut named = WORD_CASES.find_iter(&masked[body.clone()]);
    let (Some(table), None) = (named.next(), named.next()) else {
        return Err(unread());
    };
    let at = body.start + table.start();
    let holding = |spans: Vec<(usize, usize)>| {
        let (from, to) = spans
            .into_iter()
            .find(|&(from, to)| from <= at && at < to)?;
        let blank = masked[from..to].len() - masked[from..to].trim_start().len();
        Some((from + blank, from + masked[from..to].trim_end().len()))
    };
    let statements = parts(&masked, body.start, body.end, b';');
    let binds_none = |&(from, to): &(usize, usize)| {
        let written = masked[from..to].trim_start();
        (from..to).contains(&at) || LET.is_match(written) || path_head(written).is_some()
    };
    if !statements.iter().all(binds_none) {
        return Err(unread());
    }
    let (mut from, mut to) = holding(statements).ok_or_else(unread)?;
    // The scan of a call's arguments counts no `<`, so a `,` between the angle brackets of
    // a generic argument list would end an argument where the build reads on.
    if masked[from..to].contains('<') {
        return Err(unread());
    }
    loop {
        let callee = path_head(&masked[from..to]).ok_or_else(unread)?;
        let (called, opener) = (&callee[1], &callee[2]);
        let open = from + callee.get_match().end() - 1;
        if opener != "(" || group_end(&masked, open) != Some(to) {
            return Err(unread());
        }
        let arguments = parts(&masked, open + 1, to - 1, b',');
        (from, to) = holding(arguments).ok_or_else(unread)?;
        let written = &masked[from..to];
        if written.strip_prefix('&').unwrap_or(written) != path {
            continue;
        }
        let within = &masked[body.clone()];
        let places = within.match_indices(called);
        let places = places.filter(|&(at, _)| word_edges(within, at, at + called.len()));
        // The build compares names in their normal form, so a name outside ASCII can spell
        // the callee in other bytes than its own.
        if !called.contains("::") && (places.count() != 1 || !within.is_ascii()) {
            return Err(unread());
        }
        return Ok(called.to_owned());
    }
}

/// `table_cases` returns the names of the cases of the one table `const CASES` that `text`
/// declares, the root of a target that runs its own harness, in the table's order. The table
/// is an array literal that is the complete initializer of `CASES`, with tuples as its
/// entries, and a case's name is its tuple's first part: a string
/// literal, cooked with no escape or raw, or the name of a string constant,
/// `const <name>: &str = "<text>";`, that stands in the table's own scope with no attribute
/// of its own, starts where an item may start ([`starts_item`]) and is the one `const` or
/// `static` of that name in `text`. A declaration counts under the name the compiler reads
/// behind its keyword: `static r#NAME` is one of `NAME`, and so is a name in another
/// spelling of its normal form. For a table inside an inline module a reader hands in
/// the module's body as `text`, so the declarations of a name are counted in that body, a
/// module nested in it among them, and a namesake outside the module is not counted. An
/// entry behind an
/// attribute is a case of some builds alone and is left out, so a citation of it finds no
/// case.
///
/// # Errors
///
/// A sentence that says what the reader does not read: a text with no table or with two, a
/// declaration with no array behind its `=`, an entry that is no tuple, and a first part that
/// is neither such a literal nor such a constant's name, with that part as written. No case
/// is taken from a table with such an entry: a name the reader cannot bind may be any case's.
pub(crate) fn table_cases(text: &str) -> Result<Vec<String>, String> {
    cases_within(text, LIMIT)
}

/// `budget` limits the total charge for case names: each case is charged the size of its
/// `String` and the bytes of its name before the name is copied.
fn cases_within(text: &str, budget: u64) -> Result<Vec<String>, String> {
    let masked = code(text);
    // One scan of the text gives the table and, for the first entry that names a constant,
    // the index of the constants.
    let declarations: Vec<Named<'_>> = declared(&masked).collect();
    let table = table(&masked, &declarations)?;
    // The array stands behind the `=` that follows the type, outside the type's own brackets.
    let mut depth = 0_usize;
    let assigned = masked
        .bytes()
        .enumerate()
        .skip(table.end())
        .find(|&(_, byte)| {
            depth += usize::from(matches!(byte, b'(' | b'[' | b'{'));
            depth = depth.saturating_sub(usize::from(matches!(byte, b')' | b']' | b'}')));
            depth == 0 && matches!(byte, b'=' | b';')
        });
    let unread = || "declares a table `const CASES` that is no array of tuples".to_owned();
    let Some((assign, b'=')) = assigned else {
        return Err(unread());
    };
    let open = assign + 1 + masked[assign + 1..].len() - masked[assign + 1..].trim_start().len();
    if masked.as_bytes().get(open) != Some(&b'[') {
        return Err(unread());
    }
    let end = group_end(&masked, open).ok_or_else(unread)?;
    // Indexing, slicing, or calling a method can change which entries `CASES` contains.
    if !masked[end..].trim_start().starts_with(';') {
        return Err(unread());
    }
    let mut cases = Vec::new();
    let mut constants = None;
    let mut held = 0_u64;
    for (from, to) in parts(&masked, open + 1, end - 1, b',') {
        let entry = masked[from..to].trim_start();
        let from = to - entry.len();
        if entry.starts_with('#') {
            continue;
        }
        let closed = group_end(&masked, from).filter(|_| entry.starts_with('('));
        let Some(closed) = closed.filter(|&closed| masked[closed..to].trim().is_empty()) else {
            return Err(unread());
        };
        let Some(&(start, stop)) = parts(&masked, from + 1, closed - 1, b',').first() else {
            return Err(unread());
        };
        let name = text[start..stop].trim();
        let case = literal(name).or_else(|| {
            let read = || Constants::read(text, &masked, table.start(), &declarations);
            NAME.is_match(name)
                .then(|| constants.get_or_insert_with(read).text_of(name))
                .flatten()
        });
        let Some(case) = case else {
            return Err(format!(
                "names a case of its table `const CASES` by `{name}`, which is neither a \
                 string literal with no escape nor a string constant that the file declares \
                 once, in the table's scope, with no token of its item ahead of its \
                 visibility or its `const`, and behind no attribute"
            ));
        };
        held = held.saturating_add((size_of::<String>() + case.len()) as u64);
        if held > budget {
            return Err(format!(
                "declares a table `const CASES` whose cases hold more than {budget} bytes as \
                 a list of names"
            ));
        }
        cases.push(case.to_owned());
    }
    Ok(cases)
}

#[cfg(test)]
mod tests {
    use super::super::declarations::module_braces;
    use super::{
        DECLARED, SCANNED, attributed, cases_within, code, compiled, starts_item, table_cases,
        table_dispatch, table_place, visibility,
    };

    fn modules(text: &str) -> Result<Vec<String>, String> {
        table_place(text).map(|place| place.modules)
    }

    const TABLE: &str = concat!(
        "mod cases {\n",
        "    // (\"in::a_comment\", f),\n",
        "    const NOTE: &str = \"in::another_constant\";\n",
        "    const LATE: &str = \"late::by_a_constant\";\n",
        "    pub(super) const CASES: [Case; 4 + cfg!(extra) as usize] = [\n",
        "        (\"first::case\", first),\n",
        "        (\n            r#\"raw::case\"#,\n            crate::deep::raw,\n        ),\n",
        "        (LATE, late),\n",
        "        (\"with::a(paren, and a comma\", f),\n",
        "        #[cfg(extra)]\n        (extra::NAME, extra::runs),\n",
        "    ];\n",
        "    fn first() { let _ = \"in::a_function\"; }\n",
        "}\n",
    );

    /// A case is an entry of the table: the first part of a tuple of the array, as a literal or
    /// as a string constant beside the table. The same spelling in a comment, in another constant
    /// or in a function is no case, and neither is an entry behind an attribute.
    #[test]
    fn the_table_gives_the_first_part_of_each_tuple_of_its_array() {
        let cases = table_cases(TABLE).unwrap();
        let expected = [
            "first::case",
            "raw::case",
            "late::by_a_constant",
            "with::a(paren, and a comma",
        ];
        assert_eq!(cases, expected);
    }

    /// A table the reader does not read whole gives no case: a first part that is a path or a
    /// literal with an escape, an entry that is no tuple, a table that is no array, and a text
    /// with no table or with two.
    #[test]
    fn a_table_with_an_entry_the_reader_does_not_read_gives_no_case() {
        let table = |entries: &str| format!("const CASES: [Case; 2] = [{entries}];\n");
        for entries in [
            "(\"a::b\", f), (other::NAME, g)",
            "(\"a::b\", f), (\"c\\u{3a}:d\", g)",
            "(\"a::b\", f), g",
            "(\"a::b\", f), (MISSING, g)",
            "(\"a::b\", f), (concat!(\"c\", \"::d\"), g)",
        ] {
            assert!(table_cases(&table(entries)).is_err(), "{entries}");
        }
        let twice = "const TWICE: &str = \"a\";\nconst TWICE: &str = \"b\";\n";
        let named = format!("{twice}{}", table("(TWICE, f)"));
        assert!(table_cases(&named).is_err());
        for text in [
            "",
            "const CASES: usize = 2;\n",
            "const CASES: [Case; 0];\n",
            "const CASES: [Case; 1] = build();\n",
            &format!("{}{}", table("(\"a\", f)"), table("(\"a\", f)")),
        ] {
            assert!(table_cases(text).is_err(), "{text}");
        }
        assert_eq!(table_cases(&table("")), Ok(Vec::new()));
        assert_eq!(table_cases(&table("(\"a::b\", f),")).unwrap(), ["a::b"]);
    }

    #[test]
    fn an_array_is_the_table_where_the_declaration_s_semicolon_follows_its_bracket() {
        let entries = "(\"a::b\", f), (\"c::d\", g)";
        for behind in [
            "[..1]",
            "[1]",
            " [0..1]",
            ".first_half()",
            "\n    .reversed()",
            " as Cases",
        ] {
            let text = format!("const CASES: Cases = [{entries}]{behind};\n");
            assert!(table_cases(&text).is_err(), "{behind:?}");
        }
        for behind in ["", " ", "\n", " // whole\n", " /* whole */ "] {
            let text = format!("const CASES: [Case; 2] = [{entries}]{behind};\n");
            assert_eq!(table_cases(&text).unwrap(), ["a::b", "c::d"], "{behind:?}");
        }
    }

    /// A constant names a case where the build can bind the name to nothing else: the one
    /// `const` or `static` of that name in the text, a string constant in the table's own
    /// scope with no attribute of its own, ahead of the table or behind it. A disabled
    /// constant beside a live `static` of its name, a constant behind an attribute, a lone
    /// `static`, a constant of another module that an import brings, one inside a function's
    /// body and one that another scope declares again each leave the name unbound: the table
    /// gives no case, and the sentence names the constant.
    #[test]
    fn a_constant_names_a_case_where_the_table_s_scope_declares_it_once_and_plainly() {
        let table = "const CASES: [Case; 1] = [(NAME, run)];\n";
        let plain = "pub(crate) const NAME: &'static str = \"plain::case\";\n";
        for text in [
            format!("{plain}{table}"),
            format!("{table}{plain}"),
            format!("mod cases {{\n{plain}{table}}}\n"),
        ] {
            assert_eq!(table_cases(&text).unwrap(), ["plain::case"], "{text}");
        }
        let disabled = "#[cfg(any())]\nconst NAME: &str = \"phantom::case\";\n";
        let live = "static NAME: &str = \"actual::case\";\n";
        for text in [
            format!("{disabled}{live}{table}"),
            format!("{disabled}{table}"),
            format!("#[allow(dead_code)] {plain}{table}"),
            format!("{live}{table}"),
            format!("mod other {{\n{plain}}}\nuse other::NAME;\n{table}"),
            format!("fn f() {{\n{plain}}}\n{table}"),
            format!("{plain}{table}mod other {{\nconst NAME: usize = 2;\n}}\n"),
        ] {
            let words = table_cases(&text).unwrap_err();
            assert!(words.contains("by `NAME`"), "{text}: {words}");
        }
    }

    /// A constant names a case where it is the one `const` or `static` of its name in the
    /// text. A `static` of the same name counts among those declarations wherever it stands:
    /// in a nested module ahead of the constant, behind it or behind the table, with `mut`
    /// and a visibility, and in a function's body. Beside one the plain constant binds no
    /// case and the table gives none. A `static` of another name leaves the constant bound,
    /// and the constant alone binds.
    #[test]
    fn a_static_of_a_nested_module_counts_among_the_declarations_of_a_constant_s_name() {
        let table = "const CASES: [Case; 1] = [(NAME, run)];\n";
        let plain = "const NAME: &str = \"plain::case\";\n";
        let alone = table_cases(&format!("{plain}{table}"));
        assert_eq!(alone.unwrap(), ["plain::case"]);
        for nested in [
            "mod other {\n    static NAME: &str = \"nested::case\";\n}\n",
            "mod other {\n    pub(crate) static mut NAME: usize = 2;\n}\n",
            "fn f() {\n    static NAME: &str = \"local::case\";\n}\n",
        ] {
            for text in [
                format!("{plain}{nested}{table}"),
                format!("{nested}{plain}{table}"),
                format!("{plain}{table}{nested}"),
            ] {
                let words = table_cases(&text).unwrap_err();
                assert!(words.contains("by `NAME`"), "{text}: {words}");
            }
        }
        let other = "mod other {\n    static NAMED: &str = \"nested::case\";\n}\n";
        let beside = table_cases(&format!("{plain}{other}{table}"));
        assert_eq!(beside.unwrap(), ["plain::case"]);
    }

    #[test]
    fn an_attribute_ahead_of_a_visibility_in_any_spelling_gates_the_constant_and_the_table() {
        let table = "const CASES: [Case; 1] = [(NAME, run)];\n";
        for spelled in [
            "pub(crate)",
            "pub (crate)",
            "pub\n(crate)",
            "pub /* in */ (crate)",
            "pub (in crate::cases)",
        ] {
            let plain = format!("{spelled} const NAME: &str = \"plain::case\";\n");
            let read = table_cases(&format!("{plain}{table}"));
            assert_eq!(read.unwrap(), ["plain::case"], "{spelled}");
            let read = table_cases(&format!("#[cfg(any())] {plain}{table}"));
            let unbound = |words: &String| words.contains("by `NAME`");
            assert!(read.as_ref().is_err_and(unbound), "{spelled}: {read:?}");
            let own = format!("{spelled} const CASES: [Case; 0] = [];\n");
            assert_eq!(modules(&own), Ok(Vec::new()), "{spelled}");
            let placed = table_place(&format!("#[cfg(any())]\n{own}"));
            assert!(placed.is_err(), "{spelled}: {placed:?}");
        }
    }

    /// A visibility's parentheses hold no parenthesis: `pub(crate)`, `pub(super)`,
    /// `pub(self)` and `pub(in path)` are read at a constant and at the table, each with a
    /// gate ahead of it. A `pub(` whose parenthesis holds a further `(` is no visibility of
    /// the declaration behind it: the declaration's item starts behind that `(`, at its own
    /// visibility or at its keyword, so the search for it gives up on the `pub(` there. A
    /// pattern that takes any character but `)` reads on to the text's end for each `pub(`
    /// that nothing closes.
    #[test]
    fn a_pub_whose_parenthesis_holds_a_parenthesis_is_no_visibility_of_the_declaration_behind_it() {
        let whole = compiled(&format!(r"\A{}\z", visibility()));
        let table = "const CASES: [Case; 1] = [(NAME, run)];\n";
        for spelled in [
            "pub",
            "pub(crate)",
            "pub(super)",
            "pub(self)",
            "pub(in crate::cases)",
        ] {
            assert!(whole.is_match(spelled), "{spelled}");
            let plain = format!("{spelled} const NAME: &str = \"plain::case\";\n");
            let item = DECLARED.find(&plain).map(|found| found.start());
            assert_eq!(item, Some(0), "{spelled}");
            let read = table_cases(&format!("{plain}{table}"));
            assert_eq!(read.unwrap(), ["plain::case"], "{spelled}");
            let read = table_cases(&format!("#[cfg(any())] {plain}{table}"));
            let unbound = |words: &String| words.contains("by `NAME`");
            assert!(read.as_ref().is_err_and(unbound), "{spelled}: {read:?}");
            let own = format!("{spelled} const CASES: [Case; 0] = [];\n");
            assert_eq!(modules(&own), Ok(Vec::new()), "{spelled}");
            let placed = table_place(&format!("#[cfg(any())]\n{own}"));
            assert!(placed.is_err(), "{spelled}: {placed:?}");
        }
        for (spelled, starts) in [
            ("pub((crate)", 12),
            ("pub(in (crate)", 15),
            ("pub(crate()", 12),
            ("pub( pub(crate)", 5),
        ] {
            assert!(!whole.is_match(spelled), "{spelled}");
            let text = format!("{spelled} const NAME: &str = \"plain::case\";\n");
            let item = DECLARED.find(&text).map(|found| found.start());
            assert_eq!(item, Some(starts), "{spelled}");
        }
    }

    /// The lexer reads U+200E and U+200F as white space, so `pub` with one of them ahead of
    /// its parenthesis, behind it, or between a bare `pub` and the keyword is the visibility
    /// of the declaration behind it, as with a space there. A gate ahead of that visibility
    /// gates the constant and the table, which the build compiles out: each spelling gets
    /// the refusal that the same text with a space gets. Without a gate the constant binds
    /// and the table is placed, as behind `pub(crate)`, `pub (crate)`, `pub` and no
    /// visibility.
    #[test]
    fn a_lexer_s_mark_in_or_behind_a_visibility_hides_no_gate_of_a_constant_or_the_table() {
        let table = "const CASES: [Case; 1] = [(NAME, run)];\n";
        let constant = |spelled: &str, gate: &str, case: &str| {
            table_cases(&format!(
                "{gate}{spelled} NAME: &str = \"{case}\";\n{table}"
            ))
        };
        let own = |spelled: &str, gate: &str| {
            modules(&format!("{gate}{spelled} CASES: [Case; 0] = [];\n"))
        };
        let held = |spelled: &str, spaced: &str| {
            let refused = constant(spaced, "#[cfg(any())] ", "phantom::case");
            let unbound = |words: &String| words.contains("by `NAME`");
            assert!(refused.as_ref().is_err_and(unbound), "{spaced:?}");
            let gated = constant(spelled, "#[cfg(any())] ", "phantom::case");
            assert_eq!(gated, refused, "{spelled:?}");
            let plain = constant(spelled, "", "plain::case");
            assert_eq!(plain.unwrap(), ["plain::case"], "{spelled:?}");
            let refused = own(spaced, "#[cfg(any())]\n");
            assert!(refused.is_err(), "{spaced:?}");
            assert_eq!(own(spelled, "#[cfg(any())]\n"), refused, "{spelled:?}");
            assert_eq!(own(spelled, ""), Ok(Vec::new()), "{spelled:?}");
        };
        for mark in ["\u{200e}", "\u{200f}"] {
            for form in [
                "pub~(crate) const",
                "pub(crate)~const",
                "pub~const",
                "pub ~~\n(in crate::cases)~ const",
            ] {
                held(&form.replace('~', mark), &form.replace('~', " "));
            }
        }
        for spelled in [
            "pub(crate) const",
            "pub (crate) const",
            "pub const",
            "const",
        ] {
            held(spelled, spelled);
        }
    }

    /// An item may start at the text's start, behind the `;` or the `}` that ends an item
    /// and behind the `{` that opens a scope, with blanks and the scope's inner attributes
    /// between. Behind any other token it may not: an outer attribute, for which alone
    /// `attributed` holds, a qualifier, a visibility's open parenthesis, a bracket group
    /// that is no attribute and a bracket that nothing opens. So a constant or a table
    /// written behind `default` is read as no declaration at the text's own scope: the
    /// constant binds no case and the table is not placed, gated or not.
    #[test]
    fn an_item_starts_behind_the_end_of_an_item_or_the_opening_of_its_scope_alone() {
        for before in [
            "",
            " \n",
            "type Case = ();\n",
            "fn f() {}\n",
            "mod m {\n    ",
            "#![allow(dead_code)]\n",
            "mod m {\n    #![allow(dead_code)]\n    #![deny(warnings)]\n",
            "fn f() {}\n#\u{200e}!\u{200e}[allow(a[0])]\u{200f}\n",
        ] {
            assert!(starts_item(before), "{before:?}");
            assert!(!attributed(before), "{before:?}");
        }
        for (before, outer) in [
            ("#[cfg(any())]\n", true),
            ("#![allow(dead_code)]\n#[cfg(any())] ", true),
            ("#[cfg(any())]\n#![allow(dead_code)]\n", false),
            ("#[cfg(any())]\ndefault ", false),
            ("pub default ", false),
            ("unsafe ", false),
            ("pub(", false),
            ("pub((crate) ", false),
            ("a[0]", false),
            ("a]", false),
        ] {
            assert!(!starts_item(before), "{before:?}");
            assert_eq!(attributed(before), outer, "{before:?}");
        }
        let table = "const CASES: [Case; 1] = [(NAME, run)];\n";
        for gate in ["#[cfg(any())]\n", ""] {
            for spelled in [
                "default const",
                "pub default const",
                "pub(crate) default const",
            ] {
                let named = format!("{gate}{spelled} NAME: &str = \"phantom::case\";\n{table}");
                let words = table_cases(&named).unwrap_err();
                assert!(words.contains("by `NAME`"), "{named}: {words}");
            }
            let own = format!("{gate}default const CASES: [Case; 0] = [];\n");
            let words = modules(&own).unwrap_err();
            assert!(words.contains("neither ends an item"), "{own}: {words}");
        }
    }

    #[test]
    fn a_root_that_opens_with_an_inner_attribute_or_a_comment_gives_its_table() {
        let table = "const CASES: [Case; 1] = [(NAME, run)];\n";
        let named = "const NAME: &str = \"plain::case\";\n";
        for head in [
            "",
            "#![allow(dead_code)]\n",
            "#! [allow(dead_code)]\n",
            "#!\n[allow(dead_code)]\n",
            "#! /* [ */ [allow(dead_code)]\n",
            "// #!/usr/bin/env run\n",
            "\n#![allow(dead_code)]\n",
        ] {
            let text = format!("{head}{named}{table}");
            assert_eq!(table_cases(&text).unwrap(), ["plain::case"], "{head:?}");
            assert_eq!(modules(&text), Ok(Vec::new()), "{head:?}");
        }
    }

    /// The declarations of a scope are scanned once for its table and for every entry that
    /// names a constant: the read of the table's place and the index of the constants share
    /// one scan of the text. A reader that scans for the table and again for the first
    /// named entry reads the text twice, and one that scans at each entry reads it once an
    /// entry. A table of literals costs the one scan that finds the table.
    #[test]
    fn the_declarations_of_a_scope_are_scanned_once_for_every_reference_of_its_table() {
        let declared: String = (0..8)
            .map(|n| format!("const N{n}: &str = \"case::{n}\";\n"))
            .collect();
        let distinct: String = (0..8).map(|n| format!("(N{n}, run), ")).collect();
        let repeated = "(NAME, run), ".repeat(64);
        let text = format!(
            "{declared}const NAME: &str = \"plain::case\";\n\
             const CASES: [Case; 72] = [{repeated}{distinct}];\n"
        );
        let before = SCANNED.get();
        let cases = table_cases(&text).unwrap();
        let scanned = SCANNED.get() - before;
        assert_eq!(scanned, text.len(), "the bytes scanned for 72 references");
        assert!(cases[..64].iter().all(|case| case == "plain::case"));
        let expected: Vec<String> = (0..8).map(|n| format!("case::{n}")).collect();
        assert_eq!(cases[64..], expected);
        let literals = "const CASES: [Case; 1] = [(\"a::b\", f)];\n";
        let before = SCANNED.get();
        let literal = table_cases(literals);
        assert_eq!(literal.unwrap(), ["a::b"]);
        assert_eq!(
            SCANNED.get() - before,
            literals.len(),
            "a table of literals is scanned for its table alone"
        );
    }

    #[test]
    fn the_names_of_a_table_s_cases_are_charged_against_a_budget_ahead_of_their_copy() {
        let name = "n".repeat(1000);
        let entries = "(NAME, run), ".repeat(16);
        let text = format!(
            "const NAME: &str = \"{name}\";\nconst CASES: [Case; 17] = \
             [{entries}(\"literal::case\", run)];\n"
        );
        let slot = size_of::<String>();
        let charge = (16 * (slot + name.len()) + slot + "literal::case".len()) as u64;
        let held = cases_within(&text, charge).unwrap();
        assert_eq!(held.len(), 17);
        assert_eq!(held.iter().map(String::len).sum::<usize>(), 16_013);
        let over = charge - 1;
        let words = format!(
            "declares a table `const CASES` whose cases hold more than {over} bytes as a \
             list of names"
        );
        assert_eq!(cases_within(&text, over), Err(words));
        assert_eq!(table_cases(&text).unwrap(), held);
    }

    #[test]
    fn a_constant_s_name_of_a_mebibyte_binds_or_refuses_and_panics_no_reader() {
        let long = "N".repeat(1 << 20);
        let table = format!("const CASES: [Case; 2] = [({long}, run), (SHORT, run)];\n");
        let short = "const SHORT: &str = \"short::case\";\n";
        let bound = format!("const {long}: &str = \"long::case\";\n{short}{table}");
        let read = std::panic::catch_unwind(|| table_cases(&bound));
        assert!(read.is_ok(), "the reader panics on a name of a mebibyte");
        assert_eq!(read.unwrap().unwrap(), ["long::case", "short::case"]);
        let unbound = std::panic::catch_unwind(|| table_cases(&format!("{short}{table}")));
        assert!(unbound.is_ok(), "the reader panics on an unbound name");
        let words = unbound.unwrap().unwrap_err();
        assert!(words.contains("by `NNNN"), "{}", &words[..80]);
        assert!(words.ends_with("behind no attribute"), "{}", &words[..80]);
    }

    /// The table's place is the chain of inline modules around it, by the names libtest
    /// lists, and none for a table at the text's outer depth: the way a reader follows from
    /// the root to weigh each module's gate. A table whose own item carries an attribute,
    /// beside or above its visibility, and a table inside a function's body or a macro's
    /// input have no place the reader takes.
    #[test]
    fn the_table_s_place_is_the_chain_of_inline_modules_around_it() {
        assert_eq!(modules(TABLE), Ok(vec!["cases".to_owned()]));
        assert_eq!(modules("const CASES: [Case; 0] = [];\n"), Ok(Vec::new()));
        let nested = concat!(
            "mod before {}\n#[cfg(test)]\nmod outer {\n    fn f() {}\n    pub mod r#type {\n",
            "        /// The cases.\n        pub(crate) const CASES: [Case; 0] = [];\n    }\n}\n",
        );
        let expected = vec!["outer".to_owned(), "r#type".to_owned()];
        assert_eq!(modules(nested), Ok(expected));
        let body =
            "\n        /// The cases.\n        pub(crate) const CASES: [Case; 0] = [];\n    ";
        assert_eq!(&nested[table_place(nested).unwrap().scope], body);
        let held = "mod cases {".len()..TABLE.len() - "}\n".len();
        assert_eq!(table_place(TABLE).unwrap().scope, held);
        let outer = "const CASES: [Case; 0] = [];\n";
        assert_eq!(table_place(outer).unwrap().scope, 0..outer.len());
        for text in [
            "#[cfg(any())]\nconst CASES: [Case; 0] = [];\n",
            "#[cfg(any())] pub(crate) const CASES: [Case; 0] = [];\n",
            "mod m {\n    #[cfg(all(\n        any()\n    ))]\n    pub const CASES: [Case; 0] = [];\n}\n",
            "fn f() {\n    const CASES: [Case; 0] = [];\n}\n",
            "keep! {\n    const CASES: [Case; 0] = [];\n}\n",
            "",
        ] {
            assert!(table_place(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_main_passes_the_table_where_its_path_is_a_whole_argument_of_a_call_statement() {
        let worker = concat!(
            "#[cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]\n",
            "fn main() {\n",
            "    crate::storage::INLINE_RECOVERY.with(|inline| inline.set(true));\n",
            "    let args: Vec<String> = std::env::args().skip(1).collect();\n",
            "    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());\n",
            "    std::process::exit(cases::run(\n        &args,\n        &cases::CASES,\n",
            "        &cases::IGNORED,\n        &mut out,\n        &mut err,\n    ));\n}",
        );
        let cases = ["cases".to_owned()];
        let passes = |callee: &str| Ok(callee.to_owned());
        assert_eq!(table_dispatch(worker, &cases), passes("cases::run"));
        let main = |body: &str| format!("fn main() {{\n    {body}\n}}");
        for (body, callee) in [
            ("run(&cases::CASES);", "run"),
            ("run(cases::CASES);", "run"),
            ("::harness::run(&args, &cases::CASES)", "::harness::run"),
            (
                "let args = args(); // &cases::CASES\n    exit(run(&args, &cases::CASES));",
                "run",
            ),
        ] {
            let found = table_dispatch(&main(body), &cases);
            assert_eq!(found, passes(callee), "{body}");
        }
        assert_eq!(table_dispatch(&main("run(&CASES);"), &[]), passes("run"));
        for body in [
            "",
            "let _ = \"run(&cases::CASES)\";",
            "run(&CASES);",
            "run(&crate::cases::CASES);",
            "run(&other::cases::CASES);",
            "run(& cases::CASES);",
            "run(&cases::CASES.len());",
            "run(&cases::CASES[..1]);",
            "run(&cases::CASES); run(&cases::CASES);",
            "&cases::CASES;",
            "let ran = run(&cases::CASES);",
            "if false {\n        run(&cases::CASES);\n    }",
            "let later = || run(&cases::CASES);",
            "spawn(|| run(&cases::CASES));",
            "runner.run(&cases::CASES);",
            "keep!(run(&cases::CASES));",
            "run::<Wide>(&cases::CASES);",
            "run(&cases::CASES).unwrap();",
            "while run(&cases::CASES) {}",
            "run(make::<Narrow, &cases::CASES, Wide>());",
        ] {
            let words = table_dispatch(&main(body), &cases).unwrap_err();
            assert!(words.contains("`cases::CASES`"), "{body}: {words}");
        }
        let outer = table_dispatch(&main("run(&cases::CASES);"), &[]).unwrap_err();
        assert!(outer.contains("and `CASES`,"), "{outer}");
    }

    /// The names of the call resolve from the root only where the body of `main` binds none
    /// of its own. A statement of the body, other than the one that passes the table, is a
    /// `let` or opens with a plain path and its call or its method call: an import, an item,
    /// a macro's call, a block and an attributed statement can each give the table's path
    /// or the callee's another meaning, and a body that holds one passes no table, ahead of
    /// the call or behind it. A keyword and a `(` open no call: behind a loop or a `match`,
    /// and in an item of a restricted visibility, an import stands with no `;` ahead of it.
    /// A `let` binds a value alone, so it stands beside a path of two segments, and a
    /// callee of one segment stands once in the body: a second place can bind it, and so
    /// can a name that the build reads as the callee's and that is written in other bytes.
    #[test]
    fn a_main_whose_body_can_bind_a_name_of_its_call_passes_no_table() {
        let cases = ["cases".to_owned()];
        let main = |body: &str| format!("fn main() {{\n    {body}\n}}");
        let call = "cases::run(&cases::CASES);";
        let passes = |ahead: &str| {
            let body = format!("{ahead}\n    {call}");
            table_dispatch(&main(&body), &cases).is_ok()
        };
        let bound = [
            "use crate::other as cases;",
            "use crate::other::*;",
            "extern crate other as cases;",
            "mod cases;",
            "struct cases;",
            "const LIMIT: usize = 1;",
            "rebind!();",
            "#[allow(unused_imports)] use crate::other as cases;",
            "mod cases {}",
            "fn local() {}",
            "rebind! {}",
            "if cold() { warm(); }",
            "unsafe { rebind() }",
            "{ prepare(); }",
            "for (at, part) in parts() {} use crate::other as cases;",
            "match (cold(), warm()) { _ => {} } use crate::other as cases;",
            "pub(crate) use crate::other as cases;",
        ];
        assert_eq!(bound.map(passes), [false; 17], "{bound:?}");
        let behind = format!("{call}\n    use crate::other as cases;");
        assert!(table_dispatch(&main(&behind), &cases).is_err());
        let plain = [
            "let args: Vec<String> = std::env::args().skip(1).collect();",
            "let (mut out, mut err) = (std::io::stdout(), std::io::stderr());",
            "crate::storage::INLINE_RECOVERY.with(|inline| inline.set(true));",
            "self::prepare(1, 2);",
            "prepare(1, 2);",
            "let cases = 1;",
            "let ready = { use crate::other as cases; cases::READY };",
        ];
        assert_eq!(plain.map(passes), [true; 7], "{plain:?}");
        let lone = |body: &str| table_dispatch(&main(body), &[]).is_ok();
        assert!(lone("let args = args();\n    run(&args, &CASES);"));
        assert!(!lone("let run = decoy;\n    run(&CASES);"));
        assert!(!lone("let (run, rest) = decoys();\n    run(&CASES);"));
        assert!(!lone("prepare(run);\n    run(&CASES);"));
        assert!(!lone("pub(crate) use crate::other::*;\n    run(&CASES);"));
        assert!(lone("let other = decoy;\n    runKernel(&CASES);"));
        assert!(!lone(
            "let run\u{212a}ernel = decoy;\n    runKernel(&CASES);"
        ));
        let noted = "// gr\u{f6}\u{df}e\n    let note = \"gr\u{f6}\u{df}e\";\n    run(&CASES);";
        assert!(lone(noted));
    }

    /// The module around a table is named by the whole identifier its header writes, as
    /// libtest lists it: a name with a character that continues an identifier and is no
    /// letter, one with a combining mark, and a raw identifier. A part of the name names
    /// no module: the table of `a\u{b7}b` stands in no module `b`. The same scan of the
    /// header gives the brace that opens each such module, and no brace of a function.
    #[test]
    fn the_table_s_place_names_each_module_by_the_whole_identifier_of_its_header() {
        let headers = "mod cafe\u{301} {\n}\nmod a\u{b7}b {\n}\nfn f() {\n}\nmod r#type {\n}\n";
        let braces: Vec<usize> = headers.match_indices('{').map(|(at, _)| at).collect();
        let modules_of = [braces[0], braces[1], braces[3]];
        assert_eq!(module_braces(&code(headers)), modules_of);
        let names = [
            ("a\u{b7}b", "a\u{b7}b"),
            ("cafe\u{301}", "caf\u{e9}"),
            ("r#type", "r#type"),
            ("r#probe", "probe"),
            ("plain", "plain"),
        ];
        let found = names.map(|(written, _)| {
            modules(&format!(
                "mod {written} {{\n    const CASES: [Case; 0] = [];\n}}\n"
            ))
        });
        let expected = names.map(|(_, listed)| Ok(vec![listed.to_owned()]));
        assert_eq!(found, expected);
    }

    /// A declaration counts among those of a constant's name as the compiler names it: by
    /// the identifier behind the keyword, without its `r#` and in its normal form, across
    /// blanks that include the lexer's white space. A `static` or a second `const` written
    /// `r#NAME`, one whose name
    /// U+200E or U+200F parts from its keyword or from `mut`, and one whose name U+212A
    /// spells, which the normal form reads as `K`, each stand beside the plain constant as a
    /// second declaration. In the constant's own scope the compiler refuses such a text for
    /// the name defined twice, so the constant binds no case. The count is of the whole text,
    /// so the `static` of a nested module counts as well: that text is legal to the
    /// compiler, and its refusal is the reader's policy. A reader that takes the name as
    /// ASCII letters behind a
    /// space reads `r`, or no name, behind those keywords and binds the constant beside
    /// them. A raw declaration of another name leaves the constant bound.
    #[test]
    fn a_declaration_counts_under_the_name_the_compiler_reads_behind_its_keyword() {
        let table = "const CASES: [Case; 1] = [(NAME, run)];\n";
        let plain = "const NAME: &str = \"plain::case\";\n";
        for second in [
            "static r#NAME: &str = \"raw::case\";\n",
            "static mut r#NAME: usize = 2;\n",
            "const r#NAME: usize = 2;\n",
            "static\u{200e}NAME: usize = 2;\n",
            "static mut\u{200f}NAME: usize = 2;\n",
            "pub(crate) static /* a note */ r#NAME: usize = 2;\n",
            "mod other {\n    static r#NAME: usize = 2;\n}\n",
        ] {
            for text in [
                format!("{plain}{second}{table}"),
                format!("{second}{plain}{table}"),
            ] {
                let read = table_cases(&text);
                let unbound = |words: &String| words.contains("by `NAME`");
                assert!(read.as_ref().is_err_and(unbound), "{text}: {read:?}");
            }
        }
        let spelled = "static \u{212a}EY: usize = 2;\nconst KEY: &str = \"plain::case\";\n";
        let read = table_cases(&format!(
            "{spelled}const CASES: [Case; 1] = [(KEY, run)];\n"
        ));
        let unbound = |words: &String| words.contains("by `KEY`");
        assert!(read.as_ref().is_err_and(unbound), "{read:?}");
        let other = "static r#NAMED: usize = 2;\n";
        let beside = table_cases(&format!("{plain}{other}{table}"));
        assert_eq!(beside.unwrap(), ["plain::case"]);
    }

    /// The table is the one `const` of the name `CASES` as the compiler reads names. A second
    /// one written `const r#CASES`, or with U+200E between the keyword and the name, is a
    /// second table, for which the compiler refuses the name defined twice: the text has no
    /// one table and gives no case. A `static` of the name is a second definition of it in
    /// the same namespace, plain or raw, and leaves the text with no one table as well: a
    /// reader that counts the `const` declarations alone gives the cases of the table beside
    /// it. A reader that finds the table by the letters
    /// `const CASES` reads the first and passes over the second. A table under the raw name
    /// alone stays unread, since the reader takes the table in its plain spelling, and a
    /// `static` of the name alone is no table.
    #[test]
    fn a_second_table_counts_under_the_name_the_compiler_reads_behind_its_keyword() {
        let table = "const CASES: [Case; 1] = [(\"the::first\", run)];\n";
        let none = Err("declares no one table `const CASES`".to_owned());
        for second in [
            "const r#CASES: [Case; 1] = [(\"the::second\", run)];\n",
            "const\u{200e}CASES: [Case; 1] = [(\"the::second\", run)];\n",
            "pub(crate) const /* a note */ r#CASES: [Case; 0] = [];\n",
            "static r#CASES: u8 = 0;\n",
            "static CASES: u8 = 0;\n",
            "pub(crate) static mut\u{200e}CASES: u8 = 0;\n",
        ] {
            for text in [format!("{table}{second}"), format!("{second}{table}")] {
                assert_eq!(table_cases(&text), none, "{text}");
                assert_eq!(modules(&text), none, "{text}");
            }
            assert_eq!(table_cases(second), none, "{second}");
            assert_eq!(modules(second), none, "{second}");
        }
        assert_eq!(table_cases(table).unwrap(), ["the::first"]);
        assert_eq!(modules(table), Ok(Vec::new()));
    }

    /// A `const` or a `static` heads a declaration where the declaration's colon follows its
    /// name. The `const` of a pointer type has a type behind it and no colon: a type `NAME`
    /// stands in another namespace than the constant `NAME`, and `*const r#NAME` declares
    /// nothing. Read as a declaration of the name behind it, the pointee counts as a second
    /// constant and the table's entry loses its case. So does a pointee behind a mark of the
    /// lexer's white space and one in another spelling of its normal form. Read the same
    /// way, the table's own name as such a pointee is a second table, and the text has no one
    /// table. An actual second declaration under the raw name, with its colon, is one. A
    /// plain name behind the keyword and spaces counts without the colon as well, as it did
    /// before a name was read as a token: the refusal of a constant beside a plain pointee of
    /// its name stands.
    #[test]
    fn a_pointer_s_const_ahead_of_a_raw_name_declares_no_constant() {
        let table = "const CASES: [Case; 1] = [(NAME, run)];\n";
        let plain = "const NAME: &str = \"plain::case\";\ntype NAME = u8;\n";
        for pointee in [
            "type Ptr = *const r#NAME;\n",
            "fn held(_: *const\u{200e}NAME) {}\n",
            "type Ptr = *const /* a note */ r#NAME;\n",
        ] {
            for text in [
                format!("{plain}{pointee}{table}"),
                format!("{pointee}{plain}{table}"),
            ] {
                assert_eq!(table_cases(&text).unwrap(), ["plain::case"], "{text}");
            }
        }
        let keyed = "const KEY: &str = \"plain::case\";\ntype KEY = u8;\n";
        let spelled = "type Ptr = *const \u{212a}EY;\n";
        let read = table_cases(&format!(
            "{keyed}{spelled}const CASES: [Case; 1] = [(KEY, run)];\n"
        ));
        assert_eq!(read.unwrap(), ["plain::case"]);
        let literal = "const CASES: [Case; 1] = [(\"the::first\", run)];\n";
        let pointed = format!("{literal}type CASES = u8;\ntype Ptr = *const r#CASES;\n");
        assert_eq!(table_cases(&pointed).unwrap(), ["the::first"]);
        assert_eq!(modules(&pointed), Ok(Vec::new()));
        let second = "type Ptr = *const r#NAME;\nstatic r#NAME: u8 = 0;\n";
        let read = table_cases(&format!("{plain}{second}{table}"));
        let unbound = |words: &String| words.contains("by `NAME`");
        assert!(read.as_ref().is_err_and(unbound), "{read:?}");
        let read = table_cases(&format!("{plain}type Ptr = *const NAME;\n{table}"));
        assert!(read.as_ref().is_err_and(unbound), "{read:?}");
    }
}
