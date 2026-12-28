//! The scan checks path names as bytes and matches attributes against line text.
//!
//! [`findings`] compares a path's components and base name as bytes. A [`Finding`] holds the path as a
//! [`Text`], whose order is code point order with each byte that is no UTF-8 read as a surrogate.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::sync::LazyLock;

use regex::Regex;
use regex::bytes::Regex as BytesRegex;

use super::admissions::{Admission, Build, covers};
use super::manifests::Manifest;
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

/// The one profiler's output a tree may hold: the profile that guides the release build on AArch64. An
/// admission whose path is this one admits the file where its bytes are those [`RECORD`] states.
pub const PROFILE: &str = "crates/kestrike/profile/aarch64.profdata";

/// The record beside [`PROFILE`]: a JSON object whose member `sha256` holds the SHA-256 of the profile's
/// bytes as 64 lowercase hexadecimal digits.
pub const RECORD: &str = "crates/kestrike/profile/aarch64.json";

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
        format!(
            "refuses {}:{} {}\n",
            self.class,
            shown(&self.path),
            self.detail
        )
    }
}

/// `shown` is the form of a path, a name, a crate, a table or the work tree's top in a line: [`Text::repr`]
/// where [`Text::is_printable`] fails, so no such value starts a second line.
pub fn shown(text: &Text) -> String {
    if text.is_printable() {
        text.to_string()
    } else {
        text.repr()
    }
}

/// One record of `git ls-tree -r -z -l`.
pub struct Entry {
    /// The bytes behind the record's first tab, or no bytes where the record holds no tab.
    pub path: Vec<u8>,
    /// The record opens with `100`, the mode of a regular file.
    pub regular: bool,
    /// `id` holds the third space-separated field ahead of the first tab when present.
    pub id: Option<Vec<u8>>,
    /// The fourth field ahead of the tab where it is a run of ASCII digits that fits `u64`: Git
    /// writes `-` for a submodule and `BAD` for a blob its object store lacks.
    pub size: Option<u64>,
}

/// `tree_entries` returns one [`Entry`] per nonempty NUL-delimited record in `listing`, and treats
/// runs of ASCII spaces ahead of the first tab as field separators.
pub fn tree_entries(listing: &[u8]) -> Vec<Entry> {
    listing
        .split(|&byte| byte == 0)
        .filter(|record| !record.is_empty())
        .map(|record| {
            let (head, path) = match record.iter().position(|&byte| byte == b'\t') {
                Some(tab) => (&record[..tab], record[tab + 1..].to_vec()),
                None => (record, Vec::new()),
            };
            let mut fields = head
                .split(|&byte| byte == b' ')
                .filter(|field| !field.is_empty());
            let id = fields.nth(2).map(<[u8]>::to_vec);
            let size = fields
                .next()
                .filter(|size| size.iter().all(u8::is_ascii_digit))
                .and_then(|size| std::str::from_utf8(size).ok()?.parse().ok());
            Entry {
                path,
                regular: head.starts_with(b"100"),
                id,
                size,
            }
        })
        .collect()
}

/// `marked_lines` reads the output of `git grep -z -n` over the tree `head`, one record a
/// `<head>:<path>`, a NUL, the line's number, a NUL, the line and a line feed, and returns a [`Mark`]
/// for each path that ends in `.rs` and has a record whose line, decoded with each invalid sequence
/// replaced by U+FFFD, opens with a bench attribute or with a `feature` attribute whose list holds
/// `test`. The path is the record's bytes from the length of `head` and a colon up to the first NUL.
///
/// # Errors
///
/// A record that lacks either NUL or the line feed behind them, or whose counted line's number is no
/// run of ASCII digits behind an optional `-` that fits `i64`, returns the offset of the record's first
/// byte. Git writes a line's number with `%d` of an `int`, so a line past `i32::MAX` takes the `-`.
pub fn marked_lines(records: &[u8], head: &str) -> Result<HashMap<Vec<u8>, Mark>, usize> {
    let find = |byte: u8, from: usize| {
        records[from..]
            .iter()
            .position(|&b| b == byte)
            .map(|at| from + at)
    };
    let mut found: HashMap<Vec<u8>, Mark> = HashMap::new();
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
        let counted = found.get(path).map(|mark| mark.credited);
        if !path.ends_with(b".rs") || counted == Some(true) {
            continue;
        }
        let bytes = &records[number_end + 1..line_end];
        let line = String::from_utf8_lossy(bytes);
        let Some(attribute) = attribute(&line) else {
            continue;
        };
        let credited = credits(bytes);
        if counted.is_some() && !credited {
            continue;
        }
        let digits = &records[name_end + 1..number_end];
        let number = std::str::from_utf8(digits)
            .ok()
            .filter(|text| {
                let unsigned = text.strip_prefix('-').unwrap_or(text);
                !unsigned.is_empty() && unsigned.bytes().all(|byte| byte.is_ascii_digit())
            })
            .and_then(|text| text.parse::<i64>().ok())
            .ok_or(start)?;
        found
            .entry(path.to_vec())
            .and_modify(|mark| mark.credited = true)
            .or_insert_with(|| Mark {
                detail: format!("line {number} holds {attribute}"),
                credited,
            });
    }
    Ok(found)
}

