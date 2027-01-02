//! The four items of the `abi` target's table as their rows are written, for the comparison of
//! `abi-generation`.
//!
//! [`read`] gives each item of [`ITEMS`] as its tokens in order, from `const` to the `;` that ends
//! it, through the crate's reader of a Rust text's tokens. A comment and a blank are no token, so
//! two items of the same tokens are the same rows. A doc comment is a token, and one inside a
//! value leaves the value in no form the reader takes. An item reads where the file holds exactly
//! one `const` of its name, at the file's top and under no attribute, and where its value holds
//! its rows: a bracketed list of string literals, and for `VALUES` the rows of `values! { }`,
//! each a name, `=` and a whole number, with a reading behind a comma or none. An item whose rows
//! stand elsewhere, behind a path or a macro of another name, does not read. The reader holds no
//! row to the library: what the function a reading names returns is no part of the comparison.

use crate::rust_tokens::{self, Bracket, Entry, Kind, LiteralKind, Tokens};

/// The items the check compares, in the report's order: the list of exported names, the table of
/// values, the rows no Rust item reads, and the calls' types.
pub(super) const ITEMS: [&str; 4] = ["EXPORTS", "VALUES", "LITERAL", "CALLS"];

/// One item: its tokens in order, or the sentence that says why it does not read.
pub(super) type Item = Result<Vec<String>, String>;

/// An entry of the token table with its index there.
type Placed<'t> = (usize, &'t Entry);

/// `read` returns each item of [`ITEMS`], in that order, of the table's file `bytes`.
///
/// # Errors
///
/// `read` returns one sentence for a file that is no UTF-8 text, that holds a carriage return, or
/// that the reader of tokens refuses, with the line.
pub(super) fn read(bytes: &[u8]) -> Result<[Item; 4], String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "it is no UTF-8 text".to_owned())?;
    if let Some(at) = text.find('\r') {
        let line = 1 + text[..at].matches('\n').count();
        return Err(format!(
            "line {line} holds a carriage return, and its line ends are line feeds alone"
        ));
    }
    let tokens = rust_tokens::read(text)
        .map_err(|refusal| format!("line {}: {}", refusal.line(), refusal.reason()))?;
    Ok(ITEMS.map(|name| item(text, &tokens, name)))
}

/// `item` returns the tokens of the one item `const name` of `text`, whose table is `tokens`.
///
/// # Errors
///
/// `item` returns one sentence where the file holds no such item or more than one, at any depth,
/// where the one stands inside a group, under an attribute or with no `;` behind it, and where its
/// value has another form than [`listed`] or, for `VALUES`, [`tabled`] takes.
fn item(text: &str, tokens: &Tokens, name: &str) -> Item {
    let entries = tokens.entries();
    let word = |entry: &Entry, word: &str| {
        matches!(entry.kind(), Kind::Ident { raw: false }) && &text[entry.range()] == word
    };
    let mark = |entry: &Entry, mark: &str| {
        matches!(entry.kind(), Kind::Punct) && &text[entry.range()] == mark
    };
    let opens = |at: &usize| {
        let (keyword, named) = (&entries[at - 1], &entries[*at]);
        word(named, name) && word(keyword, "const") && keyword.group() == named.group()
    };
    let found: Vec<usize> = (1..entries.len()).filter(opens).collect();
    let at = match found[..] {
        [] => return Err(format!("the file holds no item const {name}")),
        [at] => at - 1,
        _ => return Err(format!("the file holds {} items const {name}", found.len())),
    };
    let line = entries[at].line();
    if entries[at].group().is_some() {
        return Err(format!(
            "the item at line {line} stands inside a module or a block"
        ));
    }
    let top: Vec<Placed> = tokens.direct_entries(None).into_iter().flatten().collect();
    let place = entries[at].place();
    let attribute = |&(_, entry): &Placed| {
        matches!(
            entry.kind(),
            Kind::Group {
                bracket: Bracket::Square,
                ..
            }
        )
    };
    if place > 0 && top.get(place - 1).is_some_and(attribute) {
        return Err(format!("the item at line {line} stands under an attribute"));
    }
    let ends = top[place..].iter().position(|(_, entry)| mark(entry, ";"));
    let Some(ends) = ends.map(|ends| place + ends) else {
        return Err(format!("the item at line {line} has no end"));
    };
    let equals = top[place..ends]
        .iter()
        .position(|(_, entry)| mark(entry, "="));
    let value = equals.map_or(&top[ends..ends], |equals| &top[place + equals + 1..ends]);
    let held = |group: usize| -> Vec<Placed> {
        tokens
            .direct_entries(Some(group))
            .into_iter()
            .flatten()
            .collect()
    };
    let formed = match name {
        "VALUES" => tabled(value, &word, &mark, &held),
        _ => listed(value, &mark, &held),
    };
    if !formed {
        let form = match name {
            "VALUES" => "values! { } of rows that each open with a name, = and a whole number",
            _ => "list of string literals between brackets",
        };
        return Err(format!("the value of the item at line {line} is no {form}"));
    }
    // Each token of the item at its offset: a group gives its two brackets, and the entries
    // between the item's first and its last are the item's, since the table is in source order.
    let mut pieces: Vec<(usize, &str)> = Vec::new();
    for entry in &entries[at..=top[ends].0] {
        match *entry.kind() {
            Kind::Group { open, close, .. } => {
                pieces.push((open, &text[open..=open]));
                pieces.push((close, &text[close..=close]));
            }
            _ => pieces.push((entry.range().start, &text[entry.range()])),
        }
    }
    pieces.sort_unstable_by_key(|&(offset, _)| offset);
    Ok(pieces
        .into_iter()
        .map(|(_, token)| token.to_owned())
        .collect())
}

