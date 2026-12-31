//! The word `revisions`: each failover runbook that a head changed reads a header row
//! `Revision` above the one that the same runbook reads at a base commit.
//!
//! The base is the commit that a join lands on, and the two commits are compared tree against
//! tree. Two branches that each raise one runbook from the same number join with no conflict,
//! and one number then stands for two changes of the text. Such a join reads the number of the
//! branch it lands on, while it stands above the fork point, so a comparison with the fork
//! point would admit it.

use std::ffi::OsStr;
use std::path::Path;

use super::command::{commit, launched, revision, stored};
use super::form::REVISION;
use super::runbook::header_revision;
use crate::git::{GitError, blob_bytes, merge_base};
use crate::process::refuse_ignored_sigchld;
use crate::readiness::RUNBOOKS;

/// `reading` is the revision that the header table of a runbook's bytes states.
fn reading(bytes: &[u8]) -> Result<u64, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "the runbook is no UTF-8 text".to_owned())?;
    header_revision(text)
}

/// `raised` holds each runbook that the commits of `base` and `head` both hold, with other bytes,
/// to a revision at the head above the one at the base. It returns the pass's line, or one
/// refusal for each runbook whose revision at the head is equal, lower or no number. A runbook
/// that gives no number at the base admits every number at the head.
///
/// # Errors
///
/// `raised` returns one sentence where the two commits give no comparison: a revision that names
/// no single commit, a head that does not reach the base, an entry with no blob in the object
/// store, and a Git child that fails.
pub(super) fn raised(
    top: &Path,
    base: &OsStr,
    head: &OsStr,
) -> Result<Result<String, Vec<String>>, String> {
    refuse_ignored_sigchld()?;
    let (base, head) = (revision("--base", base)?, revision("--commit", head)?);
    let launch = launched(top)?;
    let environ = launch.environ();
    let base = commit(environ, "--base", base)?;
    let head = commit(environ, "--commit", head)?;
    let failed = |error: GitError| error.to_string();
    let shared = merge_base(environ, &base, &head).map_err(failed)?;
    if shared.as_ref() != Some(&base) {
        return Err(format!(
            "the commit {head} does not reach the base {base}, so it is no result of a join onto it"
        ));
    }
    // The filter keeps the paths that both trees hold, one whose entry changed its type among
    // them, and `*` of the pathspec stops at a `/`.
    let runbooks = format!(":(top,glob){RUNBOOKS}RB-*.md");
    let listing = ["diff-tree", "-r", "-z", "--name-only", "--no-renames"];
    let sides = ["--diff-filter=MT", &base, &head, "--", &runbooks];
    let listed = stored(environ, &[&listing[..], &sides].concat())?;
    let paths: Vec<&str> = listed.split_terminator('\0').collect();
    let names = paths
        .iter()
        .flat_map(|path| [&base, &head].map(|commit| format!("{commit}:{path}")));
    let texts = blob_bytes(environ, &names.collect::<Vec<_>>()).map_err(failed)?;
    let (mut changed, mut refusals) = (0_usize, Vec::new());
    for (path, texts) in paths.iter().zip(texts.chunks(2)) {
        let [Some(before), Some(after)] = texts else {
            return Err(format!(
                "the object store holds no blob for {path} at {base} or at {head}"
            ));
        };
        // A change of the entry's mode alone leaves the bytes.
        if before == after {
            continue;
        }
        changed += 1;
        let (before, after) = (reading(before), reading(after));
        let above = match (&before, &after) {
            (_, Err(_)) => false,
            (Err(_), Ok(_)) => true,
            (Ok(before), Ok(after)) => after > before,
        };
        if above {
            continue;
        }
        let [before, after] = [before, after].map(|side| match side {
            Ok(number) => format!("`{REVISION}` reads {number}"),
            Err(reason) => reason,
        });
        refusals.push(format!(
            "{path}: at the head {after}, and at the base {base} {before}; a changed runbook \
             reads a number above its base's"
        ));
    }
    if refusals.is_empty() {
        Ok(Ok(format!(
            "changed runbooks: {changed}; each reads a `{REVISION}` above that of {base}"
        )))
    } else {
        Ok(Err(refusals))
    }
}
