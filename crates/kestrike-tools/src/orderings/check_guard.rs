//! The catalog check compares the tokenized `check!` sites and path attributes of each GenMC kernel
//! source with the pattern-scan results from [`super::sources`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

use super::sources::{Unsited, check_site, check_sites};
use crate::genmc::INCLUDED;
use crate::json::{Text, Value};
use crate::paths::name;
use crate::python::repr;
use crate::rust_tokens::{self, Bracket, Entry, Kind, LiteralKind, Tokens};
use crate::text::{LONE_RETURN, lone_return};

/// [`KEYWORDS`] holds the strict and reserved keywords of `EDITION`, and `_`.
#[cfg(test)]
const EDITION: &str = "2024";

pub(crate) const KEYWORDS: &[&str] = &[
    "Self", "_", "abstract", "as", "async", "await", "become", "box", "break", "const", "continue",
    "crate", "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if",
    "impl", "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub",
    "ref", "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// The names of [`KEYWORDS`] that a macro path holds as a segment before `::`.
const PATH_KEYWORDS: &[&str] = &["Self", "crate", "self", "super"];

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Guard {
    /// The reader's refusal, the lone `\r` refusal or the `check!` comparison of each source, then the
    /// coverage of each case.
    pub(super) checks: Vec<String>,
    /// `paths` holds path attribute comparisons for accepted sources in key order.
    pub(super) paths: Vec<String>,
    /// The keys of the sources the token reader refuses and of those that hold a lone `\r`.
    pub(super) refused: BTreeSet<String>,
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
                found.refused.insert(key.clone());
                found.checks.push(format!(
                    "{}the token reader refuses the kernel source: {}",
                    place(refusal.line()),
                    refusal.reason()
                ));
                continue;
            }
        };
        if let Some(line) = lone_return(text) {
            found.refused.insert(key.clone());
            found.checks.push(format!("{}{LONE_RETURN}", place(line)));
            continue;
        }
        let reading = Reading::of(text, &tokens);
        found.checks.extend(
            compare_checks(text, &reading)
                .into_iter()
                .map(|(line, sentence)| format!("{}{sentence}", place(line))),
        );
        let normalized = kernels.get(key).expect("kernels holds each key of sources");
        found.paths.extend(
            compare_paths(text, normalized, &reading)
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
    end: usize,
    group: usize,
    nested: bool,
    holds: bool,
}

