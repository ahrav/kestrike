//! The seal checks whether crate macros could shadow `std` or measure-module macros called by a
//! sealed file.
//!
//! `shadows` reads the texts above a sealed file, the crate root first. It returns the name and
//! source location of each potential shadow.
//!
//! Each text has an `edge`, the run of tokens at its top level that leads down to the sealed file.
//! `shadows` compares an `edge` token by token and a group by the tokens inside it. It treats
//! groups as equal when they differ only in inter-token spacing or non-doc comments. `shadows`
//! rejects a text whose top level lacks its `edge`. When `optional` is set, `shadows` rejects such
//! a text if its top level matches the nonempty prefix consisting of every `edge` token but the
//! last, and skips it otherwise.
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
//! `shadows` returns an error when `conditional` finds a top-level inner attribute containing the
//! identifier `cfg`. rustc applies an inner attribute of a module's file to the module, so an
//! inner `cfg` can remove a module that an `edge` declares.
//!
//! `calls` contains the bare macro names invoked by the `edge`.
//! `shadows` returns an error when `found` holds a definition of one of `calls`: `found` then
//! holds the definitions read from the texts before and those ahead of the last `edge`.
//! When `calls` is nonempty, `shadows`
//! rejects a top-level `use` in the `edge`'s text if `imported` finds a name in `calls` or a glob.
//!
//! `macro_use` rejects input containing the identifier `macro_use` or `macro_escape` at any nesting
//! depth. `macro_escape` is an alias for `macro_use` on modules. On a module,
//! `#[macro_use]` extends the textual scope of its `macro_rules!` macros past the module's end. The
//! inner form `#![macro_use]` has the same effect in the module's own file. On an `extern crate`,
//! the attribute imports that crate's macros for the whole crate.
//!
//! `paths` and `listed` return the strings of `path` attributes, with CRLF normalized to LF to
//! match rustc's input. `paths` returns an error for `#![path = ...]`.
//!
//! `shadows` and `macro_use` read each text as written, before macro calls and `include!` expand.

use kestrike_tools::rust_tokens::{self, Bracket, Entry, Kind, LiteralKind, Tokens};

/// `path` names the text in a refusal. `edge` holds the spelling of each token of the run, where a
/// group's spelling is its whole text. When `optional` is set and the top level of `text` lacks
/// the `edge`, `shadows` rejects the text if the top level matches a nonempty prefix consisting of
/// every `edge` token but the last, and skips the text otherwise.
pub(crate) struct Above<'a> {
    pub(crate) path: &'a str,
    pub(crate) text: &'a str,
    pub(crate) edge: Vec<String>,
    pub(crate) whole: bool,
    pub(crate) optional: bool,
}

/// `path` and `line` locate the `macro_rules!` definition.
pub(crate) struct Shadow<'a> {
    pub(crate) name: &'a str,
    pub(crate) path: &'a str,
    pub(crate) line: usize,
}

