//! [`ranged`] judges each commit that a change adds to a branch's first-parent chain.
//!
//! It checks each commit's tree against the rule and reports each port-list row beyond those
//! the commit's first parent allows: of one path and line, as many rows as the parent's list
//! holds, or as many as the parent's tree holds starting lines where that is more. When the
//! first parent has a port list, a passing
//! commit therefore preserves or reduces each row's count, or lists a line the parent already
//! holds. `ranged` also reports each shell path the
//! commit adds relative to its first parent. A commit that has no parent gets the tree check
//! alone, and so does the head of a range that holds no commit, where the base reaches the
//! head: no comparison with a first parent is made for it.

use std::collections::{BTreeMap, BTreeSet};

use super::rule::{Finding, shown};
use super::tree::{Held, LEFT_PATH, Start, Tree, is_object_id, output, read, rows, verdict};

/// The rows of one port list: a path and a line each.
type Rows = Vec<(String, String)>;

/// `chain` lists the commits on `head`'s first-parent chain that are unreachable from `base`,
/// oldest first, each with its first parent's id. `head` and `base` are full object ids.
///
/// # Errors
///
/// `chain` returns the errors of [`output`], and an error for a reply line that is not a
/// commit id followed by parent ids.
pub fn chain(
    start: Start<'_>,
    head: &str,
    base: &str,
) -> Result<Vec<(String, Option<String>)>, String> {
    let excluded = format!("^{base}");
    let args = [
        "rev-list",
        "--first-parent",
        "--parents",
        "--reverse",
        head,
        &excluded,
    ];
    let reply = output(start, &args)?;
    let other = || "git rev-list --first-parent --parents: a line has another form".to_owned();
    let text = std::str::from_utf8(&reply).map_err(|_| other())?;
    let mut commits = Vec::new();
    for line in text.lines() {
        let mut ids = line.split(' ');
        let commit = ids.next().ok_or_else(other)?;
        let parents: Vec<&str> = ids.collect();
        if !is_object_id(commit.as_bytes()) || !parents.iter().all(|id| is_object_id(id.as_bytes()))
        {
            return Err(other());
        }
        commits.push((
            commit.to_owned(),
            parents.first().map(|id| (*id).to_owned()),
        ));
    }
    Ok(commits)
}

/// `gained` returns one fault line per row of `list` that the first parent neither lists nor
/// holds. `parent` is the first parent's list and `starting` the starting lines of its tree,
/// each with its path. Of one path and line, `list` may hold as many rows as `parent` holds, or
/// as many as `starting` holds where that is more: a row enters only for a line that the
/// parent's tree already holds, once for each occurrence.
pub fn gained(
    list: &[(String, String)],
    parent: &[(String, String)],
    starting: &[(Vec<u8>, Vec<u8>)],
) -> Vec<String> {
    let mut free: BTreeMap<(&[u8], &[u8]), usize> = BTreeMap::new();
    for (path, line) in parent {
        *free.entry((path.as_bytes(), line.as_bytes())).or_default() += 1;
    }
    let mut held: BTreeMap<(&[u8], &[u8]), usize> = BTreeMap::new();
    for (path, line) in starting {
        *held.entry((path.as_slice(), line.as_slice())).or_default() += 1;
    }
    for (row, lines) in held {
        let rows = free.entry(row).or_default();
        *rows = lines.max(*rows);
    }
    let mut faults = Vec::new();
    for (path, line) in list {
        match free.get_mut(&(path.as_bytes(), line.as_bytes())) {
            Some(count) if *count > 0 => *count -= 1,
            _ => faults.push(format!(
                "{}: the port list holds a row that the first parent's list lacks: {}",
                shown(path.as_bytes()),
                shown(line.as_bytes())
            )),
        }
    }
    faults
}

/// `ranged` retains `Kept` for first-parent comparisons.
struct Kept {
    list: Option<Rows>,
    shells: BTreeSet<Vec<u8>>,
    /// Each starting line of the tree with its path, in the buffers of the tree's own `Starts`
    /// findings: the record copies none. `ranged` holds the findings of the tree it reads and
    /// the record of that tree's first parent at once, so two trees' sets of findings, each
    /// within the bound on one tree's findings.
    starting: Vec<(Vec<u8>, Vec<u8>)>,
}

