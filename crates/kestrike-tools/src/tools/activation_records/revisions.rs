//! The word `revisions`: each failover runbook that a head changed reads a header row
//! `Revision` above the one that the same runbook reads at a base commit.
//!
//! The base is the commit that a join lands on, and the two commits are compared tree against
//! tree. Two branches that each raise one runbook from the same number join with no conflict,
//! and one number then stands for two changes of the text. Such a join reads the number of the
//! branch it lands on, while it stands above the fork point, so a comparison with the fork
//! point would admit it.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::Path;

use super::command::{Entry, commit, launched, line, revision, stored_bytes};
use super::form::REVISION;
use super::runbook::header_revision;
use crate::environ::Environ;
use crate::git::{failed, output};
use crate::process::refuse_ignored_sigchld;
use crate::readiness::RUNBOOKS;
use crate::tools::no_python::STORED;

/// `reading` is the revision that the header table of a runbook's bytes states. The table is read
/// with U+FFFD for each byte sequence that is no UTF-8, which ends no line. Such a byte below the
/// table changes no reading. One in the text that finds the row, such as the cell `Content` of the
/// header's line or the row's name, leaves no row, and one in the row's content is no number.
fn reading(bytes: &[u8]) -> Result<u64, String> {
    header_revision(&String::from_utf8_lossy(bytes))
}

/// `reaches` is whether the stored history of the commit `head` holds the commit `base`.
fn reaches(environ: &Environ, base: &str, head: &str) -> Result<bool, String> {
    let [option, setting] = STORED;
    let args = [option, setting, "merge-base", "--is-ancestor", base, head];
    let ended = output(environ, &args).map_err(|error| error.to_string())?;
    match ended.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(failed(&args, &ended.stderr).to_string()),
    }
}

/// `runbooks` holds each entry `RB-*.md` of the runbooks' directory in the listing `listed`, by
/// its path, whatever its type is: a name that turns from a file into a directory stands in the
/// listings of both commits.
fn runbooks(listed: &[u8]) -> Result<BTreeMap<&[u8], Entry<'_>>, String> {
    let mut found = BTreeMap::new();
    for record in listed.split(|byte| *byte == 0).filter(|it| !it.is_empty()) {
        let entry = Entry::read(record).ok_or_else(|| {
            let record = String::from_utf8_lossy(record);
            format!("git ls-tree prints a record of another form: {record:?}")
        })?;
        let name = entry.path.strip_prefix(RUNBOOKS.as_bytes());
        let name = name.and_then(|name| name.strip_prefix(b"RB-"));
        if name.is_some_and(|name| name.ends_with(b".md")) {
            found.insert(entry.path, entry);
        }
    }
    Ok(found)
}

/// `directory` is Git's listing of the runbooks' directory in the tree of `commit`, for
/// [`runbooks`]. It is empty where the tree holds no such directory.
fn directory(environ: &Environ, commit: &str) -> Result<Vec<u8>, String> {
    let listing = ["ls-tree", "-l", "-z", "--full-tree", commit, "--", RUNBOOKS];
    stored_bytes(environ, &listing)
}

/// `refusal` is the line that refuses the runbook `path`, whose header table reads `before` at the
/// commit `base` and `after` at the head, or `None` where the head's revision stands above the
/// base's. [`line`] cuts it here, so a long content of a row is held for one runbook at a time. The
/// path is written with an escape for each quote, each backslash and each byte outside printable
/// ASCII, so two paths give two texts.
fn refusal(
    path: &[u8],
    base: &str,
    before: Result<u64, String>,
    after: Result<u64, String>,
) -> Option<String> {
    let above = match (&before, &after) {
        (_, Err(_)) => false,
        (Err(_), Ok(_)) => true,
        (Ok(before), Ok(after)) => after > before,
    };
    if above {
        return None;
    }
    let [before, after] = [before, after].map(|side| match side {
        Ok(number) => format!("`{REVISION}` reads {number}"),
        Err(reason) => reason,
    });
    let path = path.escape_ascii();
    Some(line(&format!(
        "{path}: at the head {after}, and at the base {base} {before}; a changed runbook reads a \
         number above its base's"
    )))
}

/// `raised` holds each runbook that the commits of `base` and `head` both hold, with other bytes,
/// to a revision at the head above the one at the base. It returns the pass's sentence, or the
/// [`refusal`] of each runbook whose revision at the head is equal, lower or no number, a line each.
/// A runbook that gives no number at the base admits every number at the head. It holds the bytes of
/// one runbook at the two commits at a time, each within the bound of [`Entry::blob`].
///
/// # Errors
///
/// `raised` returns one sentence where the two commits give no comparison: a revision that names
/// no single commit, a head that does not reach the base, a changed entry that [`Entry::blob`]
/// refuses, and a Git child that fails.
pub(super) fn raised(
    top: &Path,
    base: &OsStr,
    head: &OsStr,
) -> Result<Result<String, String>, String> {
    refuse_ignored_sigchld()?;
    let (base, head) = (revision("--base", base)?, revision("--commit", head)?);
    let launch = launched(top)?;
    let environ = launch.environ();
    let base = commit(environ, "--base", base)?;
    let head = commit(environ, "--commit", head)?;
    if !reaches(environ, &base, &head)? {
        return Err(format!(
            "the commit {head} does not reach the base {base}, so it is no result of a join onto it"
        ));
    }
    let (at_base, at_head) = (directory(environ, &base)?, directory(environ, &head)?);
    let (at_base, at_head) = (runbooks(&at_base)?, runbooks(&at_head)?);
    let (mut changed, mut refusals) = (0_usize, String::new());
    for (path, before) in at_base {
        // One object is one text: a change of the entry's mode alone leaves the bytes.
        let Some(after) = at_head.get(path).filter(|it| it.object != before.object) else {
            continue;
        };
        changed += 1;
        let before = reading(&before.blob(environ, &base)?);
        let after = reading(&after.blob(environ, &head)?);
        refusals.extend(refusal(path, &base, before, after));
    }
    if refusals.is_empty() {
        Ok(Ok(format!(
            "changed runbooks: {changed}; each reads a `{REVISION}` above that of {base}"
        )))
    } else {
        Ok(Err(refusals))
    }
}

#[cfg(test)]
#[path = "revisions_tests.rs"]
mod tests;
