//! The catalog check compares the tokenized `check!` sites and path attributes of each GenMC kernel
//! source with the pattern-scan results from [`super::sources`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

use super::sources::{Unsited, check_site, check_sites};
use crate::genmc::INCLUDED;
use crate::json::{Text, Value};
use crate::orderings::sites::line_of;
use crate::python::repr;
use crate::rust_tokens::{self, Bracket, Entry, Kind, LiteralKind, Tokens};

/// The strict and reserved keywords of the Rust Reference for edition 2024.
const KEYWORDS: &[&str] = &[
    "Self", "abstract", "as", "async", "await", "become", "box", "break", "const", "continue",
    "crate", "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if",
    "impl", "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub",
    "ref", "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Guard {
    /// The `check!` comparison of each source in key order, then the coverage of each case.
    pub(super) checks: Vec<String>,
    /// The path attribute comparison of each source the token reader accepts, in key order.
    pub(super) paths: Vec<String>,
}

/// `sources` holds each decoded source text with its original line endings, and `kernels` the same keys
/// with `\r\n` and a lone `\r` read as `\n`. `cases` holds the name and the `file` member of each case
/// whose `expect` differs from `positive`. When `sources` is empty, `guard` returns an empty `Guard`
/// before checking case coverage.
pub(super) fn guard(
    package: &Path,
    sources: &BTreeMap<String, String>,
    kernels: &BTreeMap<String, String>,
    cases: &[(Text, Option<Value>)],
) -> Guard {
    let mut found = Guard::default();
    if sources.is_empty() {
        return found;
    }
    let name = package_name(package);
    for (key, text) in sources {
        let place = |line: usize| format!("{name}/{key}:{line}: ");
        let tokens = match rust_tokens::read(text) {
            Ok(tokens) => tokens,
            Err(refusal) => {
                found.checks.push(format!(
                    "{}the token reader refuses the kernel source: {}",
                    place(refusal.line()),
                    refusal.reason()
                ));
                continue;
            }
        };
        let reading = Reading::of(text, &tokens);
        found.checks.extend(
            compare_checks(text, &reading)
                .into_iter()
                .map(|(line, sentence)| format!("{}{sentence}", place(line))),
        );
        let normalized = kernels.get(key).expect("kernels holds each key of sources");
        found.paths.extend(
            compare_paths(normalized, &reading)
                .into_iter()
                .map(|(line, sentence)| format!("{}{sentence}", place(line))),
        );
    }
    found.checks.extend(coverage(sources, cases));
    found
}

fn package_name(package: &Path) -> String {
    match package.components().next_back() {
        Some(Component::Normal(name)) => name.to_string_lossy().into_owned(),
        Some(Component::ParentDir) => "..".to_owned(),
        _ => String::new(),
    }
}

struct Invocation {
    name: String,
    first: usize,
    line: usize,
    group: usize,
    nested: bool,
    holds: bool,
}

struct Reading<'t> {
    text: &'t str,
    tokens: &'t Tokens,
    invocations: Vec<Invocation>,
    attributes: Vec<(usize, Option<String>)>,
}

impl<'t> Reading<'t> {
    fn of(text: &'t str, tokens: &'t Tokens) -> Self {
        let groups = tokens
            .entries()
            .iter()
            .enumerate()
            .filter(|(_, entry)| matches!(entry.kind(), Kind::Group { .. }))
            .map(|(index, _)| Some(index));
        let mut invocations = Vec::new();
        let mut attributes = Vec::new();
        let mut held = BTreeSet::new();
        for group in std::iter::once(None).chain(groups) {
            let list = direct(tokens, group);
            for at in 0..list.len() {
                invocations.extend(invocation(text, &list, at));
                if let Some((line, group, paths)) = attribute(text, tokens, &list, at) {
                    held.insert(group);
                    attributes.extend(paths.into_iter().map(|path| (line, path)));
                }
                held.extend(macro_body(text, &list, at));
            }
        }
        held.extend(invocations.iter().map(|found| found.group));
        let inner: BTreeSet<usize> = invocations
            .iter()
            .flat_map(|found| holders(tokens, found.first))
            .collect();
        for found in &mut invocations {
            found.nested = holders(tokens, found.first).any(|group| held.contains(&group));
            found.holds = inner.contains(&found.group);
        }
        Self {
            text,
            tokens,
            invocations,
            attributes,
        }
    }

