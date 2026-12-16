//! The seal checks whether crate macros could shadow `std` or measure-module macros called by a
//! sealed file.
//!
//! `shadows` reads the texts above a sealed file, the crate root first. It returns the name and
//! source location of each potential shadow.
//!
//! Each text has an `edge`, the run of tokens at its top level that leads down to the sealed file.
//! `shadows` compares an `edge` token by token and a group by the tokens inside it. It treats
//! groups as equal when they differ only in inter-token spacing or non-doc comments. `shadows`
//! rejects a text whose top level lacks its `edge`.
//!
//! `shadows` checks the item boundary because an `edge` can also match a token sequence inside
//! another item. Walking back from the `edge` over the top-level tokens, `shadows` stops at a `;`,
//! a brace group or an inner attribute, steps over `pub`, a parenthesis group and a doc comment,
//! rejects an outer attribute and rejects every other token. An outer attribute can leave its item
//! inactive or load another file. An `edge` whose item carries an attribute holds the attribute's
//! tokens.
//!
//! For a text with `whole` unset, `shadows` reads the top-level definitions ahead of the last
//! `edge`. For a text with `whole` set, `shadows` reads the top-level definitions of the whole
//! text.
//!
//! `macro_use` rejects input containing the identifier `macro_use` or `macro_escape` at any nesting
//! depth. `macro_escape` is an alias for `macro_use` on modules. On a module,
//! `#[macro_use]` extends the textual scope of its `macro_rules!` macros past the module's end. The
//! inner form `#![macro_use]` has the same effect in the module's own file. On an `extern crate`,
//! the attribute imports that crate's macros for the whole crate.
//!
//! `paths` and `listed` return the strings of `path` attributes, with CRLF normalized to LF to
//! match rustc's input.
//!
//! `shadows` and `macro_use` read each text as written, before macro calls and `include!` expand.

use kestrike_tools::rust_tokens::{self, Bracket, Entry, Kind, LiteralKind, Tokens};

/// `path` names the text in a refusal. `edge` holds the spelling of each token of the run, where a
/// group's spelling is its whole text.
pub(crate) struct Above<'a> {
    pub(crate) path: &'a str,
    pub(crate) text: &'a str,
    pub(crate) edge: Vec<String>,
    pub(crate) whole: bool,
}

/// `path` and `line` locate the `macro_rules!` definition.
pub(crate) struct Shadow<'a> {
    pub(crate) name: &'a str,
    pub(crate) path: &'a str,
    pub(crate) line: usize,
}

pub(crate) const IMPORTS: [&str; 2] = ["macro_use", "macro_escape"];

pub(crate) fn lexed(text: &str) -> Result<Tokens, String> {
    rust_tokens::read(text)
        .map_err(|refusal| format!("line {}: {}", refusal.line(), refusal.reason()))
}

pub(crate) fn spelled<'t>(text: &'t str, entry: &Entry) -> &'t str {
    match entry.kind() {
        Kind::Ident { .. } | Kind::Punct => text[entry.range()].trim_start_matches("r#"),
        _ => "",
    }
}

/// `inside` returns the token at `at` and the tokens inside it. Only a group holds further
/// tokens, so only a group pays for the search of its end.
fn inside(entries: &[Entry], at: usize) -> &[Entry] {
    let end = entries[at].range().end;
    match entries[at].kind() {
        Kind::Group { .. } => {
            &entries[at..entries.partition_point(|entry| entry.range().start < end)]
        }
        _ => &entries[at..=at],
    }
}

/// `run` yields, for each token of `entries`, the place of the group that holds it and the token's
/// spelling. Places count from 1 at `first`, the table index of the first token of `entries`, and
/// 0 marks a token that no group of `entries` holds. A group's spelling is its open bracket. Two
/// runs are equal when their tokens and their nesting are equal.
fn run<'t>(
    text: &'t str,
    entries: &[Entry],
    first: usize,
) -> impl Iterator<Item = (usize, &'t str)> {
    entries.iter().map(move |entry| {
        let holder = entry.group().and_then(|group| group.checked_sub(first));
        let spelling = match entry.kind() {
            Kind::Group { open, .. } => &text[*open..*open + 1],
            Kind::Ident { .. } | Kind::Punct => spelled(text, entry),
            _ => &text[entry.range()],
        };
        (holder.map_or(0, |holder| holder + 1), spelling)
    })
}

fn top_level(entries: &[Entry]) -> Vec<usize> {
    let top = |at: &usize| entries[*at].group().is_none();
    (0..entries.len()).filter(top).collect()
}

