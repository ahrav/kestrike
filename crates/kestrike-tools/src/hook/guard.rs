//! The chaos record guard: the entries of a tip's chaos tree, the records pushed commits add or change, and
//! the read of each record for what may be an AWS account number and of each new record for a value of the
//! host that made it.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::compiled;
use crate::environ::Environ;
use crate::json::{Value, parse_members};
use crate::text::Text;

use super::reads::{Probe, Reads, blob_bytes, git};
use super::{Failure, argument, form, short, shown};

/// The directories that hold chaos records.
pub(super) const RECORD_DIRS: [&str; 4] = [
    "chaos/receipts",
    "chaos/runs",
    "chaos/tests/receipts",
    "chaos/tests/runs",
];

/// `record_pathspecs` names each record directory from the top level.
pub(super) fn record_pathspecs() -> impl Iterator<Item = OsString> {
    RECORD_DIRS
        .iter()
        .map(|dir| OsString::from(format!(":(top){dir}")))
}

const CHAOS_TREES: [&str; 6] = [
    "chaos",
    "chaos/tests",
    RECORD_DIRS[0],
    RECORD_DIRS[1],
    RECORD_DIRS[2],
    RECORD_DIRS[3],
];

/// A receipt, any `.json` path under a receipts directory, or a run record, `run.json` of a run directory.
/// The whole path must match, and `.` matches a line feed too.
pub(super) static CHAOS_RECORD: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"(?s)\A(?:chaos/(?:tests/)?receipts/.+\.json|chaos/(?:tests/)?runs/[^/]+/run\.json)\z",
    )
});

const REGULAR: [&str; 2] = ["100644", "100755"];
const LINKS_OR_SUBMODULES: [&str; 2] = ["120000", "160000"];

/// A chaos record: the commit that names it, its path, and the id of its blob.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub commit: Text,
    pub path: String,
    pub oid: String,
}

/// `tip_records` returns the failures of the chaos tree at `commit` and the records it holds. An entry
/// that is a link or a submodule, a chaos tree that is no directory, and a record path that is no regular
/// file each fail, so the records read are the ones the tree itself holds.
pub(super) fn tip_records(
    reads: Reads<'_>,
    commit: &Text,
) -> Result<(Vec<String>, Vec<Record>), Failure> {
    let mut args = vec![
        OsString::from("ls-tree"),
        "-r".into(),
        "-t".into(),
        "-z".into(),
        "--full-tree".into(),
    ];
    args.extend([argument(commit), "--".into(), "chaos".into()]);
    let listed = git(reads, &args)?;
    let (mut failures, mut records) = (Vec::new(), Vec::new());
    for entry in listed.split('\0').filter(|entry| !entry.is_empty()) {
        let parsed = entry.split_once('\t').and_then(|(meta, path)| {
            let fields: Vec<&str> = crate::text::words(meta).collect();
            match fields.as_slice() {
                [mode, kind, oid] => Some((*mode, *kind, *oid, path)),
                _ => None,
            }
        });
        let (mode, kind, oid, path) = parsed.ok_or_else(|| form("ls-tree", commit, entry))?;
        let at = format!("{} at {}", shown(path), short(commit));
        if LINKS_OR_SUBMODULES.contains(&mode) {
            failures.push(format!("{at} is a link or a submodule"));
        } else if CHAOS_TREES.contains(&path) && kind != "tree" {
            failures.push(format!("{at} is not a directory"));
        } else if CHAOS_RECORD.is_match(path) {
            if REGULAR.contains(&mode) {
                records.push(Record {
                    commit: commit.clone(),
                    path: path.to_owned(),
                    oid: oid.to_owned(),
                });
            } else {
                failures.push(format!("{at} is a chaos record that is not a regular file"));
            }
        }
    }
    Ok((failures, records))
}