    /// The message and the index in `invocations` of each site, in source order.
    fn sites(&self) -> Vec<(&'t str, usize)> {
        let mut sites = Vec::new();
        for (index, found) in self.invocations.iter().enumerate() {
            if found.name != "check" || found.nested {
                continue;
            }
            let mut entries = direct(self.tokens, Some(found.group));
            if entries
                .last()
                .is_some_and(|(_, entry)| is_sign(self.text, entry, ","))
            {
                entries.pop();
            }
            let last = entries
                .rsplit(|(_, entry)| is_sign(self.text, entry, ","))
                .next()
                .unwrap_or(&[]);
            if let [(_, entry)] = last
                && let Kind::Literal {
                    kind: LiteralKind::CStr | LiteralKind::RawCStr,
                    content: Some(content),
                } = entry.kind()
            {
                sites.push((&self.text[content.clone()], index));
            }
        }
        sites.sort_by_key(|&(_, index)| self.invocations[index].first);
        sites
    }

    fn credit(&self, sites: &[(&str, usize)], message: &str) -> Result<usize, String> {
        let carriers: Vec<usize> = sites
            .iter()
            .filter(|(carried, _)| *carried == message)
            .map(|&(_, index)| index)
            .collect();
        let &[index] = carriers.as_slice() else {
            return Err(format!("{} sites carry it", carriers.len()));
        };
        let site = &self.invocations[index];
        if self
            .invocations
            .iter()
            .filter(|found| found.line == site.line)
            .count()
            > 1
        {
            return Err(format!("another invocation stands on line {}", site.line));
        }
        if site.holds {
            return Err("an invocation stands inside its group".to_owned());
        }
        Ok(site.line)
    }
}

fn direct(tokens: &Tokens, group: Option<usize>) -> Vec<(usize, &Entry)> {
    tokens
        .direct_entries(group)
        .expect("each index passed names a group")
        .collect()
}

fn holders(tokens: &Tokens, index: usize) -> impl Iterator<Item = usize> + '_ {
    std::iter::successors(tokens.entries()[index].group(), |&group| {
        tokens.entries()[group].group()
    })
}

fn is_sign(text: &str, entry: &Entry, sign: &str) -> bool {
    matches!(entry.kind(), Kind::Punct) && &text[entry.range()] == sign
}

fn word<'t>(text: &'t str, entry: &Entry) -> Option<(&'t str, bool)> {
    match entry.kind() {
        Kind::Ident { raw: true } => Some((&text[entry.range()][2..], true)),
        Kind::Ident { raw: false } => Some((&text[entry.range()], false)),
        _ => None,
    }
}

fn is_group(entry: &Entry, bracket: Option<Bracket>) -> bool {
    matches!(entry.kind(), Kind::Group { bracket: found, .. } if bracket.is_none_or(|bracket| *found == bracket))
}

