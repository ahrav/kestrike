//! The source guard over the chaos catalog. Every `chaos!` call names a
//! catalog row; each row has exactly one call, in the file and function
//! the row names; that file holds the row's permitting text, compared in
//! the raw source with comment line breaks joined; and no source outside
//! the chaos module names the module's fire function by path or imports
//! the module by glob. The two reversed copies of the catalog's mark, which
//! the binary scans search with, reverse to the mark.
//!
//! The attempt guard reads the crate's product source for nonblocking
//! attempts. The product source holds the files that a build with `test`
//! off and the `measure` feature off compiles, restricted to the items
//! that build keeps. The walk starts at the library and at every binary
//! root, including the measure binary's root, regardless of each binary's
//! `required-features`. An attempt is a mention of `try_lock`,
//! `compare_exchange`, `compare_exchange_weak` or `try_recv`, whether a
//! call, a path or name
//! passed as a value, or a name handed to a macro. Each function that
//! holds one is named by a catalog row or by a row of the declined table,
//! each row of that table names a function that holds an attempt of its
//! kind and states the outcome, a declined row states its reason, and at
//! most the table's bound of rows are admitted for a point. Each rule of
//! both guards has a fixture that fails it alone.
//!
//! A build compiles a file outside `src` where a `path` attribute names
//! one. The attempt guard follows such a path in the one form that the
//! closed-clients guard's walk follows (`clients_closed_tests`), to a file
//! of the map that guard reads, and reads the file as it reads the
//! crate's own. Every other path of the product source that leaves `src`
//! is a finding: one in another form or place, one that names a file
//! outside that map, an absolute one, and each `include!`. So is a path
//! that names again a directory it has left, one that leaves `src` and
//! returns or that leaves the crate and names it again, though the
//! closed-clients walk reaches its file: the attempt guard holds a file
//! under the one key with the fewest `..`. A literal that
//! holds a backslash and an inner attribute that names `path` are findings
//! wherever they lead: the walk decodes no escape and applies no inner
//! attribute, so it would take the path's text for a file under `src`. So
//! is a `path` below inline modules of which the outermost stands inside a
//! brace, in a file `NAME.rs` that a declaration loads by its name, whose
//! own modules stand in the directory `NAME`. The compiler resolves such a
//! path below the file's directory where the brace is a block, a
//! function's body among them, and below `NAME` where the brace holds a
//! macro's input that the macro passes on at the file's top level. The
//! walk cannot tell the two apart, and the file it did not take would go
//! unread, with its attempts or its place outside `src`. A `mod.rs`, a
//! target's root and a file that a `path` or an `include!` names own their
//! directory: there the two are one, and the path is read. An
//! import that renames `include` is a finding wherever it stands: the walk
//! reads no call under the new name. A
//! file whose first line opens with `#!` and opens no inner attribute is a
//! finding, as in that guard's walk: the compiler drops the line, and the
//! tokens can read it as the opening of a comment over the file's code. A
//! declaration that a build with `test` off and the `measure` feature off
//! leaves out is not walked for
//! attempts, outside `src` as inside it. In a file outside `src` the file
//! that such a declaration names is held as each file reached outside `src`
//! is, to no mention of `chaos`, with no attempt counted in it and with its
//! own declarations followed the same way, and a declaration there whose
//! file the guard cannot name is a finding. In a file under `src` such a declaration is
//! a finding where its `path` leaves `src` or is one the walk does not
//! read, and so is an `include!` that such a build leaves out and that
//! leaves `src`, whether the walk reads the file or that build leaves out
//! the whole of it: the macro fires in
//! test builds, and the
//! catalog guard reads `src` alone. For the same reason the attempt guard
//! holds each file it reaches outside `src` to no mention of `chaos`. A
//! file it reaches under the `benches` of a crate whose `benches` the
//! closed-gates rule does not read is a finding, as it is for a binary's
//! sources in the closed-clients guard. So is a file it reaches under
//! another member's `src/bin`, which it still walks: the closed-gates rule
//! knows one binary's own sources by that place and admits a lab item's
//! name there, and a module of the library that took such a file by a
//! followed path would compile it as library code. Any other path that
//! stays under this crate's `src` is read as before. The
//! library does not export the macro: a module of the library could expand
//! it from such a file, and a source of a binary cannot. The scan of the
//! built binaries searches each for the marks.
//!
//! Each case that reads this crate's sources whole holds `ONE_TREE` of the
//! closed-clients guard from its first statement to its end. Two of them
//! take [`crate_sources`] alone, a copy of this crate's `src` tree of the
//! case's own. The case that judges the attempts of the checkout takes
//! [`attempt_sources`] and gets one vector: inside that helper alone that
//! guard's map stands beside a copy of this crate's tree, and the helper
//! moves the map's Rust files outside this crate's `src` across into the
//! vector. The lock bounds how many of those copies stand at once in the
//! test process, whose peak resident memory the workspace lane holds to
//! `LIBRARY_PEAK_MIB` of `scripts/rust-lane.sh`, to the copies of one case.
//! A new case that holds such a copy takes it.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::Path;
use std::sync::PoisonError;

use super::chaos::{ADMITTED_MAX, Attempt, CATALOG, Candidate, DECLINED, Disposition, Point, Row};
use crate::clients_closed_tests::{
    BENCHED, DROPPED_LINE, ONE_TREE, dropped_line, follows, string_fields, walk_files,
};
use crate::oracle::guard_tests::{
    UNTERMINATED, attribute_names_path, raw_identifier, sources, string_value, tokens,
};

/// The chaos module's file, exempt from the import rules because it
/// defines the macro and the fire function.
const HOME: &str = "sim/chaos.rs";

/// The functions of [`HOME`] that must each reference the catalog's mark.
const MARKED: [&str; 2] = ["arm", "fire"];

const RENAMED: &str = "renames `chaos`";

pub(crate) struct Function<'a> {
    /// The type of the item-level `impl` block that holds the function,
    /// or `""` for a function outside every such block.
    owner: &'a str,
    via_trait: bool,
    name: &'a str,
    /// The byte offset of the `fn` keyword in the source.
    offset: usize,
    /// The token position of the `fn` keyword.
    pub(crate) start: usize,
    /// The token positions of the body's opening and closing braces.
    body: Range<usize>,
}

impl Function<'_> {
    pub(crate) fn qualified(&self) -> String {
        match (self.owner, self.via_trait) {
            ("", _) => self.name.to_owned(),
            (owner, false) => format!("{owner}::{}", self.name),
            (owner, true) => format!("{owner}::{} (trait impl)", self.name),
        }
    }
}

fn starts_a_name(token: &str) -> bool {
    token.starts_with(|c: char| c.is_alphabetic() || c == '_')
}

/// The type an item-level `impl` at `tokens[at]` implements for: the last
/// path segment ahead of the type's generic arguments, after `for` when
/// the block implements a trait.
pub(crate) fn implemented<'a>(tokens: &[&'a str], at: usize) -> (&'a str, bool) {
    let mut i = at + 1;
    if tokens.get(i) == Some(&"<") {
        let mut level = 0;
        while let Some(&token) = tokens.get(i) {
            match token {
                "<" => level += 1,
                ">" if tokens[i - 1] != "-" => level -= 1,
                _ => {}
            }
            i += 1;
            if level == 0 {
                break;
            }
        }
    }
    let header: Vec<&str> = tokens[i.min(tokens.len())..]
        .iter()
        .copied()
        .take_while(|&token| token != "{" && token != "where")
        .collect();
    let for_at = header.iter().rposition(|&token| token == "for");
    let named = for_at.map_or(&header[..], |at| &header[at + 1..]);
    let owner = named
        .iter()
        .copied()
        .take_while(|&token| token != "<")
        .filter(|token| starts_a_name(token))
        .last()
        .unwrap_or("");
    (owner, for_at.is_some())
}

/// Every function of `source` that has a body. An `impl` opens a block
/// only at item level, after a closed item, an attribute or an opening
/// brace. `impl Trait` in a signature preserves the enclosing owner.
pub(crate) fn functions<'a>(source: &'a str, tokens: &[&'a str]) -> Vec<Function<'a>> {
    enum Open<'a> {
        Impl(&'a str, bool),
        Function(usize),
        Other,
    }
    let mut out: Vec<Function<'a>> = Vec::new();
    let mut open: Vec<Open<'a>> = Vec::new();
    // `pending` tracks the `impl` or `fn` header and its parenthesis and
    // bracket depth until the body opens or a depth-zero `;` ends the
    // declaration.
    let mut pending: Option<(Open<'a>, usize)> = None;
    for (i, &token) in tokens.iter().enumerate() {
        let before = if i == 0 { "" } else { tokens[i - 1] };
        match token {
            "impl" if matches!(before, "" | "}" | ";" | "]" | "{" | "unsafe") => {
                let (owner, via_trait) = implemented(tokens, i);
                pending = Some((Open::Impl(owner, via_trait), 0));
            }
            "fn" => {
                let name = tokens.get(i + 1).copied().unwrap_or("");
                if starts_a_name(name) {
                    let (owner, via_trait) = match open.last() {
                        Some(&Open::Impl(owner, via_trait)) => (owner, via_trait),
                        _ => ("", false),
                    };
                    // An identifier token is a slice of `source`.
                    let offset = token.as_ptr() as usize - source.as_ptr() as usize;
                    out.push(Function {
                        owner,
                        via_trait,
                        name,
                        offset,
                        start: i,
                        body: 0..0,
                    });
                    pending = Some((Open::Function(out.len() - 1), 0));
                }
            }
            "(" | "[" => {
                if let Some((_, nested)) = &mut pending {
                    *nested += 1;
                }
            }
            ")" | "]" => {
                if let Some((_, nested)) = &mut pending {
                    *nested = nested.saturating_sub(1);
                }
            }
            ";" if matches!(pending, Some((_, 0))) => {
                if let Some((Open::Function(_), _)) = pending.take() {
                    out.pop();
                }
            }
            "{" => {
                let opened = match pending {
                    Some((_, nested)) if nested > 0 => Open::Other,
                    _ => pending.take().map_or(Open::Other, |(opened, _)| opened),
                };
                if let Open::Function(at) = opened {
                    out[at].body = i..i;
                }
                open.push(opened);
            }
            "}" => {
                if let Some(Open::Function(at)) = open.pop() {
                    out[at].body.end = i;
                }
            }
            _ => {}
        }
    }
    out
}

/// The innermost function whose signature or body holds token `at`, so a
/// call inside a closure belongs to the function that holds the closure
/// and a parameter's name to the function that declares it.
pub(crate) fn enclosing<'f, 'a>(
    functions: &'f [Function<'a>],
    at: usize,
) -> Option<&'f Function<'a>> {
    functions
        .iter()
        .filter(|function| (function.start..function.body.end).contains(&at))
        .max_by_key(|function| function.body.start)
}

/// `documented` joins the documentation lines for the `fn` at `offset`
/// with a single space. Intervening attribute lines keep the comment
/// attached to the function.
fn documented(source: &str, offset: usize) -> String {
    let line_start = source[..offset].rfind('\n').map_or(0, |at| at + 1);
    let lines: Vec<&str> = source[..line_start].lines().map(str::trim).collect();
    let mut above: Vec<&str> = Vec::new();
    let mut at = lines.len();
    while at > 0 {
        let line = lines[at - 1];
        let outer_doc = line
            .strip_prefix("///")
            .filter(|text| !text.starts_with('/'));
        if let Some(text) = outer_doc {
            above.push(text.trim());
            at -= 1;
        } else if line.starts_with("//") || line.starts_with("#[") {
            at -= 1;
        } else if let Some(start) = attribute_start(&lines[..at]) {
            at = start;
        } else {
            break;
        }
    }
    above.reverse();
    above.join(" ")
}

fn attribute_start(lines: &[&str]) -> Option<usize> {
    let start = lines.iter().rposition(|line| line.starts_with("#["))?;
    let balance = |text: &[&str], open: char, close: char| {
        let count = |wanted: char| {
            text.iter()
                .map(|line| line.matches(wanted).count())
                .sum::<usize>()
        };
        count(open) as isize - count(close) as isize
    };
    let spans = balance(&lines[start..=start], '[', ']') > 0
        && balance(&lines[start..], '[', ']') == 0
        && balance(&lines[start..], '(', ')') == 0
        && lines.last().is_some_and(|line| line.ends_with(']'));
    spans.then_some(start)
}

/// The finding for the tokens after the `chaos ::` at `at`: the fire
/// function named by path or anywhere in an import group, a glob import of
/// the module, or the module renamed through `self as`.
fn imported(tokens: &[&str], at: usize) -> Option<&'static str> {
    const FIRE: &str = "names `chaos::fire` by path";
    const GLOB: &str = "imports `chaos` by glob";
    match tokens.get(at + 2).copied().unwrap_or("") {
        "fire" => Some(FIRE),
        "*" => Some(GLOB),
        "{" => {
            let mut rooted: Vec<bool> = Vec::new();
            for (i, &token) in tokens.iter().enumerate().skip(at + 2) {
                let leaf = matches!(tokens[i - 1], "{" | ",");
                let in_chaos = rooted.last() == Some(&true);
                match token {
                    "{" => rooted.push(rooted.is_empty() || (in_chaos && leaf)),
                    "}" => {
                        rooted.pop();
                        if rooted.is_empty() {
                            break;
                        }
                    }
                    "fire" => return Some(FIRE),
                    "*" if in_chaos && leaf => return Some(GLOB),
                    "self" if in_chaos && tokens.get(i + 1) == Some(&"as") => {
                        return Some(RENAMED);
                    }
                    _ => {}
                }
            }
            None
        }
        _ => None,
    }
}

/// Whether the token at `at` lies in a `use` item: scanning back from `at`,
/// a `use` keyword comes before any `;`. A `use` followed by `<` is a
/// `use<..>` capture bound, and the scan passes over it.
fn in_use(tokens: &[&str], at: usize) -> bool {
    for before in (0..at).rev() {
        match tokens[before] {
            ";" => return false,
            "use" if tokens.get(before + 1) != Some(&"<") => return true,
            _ => {}
        }
    }
    false
}

/// The guard's findings over `files`, paths relative to the crate's `src`
/// with their contents.
fn violations(files: &[(String, String)]) -> Vec<String> {
    let mut found = Vec::new();
    let mut calls: Vec<(Point, String)> = Vec::new();
    for (file, source) in files {
        let tokens = tokens(source);
        if tokens.contains(&UNTERMINATED) {
            found.push(format!("{file}: {UNTERMINATED}"));
        }
        let functions = functions(source, &tokens);
        let at = |i: usize| tokens.get(i).copied().unwrap_or("");
        for i in (0..tokens.len()).filter(|&i| at(i) == "chaos") {
            if at(i + 1) == "!" && matches!(at(i + 2), "(" | "[" | "{") {
                let named = at(i + 3);
                match Point::ALL
                    .into_iter()
                    .find(|point| format!("{point:?}") == named)
                {
                    Some(point) => {
                        let function = enclosing(&functions, i)
                            .map(Function::qualified)
                            .unwrap_or_default();
                        calls.push((point, format!("{file} {function}")));
                    }
                    None => found.push(format!("{file}: `chaos!({named})` names no catalog row")),
                }
            }
            if file == HOME {
                continue;
            }
            let finding = match at(i + 1) {
                "::" => imported(&tokens, i),
                "as" if in_use(&tokens, i) => Some(RENAMED),
                _ => None,
            };
            if let Some(finding) = finding {
                found.push(format!("{file}: {finding}"));
            }
        }
        if file == HOME {
            found.extend(home_violations(&tokens, &functions));
        }
    }
    if !files.iter().any(|(file, _)| file == HOME) {
        found.push(format!("{HOME} is missing"));
    }
    for row in &CATALOG {
        let sites: Vec<&str> = calls
            .iter()
            .filter(|(point, _)| *point == row.point)
            .map(|(_, site)| site.as_str())
            .collect();
        let expected = format!("{} {}", row.file, row.function);
        if sites != [expected.as_str()] {
            found.push(format!(
                "{}: calls in {sites:?}, one in {expected} expected",
                row.name
            ));
        }
        let docs: Vec<String> = files
            .iter()
            .find(|(file, _)| file == row.file)
            .map(|(_, source)| {
                functions(source, &tokens(source))
                    .iter()
                    .filter(|function| function.qualified() == row.function)
                    .map(|function| documented(source, function.offset))
                    .collect()
            })
            .unwrap_or_default();
        if docs.len() > 1 {
            found.push(format!(
                "{}: {} defines {} {} times",
                row.name,
                row.file,
                row.function,
                docs.len()
            ));
        }
        if !docs.iter().any(|doc| doc.contains(row.permits)) {
            found.push(format!(
                "{}: the documentation of {} in {} lacks the permitting text `{}`",
                row.name, row.function, row.file, row.permits
            ));
        }
    }
    found
}