/// A test of one entry against a word or a mark, as [`item`] reads them from its text.
type Test<'a> = &'a dyn Fn(&Entry, &str) -> bool;

/// The direct entries of the group at an index of the token table.
type Held<'a, 't> = &'a dyn Fn(usize) -> Vec<Placed<'t>>;

/// Whether `value` is one bracketed list of string literals, with a comma between two of them
/// and, where one stands there, behind the last.
fn listed(value: &[Placed], mark: Test, held: Held) -> bool {
    let [(index, list)] = value else {
        return false;
    };
    let square = matches!(
        list.kind(),
        Kind::Group {
            bracket: Bracket::Square,
            ..
        }
    );
    let text = |entry: &Entry| {
        matches!(
            entry.kind(),
            Kind::Literal {
                kind: LiteralKind::Str,
                ..
            }
        )
    };
    let row = |(place, (_, entry)): (usize, &Placed)| match place % 2 {
        0 => text(entry),
        _ => mark(entry, ","),
    };
    square && held(*index).iter().enumerate().all(row)
}

/// Whether `value` is `values! { }` whose braces hold rows alone: each a name, `=` and a whole
/// number, then a comma with a reading behind it or nothing, and a `;`.
fn tabled(value: &[Placed], word: Test, mark: Test, held: Held) -> bool {
    let [(_, called), (_, bang), (index, braces)] = value else {
        return false;
    };
    let braced = matches!(
        braces.kind(),
        Kind::Group {
            bracket: Bracket::Brace,
            ..
        }
    );
    if !(word(called, "values") && mark(bang, "!") && braced) {
        return false;
    }
    let held = held(*index);
    let mut rows: Vec<&[Placed]> = held.split(|(_, entry)| mark(entry, ";")).collect();
    // What stands behind the last `;` is no row: nothing stands there.
    let closed = rows.pop().is_some_and(<[Placed]>::is_empty);
    let row = |row: &&[Placed]| match row {
        [(_, name), (_, equals), (_, number), reading @ ..] => {
            let named = matches!(name.kind(), Kind::Ident { .. });
            let whole = matches!(
                number.kind(),
                Kind::Literal {
                    kind: LiteralKind::Integer,
                    ..
                }
            );
            let read = match reading {
                [] => true,
                [(_, comma), _, ..] => mark(comma, ","),
                [_] => false,
            };
            named && mark(equals, "=") && whole && read
        }
        _ => false,
    };
    closed && rows.iter().all(row)
}

#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;