/// What [`pushed_records`] reads of the pushed commits.
pub(super) struct Pushed {
    pub(super) failures: Vec<String>,
    pub(super) records: Vec<Record>,
    /// The blob of each new record, one that no parent of its commit holds at that path. A record a
    /// merge takes from one of its parents is not new.
    pub(super) new: HashSet<String>,
}

/// `parents` counts the parents of each of `commits`.
fn parents(reads: Reads<'_>, commits: &[Text]) -> Result<HashMap<Text, usize>, Failure> {
    if commits.is_empty() {
        return Ok(HashMap::new());
    }
    let mut args = ["rev-list", "--no-walk", "--parents"]
        .map(OsString::from)
        .to_vec();
    args.extend(commits.iter().map(argument));
    let listed = git(reads, &args)?;
    let counted = |line: &str| {
        let mut ids = crate::text::words(line);
        Some((Text::from(ids.next()?), ids.count()))
    };
    Ok(listed.lines().filter_map(counted).collect())
}

/// `pushed_records` returns the failures of the chaos records that `commits` add or change, and those
/// records. Each merge's change against each of its parents counts, and a root commit adds each record it
/// holds. A record that a commit deletes is skipped, and a commit that makes a record path a link or a
/// submodule fails: Git sends that entry with the commit, and it is no JSON record to read.
pub(super) fn pushed_records(reads: Reads<'_>, commits: &[Text]) -> Result<Pushed, Failure> {
    let (mut failures, mut records) = (Vec::new(), Vec::new());
    let mut new = HashSet::new();
    let parents = parents(reads, commits)?;
    for commit in commits {
        let mut differing: HashMap<&str, usize> = HashMap::new();
        let mut args: Vec<OsString> = [
            "diff-tree",
            "-r",
            "-z",
            "-m",
            "--root",
            "--no-renames",
            "--no-commit-id",
        ]
        .map(OsString::from)
        .to_vec();
        args.extend([argument(commit), "--".into()]);
        args.extend(record_pathspecs());
        let listed = git(reads, &args)?;
        let fields: Vec<&str> = listed.split('\0').collect();
        for at in (0..fields.len().saturating_sub(1)).step_by(2) {
            let words: Vec<&str> = crate::text::words(fields[at]).collect();
            let [_, mode, _, oid, status] = words.as_slice() else {
                return Err(form("diff-tree", commit, fields[at]));
            };
            let path = fields[at + 1];
            if *status == "D" || !CHAOS_RECORD.is_match(path) {
                continue;
            }
            if REGULAR.contains(mode) {
                let differing = differing.entry(path).or_default();
                *differing += 1;
                if parents
                    .get(commit)
                    .is_none_or(|parents| *differing >= *parents)
                {
                    new.insert((*oid).to_owned());
                }
                records.push(Record {
                    commit: commit.clone(),
                    path: path.to_owned(),
                    oid: (*oid).to_owned(),
                });
            } else {
                failures.push(format!(
                    "{} at {} is a chaos record that is not a regular file",
                    shown(path),
                    short(commit)
                ));
            }
        }
    }
    Ok(Pushed {
        failures,
        records,
        new,
    })
}

/// `account_numbers` returns a failure for each of `records` that holds what may be an AWS account number,
/// that is not JSON, or that Git cannot read, read with every byte sequence outside UTF-8 replaced by
/// U+FFFD. Each blob is read once and named by the first record that holds it.
///
/// # Errors
///
/// The batch read of the blobs fails.
pub fn account_numbers(environ: &Environ, records: &[Record]) -> Result<Vec<String>, Failure> {
    let unprobed: Probe = || Ok(());
    let reads = Reads {
        environ,
        probe: unprobed,
    };
    read_records(reads, records, &HashSet::new())
}