/// The findings over the chaos module's own tokens: the macro a non-test
/// build compiles expands to the one token `false`, and each function of
/// [`MARKED`] holds `black_box(MARK)`.
fn home_violations(tokens: &[&str], functions: &[Function<'_>]) -> Vec<String> {
    let mut found = Vec::new();
    let head = [
        "cfg",
        "(",
        "not",
        "(",
        "test",
        ")",
        ")",
        "]",
        "macro_rules",
        "!",
        "chaos",
        "{",
    ];
    let arm = [
        "(", "$", "point", ":", "ident", ")", "=", ">", "{", "false", "}", ";", "}",
    ];
    let expands_to_false = tokens
        .windows(head.len())
        .position(|window| window == head)
        .is_some_and(|at| tokens[at + head.len()..].starts_with(&arm));
    if !expands_to_false {
        found.push(format!(
            "{HOME}: the non-test `chaos!` expands to other than `false`"
        ));
    }
    let reference = ["black_box", "(", "MARK", ")"];
    for name in MARKED {
        let marked = functions
            .iter()
            .filter(|function| function.owner.is_empty() && function.name == name)
            .any(|function| {
                tokens[function.body.clone()]
                    .windows(reference.len())
                    .any(|window| window == reference)
            });
        if !marked {
            found.push(format!("{HOME}: `{name}` holds no `black_box(MARK)`"));
        }
    }
    found
}

/// `predicate` must contain the tokens inside `cfg(..)` as slices of
/// `source`. A `true` result means the predicate is false when the build
/// disables both `test` and the `measure` feature.
pub(crate) fn excludes_non_test(source: &str, predicate: &[&str]) -> bool {
    weighed(source, whole(predicate), false, Some(false)) == Some(false)
}

/// `predicate` must contain the tokens inside `cfg(..)` as slices of
/// `source`. A `true` result means the predicate is false in every build
/// that disables `test`, with the `measure` feature on or off.
pub(crate) fn excludes_without_test(source: &str, predicate: &[&str]) -> bool {
    weighed(source, whole(predicate), false, None) == Some(false)
}

/// `predicate` must contain the tokens inside `cfg(..)` as slices of
/// `source`. A `true` result means the predicate is false in every build
/// that enables `test`, with the `measure` feature on or off.
pub(super) fn excludes_test(source: &str, predicate: &[&str]) -> bool {
    weighed(source, whole(predicate), true, None) == Some(false)
}

fn whole<'t, 'a>(predicate: &'t [&'a str]) -> &'t [&'a str] {
    match predicate {
        [rest @ .., ","] => rest,
        _ => predicate,
    }
}

/// `weighed` evaluates `predicate` with `test` at the given value. `measure` supplies the `measure`
/// feature's truth value; `None` leaves that value unknown.
fn weighed(source: &str, predicate: &[&str], test: bool, measure: Option<bool>) -> Option<bool> {
    let parts = |inner| -> Vec<Option<bool>> {
        let each = |piece| weighed(source, piece, test, measure);
        arguments(inner).into_iter().map(each).collect()
    };
    match predicate {
        ["test"] => Some(test),
        [literal @ ("true" | "false")] if !raw_identifier(source, literal) => {
            Some(*literal == "true")
        }
        [feature, "=", "\"\""]
            if *feature == "feature"
                && string_value(source, feature).as_deref() == Some("measure") =>
        {
            measure
        }
        ["all", "(", inner @ .., ")"] => match parts(inner) {
            values if values.contains(&Some(false)) => Some(false),
            values if values.iter().all(|value| *value == Some(true)) => Some(true),
            _ => None,
        },
        ["any", "(", inner @ .., ")"] => match parts(inner) {
            values if values.contains(&Some(true)) => Some(true),
            values if values.iter().all(|value| *value == Some(false)) => Some(false),
            _ => None,
        },
        ["not", "(", inner @ .., ")"] => match parts(inner).as_slice() {
            [value] => value.map(|value| !value),
            _ => None,
        },
        _ => None,
    }
}

/// `tokens` split at its commas outside parentheses, with empty pieces
/// dropped.
fn arguments<'t, 'a>(tokens: &'t [&'a str]) -> Vec<&'t [&'a str]> {
    let (mut out, mut level, mut start) = (Vec::new(), 0_usize, 0);
    for (i, &token) in tokens.iter().enumerate() {
        match token {
            "(" => level += 1,
            ")" => level = level.saturating_sub(1),
            "," if level == 0 => {
                out.push(&tokens[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&tokens[start..]);
    out.retain(|piece| !piece.is_empty());
    out
}

/// The position of the bracket that closes the one at `tokens[open]`,
/// counting parentheses, brackets and braces alike.
pub(crate) fn closing(tokens: &[&str], open: usize) -> usize {
    let mut level = 0_usize;
    for (i, &token) in tokens.iter().enumerate().skip(open) {
        match token {
            "(" | "[" | "{" => level += 1,
            ")" | "]" | "}" if level <= 1 => return i,
            ")" | "]" | "}" => level -= 1,
            _ => {}
        }
    }
    tokens.len()
}

/// The end, exclusive, of the item, statement, field, argument or
/// parameter that starts at `tokens[from]`, where `tokens` are slices of
/// `source`: after its first `;` outside brackets, its first `,` outside
/// brackets and generic arguments, or its first braced block outside
/// brackets together with any `else` blocks that follow it; or before the
/// `)`, `]`, `}` or `>` that closes the list or block holding it. A `<`
/// opens a generic argument list when it stands against a name or `::`,
/// as rustfmt writes one; rustfmt writes a comparison or shift between
/// spaces. A `>` immediately following the `>` that closed the range's
/// last open generic argument list closes the list holding the range. A
/// match arm's `=>` ends the lists its guard opened, and its
/// value opens none. The flag is set for a range that reaches its block's
/// end past an open `<`, which can hide the fields or arms after it. A
/// `where` clause ends the range at its first comma outside brackets and
/// generic arguments, the one rustfmt writes behind a single bound
/// included, and a turbofish of two arguments in an arm's value ends it
/// at their comma: either reads test code as compiled. A test-only last
/// parameter of a closure ends it after the closure's body.
pub(crate) fn item_end(source: &str, tokens: &[&str], from: usize) -> (usize, bool) {
    // Only `<` and `>` tokens are asked, and each is a slice of `source`.
    let before = |token: &str| {
        let at = token.as_ptr() as usize - source.as_ptr() as usize;
        source[..at].chars().next_back().unwrap_or(' ')
    };
    let (mut level, mut angle, mut arm) = (0_usize, 0_usize, false);
    // The position of the `>` that closed the range's last open generic
    // argument list.
    let mut shut = None;
    let mut i = from;
    while let Some(&token) = tokens.get(i) {
        let previous = tokens[i - 1];
        match token {
            "{" if level == 0 => {
                i = closing(tokens, i) + 1;
                if tokens.get(i) != Some(&"else") {
                    return (i, false);
                }
            }
            "(" | "[" | "{" => level += 1,
            ")" | "]" | "}" if level == 0 => return (i, angle > 0),
            ")" | "]" | "}" => level -= 1,
            ";" if level == 0 => return (i + 1, false),
            "," if level == 0 && angle == 0 => return (i + 1, false),
            "<" if level == 0 && !arm => {
                let glued = before(token);
                if glued.is_alphanumeric() || matches!(glued, '_' | ':') {
                    angle += 1;
                }
            }
            ">" if level == 0 && previous == "=" => (angle, arm) = (0, true),
            ">" if level == 0 && previous == "-" => {}
            ">" if level == 0 && angle > 0 => {
                angle -= 1;
                if angle == 0 {
                    shut = Some(i);
                }
            }
            ">" if level == 0 => {
                let glued = before(token);
                let closes = glued == '>' && shut == Some(i - 1);
                if closes || (!glued.is_whitespace() && !matches!(glued, '<' | '>')) {
                    return (i, false);
                }
            }
            _ => {}
        }
        i += 1;
    }
    (tokens.len(), angle > 0)
}

/// The token ranges of `tokens`, slices of `source`, that a build with
/// `test` off and the `measure` feature off treats as inactive: each item or statement under an outer `cfg`
/// attribute whose predicate [`excludes_non_test`], from its first
/// attribute to its end; and the count of those ranges that [`item_end`]
/// flags.
pub(crate) fn test_only(source: &str, tokens: &[&str]) -> (Vec<Range<usize>>, usize) {
    left_out(source, tokens, excludes_non_test)
}

pub(crate) fn left_out(
    source: &str,
    tokens: &[&str],
    excludes: fn(&str, &[&str]) -> bool,
) -> (Vec<Range<usize>>, usize) {
    let attribute = |i: usize| tokens.get(i) == Some(&"#") && tokens.get(i + 1) == Some(&"[");
    let (mut out, mut open) = (Vec::new(), 0);
    let mut i = 0;
    while i < tokens.len() {
        if !attribute(i) {
            i += 1;
            continue;
        }
        let start = i;
        let mut excluded = false;
        while attribute(i) {
            // At least `i + 2`: the closing bracket, or the token count for
            // an attribute the file leaves unclosed.
            let close = closing(tokens, i + 1);
            if let ["cfg", "(", predicate @ .., ")"] = &tokens[i + 2..close] {
                excluded |= excludes(source, predicate);
            }
            i = close + 1;
        }
        if excluded {
            let (end, unclosed) = item_end(source, tokens, i);
            open += usize::from(unclosed);
            i = end;
            out.push(start..i);
        }
    }
    (out, open)
}

/// The text of the string literal that follows `token`, a slice of
/// `source`, when no other token stands between them but `=`, `!` and
/// `(`.
fn literal_after<'a>(source: &'a str, token: &str) -> Option<&'a str> {
    let after = token.as_ptr() as usize - source.as_ptr() as usize + token.len();
    let rest = source[after..].trim_start_matches(|c: char| c.is_whitespace() || "=!(".contains(c));
    let text = rest.strip_prefix('"')?;
    text.find('"').map(|end| &text[..end])
}

/// What the attributes of a `mod` declaration say of its file.
#[derive(Debug, PartialEq)]
enum ModulePath<'a> {
    /// No attribute names `path`.
    Default,
    /// A `path = "..."` attribute names this file.
    Literal(&'a str),
    /// An attribute names `path` in a form the walk leaves unread: a raw
    /// or computed value, a literal that holds a backslash, whose escapes
    /// the walk does not decode, or a control character, since the compiler
    /// reads a line break written as CR LF as LF alone, or a `cfg_attr`.
    Unread,
}

/// The `path` attribute among the attributes of the `mod` at
/// `tokens[at]`, read past its visibility, `pub(in a::b)` included.
fn path_attribute<'a>(source: &'a str, tokens: &[&'a str], at: usize) -> ModulePath<'a> {
    // The opening bracket matched by the closer at `tokens[close]`.
    let opening = |close: usize, open: &str, shut: &str| {
        let mut level = 0_usize;
        (0..=close).rev().find(|&j| {
            if tokens[j] == shut {
                level += 1;
            } else if tokens[j] == open {
                level -= 1;
            }
            level == 0
        })
    };
    let mut i = at;
    if i > 0 && tokens[i - 1] == ")" {
        if let Some(open) = opening(i - 1, "(", ")")
            && open > 0
            && tokens[open - 1] == "pub"
        {
            i = open - 1;
        }
    } else if i > 0 && tokens[i - 1] == "pub" {
        i -= 1;
    }
    let mut found = ModulePath::Default;
    while i > 1 && tokens[i - 1] == "]" {
        let Some(open) = opening(i - 1, "[", "]").filter(|&open| open > 0) else {
            break;
        };
        if tokens[open - 1] != "#" {
            break;
        }
        if attribute_names_path(&tokens[open..i]) {
            let plain = tokens[open + 1..i] == ["path", "=", "\"\"", "]"];
            found = plain
                .then(|| literal_after(source, tokens[open + 1]))
                .flatten()
                .filter(|path| !path.contains(|c: char| c == '\\' || c.is_control()))
                .map_or(ModulePath::Unread, ModulePath::Literal);
        }
        i = open - 1;
    }
    found
}

/// `relative` resolved against `dir`, both `/`-separated paths relative
/// to the crate's `src`, with `.` and `..` segments applied. A `..` with
/// no directory left to leave is kept, so a path that leaves `src`
/// resolves to its file's place against `src`, written with leading `..`
/// segments ([`outside`]); `None` for an absolute path.
fn resolved(dir: &str, relative: &str) -> Option<String> {
    if relative.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|part| !part.is_empty()).collect();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|&last| last != "..") => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Whether `file`, a path relative to the crate's `src`, stands outside
/// it. No reader gives a key that names again a directory the path has
/// left, so a path that leaves `src` and returns, or that leaves the crate
/// and names it again, names no file of the walk.
fn outside(file: &str) -> bool {
    file.split('/').next() == Some("..")
}

/// Whether `file`, a key outside `src`, stands under the `benches` of a
/// crate other than the packages whose `benches` the closed-gates rule
/// reads (`clients_closed_tests::BENCHED`), of which this crate is one.
/// Another crate's `benches` is `../../NAME/benches` against this crate's
/// `src`. The closed-gates rule reads no file there, so a module of the
/// library that took one by a followed path would be compiled with that
/// file unread by that rule.
fn unread_benches(file: &str) -> bool {
    let mut parts = file.split('/').skip_while(|part| *part == "..");
    let (name, tree) = (parts.next(), parts.next());
    file.starts_with("../../")
        && tree == Some("benches")
        && name.is_some_and(|name| !BENCHED.contains(&format!("crates/{name}").as_str()))
}

/// The directory `name` inside `dir`, both relative to the crate's `src`.
fn child(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn parent(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// One file of the crate's product source and its token ranges
/// that a build with `test` off and the `measure` feature off treats as inactive;
/// or a file outside `src` that a declaration inside such a range names,
/// with the whole of it as one such range.
pub(super) struct Compiled<'a> {
    pub(super) file: &'a str,
    pub(super) source: &'a str,
    pub(super) tokens: Vec<&'a str>,
    pub(super) skipped: Vec<Range<usize>>,
}

/// A declaration's label, the directory that the file it names owns and
/// the files it can name, in order; or the finding for a declaration the
/// walk cannot resolve.
type Declaration = Result<(String, String, Vec<String>), String>;

/// The module declarations and `include!` calls of `unit` that the walk
/// follows or records a finding for, in file order, each with whether it
/// stands inside a skipped range; `owned` is the directory the file
/// owns. A `path` attribute resolves against the file's directory at its
/// top level, and against the owned directory below the enclosing inline
/// modules inside one. Any other declaration resolves to `NAME.rs` or
/// `NAME/mod.rs` in the owned directory below the enclosing inline modules.
/// An `include!` names a file relative to the file's directory, and the
/// included file owns its own directory.
///
/// A `path` attribute below an inline module is a finding where the file
/// does not own its directory, so that `owned` is another directory than
/// the file's, and the outermost enclosing inline module stands inside a
/// brace. The compiler resolves such an attribute against the file's
/// directory below the inline modules where the brace is a block, and
/// against the owned directory below them where the brace holds a macro's
/// input that the macro passes on at the file's top level, and the tokens
/// do not tell a block from a macro's input. Where the file owns its
/// directory the two are one, and where the outermost inline module stands
/// at the file's top level the compiler takes the owned directory as the
/// walk does, so in both the attribute is read.
///
/// A `path` attribute that leaves `src` resolves to a file where the
/// closed-clients guard's reader of declarations
/// (`clients_closed_tests::follows`) gives the declaration as one it
/// follows, so the one form that leaves a `src` tree is stated there
/// alone. That reader judges a source whole: where the source holds a
/// `path` attribute in another form, in a skipped range too, or an
/// `include!` call, none of its paths out of `src` is followed. Any other
/// `path` attribute that leaves `src`, and each `include!` that does, is a
/// finding. So are an inner attribute that names `path` and an `include!`
/// whose literal holds a backslash or a control character: the walk applies
/// no inner attribute, decodes no escape and reads the literal's text as
/// written. So is an import that renames `include`: the walk reads no call
/// under the new name.
///
/// A declaration inside a skipped range, which a build with `test` off and
/// the `measure` feature off leaves out,
/// is not walked for attempts. In a file under `src` it is not handed over:
/// the walk still reads such a range
/// for its paths, since the macro `chaos` fires in test builds and the
/// catalog guard reads `src` alone: a `path` or an `include!` there that
/// leaves `src` is a finding, in the followed form too, and so is each
/// `path` the walk does not read or does not place and an `include!` with
/// no string literal.
/// In a file outside `src` such a declaration is resolved as any other of
/// that file and handed over as one that such a build leaves out, for
/// [`compiled`] to read the file it names; where the walk cannot name that
/// file, by a `path` it does not read, does not place or does not follow or
/// an `include!` with no string literal, the declaration is a finding as
/// under `src`.
fn declarations(unit: &Compiled<'_>, owned: &str) -> Vec<(bool, Declaration)> {
    let (file, tokens) = (unit.file, &unit.tokens);
    let mut out = Vec::new();
    let mut inline: Vec<(&str, usize)> = Vec::new();
    let mut depth = 0_usize;
    // `test_only` returns disjoint ranges in ascending order.
    let mut skipped = unit.skipped.iter().peekable();
    // The end of the skipped range the walk stands in.
    let mut gated_until = 0;
    let mut i = 0;
    while i < tokens.len() {
        if let Some(range) = skipped.next_if(|range| range.start == i) {
            gated_until = range.end;
        }
        let gated = i < gated_until;
        // Inside a skipped range of a file under `src` no declaration is
        // walked, and each finding for a `path` stands, with no path out of
        // `src` followed.
        let held = gated && !outside(file);
        let below = || {
            inline
                .iter()
                .fold(owned.to_owned(), |dir, (name, _)| child(&dir, name))
        };
        let (next, after) = (tokens.get(i + 1).copied(), tokens.get(i + 2).copied());
        let declared = match (tokens[i], next, after) {
            ("mod", Some(name), Some(";")) => {
                let label = format!("module `{name}`");
                Some(match path_attribute(unit.source, tokens, i) {
                    ModulePath::Default => {
                        let dir = child(&below(), name);
                        let candidates = vec![format!("{dir}.rs"), format!("{dir}/mod.rs")];
                        Ok((label, dir, candidates))
                    }
                    // The outermost inline module stands inside a brace. The
                    // compiler leaves the owned directory where the brace is a
                    // block and keeps it where a macro passes the tokens on.
                    ModulePath::Literal(_)
                        if owned != parent(file)
                            && inline.first().is_some_and(|&(_, at)| at > 0) =>
                    {
                        Err(format!(
                            "{file}: {label} names a `path` below an inline module inside a brace, which the walk does not place"
                        ))
                    }
                    ModulePath::Literal(path) => {
                        let base = if inline.is_empty() {
                            parent(file).to_owned()
                        } else {
                            below()
                        };
                        let followed = |target: &str| {
                            !outside(target) || (!held && follows(unit.source, name, path))
                        };
                        match resolved(&base, path).filter(|target| followed(target)) {
                            Some(target) => Ok((label, parent(&target).to_owned(), vec![target])),
                            None => Err(format!("{file}: {label} names a path outside `src`")),
                        }
                    }
                    ModulePath::Unread => Err(format!(
                        "{file}: {label} names a `path` the walk does not read"
                    )),
                })
            }
            ("mod", Some(name), Some("{")) => {
                inline.push((name, depth));
                (path_attribute(unit.source, tokens, i) != ModulePath::Default).then(|| {
                    Err(format!(
                        "{file}: inline module `{name}` names a `path` the walk does not read"
                    ))
                })
            }
            ("include", Some("!"), _) => {
                let literal = literal_after(unit.source, tokens[i]);
                let included = literal.unwrap_or("");
                let target = resolved(parent(file), included).filter(|target| !outside(target));
                Some(match target {
                    // Outside a skipped range such a call resolves to no file.
                    _ if gated && literal.is_none() => Err(format!(
                        "{file}: `include!` names no string literal, which the walk does not read"
                    )),
                    _ if included.contains('\\') => Err(format!(
                        "{file}: `include!` names a file with a backslash, which the walk does not read"
                    )),
                    _ if included.contains(char::is_control) => Err(format!(
                        "{file}: `include!` names a file with a control character, which the walk does not read"
                    )),
                    Some(target) => Ok((
                        "`include!`".to_owned(),
                        parent(&target).to_owned(),
                        vec![target],
                    )),
                    None => Err(format!("{file}: `include!` names a path outside `src`")),
                })
            }
            // An import can give the macro another name, and the walk reads no
            // call under that name.
            ("include", Some("as"), _) => Some(Err(format!(
                "{file}: an import renames `include`, which the walk does not read"
            ))),
            ("#", Some("!"), _) if attribute_names_path(&tokens[i + 1..]) => Some(Err(format!(
                "{file}: an inner attribute names a `path` the walk does not read"
            ))),
            ("{", _, _) => {
                depth += 1;
                None
            }
            ("}", _, _) => {
                depth = depth.saturating_sub(1);
                if inline.last().is_some_and(|&(_, at)| at == depth) {
                    inline.pop();
                }
                None
            }
            _ => None,
        };
        let kept = declared.filter(|declared| !held || declared.is_err());
        out.extend(kept.map(|declared| (gated, declared)));
        i += 1;
    }
    out
}

/// The number of `path` assignments under a `[lib]` or `[[bin]]` header of
/// `manifest`. A header or key matches after its whitespace and quotes are
/// removed, so the count includes each `path` that `string_fields` reads
/// and each one written in another form: a literal or multi-line string,
/// a quoted key, or a header with whitespace or quotes.
fn target_paths(manifest: &str) -> usize {
    let spelled = |text: &str| -> String {
        text.chars()
            .filter(|c| !c.is_whitespace() && !matches!(c, '"' | '\''))
            .collect()
    };
    let mut inside = false;
    let mut count = 0;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            let header = spelled(line.split('#').next().unwrap_or(""));
            inside = header == "[lib]" || header == "[[bin]]";
        } else if inside
            && line
                .split_once('=')
                .is_some_and(|(key, _)| spelled(key) == "path")
        {
            count += 1;
        }
    }
    count
}

/// The root files of the crate's targets in `sources`: the `[lib]` table's
/// `path` or `lib.rs`, `main.rs`, each `bin/NAME.rs` and `bin/NAME/main.rs`,
/// and each `[[bin]]` table's `path` in `manifest`, the crate's
/// `Cargo.toml`, under `src` or, written with no `..`, under the crate's own
/// `benches`, whose files `sources` holds under `../benches/`; a finding for
/// each other target path, one that names no file of `sources` and
/// one that leaves `src` through a `..` to a file
/// that `sources` holds among them; and a
/// finding for the assignments [`target_paths`] counts beyond those
/// `string_fields` reads.
fn roots<'a>(sources: &BTreeMap<&'a str, &str>, manifest: &str) -> (Vec<&'a str>, Vec<String>) {
    let mut out: Vec<&str> = sources
        .keys()
        .copied()
        .filter(|file| {
            *file == "main.rs"
                || file.strip_prefix("bin/").is_some_and(|rest| {
                    !rest.contains('/')
                        || rest
                            .split_once('/')
                            .is_some_and(|(_, file)| file == "main.rs")
                })
        })
        .collect();
    let library = string_fields(manifest, "[lib]", "path");
    let binaries = string_fields(manifest, "[[bin]]", "path");
    let mut found = Vec::new();
    let unread = target_paths(manifest) - library.len() - binaries.len();
    if unread > 0 {
        found.push(format!(
            "Cargo.toml: {unread} target paths in a form the walk does not read"
        ));
    }
    let mut named: Vec<(&str, bool)> = library.into_iter().map(|path| (path, false)).collect();
    if named.is_empty() && sources.contains_key("lib.rs") {
        named.push(("src/lib.rs", false));
    }
    named.extend(binaries.into_iter().map(|path| (path, true)));
    for (path, binary) in named {
        // A target path that leaves `src` through `..` names no root: the walk reads a file
        // outside `src` only where a followed attribute names it, or where a binary's table
        // names it as its root under this crate's own `benches`, in a path with no `..`. The
        // walk reads such a root as it reads each file reached outside `src`.
        let spelled = path.trim_start_matches("./");
        let file = spelled.strip_prefix("src/");
        let file = file.filter(|file| !outside(file));
        let bench = spelled.strip_prefix("benches/");
        let bench = bench.filter(|file| binary && !file.split('/').any(|part| part == ".."));
        let bench = bench.map(|file| format!("../benches/{file}"));
        let held = file
            .and_then(|file| sources.get_key_value(file))
            .or_else(|| sources.get_key_value(bench.as_deref()?));
        match held {
            Some((&file, _)) => out.push(file),
            None => found.push(format!(
                "Cargo.toml: target path {path}, which the walk does not read"
            )),
        }
    }
    (out, found)
}

