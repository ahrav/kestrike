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

/// `sealed` holds the names of the types the sealed files declare. A name the file declares itself
/// as a struct, enum, union or trait is its own type; an alias of a sealed name counts as that name.
pub(crate) fn outside(text: &str, sealed: &[String]) -> Result<(), String> {
    let tokens = rust_tokens::read(text)
        .map_err(|refusal| format!("line {}: {}", refusal.line(), refusal.reason()))?;
    let entries = tokens.entries();
    let word = |entry: &Entry| match entry.kind() {
        Kind::Ident { .. } | Kind::Punct => text[entry.range()].trim_start_matches("r#"),
        _ => "",
    };
    let own = names_behind(text, entries, &["struct", "enum", "union", "trait"]);
    let mut names: Vec<&str> = sealed.iter().map(String::as_str).collect();
    names.retain(|name| !own.iter().any(|own| own == name));
    for at in 0..entries.len() {
        let alias = match word(&entries[at]) {
            "as" if at > 0 && names.contains(&word(&entries[at - 1])) => entries.get(at + 1),
            "type" => {
                let end = (at..entries.len()).find(|&end| word(&entries[end]) == ";");
                let value = end.and_then(|end| entries.get(at + 2..end));
                let named =
                    |value: &[Entry]| value.iter().any(|entry| names.contains(&word(entry)));
                entries.get(at + 1).filter(|_| value.is_some_and(named))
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
        let own = |inside: &&Entry| inside.group() == entry.group();
        let mut header = entries[start..end].iter().filter(own).peekable();
        if start == at + 1 && header.peek().is_some_and(|first| word(first) == "<") {
            let mut depth = 0;
            for inside in header.by_ref() {
                depth += i64::from(word(inside) == "<") - i64::from(word(inside) == ">");
                if depth == 0 {
                    break;
                }
            }
        }
        let prefix = |inside: &&Entry| {
            matches!(inside.kind(), Kind::Lifetime)
                || matches!(word(inside), "&" | "*" | "mut" | "const" | "dyn")
        };
        let ident =
            |inside: &&Entry| matches!(inside.kind(), Kind::Ident { .. }) || word(inside) == "::";
        let path: Vec<&str> = header
            .skip_while(prefix)
            .take_while(ident)
            .map(word)
            .collect();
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
