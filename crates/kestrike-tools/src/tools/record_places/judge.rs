//! `pinned` fetches committed content only for paths outside [`IN_TREE`].

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use super::record::{CELL, Place, read};
use super::source::{commit, committed, in_tree, resolved, standing};
use crate::text::escaped;
use crate::tools::no_python::{Start, Tree, entered, is_object_id};

/// `RECORDS` holds paths relative to the tree root.
pub const RECORDS: [&str; 2] = [
    "docs/durability-guarantees.md",
    "docs/storage-assumptions.md",
];

const IN_TREE: [&str; 3] = ["docs/DECISIONS.md", RECORDS[0], RECORDS[1]];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reading {
    Pinned,
    Moved,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Verdict {
    pub(super) lines: Vec<String>,
    pub(super) faults: usize,
}

/// `Kept` sets per-reading limits on match counts and report size.
#[derive(Clone, Copy, Debug)]
pub(super) struct Kept {
    /// The limit on line numbers of matches, summed over all quotations.
    pub(super) numbers: usize,
    /// The limit on the bytes of report lines above the records' count lines.
    pub(super) bytes: usize,
}

pub(super) const KEPT: Kept = Kept {
    numbers: 1 << 20,
    bytes: 1 << 24,
};

/// `listed` joins line numbers as `13`, `13 and 201` or `43, 44 and 45`.
fn listed(lines: &[usize]) -> String {
    let shown: Vec<String> = lines.iter().map(usize::to_string).collect();
    match shown.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => shown.concat(),
    }
}

/// `named` returns the lowercase ID of the commit that the record `name` declares.
///
/// # Errors
///
/// `named` requires exactly one declared commit with a full ID that [`commit`] accepts.
fn named(start: Start<'_>, name: &str, commits: &[(usize, String)]) -> Result<String, String> {
    let (line, id) = match commits {
        [(line, id)] => (line, id.to_ascii_lowercase()),
        [] => {
            return Err(format!(
                "{name}: no code span of a full commit id follows the words \"read at commit\""
            ));
        }
        [_, (line, _), ..] => {
            return Err(format!(
                "{name}:{line}: a second code span follows the words \"read at commit\""
            ));
        }
    };
    if !is_object_id(id.as_bytes()) {
        return Err(format!(
            "{name}:{line}: the span behind the words \"read at commit\" is no full commit id"
        ));
    }
    commit(start, &id).map_err(|said| format!("{name}: {said}"))?;
    Ok(id)
}

/// A source is a commit ID and a path of that commit's tree, or `None` and a path of the
/// working tree.
type Source<'a> = (Option<&'a str>, &'a str);

/// Paths in [`IN_TREE`] resolve against the working tree even when the record declares a commit.
fn source<'a>(commit: Option<&'a str>, path: &'a str) -> Source<'a> {
    (commit.filter(|_| !IN_TREE.contains(&path)), path)
}

/// `blobs` lists the tree of each commit of `declared` once and returns the object id of each
/// cited file that the listing of its commit holds.
///
/// # Errors
///
/// `blobs` propagates errors from `entered` and [`resolved`].
fn blobs<'a>(
    start: Start<'_>,
    declared: &[&'a str],
    cited: &[Source<'a>],
) -> Result<HashMap<Source<'a>, String>, String> {
    let mut ids = HashMap::new();
    for &commit in declared {
        let listed = entered(start, Tree::Commit(commit))?;
        for source in cited.iter().filter(|source| source.0 == Some(commit)) {
            let path = source.1.as_bytes();
            let at = listed.binary_search_by(|(held, _)| held.as_slice().cmp(path));
            if let Ok(at) = at
                && let Some(id) = &listed[at].1
            {
                let id = String::from_utf8_lossy(id).into_owned();
                resolved(start, commit, source.1, &id)?;
                ids.insert(*source, id);
            }
        }
    }
    Ok(ids)
}