/// The files of `files` that a build with `test` off and the `measure`
/// feature off compiles, walked from
/// the roots that `manifest`, the crate's `Cargo.toml`, gives
/// ([`roots`]), and the walk's findings: a name two files share, a target
/// path that names no file of `files` under `src`, a declaration that
/// resolves to no file or that the walk does not read or does not place, a
/// file whose first
/// line the compiler drops (`clients_closed_tests::dropped_line`), a
/// followed path out of `src` to a file outside `files`, a declaration
/// inside a skipped range whose `path` leaves `src`, in a file the walk
/// reads or in a
/// file under `src` that it does not reach, and a file whose skipped
/// ranges reach their block's end past an open `<`. Beside those files it
/// gives each file outside `src` that a declaration inside a skipped
/// range of a file outside `src`
/// names, and each file that a declaration of such a file names in turn.
/// Such a file is read whole as a skipped range is, so no attempt is
/// counted in it, and it is held as each reached file outside `src` is; a
/// file that a build with `test` off and the `measure` feature off compiles
/// as well is given once, by that build's reading.
///
/// The walk follows each declaration outside the skipped ranges as Cargo
/// does ([`declarations`]), once for each pair of a file and the directory
/// it owns, so a file reached as two modules resolves the children of
/// each. `clients_closed_tests::binary_sources` walks the binaries'
/// declarations by the same resolution, and differs in three things: it
/// also walks the declarations in the ranges this walk skips; it follows
/// one form of `path`, out of `src` or not, and refuses every other form
/// and `include!`; and it records a declaration with two files and walks
/// both, where this walk takes the first. Both refuse an import that
/// renames `include`.
pub(super) fn compiled<'a>(
    files: &'a [(String, String)],
    manifest: &str,
) -> (Vec<Compiled<'a>>, Vec<String>) {
    let mut sources: BTreeMap<&str, &str> = BTreeMap::new();
    let mut found = Vec::new();
    for (file, source) in files {
        if sources.insert(file, source).is_some() {
            found.push(format!("{file}: two sources share the name"));
        }
    }
    let (roots, refused) = roots(&sources, manifest);
    found.extend(refused);
    let mut pending: Vec<(&str, String, bool)> = roots
        .into_iter()
        .map(|file| (file, parent(file).to_owned(), false))
        .collect();
    let mut units: BTreeMap<&str, Compiled<'a>> = BTreeMap::new();
    // The files outside `src` that a declaration inside a skipped range
    // names, each read whole as a skipped range is.
    let mut tests: BTreeMap<&str, Compiled<'a>> = BTreeMap::new();
    let mut walked = BTreeSet::new();
    while let Some((file, owned, gated)) = pending.pop() {
        if !walked.insert((file, owned.clone(), gated)) {
            continue;
        }
        let read = if gated { &mut tests } else { &mut units };
        let unit = read.entry(file).or_insert_with(|| {
            let source = sources[file];
            let tokens = tokens(source);
            if dropped_line(source) {
                found.push(format!("{file}: {DROPPED_LINE}"));
            }
            let (skipped, open) = if gated {
                (std::iter::once(0..tokens.len()).collect(), 0)
            } else {
                test_only(source, &tokens)
            };
            if open > 0 {
                found.push(format!(
                    "{file}: {open} skipped ranges reach their block's end past an open `<`"
                ));
            }
            Compiled {
                file,
                source,
                tokens,
                skipped,
            }
        });
        for (below, declared) in declarations(unit, &owned) {
            let finding = match declared {
                Ok((label, owns, candidates)) => match candidates
                    .iter()
                    .find_map(|target| sources.get_key_value(target.as_str()))
                {
                    Some((&target, _)) => {
                        pending.push((target, owns, below));
                        continue;
                    }
                    None if matches!(candidates.as_slice(), [target] if outside(target)) => {
                        format!("{file}: {label} names a path outside `src`")
                    }
                    None => format!("{file}: {label} resolves to no file"),
                },
                Err(finding) => finding,
            };
            if !found.contains(&finding) {
                found.push(finding);
            }
        }
    }
    // A file under `src` that the walk does not reach is left out of a build
    // with `test` off and the `measure` feature off, so the whole of it is read
    // as a skipped range is. It is taken as one that owns its directory,
    // the shallowest directory its declarations can resolve against. Its
    // first line is asked of every such file, since behind a dropped line
    // the tokens can read the file's code as a comment; its declarations are
    // read where its text holds the letters `path` or `include`.
    for (&file, &source) in &sources {
        if outside(file) || units.contains_key(file) {
            continue;
        }
        if dropped_line(source) {
            found.push(format!("{file}: {DROPPED_LINE}"));
        }
        if !source.contains("path") && !source.contains("include") {
            continue;
        }
        let tokens = tokens(source);
        let unit = Compiled {
            file,
            source,
            skipped: std::iter::once(0..tokens.len()).collect(),
            tokens,
        };
        for finding in declarations(&unit, parent(file))
            .into_iter()
            .filter_map(|(_, declared)| declared.err())
        {
            if !found.contains(&finding) {
                found.push(finding);
            }
        }
    }
    // A file that a build with `test` off and the `measure` feature off
    // compiles is judged by that reading.
    tests.retain(|file, _| !units.contains_key(file));
    let units = units.into_values().chain(tests.into_values());
    (units.collect(), found)
}

/// The findings over the nonblocking attempts of `files`, the crate's
/// source, with `manifest` its `Cargo.toml`: the walk's ([`compiled`]); a
/// call of an [`Attempt`] kind in a function that neither a row of
/// `catalog` with that kind nor a row of `declined` names; a row of either
/// whose function holds no call of its kind; a row of `declined` whose
/// file defines its function twice, that repeats another's attempt, or
/// that names a cataloged attempt; a row with an empty outcome; a declined
/// row with an empty reason; an admitted row whose point has no row of
/// `catalog` in its file, or that names the point of an earlier admitted
/// row; more than [`ADMITTED_MAX`] admitted rows; a file outside `src`
/// that names `chaos`, since the catalog guard reads `src` alone; a
/// file reached under the `benches` of a crate whose `benches` the
/// closed-gates rule does not read ([`unread_benches`]); and a file reached
/// under another member's `src/bin`, the place by which the closed-gates
/// rule knows one binary's own sources and admits names there that it
/// admits in no library source.
/// A call is any mention of a kind's method name: a method or path call,
/// a path or a bare name passed as a value, a closure called by that name,
/// or a name a macro receives and may write a call from. Three mentions
/// stand apart: the name a `fn` item declares, a name inside a `use`
/// item, and a path segment ahead of a `::` that opens a longer path
/// (a `::<` turbofish belongs to a call).
fn attempt_violations(
    files: &[(String, String)],
    manifest: &str,
    catalog: &[Row],
    declined: &[Candidate],
) -> Vec<String> {
    let (compiled, mut found) = compiled(files, manifest);
    let mut held: Vec<(&str, String, Attempt)> = Vec::new();
    let mut defined: Vec<(&str, String)> = Vec::new();
    for file in &compiled {
        if outside(file.file) && file.tokens.contains(&"chaos") {
            found.push(format!(
                "{}: names `chaos` outside `src`, where the catalog guard does not read",
                file.file
            ));
        }
        if unread_benches(file.file) {
            found.push(format!(
                "{}: a file under a `benches` that the closed-gates rule does not read",
                file.file
            ));
        }
        let member = file.file.strip_prefix("../../");
        let member = member.and_then(|rest| rest.split_once('/'));
        if member.is_some_and(|(_, tree)| tree.starts_with("src/bin/")) {
            found.push(format!(
                "{}: a file under another member's `src/bin`, which the closed-gates rule reads as a binary's own source",
                file.file
            ));
        }
        let skipped = |i: usize| file.skipped.iter().any(|range| range.contains(&i));
        let functions = functions(file.source, &file.tokens);
        defined.extend(
            functions
                .iter()
                .filter(|function| !skipped(function.body.start))
                .map(|function| (file.file, function.qualified())),
        );
        let at = |i: usize| file.tokens.get(i).copied().unwrap_or("");
        for i in 1..file.tokens.len() {
            let Some(kind) = Attempt::ALL.into_iter().find(|kind| kind.method() == at(i)) else {
                continue;
            };
            let declared = at(i - 1) == "fn";
            let segment = at(i + 1) == "::" && at(i + 2) != "<";
            if declared || segment || skipped(i) || in_use(&file.tokens, i) {
                continue;
            }
            let Some(function) = enclosing(&functions, i).map(Function::qualified) else {
                let finding = format!(
                    "{}: `{}` stands outside every function, where no row names it",
                    file.file,
                    kind.method()
                );
                if !found.contains(&finding) {
                    found.push(finding);
                }
                continue;
            };
            if !held.contains(&(file.file, function.clone(), kind)) {
                held.push((file.file, function, kind));
            }
        }
    }
    let holds = |file: &str, function: &str, kind: Attempt| {
        held.iter()
            .any(|(at, name, made)| (*at, name.as_str(), *made) == (file, function, kind))
    };
    for (file, function, kind) in &held {
        let cataloged = catalog.iter().any(|row| {
            (row.file, row.function, row.attempt) == (*file, function.as_str(), Some(*kind))
        });
        let listed = declined
            .iter()
            .any(|row| (row.file, row.function, row.kind) == (*file, function.as_str(), *kind));
        if !cataloged && !listed {
            found.push(format!(
                "{file} {function}: `{}` is named by neither the catalog nor the declined table",
                kind.method()
            ));
        }
    }
    for row in catalog {
        if let Some(kind) = row.attempt
            && !holds(row.file, row.function, kind)
        {
            found.push(format!(
                "{} {}: the catalog row names a `{}` call the function does not hold",
                row.file,
                row.function,
                kind.method()
            ));
        }
    }
    for (at, row) in declined.iter().enumerate() {
        let key = (row.file, row.function, row.kind);
        if !holds(row.file, row.function, row.kind) {
            found.push(format!(
                "{} {}: the row names a `{}` call the function does not hold",
                row.file,
                row.function,
                row.kind.method()
            ));
        }
        let definitions = defined
            .iter()
            .filter(|(file, name)| (*file, name.as_str()) == (row.file, row.function))
            .count();
        if definitions > 1 {
            found.push(format!(
                "{} {}: the file defines the function {definitions} times",
                row.file, row.function
            ));
        }
        if declined[..at]
            .iter()
            .any(|other| (other.file, other.function, other.kind) == key)
        {
            found.push(format!(
                "{} {}: a second row names its `{}`",
                row.file,
                row.function,
                row.kind.method()
            ));
        }
        if catalog
            .iter()
            .any(|other| (other.file, other.function, other.attempt) == (key.0, key.1, Some(key.2)))
        {
            found.push(format!(
                "{} {}: a declined row names the catalog's `{}`",
                row.file,
                row.function,
                row.kind.method()
            ));
        }
        if row.outcome.trim().is_empty() {
            found.push(format!(
                "{} {}: a row with an empty outcome",
                row.file, row.function
            ));
        }
        if matches!(row.disposition, Disposition::Declined(reason) if reason.trim().is_empty()) {
            found.push(format!(
                "{} {}: a declined row with an empty reason",
                row.file, row.function
            ));
        }
        if let Disposition::Admitted(point) = row.disposition {
            if !catalog
                .iter()
                .any(|other| (other.point, other.file) == (point, row.file))
            {
                found.push(format!(
                    "{} {}: an admitted row whose point {point:?} has no catalog row in the file",
                    row.file, row.function
                ));
            }
            if declined[..at]
                .iter()
                .any(|other| other.disposition == row.disposition)
            {
                found.push(format!(
                    "{} {}: a second admitted row names {point:?}",
                    row.file, row.function
                ));
            }
        }
    }
    let admitted = declined
        .iter()
        .filter(|row| matches!(row.disposition, Disposition::Admitted(_)))
        .count();
    if admitted > ADMITTED_MAX {
        found.push(format!("{admitted} rows admitted, at most {ADMITTED_MAX}"));
    }
    found
}

