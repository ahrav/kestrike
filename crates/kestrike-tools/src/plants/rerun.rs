use std::path::Path;

use super::verdict::{Kind, NoVerdict};
use crate::red_green::runner::RESULTS;
use crate::text::{Text, text};

/// One finished rerun of a proof: the test id, where its log and its run's output stand (each from the
/// work directory), whether the tree still holds the run's `Cargo.lock`, and the helper's exit code and
/// standard output.
#[derive(Clone, Copy, Debug)]
pub struct Rerun<'a> {
    pub proof: &'a Text,
    pub log: &'a Path,
    pub kept: &'a Path,
    pub holds_lock: bool,
    pub code: i32,
    pub out: &'a str,
}

/// `judge_rerun` returns the rerun's exit, 0 or 1, once its tree holds the run's `Cargo.lock` and `ask`
/// counts its last line beside that exit. For exit 0 or 1, `judge_rerun` strips Python's whitespace
/// from both ends of the whole output and passes `ask` the exit and the last line that remains, or the
/// empty text where none remains.
///
/// # Errors
///
/// In this order: a tree without the run's lockfile ([`Kind::Relocked`]); exit 3 ([`Kind::Unbuilt`]);
/// any remaining exit below 0 or above 1; and a line `ask` leaves uncounted, whose reason names the
/// exit's text of [`RESULTS`].
pub fn judge_rerun(
    rerun: &Rerun<'_>,
    ask: impl FnOnce(i32, &Text) -> bool,
) -> Result<u8, NoVerdict> {
    let (proof, code) = (rerun.proof, rerun.code);
    let (log, kept) = (rerun.log, rerun.kept);
    if !rerun.holds_lock {
        return Err(NoVerdict::of(
            Kind::Relocked,
            text!(
                "the rerun of the proof ",
                proof,
                " left the proof's worktree without the run's Cargo.lock; its output is in ",
                log,
                ".out"
            ),
        ));
    }
    if code == 3 {
        return Err(NoVerdict::of(
            Kind::Unbuilt,
            text!(
                "the rerun of the proof ",
                proof,
                " exited 3; its verdict is in ",
                log,
                ".out and its build output under ",
                kept
            ),
        ));
    }
    let exit = match code {
        0 => 0,
        1 => 1,
        _ => {
            return Err(NoVerdict::plain(text!(
                "the rerun of the proof ",
                proof,
                " exited ",
                code,
                "; its verdict is in ",
                log,
                ".out, its error output in ",
                log,
                ".err and its run's output under ",
                kept
            )));
        }
    };
    let lines = Text::from(rerun.out).strip().splitlines();
    if !ask(code, lines.last().unwrap_or(&Text::new())) {
        return Err(NoVerdict::plain(text!(
            "the rerun of the proof ",
            proof,
            " exited ",
            code,
            " without the verdict `",
            RESULTS[usize::from(exit)],
            "`; its output is in ",
            log,
            ".out"
        )));
    }
    Ok(exit)
}