pub(crate) const IMPORTS: [&str; 2] = ["macro_use", "macro_escape"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Attribute {
    Outer,
    Inner,
}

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
pub(crate) fn inside(entries: &[Entry], at: usize) -> &[Entry] {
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

pub(crate) fn top_level(entries: &[Entry]) -> Vec<usize> {
    let top = |at: &usize| entries[*at].group().is_none();
    (0..entries.len()).filter(top).collect()
}

fn attribute(text: &str, entries: &[Entry], group: usize) -> Option<Attribute> {
    let square = matches!(
        entries[group].kind(),
        Kind::Group { bracket, .. } if *bracket == Bracket::Square
    );
    let ahead = |by: usize| {
        let sibling = group.checked_sub(by).map(|at| &entries[at]);
        let sibling = sibling.filter(|entry| entry.group() == entries[group].group());
        sibling.map_or("", |entry| spelled(text, entry))
    };
    match (square, ahead(1), ahead(2)) {
        (true, "#", _) => Some(Attribute::Outer),
        (true, "!", "#") => Some(Attribute::Inner),
        _ => None,
    }
}

/// `conditional` returns the line of the first inner attribute at the top level of `text` that
/// holds the identifier `cfg`. `tops` is the `top_level` of `entries`. An inner attribute of a
/// module's file stands on the module's declaration, where a `cfg` can leave the module inactive.
pub(crate) fn conditional(text: &str, entries: &[Entry], tops: &[usize]) -> Option<usize> {
    let cfg = |entry: &Entry| spelled(text, entry) == "cfg";
    let held = |group: &&usize| {
        let inner = attribute(text, entries, **group) == Some(Attribute::Inner);
        inner && inside(entries, **group).iter().any(cfg)
    };
    tops.iter().find(held).map(|group| entries[*group].line())
}

/// A `use` that `<` follows is the precise-capturing bound `use<..>` of an `impl Trait` type,
/// specifying which generic parameters the opaque type captures.
pub(crate) fn declares(text: &str, entries: &[Entry], at: usize) -> bool {
    let entry = &entries[at];
    let keyword =
        matches!(entry.kind(), Kind::Ident { raw: false }) && &text[entry.range()] == "use";
    let next = entries
        .get(at + 1)
        .filter(|next| next.group() == entry.group());
    keyword && next.is_none_or(|next| spelled(text, next) != "<")
}

/// `imported` returns the line and the spelling of the first token inside a top-level `use`
/// declaration of `text` that is one of `names` or the glob `*`. `tops` is the `top_level` of
/// `entries`. An import binds its name for the whole module, so the declaration counts on either
/// side of a call, and a glob can bind any name.
fn imported<'t>(
    text: &'t str,
    entries: &[Entry],
    tops: &[usize],
    names: &[&str],
) -> Option<(usize, &'t str)> {
    let word = |place: usize| {
        tops.get(place)
            .map_or("", |at| spelled(text, &entries[*at]))
    };
    let declares = |place: &usize| declares(text, entries, tops[*place]);
    (0..tops.len()).filter(declares).find_map(|place| {
        let end = (place..tops.len()).find(|end| word(*end) == ";");
        let end = end.map_or(entries.len(), |end| tops[end]);
        let bound = |entry: &&Entry| {
            let spelling = spelled(text, entry);
            spelling == "*" || names.contains(&spelling)
        };
        let entry = entries[tops[place]..end].iter().find(bound)?;
        Some((entry.line(), spelled(text, entry)))
    })
}

pub(crate) fn begins(
    text: &str,
    entries: &[Entry],
    tops: &[usize],
    place: usize,
    named: &str,
) -> Result<(), String> {
    for before in (0..place).rev() {
        let entry = &entries[tops[before]];
        let (line, token) = (entry.line(), &text[entry.range()]);
        match entry.kind() {
            Kind::Group { bracket, .. } if *bracket == Bracket::Square => {
                if attribute(text, entries, tops[before]) != Some(Attribute::Outer) {
                    break;
                }
                return Err(format!("line {line} holds an attribute on {named}"));
            }
            Kind::Group { bracket, .. } if *bracket == Bracket::Brace => break,
            Kind::Group { .. } | Kind::DocComment => {}
            _ if token == "pub" => {}
            _ if token == ";" => break,
            _ => return Err(format!("line {line} holds {token} ahead of {named}")),
        }
    }
    Ok(())
}

pub(crate) fn shadows<'a>(above: &[Above<'a>]) -> Result<Vec<Shadow<'a>>, String> {
    let mut found = Vec::new();
    for Above {
        path,
        text,
        edge,
        whole,
        optional,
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
        let spellings = wanted.iter().flatten().map(|(_, spelling)| *spelling);
        let spellings: Vec<&str> = spellings.collect();
        let calls = spellings.windows(2).filter(|pair| pair[1] == "!");
        let calls: Vec<&str> = calls.map(|pair| pair[0]).collect();
        let holds = |count: usize, place: &usize| {
            let found = wanted[..count].iter().enumerate().all(|(by, wanted)| {
                tops.get(place + by).is_some_and(|at| {
                    run(text, inside(entries, *at), *at).eq(wanted.iter().copied())
                })
            });
            found && count > 0
        };
        let whole_edge = |place: &usize| holds(wanted.len(), place);
        let places: Vec<usize> = (0..tops.len()).filter(whole_edge).collect();
        let Some(last) = places.last().map(|place| tops[*place]) else {
            if !*optional {
                return Err(format!("{path}: the top level holds no {named}"));
            }
            let opened = |place: &usize| holds(wanted.len().saturating_sub(1), place);
            match (0..tops.len()).find(opened) {
                Some(place) => {
                    let line = entries[tops[place]].line();
                    return Err(format!("{path}: line {line} holds {named} in another form"));
                }
                None => continue,
            }
        };
        let word = |index: usize| entries.get(index).map_or("", |entry| spelled(text, entry));
        for place in &places {
            begins(text, entries, &tops, *place, &named)
                .map_err(|refusal| format!("{path}: {refusal}"))?;
        }
        if let Some(line) = conditional(text, entries, &tops) {
            return Err(format!("{path}: line {line} holds an inner cfg attribute"));
        }
        let defined = |at: &usize| {
            entries[*at].group().is_none() && word(*at) == "macro_rules" && word(at + 1) == "!"
        };
        let shadow = |at: usize| Shadow {
            name: word(at + 2),
            path,
            line: entries[at].line(),
        };
        found.extend((0..last).filter(defined).map(shadow));
        if let Some(shadow) = found.iter().find(|shadow| calls.contains(&shadow.name)) {
            let Shadow {
                name,
                path: file,
                line,
            } = shadow;
            return Err(format!(
                "{path}: {named} calls {name}, which line {line} of {file} defines"
            ));
        }
        if !calls.is_empty()
            && let Some((line, name)) = imported(text, entries, &tops, &calls)
        {
            return Err(format!("{path}: line {line} imports {name} beside {named}"));
        }
        if *whole {
            found.extend((last..entries.len()).filter(defined).map(shadow));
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

/// `quoted` returns the text between the quotes of a string literal, with CRLF normalized to LF
/// to match rustc's input.
fn quoted(text: &str, entry: Option<&Entry>) -> Option<String> {
    match entry.map(Entry::kind) {
        Some(Kind::Literal {
            kind: LiteralKind::Str,
            content: Some(content),
        }) => Some(text[content.clone()].replace("\r\n", "\n")),
        _ => None,
    }
}

fn unescaped(content: &str) -> Option<String> {
    let mut value = String::new();
    let mut rest = content;
    while let Some(at) = rest.find('\\') {
        value.push_str(&rest[..at]);
        let escape = rest[at + 1..].chars().next()?;
        rest = &rest[at + 1 + escape.len_utf8()..];
        value.push(match escape {
            '\\' | '"' => escape,
            '0' => '\0',
            't' => '\t',
            'r' => '\r',
            'n' => '\n',
            'u' => {
                let (digits, behind) = rest.strip_prefix('{')?.split_once('}')?;
                rest = behind;
                let hexadecimal = digits.bytes().all(|digit| digit.is_ascii_hexdigit());
                let code = u32::from_str_radix(digits, 16).ok();
                char::from_u32(code.filter(|_| hexadecimal && digits.len() <= 6)?)?
            }
            _ => return None,
        });
    }
    value.push_str(rest);
    Some(value)
}

/// `paths` returns the string of each `path = "..."` inside a top-level outer attribute of `text`.
///
/// # Errors
///
/// `paths` propagates errors from `lexed`. `paths` rejects a `path =` inside a top-level inner
/// attribute. `paths` rejects a `path =` inside a top-level outer attribute unless its value is a
/// backslash-free string literal.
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
        let line = entry.line();
        match outer.and_then(|outer| attribute(text, entries, outer)) {
            Some(Attribute::Inner) => {
                return Err(format!("line {line} holds an inner path attribute"));
            }
            Some(Attribute::Outer) => {}
            None => continue,
        }
        let path = quoted(text, entries.get(at + 2))
            .filter(|value| !value.contains('\\'))
            .ok_or_else(|| format!("line {line} holds a path attribute with no plain string"))?;
        found.push(path);
    }
    Ok(found)
}

/// `listed` returns the `path` string of each module that `text` declares.
///
/// # Errors
///
/// `listed` propagates errors from `lexed`.
///
/// Each `mod` in `text` must belong to a top-level declaration `#[path = "..."] pub mod <name>;`
/// that opens the text or follows a `;`. `unescaped` must decode the `path` literal's content to
/// `Some`. `listed` reports the line of the first `mod` that violates this rule.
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
            let written = quoted(text, entries.get(group + 3));
            written
                .and_then(|content| unescaped(&content))
                .filter(|_| form)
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
