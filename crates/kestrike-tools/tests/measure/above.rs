//! `shadows` reads the texts of the modules above a sealed file, the crate root first. It returns the
//! name and place of each `macro_rules!` definition in the file's textual scope and refuses a
//! `macro_use`.
//!
//! In each text `shadows` reads the top-level definitions ahead of the last top-level `mod child;`
//! declaration. When the text contains no such declaration, `shadows` reads the top-level definitions
//! of the whole text.
//!
//! `shadows` refuses a `macro_use` ahead of that declaration. In the crate root it refuses a
//! `macro_use` at any place, because an `extern crate` with `macro_use` imports its macros for the
//! whole crate.
//!
//! `shadows` reads only the tokens of the texts it is given. A definition from the expansion of a
//! macro call or an `include!`, and an inner `macro_use` attribute in the file of a declared module,
//! are outside those tokens.

use kestrike_tools::rust_tokens::{self, Entry, Kind};

/// A module above a sealed file. `path` names the module in a refusal and `child` is the module it
/// declares on the way down to the sealed file.
pub(crate) struct Above<'a> {
    pub(crate) path: &'a str,
    pub(crate) text: &'a str,
    pub(crate) child: &'a str,
}

/// A macro name and its definition's place, worded for a refusal.
pub(crate) type Shadow = (String, String);

pub(crate) fn shadows(above: &[Above<'_>]) -> Result<Vec<Shadow>, String> {
    let mut found = Vec::new();
    for (depth, &Above { path, text, child }) in above.iter().enumerate() {
        let tokens = rust_tokens::read(text)
            .map_err(|refusal| format!("{path}: line {}: {}", refusal.line(), refusal.reason()))?;
        let entries = tokens.entries();
        let word = |index: usize| match entries.get(index).map(Entry::kind) {
            Some(Kind::Ident { .. } | Kind::Punct) => {
                text[entries[index].range()].trim_start_matches("r#")
            }
            _ => "",
        };
        let top = |index: usize| entries[index].group().is_none();
        let declares =
            |at: &usize| top(*at) && [0, 1, 2].map(|by| word(at + by)) == ["mod", child, ";"];
        let declared = (0..entries.len()).rev().find(declares);
        let ahead = |index: usize| declared.is_none_or(|declared| index < declared);
        for (at, entry) in entries.iter().enumerate() {
            let line = entry.line();
            match word(at) {
                "macro_use" if depth == 0 || ahead(at) => {
                    return Err(format!("{path}: line {line} holds macro_use"));
                }
                "macro_rules" if top(at) && ahead(at) && word(at + 1) == "!" => {
                    let place = format!("line {line} of {path} defines");
                    found.push((word(at + 2).to_owned(), place));
                }
                _ => {}
            }
        }
    }
    Ok(found)
}
