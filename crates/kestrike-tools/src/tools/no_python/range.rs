//! [`ranged`] judges each commit that a change adds to a branch's first-parent chain.
//!
//! It checks each commit's tree against the rule and reports each port-list row that the
//! list of the commit's first parent lacks. When the first parent has a port list, a passing
//! commit preserves or reduces each row's count. A commit whose first parent holds no port
//! list, or that has no parent, gets the tree check alone.

use std::collections::BTreeMap;

use super::rule::shown;
use super::tree::{LEFT_PATH, Start, Tree, is_object_id, output, read, rows, verdict};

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

/// `held` reads `commit`'s tree and returns its rule faults and its port-list rows.
fn held(start: Start<'_>, commit: &str) -> Result<(Vec<String>, Rows), String> {
    let held = read(start, Tree::Commit(commit))?;
    let list = rows(&held)?.ok_or_else(|| format!("the tree holds no port list at {LEFT_PATH}"))?;
    Ok((verdict(&held, &list), list))
}

/// `ranged` returns each commit of [`chain`], oldest first, with its faults: the tree's rule
/// faults, then the lines of [`gained`] against the first parent's list. For an empty chain it
/// returns `head` with its tree's faults.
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
    if commits.is_empty() {
        return Ok(vec![(head.to_owned(), held(start, head)?.0)]);
    }
    let mut judged = Vec::new();
    // `below` holds the previous commit's rows, which serve the next commit when it names that
    // commit as its first parent.
    let mut below: Option<(String, Rows)> = None;
    for (commit, parent) in commits {
        let (mut faults, list) = held(start, &commit)?;
        let before = match (parent, below.take()) {
            (Some(parent), Some((id, list))) if id == parent => Some(list),
            (Some(parent), _) => rows(&read(start, Tree::Commit(&parent))?)?,
            (None, _) => None,
        };
        if let Some(before) = before {
            faults.extend(gained(&list, &before));
        }
        below = Some((commit.clone(), list));
        judged.push((commit, faults));
    }
    Ok(judged)
}
