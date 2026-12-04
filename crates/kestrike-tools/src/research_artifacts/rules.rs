//! The scan checks path names as bytes and matches attributes against line text.
//!
//! [`findings`] compares a path's components and base name as bytes. A [`Finding`] holds the path as a
//! [`Text`], whose order is code point order with each byte that is no UTF-8 read as a surrogate.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::sync::LazyLock;

use regex::Regex;
use regex::bytes::Regex as BytesRegex;

use crate::classes::{SPACE, compiled, compiled_bytes};
use crate::text::{Text, strip_str};

/// Each row is the kind of file a profiler writes and the expression its whole base name matches. Each
/// wildcard is `(?-u:.)`, which takes one byte other than a line feed, so a byte that is no UTF-8 counts
/// as one character.
const PROFILE_OUTPUT: [(&str, &str); 9] = [
    ("perf data", r"perf\.data(?:\.old)?"),
    ("a flame graph", r"(?-u:.)*flamegraph\.svg"),
    ("folded stacks", r"(?-u:.)*\.folded"),
    ("Callgrind output", r"callgrind\.out(?:\.(?-u:.)*)?"),
    ("Cachegrind output", r"cachegrind\.out(?:\.(?-u:.)*)?"),
    ("Massif output", r"massif\.out(?:\.(?-u:.)*)?"),
    ("DHAT output", r"dhat-heap\.json|dhat\.out(?:\.(?-u:.)*)?"),
    ("a heaptrack record", r"heaptrack\.(?-u:.)*\.(?:gz|zst)"),
    ("an LLVM profile", r"(?-u:.)*\.(?:profraw|profdata)"),
];

static PROFILES: LazyLock<Vec<(&str, BytesRegex)>> = LazyLock::new(|| {
    PROFILE_OUTPUT
        .iter()
        .map(|&(kind, expression)| (kind, compiled_bytes(&format!(r"\A(?:{expression})\z"))))
        .collect()
});

static BENCH_ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A{SPACE}*#{SPACE}*\[{SPACE}*bench{SPACE}*\]")));

static FEATURE_ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A{SPACE}*#{SPACE}*!{SPACE}*\[{SPACE}*feature{SPACE}*\(([^)]*)\)"
    ))
});

const BENCHES: &[u8] = b"benches";
const BENCH_COMPONENTS: [&str; 2] = ["bench", "benchmarks"];

/// One refusal. Findings order by class, then path, then detail.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub class: &'static str,
    pub path: Text,
    pub detail: String,
}

impl Finding {
    /// `line` is `refuses CLASS:PATH DETAIL` and a line feed, the path as [`Text::repr`] quotes it where
    /// [`Text::is_printable`] fails, so a path that holds a line feed starts no second line.
    pub fn line(&self) -> String {
        let shown = if self.path.is_printable() {
            self.path.to_string()
        } else {
            self.path.repr()
        };
        format!("refuses {}:{shown} {}\n", self.class, self.detail)
    }
}

/// `tree_paths` returns the path of each record of `git ls-tree -r -z` output: the bytes behind the
/// record's first tab, or no bytes where the record holds no tab. An empty record names no path.
pub fn tree_paths(listing: &[u8]) -> Vec<Vec<u8>> {
    listing
        .split(|&byte| byte == 0)
        .filter(|record| !record.is_empty())
        .map(
            |record| match record.iter().position(|&byte| byte == b'\t') {
                Some(tab) => record[tab + 1..].to_vec(),
                None => Vec::new(),
            },
        )
        .collect()
}

