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
//! shell file there. Its tree gets no verdict: [`compared`] reads of it the port list and
//! those shell paths alone, and no file of it that the comparison does not read binds the
//! range. For a commit whose list holds a row that its first parent's list lacks, [`started`]
//! reads of that parent the file at the row's path as well, by the rule, a Rust source where
//! the path names one, and no other file: a commit whose list gains no row asks nothing more
//! of its parent.

use std::collections::BTreeSet;

use super::rule::{self, Finding, LINE, SHOWN, Spent, counted, preview, spared, taken};
use super::tree::{
    Held, LEFT_PATH, Line, Start, Tree, compared, full, is_object_id, output, read, rows, started,
    verdict,
};

/// The rows of one port list: a path and a line each.
type Rows = Vec<(String, String)>;

/// `rooted` reads the header of a stored commit, the bytes that `git cat-file commit` gives
/// ahead of the first empty line: `Some(true)` where the header opens with `tree` and a whole
/// object id and names no parent, `Some(false)` where such a header names one, and `None` for
/// a reply that holds no whole header, an empty one and one cut ahead of the empty line among
/// them.
fn rooted(stored: &[u8]) -> Option<bool> {
    let end = stored.windows(2).position(|pair| pair == b"\n\n")?;
    let mut lines = stored[..end].split(|&byte| byte == b'\n');
    let tree = lines.next()?.strip_prefix(b"tree ")?;
    is_object_id(tree).then(|| !lines.any(|line| line.starts_with(b"parent ")))
}

/// `chain` lists the commits on `head`'s first-parent chain that are unreachable from `base`,
/// oldest first, each with its first parent's id. `head` and `base` are full object ids. A
/// commit with no parent is one whose stored header is whole and names none: a shallow history
/// leaves the parents of its boundary commits out, and a range that holds such a commit, or a
/// commit stored with no whole header, has no verdict.
///
/// On the base's side `chain` asks Git whether the repository is shallow and takes `false`
/// for a whole history and `true` for a shallow one. In a shallow repository it reads each
/// commit of the base's history that Git gives no parent. Where the stored header of one
/// names a parent, the history is cut there, and what the whole history holds below the cut
/// is not left out of the range. The range then has a verdict only where its oldest commit
/// descends from each such commit, so that none of its commits can stand below a cut. `chain`
/// fetches nothing and shortens no range.
///
/// # Errors
///
/// `chain` returns the errors of [`output`], an error for a reply line that is not a
/// commit id followed by parent ids, an error for a commit whose stored header names a
/// parent that the reply leaves out or is not whole, an error for a reply to the question of
/// a shallow repository that is neither word, as the reply of a Git that does not know the
/// question, an error for a shallow history in which Git names no commit without a parent
/// for the base, and an error for a base whose history is cut where a commit of the range
/// may stand below the cut.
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
        // Git gives no parent for a root commit and for a commit at the boundary of a shallow
        // history, whose parents this repository leaves out. The stored commit names them in
        // its header: a commit read by its tree alone there would pass what the comparison
        // with its first parent refuses. A reply that holds no whole header shows neither.
        if parents.is_empty() {
            let stored = output(start, &["cat-file", "commit", commit])?;
            let cause = match rooted(&stored) {
                Some(true) => None,
                Some(false) => Some("has a parent that this repository's history leaves out"),
                None => Some("is stored with no whole header, which shows no parent and no root"),
            };
            if let Some(cause) = cause {
                return Err(format!(
                    "the commit {commit} {cause}, so the range has no verdict"
                ));
            }
        }
        commits.push((
            commit.to_owned(),
            parents.first().map(|id| (*id).to_owned()),
        ));
    }
    // A shallow history may be cut on the base's side as well. What stands below a boundary
    // commit of the base's history is then no part of what the range leaves out, so a commit
    // that the whole history holds below the base is listed here. A listed commit that
    // descends from each such boundary commit cannot stand below one, and each listed commit
    // descends from the oldest.
    if let Some((oldest, _)) = commits.first() {
        // Git answers `true` or `false`. Another reply shows neither a whole history nor a
        // cut one, and a shallow history in which no commit of the base's stands without a
        // parent shows no place where it could be cut.
        let shallow = output(start, &["rev-parse", "--is-shallow-repository"])?;
        let mut cut = Vec::new();
        let ends = match shallow.trim_ascii() {
            b"false" => Vec::new(),
            b"true" => {
                let ends = output(start, &["rev-list", "--max-parents=0", base])?;
                if ends.trim_ascii().is_empty() {
                    return Err(format!(
                        "git rev-list --max-parents=0: the reply names no commit at which the \
                         history of the base {base} ends, so the range has no verdict"
                    ));
                }
                ends
            }
            _ => {
                return Err(
                    "git rev-parse --is-shallow-repository: the reply is neither `true` nor \
                     `false`, so the range has no verdict"
                        .to_owned(),
                );
            }
        };
        let form = || "git rev-list --max-parents=0: a line has another form".to_owned();
        for end in std::str::from_utf8(&ends).map_err(|_| form())?.lines() {
            if !is_object_id(end.as_bytes()) {
                return Err(form());
            }
            match rooted(&output(start, &["cat-file", "commit", end])?) {
                Some(true) => {}
                Some(false) => cut.push(end),
                None => {
                    return Err(format!(
                        "the commit {end} is stored with no whole header, which shows no \
                         parent and no root, so the range has no verdict"
                    ));
                }
            }
        }
        let above = format!("^{oldest}");
        let mut args = vec!["rev-list", "--max-count=1"];
        args.extend(cut.iter().copied());
        args.push(&above);
        if !cut.is_empty() && !output(start, &args)?.is_empty() {
            return Err(format!(
                "the history of the base {base} is cut in this repository, and the commit \
                 {oldest} may stand below the cut, so the range has no verdict: fetch the \
                 base's history and run again"
            ));
        }
    }
    Ok(commits)
}