/// `read_records` is [`account_numbers`] with the batch read made through `reads`, whose probe runs once
/// it returns. It also returns a failure for each record whose blob `new` names and that holds a value of
/// the host by [`host_value`].
pub(super) fn read_records(
    reads: Reads<'_>,
    records: &[Record],
    new: &HashSet<String>,
) -> Result<Vec<String>, Failure> {
    let mut seen = HashSet::new();
    let unique: Vec<&Record> = records
        .iter()
        .filter(|record| seen.insert(record.oid.as_str()))
        .collect();
    if unique.is_empty() {
        return Ok(Vec::new());
    }
    let oids: Vec<String> = unique.iter().map(|record| record.oid.clone()).collect();
    let blobs = blob_bytes(reads, &oids)?;
    let mut failures = Vec::new();
    for (record, blob) in unique.iter().zip(blobs) {
        let at = format!("{} at {}", shown(&record.path), short(&record.commit));
        let Some(bytes) = blob else {
            failures.push(format!("{at} is a chaos record Git could not read"));
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        if new.contains(&record.oid) && host_value(&text) {
            failures.push(format!(
                "{at} holds what may be an absolute path or a user's number"
            ));
        }
        match record_values(&text) {
            None => failures.push(format!("{at} is a chaos record that is not JSON")),
            Some(values) if values.iter().any(account_number) => {
                failures.push(format!("{at} holds what may be an AWS account number"));
            }
            Some(_) => {}
        }
    }
    Ok(failures)
}

/// `record_values` returns each key, string and integer of the JSON document `text` as text, a repeated
/// key's earlier members included, and `None` when `text` is no JSON document. The decoded text is matched,
/// so a JSON escape before a number ends a match as the decoded character does. A float is no account
/// number, so it is skipped, and so are Booleans and `null`.
pub fn record_values(text: &str) -> Option<Vec<Text>> {
    let mut pending = vec![parse_members(text).ok()?];
    let mut found = Vec::new();
    while let Some(value) = pending.pop() {
        match value {
            Value::Array(items) => pending.extend(items),
            Value::String(text) => found.push(text),
            Value::Integer(integer) => found.push(Text::from(integer.to_string())),
            Value::Object(_) => {
                unreachable!("a read that keeps every member reads objects as arrays")
            }
            Value::Float(_) | Value::Bool(_) | Value::Null => {}
        }
    }
    Some(found)
}

/// A text that starts with `/` is an absolute path. Inside a text one opens at a `/` behind a space, a
/// quote, an opening bracket or another mark that ends a word, with any character but a space behind its
/// slashes. Behind `:` two slashes open the host of a URL, and any other count opens a path. A user's
/// number is digits behind `user`, `uid` or `gid` and one of `-`, `@` and `=`.
static HOST_VALUE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r#"\A/|[\s"'`=,;|&(\[{]/+[^\s/]|:(?:/|/{3,})[^\s/]|(?i:\b(?:user|e?[ug]id)[-@=][0-9])"#,
    )
});

/// The keys whose number is a user's.
const USER_KEYS: [&str; 5] = ["uid", "euid", "gid", "egid", "user"];