/// `attribute_lines` reads the output of `git grep -z -n` over the tree `head`, one record a
/// `<head>:<path>`, a NUL, the line's number, a NUL, the line and a line feed, and returns for each path
/// that ends in `.rs` the detail of its first record whose line, decoded with each invalid sequence
/// replaced by U+FFFD, opens with a bench attribute or with a `feature` attribute whose list holds
/// `test`. The path is the record's bytes from the length of `head` and a colon up to the first NUL.
///
/// # Errors
///
/// A record that lacks either NUL or the line feed behind them, or whose counted line's number is no
/// run of ASCII digits behind an optional `-` that fits `i64`, returns the offset of the record's first
/// byte. Git writes a line's number with `%d` of an `int`, so a line past `i32::MAX` takes the `-`.
pub fn attribute_lines(records: &[u8], head: &str) -> Result<HashMap<Vec<u8>, String>, usize> {
    let find = |byte: u8, from: usize| {
        records[from..]
            .iter()
            .position(|&b| b == byte)
            .map(|at| from + at)
    };
    let mut found = HashMap::new();
    let mut at = 0;
    while at < records.len() {
        let start = at;
        let name_end = find(0, at).ok_or(start)?;
        let number_end = find(0, name_end + 1).ok_or(start)?;
        let line_end = find(b'\n', number_end + 1).ok_or(start)?;
        let path = records
            .get(at + head.len() + 1..name_end)
            .unwrap_or_default();
        at = line_end + 1;
        if !path.ends_with(b".rs") || found.contains_key(path) {
            continue;
        }
        let line = String::from_utf8_lossy(&records[number_end + 1..line_end]);
        let Some(attribute) = attribute(&line) else {
            continue;
        };
        let digits = &records[name_end + 1..number_end];
        let number = std::str::from_utf8(digits)
            .ok()
            .filter(|text| {
                let unsigned = text.strip_prefix('-').unwrap_or(text);
                !unsigned.is_empty() && unsigned.bytes().all(|byte| byte.is_ascii_digit())
            })
            .and_then(|text| text.parse::<i64>().ok())
            .ok_or(start)?;
        found.insert(path.to_vec(), format!("line {number} holds {attribute}"));
    }
    Ok(found)
}

/// `attribute` names the attribute `line` opens with: a bench attribute, or a `feature` attribute whose
/// list, split at `,` with each item stripped, holds `test`.
fn attribute(line: &str) -> Option<&'static str> {
    if BENCH_ATTRIBUTE.is_match(line) {
        Some("#[bench]")
    } else if FEATURE_ATTRIBUTE
        .captures(line)
        .is_some_and(|list| list[1].split(',').any(|item| strip_str(item) == "test"))
    {
        Some("#![feature(test)]")
    } else {
        None
    }
}

/// `findings` judges each path of `paths`, split at `/` into its directories and its base name, and
/// returns the refusals sorted: `benches-path` where a directory is `benches`; `bench-path` for `bench`,
/// then `benchmarks`, where any component of the path equals that name; `bench-line` with the detail
/// `marked` holds for the path; and `profile-output` for each row of [`PROFILE_OUTPUT`] that matches the
/// whole base name.
pub fn findings(paths: &[Vec<u8>], marked: &HashMap<Vec<u8>, String>) -> Vec<Finding> {
    let mut found = Vec::new();
    for path in paths {
        let mut refuse = |class, detail: String| {
            found.push(Finding {
                class,
                path: Text::from_os(OsStr::from_bytes(path)),
                detail,
            });
        };
        let mut components = path.rsplit(|&byte| byte == b'/');
        let base = components
            .next()
            .expect("a split yields at least one component");
        let directories = components;
        if directories.clone().any(|directory| directory == BENCHES) {
            refuse("benches-path", "lies under a benches directory".to_owned());
        }
        for name in BENCH_COMPONENTS {
            let name_bytes = name.as_bytes();
            if base == name_bytes || directories.clone().any(|directory| directory == name_bytes) {
                refuse("bench-path", format!("has a component named {name}"));
            }
        }
        if let Some(detail) = marked.get(path) {
            refuse("bench-line", detail.clone());
        }
        for (kind, pattern) in PROFILES.iter() {
            if pattern.is_match(base) {
                refuse("profile-output", format!("is named as {kind}"));
            }
        }
    }
    found.sort();
    found
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
