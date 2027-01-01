//! The step that holds the rows of the workload files to their files over one pushed range.
//!
//! A workload file is a `workload-*.json` directly under [`TARGETS`]. Each row of its `inputs` states
//! the SHA-256 of a listed file, and a change of that file leaves the row stale. At one commit a row is
//! in one of three states: its file holds the digest, it is stale by the line that the tool
//! `workload-inputs` gives, or the commit's workload file does not list it. The step takes the lines by a
//! call of [`committed`] in this process with no worktree and no build. It digests no file, and it reads
//! of a row its `path` alone, by which it finds the row again at another commit.
//!
//! [`stale`] makes one comparison, row by row: the state at the tip against the state that the range took
//! over. That is the state at a commit of `main` that the range brings in, where that commit changed the
//! row, and the state at the range's base otherwise. A row whose file holds its digest at the tip passes.
//! A stale row and a row that the tip does not list pass only where the range took over that very state.
//! So a push is refused for a row that its own range left stale or took away, a repair that it took back
//! among them, and a row that was stale already is listed. No word of a push says that a row is meant to
//! go: a range that takes one away is refused, also where the row's file goes with it.
//!
//! The range brings in a commit of `main` that is a merge base of the tip and `refs/remotes/origin/main`
//! and no ancestor of the range's base. That commit changed a row where the row has another state there
//! than at each merge base of that commit and the range's base.

use std::collections::{BTreeMap, BTreeSet};
use std::process::Stdio;

use crate::environ::Environ;
use crate::git::git_spawned;
use crate::json::{Value, parse_unique};
use crate::text::escaped;
use crate::tools::no_python::{SETS, STORED, Start, output};
use crate::tools::workload_inputs::committed;

const TARGETS: &str = "verification/measurement/targets/";

const MAIN: &str = "refs/remotes/origin/main";

/// The sentence behind the refused rows. No tracked file says whether a kind is sealed, so the
/// sentence states both cases and orders no recording.
pub(super) const RECORDING: &str = "record the row in the same change where the kind's entry lets a \
                                    row be recorded anew; a kind whose inputs a seal holds takes a \
                                    change of a listed file only between two seals";

/// What a refusal says of a row that the tip does not list, behind the row's path.
const GONE: &str = "the workload file lists this row no more";

/// The rows that one commit lists, each by its workload file's path and its own, with the tool's line
/// where the row is stale.
type Rows = BTreeMap<(String, String), Option<String>>;

/// The refused and the listed rows of one range, each as its workload file's path and a line.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Stale {
    /// The stale rows that the range took over.
    pub(super) held: Vec<String>,
    /// The rows that the range left stale or took away.
    pub(super) fresh: Vec<String>,
}

/// `stale` holds each row that `tip`, `base` or a commit of `main` that the range brings in lists to the
/// state that the range from `base` to `tip` took over, both ids as a ref line gives them. Where the two
/// ends of the range have the same stale rows, it lists none that passes.
///
/// # Errors
///
/// `stale` returns the reason, behind the tool's command, where the tool refuses a workload file of a
/// commit that the comparison reads: which rows the range took over is then unknown. It returns Git's
/// error where a read of a commit, of a tree's names or of the merge bases fails.
pub(super) fn stale(environ: &Environ, base: &str, tip: &str) -> Result<Stale, String> {
    let start = |args: &[&str], piped: bool| {
        git_spawned(environ, |git| {
            let input = if piped { Stdio::piped() } else { Stdio::null() };
            git.args(STORED)
                .args(args)
                .envs(SETS)
                .stdin(input)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            Ok(())
        })
    };
    let (base, tip) = (commit(&start, base)?, commit(&start, tip)?);
    let (from, now) = (rows(&start, &base)?, rows(&start, &tip)?);
    let brought = brought(&start, &base, &tip)?;
    let mut listed: BTreeSet<_> = from.keys().chain(now.keys()).collect();
    listed.extend(brought.iter().flat_map(|(main, _)| main.keys()));
    let mut stale = Stale::default();
    for row in listed {
        let state = now.get(row);
        let mut changed = brought
            .iter()
            .filter(|(main, olds)| olds.iter().all(|old| old.get(row) != main.get(row)))
            .map(|(main, _)| main.get(row));
        let taken_over = match changed.next() {
            Some(first) => first == state && changed.all(|other| other == first),
            None => from.get(row) == state,
        };
        let (workload, path) = row;
        let line = match state {
            Some(None) => continue,
            None if taken_over => continue,
            Some(Some(line)) => line.clone(),
            None => format!("{}: {GONE}", escaped(path)),
        };
        let rows = match taken_over {
            true => &mut stale.held,
            false => &mut stale.fresh,
        };
        rows.push(format!("{}: {line}", escaped(workload)));
    }
    let lines = |rows: &Rows| {
        let stale = rows.iter().filter(|(_, line)| line.is_some());
        stale
            .map(|(row, line)| (row.clone(), line.clone()))
            .collect::<Vec<_>>()
    };
    if lines(&from) == lines(&now) {
        stale.held.clear();
    }
    Ok(stale)
}