pub(super) fn crate_sources() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&dir, &dir, &mut files);
    files
}

/// The files the attempt guard reads: [`crate_sources`], and each Rust
/// file outside this crate's `src` in the map the closed-clients guard's
/// walk reads, keyed by its place against this crate's `src`, so with
/// leading `..` segments ([`outside`]). That guard's map is read first: its
/// readers refuse a link at this crate's directory and at its `src`, which
/// `crate_sources` then reads.
fn attempt_sources() -> Vec<(String, String)> {
    let name = Path::new(env!("CARGO_MANIFEST_DIR")).file_name().unwrap();
    let src = ["crates", name.to_str().unwrap(), "src"];
    let walked = walk_files();
    let mut files = crate_sources();
    for (path, text) in walked {
        let parts: Vec<&str> = path.split('/').collect();
        let shared = src.iter().zip(&parts).take_while(|(a, b)| a == b).count();
        if shared < src.len() && path.ends_with(".rs") {
            let above = "../".repeat(src.len() - shared);
            files.push((format!("{above}{}", parts[shared..].join("/")), text));
        }
    }
    files
}

/// `files` with `file`'s contents replaced through `edit`, which must
/// change them, so a fixture whose anchor text is gone fails here.
fn edited(
    mut files: Vec<(String, String)>,
    file: &str,
    edit: impl FnOnce(&str) -> String,
) -> Vec<(String, String)> {
    let entry = files
        .iter_mut()
        .find(|(name, _)| name == file)
        .expect("a crate source");
    let changed = edit(&entry.1);
    assert_ne!(changed, entry.1, "the fixture edits {file}");
    entry.1 = changed;
    files
}

fn added(mut files: Vec<(String, String)>, file: &str, source: &str) -> Vec<(String, String)> {
    files.push((file.to_owned(), source.to_owned()));
    files
}

/// `source` with its first `from` after the first `after` replaced by `to`.
fn replaced_after(source: &str, after: &str, from: &str, to: &str) -> String {
    let (head, tail) = source.split_at(source.find(after).expect("the fixture's anchor"));
    format!("{head}{}", tail.replacen(from, to, 1))
}

#[test]
fn the_catalog_and_the_call_sites_agree() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let found = violations(&crate_sources());
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn only_the_measure_feature_joins_test_in_leaving_an_item_out() {
    let skipped = |predicate: &str| {
        let source = format!("#[cfg({predicate})]\nfn f() {{}}\nfn g() {{}}\n");
        let (ranges, open) = test_only(&source, &tokens(&source));
        assert_eq!(open, 0, "{predicate}");
        ranges.len()
    };
    let marked = |marks: usize| format!("feature = r{0}\"measure\"{0}", "#".repeat(marks));
    for predicate in [
        "test",
        "feature = \"measure\"",
        "any(test, feature = \"measure\")",
        "all(unix, feature = \"measure\")",
        "feature = r\"measure\"",
        "feature = r#\"measure\"#",
        "feature = \"meas\\x75re\"",
        "feature = \"\\u{6d}easure\"",
        "feature /* a */ = /* b */ \"measure\"",
        "any(test, feature = r\"measure\")",
        "any(test, feature = \"meas\\x75re\")",
        "any(test, feature /* a */ = \"measure\")",
        "feature = \"meas\\\n    ure\"",
        "any(test, feature = \"meas\\\r\nure\")",
        "test,",
        "feature = \"measure\",",
        "any(test, feature = \"measure\",),",
        "not(not(feature = \"measure\"))",
        "not(not(test))",
        "not(any(unix, not(test)))",
        "all(unix, not(not(test)))",
        "false",
        "any()",
        "feature = \"\\u{6_d}easure\"",
        "feature = \"\\u{6d_}easure\"",
        marked(255).as_str(),
    ] {
        assert_eq!(skipped(predicate), 1, "{predicate}");
    }
    for predicate in [
        "feature = \"other\"",
        "any(test, feature = \"other\")",
        "any(test, feature = \"measured\")",
        "feature = r\"measured\"",
        "feature = \"\\u{000006d}easure\"",
        "feature = \"meas\\\rure\"",
        "not(feature = \"measure\")",
        "unix",
        "not(test)",
        "not(any(test, feature = \"measure\"))",
        "not(unix)",
        "any(unix, test)",
        "true",
        "all()",
        "r#true",
        "not(r#true)",
        "not(r#false)",
        "r#false",
        "test,,",
        "feature = \"\\u{_6d}easure\"",
        "feature = \"\\u{+6d}easure\"",
        "feature = \"\\u{6d\"",
        marked(256).as_str(),
    ] {
        assert_eq!(skipped(predicate), 0, "{predicate}");
    }
}

/// Each fixture breaks one rule over the chaos module's file and the
/// files the catalog names, and the guard reports that rule's finding
/// alone. The whole-crate scan is `the_catalog_and_the_call_sites_agree`.
#[test]
fn each_fixture_fails_its_own_rule() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const GATE: &str = "storage/gate.rs";
    const CAPTURE: &str = "storage/capture.rs";
    const GATE_CALL: &str = "crate::sim::chaos::chaos!(GateBusy)";
    let files: Vec<(String, String)> = crate_sources()
        .into_iter()
        .filter(|(file, _)| file == HOME || CATALOG.iter().any(|row| row.file == file))
        .collect();
    assert_eq!(violations(&files), [""; 0]);
    let unknown = added(
        files.clone(),
        "storage/fixture.rs",
        "fn f() -> bool { crate::sim::chaos::chaos!(SlotBusy) }",
    );
    assert_eq!(
        violations(&unknown),
        ["storage/fixture.rs: `chaos!(SlotBusy)` names no catalog row"]
    );
    for call in [
        "crate::sim::chaos::chaos!(GateBusy)",
        "crate::sim::chaos::chaos![GateBusy]",
        "crate::sim::chaos::chaos!{GateBusy}",
    ] {
        let twice = added(
            files.clone(),
            "storage/gate_fixture.rs",
            &format!("fn f() -> bool {{ {call} }}"),
        );
        assert_eq!(
            violations(&twice),
            [
                r#"gate-busy: calls in ["storage/gate.rs Gate::try_lock", "storage/gate_fixture.rs f"], one in storage/gate.rs Gate::try_lock expected"#
            ],
            "{call}"
        );
    }
    let moved = added(
        edited(files.clone(), CAPTURE, |source| {
            source.replace("crate::sim::chaos::chaos!(CaptureBusy)", "false")
        }),
        "storage/publish_fixture.rs",
        "fn f() -> bool { crate::sim::chaos::chaos!(CaptureBusy) }",
    );
    assert_eq!(
        violations(&moved),
        [
            r#"capture-busy: calls in ["storage/publish_fixture.rs f"], one in storage/capture.rs Pool::capture_membership_lock expected"#
        ]
    );
    let elsewhere = edited(files.clone(), GATE, |source| {
        source
            .replace(
                "fn attempt(&self",
                &format!("fn is_held(&self) -> bool {{ {GATE_CALL} }}\n    fn attempt(&self"),
            )
            .replace(&format!("{GATE_CALL})"), "false)")
    });
    assert_eq!(
        violations(&elsewhere),
        [
            r#"gate-busy: calls in ["storage/gate.rs Gate::is_held"], one in storage/gate.rs Gate::try_lock expected"#
        ]
    );
    // `RootGate::try_lock` shares the method name and the file.
    let sibling = edited(files.clone(), GATE, |source| {
        source.replace(&format!("{GATE_CALL})"), "false)").replace(
            "let mut guard = self.0.try_lock()?;",
            &format!("let _ = {GATE_CALL};\n        let mut guard = self.0.try_lock()?;"),
        )
    });
    assert_eq!(
        violations(&sibling),
        [
            r#"gate-busy: calls in ["storage/gate.rs RootGate::try_lock"], one in storage/gate.rs Gate::try_lock expected"#
        ]
    );
    let through_trait = edited(files.clone(), GATE, |source| {
        format!(
            "{}\ntrait Probe {{ fn try_lock(&self) -> bool; }}\n\
             impl<W: GateWord> Probe for Gate<W> {{\n    fn try_lock(&self) -> bool {{ {GATE_CALL} }}\n}}\n",
            source.replace(&format!("{GATE_CALL})"), "false)")
        )
    });
    assert_eq!(
        violations(&through_trait),
        [
            r#"gate-busy: calls in ["storage/gate.rs Gate::try_lock (trait impl)"], one in storage/gate.rs Gate::try_lock expected"#
        ]
    );
    let nested = edited(files.clone(), GATE, |source| {
        format!(
            "{}\nmod inner {{\n    struct Gate;\n    impl Gate {{\n        \
             fn try_lock(&self) -> bool {{ {GATE_CALL} }}\n    }}\n}}\n",
            source.replace(&format!("{GATE_CALL})"), "false)")
        )
    });
    assert_eq!(
        violations(&nested),
        ["gate-busy: storage/gate.rs defines Gate::try_lock 2 times"]
    );
    let removed = edited(files.clone(), GATE, |source| {
        source.replace(GATE_CALL, "false")
    });
    assert_eq!(
        violations(&removed),
        ["gate-busy: calls in [], one in storage/gate.rs Gate::try_lock expected"]
    );
    // Each rewording changes the asking method's own copy of the text and
    // preserves the matching text in a sibling method's documentation.
    let unpermitted = edited(files.clone(), CAPTURE, |source| {
        assert!(source.matches("if another holder has the mutex").count() > 1);
        replaced_after(
            source,
            "One nonblocking try at the `capture` mutex for a membership change",
            "if another holder has the mutex",
            "if the mutex is busy",
        )
    });
    assert_eq!(
        violations(&unpermitted),
        [
            "capture-busy: the documentation of Pool::capture_membership_lock in \
             storage/capture.rs lacks the permitting text \
             ``GateError::Contended` if another holder has the mutex`"
        ]
    );
    let unpermitted = edited(files.clone(), GATE, |source| {
        assert!(source.matches("`Contended` if held elsewhere").count() > 1);
        source.replacen("`Contended` if held elsewhere", "`Contended` if busy", 1)
    });
    assert_eq!(
        violations(&unpermitted),
        [
            "gate-busy: the documentation of Gate::try_lock in storage/gate.rs \
             lacks the permitting text ``Contended` if held elsewhere`"
        ]
    );
    for (row, file) in [(&CATALOG[0], GATE), (&CATALOG[1], CAPTURE)] {
        let demoted = edited(files.clone(), file, |source| {
            let asking = functions(source, &tokens(source))
                .into_iter()
                .find(|function| function.qualified() == row.function)
                .expect("the row's method");
            let text = source[..asking.offset]
                .rfind(row.permits)
                .expect("the permitting text on one line");
            let line = source[..text].rfind("///").expect("a doc line");
            format!("{}//{}", &source[..line], &source[line + 3..])
        });
        assert_eq!(
            violations(&demoted),
            [format!(
                "{}: the documentation of {} in {} lacks the permitting text `{}`",
                row.name, row.function, row.file, row.permits
            )]
        );
    }
    let lost = Point::ExchangeLost.row();
    let unpermitted = edited(files.clone(), lost.file, |source| {
        source.replacen(
            "either count is nonzero is `Contended`",
            "either count is nonzero refuses",
            1,
        )
    });
    assert_eq!(
        violations(&unpermitted),
        [format!(
            "{}: the documentation of {} in {} lacks the permitting text `{}`",
            lost.name, lost.function, lost.file, lost.permits
        )]
    );
    for (named, finding) in [
        (
            "fn f() -> bool { crate::sim::chaos::fire(crate::sim::chaos::Point::GateBusy) }",
            "names `chaos::fire` by path",
        ),
        (
            "use crate::sim::chaos::{Point, fire};",
            "names `chaos::fire` by path",
        ),
        (
            "use crate::sim::chaos::{Point::{GateBusy}, fire};",
            "names `chaos::fire` by path",
        ),
        ("use crate::sim::chaos::*;", "imports `chaos` by glob"),
        (
            "use crate::sim::chaos::{Point::{GateBusy}, *};",
            "imports `chaos` by glob",
        ),
        ("use crate::sim::chaos as points;", "renames `chaos`"),
        (
            "use crate::sim::{chaos::{self as points}};",
            "renames `chaos`",
        ),
        ("use crate::sim::chaos::chaos as ask;", "renames `chaos`"),
        ("use crate::sim::chaos::{{*}};", "imports `chaos` by glob"),
        (
            "use crate::sim::chaos::{Census, {Point, *}};",
            "imports `chaos` by glob",
        ),
        ("use crate::sim::{other, chaos as c};", "renames `chaos`"),
    ] {
        let fired = added(files.clone(), "net/fixture.rs", named);
        assert_eq!(
            violations(&fired),
            [format!("net/fixture.rs: {finding}")],
            "{named}"
        );
    }
    for clean in [
        "fn f(p: P) -> u8 { g(1, p.chaos as u8) }",
        "use crate::sim::chaos::{Point::{self as P}};",
        "use crate::sim::chaos::{Point::{*}};",
    ] {
        let allowed = added(files.clone(), "net/fixture.rs", clean);
        assert_eq!(violations(&allowed), [""; 0], "{clean}");
    }
    let homeless: Vec<(String, String)> = files
        .iter()
        .filter(|(file, _)| file != HOME)
        .cloned()
        .collect();
    assert_eq!(violations(&homeless), ["sim/chaos.rs is missing"]);
    let unclosed = added(files.clone(), "net/fixture.rs", "fn f() { \"abc }");
    assert_eq!(
        violations(&unclosed),
        ["net/fixture.rs: <unterminated string>"]
    );
    let truthy = edited(files.clone(), HOME, |source| {
        replaced_after(source, "#[cfg(not(test))]\nmacro_rules!", "false", "true")
    });
    assert_eq!(
        violations(&truthy),
        ["sim/chaos.rs: the non-test `chaos!` expands to other than `false`"]
    );
    for name in MARKED {
        let unmarked = edited(files.clone(), HOME, |source| {
            replaced_after(
                source,
                &format!("pub(crate) fn {name}("),
                "std::hint::black_box(MARK);",
                "",
            )
        });
        assert_eq!(
            violations(&unmarked),
            [format!("sim/chaos.rs: `{name}` holds no `black_box(MARK)`")]
        );
    }
}

/// A single space separates text from consecutive comment lines.
#[test]
fn comment_line_breaks_join_before_the_permitting_text_is_compared() {
    let permits = CATALOG[1].permits;
    let wrapped = "/// `GateError::Contended` if another\n    /// holder has the mutex.\n    \
                   #[inline]\n    pub(super) fn f() {}\n";
    let offset = wrapped.find("fn f").unwrap();
    assert!(documented(wrapped, offset).contains(permits));
    let other = format!("{wrapped}\n/// Another\n/// function.\nfn g() {{}}\n");
    assert_eq!(
        documented(&other, other.find("fn g").unwrap()),
        "Another function."
    );
    let spanning = "/// First.\n// An ordinary comment.\n//// Four slashes.\n/// Second.\n\
                    #[expect(\n    clippy::x,\n    reason = \"y\"\n)]\nfn h() {}\n";
    assert_eq!(
        documented(spanning, spanning.find("fn h").unwrap()),
        "First. Second."
    );
    let parted = "/// Of the constant.\nconst A: [u8; 1] = [0];\nfn i() {}\n";
    assert_eq!(documented(parted, parted.find("fn i").unwrap()), "");
}

#[test]
fn a_function_is_named_behind_its_impl_type() {
    let source = "impl<W: GateWord> Gate<W> {\n    fn attempt(&self, refuse: impl FnOnce() -> bool) \
                  -> u8 { let f = || 1; f() }\n    fn declared(&self);\n}\n\
                  impl<W: GateWord> Drop for GateGuard<'_, W> { fn drop(&mut self) {} }\n\
                  fn free() -> impl Iterator<Item = u8> { fn inner() {} [1].into_iter() }\n\
                  fn sized(a: [u8; { 1 }]) -> u8 { let g = 2; g }\n";
    let tokens = tokens(source);
    let functions = functions(source, &tokens);
    let names: Vec<String> = functions.iter().map(Function::qualified).collect();
    assert_eq!(
        names,
        [
            "Gate::attempt",
            "GateGuard::drop (trait impl)",
            "free",
            "inner",
            "sized"
        ]
    );
    let local = tokens.iter().position(|&token| token == "g").unwrap();
    assert_eq!(
        enclosing(&functions, local).map(Function::qualified),
        Some("sized".to_owned())
    );
    let closure = tokens.iter().position(|&token| token == "f").unwrap();
    assert_eq!(
        enclosing(&functions, closure).map(Function::qualified),
        Some("Gate::attempt".to_owned())
    );
    assert!(source[functions[0].offset..].starts_with("fn attempt"));
}

