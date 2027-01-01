//! The step that holds the rows of the workload files to their files over one pushed range.
//!
//! A workload file is a `workload-*.json` directly under [`TARGETS`]. Each row of its `inputs` states
//! the SHA-256 of a listed file, and a change of that file leaves the row stale. [`stale`] takes the
//! workload files from the tip's tree and has the tool `workload-inputs` compare each one with the
//! files of that tree, by a call of [`committed`] in this process with no worktree and no build. The
//! step parses no row and digests no file: it compares the tool's lines as whole strings, one workload
//! file's with the same file's at a base.
//!
//! A stale row passes where a base of the range gives the same line for the same workload file. The
//! bases are the range's own and the merge base of the tip with `refs/remotes/origin/main`, which
//! excuses a branch that merges `main` behind another change's landing. So a push is refused for a row
//! that its own range left stale, and a row that was stale already is listed. A workload file that a
//! base lacks, or that the tool refuses there, excuses nothing.

use std::process::Stdio;

use crate::environ::Environ;
use crate::git::git_spawned;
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

/// The stale rows of one tip, each as its workload file's path and the tool's line.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Stale {
    /// The rows for which a base gives the same line.
    pub(super) held: Vec<String>,
    /// The rows that the range left stale.
    pub(super) fresh: Vec<String>,
}

/// `stale` returns the stale rows of `tip` over the range from `base`, both ids as a ref line gives
/// them. It returns none where each workload file with a stale row gives the same lines at `base`: the
/// range then moved no such row. It asks a base only for a workload file that has a stale row at the
/// tip, and the merge base with `main` only where the range's base lacks one of its lines.
///
/// # Errors
///
/// `stale` returns the reason, behind the tool's command, where the tool refuses a workload file of the
/// tip, and Git's error where a read of the tip's names, of its commit or of the merge base fails.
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
    let workloads = workloads(&start, tip)?;
    if workloads.is_empty() {
        return Ok(Stale::default());
    }
    let tip = commit(&start, tip)?;
    let at_base = |base: &str, workload: &str| {
        let lines = commit(&start, base).and_then(|base| committed(&start, &base, workload));
        lines.unwrap_or_default()
    };
    let mut found = Vec::new();
    for workload in &workloads {
        let lines = committed(&start, &tip, workload).map_err(|reason| {
            let reason = format!("workload-inputs --commit {tip} {workload}: {reason}");
            format!("scripts/tool.sh {}", escaped(&reason))
        })?;
        if !lines.is_empty() {
            let held = at_base(base, workload);
            found.push((workload, lines, held));
        }
    }
    let mut stale = Stale::default();
    if found.iter().all(|(_, lines, held)| lines == held) {
        return Ok(stale);
    }
    let lacks = |held: &[String], lines: &[String]| lines.iter().any(|line| !held.contains(line));
    let main = match found.iter().any(|(_, lines, held)| lacks(held, lines)) {
        true => main_base(&start, &tip)?.filter(|main| main != base),
        false => None,
    };
    for (workload, lines, mut held) in found {
        if let Some(main) = &main
            && lacks(&held, &lines)
        {
            held.extend(at_base(main, workload));
        }
        for line in lines {
            let row = format!("{}: {line}", escaped(workload));
            match held.contains(&line) {
                true => stale.held.push(row),
                false => stale.fresh.push(row),
            }
        }
    }
    Ok(stale)
}

/// The paths of the workload files in the tree of `tip`.
fn workloads(start: Start<'_>, tip: &str) -> Result<Vec<String>, String> {
    let args = ["ls-tree", "-z", "--name-only", "--full-tree", tip, TARGETS];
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

/// The merge base of [`MAIN`] and `tip`, and `None` where this clone lists no ref of that full name or
/// the two share no history. `git rev-parse ONE...OTHER` prints both commits and then each merge base
/// behind a caret, and exits 0 where there is none.
fn main_base(start: Start<'_>, tip: &str) -> Result<Option<String>, String> {
    let listed = output(start, &["for-each-ref", "--format=%(refname)", MAIN])?;
    if !listed
        .split(|&byte| byte == b'\n')
        .any(|name| name == MAIN.as_bytes())
    {
        return Ok(None);
    }
    let reply = output(start, &["rev-parse", &format!("{MAIN}...{tip}")])?;
    let reply = String::from_utf8_lossy(&reply);
    let mut bases = reply.lines().filter_map(|line| line.strip_prefix('^'));
    Ok(bases.next().map(str::to_owned))
}
