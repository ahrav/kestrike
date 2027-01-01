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
//! Where the tool refuses a workload file at a commit, the rows that the commit lists are unknown. That
//! fails the push at the tip and at a base that `main` does not hold. At a commit that `main` holds it
//! excuses no row, and the push goes on with a line that names the commit where the tool takes the tip's
//! file: every branch cut there has that base, and the change that repairs the file has to pass.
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

/// The rows that one workload file lists at one commit, each by its path, with the tool's line where the
/// row is stale.
type Rows = BTreeMap<String, Option<String>>;

/// The workload files of one commit, each with its rows or with the tool's refusal behind its command.
type Files = BTreeMap<String, Result<Rows, String>>;

static NO_ROWS: Rows = Rows::new();

/// The workload files of each commit of `main` that a range brings in, beside those at each merge base of
/// that commit and the range's base.
type Brought = Vec<(Files, Vec<Files>)>;

/// The refused and the listed rows of one range, each as its workload file's path and a line.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Stale {
    /// The stale rows that the range took over.
    pub(super) held: Vec<String>,
    /// The rows that the range left stale or took away.
    pub(super) fresh: Vec<String>,
    /// The refusals of the tool at commits that `main` holds, each behind its command.
    pub(super) unknown: BTreeSet<String>,
}

/// `stale` holds each row that `tip`, `base` or a commit of `main` that the range brings in lists to the
/// state that the range from `base` to `tip` took over, both ids as a ref line gives them. Where the two
/// ends of the range have the same stale rows, it lists none that passes. Where neither end has a workload
/// file, it finds no row and reads nothing of `main`.
///
/// # Errors
///
/// `stale` returns the reason, behind the tool's command, where the tool refuses a workload file of the
/// tip, one of a base that `main` does not hold, or one of a commit of `main` that the tip lacks. It
/// returns Git's error where a read of a commit, of a tree's names or of the merge bases fails.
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
    let (from, now) = (files(&start, &base)?, files(&start, &tip)?);
    if from.is_empty() && now.is_empty() {
        return Ok(Stale::default());
    }
    let (base_on_main, brought) = of_main(&start, &base, &tip)?;
    let mut commits = vec![(&now, false), (&from, base_on_main)];
    for (main, olds) in &brought {
        commits.extend(olds.iter().chain([main]).map(|files| (files, true)));
    }
    let mut stale = Stale::default();
    let workloads: BTreeSet<_> = commits.iter().flat_map(|(files, _)| files.keys()).collect();
    for workload in workloads {
        for (files, on_main) in &commits {
            if let Some(Err(refusal)) = files.get(workload) {
                if !on_main || !now.contains_key(workload) {
                    return Err(refusal.clone());
                }
                stale.unknown.insert(refusal.clone());
            }
        }
        let now = rows(&now, workload).unwrap_or(&NO_ROWS);
        let brought: Vec<_> = (brought.iter())
            .filter_map(|(main, olds)| {
                let olds: Option<Vec<_>> = olds.iter().map(|old| rows(old, workload)).collect();
                Some((rows(main, workload)?, olds?))
            })
            .collect();
        for (line, taken_over) in compared(now, rows(&from, workload), &brought) {
            let rows = match taken_over {
                true => &mut stale.held,
                false => &mut stale.fresh,
            };
            rows.push(format!("{}: {line}", escaped(workload)));
        }
    }
    if lines(&from) == lines(&now) {
        stale.held.clear();
    }
    Ok(stale)
}

/// The rows of `workload` in `files`, none where no such file stands there, and `None` where the tool
/// refuses it.
fn rows<'a>(files: &'a Files, workload: &str) -> Option<&'a Rows> {
    files
        .get(workload)
        .map_or(Some(&NO_ROWS), |rows| rows.as_ref().ok())
}

/// The stale rows of `files`, each with its line.
fn lines(files: &Files) -> Vec<(&String, &String, &String)> {
    let rows = files.iter().flat_map(|(workload, rows)| {
        let rows = rows.iter().flatten();
        rows.map(move |(path, line)| Some((workload, path, line.as_ref()?)))
    });
    rows.flatten().collect()
}

