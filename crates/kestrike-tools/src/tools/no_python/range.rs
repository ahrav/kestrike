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
//! reads of that parent the file at the row's path as well, where the parent's listing holds one,
//! by the rule, a Rust source where the path names one, and no other file: a commit whose list
//! gains no row asks nothing more of its parent.

use std::collections::BTreeSet;

use super::rule::{self, Finding, LINE, SHOWN, Spent, counted, preview, spared, taken};
use super::tree::{
    Held, LEFT_PATH, Line, Start, Tree, compared, full, headers, is_object_id, output, read, rows,
    started, verdict,
};

/// The rows of one port list: a path and a line each.
type Rows = Vec<(String, String)>;

/// One listing of a range: the reply as Git gave it, and each commit that it lists with the
/// id of its first parent.
type Listed = (Vec<u8>, Vec<(String, Option<String>)>);

/// `rooted` reads a stored commit, the bytes that `git cat-file commit` gives, or what
/// [`headers`] keeps of it, which reads alike: `Some(true)` where the header, the bytes ahead
/// of the first empty line, opens with `tree` and a whole object id and names no parent,
/// `Some(false)` where such a header names one, and `None` for a commit that holds no whole
/// header, an empty one and one cut ahead of the empty line among them.
fn rooted(stored: &[u8]) -> Option<bool> {
    let end = stored.windows(2).position(|pair| pair == b"\n\n")?;
    let mut lines = stored[..end].split(|&byte| byte == b'\n');
    let tree = lines.next()?.strip_prefix(b"tree ")?;
    is_object_id(tree).then(|| !lines.any(|line| line.starts_with(b"parent ")))
}