/// The rows of each workload file in the tree of the commit `id`.
fn rows(start: Start<'_>, id: &str) -> Result<Rows, String> {
    let mut rows = Rows::new();
    for workload in workloads(start, id)? {
        let refused = |reason: String| {
            let reason = format!("workload-inputs --commit {id} {workload}: {reason}");
            format!("scripts/tool.sh {}", escaped(&reason))
        };
        let lines = committed(start, id, &workload).map_err(refused)?;
        let mut lines = lines.into_iter().peekable();
        for path in paths(start, id, &workload).map_err(refused)? {
            let opening = format!("{path}: ");
            let line = lines.next_if(|line| line.starts_with(&opening));
            rows.insert((workload.clone(), path), line);
        }
        if let Some(line) = lines.next() {
            return Err(refused(format!("no row of the file has the line {line}")));
        }
    }
    Ok(rows)
}

/// The `path` of each row of the workload file, in the rows' order, which is the order of the lines that
/// [`committed`] gives. That function has held the file to its form.
fn paths(start: Start<'_>, id: &str, workload: &str) -> Result<Vec<String>, String> {
    let blob = output(start, &["cat-file", "blob", &format!("{id}:{workload}")])?;
    let member = |value: &Value, name: &str| match value {
        Value::Object(members) => members.get(name).cloned(),
        _ => None,
    };
    let read = || {
        let file = parse_unique(std::str::from_utf8(&blob).ok()?).ok()?;
        let Value::Array(inputs) = member(&file, "inputs")? else {
            return None;
        };
        let path = |row| match member(row, "path")? {
            Value::String(path) => path.to_str().map(str::to_owned),
            _ => None,
        };
        inputs.iter().map(path).collect()
    };
    read().ok_or_else(|| "a row of the workload file states no path".to_owned())
}

/// The paths of the workload files in the tree of `id`.
fn workloads(start: Start<'_>, id: &str) -> Result<Vec<String>, String> {
    let args = ["ls-tree", "-z", "--name-only", "--full-tree", id, TARGETS];
    let named = |path: &[u8]| {
        let name = path.strip_prefix(TARGETS.as_bytes());
        name.is_some_and(|name| name.starts_with(b"workload-") && name.ends_with(b".json"))
    };
    output(start, &args)?
        .split(|&byte| byte == 0)
        .filter(|path| named(path))
        .map(|path| {
            String::from_utf8(path.to_vec())
                .map_err(|_| format!("{TARGETS} holds a workload file whose name is no UTF-8"))
        })
        .collect()
}

/// The commit that `id` names, itself or through an annotated tag.
fn commit(start: Start<'_>, id: &str) -> Result<String, String> {
    let peeled = format!("{id}^{{commit}}");
    let reply = output(
        start,
        &["rev-parse", "--verify", "--end-of-options", &peeled],
    )?;
    Ok(String::from_utf8_lossy(&reply).trim_end().to_owned())
}

/// The rows of each commit of `main` that the range from `base` to `tip` brings in, beside the rows of
/// each merge base of that commit and `base`; none where this clone lists no ref of the full name
/// [`MAIN`]. A commit that shares no history with `base` is left out, since nothing shows which rows it
/// changed, so it excuses none.
fn brought(start: Start<'_>, base: &str, tip: &str) -> Result<Vec<(Rows, Vec<Rows>)>, String> {
    let listed = output(start, &["for-each-ref", "--format=%(refname)", MAIN])?;
    let mut names = listed.split(|&byte| byte == b'\n');
    if !names.any(|name| name == MAIN.as_bytes()) {
        return Ok(Vec::new());
    }
    let mut brought = Vec::new();
    for main in merge_bases(start, MAIN, tip)? {
        let olds = merge_bases(start, base, &main)?;
        if !olds.is_empty() && !olds.contains(&main) {
            let olds: Result<_, _> = olds.iter().map(|old| rows(start, old)).collect();
            brought.push((rows(start, &main)?, olds?));
        }
    }
    Ok(brought)
}

/// Each merge base of `one` and `other`, none where the two share no history: `git rev-parse
/// ONE...OTHER` prints both commits and then each merge base behind a caret.
fn merge_bases(start: Start<'_>, one: &str, other: &str) -> Result<Vec<String>, String> {
    let reply = output(start, &["rev-parse", &format!("{one}...{other}")])?;
    let reply = String::from_utf8_lossy(&reply);
    let bases = reply.lines().filter_map(|line| line.strip_prefix('^'));
    Ok(bases.map(str::to_owned).collect())
}