/// The line of each row of one workload file that is stale at the tip or gone from it, and whether the
/// range took that state over. `now` and `from` are the rows at the tip and at the range's base, and
/// `brought` those at each commit of `main` that the range brings in, beside those at the merge bases of
/// that commit and the range's base. A `from` of `None` is unknown and excuses nothing. A row that is
/// gone as the range took it over gives no line.
fn compared(
    now: &Rows,
    from: Option<&Rows>,
    brought: &[(&Rows, Vec<&Rows>)],
) -> Vec<(String, bool)> {
    let mut paths: BTreeSet<_> = now
        .keys()
        .chain(from.iter().flat_map(|from| from.keys()))
        .collect();
    paths.extend(brought.iter().flat_map(|(main, _)| main.keys()));
    let mut found = Vec::new();
    for path in paths {
        let state = now.get(path);
        let mut changed = brought
            .iter()
            .filter(|(main, olds)| olds.iter().all(|old| old.get(path) != main.get(path)))
            .map(|(main, _)| main.get(path));
        let taken_over = match changed.next() {
            Some(first) => first == state && changed.all(|other| other == first),
            None => from.is_some_and(|from| from.get(path) == state),
        };
        match state {
            Some(None) => {}
            None if taken_over => {}
            Some(Some(line)) => found.push((line.clone(), taken_over)),
            None => found.push((format!("{}: {GONE}", escaped(path)), false)),
        }
    }
    found
}

/// The workload files in the tree of the commit `id`.
fn files(start: Start<'_>, id: &str) -> Result<Files, String> {
    let read = |workload: String| {
        let rows = listed(start, id, &workload).map_err(|reason| {
            let reason = format!("workload-inputs --commit {id} {workload}: {reason}");
            format!("scripts/tool.sh {}", escaped(&reason))
        });
        (workload, rows)
    };
    Ok(workloads(start, id)?.into_iter().map(read).collect())
}

/// The rows of the workload file at `workload` in the tree of the commit `id`.
fn listed(start: Start<'_>, id: &str, workload: &str) -> Result<Rows, String> {
    let mut lines = committed(start, id, workload)?.into_iter().peekable();
    let mut rows = Rows::new();
    for path in paths(start, id, workload)? {
        let opening = format!("{path}: ");
        let line = lines.next_if(|line| line.starts_with(&opening));
        rows.insert(path, line);
    }
    match lines.next() {
        None => Ok(rows),
        Some(line) => Err(format!("no row of the file has the line {line}")),
    }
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

/// Whether `main` holds `base`, and what the range from `base` to `tip` brings in of `main`. Where this
/// clone lists no ref of the full name [`MAIN`], nothing shows what `main` holds: `false` and no commit.
/// A commit that shares no history with `base` is left out, since nothing shows which rows it changed, so
/// it excuses none.
fn of_main(start: Start<'_>, base: &str, tip: &str) -> Result<(bool, Brought), String> {
    let listed = output(start, &["for-each-ref", "--format=%(refname)", MAIN])?;
    let mut names = listed.split(|&byte| byte == b'\n');
    if !names.any(|name| name == MAIN.as_bytes()) {
        return Ok((false, Vec::new()));
    }
    let base_on_main = merge_bases(start, MAIN, base)? == [base];
    let mut brought = Brought::new();
    for main in merge_bases(start, MAIN, tip)? {
        let olds = merge_bases(start, base, &main)?;
        if !olds.is_empty() && !olds.contains(&main) {
            let olds: Result<_, _> = olds.iter().map(|old| files(start, old)).collect();
            brought.push((files(start, &main)?, olds?));
        }
    }
    Ok((base_on_main, brought))
}

/// Each merge base of `one` and `other`, none where the two share no history: `git rev-parse
/// ONE...OTHER` prints both commits and then each merge base behind a caret.
fn merge_bases(start: Start<'_>, one: &str, other: &str) -> Result<Vec<String>, String> {
    let reply = output(start, &["rev-parse", &format!("{one}...{other}")])?;
    let reply = String::from_utf8_lossy(&reply);
    let bases = reply.lines().filter_map(|line| line.strip_prefix('^'));
    Ok(bases.map(str::to_owned).collect())
}
