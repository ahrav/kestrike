//! `outside` reads the impl headers of one source file outside the sealed set and refuses an impl
//! whose own type names a type the sealed files declare.

use kestrike_tools::rust_tokens::{self, Bracket, Entry, Kind};

pub(crate) fn declared(text: &str, keywords: &[&str]) -> Result<Vec<String>, String> {
    let tokens = rust_tokens::read(text)
        .map_err(|refusal| format!("line {}: {}", refusal.line(), refusal.reason()))?;
    Ok(names_behind(text, tokens.entries(), keywords))
}

fn names_behind(text: &str, entries: &[Entry], keywords: &[&str]) -> Vec<String> {
    let ident = |entry: &Entry| matches!(entry.kind(), Kind::Ident { .. });
    let mut names = Vec::new();
    for pair in entries.windows(2) {
        let keyword = &text[pair[0].range()];
        if ident(&pair[0]) && ident(&pair[1]) && keywords.contains(&keyword) {
            names.push(text[pair[1].range()].trim_start_matches("r#").to_owned());
        }
    }
    names
}

const NESTING_MAX: usize = 64;

fn outer<'t>(
    text: &'t str,
    entries: &[Entry],
    siblings: &[usize],
    depth: usize,
) -> Result<Vec<&'t str>, ()> {
    if depth > NESTING_MAX {
        return Err(());
    }
    let word = |index: usize| match entries[index].kind() {
        Kind::Ident { .. } | Kind::Punct => text[entries[index].range()].trim_start_matches("r#"),
        _ => "",
    };
    let prefix = |index: &usize| {
        matches!(entries[*index].kind(), Kind::Lifetime)
            || matches!(word(*index), "&" | "*" | "mut" | "const" | "dyn")
    };
    let rest: Vec<usize> = siblings.iter().copied().skip_while(prefix).collect();
    let grouped = |index: usize| {
        let bracket = Bracket::Parenthesis;
        matches!(entries[index].kind(), Kind::Group { bracket: found, .. } if *found == bracket)
    };
    match rest.first() {
        Some(&group) if grouped(group) => {
            let end = entries[group].range().end;
            let inner: Vec<usize> = (group + 1..entries.len())
                .take_while(|&inside| entries[inside].range().start < end)
                .filter(|&inside| entries[inside].group() == Some(group))
                .collect();
            match inner.iter().any(|&inside| word(inside) == ",") {
                true => Ok(Vec::new()),
                false => outer(text, entries, &inner, depth + 1),
            }
        }
        _ => {
            let named = |index: &&usize| {
                matches!(entries[**index].kind(), Kind::Ident { .. }) || word(**index) == "::"
            };
            Ok(rest
                .iter()
                .take_while(named)
                .map(|&index| word(index))
                .collect())
        }
    }
}

/// `sealed` holds the names of the types the sealed files declare. A name the file declares itself
/// as a struct, enum, union or trait is its own type.
///
/// `outside_returns_ok_for_four_forms_of_an_impl_of_a_sealed_type` pins four forms that return
/// `Ok`: an alias declared behind its use, a file that nests a declaration of the sealed name, a
/// braced const argument ahead of the implementing type, and a source file of another suffix.
pub(crate) fn outside(text: &str, sealed: &[String]) -> Result<(), String> {
    let tokens = rust_tokens::read(text)
        .map_err(|refusal| format!("line {}: {}", refusal.line(), refusal.reason()))?;
    let entries = tokens.entries();
    let word = |entry: &Entry| match entry.kind() {
        Kind::Ident { .. } | Kind::Punct => text[entry.range()].trim_start_matches("r#"),
        _ => "",
    };
    let deep = |line: usize| format!("line {line}: a type nests deeper than {NESTING_MAX} groups");
    let own = names_behind(text, entries, &["struct", "enum", "union", "trait"]);
    let mut names: Vec<&str> = sealed.iter().map(String::as_str).collect();
    names.retain(|name| !own.iter().any(|own| own == name));
    for at in 0..entries.len() {
        let alias = match word(&entries[at]) {
            "as" if at > 0 && names.contains(&word(&entries[at - 1])) => entries.get(at + 1),
            "type" => {
                let own = |inside: &usize| entries[*inside].group() == entries[at].group();
                let end = (at..entries.len()).find(|&end| word(&entries[end]) == ";");
                let equals = (at..end.unwrap_or(at)).find(|&equals| word(&entries[equals]) == "=");
                let value: Vec<usize> = equals
                    .map(|equals| (equals + 1..end.unwrap_or(at)).filter(own).collect())
                    .unwrap_or_default();
                let path =
                    outer(text, entries, &value, 0).map_err(|()| deep(entries[at].line()))?;
                let through = path.contains(&"measure");
                let named = path.last().is_some_and(|name| {
                    names.contains(name) || through && sealed.iter().any(|sealed| sealed == *name)
                });
                entries.get(at + 1).filter(|_| named)
            }
            _ => None,
        };
        if let Some(alias) = alias.map(word).filter(|alias| !alias.is_empty()) {
            names.push(alias);
        }
    }
    let brace = |entry: &Entry| {
        let bracket = Bracket::Brace;
        matches!(entry.kind(), Kind::Group { bracket: found, .. } if *found == bracket)
    };
    for (at, entry) in entries.iter().enumerate() {
        let item = entry.group().is_none_or(|group| brace(&entries[group]));
        let before = at.checked_sub(1).map(|before| &entries[before]);
        let leads = before.is_none_or(|before| {
            let behind_item = matches!(before.kind(), Kind::Group { .. } | Kind::DocComment);
            before.group() != entry.group() || behind_item || matches!(word(before), ";" | "unsafe")
        });
        if word(entry) != "impl" || !item || !leads {
            continue;
        }
        let body = (at + 1..entries.len())
            .find(|&next| entries[next].group() == entry.group() && brace(&entries[next]));
        let Some(body) = body else {
            return Err(format!("line {}: the impl has no body", entry.line()));
        };
        let (mut depth, mut start, mut end) = (0i64, at + 1, body);
        for (next, sibling) in entries.iter().enumerate().take(body).skip(at + 1) {
            if sibling.group() != entry.group() {
                continue;
            }
            match word(sibling) {
                "<" => depth += 1,
                ">" => depth -= 1,
                "for" if depth == 0 && start == at + 1 => start = next + 1,
                "where" if depth == 0 => {
                    end = next;
                    break;
                }
                _ => {}
            }
        }
        let own = |inside: &usize| entries[*inside].group() == entry.group();
        let mut header: Vec<usize> = (start..end).filter(own).collect();
        if start == at + 1
            && header
                .first()
                .is_some_and(|&first| word(&entries[first]) == "<")
        {
            let mut depth = 0;
            let closed = header.iter().position(|&inside| {
                let sign = word(&entries[inside]);
                depth += i64::from(sign == "<") - i64::from(sign == ">");
                depth == 0
            });
            header.drain(..closed.map_or(header.len(), |closed| closed + 1));
        }
        let path = outer(text, entries, &header, 0).map_err(|()| deep(entry.line()))?;
        let qualified = path.contains(&"measure");
        let named = path.last().filter(|name| {
            names.contains(name) || qualified && sealed.iter().any(|sealed| sealed == *name)
        });
        if let Some(name) = named {
            return Err(format!("line {}: an impl of {name}", entry.line()));
        }
    }
    Ok(())
}