/// What [`marked_lines`] reads of one path's records of `git grep`.
pub struct Mark {
    /// The detail of the path's first attribute line.
    pub detail: String,
    /// The path has an attribute line for which [`credits`] holds.
    pub credited: bool,
}

/// `credits` holds where the bytes of `line` ahead of its first `#` are ASCII white space (space, tab,
/// line feed, vertical tab, form feed or carriage return, which `[[:space:]]` holds under every
/// locale) and each byte from the line's start through the first `bench` or `feature` behind that `#`
/// is ASCII, which every ASCII-compatible locale reads as the same characters.
fn credits(line: &[u8]) -> bool {
    let Some(hash) = line.iter().position(|&byte| byte == b'#') else {
        return false;
    };
    let keyword = (hash..line.len()).find_map(|at| {
        [&b"bench"[..], b"feature"]
            .iter()
            .find(|word| line[at..].starts_with(word))
            .map(|word| at + word.len())
    });
    line[..hash]
        .iter()
        .all(|byte| b" \t\n\x0b\x0c\r".contains(byte))
        && keyword.is_some_and(|end| line[..end].is_ascii())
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

/// `findings` returns the refusals of the tree sorted: those of [`targets`], of [`paths`] for each
/// entry, of [`harness_crates`] and of [`stale`]. [`paths`] reads the builds [`targets`] returns, and
/// [`harness_crates`] and [`stale`] read the indexes in `used` that [`targets`] and [`paths`] add.
/// `admitted` holds each admission once, as [`super::admissions::admissions`] returns it, so an index
/// stands for one admission, and `manifests` holds each path once, so each [`Build`] stands for one
/// manifest. When `admitted` is nonempty, `paths` treats every entry sharing a regular entry's path as
/// regular; when it is empty, `paths` receives each entry's own `regular` flag. `sealed` is `true`
/// where the tree's blob at [`PROFILE`] holds the bytes the tree's [`RECORD`] states.
pub fn findings(
    entries: &[Entry],
    marked: &HashMap<Vec<u8>, Mark>,
    admitted: &[Admission],
    manifests: &[(Text, Manifest)],
    sealed: bool,
) -> Vec<Finding> {
    let mut used = HashSet::new();
    let (mut found, builds) = targets(manifests, admitted, &mut used);
    let regular: HashSet<&[u8]> = entries
        .iter()
        .filter(|entry| entry.regular && !admitted.is_empty())
        .map(|entry| entry.path.as_slice())
        .collect();
    for entry in entries {
        let path = entry.path.as_slice();
        let file = entry.regular || regular.contains(path);
        let sealed = sealed && file && path == PROFILE.as_bytes();
        found.extend(paths(
            path, file, marked, admitted, &builds, &mut used, sealed,
        ));
    }
    found.extend(harness_crates(manifests, admitted, &used));
    found.extend(stale(admitted, &used));
    found.sort();
    found
}

/// `targets` gives `bench-target` for each target of `manifests` lacking an [`Admission::Target`]
/// with the same manifest and name, with the target's name or `(unnamed)`, adds the index of the
/// first matching admission to `used`, and returns each manifest's [`Build`].
fn targets(
    manifests: &[(Text, Manifest)],
    admitted: &[Admission],
    used: &mut HashSet<usize>,
) -> (Vec<Finding>, HashMap<Text, Build>) {
    let mut found = Vec::new();
    let mut builds = HashMap::new();
    for (manifest, read) in manifests {
        let mut declared = HashMap::new();
        for (name, source) in &read.targets {
            let name = name.clone().map(Text::from);
            declared.insert(name.clone(), source.clone().map(Text::from));
            let entry = name.as_ref().and_then(|name| {
                admitted.iter().position(|admission| {
                    matches!(admission, Admission::Target { manifest: home, name: own }
                        if home == manifest && own == name)
                })
            });
            match entry {
                Some(at) => {
                    used.insert(at);
                }
                None => found.push(Finding {
                    class: "bench-target",
                    path: manifest.clone(),
                    detail: name.map_or_else(|| "(unnamed)".to_owned(), |name| shown(&name)),
                }),
            }
        }
        let finds = read.finds;
        builds.insert(manifest.clone(), Build { declared, finds });
    }
    (found, builds)
}

/// `paths` splits `path` at `/` into its directories and its base name. It gives `benches-path` where a
/// directory is `benches`; `bench-path` for `bench`, then `benchmarks`, where any component of the
/// path equals that name; and `bench-line` with the detail of the path's [`Mark`]. Where one of these
/// three refuses a path whose `file` is `true` and an admission [`covers`] it, `paths` suppresses all
/// three; it adds each covering admission's index to `used` where the path has a `benches-path` or
/// `bench-path` refusal or a [`Mark`] with `credited`. It also gives `profile-output` for each row of
/// [`PROFILE_OUTPUT`] that matches the whole base name, even when an admission covers the file. The
/// one exception is a path for which `sealed` is `true`, which its caller gives for [`PROFILE`] alone
/// and only with the bytes [`RECORD`] states: an [`Admission::Path`] of exactly that path clears the
/// file's `profile-output` refusal, and `paths` adds its index to `used`.
fn paths(
    path: &[u8],
    file: bool,
    marked: &HashMap<Vec<u8>, Mark>,
    admitted: &[Admission],
    builds: &HashMap<Text, Build>,
    used: &mut HashSet<usize>,
    sealed: bool,
) -> Vec<Finding> {
    let mut components = path.rsplit(|&byte| byte == b'/');
    let base = components
        .next()
        .expect("a split yields at least one component");
    let directories = components;
    let mut refused = Vec::new();
    if directories.clone().any(|directory| directory == BENCHES) {
        refused.push(("benches-path", "lies under a benches directory".to_owned()));
    }
    for name in BENCH_COMPONENTS {
        let name_bytes = name.as_bytes();
        if base == name_bytes || directories.clone().any(|directory| directory == name_bytes) {
            refused.push(("bench-path", format!("has a component named {name}")));
        }
    }
    let named = !refused.is_empty();
    let mark = marked.get(path);
    if let Some(mark) = mark {
        refused.push(("bench-line", mark.detail.clone()));
    }
    let mut profiles: Vec<&str> = PROFILES
        .iter()
        .filter(|(_, pattern)| pattern.is_match(base))
        .map(|&(kind, _)| kind)
        .collect();
    let own = admitted.iter().position(
        |admission| matches!(admission, Admission::Path(admitted) if admitted.as_bytes() == path),
    );
    if let (true, Some(at)) = (sealed, own) {
        used.insert(at);
        profiles.clear();
    }
    if refused.is_empty() && profiles.is_empty() {
        return Vec::new();
    }
    let path_text = Text::from_os(OsStr::from_bytes(path));
    if !refused.is_empty() && file {
        let credit = named || mark.is_some_and(|mark| mark.credited);
        let mut covered = false;
        for (at, admission) in admitted.iter().enumerate() {
            if covers(admission, &path_text, builds) {
                covered = true;
                if credit {
                    used.insert(at);
                }
            }
        }
        if covered {
            refused.clear();
        }
    }
    for kind in profiles {
        refused.push(("profile-output", format!("is named as {kind}")));
    }
    refused
        .into_iter()
        .map(|(class, detail)| Finding {
            class,
            path: path_text.clone(),
            detail,
        })
        .collect()
}

/// `harness_crates` gives `bench-crate` for a harness crate whose table starts with `workspace.` or
/// whose manifest has no target admission with an index in `used`.
fn harness_crates(
    manifests: &[(Text, Manifest)],
    admitted: &[Admission],
    used: &HashSet<usize>,
) -> Vec<Finding> {
    let homes: HashSet<&Text> = used
        .iter()
        .filter_map(|&at| match &admitted[at] {
            Admission::Target { manifest, .. } => Some(manifest),
            Admission::Path(_) => None,
        })
        .collect();
    let mut found = Vec::new();
    for (manifest, read) in manifests {
        for (name, table) in &read.crates {
            if !homes.contains(manifest) || table.starts_with("workspace.") {
                found.push(Finding {
                    class: "bench-crate",
                    path: manifest.clone(),
                    detail: format!(
                        "{} in {}",
                        shown(&Text::from(name.as_str())),
                        shown(&Text::from(table.as_str()))
                    ),
                });
            }
        }
    }
    found
}

/// `stale` gives `stale-admission` for each admission whose index `used` lacks.
fn stale(admitted: &[Admission], used: &HashSet<usize>) -> Vec<Finding> {
    admitted
        .iter()
        .enumerate()
        .filter(|(at, _)| !used.contains(at))
        .map(|(_, admission)| match admission {
            Admission::Target { manifest, name } => Finding {
                class: "stale-admission",
                path: manifest.clone(),
                detail: format!("{} admits no bench target and no path", shown(name)),
            },
            Admission::Path(path) => Finding {
                class: "stale-admission",
                path: path.clone(),
                detail: "admits no path the scan refuses".to_owned(),
            },
        })
        .collect()
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
