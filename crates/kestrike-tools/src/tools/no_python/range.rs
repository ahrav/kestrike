//! [`ranged`] judges each commit that a change adds to a branch's first-parent chain.
//!
//! It checks each commit's tree against the rule and reports each port-list row beyond those
//! the commit's first parent allows: of one path and line, as many rows as the parent's list
//! holds, or as many as the parent's tree holds starting lines where that is more. When the
//! first parent has a port list, a passing commit therefore preserves or reduces each row's
//! count, or lists a line that the parent's tree already holds. `ranged` also reports each shell path the
//! commit adds relative to its first parent. A commit that has no parent gets the tree check
//! alone. A first parent that the chain does not hold is read for the comparison alone: its
//! port list, and of each path that is a shell file in the commit whether the parent holds a
//! shell file there. Its tree gets no verdict, so no Rust source of it is scanned and no file
//! of it that the comparison does not read binds the range. For a commit whose list holds a row
//! that its first parent's list lacks, the comparison reads of that parent the file at the
//! row's path as well, by the rule, and no other file: a commit whose list gains no row asks
//! nothing more of its parent.

use std::collections::{BTreeMap, BTreeSet};

use super::rule::{Finding, LINE, SHOWN, Spent, preview, taken};
use super::tree::{
    Held, LEFT_PATH, Line, Start, Tree, compared, full, is_object_id, output, read, rows, started,
    verdict,
};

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

/// `beyond` returns each row of `list` beyond those the first parent allows, in the list's
/// order. `parent` is the first parent's list and `starting` the starting lines of its tree,
/// each with its path. Of one path and line, `list` may hold as many rows as `parent` holds, or
/// as many as `starting` holds where that is more: each occurrence in the parent matches one
/// occurrence in `list`.
fn beyond<'a>(
    list: &'a [(String, String)],
    parent: &[(String, String)],
    starting: &[Line],
) -> Vec<&'a (String, String)> {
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
    let mut lacked = Vec::new();
    for row in list {
        match free.get_mut(&(row.0.as_bytes(), row.1.as_bytes())) {
            Some(count) if *count > 0 => *count -= 1,
            _ => lacked.push(row),
        }
    }
    lacked
}

/// `gained` returns one fault line per row of `list` that the first parent neither lists nor
/// holds, the rows of [`beyond`]: a row enters only for a line that the parent's tree already
/// holds as a starting line at that path, once for each occurrence. `parent` is the first
/// parent's list and `starting` the starting lines of its tree, each with its path. A line
/// shows the row's path and its line within
/// [`SHOWN`] bytes each, as a fault of the tree does, and is charged to `room`, the room of the
/// fault lines that the run holds.
///
/// # Errors
///
/// `gained` returns [`Spent::Room`] where `room` does not hold the lines.
pub fn gained(
    list: &[(String, String)],
    parent: &[(String, String)],
    starting: &[Line],
    room: &mut u64,
) -> Result<Vec<String>, Spent> {
    let mut faults = Vec::new();
    for (path, line) in beyond(list, parent, starting) {
        let fault = format!(
            "{}: the port list holds a row that the first parent's list lacks: {}",
            preview(path.as_bytes(), SHOWN),
            preview(line.as_bytes(), SHOWN)
        );
        taken(fault.len() + LINE, room)?;
        faults.push(fault);
    }
    Ok(faults)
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
/// faults, then the lines of [`gained`] against the first parent's list and the starting lines
/// that its tree holds at the paths of the rows its list lacks, then one line per
/// shell path the commit adds relative to its first parent. For an empty chain it returns
/// `head` with its tree's faults. Each line is charged to `room`, the room of the fault lines
/// that the run holds.
///
/// # Errors
///
/// `ranged` returns the errors of [`chain`], [`read`], [`compared`], [`started`], [`rows`] and
/// [`verdict`],
/// and [`full`] where `room` does not hold a line of its own. `ranged` requires a port list in
/// each commit it judges, including `head` when the chain is empty.
pub fn ranged(
    start: Start<'_>,
    head: &str,
    base: &str,
    room: &mut u64,
) -> Result<Vec<(String, Vec<String>)>, String> {
    let commits = chain(start, head, base)?;
    let missing = || format!("the tree holds no port list at {LEFT_PATH}");
    if commits.is_empty() {
        let held = read(start, Tree::Commit(head))?;
        let list = rows(&held)?.ok_or_else(missing)?;
        return Ok(vec![(head.to_owned(), verdict(&held, &list, room)?)]);
    }
    let mut judged = Vec::new();
    // `below` lets `ranged` reuse the previous commit's `Kept` when that commit is the next
    // commit's first parent.
    let mut below: Option<(String, Kept)> = None;
    for (commit, parent) in commits {
        let held = read(start, Tree::Commit(&commit))?;
        let now = kept(&held)?;
        let list = now.list.as_ref().ok_or_else(missing)?;
        let mut faults = verdict(&held, list, room)?;
        let before = match (parent.as_deref(), below.take()) {
            (Some(parent), Some((id, tree))) if id == parent => Some(tree),
            (Some(parent), _) => {
                let parent = Tree::Commit(parent);
                Some(kept(&compared(start, parent, &now.shells)?)?)
            }
            (None, _) => None,
        };
        if let (Some(before), Some(parent)) = (before, &parent) {
            if let Some(earlier) = &before.list {
                // A row that the parent's list lacks enters only for a line that the parent's
                // tree holds at the row's path, so the comparison reads that file of the
                // parent, and no file of it for a commit whose list gains no row.
                let gains = beyond(list, earlier, &[]).into_iter();
                let paths: BTreeSet<Vec<u8>> =
                    gains.map(|(path, _)| path.as_bytes().to_vec()).collect();
                let starting = match paths.is_empty() {
                    true => Vec::new(),
                    false => started(start, Tree::Commit(parent), &paths)?,
                };
                faults.extend(gained(list, earlier, &starting, room).map_err(full)?);
            }
            for path in now.shells.difference(&before.shells) {
                let fault = format!("{}: the commit adds a shell file", preview(path, SHOWN));
                taken(fault.len() + LINE, room).map_err(full)?;
                faults.push(fault);
            }
        }
        below = Some((commit.clone(), now));
        judged.push((commit, faults));
    }
    Ok(judged)
}
