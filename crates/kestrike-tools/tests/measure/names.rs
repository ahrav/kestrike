//! `bound` returns the names it treats as possible path roots in a sealed file: the types, traits
//! and modules the file declares, the names its top-level `use` declarations bring in, and its type
//! parameters. `bound` refuses a `use` tree whose root is outside `USE_ROOTS` and a glob import.

use std::ops::Range;

use kestrike_tools::rust_tokens::{Bracket, Entry, Kind};

use super::above;

pub(crate) const USE_ROOTS: [&str; 4] = ["std", "self", "super", "crate"];

#[rustfmt::skip]
pub(crate) const ROOTS: [&str; 65] = [
    "std", "self", "super", "Self", "crate",
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
    "f32", "f64", "bool", "char", "str",
    "Option", "Some", "None", "Result", "Ok", "Err", "Vec", "String", "Box",
    "AsMut", "AsRef", "AsyncFn", "AsyncFnMut", "AsyncFnOnce", "Clone", "Copy", "Default",
    "DoubleEndedIterator", "Drop", "Eq", "ExactSizeIterator", "Extend", "Fn", "FnMut", "FnOnce",
    "From", "FromIterator", "Future", "Into", "IntoFuture", "IntoIterator", "Iterator", "Ord",
    "PartialEq", "PartialOrd", "Send", "Sized", "Sync", "ToOwned", "ToString", "TryFrom", "TryInto",
    "Unpin",
];

#[rustfmt::skip]
const ITEMS: [&str; 9] = ["struct", "enum", "union", "trait", "type", "fn", "const", "static", "mod"];

const TYPES: [&str; 6] = ["struct", "enum", "union", "trait", "type", "mod"];

pub(crate) type Bound = (Vec<String>, Vec<Range<usize>>, Vec<(String, Range<usize>)>);

#[rustfmt::skip]
pub(crate) fn bound(text: &str, entries: &[Entry], called: &[&str]) -> Result<Bound, String> {
    let written = |index: usize| match entries.get(index).map(Entry::kind) {
        Some(Kind::Ident { .. } | Kind::Punct) => &text[entries[index].range()],
        _ => "",
    };
    let word = |index: usize| written(index).trim_start_matches("r#");
    let ident = |index: usize| matches!(entries.get(index).map(Entry::kind), Some(Kind::Ident { .. }));
    let name = |index: usize| ident(index) && !super::KEYWORDS.contains(&written(index));
    let before = |index: usize| index.checked_sub(1).map_or("", written);
    let top = |at: usize| entries[at].group().is_none();
    let tops = above::top_level(entries);
    let ends = |at: usize| word(at) == ";" || matches!(entries[at].kind(), Kind::Group { bracket: Bracket::Brace, .. });
    let conditional = |at: usize| above::inside(entries, at).iter().any(|entry| above::spelled(text, entry) == "cfg");
    let gated = |at: usize| {
        let ahead = &tops[..tops.partition_point(|top| *top < at)];
        ahead.iter().rev().take_while(|prior| !ends(**prior)).any(|prior| conditional(*prior))
    };
    let mut names: Vec<String> = (0..entries.len())
        .filter(|&at| TYPES.contains(&written(at)) && ident(at) && name(at + 1) && top(at) && !gated(at))
        .map(|at| word(at + 1).to_owned())
        .collect();
    let declared = names.len();
    let (mut uses, mut parameters) = (Vec::new(), Vec::new());
    for (at, entry) in entries.iter().enumerate() {
        let generic = word(at) == "<"
            && (before(at) == "impl" || at >= 2 && ident(at - 1) && ITEMS.contains(&written(at - 2)));
        let item_end = || (at + 1..entries.len())
            .filter(|&next| entries[next].group() == entry.group())
            .find(|&next| word(next) == ";" || matches!(entries[next].kind(), Kind::Group { bracket: Bracket::Brace, .. }))
            .map_or(text.len(), |close| entries[close].range().end);
        let mut depth = usize::from(generic);
        for (next, sibling) in entries.iter().enumerate().skip(at + 1) {
            if depth == 0 {
                break;
            }
            if sibling.group() != entry.group() {
                continue;
            }
            depth = match word(next) {
                "<" => depth + 1,
                ">" => depth - 1,
                _ => depth,
            };
            if depth == 1 && ident(next) && written(next) != "const" && matches!(before(next), "<" | ",") {
                parameters.push((word(next).to_owned(), entry.range().start..item_end()));
            }
        }
        if !above::declares(text, entries, at) {
            continue;
        }
        let end = (at + 1..entries.len())
            .find(|&end| word(end) == ";" && entries[end].group() == entry.group())
            .ok_or(format!("line {}: the use ends at no semicolon", entry.line()))?;
        uses.push(at..end);
        let counted = top(at) && !gated(at);
        let mut first = "";
        for leaf in at + 1..end {
            let line = entries[leaf].line();
            if word(leaf) == "*" {
                return Err(format!("line {line} imports a glob"));
            }
            if word(leaf) == "::" && matches!(before(leaf), "use" | "," | "") {
                first = "";
            }
            if !ident(leaf) || written(leaf) == "as" {
                continue;
            }
            let mut group = entries[leaf].group().filter(|group| *group > at);
            let mut root = before(leaf) == "use" || matches!(before(leaf), "," | "") && group.is_some();
            while let Some(outer) = group.filter(|_| root) {
                root = before(outer) != "::";
                group = entries[outer].group().filter(|group| *group > at);
            }
            let own = names[..declared].iter().any(|name| name == word(leaf));
            if root && !own && !USE_ROOTS.contains(&word(leaf)) {
                return Err(format!("line {line} names {}", word(leaf)));
            }
            if root {
                first = word(leaf);
            }
            if !matches!(word(leaf + 1), "," | ";" | "") && entries[leaf + 1].group() == entries[leaf].group() {
                continue;
            }
            let name = match (word(leaf), entries[leaf].group().filter(|group| *group >= 2)) {
                ("self", Some(group)) if before(group) == "::" => word(group - 2),
                (name, _) => name,
            };
            if called.contains(&name) && before(leaf) == "as" {
                return Err(format!("line {line} binds {name} as an alias"));
            }
            if called.contains(&name) && first != "std" {
                return Err(format!("line {line} imports {name} from outside std"));
            }
            if counted {
                names.push(name.to_owned());
            }
        }
    }
    Ok((names, uses, parameters))
}