/// The two tables that the scan of `tests/soak_cli.rs` admits in the manifest: the constant
/// of the scan that states each, and the binary each names.
const ADMITTED_TABLES: [(&str, &str); 2] = [
    ("MEASURE_TABLE", "kestrike-measure"),
    ("END_TO_END_TABLE", "kestrike-end-to-end"),
];

/// The text of the scan's constant `name`, with its escapes read.
fn scan_table(scan: &str, name: &str) -> String {
    let prefix = format!("const {name}: &str = \"");
    assert_eq!(scan.matches(&prefix).count(), 1, "{name}");
    let start = scan.find(&prefix).expect("the scan's table") + prefix.len();
    let literal = &scan[start..start + scan[start..].find("\";").expect("the table's end")];
    literal.replace("\\n", "\n").replace("\\\"", "\"")
}

/// The whole table of the binary `name` in `manifest`: its `[[bin]]` header and each line up
/// to the next header, less the blank lines and the comments that close it.
fn table_of(manifest: &str, name: &str) -> String {
    let head = format!("[[bin]]\nname = \"{name}\"\n");
    assert_eq!(manifest.matches(&head).count(), 1, "{name}");
    let at = manifest.find(&head).expect("the binary's table");
    let mut lines: Vec<&str> = manifest[at..].split_inclusive('\n').take(1).collect();
    let behind = manifest[at..].split_inclusive('\n').skip(1);
    lines.extend(behind.take_while(|line| !line.trim_start().starts_with('[')));
    let closes = |line: &str| line.trim().is_empty() || line.trim_start().starts_with('#');
    while lines.last().is_some_and(|line| closes(line)) {
        lines.pop();
    }
    lines.concat()
}

/// Each of [`ADMITTED_TABLES`] as the scan's constant states it and as `manifest` holds it
/// whole. The scan counts a constant's text in the manifest and takes it out, which a table
/// with a key more behind that text passes; the two texts of a pair are equal only where the
/// manifest's table ends where the constant does.
fn admitted_tables(scan: &str, manifest: &str) -> [(String, String); 2] {
    ADMITTED_TABLES
        .map(|(constant, binary)| (scan_table(scan, constant), table_of(manifest, binary)))
}

#[test]
fn the_measure_table_of_the_manifest_is_read_up_to_the_next_header() {
    let manifest =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let measure_table_of = |manifest: &str| table_of(manifest, "kestrike-measure");
    let table = measure_table_of(&manifest);
    assert!(
        table.starts_with("[[bin]]\n") && table.ends_with("test = false\n"),
        "{table}"
    );
    let adjacent = "[[bin]]\nname = \"kestrike-second\"\npath = \"src/second.rs\"\ntest = false\n";
    for behind in [
        adjacent.to_owned(),
        format!("# A second binary.\n{adjacent}"),
        format!("\n\n# A second binary.\n{adjacent}"),
        "[features]\nsecond = []\n".to_owned(),
    ] {
        let joined = manifest.replacen(&format!("{table}\n"), &format!("{table}{behind}\n"), 1);
        assert_ne!(joined, manifest, "{behind}");
        assert_eq!(measure_table_of(&joined), table, "{behind}");
    }
    let ended = &manifest[..manifest.find(&table).expect("the table") + table.len()];
    assert_eq!(measure_table_of(ended), table);
}

/// Each table the scan admits is held whole, to the next header: the scan's two constants
/// are the manifest's two tables, each as it is written out here. A manifest with a key more
/// behind the lines of an admitted table, `test = false` behind the end-to-end program's
/// `path`, or `harness = false` behind the measure binary's last line, still holds the
/// constant's text once, so the scan's own count reads one and its take leaves a line that
/// declares no binary; the whole table of that manifest is the constant's text with the key
/// behind it, and it differs from the constant. A guard that held one of the two tables whole,
/// or that looked for a constant's text as a part of the manifest, passes such a manifest.
#[test]
fn a_key_behind_the_lines_of_an_admitted_table_is_no_part_of_the_table_the_scan_admits() {
    const MEASURE: &str = "[[bin]]\nname = \"kestrike-measure\"\npath = \"src/bin/kestrike-measure.rs\"\nrequired-features = [\"measure\"]\ntest = false\n";
    const END_TO_END: &str = "[[bin]]\nname = \"kestrike-end-to-end\"\npath = \"benches/end_to_end/kestrike-end-to-end.rs\"\n";
    let read = |file: &str| {
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap()
    };
    let (scan, manifest) = (read("tests/soak_cli.rs"), read("Cargo.toml"));
    let whole = |table: &str| (table.to_owned(), table.to_owned());
    assert_eq!(
        admitted_tables(&scan, &manifest),
        [whole(MEASURE), whole(END_TO_END)]
    );
    for (at, table, key) in [
        (0, MEASURE, "harness = false\n"),
        (1, END_TO_END, "test = false\n"),
    ] {
        let longer = format!("{table}{key}");
        let planted = manifest.replacen(table, &longer, 1);
        assert_eq!(planted.matches(table).count(), 1, "{key}");
        let mut expected = [whole(MEASURE), whole(END_TO_END)];
        expected[at].1 = longer;
        assert_eq!(admitted_tables(&scan, &planted), expected, "{key}");
    }
}

const REPOSITORY: &str = "repository = \"https://github.com/ahrav/kestrike\"";

/// `names_the_crate` matches `kestrike` as a whole token. ASCII letters, ASCII digits, `-`, and
/// `_` form tokens; all other bytes and line ends delimit them.
fn names_the_crate(line: &str) -> bool {
    let joins = |byte: &u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
    line.match_indices("kestrike").any(|(at, found)| {
        let ahead = at.checked_sub(1).and_then(|at| line.as_bytes().get(at));
        let behind = line.as_bytes().get(at + found.len());
        !ahead.is_some_and(joins) && !behind.is_some_and(joins)
    })
}

/// `measure_gaps` reports one table diagnostic unless `own` has exactly one `[features]` header
/// whose sole nonblank, noncomment entry is `measure = ["dep:serde", "dep:serde_json"]`. It reads
/// the noncomment lines of each manifest. Of `own` it flags a line that names the crate or holds
/// a backslash, and accepts exact matches for `name = "kestrike"` and [`REPOSITORY`]. Of a
/// dependent it flags a line that names the crate, holds `measure` or holds a backslash, and
/// accepts exact matches for `kestrike = { path = "../kestrike" }` and [`REPOSITORY`].
fn measure_gaps(own: &str, dependents: &[(&str, &str)]) -> Vec<String> {
    let mut gaps = Vec::new();
    let headed = |line: &&str| line.trim() == "[features]";
    if own.lines().filter(headed).count() == 1 {
        let table: Vec<&str> = (own.lines().skip_while(|line| !headed(line)).skip(1))
            .take_while(|line| !line.trim_start().starts_with('['))
            .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
            .collect();
        if table != ["measure = [\"dep:serde\", \"dep:serde_json\"]"] {
            gaps.push(format!("the crate's features table holds {table:?}"));
        }
    } else {
        gaps.push("the crate's manifest holds no one features table".to_owned());
    }
    let stated = |text: &'_ str| {
        let lines = text
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'));
        lines.map(str::to_owned).collect::<Vec<String>>()
    };
    for line in stated(own) {
        let admitted = ["name = \"kestrike\"", REPOSITORY].contains(&line.as_str());
        if (names_the_crate(&line) || line.contains('\\')) && !admitted {
            gaps.push(format!("the crate's manifest: {line}"));
        }
    }
    for (name, text) in dependents {
        for line in stated(text) {
            let admitted =
                ["kestrike = { path = \"../kestrike\" }", REPOSITORY].contains(&line.as_str());
            let asks = names_the_crate(&line) || line.contains("measure") || line.contains('\\');
            if asks && !admitted {
                gaps.push(format!("{name}: {line}"));
            }
        }
    }
    gaps
}

#[test]
fn the_feature_measure_is_the_manifest_s_one_feature_and_no_default_or_dependent_enables_it() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let manifest = std::fs::read_to_string(crates.join("kestrike/Cargo.toml")).unwrap();
    let mut dependents = Vec::new();
    for entry in std::fs::read_dir(&crates).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Ok(text) = std::fs::read_to_string(entry.path().join("Cargo.toml"))
            && name != "kestrike"
        {
            dependents.push((name, text));
        }
    }
    let taking = dependents
        .iter()
        .filter(|(_, text)| text.lines().any(|line| line.starts_with("kestrike =")))
        .count();
    assert!(taking > 0, "no manifest under crates/ takes the crate");
    let root = std::fs::read_to_string(crates.join("../Cargo.toml")).unwrap();
    dependents.push(("the workspace root".to_owned(), root));
    let read: Vec<(&str, &str)> = dependents
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    assert_eq!(
        measure_gaps(&manifest, &read),
        Vec::<String>::new(),
        "a default feature, a second feature that names measure or a dependent that asks for \
         it builds the product binaries with it"
    );
}

#[test]
fn each_manifest_form_that_enables_measure_is_a_gap_of_its_own() {
    const OWN: &str = "[package]\nname = \"kestrike\"\n\n[features]\nmeasure = [\"dep:serde\", \"dep:serde_json\"]\n\n[dependencies]\nlibc = \"0.2\"\n";
    const TAKES: &str = "[dependencies]\nkestrike = { path = \"../kestrike\" }\n";
    assert_eq!(measure_gaps(OWN, &[("taker", TAKES)]), Vec::<String>::new());
    let own = |from: &str, to: &str| {
        assert_eq!(OWN.matches(from).count(), 1, "{from}");
        OWN.replace(from, to)
    };
    let entry = "measure = [\"dep:serde\", \"dep:serde_json\"]\n";
    for manifest in [
        own(entry, &format!("{entry}\ndefault = [\"measure\"]\n")),
        own(
            entry,
            &format!("{entry}\n# the build's own\nwide = [\"measure\"]\n"),
        ),
        own(entry, &format!("default = [\"measure\"]\n{entry}")),
        own(entry, "measure = [\"dep:serde\"]\n"),
        own("[features]\n", "[lints]\n"),
        own("[dependencies]\n", "[features]\n"),
    ] {
        let gaps = measure_gaps(&manifest, &[("taker", TAKES)]);
        assert_eq!(gaps.len(), 1, "{manifest}: {gaps:?}");
        assert!(gaps[0].starts_with("the crate's "), "{gaps:?}");
    }
    let asking: [(String, &[&str]); 11] = [
        (
            format!("{TAKES}\n[features]\nmeasure = [\"kestrike/measure\"]\n"),
            &["measure = [\"kestrike/measure\"]"],
        ),
        (
            format!("{TAKES}\n[features]\n\nwide = [\n    \"kestrike?/measure\",\n]\n"),
            &["    \"kestrike?/measure\","],
        ),
        (
            "[dependencies]\nkestrike = { path = \"../kestrike\", features = [\"measure\"] }\n"
                .to_owned(),
            &["kestrike = { path = \"../kestrike\", features = [\"measure\"] }"],
        ),
        (
            "[dependencies.kestrike]\npath = \"../kestrike\"\nfeatures = [\"measure\"]\n"
                .to_owned(),
            &[
                "[dependencies.kestrike]",
                "path = \"../kestrike\"",
                "features = [\"measure\"]",
            ],
        ),
        (
            "[dependencies]\n\"kestrike\" = { path = \"../kestrike\" }\n".to_owned(),
            &["\"kestrike\" = { path = \"../kestrike\" }"],
        ),
        (
            "[dependencies]\nkestrike={path=\"../kestrike\",features=[\"measure\"]}\n".to_owned(),
            &["kestrike={path=\"../kestrike\",features=[\"measure\"]}"],
        ),
        (
            "[dependencies]\nkestrike.path = \"../kestrike\"\nkestrike.features = [\"measure\"]\n"
                .to_owned(),
            &[
                "kestrike.path = \"../kestrike\"",
                "kestrike.features = [\"measure\"]",
            ],
        ),
        (
            "[dependencies]\ncore = { package = \"kestrike\", path = \"../kestrike\" }\n"
                .to_owned(),
            &["core = { package = \"kestrike\", path = \"../kestrike\" }"],
        ),
        (
            format!("{TAKES}\n[features]\nwide = [\"k\\u0065strike/m\\u0065asure\"]\n"),
            &["wide = [\"k\\u0065strike/m\\u0065asure\"]"],
        ),
        (
            "[dependencies]\nkestrike = { path = \"../kestrike\" } # as it stands\n".to_owned(),
            &["kestrike = { path = \"../kestrike\" } # as it stands"],
        ),
        (
            "[dependencies]\n  kestrike = { path = \"../kestrike\" }\n".to_owned(),
            &["  kestrike = { path = \"../kestrike\" }"],
        ),
    ];
    for (dependent, lines) in &asking {
        let found = measure_gaps(OWN, &[("taker", TAKES), ("other", dependent)]);
        let gaps: Vec<String> = lines.iter().map(|line| format!("other: {line}")).collect();
        assert_eq!(found, gaps, "{dependent}");
    }
    let apart = "[package]\nname = \"kestrike-tools\"\nrepository = \"https://github.com/ahrav/kestrike\"\n# kestrike/measure\n\n[dependencies]\nkestrike = { path = \"../kestrike\" }\nkestrike_sys = \"1\"\n";
    assert_eq!(measure_gaps(OWN, &[("apart", apart)]), Vec::<String>::new());
    let aliased = "[workspace.dependencies]\ncache = { package = \"kestrike\", path = \"crates/kestrike\", features = [\"measure\"] }\n";
    let inheriting = "[dependencies]\ncache = { workspace = true }\n";
    let members = [("taker", TAKES), ("member", inheriting)];
    assert_eq!(measure_gaps(OWN, &members), Vec::<String>::new());
    let rooted = [members[0], members[1], ("the workspace root", aliased)];
    assert_eq!(
        measure_gaps(OWN, &rooted),
        [
            "the workspace root: cache = { package = \"kestrike\", path = \"crates/kestrike\", \
             features = [\"measure\"] }"
        ]
    );
    let own = format!(
        "{OWN}\n[dev-dependencies]\nkestrike = {{ path = \".\", features = [\"measure\"] }}\n"
    );
    assert_eq!(
        measure_gaps(&own, &[("taker", TAKES)]),
        ["the crate's manifest: kestrike = { path = \".\", features = [\"measure\"] }"]
    );
}

/// Reversing the scan needle in `tests/soak_cli.rs` yields the catalog's
/// mark, and the scan's test holds its code once, from the needle's
/// reversal through the census of the binaries to the loop that refuses
/// one holding the catalog's mark or the control mark. A copy of the scan with one step commented out,
/// a forward needle, a loop over part of the list or a binary skipped
/// fails this guard. Each table the scan admits is the manifest's whole
/// table of that binary, read up to the next header. This reads the code's
/// shape; the scan's own run reads the binaries.
#[test]
fn the_scans_search_for_the_mark() {
    let scan =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/soak_cli.rs"))
            .unwrap();
    let prefix = "const REVERSED_MARK: &str = \"";
    assert_eq!(scan.matches(prefix).count(), 1);
    let start = scan.find(prefix).expect("the scan's needle") + prefix.len();
    let text = &scan[start..start + scan[start..].find('"').unwrap()];
    assert_eq!(text, super::chaos::tests::REVERSED_MARK);
    let manifest =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    for (stated, held) in admitted_tables(&scan, &manifest) {
        assert_eq!(
            stated, held,
            "a table the scan admits, and the manifest's whole table"
        );
    }
    assert!(searches_for_the_mark(&scan));
    let refusal = "            assert!(\n                memchr::memmem::find(&bytes, needle.as_bytes()).is_none(),\n";
    let control = "            assert!(\n                memchr::memmem::find(&bytes, control.as_bytes()).is_none(),\n";
    let census = "        assert_eq!(\n            sources, names,\n";
    let manifest = "                && !declares_bin(&manifest)\n";
    let count = "            admitted == 1\n";
    let admission = "        let manifest = manifest.replacen(END_TO_END_TABLE, \"\", 1);\n";
    let list = "        let scanned = [\n";
    let each = "        for binary in scanned {\n";
    for (step, line) in [
        ("the refusal", refusal),
        ("the control refusal", control),
        ("the census", census),
        ("the manifest check", manifest),
        ("the count of the admitted table", count),
        ("the admission of the one table", admission),
    ] {
        assert_eq!(scan.matches(line).count(), 1, "{step}");
        let indent = &line[..line.len() - line.trim_start().len()];
        let commented = scan.replace(line, &format!("{indent}// {}", line.trim_start()));
        assert!(!searches_for_the_mark(&commented), "a scan without {step}");
    }
    for (change, from, to) in [
        (
            "a forward needle",
            "REVERSED_MARK.chars().rev()",
            "REVERSED_MARK.chars()",
        ),
        (
            "a loop over part of the list",
            each,
            "        let scanned = &scanned[1..];\n        for binary in scanned {\n",
        ),
        (
            "a binary skipped",
            each,
            "        for binary in scanned.into_iter().skip(1) {\n",
        ),
        (
            "a census of another list",
            list,
            "        let scanned = [env!(\"CARGO_BIN_EXE_kestrike-bind\")];\n        let listed = [\n",
        ),
    ] {
        assert_eq!(scan.matches(from).count(), 1, "{change}");
        assert!(!searches_for_the_mark(&scan.replace(from, to)), "{change}");
    }
}