static USER_PAIR: LazyLock<Regex> = LazyLock::new(|| {
    let keys = USER_KEYS.join("|");
    compiled(&format!(r#""(?:{keys})"\s*:\s*"?\s*-?[0-9]"#))
});

/// `unhosted` returns `text` with `<path>` in place of each absolute path that [`HOST_VALUE`] opens,
/// up to the next whitespace character, single quote, double quote, or backtick, `<user>` in place
/// of the ASCII digits of each number matched by [`HOST_VALUE`] or [`USER_PAIR`], and `<account>` in
/// place of each account number that [`account`] finds in the result. `unhosted` preserves the path
/// delimiter and the number's key and separator.
pub fn unhosted(text: &str) -> String {
    let quote = |mark: char| mark.is_whitespace() || "\"'`".contains(mark);
    let mut cleared = String::with_capacity(text.len());
    let mut at = 0;
    loop {
        let found = [HOST_VALUE.find_at(text, at), USER_PAIR.find_at(text, at)];
        let first = found.into_iter().flatten().min_by_key(regex::Match::start);
        let Some(found) = first else { break };
        let (kept, word) = match found.as_str().find('/') {
            Some(slash) => (found.start() + slash, "<path>"),
            None => (found.end() - 1, "<user>"),
        };
        cleared.push_str(&text[at..kept]);
        cleared.push_str(word);
        let rest = &text[kept..];
        let end = match word {
            "<path>" => rest.find(quote),
            _ => rest.find(|digit: char| !digit.is_ascii_digit()),
        };
        at = kept + end.unwrap_or(rest.len());
    }
    cleared.push_str(&text[at..]);
    let mut named = String::with_capacity(cleared.len());
    let mut at = 0;
    while let Some((start, length)) = account(cleared.as_bytes(), at) {
        named.push_str(&cleared[at..start]);
        named.push_str("<account>");
        at = start + length;
    }
    named.push_str(&cleared[at..]);
    named
}

/// `host_value` holds when a key or a string of the JSON document `text`, at any depth, holds a match of
/// [`HOST_VALUE`], or a key of [`USER_KEYS`] names an integer or a decimal string. It is false for a text
/// that is no JSON document.
pub fn host_value(text: &str) -> bool {
    let mut pending: Vec<Value> = parse_members(text).into_iter().collect();
    while let Some(value) = pending.pop() {
        match value {
            Value::Array(items) => {
                let user = |key: &Text| USER_KEYS.iter().any(|name| *key == *name);
                let numbered = |pair: &[Value]| {
                    matches!(pair, [Value::String(key), Value::Integer(_)]
                        if user(key))
                };
                // An object reads as its keys and values in turn, so a key stands at each even place, and
                // a string behind a value is the next key.
                let spelled = |pair: &[Value; 2]| {
                    matches!(pair, [Value::String(key), Value::String(value)]
                        if user(key) && decimal(value))
                };
                if items.windows(2).any(numbered) || items.as_chunks().0.iter().any(spelled) {
                    return true;
                }
                pending.extend(items);
            }
            Value::String(text) if HOST_VALUE.is_match(&text.to_string()) => return true,
            _ => {}
        }
    }
    false
}

fn decimal(value: &Text) -> bool {
    let digits = value.strip();
    !digits.is_empty() && digits.as_bytes().iter().all(u8::is_ascii_digit)
}

/// `account_number` holds when `value` holds 12 ASCII digits with no ASCII letter or digit beside them, so a
/// digit run inside a SHA-256 digest is no match, or three groups of 4 ASCII digits joined by `-` with no
/// ASCII letter, digit or `-` beside them.
///
/// Every test is of an ASCII byte, and each byte of a code point outside ASCII is 0x80 or above in the
/// text's encoding, so the bytes are tested in place of the code points.
pub fn account_number(value: &Text) -> bool {
    account(value.as_bytes(), 0).is_some()
}

/// `account` returns the offset and the length of the first match of either form of
/// [`account_number`] that starts at or after byte offset `from` in `bytes`.
fn account(bytes: &[u8], from: usize) -> Option<(usize, usize)> {
    let digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    let word = |at: Option<usize>| {
        at.and_then(|at| bytes.get(at))
            .is_some_and(u8::is_ascii_alphanumeric)
    };
    let dash = |at: Option<usize>| at.and_then(|at| bytes.get(at)) == Some(&b'-');
    let digits = |from: usize, count: usize| (from..from + count).all(digit);
    (from..bytes.len()).find_map(|at| {
        let before = at.checked_sub(1);
        let twelve = !word(before) && digits(at, 12) && !word(Some(at + 12));
        let grouped = !word(before)
            && !dash(before)
            && digits(at, 4)
            && dash(Some(at + 4))
            && digits(at + 5, 4)
            && dash(Some(at + 9))
            && digits(at + 10, 4)
            && !word(Some(at + 14))
            && !dash(Some(at + 14));
        match (twelve, grouped) {
            (true, _) => Some((at, 12)),
            (_, true) => Some((at, 14)),
            _ => None,
        }
    })
}