/// Under [`Reading::Moved`], each place resolves in the working tree below `top`. Report lines
/// ascend by line number within each record; its count line follows.
///
/// # Errors
///
/// `judged` requires each record to be a UTF-8 text file below `top` of at most `most` bytes,
/// and returns the errors of `named`, `blobs`, [`in_tree`] and [`committed`].
/// `judged` returns an error when the quotations match more than `kept.numbers` lines in total
/// or the report lines above the count lines exceed `kept.bytes` bytes.
pub(super) fn judged(
    start: Start<'_>,
    top: &Path,
    reading: Reading,
    most: u64,
    kept: Kept,
) -> Result<Verdict, String> {
    let (mut bodies, mut records) = (Vec::new(), Vec::new());
    for name in RECORDS {
        let body = in_tree(top, name, most)?;
        let body = body.ok_or_else(|| format!("{name} is no text file of the tree"))?;
        let text = std::str::from_utf8(&body).map_err(|_| format!("{name} is no UTF-8 text"))?;
        records.push(read(name, text));
        bodies.push(body);
    }
    let mut commits = vec![None; RECORDS.len()];
    if reading == Reading::Pinned {
        for ((name, record), commit) in RECORDS.iter().zip(&records).zip(&mut commits) {
            *commit = Some(named(start, name, &record.commits)?);
        }
    }
    let mut cited: BTreeMap<Source<'_>, Vec<(usize, usize)>> = BTreeMap::new();
    for (at, record) in records.iter().enumerate() {
        for (slot, place) in record.places.iter().enumerate() {
            let source = source(commits[at].as_deref(), &place.path);
            cited.entry(source).or_default().push((at, slot));
        }
    }
    let mut declared: Vec<&str> = commits.iter().flatten().map(String::as_str).collect();
    declared.sort_unstable();
    declared.dedup();
    let sources: Vec<Source<'_>> = cited.keys().copied().collect();
    let ids = blobs(start, &declared, &sources)?;
    let mut found: Vec<Vec<Option<Vec<usize>>>> = records
        .iter()
        .map(|record| vec![None; record.places.len()])
        .collect();
    let mut numbers = kept.numbers;
    for (source, places) in &cited {
        let (commit, path) = *source;
        let record = RECORDS.iter().position(|name| *name == path);
        let read = match (commit, record, ids.get(source)) {
            (None, Some(_), _) | (Some(_), _, None) => None,
            (None, None, _) => in_tree(top, path, most)?,
            (Some(_), _, Some(id)) => committed(start, id, path, most)?,
        };
        let text = match (commit, record) {
            (None, Some(at)) => Some(&*bodies[at]),
            _ => read.as_deref(),
        };
        for &(at, slot) in places {
            let words = &records[at].places[slot].words;
            let Some(text) = text else { continue };
            let lines = standing(text, words, numbers).ok_or_else(|| {
                let most = kept.numbers;
                format!("{path}: the quotations stand on more than {most} lines in all")
            })?;
            numbers = numbers.saturating_sub(lines.len());
            found[at][slot] = Some(lines);
        }
    }
    let mut room = kept.bytes;
    let mut verdict = Verdict::default();
    for (((name, record), commit), found) in RECORDS.iter().zip(&records).zip(&commits).zip(&found)
    {
        let mut lines: Vec<(usize, String)> = Vec::new();
        let mut keep = |line: usize, text: &str| {
            let shown = (text.len() <= room).then(|| escaped(&format!("{name}:{line}: {text}")));
            let left = shown
                .as_ref()
                .and_then(|shown| room.checked_sub(shown.len()));
            let (Some(shown), Some(left)) = (shown, left) else {
                return Err(format!(
                    "the report holds more than {} bytes above its count lines",
                    kept.bytes
                ));
            };
            room = left;
            lines.push((line, shown));
            Ok(())
        };
        for (line, fault) in &record.faults {
            keep(*line, fault)?;
        }
        let mut faults = record.faults.len();
        // For each source, the pair counts (places read, quotations that stand).
        let (mut at_commit, mut in_place) = ((0_usize, 0_usize), (0_usize, 0_usize));
        let mut several = 0_usize;
        for (Place { line, path, words }, found) in record.places.iter().zip(found) {
            let (place, counts) = match source(commit.as_deref(), path).0 {
                Some(_) => ("at the commit", &mut at_commit),
                None => ("in the tree", &mut in_place),
            };
            counts.0 += 1;
            let sentence = match found.as_deref() {
                None => format!("{path} is no text file {place}: \"{words}\""),
                Some([]) => format!("{path} {place} holds \"{words}\" on no line"),
                Some(found) => {
                    counts.1 += 1;
                    if let [_, _, ..] = found {
                        several += 1;
                        let found = listed(found);
                        let note = format!("{path} {place} holds \"{words}\" on lines {found}");
                        keep(*line, &note)?;
                    }
                    continue;
                }
            };
            faults += 1;
            keep(*line, &sentence)?;
        }
        lines.sort_by_key(|(line, _)| *line);
        verdict
            .lines
            .extend(lines.into_iter().map(|(_, shown)| shown));
        let stand = match commit {
            Some(id) => format!(
                "{} of {} quotations stand at commit {id} and {} of {} in the tree",
                at_commit.1, at_commit.0, in_place.1, in_place.0
            ),
            None => format!(
                "{} of {} quotations stand in the tree",
                in_place.1, in_place.0
            ),
        };
        verdict.lines.push(format!(
            "{name}: {stand}, {several} on more than one line; {} cells read \"{CELL}\"",
            record.cells
        ));
        verdict.faults += faults;
    }
    Ok(verdict)
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