/// Whether the code tokens of `scan` hold the scan's test once, whole: the
/// reversals of the needle and the control needle and their checks, the
/// six binaries, their census against the sources under `src/bin`, the
/// manifest and the one table it admits beside the measure binary's, and
/// the loop that reads each binary whole and refuses it
/// when it holds the catalog's mark or the control mark.
fn searches_for_the_mark(scan: &str) -> bool {
    let code = tokens(scan).concat();
    let reversed = "#[test]fnno_binary_holds_a_chaos_point(){\
                    letneedle:String=REVERSED_MARK.chars().rev().collect();\
                    letcontrol:String=REVERSED_CONTROL_MARK.chars().rev().collect();\
                    assert!(needle.starts_with(\"\")&&needle.ends_with(\"\"),\"\");\
                    assert!(control.starts_with(\"\")&&control.ends_with(\"\"),\"\");";
    let census = "letscanned=[env!(\"\"),env!(\"\"),env!(\"\"),env!(\"\"),env!(\"\"),env!(\"\"),];\
                  letnames:Vec<String>=scanned.iter().map(|binary|name_of(Path::new(binary))).collect();\
                  letsources=bin_sources(Path::new(concat!(env!(\"\"),\"\"))).unwrap();\
                  letmeasure=sources.iter().filter(|name|*name==\"\").count();\
                  letmutsources:Vec<String>=sources.into_iter().filter(|name|name!=\"\").collect();\
                  letmanifest=fs::read_to_string(concat!(env!(\"\"),\"\")).unwrap();\
                  assert!(measure==1&&manifest.matches(MEASURE_TABLE).count()==1,\"\");\
                  letmanifest=manifest.replacen(MEASURE_TABLE,\"\",1);\
                  letadmitted=manifest.matches(END_TO_END_TABLE).count();\
                  letmanifest=manifest.replacen(END_TO_END_TABLE,\"\",1);\
                  assert!(admitted==1&&!declares_bin(&manifest)&&!Path::new(concat!(env!(\"\"),\"\")).exists(),\"\");\
                  sources.push(\"\".to_owned());\
                  sources.sort();\
                  assert_eq!(sources,names,\"\");";
    let body = "forbinaryinscanned{letbytes=artifact(Path::new(binary)).unwrap();\
                assert!(memchr::memmem::find(&bytes,needle.as_bytes()).is_none(),\"\");\
                assert!(memchr::memmem::find(&bytes,control.as_bytes()).is_none(),\"\");}";
    let whole = [reversed, census, body, "}"].concat();
    code.matches(&whole).count() == 1 && code.matches(body).count() == 1
}

/// The survey admits one row, the credit words' exchange, for the
/// `exchange-lost` point; every other row is declined.
#[test]
fn the_declined_table_admits_the_credit_exchange_alone() {
    let admitted: Vec<_> = DECLINED
        .iter()
        .filter_map(|row| match row.disposition {
            Disposition::Admitted(point) => Some((row.function, row.file, row.kind, point)),
            Disposition::Declined(_) => None,
        })
        .collect();
    assert_eq!(
        admitted,
        [(
            "AtomicUsize::exchange_weak (trait impl)",
            "storage/lease.rs",
            Attempt::CompareExchangeWeak,
            Point::ExchangeLost
        )]
    );
}

#[test]
fn every_attempt_is_cataloged_or_declined() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let manifest =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let files = attempt_sources();
    // A file of another crate stands under the key that `resolved` gives a
    // path to it.
    assert!(
        files
            .iter()
            .any(|(file, _)| file == "../../kestrike-aws/src/lib.rs")
    );
    let found = attempt_violations(&files, &manifest, &CATALOG, &DECLINED);
    assert!(found.is_empty(), "{found:#?}");
}

/// The gate file of the attempt guard's small crate: one cataloged
/// function and one declined one.
const ATTEMPT_GATE: &str = "impl<W> Gate<W> {
    fn try_lock(&self) -> u8 { self.0.try_lock() }
    fn attempt(&self) -> bool { self.0.compare_exchange(0, 1, A, B).is_ok() }
}
";

/// A small crate: `lib.rs`, `storage/mod.rs` declaring `gate` and then
/// `declared`, [`ATTEMPT_GATE`], and the `extra` files.
fn attempt_crate(declared: &str, extra: &[(&str, &str)]) -> Vec<(String, String)> {
    let files = vec![
        ("lib.rs".to_owned(), "pub mod storage;\n".to_owned()),
        (
            "storage/mod.rs".to_owned(),
            format!("mod gate;\n{declared}\n"),
        ),
        ("storage/gate.rs".to_owned(), ATTEMPT_GATE.to_owned()),
    ];
    extra
        .iter()
        .fold(files, |files, (file, source)| added(files, file, source))
}

