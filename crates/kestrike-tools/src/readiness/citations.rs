//! This module checks the production source paths that a runbook or the README cites against the
//! tracked files of one [`Sources`]. Each offset counts bytes from the start of its source text, and a
//! line number counts the parts [`lines`](super::scan::lines) gives. On first use, each `LazyLock`
//! compiles its pattern with the `regex` crate, whose searches take time linear in the text searched.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

use super::decode::{unescape, unquote};
use crate::classes;
use crate::hit_gate::Refusal;
use crate::measurement_frame::{Sources, parent_gates, test_code, tracked};
use crate::paths;
use crate::text::Text;

macro_rules! unit {
    () => {
        r"(?:\]\((?:[^()\n]|\([^()\n]*\))*\)|\]\[[^\]\n]*\]|[^A-Za-z0-9\s\x1c-\x1f<.])"
    };
}

static TAG: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r#"<!--.*?-->|<(?:[^<>"'\n]|"[^"\n]*"|'[^'\n]*')*>"#));
static EXTENSION: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(concat!(
        r"\.",
        unit!(),
        r"*(?:r",
        unit!(),
        r"*s|p",
        unit!(),
        r"*y|(?:[rp]",
        unit!(),
        r"*)?\][(\[])"
    ))
});
static SPELLED: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"(\\[!-/:-@\[-`{-~])|&#?[0-9A-Za-z]+;"));

/// `urlsplit` returns `None` if `target` has a scheme or a host, and otherwise its path. It strips
/// leading U+0000 to U+0020 and then removes every tab, line feed and carriage return. A scheme is the
/// prefix before the first `:` if it starts with an ASCII letter and contains only ASCII letters,
/// digits, `+`, `-` and `.`. After a leading `//`, the host ends at the first `/`, `?` or `#`. The
/// path ends at the first `?` or `#`, whichever comes earlier.
fn urlsplit(target: &str) -> Option<String> {
    let url: String = target
        .trim_start_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    if let Some(colon) = url.find(':')
        && url.starts_with(|c: char| c.is_ascii_alphabetic())
        && url[..colon]
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte))
    {
        return None;
    }
    let mut rest = url.as_str();
    if let Some(after) = rest.strip_prefix("//") {
        let host = after.find(['/', '?', '#']).unwrap_or(after.len());
        if host > 0 {
            return None;
        }
        rest = after;
    }
    let rest = rest.split_once('#').map_or(rest, |(path, _)| path);
    Some(
        rest.split_once('?')
            .map_or(rest, |(path, _)| path)
            .to_owned(),
    )
}

/// `spelled` processes escapes from left to right. A backslash ahead of one ASCII punctuation
/// character consumes both and emits the punctuation; a character reference emits what [`unescape`]
/// decodes it to. `spelled` resumes the scan after the input it consumed.
fn spelled(target: &str) -> Result<Cow<'_, str>, Refusal> {
    if !target.contains(['\\', '&']) {
        return Ok(Cow::Borrowed(target));
    }
    let (mut read, mut from) = (String::with_capacity(target.len()), 0);
    for found in SPELLED.captures_iter(target) {
        let whole = found.get(0).expect("a match has its whole text");
        read.push_str(&target[from..whole.start()]);
        if found.get(1).is_some() {
            read.push_str(&whole.as_str()[1..]);
        } else {
            read.push_str(&unescape(whole.as_str())?);
        }
        from = whole.end();
    }
    read.push_str(&target[from..]);
    Ok(Cow::Owned(read))
}

/// `linked_source` resolves a local link to a `.rs` or `.py` file against `folder`, the directory
/// that holds the document. It applies [`spelled`] to `target`, then calls [`urlsplit`]. It returns
/// `Ok(None)` for a destination with a scheme or a host, or when the path decoded by [`unquote`] lacks
/// a `.rs` or `.py` suffix. Otherwise it joins the path to `folder` and normalizes the result, which
/// can be root-relative or point outside the repository.
///
/// # Errors
///
/// `linked_source` propagates errors from [`unescape`].
pub fn linked_source(target: &str, folder: &str) -> Result<Option<String>, Refusal> {
    let Some(path) = urlsplit(&spelled(target)?) else {
        return Ok(None);
    };
    let path = unquote(&path);
    if !(path.ends_with(".rs") || path.ends_with(".py")) {
        return Ok(None);
    }
    let joined = paths::normalize(paths::joined(folder, &path).as_bytes());
    Ok(Some(
        String::from_utf8(joined).expect("a normalized UTF-8 path is UTF-8"),
    ))
}

pub fn named(text: &str) -> bool {
    EXTENSION.is_match(text) || text.contains('<') && EXTENSION.is_match(&TAG.replace_all(text, ""))
}

/// `source_files` maps the name of each tracked file that ends in `.rs` or `.py` to its sorted
/// repository paths. [`tracked`] reads the listing once per `Sources` instance.
///
/// # Errors
///
/// `source_files` propagates errors from [`tracked`].
pub fn source_files(sources: &mut Sources) -> Result<BTreeMap<Text, Vec<Text>>, Refusal> {
    let (rust, python, slash) = (Text::from(".rs"), Text::from(".py"), Text::from("/"));
    let mut found: BTreeMap<Text, Vec<Text>> = BTreeMap::new();
    for (folder, names) in tracked(sources)?.iter() {
        for name in names {
            if !(name.ends_with(&rust) || name.ends_with(&python)) {
                continue;
            }
            let path = if folder.is_empty() {
                name.clone()
            } else {
                Text::join("", [folder, &slash, name])
            };
            found.entry(name.clone()).or_default().push(path);
        }
    }
    for paths in found.values_mut() {
        paths.sort();
    }
    Ok(found)
}

