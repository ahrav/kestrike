//! The receipt replay's row makes one worktree at each base, gives it the tip's judged sources
//! and keeps it to the row's end. A checkout runs the clone's hooks and filters, which can write
//! any worktree of the clone, and a process one of them starts can write on behind the
//! checkout. Once the row's last checkout has returned, [`fidelity::faithful`] checks the tip's
//! worktree and each base's against their commits and writes each arm's copy: the replay's
//! inputs, from the bytes the check hashed to the commits' blobs. The copies stand in a
//! directory the row makes behind its last checkout, which is no worktree of the clone and
//! which no checkout was given. The row then replays the tip and each base in those copies and
//! compares their diagnostics, so each replay reads what its commits hold whatever a writer
//! does to a worktree behind the check.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::fd::AsFd;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};

use crate::environ::Environ;
use crate::git;
use crate::hook::{Check, LAUNCHER, Plan, short};
use crate::text::Text;

use super::super::{cancel, fidelity, said, say, shown};
use super::{
    Ended, SELF_IMAGE, add, cleared, cleared_copies, comparison, ended, fresh_base, in_history,
    judged_alike, labelled, make_tree, remove,
};

/// `label` prefixes the base's output lines and refusal reasons. `tree` is the base's worktree,
/// which stands from the base's checkout to the row's end.
struct Base<'a> {
    label: String,
    commit: &'a Text,
    tree: PathBuf,
}

/// What the row made, and what may still run in it where a step ends the row.
#[derive(Default)]
struct Made<'a> {
    /// Each base whose worktree the row made.
    bases: Vec<Base<'a>>,
    /// The index of the base whose `git worktree add` runs, kept where that add ends the row.
    adding: Option<usize>,
    /// The directory of the arms' copies, once the row has made it.
    copies: Option<PathBuf>,
    /// Whether a replay runs in a copy, kept where that replay ends the row.
    replaying: bool,
}

/// `row` runs the receipt replay of `tip`, whose worktree is `tree`, against the base of each
/// ref line that selected it, and returns the reasons that refuse the push. `command` is the
/// command the hook announces.
///
/// 1. The row checks the tip's worktree against `tip` before preparing any base and returns the
///    refusal reason if the check fails.
/// 2. For each ref line the row names the base, reads a new ref's base against the remote,
///    makes the base's worktree and gives it the tip's judged sources.
/// 3. The row makes the directory of the copies. It checks the tip's worktree against `tip`
///    again, and then each base's worktree against the base's commit and the tip's judged
///    sources, and each check that passes writes the arm's copy. A refusal of step 2 or of
///    this step ends the row before either arm is replayed.
/// 4. The row replays the tip in its copy, and then each base in the copy step 3 wrote.
///
/// [`removed`] removes the copies and each base's worktree on every way out of the row.
///
/// # Errors
///
/// `row` returns `Ended` if a line write fails, the hook records a signal, or the hook fails to
/// start, wait for, or stop Git or its own image.
pub(super) fn row(
    plan: &Plan,
    tree: &Path,
    tip: &Text,
    command: &str,
) -> Result<Vec<String>, Ended> {
    let mut made = Made::default();
    let ran = replayed(plan, tree, tip, command, &mut made);
    removed(plan.environ(), ran, &made, tip)
}

