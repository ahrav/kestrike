//! The seal checks whether crate macros could shadow `std` or measure-module macros called by a
//! sealed file.
//!
//! `shadows` reads the texts above a sealed file, the crate root first. It returns the name and
//! source location of each potential shadow.
//!
//! When `child` is `Some`, `shadows` requires a top-level `mod child;` declaration and rejects any
//! matching declaration with a `path` attribute. It reads the top-level definitions ahead of the
//! last matching declaration. When `child` is `None`, `shadows` reads the top-level definitions of
//! the whole text.
//!
//! `macro_use` rejects input containing the identifier `macro_use` or `macro_escape` at any nesting
//! depth. `macro_escape` is an alias for `macro_use` on modules. On a module,
//! `#[macro_use]` extends the textual scope of its `macro_rules!` macros past the module's end. The
//! inner form `#![macro_use]` has the same effect in the module's own file. On an `extern crate`,
//! the attribute imports that crate's macros for the whole crate.
//!
//! `shadows` and `macro_use` read each text as written, before macro calls and `include!` expand.

use kestrike_tools::rust_tokens::{self, Bracket, Entry, Kind, LiteralKind, Tokens};

/// `path` names the text in a refusal. `child` names the module that the text declares on the way
/// down to the sealed file, and is `None` for a text that `shadows` reads whole.
pub(crate) struct Above<'a> {
    pub(crate) path: &'a str,
    pub(crate) text: &'a str,
    pub(crate) child: Option<&'a str>,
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

pub(crate) fn shadows<'a>(above: &[Above<'a>]) -> Result<Vec<Shadow<'a>>, String> {
    let mut found = Vec::new();
    for &Above { path, text, child } in above {
        let tokens = lexed(text).map_err(|refusal| format!("{path}: {refusal}"))?;
        let entries = tokens.entries();
        let word = |index: usize| entries.get(index).map_or("", |entry| spelled(text, entry));
        let top = |index: usize| entries[index].group().is_none();
        let mut end = entries.len();
        if let Some(child) = child {
            let declares =
                |at: &usize| top(*at) && [0, 1, 2].map(|by| word(at + by)) == ["mod", child, ";"];
            let declared: Vec<usize> = (0..entries.len()).filter(declares).collect();
            end = *declared
                .last()
                .ok_or_else(|| format!("{path}: no top-level line declares the module {child}"))?;
            for declared in declared {
                for at in (0..declared).rev().filter(|at| top(*at)) {
                    let inside = (at + 1..declared).take_while(|inner| !top(*inner));
                    match entries[at].kind() {
                        Kind::Group { bracket, .. } if *bracket == Bracket::Brace => break,
                        Kind::Group { bracket, .. }
                            if *bracket == Bracket::Square
                                && inside.clone().any(|inner| word(inner) == "path") =>
                        {
                            let line = entries[at].line();
                            return Err(format!(
                                "{path}: line {line} loads the module {child} through a path attribute"
                            ));
                        }
                        Kind::Group { .. } => {}
                        _ if matches!(word(at), "pub" | "#") => {}
                        _ => break,
                    }
                }
            }
        }
        for (at, entry) in entries.iter().enumerate().take(end) {
            if word(at) == "macro_rules" && top(at) && word(at + 1) == "!" {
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

/// `paths` returns the string of each `path = "..."` inside a top-level attribute of `text`.
///
/// # Errors
///
/// Each `path =` in a top-level attribute requires a string literal whose content is
/// backslash-free. `paths` reports the line of the first `path` that violates this rule.
pub(crate) fn paths(text: &str) -> Result<Vec<&str>, String> {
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
        match entries.get(at + 2).map(Entry::kind) {
            Some(Kind::Literal {
                kind: LiteralKind::Str,
                content: Some(content),
            }) if !text[content.clone()].contains('\\') => found.push(&text[content.clone()]),
            _ => {
                let line = entry.line();
                return Err(format!(
                    "line {line} holds a path attribute with no plain string"
                ));
            }
        }
    }
    Ok(found)
}