fn invocation(text: &str, list: &[(usize, &Entry)], at: usize) -> Option<Invocation> {
    let sign = |at: usize, sign: &str| {
        list.get(at)
            .is_some_and(|(_, entry)| is_sign(text, entry, sign))
    };
    if at == 0 || !sign(at, "!") {
        return None;
    }
    let &(index, before) = list.get(at - 1)?;
    let (name, raw) = word(text, before)?;
    let &(_, after) = list.get(at + 1)?;
    if (name, raw) == ("macro_rules", false) && matches!(after.kind(), Kind::Ident { .. }) {
        let &(group, entry) = list.get(at + 2)?;
        return is_group(entry, None).then(|| Invocation {
            name: name.to_owned(),
            first: index,
            line: before.line(),
            group,
            nested: false,
            holds: false,
        });
    }
    if !is_group(after, None) || (!raw && KEYWORDS.contains(&name)) {
        return None;
    }
    let mut start = at - 1;
    while start >= 2 && sign(start - 1, "::") && word(text, list[start - 2].1).is_some() {
        start -= 2;
    }
    if start >= 1 && sign(start - 1, "::") {
        start -= 1;
    }
    Some(Invocation {
        name: name.to_owned(),
        first: list[start].0,
        line: list[start].1.line(),
        group: list[at + 1].0,
        nested: false,
        holds: false,
    })
}

fn macro_body(text: &str, list: &[(usize, &Entry)], at: usize) -> Vec<usize> {
    let named = |offset: usize| {
        list.get(at + offset)
            .and_then(|(_, entry)| word(text, entry))
    };
    if named(0) != Some(("macro", false)) || named(1).is_none() {
        return Vec::new();
    }
    match list.get(at + 2..at + 4) {
        Some(&[(parameters, first), (body, second)])
            if is_group(first, Some(Bracket::Parenthesis))
                && is_group(second, Some(Bracket::Brace)) =>
        {
            vec![parameters, body]
        }
        _ => list
            .get(at + 2)
            .filter(|(_, entry)| is_group(entry, None))
            .map(|&(group, _)| group)
            .into_iter()
            .collect(),
    }
}

fn attribute(
    text: &str,
    tokens: &Tokens,
    list: &[(usize, &Entry)],
    at: usize,
) -> Option<(usize, usize, Vec<Option<String>>)> {
    let (_, hash) = list[at];
    if !is_sign(text, hash, "#") {
        return None;
    }
    let mut next = at + 1;
    if list
        .get(next)
        .is_some_and(|(_, entry)| is_sign(text, entry, "!"))
    {
        next += 1;
    }
    let &(group, entry) = list.get(next)?;
    if !is_group(entry, Some(Bracket::Square)) {
        return None;
    }
    let mut paths = Vec::new();
    meta(text, tokens, &direct(tokens, Some(group)), &mut paths);
    Some((hash.line(), group, paths))
}

fn meta(text: &str, tokens: &Tokens, segment: &[(usize, &Entry)], paths: &mut Vec<Option<String>>) {
    match segment {
        [(_, name), rest @ ..] if matches!(word(text, name), Some(("path", _))) => {
            paths.push(match rest {
                [(_, equals), (_, literal), ..] if is_sign(text, equals, "=") => {
                    match literal.kind() {
                        Kind::Literal {
                            kind: LiteralKind::Str | LiteralKind::RawStr,
                            content: Some(content),
                        } => Some(text[content.clone()].to_owned()),
                        _ => None,
                    }
                }
                _ => None,
            });
        }
        [(_, name), (group, inner), ..]
            if matches!(word(text, name), Some(("cfg_attr", _)))
                && is_group(inner, Some(Bracket::Parenthesis)) =>
        {
            let entries = direct(tokens, Some(*group));
            for segment in entries
                .split(|(_, entry)| is_sign(text, entry, ","))
                .skip(1)
            {
                meta(text, tokens, segment, paths);
            }
        }
        _ => {}
    }
}

fn unsited(reason: Unsited) -> String {
    match reason {
        Unsited::Interpreter => "the text starts with `#!` and not with `#![`".to_owned(),
        Unsited::Renamed(line) => format!("line {line} gives `check` another name"),
        Unsited::Count(count) => format!("{count} sites carry it"),
        Unsited::Shared(line) => format!("line {line} holds another `check` head"),
    }
}

