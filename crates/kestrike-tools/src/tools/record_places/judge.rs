//! `pinned` fetches committed content only for paths outside [`IN_TREE`].

use std::collections::HashMap;
use std::path::Path;

use super::record::{CELL, Place, read};
use super::source::{commit, committed, in_tree, standing};
use crate::text::escaped;
use crate::tools::no_python::{Start, is_object_id};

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

/// `listed` joins line numbers as `13`, `13 and 201` or `43, 44 and 45`.
fn listed(lines: &[usize]) -> String {
    let shown: Vec<String> = lines.iter().map(usize::to_string).collect();
    match shown.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => shown.concat(),
    }
}

struct Tree<'a> {
    top: &'a Path,
    held: HashMap<String, Option<Vec<u8>>>,
}

impl Tree<'_> {
    fn text(&mut self, path: &str) -> Result<Option<&[u8]>, String> {
        if !self.held.contains_key(path) {
            let read = in_tree(self.top, path)?;
            self.held.insert(path.to_owned(), read);
        }
        Ok(self.held.get(path).and_then(|held| held.as_deref()))
    }
}

type Texts<'p> = HashMap<&'p str, Option<Vec<u8>>>;

/// # Errors
///
/// `pinned` requires exactly one commit ID and propagates errors from [`commit`] and
/// [`committed`].
fn pinned<'p>(
    start: Start<'_>,
    name: &str,
    commits: &[(usize, String)],
    places: &'p [Place],
) -> Result<(String, Texts<'p>), String> {
    let (line, id) = match commits {
        [(line, id)] => (line, id.to_ascii_lowercase()),
        [] => {
            return Err(format!(
                "{name}: no code span of a full commit id follows the words \"read at commit\""
            ));
        }
        [_, (line, _), ..] => {
            return Err(format!(
                "{name}:{line}: a second commit follows the words \"read at commit\""
            ));
        }
    };
    if !is_object_id(id.as_bytes()) {
        return Err(format!(
            "{name}:{line}: the span behind the words \"read at commit\" is no full commit id"
        ));
    }
    commit(start, &id).map_err(|said| format!("{name}: {said}"))?;
    let mut paths: Vec<&str> = places.iter().map(|place| place.path.as_str()).collect();
    paths.retain(|path| !IN_TREE.contains(path));
    paths.sort_unstable();
    paths.dedup();
    let texts = committed(start, &id, &paths)?;
    Ok((id, paths.into_iter().zip(texts).collect()))
}

/// Under [`Reading::Moved`], each place resolves in the working tree below `top`. Report lines
/// ascend by line number within each record; its count line follows.
///
/// # Errors
///
/// `judged` requires each record to be a UTF-8 text file below `top` and propagates errors from
/// `pinned` and `Tree::text`.
pub(super) fn judged(start: Start<'_>, top: &Path, reading: Reading) -> Result<Verdict, String> {
    let mut tree = Tree {
        top,
        held: HashMap::new(),
    };
    let mut verdict = Verdict::default();
    for name in RECORDS {
        let text = tree.text(name)?.map(<[u8]>::to_vec);
        let text = text.ok_or_else(|| format!("{name} is no text file of the tree"))?;
        let text = String::from_utf8(text).map_err(|_| format!("{name} is no UTF-8 text"))?;
        let record = read(&text);
        let read_at = match reading {
            Reading::Pinned => Some(pinned(start, name, &record.commits, &record.places)?),
            Reading::Moved => None,
        };
        let mut lines = record.faults.clone();
        let mut faults = lines.len();
        // For each source, the pair counts (places read, quotations that stand).
        let (mut at_commit, mut in_place) = ((0_usize, 0_usize), (0_usize, 0_usize));
        let mut several = 0_usize;
        for Place { line, path, words } in &record.places {
            let committed = read_at
                .as_ref()
                .and_then(|(_, texts)| texts.get(path.as_str()));
            let (text, place, counts) = match committed {
                Some(text) => (text.as_deref(), "at the commit", &mut at_commit),
                None => (tree.text(path)?, "in the tree", &mut in_place),
            };
            counts.0 += 1;
            let sentence = match text.map(|text| standing(text, words)).as_deref() {
                None => format!("{path} is no text file {place}: \"{words}\""),
                Some([]) => format!("{path} {place} holds \"{words}\" on no line"),
                Some(found) => {
                    counts.1 += 1;
                    if let [_, _, ..] = found {
                        several += 1;
                        let found = listed(found);
                        let note = format!("{path} {place} holds \"{words}\" on lines {found}");
                        lines.push((*line, note));
                    }
                    continue;
                }
            };
            faults += 1;
            lines.push((*line, sentence));
        }
        lines.sort_by_key(|(line, _)| *line);
        let shown = lines
            .iter()
            .map(|(line, text)| format!("{name}:{line}: {text}"));
        verdict.lines.extend(shown.map(|line| escaped(&line)));
        let stand = match &read_at {
            Some((id, _)) => format!(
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
mod tests {
    use super::listed;

    #[test]
    fn line_numbers_join_with_commas_and_a_last_and() {
        assert_eq!(listed(&[13]), "13");
        assert_eq!(listed(&[13, 201]), "13 and 201");
        assert_eq!(listed(&[43, 44, 45]), "43, 44 and 45");
    }
}