/// `chain` lists the commits on `head`'s first-parent chain that are unreachable from `base`,
/// oldest first, each with its first parent's id. `head` and `base` are full object ids.
/// A list that holds a commit is held whole: it ends at `head`, and the first parent of each
/// commit behind the oldest is the commit listed ahead of it, the first of the parents that
/// a merge's line lists. The first parent of the oldest commit stands outside a whole list,
/// so `base` reaches it: `chain` asks the listing's own question of that parent as a count,
/// the commits on its first-parent chain that `base` does not reach, and `0` says that the
/// list lost no commit ahead of its oldest. An empty list is returned as it is: [`ranged`]
/// asks Git whether `base` reaches `head` before it takes the list for that.
/// `chain` reads the stored header of a commit only where Git lists the commit with no
/// parent, in the range and, in a shallow repository, in the base's history: it checks the
/// header of no other commit. Such a commit has no parent where that header is whole and
/// names none. A shallow history leaves the parents of its boundary commits out, so a range
/// that holds a listed commit whose header names a parent, or one whose header is not
/// whole, has no verdict.
///
/// For a range that holds a commit, `chain` asks Git on the base's side whether the
/// repository is shallow and takes `false` for a whole history and `true` for a shallow one.
/// In a shallow repository it reads each commit of the base's history that Git gives no
/// parent. Where the stored header of one names a parent, the history is cut there, and what
/// the whole history holds below the cut may no longer be excluded by the base walk. The
/// range then has a verdict only where its oldest commit descends from each such commit, so
/// that none of its commits can stand below a cut. Git answers that as a count of the commits
/// that such a commit reaches and the oldest commit does not: `0` is descent, and a reply of
/// nothing is no answer. `chain` fetches nothing and shortens no
/// range. One child gives every such commit of the base's history, each as [`headers`]
/// keeps it.
///
/// A range that holds a commit is listed twice, and both listings are held to the same
/// checks of their lines' form and of their chain. A line is a commit's id and the ids of
/// its parents, and a listing that holds a line ends with a line feed: one that ends with
/// another byte lost its end. The first listing says whether the range
/// holds a commit, so that a range that holds none asks nothing of the base's side. The
/// second is taken behind the read of that side, the question of a shallow repository, the
/// commits at which the base's history ends and their headers. Where the two replies differ
/// in a byte, a parent of a merge behind its first among them,
/// the history changed while `chain` ran, as where a fetch deepens it, and the range has no
/// verdict: a list taken ahead of that read could hold a commit from below a cut that the
/// read no longer finds, and that commit would be judged. A change of the history that
/// leaves both replies as they are, behind the second among them, is outside what the
/// comparison holds.
///
/// Two replies have no mark of their end: the list of the commits at which the base's
/// history ends, here, and the listing of a tree, which [`read`] takes. A listing of a tree
/// that is cut at a record's end is read as whole. The list of those commits is held to a
/// second answer of Git, the count of the same commits: a list that lost a line names
/// fewer of them than Git counts, and the range has no verdict. A count that comes short by
/// the same commits agrees with such a list and is outside what the comparison holds.
/// `chain` refuses a listing of the range that lost some of
/// its lines and still holds a commit. One that lost every line is returned as an empty
/// list, which [`ranged`] has Git confirm. `chain` claims no guard against a Git that
/// answers falsely, and none against its caches: Git may read a commit's parents from its
/// commit-graph file, which the rule trusts as it trusts the object store.
///
/// # Errors
///
/// `chain` returns the errors of [`output`], an error for a reply line that is not a
/// commit id followed by parent ids, an error for a listing that holds a byte and does not
/// end with a line feed, an error for a list that holds a commit and does not
/// end at `head` or names a commit whose first parent is not the commit listed ahead of it,
/// an error for a list whose oldest commit names a first parent that `base` does not reach,
/// an error for a second listing of the range that differs from the first,
/// an error for a commit that the listing of the range gives with no parent and whose
/// header names one or is not whole, an error for a line that is not one commit id in the
/// list of the commits at which a shallow base's history ends, an error for such a list
/// that names another count of commits than Git gives of them, an error for such a commit
/// whose header is not whole, an error for a reply to the question of
/// a shallow repository that is neither word, as the reply of a Git that does not know the
/// question, an error for a shallow history in which Git names no commit without a parent
/// for the base, an error for a count of another form than digits, and an error for a base
/// whose history is cut where a commit of the range
/// may stand below the cut. It returns the errors of the batch that reads the stored
/// headers as well: a child that fails or gives no sign within the tool's wait, and a reply
/// that is not the commit asked for with its bytes.
pub fn chain(
    start: Start<'_>,
    head: &str,
    base: &str,
) -> Result<Vec<(String, Option<String>)>, String> {
    let excluded = format!("^{base}");
    // Each question of `chain` that names a commit ends its revisions with `--`: without it
    // Git refuses an operand that names a commit and a file of the working directory alike.
    let args = [
        "rev-list",
        "--first-parent",
        "--parents",
        "--reverse",
        head,
        &excluded,
        "--",
    ];
    // Git lists the range in answer to this one question, which a range that holds a commit
    // is asked twice. Each answer is the reply as Git gave it and the commits it lists.
    let listed = || -> Result<Listed, String> {
        let reply = output(start, &args)?;
        let other = || "git rev-list --first-parent --parents: a line has another form".to_owned();
        // A line feed ends each line of a whole reply, so a reply that ends with another byte
        // lost its end: the bytes of its last line, or that line feed alone.
        if reply.last().is_some_and(|&byte| byte != b'\n') {
            return Err(other());
        }
        let text = std::str::from_utf8(&reply).map_err(|_| other())?;
        let mut commits = Vec::new();
        for line in text.lines() {
            // The commit's id is checked ahead of its parents, and each parent as it is taken:
            // a line of another form is refused with no list of its fields held.
            let whole = |id: &&str| is_object_id(id.as_bytes());
            let mut ids = line.split(' ');
            let commit = ids.next().filter(whole).ok_or_else(other)?;
            let first = ids.next();
            if !(first.as_ref().is_none_or(whole) && ids.all(|id| whole(&id))) {
                return Err(other());
            }
            commits.push((commit.to_owned(), first.map(str::to_owned)));
        }
        // Git lists a first-parent chain, oldest first, so a whole list ends at the head and
        // each commit behind the oldest names the one ahead of it as its first parent. A reply
        // that lost its last lines ends below the head, and its commits would be judged without
        // the newest.
        let joined = |pair: &[(String, Option<String>)]| pair[1].1.as_ref() == Some(&pair[0].0);
        let ended = commits.last().is_none_or(|(tip, _)| tip == head);
        if !(ended && commits.windows(2).all(joined)) {
            return Err(format!(
                "git rev-list --first-parent --parents: the list is no first-parent chain that \
                 ends at {head}, so the range has no verdict"
            ));
        }
        Ok((reply, commits))
    };
    // The first listing says whether the range holds a commit: a range that holds none asks
    // nothing of the base's side.
    let (reply, commits) = listed()?;
    // A shallow history may be cut on the base's side as well. What stands below a boundary
    // commit of the base's history is then no part of what the range leaves out, so a commit
    // that the whole history holds below the base is listed here. A listed commit that
    // descends from each such boundary commit cannot stand below one, and each listed commit
    // descends from the oldest.
    if let Some((oldest, below)) = commits.first() {
        // Git answers a question about the range as a count, which a reply of nothing does
        // not answer: the digits of the count, with the line feed behind them aside.
        let count = |args: &[&str]| {
            let mut count = output(start, args)?;
            count.pop_if(|byte| *byte == b'\n');
            if count.is_empty() || !count.iter().all(u8::is_ascii_digit) {
                return Err(
                    "git rev-list --count: the reply is no count, so the range has no verdict"
                        .to_owned(),
                );
            }
            Ok(count)
        };
        // Git answers `true` or `false` on a line of its own. Another reply, one with more
        // behind that line among them, shows neither a whole history nor a cut one, and a
        // shallow history in which no commit of the base's stands without a parent shows no
        // place where it could be cut.
        let shallow = output(start, &["rev-parse", "--is-shallow-repository"])?;
        let mut cut = Vec::new();
        let ends = match shallow.strip_suffix(b"\n").unwrap_or(&shallow) {
            b"false" => Vec::new(),
            b"true" => {
                let ends = output(start, &["rev-list", "--max-parents=0", base, "--"])?;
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
        // The reply is held whole, as the tool's `output` gives it. Each line is then
        // checked as it is taken, so no id is kept behind the first line of another form.
        let form = || "git rev-list --max-parents=0: a line has another form".to_owned();
        let ids = std::str::from_utf8(&ends)
            .map_err(|_| form())?
            .lines()
            .map(|id| is_object_id(id.as_bytes()).then_some(id).ok_or_else(form))
            .collect::<Result<Vec<&str>, String>>()?;
        // The reply that names those commits has no mark of its end, and one that lost a
        // line names a commit less: the cut at that commit would go unread, and a commit
        // below it could be judged. Git counts the same commits in a second answer, and a
        // list of another count gives the range no verdict. A history that is whole names
        // none and asks for no count.
        let counts = ["rev-list", "--count", "--max-parents=0", base, "--"];
        if !ids.is_empty() && count(&counts)? != ids.len().to_string().as_bytes() {
            return Err(format!(
                "git rev-list --max-parents=0: Git counts another number than the {} that the \
                 list names of the commits at which the history of the base {base} ends, so \
                 the range has no verdict",
                ids.len()
            ));
        }
        // One child gives every such commit, each within the bound of a stored header. A
        // history that is whole names none, and no child starts for it.
        let stored = match ids.is_empty() {
            true => Vec::new(),
            false => headers(start, &ids)?,
        };
        for (end, stored) in ids.iter().zip(stored) {
            match rooted(&stored) {
                Some(true) => {}
                Some(false) => cut.push(*end),
                None => {
                    return Err(format!(
                        "the commit {end} is stored with no whole header, which shows no \
                         parent and no root, so the range has no verdict"
                    ));
                }
            }
        }
        // The range is listed again behind the read of the base's side, and the two replies
        // are one where the history stood still between them. A history that a fetch deepens
        // while this function runs gives another reply: the first could hold a commit from
        // below a cut that the read no longer finds, so the range has no verdict. The
        // replies are compared whole, each parent of a merge among their bytes.
        if listed()?.0 != reply {
            return Err(format!(
                "git rev-list --first-parent --parents: the list of the range {base}..{head} \
                 changed while the history of its base was read, so the range has no verdict: \
                 run again"
            ));
        }
        // Whether Git counts no commit: `true` for a count of `0`.
        let none = |args: &[&str]| count(args).map(|count| count == b"0");
        // No commit that a cut commit reaches and the oldest commit does not: the oldest
        // commit descends from each cut commit.
        let above = format!("^{oldest}");
        let mut args = vec!["rev-list", "--count"];
        args.extend(cut.iter().copied());
        args.extend([above.as_str(), "--"]);
        if !cut.is_empty() && !none(&args)? {
            return Err(format!(
                "the history of the base {base} is cut in this repository, and the commit \
                 {oldest} may stand below the cut, so the range has no verdict: fetch the \
                 base's history and run again"
            ));
        }
        // A reply that lost its first lines is a shorter chain that ends at the head, and no
        // tree of the commits it lost would be judged. The first parent of the oldest listed
        // commit stands on the head's first-parent chain, so it is a commit of the range
        // unless the base reaches it: Git counts the commits on that parent's own
        // first-parent chain that the base does not reach.
        if let Some(parent) = below {
            let asked = [
                "rev-list",
                "--count",
                "--first-parent",
                parent,
                &excluded,
                "--",
            ];
            if !none(&asked)? {
                return Err(format!(
                    "git rev-list --first-parent --parents: the list lacks {parent}, the \
                     first parent of its oldest commit, which the base {base} does not \
                     reach, so the range has no verdict"
                ));
            }
        }
    }
    // Git gives no parent for a root commit and for a commit at the boundary of a shallow
    // history, whose parents this repository leaves out. The stored commit names them in
    // its header: a commit read by its tree alone there would pass what the comparison
    // with its first parent refuses. A reply that holds no whole header shows neither.
    // The header is read within a bound, and the commit's message is not held. The base's
    // side is read ahead of this: with the base's history whole, Git may list no such
    // commit, so a range that is cut on both sides ends with the line that asks for it.
    for (commit, _) in commits.iter().filter(|(_, parent)| parent.is_none()) {
        let stored = headers(start, &[commit])?.concat();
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
/// that its tree holds at the paths of the rows its list lacks, then one line per shell path
/// the commit adds relative to its first parent. For an empty chain it asks Git whether `base`
/// reaches `head`, since a reply that lost every line of a range is empty as well, and returns
/// `head` with its tree's faults where Git confirms it. Each line is charged to `room`, the
/// room of the fault lines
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
/// [`verdict`], an error for an empty chain where Git fails or does not confirm that `base`
/// reaches `head`,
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
        // The empty list is taken for a base that reaches the head, so Git confirms that it
        // does: with status 1 it says that the head is no ancestor of the base.
        output(start, &["merge-base", "--is-ancestor", head, base]).map_err(|error| {
            format!(
                "Git lists no commit of the range and does not confirm that the base {base} \
                 reaches {head}, so the range has no verdict: {}",
                error.trim_end()
            )
        })?;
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
    use crate::tools::no_python::tree::header;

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

    /// What `header` keeps of a stored commit reads to `rooted` as the whole commit does, and
    /// is its first line and at most ten bytes more, whatever the commit holds. The root here
    /// holds a signature of 4,000 lines in its header and a message of a megabyte whose last
    /// line opens with `parent`; the child names a parent ahead of the same signature. What is
    /// kept of each is written by hand. A reader that holds a header within a count of bytes
    /// and cuts a longer one keeps no whole header of the root, and one that keeps a header
    /// whole keeps the signature. The other five commits hold no whole header or no whole id,
    /// the last in a first line longer than the bound on it.
    #[test]
    fn what_is_kept_of_a_stored_commit_tells_a_root_within_a_bound() {
        let id = "a".repeat(40);
        let signed = format!(
            "author a <a@b> 1 +0000\ngpgsig -----BEGIN-----\n{}",
            " a line of the signature\n".repeat(4_000)
        );
        let message = format!("{}\nparent of none\n", "m".repeat(1 << 20));
        let kept = |stored: &str| header(&mut stored.as_bytes()).expect("a slice reads");
        let root = format!("tree {id}\n{signed}\n{message}");
        assert_eq!(kept(&root), format!("tree {id}\n\n").into_bytes());
        let child = format!("tree {id}\nparent {id}\n{signed}\n{message}");
        assert_eq!(kept(&child), format!("tree {id}\nparent \n\n").into_bytes());
        assert_eq!(rooted(&kept(&root)), Some(true));
        assert_eq!(rooted(&kept(&child)), Some(false));
        for stored in [
            String::new(),
            format!("tree {id}"),
            format!("tree {id}\nparent {id}\n{signed}"),
            format!("tree {}\n{signed}\nroot\n", &id[..39]),
            format!("tree {id}{id}\n\nroot\n"),
        ] {
            assert_eq!(rooted(&kept(&stored)), None, "{:?}", stored.get(..90));
            assert_eq!(rooted(stored.as_bytes()), None, "{:?}", stored.get(..90));
        }
    }
}
