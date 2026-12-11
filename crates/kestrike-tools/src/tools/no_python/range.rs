//! [`ranged`] judges each commit that a change adds to a branch's first-parent chain.
//!
//! It checks each commit's tree against the rule and reports each port-list row that the
//! list of the commit's first parent lacks. When the first parent has a port list, a passing
//! commit preserves or reduces each row's count. `ranged` also reports each shell path the
//! commit adds relative to its first parent. A commit that has no parent gets the tree check
//! alone.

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

/// `gained` returns one fault line per row of `list` that `parent` lacks. Each occurrence in
/// `parent` matches one occurrence in `list`.
pub fn gained(list: &[(String, String)], parent: &[(String, String)]) -> Vec<String> {
    let mut free: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for (path, line) in parent {
        *free.entry((path.as_str(), line.as_str())).or_default() += 1;
    }
    let mut faults = Vec::new();
    for (path, line) in list {
        match free.get_mut(&(path.as_str(), line.as_str())) {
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
}

fn kept(held: &Held) -> Result<Kept, String> {
    let shells = held.found.iter().filter_map(|finding| match finding {
        Finding::Shell(path) => Some(path.clone()),
        _ => None,
    });
    Ok(Kept {
        list: rows(held)?,
        shells: shells.collect(),
    })
}

/// `ranged` returns each commit of [`chain`], oldest first, with its faults: the tree's rule
/// faults, then the lines of [`gained`] against the first parent's list, then one line per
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
        let now = kept(&held)?;
        let list = now.list.as_ref().ok_or_else(missing)?;
        let mut faults = verdict(&held, list);
        let before = match (parent, below.take()) {
            (Some(parent), Some((id, tree))) if id == parent => Some(tree),
            (Some(parent), _) => Some(kept(&read(start, Tree::Commit(&parent))?)?),
            (None, _) => None,
        };
        if let Some(before) = before {
            if let Some(earlier) = &before.list {
                faults.extend(gained(list, earlier));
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