/// The key of a row or of a starting line: the bytes of its path and of its line.
type Key<'a> = (&'a [u8], &'a [u8]);

/// `keys` gives the key of each row of `rows`, in the rows' order.
fn keys(rows: &[(String, String)]) -> impl Iterator<Item = Key<'_>> {
    rows.iter()
        .map(|(path, line)| (path.as_bytes(), line.as_bytes()))
}

/// `written` returns one fault line per row of `rows`, in their order. A line shows the row's
/// path and its line within [`SHOWN`] bytes each, as a fault of the tree does, and is charged
/// to `room`, the room of the fault lines that the run holds. The place of each line in the
/// list is reserved ahead of its charge and its push, by a reservation that can fail.
///
/// # Errors
///
/// `written` returns [`Spent::Room`] where `room` does not hold the lines, and where the
/// allocator refuses the place of a line in the list.
fn written<'a>(rows: impl Iterator<Item = Key<'a>>, room: &mut u64) -> Result<Vec<String>, Spent> {
    let mut faults = Vec::new();
    for (path, line) in rows {
        let fault = format!(
            "{}: the port list holds a row that the first parent's list lacks: {}",
            preview(path, SHOWN),
            preview(line, SHOWN)
        );
        faults.try_reserve(1).map_err(|_| Spent::Room)?;
        taken(fault.len() + LINE, room)?;
        faults.push(fault);
    }
    Ok(faults)
}

/// `gained` returns one fault line per row of `list` that `parent` lacks. Each occurrence in
/// `parent` matches one occurrence in `list`. A line shows the row's path and its line within
/// [`SHOWN`] bytes each, as a fault of the tree does, and is charged to `room`, the room of the
/// fault lines that the run holds. The count of the rows of `parent` is a list of [`counted`],
/// charged to `spare`, the room of the lists read from port lists. `gained` compares the two
/// lists alone, as for a first parent whose tree holds no starting line: [`beyond`] is the
/// comparison that reads the parent's tree as well.
///
/// # Errors
///
/// `gained` returns [`Spent::Room`] where `room` does not hold the lines, and [`Spent::Listed`]
/// where `spare` does not hold the count.
pub fn gained(
    list: &[(String, String)],
    parent: &[(String, String)],
    spare: &mut usize,
    room: &mut u64,
) -> Result<Vec<String>, Spent> {
    let mut free = counted(keys(parent), spare).ok_or(Spent::Listed)?;
    written(keys(list).filter(|row| !spared(&mut free, row)), room)
}