struct Reading<'t> {
    text: &'t str,
    tokens: &'t Tokens,
    invocations: Vec<Invocation>,
    attributes: Vec<(usize, usize, Option<String>)>,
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
        let ends = Lines::of(text);
        for group in std::iter::once(None).chain(groups) {
            let list = direct(tokens, group);
            for at in 0..list.len() {
                invocations.extend(invocation(text, &ends, &list, at));
                if let Some((line, group, paths)) = attribute(text, tokens, &list, at) {
                    held.insert(group);
                    let hash = list[at].1.range().start;
                    attributes.extend(paths.into_iter().map(|path| (line, hash, path)));
                }
                let body = macro_body(text, &list, at);
                if let Some(&last) = body.last()
                    && let Some(end) = end_line(&ends, &tokens.entries()[last])
                {
                    let (first, entry) = list[at];
                    invocations.push(Invocation {
                        name: "macro".to_owned(),
                        first,
                        line: entry.line(),
                        end,
                        group: last,
                        nested: false,
                        holds: false,
                    });
                }
                held.extend(body);
            }
        }
        held.extend(invocations.iter().map(|found| found.group));
        let entries = tokens.entries();
        let mut holding = vec![false; entries.len()];
        for found in &invocations {
            if let Some(parent) = entries[found.first].group() {
                holding[parent] = true;
            }
        }
        for index in (0..entries.len()).rev() {
            if holding[index]
                && let Some(parent) = entries[index].group()
            {
                holding[parent] = true;
            }
        }
        let mut under_held = vec![false; entries.len()];
        for index in 0..entries.len() {
            under_held[index] = entries[index]
                .group()
                .is_some_and(|parent| held.contains(&parent) || under_held[parent]);
        }
        for found in &mut invocations {
            found.nested = under_held[found.first];
            found.holds = holding[found.group];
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
            let Some(comma) = entries
                .iter()
                .rposition(|(_, entry)| is_sign(self.text, entry, ","))
                .filter(|&comma| {
                    entries[..comma]
                        .split(|(_, entry)| is_sign(self.text, entry, ","))
                        .all(|part| !part.is_empty())
                })
            else {
                continue;
            };
            if let [(_, entry)] = &entries[comma + 1..]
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
        let others = || {
            self.invocations
                .iter()
                .enumerate()
                .filter(move |&(other, _)| other != index)
                .map(|(_, found)| found)
        };
        if others().any(|found| found.line == site.line) {
            return Err(format!("another invocation stands on line {}", site.line));
        }
        if let Some(found) = others().find(|found| (found.line..=found.end).contains(&site.line)) {
            return Err(format!(
                "the invocation on lines {} to {} spans line {}",
                found.line, found.end, site.line
            ));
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

/// Whether `entry` is a segment that a macro path holds before `::`: a raw name, a name of
/// [`PATH_KEYWORDS`], or a name outside [`KEYWORDS`].
pub(super) fn is_segment(text: &str, entry: &Entry) -> bool {
    match word(text, entry) {
        Some((_, true)) => true,
        Some((name, false)) => PATH_KEYWORDS.contains(&name) || !KEYWORDS.contains(&name),
        None => false,
    }
}

/// `Lines::at` numbers lines from 1 as `Entry::line` does: each line feed belongs to the line it ends.
struct Lines(Vec<usize>);

impl Lines {
    fn of(text: &str) -> Self {
        Self(
            text.bytes()
                .enumerate()
                .filter(|&(_, byte)| byte == b'\n')
                .map(|(offset, _)| offset)
                .collect(),
        )
    }

    fn at(&self, offset: usize) -> usize {
        self.0.partition_point(|&feed| feed < offset) + 1
    }
}

fn end_line(lines: &Lines, group: &Entry) -> Option<usize> {
    match group.kind() {
        Kind::Group { close, .. } => Some(lines.at(*close)),
        _ => None,
    }
}

fn invocation(
    text: &str,
    lines: &Lines,
    list: &[(usize, &Entry)],
    at: usize,
) -> Option<Invocation> {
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
        return Some(Invocation {
            name: name.to_owned(),
            first: index,
            line: before.line(),
            end: end_line(lines, entry)?,
            group,
            nested: false,
            holds: false,
        });
    }
    if !raw && KEYWORDS.contains(&name) {
        return None;
    }
    let end = end_line(lines, after)?;
    let mut start = at - 1;
    while start >= 2 && sign(start - 1, "::") && is_segment(text, list[start - 2].1) {
        start -= 2;
    }
    if start >= 1 && sign(start - 1, "::") {
        start -= 1;
    }
    Some(Invocation {
        name: name.to_owned(),
        first: list[start].0,
        line: list[start].1.line(),
        end,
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
            .filter(|(_, entry)| is_group(entry, Some(Bracket::Brace)))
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
    let paths = meta(text, tokens, direct(tokens, Some(group)));
    Some((hash.line(), group, paths))
}

fn meta<'t>(text: &str, tokens: &'t Tokens, outer: Vec<(usize, &'t Entry)>) -> Vec<Option<String>> {
    let mut paths = Vec::new();
    let mut pending = vec![outer];
    while let Some(segment) = pending.pop() {
        match segment.as_slice() {
            [(_, name), rest @ ..] if matches!(word(text, name), Some(("path", _))) => {
                paths.push(path_text(text, rest));
            }
            [(_, name), (group, inner), ..]
                if matches!(word(text, name), Some(("cfg_attr", _)))
                    && is_group(inner, Some(Bracket::Parenthesis)) =>
            {
                let entries = direct(tokens, Some(*group));
                let mut parts = entries.split(|(_, entry)| is_sign(text, entry, ","));
                parts.next();
                pending.extend(parts.rev().map(<[_]>::to_vec));
            }
            _ => {}
        }
    }
    paths
}

fn path_text(text: &str, rest: &[(usize, &Entry)]) -> Option<String> {
    let [(_, equals), (_, literal), ..] = rest else {
        return None;
    };
    match literal.kind() {
        Kind::Literal {
            kind: LiteralKind::Str | LiteralKind::RawStr,
            content: Some(content),
        } if is_sign(text, equals, "=") => Some(text[content.clone()].to_owned()),
        _ => None,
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

/// `Places` maps each recorded path attribute's `#` byte offset in the original text to the number
/// of path attributes the include scan and the tokens read there.
type Places = BTreeMap<usize, (usize, usize)>;

fn compare_paths(raw: &str, normalized: &str, reading: &Reading<'_>) -> Vec<(usize, String)> {
    let mut counts: BTreeMap<(usize, Option<&str>), Places> = BTreeMap::new();
    for (line, hash, path) in &reading.attributes {
        let places = counts.entry((*line, path.as_deref())).or_default();
        places.entry(*hash).or_default().1 += 1;
    }
    let lines = Lines::of(normalized);
    let ahead = returns_ahead(raw);
    for found in INCLUDED.captures_iter(normalized) {
        let whole = found.get_match();
        let hash = whole.start() + whole.as_str().find('#').expect("INCLUDED holds `#`");
        let path = found.get(1).expect("INCLUDED has group 1").as_str();
        let line = lines.at(hash);
        let places = counts.entry((line, Some(path))).or_default();
        places.entry(hash + ahead[line - 1]).or_default().0 += 1;
    }
    counts
        .into_iter()
        .flat_map(|(key, places)| unshared(&places).into_iter().map(move |pair| (key, pair)))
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

/// `unshared` returns the count pairs that `compare_paths` reports. When only one reading holds an
/// attribute the other lacks, the one pair holds both readings' totals. When each reading holds one
/// the other lacks, each differing offset gives its own pair.
fn unshared(places: &Places) -> Vec<(usize, usize)> {
    let differing = places
        .values()
        .filter(|(by_scan, by_tokens)| by_scan != by_tokens);
    let lone_scan = differing
        .clone()
        .any(|(by_scan, by_tokens)| by_scan > by_tokens);
    let lone_tokens = differing
        .clone()
        .any(|(by_scan, by_tokens)| by_scan < by_tokens);
    if lone_scan == lone_tokens {
        return differing.copied().collect();
    }
    let sum = |sum: (usize, usize), pair: &(usize, usize)| (sum.0 + pair.0, sum.1 + pair.1);
    vec![places.values().fold((0, 0), sum)]
}

/// `returns_ahead` returns the count of preceding `\r` bytes for each line of `raw`. When every `\r`
/// starts a `\r\n` pair, the count equals the number of bytes removed before the line by CRLF
/// normalization.
fn returns_ahead(raw: &str) -> Vec<usize> {
    let mut returns = 0;
    let mut ahead = vec![returns];
    for byte in raw.bytes() {
        match byte {
            b'\n' => ahead.push(returns),
            b'\r' => returns += 1,
            _ => {}
        }
    }
    ahead
}

fn coverage(sources: &BTreeMap<String, String>, cases: &[(Text, Option<Value>)]) -> Vec<String> {
    let mut named: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for key in sources.keys() {
        named.entry(name(key)).or_default().push(key);
    }
    let mut refused = Vec::new();
    for (case, file) in cases {
        let key = match file {
            Some(Value::String(file)) => file.to_str().filter(|key| sources.contains_key(*key)),
            _ => None,
        };
        let Some(key) = key else {
            refused.push(match file {
                Some(file) => format!(
                    "the GenMC case {} names the kernel file {}, which is no source the token comparison reads",
                    case.repr(),
                    repr(file)
                ),
                None => format!(
                    "the GenMC case {} holds no kernel file, so the token comparison reads none of its sources",
                    case.repr()
                ),
            });
            continue;
        };
        let other = named[name(key)].iter().find(|other| **other != key);
        if let Some(other) = other {
            refused.push(format!(
                "the GenMC case {} names the kernel file {}, and the compared source {} has the same file name, by which the judge credits a failure",
                case.repr(),
                Text::from(key).repr(),
                Text::from(*other).repr()
            ));
        }
    }
    refused
}

#[cfg(test)]
#[path = "check_guard_tests.rs"]
mod tests;
