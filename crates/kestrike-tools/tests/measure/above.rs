//! The seal checks whether crate macros could shadow `std` or measure-module macros called by a
//! sealed file.
//!
//! `shadows` reads the texts of the modules above a sealed file, the crate root first. It returns the
//! name and source location of each potential shadow.
//!
//! In each text `shadows` reads the top-level definitions ahead of the last top-level `mod child;`
//! declaration. When the text contains no such declaration, `shadows` reads the top-level definitions
//! of the whole text.
//!
//! `macro_use` rejects input containing the identifier `macro_use` at any nesting depth. On a
//! module, `#[macro_use]` extends the textual scope of its `macro_rules!` macros past the module's
//! end. The inner form `#![macro_use]` has the same effect in the module's own file. On an
//! `extern crate`, the attribute imports that crate's macros for the whole crate. The seal runs
//! `macro_use` over each Rust file under the package's `src`.
//!
//! `shadows` and `macro_use` read each text as written, before macro calls and `include!` expand.

use kestrike_tools::rust_tokens::{self, Entry, Kind, Tokens};

/// A module above a sealed file. `path` names the module in a refusal and `child` is the module it
/// declares on the way down to the sealed file.
pub(crate) struct Above<'a> {
    pub(crate) path: &'a str,
    pub(crate) text: &'a str,
    pub(crate) child: &'a str,
}

/// A macro name and its definition's place, worded for a refusal.
pub(crate) type Shadow = (String, String);

fn lexed(text: &str) -> Result<Tokens, String> {
    rust_tokens::read(text)
        .map_err(|refusal| format!("line {}: {}", refusal.line(), refusal.reason()))
}

fn spelled<'t>(text: &'t str, entry: &Entry) -> &'t str {
    match entry.kind() {
        Kind::Ident { .. } | Kind::Punct => text[entry.range()].trim_start_matches("r#"),
        _ => "",
    }
}

pub(crate) fn shadows(above: &[Above<'_>]) -> Result<Vec<Shadow>, String> {
    let mut found = Vec::new();
    for &Above { path, text, child } in above {
        let tokens = lexed(text).map_err(|refusal| format!("{path}: {refusal}"))?;
        let entries = tokens.entries();
        let word = |index: usize| entries.get(index).map_or("", |entry| spelled(text, entry));
        let top = |index: usize| entries[index].group().is_none();
        let declares =
            |at: &usize| top(*at) && [0, 1, 2].map(|by| word(at + by)) == ["mod", child, ";"];
        let declared = (0..entries.len()).rev().find(declares);
        let ahead = |index: usize| declared.is_none_or(|declared| index < declared);
        for (at, entry) in entries.iter().enumerate() {
            if word(at) == "macro_rules" && top(at) && ahead(at) && word(at + 1) == "!" {
                let place = format!("line {} of {path} defines", entry.line());
                found.push((word(at + 2).to_owned(), place));
            }
        }
    }
    Ok(found)
}

pub(crate) fn macro_use(text: &str) -> Result<(), String> {
    let tokens = lexed(text)?;
    let held = |entry: &&Entry| spelled(text, entry) == "macro_use";
    match tokens.entries().iter().find(held) {
        Some(entry) => Err(format!("line {} holds macro_use", entry.line())),
        None => Ok(()),
    }
}