/// A row of the fixtures of a test-only declaration: the declaration planted
/// in `storage/mod.rs` or the text of the followed file, further files of
/// the crate, and the findings.
type Gated<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a [&'a str]);

/// Each fixture breaks one rule of the attempt guard over a small crate,
/// and the guard reports that rule's finding alone. A call under a `cfg`
/// that a build with `test` off and the `measure` feature off does not
/// compile, or in a file only such a
/// declaration reaches, lies outside the guarded source, and the skipped
/// range ends where its item, statement, arm, field, argument or parameter
/// ends; a target root and a declaration resolve as Cargo resolves them.
#[test]
fn each_attempt_fixture_fails_its_own_rule() {
    const PROBE: &str = "fn probe(word: &W) -> bool { word.compare_exchange(0, 1, A, B).is_ok() }";
    const UNNAMED: &str =
        "probe: `compare_exchange` is named by neither the catalog nor the declined table";
    const TRY_LOCK: &str =
        "probe: `try_lock` is named by neither the catalog nor the declined table";
    let unnamed = |file: &str| format!("{file} {UNNAMED}");
    let catalog = [Row {
        function: "Gate::try_lock",
        file: "storage/gate.rs",
        attempt: Some(Attempt::TryLock),
        ..CATALOG[0]
    }];
    let rows = [Candidate {
        function: "Gate::attempt",
        file: "storage/gate.rs",
        kind: Attempt::CompareExchange,
        outcome: "`Contended`",
        disposition: Disposition::Declined("retries"),
    }];
    let small = || attempt_crate("", &[]);
    let guarded = |files: &[(String, String)]| attempt_violations(files, "", &catalog, &rows);
    let inline = |declared: &str| guarded(&attempt_crate(declared, &[]));
    let built = |manifest: &str, files: &[(String, String)]| {
        attempt_violations(files, manifest, &catalog, &rows)
    };
    assert_eq!(guarded(&small()), [""; 0]);
    let unlisted_gate = "storage/gate.rs Gate::try_lock: `try_lock` is named by neither the \
                         catalog nor the declined table";
    assert_eq!(
        attempt_violations(&small(), "", &[], &rows),
        [unlisted_gate]
    );
    let kindless = [Row {
        attempt: None,
        ..catalog[0]
    }];
    assert_eq!(
        attempt_violations(&small(), "", &kindless, &rows),
        [unlisted_gate]
    );
    let stale = [
        Row { ..catalog[0] },
        Row {
            function: "Gate::open",
            ..catalog[0]
        },
    ];
    assert_eq!(
        attempt_violations(&small(), "", &stale, &rows),
        [
            "storage/gate.rs Gate::open: the catalog row names a `try_lock` call the function \
          does not hold"
        ]
    );
    let probed = |declared: &str| attempt_crate(declared, &[("storage/probe.rs", PROBE)]);
    assert_eq!(
        guarded(&probed("mod probe;")),
        [unnamed("storage/probe.rs")]
    );
    for skipped in [
        "#[cfg(test)]",
        "#[cfg(all(loom, test))]",
        "#[cfg(any())]",
        "#[cfg(test)]\n#[cfg(unix)]",
    ] {
        assert_eq!(guarded(&probed(&format!("{skipped}\nmod probe;"))), [""; 0]);
        assert_eq!(inline(&format!("{skipped}\n{PROBE}")), [""; 0], "{skipped}");
    }
    for compiled in ["#[cfg(any(test, loom))]", "#[cfg(not(test))]"] {
        let found = inline(&format!("{compiled}\n{PROBE}"));
        assert_eq!(found, [unnamed("storage/mod.rs")], "{compiled}");
    }
    // A production call after each skipped form stays guarded.
    let call = "word.compare_exchange(0, 1, A, B).is_ok()";
    for after in [
        format!("#[cfg(test)]\nfn t(x: &X) -> u8 {{ x.try_lock() }}\n{PROBE}"),
        format!("#[cfg(test)]\nfn t(x: [X; 2]) -> u8 {{ x[0].try_lock() }}\n{PROBE}"),
        format!(
            "fn probe(word: &W) -> bool {{\n    #[cfg(test)]\n    if a < b {{ x.try_lock() }} \
             else {{ y.try_lock() }}\n    {call}\n}}"
        ),
        format!(
            "fn probe(word: &W) -> bool {{\n    #[cfg(test)]\n    let _ = x.try_lock();\n    \
             {call}\n}}"
        ),
        format!(
            "fn probe(word: &W, n: u8) -> bool {{\n    match n {{\n        #[cfg(test)]\n        \
             k if k < 3 => x.try_lock(),\n        _ => {call},\n    }}\n}}"
        ),
        format!(
            "fn probe(word: &W) -> S {{\n    S {{\n        #[cfg(test)]\n        a: Foo::<A, \
             B>::new(x.try_lock()),\n        b: {call},\n    }}\n}}"
        ),
        format!("fn probe(word: &W, #[cfg(test)] n: u8) -> bool {{ {call} }}"),
        format!("fn probe(word: &W) -> bool {{ [true, #[cfg(test)] false][0] && {call} }}"),
        format!("fn probe<A, #[cfg(test)] B>(word: &W) -> bool {{ {call} }}"),
        // The bound of a skipped last generic parameter and the parameter
        // list end in adjacent `>` tokens: the guard skips the parameter
        // alone and reads the function's body.
        format!("fn probe<#[cfg(test)] B: AsRef<str>>(word: &W) -> bool {{ {call} }}"),
        format!("fn probe<A, #[cfg(test)] B: Into<Vec<u8>>>(word: &W) -> bool {{ {call} }}"),
    ] {
        assert_eq!(inline(&after), [unnamed("storage/mod.rs")], "{after}");
    }
    // A comparison or shift in a skipped field ends the field at its comma.
    for (skipped, later) in [
        ("a: n < 3", "c: n > 1"),
        ("a: n < 3", "c: T { d: 0 }"),
        ("a: n << 3", "c: n >> 1"),
        // A shift after a closed generic argument list stays an operator.
        ("a: n as Wide<u8> >> y.try_lock()", "c: n > 1"),
    ] {
        let fields = format!(
            "fn probe(word: &W, n: u8) -> S {{\n    S {{\n        #[cfg(test)]\n        \
             {skipped},\n        b: {call},\n        {later},\n    }}\n}}"
        );
        assert_eq!(inline(&fields), [unnamed("storage/mod.rs")], "{fields}");
    }
    for skipped in ["0 => n < 3", "0 => n<3", "k if k<3 => x.try_lock()"] {
        let arm = format!(
            "fn probe(word: &W, n: u8) -> bool {{\n    match n {{\n        #[cfg(test)]\n        \
             {skipped},\n        _ => {call},\n    }}\n}}"
        );
        assert_eq!(inline(&arm), [unnamed("storage/mod.rs")], "{arm}");
    }
    let swallowing = format!(
        "fn probe(word: &W, n: u8) -> S {{\n    S {{\n        #[cfg(test)]\n        \
         a: n<3,\n        b: {call},\n    }}\n}}"
    );
    assert_eq!(
        inline(&swallowing),
        ["storage/mod.rs: 1 skipped ranges reach their block's end past an open `<`"]
    );
    for unclosed in ["#[", "#[cfg(test)]\nfn t() {"] {
        assert_eq!(inline(unclosed), [""; 0], "{unclosed}");
    }
    for (declared, file) in [
        (
            "#[path = \"other.rs\"]\npub(crate) mod probe;",
            "storage/other.rs",
        ),
        (
            "#[path = \"other.rs\"]\npub(in crate::storage) mod probe;",
            "storage/other.rs",
        ),
        ("#[path = \"other.rs\"]\npub mod probe;", "storage/other.rs"),
        (
            "#[path = \"other.rs\"]\n#[allow(dead_code)]\nmod probe;",
            "storage/other.rs",
        ),
        ("#[path = \"../other.rs\"] mod probe;", "other.rs"),
        ("mod probe;", "storage/probe/mod.rs"),
        ("mod inner {\n    mod probe;\n}", "storage/inner/probe.rs"),
        // Closing `f`'s body keeps `inner` as the module that holds `probe`.
        (
            "mod inner {\n    fn f() {}\n    mod probe;\n}",
            "storage/inner/probe.rs",
        ),
        (
            "mod inner {\n    #[path = \"x.rs\"]\n    mod probe;\n}",
            "storage/inner/x.rs",
        ),
        ("include!(\"other.rs\");", "storage/other.rs"),
    ] {
        // A redirected declaration's default file stands beside its target.
        let default = if declared.contains("path") {
            "storage/probe.rs"
        } else {
            "storage/unused.rs"
        };
        let files = attempt_crate(declared, &[(file, PROBE), (default, "")]);
        assert_eq!(guarded(&files), [unnamed(file)], "{declared}");
    }
    for (declared, finding) in [
        (
            "#[cfg_attr(not(test), path = \"other.rs\")]\nmod probe;",
            "module `probe` names a `path` the walk does not read",
        ),
        (
            "#[path = r\"other.rs\"]\nmod probe;",
            "module `probe` names a `path` the walk does not read",
        ),
        (
            "#[path = \"x\"]\nmod inner {}",
            "inline module `inner` names a `path` the walk does not read",
        ),
        (
            "#[path = \"../../src/other.rs\"]\nmod probe;",
            "module `probe` names a path outside `src`",
        ),
        (
            "#[path = \"/src/other.rs\"]\nmod probe;",
            "module `probe` names a path outside `src`",
        ),
        (
            "include!(\"../../src/other.rs\");",
            "`include!` names a path outside `src`",
        ),
    ] {
        let files = attempt_crate(
            declared,
            &[
                ("storage/probe.rs", ""),
                ("storage/other.rs", PROBE),
                ("other.rs", PROBE),
                ("src/other.rs", PROBE),
            ],
        );
        assert_eq!(
            guarded(&files),
            [format!("storage/mod.rs: {finding}")],
            "{declared}"
        );
    }
    // A path that leaves `src` in the closed-clients walk's one form is
    // followed to a file of the map, which is read for attempts and owns
    // its directory: its own module stands beside it.
    let entry = "../benches/probe/entry.rs";
    let leaves = "#[path = \"../../benches/probe/entry.rs\"]\nmod probe;";
    let beside = [
        ("storage/probe.rs", ""),
        ("../benches/probe/entry/inner.rs", ""),
    ];
    let leaving = |declared: &str, extra: &[(&str, &str)]| {
        guarded(&attempt_crate(declared, &[extra, &beside[..]].concat()))
    };
    assert_eq!(leaving(leaves, &[(entry, PROBE)]), [unnamed(entry)]);
    assert_eq!(
        leaving(
            leaves,
            &[(entry, "mod inner;"), ("../benches/probe/inner.rs", PROBE)]
        ),
        [unnamed("../benches/probe/inner.rs")]
    );
    // A followed file's own path resolves against its directory, past the
    // crate, and the file holds no mention of `chaos`.
    assert_eq!(
        leaving(
            leaves,
            &[
                (entry, "#[path = \"../../../other/src/far.rs\"]\nmod far;"),
                ("../../other/src/far.rs", PROBE)
            ]
        ),
        [unnamed("../../other/src/far.rs")]
    );
    // A mention under `cfg(test)` and a renaming import are mentions: the
    // macro fires in a test build alone, and a rename hides the call.
    for mention in [
        "#[cfg(test)]\nfn act() -> bool { chaos!(GateBusy) }",
        "use crate::sim::chaos::chaos as fault;",
    ] {
        assert_eq!(
            leaving(leaves, &[(entry, mention)]),
            [
                "../benches/probe/entry.rs: names `chaos` outside `src`, where the catalog guard does not read"
            ],
            "{mention}"
        );
    }
    // Every other path that leaves `src` keeps its finding, though the
    // map holds the file the compiler would read.
    for (declared, finding) in [
        (
            "mod inner {\n    #[path = \"../../../benches/probe/entry.rs\"]\n    mod probe;\n}",
            "module `probe` names a path outside `src`",
        ),
        (
            "#[path = \"../../benches/probe/entry.rs\"]\npub mod probe;",
            "module `probe` names a path outside `src`",
        ),
        (
            "#[path = \"../../benches/probe/entry.rs\"]\n#[path = \"x.rs\"]\nmod probe;",
            "module `probe` names a path outside `src`",
        ),
        (
            "#[path = \"../../benches/probe\\x2Fentry.rs\"]\nmod probe;",
            "module `probe` names a `path` the walk does not read",
        ),
        (
            "include!(\"../../benches/probe/entry.rs\");",
            "`include!` names a path outside `src`",
        ),
        // An import can give `include` another name, and the walk reads no
        // call under that name, so the import is the finding. A walk that
        // matched the macro's own name alone would pass this tree.
        (
            "use core::include as inc;\ninc!(\"../../benches/probe/entry.rs\");",
            "an import renames `include`, which the walk does not read",
        ),
        // The shared reader judges a source whole: an `include!` anywhere in
        // it, here in a function that only a test build compiles, can bring
        // in a declaration the reader does not see, so no path of that
        // source out of `src` is followed. A reader that asked of the one
        // declaration would follow this one.
        (
            "#[path = \"../../benches/probe/entry.rs\"]\nmod probe;\n#[cfg(test)]\nfn t() { include!(\"x.rs\"); }",
            "module `probe` names a path outside `src`",
        ),
    ] {
        assert_eq!(
            leaving(
                declared,
                &[
                    (entry, PROBE),
                    ("../benches/probe\\x2Fentry.rs", PROBE),
                    ("storage/x.rs", "")
                ]
            ),
            [format!("storage/mod.rs: {finding}")],
            "{declared}"
        );
    }
    // A literal that holds a backslash and an inner attribute that names
    // `path` are findings, though a file stands under `src` where the
    // undecoded text or the default lookup leads. The compiler decodes the
    // escapes and applies the inner attribute, so it reads the file outside
    // `src`; a walk that took the file under `src` would pass the tree.
    let escaped = "\\x2E\\x2E/\\x2E\\x2E/benches/probe/entry.rs";
    let unread = [
        (
            format!("#[path = \"{escaped}\"]\nmod probe;"),
            format!("storage/{escaped}"),
            "module `probe` names a `path` the walk does not read",
        ),
        (
            format!("include!(\"{escaped}\");"),
            format!("storage/{escaped}"),
            "`include!` names a file with a backslash, which the walk does not read",
        ),
        (
            "mod probe {\n    #![path = \"../../benches/probe\"]\n    mod entry;\n}".to_owned(),
            "storage/probe/entry.rs".to_owned(),
            "an inner attribute names a `path` the walk does not read",
        ),
        // The compiler reads a line break written as CR LF as LF alone, so
        // the literal's text names another file than the build reads.
        (
            "#[path = \"probe\r\nx.rs\"]\nmod probe;".to_owned(),
            "storage/probe\r\nx.rs".to_owned(),
            "module `probe` names a `path` the walk does not read",
        ),
        (
            "include!(\"probe\r\nx.rs\");".to_owned(),
            "storage/probe\r\nx.rs".to_owned(),
            "`include!` names a file with a control character, which the walk does not read",
        ),
    ];
    assert_eq!(
        unread
            .each_ref()
            .map(|(declared, decoy, _)| leaving(declared, &[(entry, PROBE), (decoy.as_str(), "")])),
        unread
            .each_ref()
            .map(|(_, _, finding)| vec![format!("storage/mod.rs: {finding}")])
    );
    // A declaration that a build with `test` off and the `measure` feature
    // off leaves out is not walked, and the
    // macro fires in test builds alone. In a file under `src` a test-only
    // `path` or `include!` that leaves `src` is a finding: in a file the
    // walk reads, in a file under `src` that only a test-only declaration
    // loads, in a form the walk does not read, and on an inline module,
    // whose `path` moves the directory its own declarations resolve
    // against. A test-only `path` that stays under `src` is none, also where
    // it would leave `src` from the file's directory and stays under it from
    // the inline module that holds it. An `include!` there with no string
    // literal is a finding, and so is a first line that the compiler drops
    // in a file under `src` that the walk does not reach, whether or not that file's text
    // holds the letters `path` or `include`: behind such a line the tokens
    // read a qualified call of the macro as part of a comment, and a walk
    // that asked the line of the files it reads for their paths alone
    // passes the last tree. An import there that renames `include` is a
    // finding: a call under the new name takes in a file the walk does not
    // read. A file under `src` that the walk does not reach
    // is read where it holds an `include!` and no `path`, and it
    // owns its directory: a `path` below its inline module leaves `src`
    // from there, where it would stay under `src` from a directory of the
    // file's name. A walk that passed such a
    // declaration by would leave the file it names to no guard.
    let tests_file = "#[path = \"../../benches/probe/entry.rs\"]\nmod probe;";
    let dropped = format!("#!/*\n{tests_file}");
    let below_inline =
        "mod inner {\n    #[path = \"../../benches/probe/entry.rs\"]\n    mod probe;\n}";
    let gated: [Gated<'_>; 12] = [
        (
            "#[cfg(test)]\n#[path = \"../../benches/probe/entry.rs\"]\nmod probe;",
            &[],
            &["storage/mod.rs: module `probe` names a path outside `src`"],
        ),
        (
            "#[cfg(test)]\nmod tests;",
            &[("storage/tests.rs", tests_file)],
            &["storage/tests.rs: module `probe` names a path outside `src`"],
        ),
        (
            "#[cfg(test)]\n#[cfg_attr(unix, path = \"../../benches/probe/entry.rs\")]\nmod probe;",
            &[],
            &["storage/mod.rs: module `probe` names a `path` the walk does not read"],
        ),
        (
            "#[cfg(test)]\n#[path = \"../gate_tests.rs\"]\nmod tests;",
            &[("gate_tests.rs", tests_file)],
            &["gate_tests.rs: module `probe` names a path outside `src`"],
        ),
        (
            "#[cfg(test)]\n#[path = \"..\"]\nmod f {\n    #[path = \"../x.rs\"]\n    mod b;\n}",
            &[],
            &["storage/mod.rs: inline module `f` names a `path` the walk does not read"],
        ),
        (
            "#[cfg(test)]\nfn t() { include!(\"../../benches/probe/entry.rs\"); }",
            &[],
            &["storage/mod.rs: `include!` names a path outside `src`"],
        ),
        (
            "#[cfg(test)]\nfn t() { include!(concat!(\"../../benches/probe/\", \"entry.rs\")); }",
            &[],
            &["storage/mod.rs: `include!` names no string literal, which the walk does not read"],
        ),
        (
            "#[cfg(test)]\nmod tests;",
            &[("storage/tests.rs", dropped.as_str())],
            &[
                "storage/tests.rs: a first line `#!` that opens no inner attribute, which the compiler drops",
            ],
        ),
        (
            "#[cfg(test)]\nmod tests;",
            &[(
                "storage/tests.rs",
                "include!(\"../../benches/probe/entry.rs\");",
            )],
            &["storage/tests.rs: `include!` names a path outside `src`"],
        ),
        (
            "#[cfg(test)]\nmod tests;",
            &[(
                "storage/tests.rs",
                "use core::include as inc;\ninc!(\"../../benches/probe/entry.rs\");",
            )],
            &["storage/tests.rs: an import renames `include`, which the walk does not read"],
        ),
        (
            "#[cfg(test)]\n#[path = \"../gate_tests.rs\"]\nmod tests;",
            &[("gate_tests.rs", below_inline)],
            &["gate_tests.rs: module `probe` names a path outside `src`"],
        ),
        (
            "#[cfg(test)]\nmod tests;",
            &[(
                "storage/tests.rs",
                "#!/*\nfn act() -> bool { crate::sim::chaos::chaos!(GateBusy) }",
            )],
            &[
                "storage/tests.rs: a first line `#!` that opens no inner attribute, which the compiler drops",
            ],
        ),
    ];
    assert_eq!(
        gated.map(|(declared, extra, _)| leaving(
            declared,
            &[extra, &[(entry, PROBE)][..]].concat()
        )),
        gated.map(|(_, _, findings)| findings.to_vec())
    );
    let inside = "#[cfg(test)]\n#[path = \"../gate_tests.rs\"]\nmod tests;";
    assert_eq!(leaving(inside, &[("gate_tests.rs", "")]), [""; 0]);
    let nested = "#[cfg(test)]\nmod tests {\n    #[path = \"../../x.rs\"]\n    mod x;\n}";
    assert_eq!(leaving(nested, &[("x.rs", "")]), [""; 0]);
    // A test-only declaration of a followed file names a file that a test
    // build compiles, where the macro fires, and the catalog guard reads
    // `src` alone. The file it names is held as each reached file outside
    // `src` is, to no mention of `chaos`: by a followed `path` and by its
    // name, and so is the file that a declaration of that file names in
    // turn. No attempt is counted there: the child of the first two trees
    // holds an unnamed one and no `chaos`, and records no finding. Where the
    // guard cannot name the file, the declaration is a finding: a `path` in a
    // form the walk does not read, a `path` it does not follow, an `include!`
    // with no string literal, and a name with no file. A walk that passed
    // such a declaration by passes each tree from the third on; one that
    // walked the child as a build with `test` off and the `measure` feature
    // off compiles it fails the
    // first two; and one that held the first child alone passes the fifth.
    // In the last tree a plain declaration names the child as well, so a
    // build with `test` off and the `measure` feature off compiles it: its
    // attempt is counted and its
    // mention of `chaos` is one finding. A walk that let the test-only
    // reading stand for the file counts no attempt there, and one that
    // judged the file by both readings records the mention twice.
    let cases = "../benches/probe/cases.rs";
    let by_path = "#[cfg(test)]\n#[path = \"cases.rs\"]\nmod cases;";
    let by_name = "#[cfg(test)]\nmod cases;";
    let fires = "fn act() -> bool { crate::sim::chaos::chaos!(GateBusy) }";
    let both = format!("{fires}\n{PROBE}");
    let both = both.as_str();
    let tested: [Gated<'_>; 10] = [
        (by_path, &[(cases, PROBE)], &[]),
        (by_name, &[(cases, PROBE)], &[]),
        (
            by_path,
            &[(cases, fires)],
            &[
                "../benches/probe/cases.rs: names `chaos` outside `src`, where the catalog guard does not read",
            ],
        ),
        (
            by_name,
            &[(cases, fires)],
            &[
                "../benches/probe/cases.rs: names `chaos` outside `src`, where the catalog guard does not read",
            ],
        ),
        (
            by_name,
            &[
                (cases, "mod deeper;"),
                ("../benches/probe/cases/deeper.rs", fires),
            ],
            &[
                "../benches/probe/cases/deeper.rs: names `chaos` outside `src`, where the catalog guard does not read",
            ],
        ),
        (
            "#[cfg(test)]\n#[cfg_attr(unix, path = \"cases.rs\")]\nmod cases;",
            &[(cases, fires)],
            &["../benches/probe/entry.rs: module `cases` names a `path` the walk does not read"],
        ),
        (
            "#[cfg(test)]\n#[path = \"cases.rs\"]\npub mod cases;",
            &[(cases, fires)],
            &["../benches/probe/entry.rs: module `cases` names a path outside `src`"],
        ),
        (
            "#[cfg(test)]\nfn t() { include!(concat!(\"cases\", \".rs\")); }",
            &[(cases, fires)],
            &[
                "../benches/probe/entry.rs: `include!` names no string literal, which the walk does not read",
            ],
        ),
        (
            by_name,
            &[],
            &["../benches/probe/entry.rs: module `cases` resolves to no file"],
        ),
        (
            "mod cases;\n#[cfg(test)]\n#[path = \"cases.rs\"]\nmod again;",
            &[(cases, both)],
            &[
                "../benches/probe/cases.rs: names `chaos` outside `src`, where the catalog guard does not read",
                "../benches/probe/cases.rs probe: `compare_exchange` is named by neither the catalog nor the declined table",
            ],
        ),
    ];
    assert_eq!(
        tested.map(|(text, extra, _)| leaving(leaves, &[&[(entry, text)][..], extra].concat())),
        tested.map(|(_, _, findings)| findings.to_vec())
    );
    // A file outside `src` that the walk does not reach is not read at all,
    // since no build of the crate compiles it. A walk that read it as it
    // reads an unreached file under `src` would report its first line.
    let apart = "#!/*\n#[path = \"x.rs\"]\nmod x;";
    assert_eq!(
        leaving("", &[("../benches/probe/apart.rs", apart)]),
        [""; 0]
    );
    // The closed-gates rule reads the `benches` of this crate and of one
    // other package. A file reached under a third crate's `benches` is a
    // finding: a walk that followed the path in silence would leave a file
    // that the library compiles to no read of that rule.
    let third = "../../other/benches/far.rs";
    assert_eq!(
        leaving(
            "#[path = \"../../../other/benches/far.rs\"]\nmod far;",
            &[(third, "")]
        ),
        [format!(
            "{third}: a file under a `benches` that the closed-gates rule does not read"
        )]
    );
    // The closed-gates rule admits a lab item's name in a file under the
    // owner binary's directory of `src/bin`, by the file's place. A module of
    // the library that takes a file under another member's `src/bin` by the
    // followed form compiles it as library code, so the file is a finding: a
    // walk that followed the path in silence passes the first tree. A file of
    // another member's `src` outside `bin`, reached the same way, is none.
    let owned = "../../other/src/bin/tool/shared.rs";
    assert_eq!(
        leaving(
            "#[path = \"../../../other/src/bin/tool/shared.rs\"]\nmod shared;",
            &[(owned, "")]
        ),
        [format!(
            "{owned}: a file under another member's `src/bin`, which the closed-gates rule reads as a binary's own source"
        )]
    );
    assert_eq!(
        leaving(
            "#[path = \"../../../other/src/far.rs\"]\nmod far;",
            &[("../../other/src/far.rs", "")]
        ),
        [""; 0]
    );
    // The compiler drops a first line `#!` that opens no inner attribute and
    // reads the function behind it; the tokens read the line as the opening
    // of a comment over the function, so a walk of them would pass its
    // attempt unread.
    let hidden = format!("#!/*\n{PROBE}");
    assert_eq!(
        guarded(&attempt_crate(
            "mod probe;",
            &[("storage/probe.rs", &hidden)]
        )),
        [format!("storage/probe.rs: {DROPPED_LINE}")]
    );
    let nested = edited(
        attempt_crate("", &[("storage/gate/probe.rs", PROBE)]),
        "storage/gate.rs",
        |source| format!("{source}mod probe;\n"),
    );
    assert_eq!(guarded(&nested), [unnamed("storage/gate/probe.rs")]);
    // A `path` attribute resolves against the directory of the file that
    // declares it, which for `storage/gate.rs` is `storage`.
    let beside = edited(
        attempt_crate("", &[("storage/x.rs", PROBE), ("storage/gate/x.rs", "")]),
        "storage/gate.rs",
        |source| format!("{source}#[path = \"x.rs\"]\nmod probe;\n"),
    );
    assert_eq!(guarded(&beside), [unnamed("storage/x.rs")]);
    // Below an inline module the compiler resolves a `path` against the
    // directory the file owns where the outermost inline module stands at
    // the file's top level or in a macro's input that the macro passes on
    // there, and against the file's own directory where that module stands
    // in a block. The two differ in a file that does not own its directory,
    // as `storage/gate.rs`, and the tokens do not tell a block from a
    // macro's input. So there a `path` below an inline module inside a
    // brace is a finding, wherever its text leads. In each row the attempt
    // stands in the file the compiler reads, and the file of the other
    // reading, where the row holds one, is empty.
    let unplaced = "storage/gate.rs: module `x` names a `path` below an inline module inside a \
                    brace, which the walk does not place";
    let block = "fn f() { mod m { #[path = \"x.rs\"] mod x; } }\n";
    // The findings over the small crate with `text` added to `file` and the
    // `extra` files standing.
    let planted = |file: &str, text: &str, extra: &[(&str, &str)]| {
        guarded(&edited(attempt_crate("", extra), file, |source| {
            format!("{source}{text}")
        }))
    };
    let placed = [
        // The compiler reads `storage/m/x.rs`. A walk that resolved the path
        // below the owned directory reads the empty `storage/gate/m/x.rs`
        // and passes the tree.
        (
            planted(
                "storage/gate.rs",
                block,
                &[("storage/m/x.rs", PROBE), ("storage/gate/m/x.rs", "")],
            ),
            [unplaced.to_owned()],
        ),
        // With the compiler's file alone, that walk reports a module that
        // resolves to no file, which names another fault than the tree's.
        (
            planted("storage/gate.rs", block, &[("storage/m/x.rs", PROBE)]),
            [unplaced.to_owned()],
        ),
        // In a function that a test build alone compiles, the compiler's
        // path leaves `src` for `../out.rs`, which the catalog guard does
        // not read. From the owned directory the same text names `out.rs`
        // under `src`, and a walk that resolved it there records nothing
        // for a test-only path that stays.
        (
            planted(
                "storage/gate.rs",
                "#[cfg(test)]\nfn f() { mod m { #[path = \"../../../out.rs\"] mod x; } }\n",
                &[("../out.rs", PROBE), ("out.rs", "")],
            ),
            [unplaced.to_owned()],
        ),
        // A macro that passes its input on at the file's top level: the
        // compiler reads `storage/gate/m/x.rs`. The finding stands here as
        // well, since the tokens do not say what a macro makes of its input.
        // A walk that took every brace for a block reads the empty
        // `storage/m/x.rs` and passes the tree.
        (
            planted(
                "storage/gate.rs",
                "wrap! { mod m { #[path = \"x.rs\"] mod x; } }\n",
                &[("storage/gate/m/x.rs", PROBE), ("storage/m/x.rs", "")],
            ),
            [unplaced.to_owned()],
        ),
        // `storage/mod.rs` owns its directory, so both readings resolve
        // below `storage/m` and the path is read. A walk that refused the
        // shape in every file fails this row.
        (
            planted("storage/mod.rs", block, &[("storage/m/x.rs", PROBE)]),
            [unnamed("storage/m/x.rs")],
        ),
        // An inline module at the file's top level takes the owned directory
        // ahead of the block, so both readings resolve below
        // `storage/gate/outer/m`. A walk that refused a `path` below any
        // brace fails this row.
        (
            planted(
                "storage/gate.rs",
                "mod outer { fn f() { mod m { #[path = \"x.rs\"] mod x; } } }\n",
                &[
                    ("storage/gate/outer/m/x.rs", PROBE),
                    ("storage/outer/m/x.rs", ""),
                ],
            ),
            [unnamed("storage/gate/outer/m/x.rs")],
        ),
    ];
    let (found, expected): (Vec<_>, Vec<_>) = placed.into_iter().unzip();
    assert_eq!(found, expected);
    // A skipped last field ends before the brace that closes its literal,
    // so the inline module around it closes where it does.
    let last = attempt_crate(
        "mod inner {\n    fn f() -> S { S { a: 1, #[cfg(test)] b: 2 } }\n}\nmod probe;",
        &[("storage/probe.rs", PROBE)],
    );
    assert_eq!(guarded(&last), [unnamed("storage/probe.rs")]);
    let included = edited(
        attempt_crate(
            "",
            &[
                ("storage/inc.rs", "mod probe;\n"),
                ("storage/probe.rs", PROBE),
                ("storage/gate/probe.rs", PROBE),
            ],
        ),
        "storage/gate.rs",
        |source| format!("{source}include!(\"inc.rs\");\n"),
    );
    assert_eq!(guarded(&included), [unnamed("storage/probe.rs")]);
    for declared in [
        "mod probe;\n#[path = \"probe.rs\"]\nmod alias;",
        "#[path = \"probe.rs\"]\nmod alias;\nmod probe;",
    ] {
        let files = attempt_crate(
            declared,
            &[
                ("storage/probe.rs", "mod child;\n"),
                ("storage/probe/child.rs", PROBE),
                ("storage/child.rs", PROBE),
            ],
        );
        let mut found = guarded(&files);
        found.sort();
        assert_eq!(
            found,
            [
                unnamed("storage/child.rs"),
                unnamed("storage/probe/child.rs")
            ],
            "{declared}"
        );
    }
    assert_eq!(
        inline("mod absent;"),
        ["storage/mod.rs: module `absent` resolves to no file"]
    );
    for include in [
        "include!(\"absent.rs\");",
        "include!(concat!(\"a\", \".rs\"));",
    ] {
        assert_eq!(
            inline(include),
            ["storage/mod.rs: `include!` resolves to no file"],
            "{include}"
        );
    }
    assert_eq!(
        guarded(&added(small(), "storage/gate.rs", ATTEMPT_GATE)),
        ["storage/gate.rs: two sources share the name"]
    );
    for (call, kind) in [
        ("[m].iter().map(Mutex::try_lock).count()", "try_lock"),
        ("rx.try_recv::<u8>().is_ok()", "try_recv"),
        ("f(Mutex::try_lock, 1)", "try_lock"),
        ("[Mutex::try_lock].len() > 0", "try_lock"),
        ("S { f: Mutex::try_lock }.ok()", "try_lock"),
        ("(Mutex::try_lock as fn(&M) -> R)(m).is_ok()", "try_lock"),
        ("Mutex::try_lock(m).is_ok()", "try_lock"),
        (
            "m.compare_exchange_weak(0, 1, A, B).is_ok()",
            "compare_exchange_weak",
        ),
        // A macro may write a call from a method name it receives.
        ("poll!(m, try_lock)", "try_lock"),
        ("poll!(try_recv => rx)", "try_recv"),
        // A closure called by a listed name.
        ("{ let try_lock = || m.lock(); try_lock() }", "try_lock"),
    ] {
        assert_eq!(
            inline(&format!("fn probe(m: &M, rx: &R) -> bool {{ {call} }}")),
            [format!(
                "storage/mod.rs probe: `{kind}` is named by neither the catalog nor the \
                 declined table"
            )],
            "{call}"
        );
    }
    // A parameter named for a kind belongs to the function that declares it.
    for (call, kind) in [
        (
            "fn probe(mut try_lock: impl FnMut() -> bool) -> bool { m.lock() }",
            "try_lock",
        ),
        (
            "fn probe<F: Fn() -> bool>(try_recv: F) -> bool { rx.recv() }",
            "try_recv",
        ),
    ] {
        assert_eq!(
            inline(call),
            [format!(
                "storage/mod.rs probe: `{kind}` is named by neither the catalog nor the \
                 declined table"
            )],
            "{call}"
        );
    }
    assert_eq!(
        inline("fn probe(m: &M) { let f = Mutex::try_lock; }"),
        [format!("storage/mod.rs {TRY_LOCK}")]
    );
    // A call after a `use` item and one after a `use<..>` capture bound.
    for after_use in [
        "use a::b;\nfn probe(m: &M) -> bool { m.try_lock().is_ok() }",
        "fn probe<'a>(m: &'a M) -> impl Sized + use<'a> { m.try_lock() }",
    ] {
        assert_eq!(
            inline(after_use),
            [format!("storage/mod.rs {TRY_LOCK}")],
            "{after_use}"
        );
    }
    for unlisted in [
        "use a::{b::try_lock, c};",
        "use a::try_lock as b;",
        "use crate::try_recv::Reply;",
        "fn probe() { crate::try_lock::metrics(); }",
        "trait Probe { fn try_lock(&self) -> u8; }",
    ] {
        assert_eq!(inline(unlisted), [""; 0], "{unlisted}");
    }
    // A row names its function in its own file: the same functions in a
    // second file are named by neither table.
    let twin = attempt_crate("mod twin;", &[("storage/twin.rs", ATTEMPT_GATE)]);
    assert_eq!(
        guarded(&twin),
        [
            "storage/twin.rs Gate::try_lock: `try_lock` is named by neither the catalog nor the \
          declined table",
            "storage/twin.rs Gate::attempt: `compare_exchange` is named by neither the catalog \
          nor the declined table"
        ]
    );
    // A call in a nested function belongs to the nested function.
    let nested_fn = edited(small(), "storage/gate.rs", |source| {
        source.replace(
            "{ self.0.compare_exchange(0, 1, A, B).is_ok() }",
            "{ fn inner(rx: &R) -> bool { rx.try_recv().is_ok() } \
             self.0.compare_exchange(0, 1, A, B).is_ok() }",
        )
    });
    assert_eq!(
        guarded(&nested_fn),
        [
            "storage/gate.rs inner: `try_recv` is named by neither the catalog nor the declined \
          table"
        ]
    );
    let second_kind = edited(small(), "storage/gate.rs", |source| {
        source.replace(".is_ok() }", ".is_ok() && rx.try_recv().is_ok() }")
    });
    assert_eq!(
        guarded(&second_kind),
        [
            "storage/gate.rs Gate::attempt: `try_recv` is named by neither the catalog nor the \
          declined table"
        ]
    );
    let cataloged_second = edited(small(), "storage/gate.rs", |source| {
        source.replace(
            "{ self.0.try_lock() }",
            "{ rx.try_recv(); self.0.try_lock() }",
        )
    });
    assert_eq!(
        guarded(&cataloged_second),
        [
            "storage/gate.rs Gate::try_lock: `try_recv` is named by neither the catalog nor the \
          declined table"
        ]
    );
    // Target roots.
    for root in ["main.rs", "bin/tool.rs", "bin/tool/main.rs"] {
        assert_eq!(
            guarded(&added(small(), root, PROBE)),
            [unnamed(root)],
            "{root}"
        );
    }
    assert_eq!(
        guarded(&added(small(), "bin/tool/fixtures/main.rs", PROBE)),
        [""; 0]
    );
    let tool = added(small(), "tools/tool.rs", PROBE);
    assert_eq!(
        built(
            "[[bin]]\nname = \"tool\"\npath = \"src/tools/tool.rs\"\n",
            &tool
        ),
        [unnamed("tools/tool.rs")]
    );
    assert_eq!(
        built(
            "[[bin]]\nname = \"tool\"\npath = \"./tools/tool.rs\"\n",
            &tool
        ),
        ["Cargo.toml: target path ./tools/tool.rs, which the walk does not read"]
    );
    // A target path that leaves `src` through `..` keeps its finding, also where the map
    // holds the file it names, as it does for a file that a followed attribute could name.
    let away = added(small(), "../benches/tool.rs", PROBE);
    assert_eq!(
        built(
            "[[bin]]\nname = \"tool\"\npath = \"src/../benches/tool.rs\"\n",
            &away
        ),
        ["Cargo.toml: target path src/../benches/tool.rs, which the walk does not read"]
    );
    // A binary's table can name its root under the crate's own `benches`, in a path with no
    // `..`. The walk takes the file the map holds there as a root and finds the attempt in it:
    // a walk that kept the path's finding reads no attempt there, and neither does one that
    // took the root and read nothing behind it.
    let bench = "[[bin]]\nname = \"tool\"\npath = \"benches/tool.rs\"\n";
    assert_eq!(built(bench, &away), [unnamed("../benches/tool.rs")]);
    // The same table over a map that holds no such file keeps the finding, and so does a path
    // that enters `benches` and leaves it through `..` for a file the map holds under `src`.
    assert_eq!(
        built(bench, &small()),
        ["Cargo.toml: target path benches/tool.rs, which the walk does not read"]
    );
    assert_eq!(
        built(
            "[[bin]]\nname = \"tool\"\npath = \"benches/../src/tool.rs\"\n",
            &added(small(), "tool.rs", PROBE)
        ),
        ["Cargo.toml: target path benches/../src/tool.rs, which the walk does not read"]
    );
    // The redirected library root leaves the gate file unreached, so the
    // fixture's tables are empty.
    assert_eq!(
        attempt_violations(
            &added(small(), "other.rs", PROBE),
            "[lib]\npath = \"src/other.rs\"\n",
            &[],
            &[]
        ),
        [unnamed("other.rs")]
    );
    for manifest in [
        "[lib]\npath = 'src/other.rs'\n",
        "[[bin]]\nname = \"tool\"\npath = 'src/other.rs'\n",
        "[ lib ]\npath = \"src/other.rs\"\n",
        "[\"lib\"]\npath = \"src/other.rs\"\n",
        "[lib]\n\"path\" = \"src/other.rs\"\n",
    ] {
        assert_eq!(
            built(manifest, &added(small(), "other.rs", PROBE)),
            ["Cargo.toml: 1 target paths in a form the walk does not read"],
            "{manifest}"
        );
    }
    assert_eq!(
        built(
            "[[test]]\nname = \"sim_worker\"\npath = \"src/worker.rs\"\n",
            &added(small(), "worker.rs", PROBE)
        ),
        [""; 0]
    );
    let outside = attempt_crate(
        "fn poll(x: &X) -> u8 { include!(\"poll.rs\") }",
        &[("storage/poll.rs", "x.try_lock()")],
    );
    let stands = "storage/poll.rs: `try_lock` stands outside every function, where no row names it";
    assert_eq!(guarded(&outside), [stands]);
    let nameless = Candidate {
        function: "",
        file: "storage/poll.rs",
        kind: Attempt::TryLock,
        ..rows[0]
    };
    assert_eq!(
        attempt_violations(&outside, "", &catalog, &[rows[0], nameless]),
        [
            stands,
            "storage/poll.rs : the row names a `try_lock` call the function does not hold"
        ]
    );
    let with = |row: Candidate| attempt_violations(&small(), "", &catalog, &[row]);
    let beside = |row: Candidate| attempt_violations(&small(), "", &catalog, &[rows[0], row]);
    assert_eq!(
        beside(Candidate {
            function: "Gate::open",
            ..rows[0]
        }),
        [
            "storage/gate.rs Gate::open: the row names a `compare_exchange` call the function \
          does not hold"
        ]
    );
    assert_eq!(
        beside(Candidate {
            kind: Attempt::TryLock,
            ..rows[0]
        }),
        [
            "storage/gate.rs Gate::attempt: the row names a `try_lock` call the function does \
          not hold"
        ]
    );
    assert_eq!(
        beside(Candidate {
            file: "storage/other.rs",
            ..rows[0]
        }),
        [
            "storage/other.rs Gate::attempt: the row names a `compare_exchange` call the \
          function does not hold"
        ]
    );
    for second in [
        rows[0],
        Candidate {
            disposition: Disposition::Admitted(Point::GateBusy),
            ..rows[0]
        },
    ] {
        assert_eq!(
            beside(second),
            ["storage/gate.rs Gate::attempt: a second row names its `compare_exchange`"]
        );
    }
    assert_eq!(
        beside(Candidate {
            function: "Gate::try_lock",
            kind: Attempt::TryLock,
            ..rows[0]
        }),
        ["storage/gate.rs Gate::try_lock: a declined row names the catalog's `try_lock`"]
    );
    let namesake = edited(small(), "storage/gate.rs", |source| {
        format!(
            "{source}mod inner {{\n    impl<W> Gate<W> {{\n        fn attempt(&self) -> bool \
             {{ self.0.compare_exchange(0, 1, A, B).is_ok() }}\n    }}\n}}\n"
        )
    });
    assert_eq!(
        guarded(&namesake),
        ["storage/gate.rs Gate::attempt: the file defines the function 2 times"]
    );
    let test_namesake = edited(small(), "storage/gate.rs", |source| {
        format!(
            "{source}#[cfg(test)]\nmod tests {{\n    impl<W> Gate<W> {{\n        \
             fn attempt(&self) -> bool {{ true }}\n    }}\n}}\n"
        )
    });
    assert_eq!(guarded(&test_namesake), [""; 0]);
    let twice = edited(small(), "storage/gate.rs", |source| {
        source.replace(
            ".is_ok() }",
            ".is_ok() && self.0.compare_exchange(1, 0, A, B).is_ok() }",
        )
    });
    assert_eq!(guarded(&twice), [""; 0]);
    assert_eq!(
        with(Candidate {
            outcome: " ",
            ..rows[0]
        }),
        ["storage/gate.rs Gate::attempt: a row with an empty outcome"]
    );
    assert_eq!(
        with(Candidate {
            disposition: Disposition::Declined(" "),
            ..rows[0]
        }),
        ["storage/gate.rs Gate::attempt: a declined row with an empty reason"]
    );
    // Four functions of one file, each with its own row; three admitted
    // rows pass, and a fourth is refused.
    let many = attempt_crate(
        "mod many;",
        &[(
            "storage/many.rs",
            "fn a(w: &W) -> bool { w.compare_exchange(0, 1, A, B).is_ok() }\n\
             fn b(w: &W) -> bool { w.compare_exchange(0, 1, A, B).is_ok() }\n\
             fn c(w: &W) -> bool { w.compare_exchange(0, 1, A, B).is_ok() }\n\
             fn d(w: &W) -> bool { w.compare_exchange(0, 1, A, B).is_ok() }\n",
        )],
    );
    let admitted = |function: &'static str, point: Option<Point>| Candidate {
        function,
        file: "storage/many.rs",
        disposition: point.map_or(rows[0].disposition, Disposition::Admitted),
        ..rows[0]
    };
    let three = [
        rows[0],
        admitted("a", Some(Point::GateBusy)),
        admitted("b", Some(Point::CaptureBusy)),
        admitted("c", Some(Point::ExchangeLost)),
        admitted("d", None),
    ];
    // Each admitted row's point has its catalog row in the row's file.
    let at = |point: Point, function: &'static str| Row {
        point,
        function,
        file: "storage/many.rs",
        attempt: None,
        ..CATALOG[0]
    };
    let pointed = [
        Row { ..catalog[0] },
        at(Point::GateBusy, "a"),
        at(Point::CaptureBusy, "b"),
        at(Point::ExchangeLost, "c"),
    ];
    assert_eq!(attempt_violations(&many, "", &pointed, &three), [""; 0]);
    let alone = |point: Point| {
        [
            three[0],
            admitted("a", Some(point)),
            admitted("b", None),
            admitted("c", None),
            three[4],
        ]
    };
    assert_eq!(
        attempt_violations(&many, "", &catalog, &alone(Point::GateBusy)),
        ["storage/many.rs a: an admitted row whose point GateBusy has no catalog row in the file"]
    );
    let gate_only = [Row { ..catalog[0] }, at(Point::GateBusy, "a")];
    assert_eq!(
        attempt_violations(&many, "", &gate_only, &alone(Point::GateBusy)),
        [""; 0]
    );
    assert_eq!(
        attempt_violations(&many, "", &gate_only, &alone(Point::CaptureBusy)),
        [
            "storage/many.rs a: an admitted row whose point CaptureBusy has no catalog row in the file"
        ]
    );
    let twice = [
        three[0],
        three[1],
        admitted("b", Some(Point::GateBusy)),
        admitted("c", None),
        three[4],
    ];
    assert_eq!(
        attempt_violations(&many, "", &pointed, &twice),
        ["storage/many.rs b: a second admitted row names GateBusy"]
    );
    // Three points admit at most three rows, so a fourth names a point
    // again.
    let four = [
        three[0],
        three[1],
        three[2],
        three[3],
        admitted("d", Some(Point::GateBusy)),
    ];
    assert_eq!(
        attempt_violations(&many, "", &pointed, &four),
        [
            "storage/many.rs d: a second admitted row names GateBusy",
            "4 rows admitted, at most 3"
        ]
    );
}