/// `beyond` returns one fault line per row of `list` beyond those the first parent allows, in
/// the list's order: a row enters only for a line that the parent's tree already holds as a
/// starting line at that path. `parent` is the first parent's list. `held` reads the starting
/// lines that the parent's tree holds in the files at the paths it is asked for, each line with
/// its path, and charges the list it returns to the room it is given, as [`started`] does. Of
/// one path and line, `list` may hold as many rows as `parent` holds, or as many as the
/// parent's tree holds starting lines where that is more: the greater of the two counts and not
/// their sum, since a row of the parent's list stands for one line of its tree.
///
/// `beyond` counts the rows of `parent` once, as [`gained`] does. Where `parent` holds a row
/// for each row of `list`, it asks `held` nothing, holds no other list and returns no line.
/// Where `parent` lacks a row, `beyond` asks `held` once, for the paths of the rows that
/// `parent` lacks, ascending and each once. It then holds five lists, each charged to `spare`,
/// the room of the lists read from port lists: the count of the rows of `parent`, a list of
/// [`counted`]; the rows that `parent` lacks and their paths, which grow through
/// [`rule::kept`]; the starting lines that `held` returns, which `held` charges as it keeps
/// each; and the count of those lines, a list of [`counted`]. The fault lines are charged to
/// `room`, as [`written`] charges them.
///
/// # Errors
///
/// `beyond` returns the error of `held`, and [`full`] where `room` does not hold the lines,
/// where the allocator refuses the place of a line in their list, or where
/// `spare` does not hold the lists.
pub fn beyond(
    list: &[(String, String)],
    parent: &[(String, String)],
    held: impl FnOnce(&[&[u8]], &mut usize) -> Result<Vec<Line>, String>,
    spare: &mut usize,
    room: &mut u64,
) -> Result<Vec<String>, String> {
    let listed = || full(Spent::Listed);
    let mut free = counted(keys(parent), spare).ok_or_else(listed)?;
    let mut lacked = Vec::new();
    for row in keys(list).filter(|row| !spared(&mut free, row)) {
        rule::kept(&mut lacked, row, spare).ok_or_else(listed)?;
    }
    if lacked.is_empty() {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    for (path, _) in &lacked {
        rule::kept(&mut paths, *path, spare).ok_or_else(listed)?;
    }
    paths.sort_unstable();
    paths.dedup();
    let starting = held(&paths, spare)?;
    let lines = starting
        .iter()
        .map(|(path, line)| (path.as_slice(), line.as_slice()));
    let mut more = counted(lines, spare).ok_or_else(listed)?;
    // A row of the parent's list stands for one line of its tree, so a line of the tree lets
    // a row enter only beyond the parent's own rows of that path and line.
    for row in keys(parent) {
        spared(&mut more, &row);
    }
    let faulted = lacked.into_iter().filter(|row| !spared(&mut more, row));
    written(faulted, room).map_err(full)
}

/// `ranged` retains `Kept` for first-parent comparisons.
struct Kept {
    list: Option<Rows>,
    /// The bytes that the rows of `list` took of the room they were read into.
    charge: usize,
    shells: BTreeSet<Vec<u8>>,
}

fn kept(held: &Held, spare: &mut usize) -> Result<Kept, String> {
    let shells = held.found.iter().filter_map(|finding| match finding {
        Finding::Shell(path) => Some(path.clone()),
        _ => None,
    });
    let before = *spare;
    Ok(Kept {
        list: rows(held, spare)?,
        charge: before - *spare,
        shells: shells.collect(),
    })
}

/// `ranged` returns each commit of [`chain`], oldest first, with its faults: the tree's rule
/// faults, then the lines of [`beyond`] against the first parent's list and the starting lines
/// that its tree holds at the paths of the rows its list lacks, then one line per
/// shell path the commit adds relative to its first parent. For an empty chain it returns
/// `head` with its tree's faults. Each line is charged to `room`, the room of the fault lines
/// that the run holds. `most` is the room of the lists read from port lists for each commit,
/// which a run sets to the rule's `LISTED`: it holds the rows of the commit's list, the view and
/// the count of its verdict, the rows of its first parent's list, though an earlier turn read
/// them, and the lists that [`beyond`] makes: the count of them and, for a commit whose list
/// holds a row that they lack, the lists of that row's comparison, the parent's starting lines
/// at the row's path among them. The rows of a first parent
/// that an earlier turn read are charged first, ahead of the commit's own lists, so the lists
/// held at one time stay within the room.
///
/// # Errors
///
/// `ranged` returns the errors of [`chain`], [`read`], [`compared`], [`started`], [`rows`] and
/// [`verdict`],
/// and [`full`] where `room` does not hold a line of its own or a commit's room does not hold
/// its lists. `ranged` requires a port list in
/// each commit it judges, including `head` when the chain is empty.
/// It returns [`full`] as well where the allocator refuses the places of the lines of
/// [`beyond`] among a commit's faults.
pub fn ranged(
    start: Start<'_>,
    head: &str,
    base: &str,
    most: usize,
    room: &mut u64,
) -> Result<Vec<(String, Vec<String>)>, String> {
    let commits = chain(start, head, base)?;
    let missing = || format!("the tree holds no port list at {LEFT_PATH}");
    if commits.is_empty() {
        let held = read(start, Tree::Commit(head))?;
        let mut spare = most;
        let list = rows(&held, &mut spare)?.ok_or_else(missing)?;
        let faults = verdict(&held, &list, &mut spare, room)?;
        return Ok(vec![(head.to_owned(), faults)]);
    }
    let mut judged = Vec::new();
    // `below` lets `ranged` reuse the previous commit's `Kept` when that commit is the next
    // commit's first parent.
    let mut below: Option<(String, Kept)> = None;
    for (commit, parent) in commits {
        // The rows of a first parent kept from the turn before are charged to this commit's
        // room ahead of its own lists, so the lists held never pass the room, and a commit
        // kept from that turn that is no first parent of this one is let go here.
        let mut spare = most;
        let earlier = match below.take() {
            Some((id, tree)) if parent.as_deref() == Some(id.as_str()) => {
                let left = spare.checked_sub(tree.charge);
                spare = left.ok_or_else(|| full(Spent::Listed))?;
                Some(tree)
            }
            _ => None,
        };
        let held = read(start, Tree::Commit(&commit))?;
        let now = kept(&held, &mut spare)?;
        let list = now.list.as_ref().ok_or_else(missing)?;
        let mut faults = verdict(&held, list, &mut spare, room)?;
        let before = match (parent.as_deref(), earlier) {
            (_, Some(tree)) => Some(tree),
            (Some(parent), None) => {
                let parent = Tree::Commit(parent);
                Some(kept(&compared(start, parent, &now.shells)?, &mut spare)?)
            }
            (None, None) => None,
        };
        if let (Some(before), Some(parent)) = (before, &parent) {
            if let Some(earlier) = &before.list {
                // A row that the parent's list lacks enters only for a line that the parent's
                // tree holds at the row's path, so the comparison reads that file of the
                // parent, and no file of it for a commit whose list gains no row.
                let lines = |paths: &[&[u8]], spare: &mut usize| {
                    started(start, Tree::Commit(parent), paths, spare)
                };
                // The lines of the comparison take their places among the commit's faults
                // behind a reservation that can fail.
                let over = beyond(list, earlier, lines, &mut spare, room)?;
                let reserved = faults.try_reserve(over.len());
                reserved.map_err(|_| full(Spent::Room))?;
                faults.extend(over);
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

#[cfg(test)]
mod tests {
    use super::rooted;
    use super::{Spent, gained};

    /// The place of a fault line in the list of a comparison stands behind a reservation that
    /// can fail. A list of 129 rows that its first parent lacks gives 129 lines, and the list
    /// of the lines grows from 128 places to 256. The limit refuses a request above the bytes
    /// of 128 places, so it refuses that growth alone: each line and each of its two previews
    /// is shorter, both rooms hold every byte, and 128 rows under the same limit give their 128
    /// lines. The comparison ends with the cause of a spent room. A writer that pushes a line
    /// with no reservation ends the test executable at the refused growth.
    #[test]
    fn a_refused_growth_of_a_comparison_s_fault_list_is_a_spent_room() {
        let rows: Vec<(String, String)> = (0..129)
            .map(|at| {
                (
                    format!("src/{at}.rs"),
                    "    plant(\"exec python3\");".to_owned(),
                )
            })
            .collect();
        let limit = 128 * size_of::<String>();
        let compared = |rows: &[(String, String)]| {
            let (mut spare, mut room) = (usize::MAX, u64::MAX);
            crate::heap::limited(limit, || gained(rows, &[], &mut spare, &mut room))
        };
        assert_eq!(compared(&rows[..128]).map(|lines| lines.len()), Ok(128));
        assert_eq!(compared(&rows), Err(Spent::Room));
    }

    /// A stored commit counts as a root only behind a whole header: the `tree` line with a
    /// whole id, no `parent` line and the empty line that ends the header. A header that names
    /// a parent is no root, whatever the message behind it holds. A reply that ends ahead of
    /// the empty line gives no reading: an empty one, the `tree` line alone, a header with no
    /// end, and one whose `tree` line holds an id of 39 digits. A reader that takes each reply
    /// without a `parent` line for a root's reads those four as roots.
    #[test]
    fn a_stored_commit_is_a_root_only_behind_a_whole_header_that_names_no_parent() {
        let id = "a".repeat(40);
        let tree = format!("tree {id}\n");
        let people = "author a <a@b> 1 +0000\ncommitter a <a@b> 1 +0000\n";
        let read = |stored: String| rooted(stored.as_bytes());
        assert_eq!(
            read(format!("{tree}{people}\nparent of none\n")),
            Some(true)
        );
        assert_eq!(
            read(format!("{tree}parent {id}\n{people}\nchild\n")),
            Some(false)
        );
        assert_eq!(read(String::new()), None);
        assert_eq!(read(tree.clone()), None);
        assert_eq!(read(format!("{tree}{people}")), None);
        assert_eq!(read(format!("tree {}\n{people}\nroot\n", &id[..39])), None);
    }
}