fn compare_checks(text: &str, reading: &Reading<'_>) -> Vec<(usize, String)> {
    let pattern = check_sites(text);
    let sites = reading.sites();
    let mut counts: BTreeMap<(usize, &str), (usize, usize)> = BTreeMap::new();
    for (message, line) in &pattern {
        counts.entry((*line, message.as_str())).or_default().0 += 1;
    }
    for &(message, index) in &sites {
        counts
            .entry((reading.invocations[index].line, message))
            .or_default()
            .1 += 1;
    }
    if let Some((&(line, message), &(by_pattern, by_tokens))) =
        counts.iter().find(|(_, (left, right))| left != right)
    {
        return vec![(
            line,
            format!(
                "the pattern scan reads {by_pattern} and the tokens read {by_tokens} check! sites of the message {} on this line",
                Text::from(message).repr()
            ),
        )];
    }
    let mut refused = Vec::new();
    let mut seen = BTreeSet::new();
    for &(_, message) in counts.keys() {
        if !seen.insert(message) {
            continue;
        }
        let repr = Text::from(message).repr();
        match (check_site(text, Some(message)), reading.credit(&sites, message)) {
            (Ok(line), Err(why)) => refused.push((
                line,
                format!("the pattern scan credits the check! message {repr} at this line and the tokens do not: {why}"),
            )),
            (Err(reason), Ok(line)) => refused.push((
                line,
                format!(
                    "the tokens credit the check! message {repr} at this line and the pattern scan does not: {}",
                    unsited(reason)
                ),
            )),
            _ => {}
        }
    }
    refused
}

fn compare_paths(normalized: &str, reading: &Reading<'_>) -> Vec<(usize, String)> {
    let mut counts: BTreeMap<(usize, Option<&str>), (usize, usize)> = BTreeMap::new();
    for (line, path) in &reading.attributes {
        counts.entry((*line, path.as_deref())).or_default().1 += 1;
    }
    for found in INCLUDED.captures_iter(normalized) {
        let whole = found.get_match();
        let hash = whole.start() + whole.as_str().find('#').expect("INCLUDED holds `#`");
        let path = found.get(1).expect("INCLUDED has group 1").as_str();
        counts
            .entry((line_of(normalized, hash), Some(path)))
            .or_default()
            .0 += 1;
    }
    counts
        .into_iter()
        .filter(|(_, (by_scan, by_tokens))| by_scan != by_tokens)
        .map(|((line, path), (by_scan, by_tokens))| {
            let named = path.map_or_else(|| "no text".to_owned(), |path| Text::from(path).repr());
            (
                line,
                format!(
                    "the tokens read {by_tokens} and the include scan reads {by_scan} path attributes with the text {named} on this line"
                ),
            )
        })
        .collect()
}

fn coverage(sources: &BTreeMap<String, String>, cases: &[(Text, Option<Value>)]) -> Vec<String> {
    let mut refused = Vec::new();
    for (name, file) in cases {
        let key = match file {
            Some(Value::String(file)) => file.to_str().filter(|key| sources.contains_key(*key)),
            _ => None,
        };
        let Some(key) = key else {
            refused.push(match file {
                Some(file) => format!(
                    "the GenMC case {} names the kernel file {}, which is no source the token comparison reads",
                    name.repr(),
                    repr(file)
                ),
                None => format!(
                    "the GenMC case {} holds no kernel file, so the token comparison reads none of its sources",
                    name.repr()
                ),
            });
            continue;
        };
        for other in sources
            .keys()
            .filter(|other| *other != key && file_name(other) == file_name(key))
        {
            refused.push(format!(
                "the GenMC case {} names the kernel file {}, and the compared source {} has the same file name, by which the judge credits a failure",
                name.repr(),
                Text::from(key).repr(),
                Text::from(other.as_str()).repr()
            ));
        }
    }
    refused
}

fn file_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

#[cfg(test)]
#[path = "check_guard_tests.rs"]
mod tests;