/// `replayed` leaves the copies and the bases' worktrees in place for [`removed`] and records
/// them in `made`.
fn replayed<'a>(
    plan: &'a Plan,
    tree: &Path,
    tip: &Text,
    command: &str,
    made: &mut Made<'a>,
) -> Result<Vec<String>, Ended> {
    let environ = plan.environ();
    let at_tip = |reason: String| format!("{command}: tip {}: {reason}", short(tip));
    if let Err(reason) = fidelity::faithful(environ, tree, tip, tip, None)? {
        return Ok(vec![at_tip(reason)]);
    }
    let pairs = plan.comparisons(tip, Check::Replay);
    // Each ref line gives one reason at most, and the reasons keep the lines' order.
    let mut unready: Vec<Option<String>> = vec![None; pairs.len()];
    let mut ready = Vec::new();
    for (line, pair) in pairs.iter().enumerate() {
        let named = labelled(command, &pair.reference, pair.base.as_ref(), pair.new_ref);
        let (label, base) = match named {
            Ok(named) => named,
            Err(reason) => {
                unready[line] = Some(reason);
                continue;
            }
        };
        say(&format!("pre-push: {}: {label}", short(tip))).map_err(Ended::Stream)?;
        if pair.new_ref
            && let Err(reason) = fresh_base(environ, tree, base, tip)?
        {
            unready[line] = Some(format!("{label}: {reason}"));
            continue;
        }
        match checked_out(environ, tree, tip, base, &label, made)? {
            Ok(at) => ready.push((line, at)),
            Err(reason) => unready[line] = Some(format!("{label}: {reason}")),
        }
    }
    if made.bases.is_empty() && !unready.is_empty() {
        return Ok(unready.into_iter().flatten().collect());
    }
    let copies = make_tree(tree.parent()).map_err(|error| Ended::Stream(error.exit()))?;
    made.copies = Some(copies.clone());
    let tip_copy = arm(copies.join("tip"))?;
    let base_copy = |at: usize| copies.join(format!("base-{at}"));
    let mut refused = Vec::new();
    match fidelity::faithful(environ, tree, tip, tip, Some(&tip_copy))? {
        Err(reason) => refused.push(at_tip(reason)),
        Ok(()) => {
            for &(line, at) in &ready {
                let base = &made.bases[at];
                let copy = arm(base_copy(at))?;
                let checked =
                    fidelity::faithful(environ, &base.tree, base.commit, tip, Some(&copy))?;
                if let Err(reason) = checked {
                    unready[line] = Some(format!("{}: {reason}", base.label));
                }
            }
        }
    }
    refused.extend(unready.into_iter().flatten());
    if !refused.is_empty() {
        return Ok(refused);
    }
    made.replaying = true;
    let (read, code) = replay(environ, &tip_copy, command, SELF_IMAGE)?;
    made.replaying = false;
    let report = read
        .as_ref()
        .map_err(String::clone)
        .and_then(|text| comparison::report(Check::Replay, text, Some(code)));
    let mut failures = Vec::new();
    match report {
        Ok(report) => {
            for (_, at) in ready {
                cancel::check().map_err(Ended::Cancelled)?;
                let base = &made.bases[at];
                made.replaying = true;
                let (read, code) = replay(environ, &base_copy(at), &base.label, &base.label)?;
                made.replaying = false;
                let held =
                    read.and_then(|text| comparison::report(Check::Replay, &text, Some(code)));
                match held {
                    Ok(held) => {
                        say(&format!(
                            "pre-push: {}: diagnostics: tip {}, base {}",
                            base.label,
                            report.count(),
                            held.count()
                        ))
                        .map_err(Ended::Stream)?;
                        let reasons = report.refusals(&held).into_iter();
                        failures.extend(reasons.map(|reason| format!("{}: {reason}", base.label)));
                    }
                    Err(error) => failures.push(format!("{}: {error}", base.label)),
                }
            }
        }
        Err(error) => failures.push(at_tip(error)),
    }
    if !failures.is_empty()
        && let Ok(text) = &read
    {
        said(io::stdout().as_fd(), text).map_err(Ended::Stream)?;
    }
    Ok(failures)
}

