//! The steps of a run, in order: the words, the row from the ledger of `HEAD`, the copy, the
//! digests of the inputs, the mutant, the probe and the row's tests, the decision, the removal of
//! the copy and the receipt.
//!
//! Invariant: a run writes inside its scratch directory and at the receipt's path alone, so it
//! leaves the tree, its index and its worktree list as it found them, and a refusal leaves no
//! receipt.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;
use std::time::Instant;

use super::command::request;
use super::copy::{Copy, WORKFLOW, git_in};
use super::decide::{Outcome, Verdict, decide, pinned};
use super::lane::{captured, command, pin};
use super::receipt::{Key, Run, detail, rendered};
use crate::chaos_judges::core::receipt::stamp_now;
use crate::environ::remove;
use crate::git::{REPOSITORY_VARIABLES, caller_environ};

/// The ledger a row is read from, in the tree of the judged commit.
const LEDGER: &str = "verification/ledger.json";

/// `judged` runs the steps of a run on the repository at `top` and returns its outcome with
/// the line `<row>: <mode>: <outcome>: <detail>` for standard output, behind a written receipt.
///
/// # Errors
///
/// The reason of a refusal, which leaves no receipt: a command line of another form, a row the
/// ledger of `HEAD` does not hold, a failed Git, copy, digest or mutant step, a run whose
/// command's group cannot be stopped, a detail that holds an absolute path or a tracker
/// reference, a copy that cannot be removed, and a receipt that cannot be written.
pub(super) fn judged(top: &Path, args: &[OsString]) -> Result<(Outcome, String), String> {
    let request = request(args)?;
    crate::process::install_handlers()
        .map_err(|error| format!("the signal handlers cannot be installed: {error}"))?;
    let (started, clock) = (stamp_now(), Instant::now());
    let mut environ = caller_environ();
    for name in REPOSITORY_VARIABLES {
        remove(&mut environ, name);
    }
    let git = |args: &[&str]| {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        git_in(&environ, top, &args)
    };
    let commit = git(&["rev-parse", "--verify", "HEAD^{commit}"])?;
    let commit = commit.trim();
    let ledger = git(&["cat-file", "blob", &format!("{commit}:{LEDGER}")])?;
    let row = super::ledger::row(&ledger, &request.row)?;
    let copy = Copy::new(top, &environ, commit)?;
    let inputs = copy.digests(&row)?;
    let workflow =
        fs::read_to_string(copy.file(WORKFLOW)?).map_err(|error| format!("{WORKFLOW}: {error}"))?;
    let pin = pin(&workflow)?;
    if request.mutant {
        copy.mutate(&row.mutant)?;
    }
    let command = command(&request.selection);
    let capture = captured(&copy, &environ, &pin, &command)?;
    let Verdict {
        outcome,
        detail: raw,
    } = decide(&request.selection, &pin, &capture);
    let detail = detail(&raw, &copy.tree())?;
    copy.close()?;
    let mode = if request.mutant { "mutant" } else { "live" };
    let key = Key {
        row: &request.row,
        mode,
        command: &command,
        inputs: &inputs,
        version: pinned(&capture.probe, &pin).then_some(pin.as_str()),
        outcome: outcome.word(),
        detail: &detail,
    };
    let run = Run {
        started: &started,
        seconds: (clock.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
        commit,
    };
    let receipt = &request.receipt;
    fs::write(receipt, rendered(&key, &run)?).map_err(|error| {
        format!(
            "the receipt {} cannot be written: {error}",
            receipt.display()
        )
    })?;
    let line = format!("{}: {mode}: {}: {detail}\n", request.row, outcome.word());
    Ok((outcome, line))
}