/// `kept` takes from `held` what a later comparison reads, with the rows of the tree's `list`,
/// and moves each shell path and each starting line out of the tree's findings.
fn kept(held: Held, list: Option<Rows>) -> Kept {
    let mut shells = BTreeSet::new();
    let mut starting = Vec::new();
    for finding in held.found {
        match finding {
            Finding::Shell(path) => drop(shells.insert(path)),
            Finding::Starts(path, line) => starting.push((path, line)),
            // No row passes a line that names an interpreter as a program to start, so the
            // record keeps none for a row to enter by.
            Finding::Named(_) | Finding::Interpreter(_) | Finding::Launches(..) => {}
        }
    }
    Kept {
        list,
        shells,
        starting,
    }
}

/// `ranged` returns each commit of [`chain`], oldest first, with its faults: the tree's rule
/// faults, then the lines of [`gained`] against the first parent's list and the starting lines
/// of its tree, then one line per
/// shell path the commit adds relative to its first parent. For an empty chain it returns
/// `head` with its tree's faults.
///
/// # Errors
///
/// `ranged` returns the errors of [`chain`], [`read`] and [`rows`]. `ranged` requires a port
/// list in each commit it judges, including `head` when the chain is empty.
pub fn ranged(
    start: Start<'_>,
    head: &str,
    base: &str,
) -> Result<Vec<(String, Vec<String>)>, String> {
    let commits = chain(start, head, base)?;
    let missing = || format!("the tree holds no port list at {LEFT_PATH}");
    if commits.is_empty() {
        let held = read(start, Tree::Commit(head))?;
        let list = rows(&held)?.ok_or_else(missing)?;
        return Ok(vec![(head.to_owned(), verdict(&held, &list))]);
    }
    let mut judged = Vec::new();
    // `below` lets `ranged` reuse the previous commit's `Kept` when that commit is the next
    // commit's first parent.
    let mut below: Option<(String, Kept)> = None;
    for (commit, parent) in commits {
        let held = read(start, Tree::Commit(&commit))?;
        let list = rows(&held)?;
        let mut faults = verdict(&held, list.as_ref().ok_or_else(missing)?);
        let now = kept(held, list);
        let before = match (parent, below.take()) {
            (Some(parent), Some((id, tree))) if id == parent => Some(tree),
            (Some(parent), _) => {
                let held = read(start, Tree::Commit(&parent))?;
                let list = rows(&held)?;
                Some(kept(held, list))
            }
            (None, _) => None,
        };
        if let Some(before) = before {
            if let (Some(list), Some(earlier)) = (&now.list, &before.list) {
                faults.extend(gained(list, earlier, &before.starting));
            }
            let added = now.shells.difference(&before.shells);
            faults
                .extend(added.map(|path| format!("{}: the commit adds a shell file", shown(path))));
        }
        below = Some((commit.clone(), now));
        judged.push((commit, faults));
    }
    Ok(judged)
}

#[cfg(test)]
mod tests {
    use super::{Finding, Held, kept};

    /// `ranged` holds the record of a commit's tree and of its first parent's at once. Each
    /// record keeps the buffers of its tree's own findings: a record that copied a starting
    /// line would hold it at another address, and both trees' lines would stand twice.
    #[test]
    fn the_records_of_two_trees_keep_the_buffers_of_their_trees_findings() {
        let tree = |path: &str, line: &str| Held {
            found: vec![
                Finding::Shell(b"run.sh".to_vec()),
                Finding::Starts(path.as_bytes().to_vec(), line.as_bytes().to_vec()),
            ],
            list: None,
        };
        let trees = [
            tree("src/parent.rs", "the first parent's starting line"),
            tree("src/commit.rs", "the commit's starting line"),
        ];
        let places = trees.each_ref().map(|held| match &held.found[1] {
            Finding::Starts(path, line) => (path.as_ptr(), line.as_ptr()),
            other => panic!("the tree's second finding is {other:?}"),
        });
        let records = trees.map(|held| kept(held, None));
        for (record, place) in records.iter().zip(places) {
            let [(path, line)] = record.starting.as_slice() else {
                panic!("one starting line, not {:?}", record.starting);
            };
            assert_eq!((path.as_ptr(), line.as_ptr()), place);
            assert!(record.shells.contains(b"run.sh".as_slice()));
        }
    }
}