/// On `Ok(Ok(at))`, `made.bases[at]` identifies the base worktree that passed `judged_alike`.
/// `made.adding` holds that index while `git worktree add` runs.
///
/// # Errors
///
/// The inner error is a reason that refuses the row at this base: a history read that fails,
/// as it does for a commit this clone lacks, a checkout that fails, a marker file the tip's
/// commit holds and the base's lacks, a marker read that fails, and a refusal of
/// [`judged_alike`].
fn checked_out<'a>(
    environ: &Environ,
    tip_tree: &Path,
    tip: &Text,
    base: &'a Text,
    label: &str,
    made: &mut Made<'a>,
) -> Result<Result<usize, String>, Ended> {
    cancel::check().map_err(Ended::Cancelled)?;
    if let Err(reason) = in_history(environ, base, tip)? {
        return Ok(Err(reason));
    }
    let tree = make_tree(tip_tree.parent()).map_err(|error| Ended::Stream(error.exit()))?;
    let at = made.bases.len();
    made.bases.push(Base {
        label: label.to_owned(),
        commit: base,
        tree: tree.clone(),
    });
    made.adding = Some(at);
    match add(environ, &tree, base) {
        Err(Ended::Git(error)) => {
            made.adding = None;
            return Ok(Err(format!("checkout failed: {error}")));
        }
        added => added?,
    }
    made.adding = None;
    let marker = Check::Replay
        .row()
        .held
        .expect("the replay's row names its marker file");
    // Git resolves `marker` against the specified commit's tree, independently of worktree
    // symlinks.
    let held = |commit: &Text| fidelity::held(environ, &tree, commit, marker);
    let added = match held(tip)? {
        Ok(true) => held(base)?.map(|held| !held),
        found => found.map(|_| false),
    };
    match added {
        Ok(false) => Ok(judged_alike(tip_tree, &tree).map(|()| at)),
        Ok(true) => Ok(Err(format!(
            "the tip adds {marker} to this commit's tree, so the base has no receipt replay to \
             compare the tip's with"
        ))),
        Err(reason) => Ok(Err(reason)),
    }
}

/// `arm` makes `copy`, the directory of one arm's copy, at mode 0700 and returns it.
fn arm(copy: PathBuf) -> Result<PathBuf, Ended> {
    match DirBuilder::new().mode(0o700).create(&copy) {
        Ok(()) => Ok(copy),
        Err(error) => Err(Ended::Fault(format!("{}: {error}", shown(&copy)))),
    }
}

/// `replay` runs the replay in `copy`, one arm's copy, with its standard output on an unlinked
/// file there, and returns that output and the replay's exit.
fn replay(
    environ: &Environ,
    copy: &Path,
    capture_label: &str,
    start_label: &str,
) -> Result<(Result<String, String>, i32), Ended> {
    let file = comparison::capture(copy)
        .map_err(|error| Ended::Fault(format!("{capture_label}: {error}")))?;
    let args = &Check::Replay.row().argv[LAUNCHER.len()..];
    let started = git::spawned(environ, SELF_IMAGE, |image| {
        image
            .arg(copy)
            .args(args)
            .current_dir(copy)
            .process_group(0)
            .stdout(file.try_clone()?);
        Ok(())
    });
    let mut child = started.map_err(|error| Ended::Fault(format!("{start_label}: {error}")))?;
    let code = cancel::comparison(&mut child).map_err(|why| ended(start_label, why))?;
    Ok((comparison::text(file), code))
}

/// `removed` removes the directory of the copies and then each base's worktree, the last made
/// first, and returns `ran` or the first failure of a removal behind a row that ran.
///
/// A replay that ended the row as [`Ended::Unstopped`] may still run in a copy:
/// [`cleared_copies`] then keeps the copies and gives the exit code, so each worktree is
/// removed. `made.adding` identifies the base whose cleanup receives the `Unstopped` or
/// `Unadded` error of its `git worktree add`. For every other base, `removed` preserves an
/// incoming `Unstopped` or `Unadded` error across the cleanup attempts.
fn removed(
    environ: &Environ,
    mut ran: Result<Vec<String>, Ended>,
    made: &Made<'_>,
    tip: &Text,
) -> Result<Vec<String>, Ended> {
    if let Some(copies) = &made.copies {
        let clear = || fs::remove_dir_all(copies);
        ran = cleared_copies(ran, copies, tip, made.replaying, say, clear);
    }
    for (at, base) in made.bases.iter().enumerate().rev() {
        let remove = || remove(environ, &base.tree);
        let clear = || fs::remove_dir_all(&base.tree);
        let running = matches!(ran, Err(Ended::Unstopped(..) | Ended::Unadded(..)));
        ran = if running && made.adding != Some(at) {
            // The original `Unstopped` or `Unadded` error takes precedence over a cleanup
            // error for this base.
            let _ = cleared(
                Ok(Vec::new()),
                &base.tree,
                base.commit,
                say,
                remove,
                clear,
                || (),
            );
            ran
        } else {
            cleared(ran, &base.tree, base.commit, say, remove, clear, || ()).map_err(Ended::Stream)
        };
    }
    ran
}