/// `components` returns the POSIX root first for absolute paths: `//` for exactly two leading slashes,
/// `/` for one or three or more. It then returns each nonempty name other than `.` in path order.
fn components(path: &Text) -> Vec<Text> {
    let root = paths::root(path.as_bytes());
    let mut parts = Vec::new();
    if !root.is_empty() {
        parts.push(Text::from(root));
    }
    let mut rest = path.clone();
    while !rest.is_empty() {
        let (name, after) = rest.partition(b'/');
        if !name.is_empty() && name != "." {
            parts.push(name);
        }
        rest = after;
    }
    parts
}

/// `production` returns `true` when both conditions hold: [`test_code`] returns `false` for the
/// components of `path`, and if `path` ends in `.rs`, [`parent_gates`] returns `false` at the root of
/// `sources` joined with `path`.
///
/// # Errors
///
/// `production` propagates errors from [`test_code`] and [`parent_gates`]. It also returns a fault if
/// [`test_code`] returns `false`, `path` ends in `.rs`, and `path.to_os()` returns `None`.
pub fn production(path: &Text, sources: &mut Sources) -> Result<bool, Refusal> {
    if test_code(&components(path))? {
        return Ok(false);
    }
    if !path.ends_with(&Text::from(".rs")) {
        return Ok(true);
    }
    let Some(name) = path.to_os() else {
        return Err(Refusal::fault(Text::from(
            "a source path holds a surrogate that no file name encodes",
        )));
    };
    let target = sources.root().join(name);
    Ok(!parent_gates(sources, &target)?)
}

const ANY: &str = r"(?-u:[^\n])+";

/// `fits` returns paths in `listed` that match `tail` in full, with one or more leading directories
/// where `led` holds. A component `...` matches one or more bytes other than a line feed; every other
/// component matches literally. `fits` filters paths by minimum byte length before compiling the
/// pattern and returns early if no candidate remains.
fn fits(listed: &[Text], tail: &[&str], led: bool) -> Vec<Text> {
    let fewest = tail
        .iter()
        .map(|part| if *part == "..." { 1 } else { part.len() })
        .sum::<usize>()
        + tail.len().saturating_sub(1)
        + if led { 2 } else { 0 };
    let candidates: Vec<&Text> = listed
        .iter()
        .filter(|path| path.as_bytes().len() >= fewest)
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let shape: Vec<String> = tail
        .iter()
        .map(|part| {
            if *part == "..." {
                ANY.to_owned()
            } else {
                regex::escape(part)
            }
        })
        .collect();
    let lead = if led {
        format!("(?:{ANY}/)")
    } else {
        String::new()
    };
    let shape = classes::compiled_bytes(&format!(r"\A(?:{lead}{})\z", shape.join("/")));
    candidates
        .into_iter()
        .filter(|path| shape.is_match(path.as_bytes()))
        .cloned()
        .collect()
}

/// `named_sources` returns the files of `listing` (from [`source_files`]) that the citation `cite`
/// names. It tries matches in order: the normalized path from the repository root; for two or more
/// remaining components, paths under `crates/` or `scripts/` that match those components as a suffix;
/// then the longest matching proper suffix with at least two components and a first component other
/// than `...`, matched from the root. A leading `...` combines the first two searches when at least two
/// components follow it. The exception is when exactly one component follows the leading `...`, in
/// which case `named_sources` returns an empty vector.
pub fn named_sources(cite: &str, listing: &BTreeMap<Text, Vec<Text>>) -> Vec<Text> {
    let normal = String::from_utf8(paths::normalize(cite.as_bytes()))
        .expect("a normalized UTF-8 path is UTF-8");
    let parts: Vec<&str> = normal.split('/').collect();
    let last = parts.last().copied().unwrap_or_default();
    let listed = listing
        .get(&Text::from(last))
        .map_or(&[][..], Vec::as_slice);
    let led = parts[0] == "...";
    let rest = &parts[usize::from(led)..];
    if led && rest.len() == 1 {
        return Vec::new();
    }
    let mut found = fits(listed, rest, false);
    if (led || found.is_empty()) && rest.len() > 1 {
        let (crates, scripts) = (Text::from("crates/"), Text::from("scripts/"));
        let mut all: BTreeSet<Text> = found.into_iter().collect();
        all.extend(
            fits(listed, rest, true)
                .into_iter()
                .filter(|path| path.starts_with(&crates) || path.starts_with(&scripts)),
        );
        found = all.into_iter().collect();
    }
    if !found.is_empty() {
        return found;
    }
    (1..rest.len().saturating_sub(1))
        .filter(|&at| rest[at] != "...")
        .map(|at| fits(listed, &rest[at..], false))
        .find(|tails| !tails.is_empty())
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "citations_tests.rs"]
mod tests;