pub(crate) fn shadows<'a>(above: &[Above<'a>]) -> Result<Vec<Shadow<'a>>, String> {
    let mut found = Vec::new();
    for Above {
        path,
        text,
        edge,
        whole,
    } in above
    {
        let (path, text) = (*path, *text);
        let tokens = lexed(text).map_err(|refusal| format!("{path}: {refusal}"))?;
        let entries = tokens.entries();
        let named = edge.join(" ");
        let mut wanted = Vec::new();
        for token in edge {
            let lexed = lexed(token).map_err(|refusal| format!("{path}: {named}: {refusal}"))?;
            wanted.push(run(token, lexed.entries(), 0).collect::<Vec<_>>());
        }
        let tops = top_level(entries);
        let leads = |place: &usize| {
            let found = wanted.iter().enumerate().all(|(by, wanted)| {
                tops.get(place + by).is_some_and(|at| {
                    run(text, inside(entries, *at), *at).eq(wanted.iter().copied())
                })
            });
            found && !wanted.is_empty()
        };
        let places: Vec<usize> = (0..tops.len()).filter(leads).collect();
        let last = places
            .last()
            .map(|place| tops[*place])
            .ok_or_else(|| format!("{path}: the top level holds no {named}"))?;
        let word = |index: usize| entries.get(index).map_or("", |entry| spelled(text, entry));
        for place in &places {
            for before in (0..*place).rev() {
                let entry = &entries[tops[before]];
                let (line, token) = (entry.line(), &text[entry.range()]);
                match entry.kind() {
                    Kind::Group { bracket, .. } if *bracket == Bracket::Square => {
                        let mark = before.checked_sub(1).map(|mark| tops[mark]);
                        if mark.map_or("", word) != "#" {
                            break;
                        }
                        return Err(format!("{path}: line {line} holds an attribute on {named}"));
                    }
                    Kind::Group { bracket, .. } if *bracket == Bracket::Brace => break,
                    Kind::Group { .. } | Kind::DocComment => {}
                    _ if token == "pub" => {}
                    _ if token == ";" => break,
                    _ => {
                        return Err(format!(
                            "{path}: line {line} holds {token} ahead of {named}"
                        ));
                    }
                }
            }
        }
        for (at, entry) in entries.iter().enumerate() {
            let counted = entry.group().is_none() && (*whole || at < last);
            if counted && word(at) == "macro_rules" && word(at + 1) == "!" {
                let (name, line) = (word(at + 2), entry.line());
                found.push(Shadow { name, path, line });
            }
        }
    }
    Ok(found)
}

pub(crate) fn macro_use(text: &str) -> Result<(), String> {
    let tokens = lexed(text)?;
    let held = |entry: &&Entry| IMPORTS.contains(&spelled(text, entry));
    match tokens.entries().iter().find(held) {
        Some(entry) => Err(format!(
            "line {} holds {}",
            entry.line(),
            spelled(text, entry)
        )),
        None => Ok(()),
    }
}

/// `plain` returns the value of a backslash-free string literal, with CRLF normalized to LF to
/// match rustc's input.
fn plain(text: &str, entry: Option<&Entry>) -> Option<String> {
    match entry.map(Entry::kind) {
        Some(Kind::Literal {
            kind: LiteralKind::Str,
            content: Some(content),
        }) if !text[content.clone()].contains('\\') => {
            Some(text[content.clone()].replace("\r\n", "\n"))
        }
        _ => None,
    }
}

/// `paths` returns the string of each `path = "..."` inside a top-level attribute of `text`.
///
/// # Errors
///
/// Each `path =` in a top-level attribute requires a string literal whose content is
/// backslash-free. `paths` reports the line of the first `path` that violates this rule.
pub(crate) fn paths(text: &str) -> Result<Vec<String>, String> {
    let tokens = lexed(text)?;
    let entries = tokens.entries();
    let word = |index: usize| entries.get(index).map_or("", |entry| spelled(text, entry));
    let mut found = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        if word(at) != "path" || word(at + 1) != "=" {
            continue;
        }
        let mut outer = entry.group();
        while let Some(group) = outer.and_then(|group| entries[group].group()) {
            outer = Some(group);
        }
        let attribute = outer.is_some_and(|outer| {
            let square = matches!(
                entries[outer].kind(),
                Kind::Group { bracket, .. } if *bracket == Bracket::Square
            );
            let before = |by: usize| {
                let before = outer
                    .checked_sub(by)
                    .filter(|at| entries[*at].group().is_none());
                before.map_or("", word)
            };
            square && (before(1) == "#" || before(1) == "!" && before(2) == "#")
        });
        if !attribute {
            continue;
        }
        let line = entry.line();
        let path = plain(text, entries.get(at + 2))
            .ok_or_else(|| format!("line {line} holds a path attribute with no plain string"))?;
        found.push(path);
    }
    Ok(found)
}

/// `listed` returns the `path` string of each module that `text` declares.
///
/// # Errors
///
/// Each `mod` in `text` must belong to a top-level declaration `#[path = "..."] pub mod <name>;`
/// that opens the text or follows a `;`, and the string must be backslash-free. `listed` reports
/// the line of the first `mod` that violates this rule.
pub(crate) fn listed(text: &str) -> Result<Vec<String>, String> {
    let tokens = lexed(text)?;
    let entries = tokens.entries();
    let tops = top_level(entries);
    let mut found = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        if !matches!(entry.kind(), Kind::Ident { raw: false }) || &text[entry.range()] != "mod" {
            continue;
        }
        let place = tops.binary_search(&at).ok();
        let token = |by: isize| {
            let place = place?.checked_add_signed(by)?;
            tops.get(place).map(|at| (*at, &entries[*at]))
        };
        let word = |by: isize| token(by).map_or("", |(_, entry)| spelled(text, entry));
        let attribute = token(-2).and_then(|(group, _)| {
            let held: Vec<(usize, &str)> = run(text, inside(entries, group), group).collect();
            let form = held.len() == 4 && held[..3] == [(0, "["), (1, "path"), (1, "=")];
            plain(text, entries.get(group + 3)).filter(|_| form)
        });
        let named = token(1).is_some_and(|(_, entry)| matches!(entry.kind(), Kind::Ident { .. }));
        let opens = place == Some(3) || word(-4) == ";";
        let declared = word(-3) == "#" && word(-1) == "pub" && named && word(2) == ";" && opens;
        match attribute.filter(|_| declared) {
            Some(path) => found.push(path),
            None => {
                let line = entry.line();
                return Err(format!(
                    "line {line} holds a mod outside a declaration #[path = \"...\"] pub mod <name>;"
                ));
            }
        }
    }
    Ok(found)
}
