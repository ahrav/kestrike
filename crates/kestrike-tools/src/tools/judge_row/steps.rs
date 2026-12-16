//! The steps of a run, in order: the words, the receipt's path, the row from the named ledger of
//! `HEAD`, the copy, the comparison of the tree with it in the files the judge is built from, the
//! digests of the inputs, the mutant, the probe and the row's tests, the decision, the removal of
//! the copy and the receipt.
//!
//! Invariant: a run writes inside its scratch directory and at the receipt's path alone, and
//! that path names no tracked file, so the run leaves the tree, its index and its worktree list
//! as it found them. Behind a run that removed what stood at the receipt's path, a file there is
//! that run's receipt: a refusal leaves none.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;
use std::time::Instant;

use super::command::{Request, request};
use super::copy::{TreeCopy, WORKFLOW, git_in};
use super::decide::{Outcome, Verdict, decide, pinned};
use super::lane::{captured, command, pin};
use super::ledger::Row;
use super::receipt::{Key, Run, detail, rendered};
use crate::chaos_judges::core::receipt::stamp_now;
use crate::environ::{Environ, remove};
use crate::git::{REPOSITORY_VARIABLES, caller_environ};
use crate::paths::realpath;

/// What the run in a copy leaves for the receipt.
struct Ran {
    outcome: Outcome,
    detail: String,
    command: Vec<String>,
    inputs: BTreeMap<String, String>,
    version: Option<String>,
}

/// `cleared` removes a file that stands at the receipt's path, once the path is known to name
/// no file the repository at `top` tracks: the removal of a tracked file would change the tree a
/// run must leave as it found it.
///
/// # Errors
///
/// The path's directory is no directory, the path names no file in it or names a tracked file
/// of the tree, Git cannot say whether it does, or the file cannot be removed. Of these only the
/// last has tried the removal.
fn cleared(top: &Path, environ: &Environ, receipt: &Path) -> Result<(), String> {
    let named = receipt.parent().filter(|parent| *parent != Path::new(""));
    let parent = named.unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        let parent = parent.display();
        return Err(format!("the receipt's directory {parent} is no directory"));
    }
    let unplaced = || format!("the receipt's path {} names no file", receipt.display());
    let name = receipt.file_name().ok_or_else(unplaced)?;
    let place = realpath(parent).map_err(|_| unplaced())?.join(name);
    let top = realpath(top).map_err(|error| format!("the tree's top: {error}"))?;
    if let Ok(inside) = place.strip_prefix(&top) {
        let listing = ["--literal-pathspecs", "ls-files", "-z", "--"].map(OsStr::new);
        let tracked = git_in(
            environ,
            &top,
            &[&listing[..], &[inside.as_os_str()]].concat(),
        )?;
        if !tracked.is_empty() {
            let inside = inside.display();
            return Err(format!(
                "the receipt's path {inside} names a tracked file of the tree"
            ));
        }
    }
    match fs::remove_file(receipt) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!(
            "the receipt {} cannot be replaced: {error}",
            receipt.display()
        )),
        _ => Ok(()),
    }
}

/// `ran` holds the tree to the copy in the files the judge was built from, takes the digests in
/// the copy, applies the mutant a request asks for, runs the probe and the row's tests there and
/// decides.
fn ran(
    copy: &TreeCopy<'_>,
    request: &Request,
    row: &Row,
    environ: &Environ,
) -> Result<Ran, String> {
    copy.built_from_head()?;
    let inputs = copy.digests(row)?;
    let workflow =
        fs::read_to_string(copy.file(WORKFLOW)?).map_err(|error| format!("{WORKFLOW}: {error}"))?;
    let pin = pin(&workflow)?;
    if request.mutant {
        copy.mutate(&row.mutant)?;
    }
    let command = command(&request.selection);
    let capture = captured(copy, environ, &pin, &command)?;
    let Verdict {
        outcome,
        detail: raw,
    } = decide(&request.selection, &pin, &capture);
    Ok(Ran {
        outcome,
        detail: detail(&raw, &copy.tree())?,
        command,
        inputs,
        version: pinned(&capture.probe, &pin).then_some(pin),
    })
}

/// `judged` runs the steps of a run on the repository at `top` and returns its outcome with
/// the line `<row>: <mode>: <outcome>: <detail>` for standard output, behind a written receipt.
///
/// # Errors
///
/// The reason of a refusal, which leaves no receipt: a command line of another form, a receipt
/// whose directory does not stand or whose path names a tracked file, a ledger or a row that
/// `HEAD` does not hold at the named path, a failed Git, copy, digest or mutant step, a tree
/// that differs from `HEAD` in a file the judge was built from, a Cargo configuration outside
/// the copy, a run whose command's group cannot be stopped, a detail that holds an absolute
/// path or a tracker reference, a copy that cannot be removed, and a receipt that cannot be
/// written. Where the run and the removal both fail, the reason names both.
pub(super) fn judged(top: &Path, args: &[OsString]) -> Result<(Outcome, String), String> {
    let request = request(args)?;
    let receipt = &request.receipt;
    let mut environ = caller_environ();
    for name in REPOSITORY_VARIABLES {
        remove(&mut environ, name);
    }
    cleared(top, &environ, receipt)?;
    crate::process::install_handlers()
        .map_err(|error| format!("the signal handlers cannot be installed: {error}"))?;
    let (started, clock) = (stamp_now(), Instant::now());
    let git = |args: &[&str]| {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        git_in(&environ, top, &args)
    };
    let commit = git(&["rev-parse", "--verify", "HEAD^{commit}"])?;
    let commit = commit.trim();
    // The ledger is read as the commit holds it, so an edit of the tree's ledger that no commit
    // holds changes no row a run judges.
    let ledger = git(&["cat-file", "blob", &format!("{commit}:{}", request.ledger)])?;
    let row = super::ledger::row(&ledger, &request.row)?;
    let copy = TreeCopy::new(top, &environ, commit)?;
    let ran = ran(&copy, &request, &row, &environ);
    let ran = match (ran, copy.close()) {
        (Ok(ran), Ok(())) => ran,
        (Err(reason), Ok(())) | (Ok(_), Err(reason)) => return Err(reason),
        (Err(reason), Err(left)) => return Err(format!("{reason}; {left}")),
    };
    let mode = if request.mutant { "mutant" } else { "live" };
    let key = Key {
        row: &request.row,
        mode,
        command: &ran.command,
        inputs: &ran.inputs,
        version: ran.version.as_deref(),
        outcome: ran.outcome.word(),
        detail: &ran.detail,
    };
    let run = Run {
        started: &started,
        seconds: (clock.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
        commit,
    };
    if let Err(error) = fs::write(receipt, rendered(&key, &run)?) {
        let _ = fs::remove_file(receipt);
        let receipt = receipt.display();
        return Err(format!("the receipt {receipt} cannot be written: {error}"));
    }
    let line = format!("{}: {mode}: {}: {}\n", request.row, key.outcome, key.detail);
    Ok((ran.outcome, line))
}
