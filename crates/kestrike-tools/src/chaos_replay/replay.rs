use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use std::time::Duration;

use super::copy::{copy, copy_file};
use super::listing::{self, run_of};
use super::receipt::{
    self, Failed, Judging, Ledger, Top, Unheld, effective_user, exposed, foreign, own, read_json,
};
use crate::judges;
use crate::ownership::PathError;
use crate::process::{Interrupt, Interrupted};
use crate::temp_dir::make_temp_dir;
use crate::text::{Text, is_space, newlines, text};

/// The limit of the wait for one judge's run.
pub const JUDGE_WAIT: Duration = Duration::from_secs(600);

#[derive(Debug, PartialEq, Eq)]
pub enum Stopped {
    /// The signal recorded in the caller's `Interrupt`.
    Interrupted(Interrupted),
    /// A sentence that names the scratch parent or the scratch tree and says why the replay stopped there.
    Scratch(String),
}

/// `replay` reads the run receipts listed under `root` and creates its scratch tree under `under`. It
/// joins each listed path to `root` as supplied. Each judge's run gets the limit [`JUDGE_WAIT`].
///
/// The caller must be the sole waiter for the judges `replay` starts, and SIGCHLD must keep the default
/// disposition or a handler, with `SA_NOCLDWAIT` clear, while `replay` runs.
///
/// # Errors
///
/// `Stopped::Interrupted` where `interrupt` holds a signal at the call, during the judging or after the
/// scratch tree's removal, a failed removal included. `Stopped::Scratch` where `under` resolves to
/// `root/chaos` or a directory below it, or where the scratch tree cannot be made or removed.
pub fn replay(
    root: &Path,
    under: &Path,
    environ: &[(OsString, OsString)],
    interrupt: &Interrupt,
    program: &Path,
) -> Result<Vec<Text>, Stopped> {
    replay_within(root, under, environ, interrupt, program, JUDGE_WAIT)
}

pub(super) fn replay_within(
    root: &Path,
    under: &Path,
    environ: &[(OsString, OsString)],
    interrupt: &Interrupt,
    program: &Path,
    limit: Duration,
) -> Result<Vec<Text>, Stopped> {
    interrupt.check().map_err(Stopped::Interrupted)?;
    let chaos = root.join("chaos");
    if under.as_os_str().is_empty() {
        return Err(Stopped::Scratch(
            "the scratch tree cannot be made under an empty path".into(),
        ));
    }
    let parent = fs::canonicalize(under).map_err(|error| {
        Stopped::Scratch(format!(
            "the scratch tree cannot be made under {}: {error}",
            Text::from_os(under.as_os_str())
        ))
    })?;
    if let Ok(resolved) = fs::canonicalize(&chaos)
        && parent.starts_with(&resolved)
    {
        return Err(Stopped::Scratch(format!(
            "the scratch tree cannot be made under {}: it lies inside {}",
            Text::from_os(under.as_os_str()),
            Text::from_os(chaos.as_os_str())
        )));
    }
    let exposure = fs::metadata(&parent)
        .map_err(|error| error.to_string())
        .and_then(|status| {
            exposed(&status, effective_user()).map_or(Ok(()), |reason| Err(reason.to_owned()))
        });
    if let Err(reason) = exposure {
        return Err(Stopped::Scratch(format!(
            "the scratch tree cannot be made under {}: {reason}",
            Text::from_os(under.as_os_str())
        )));
    }
    let scratch = make_temp_dir("chaos-replay-", under).map_err(|error| {
        Stopped::Scratch(format!(
            "the scratch tree cannot be made under {}: {error}",
            Text::from_os(under.as_os_str())
        ))
    })?;
    let top = match Top::made(&scratch) {
        Ok(top) => top,
        Err(unheld) => return Err(unopened(&scratch, &unheld, interrupt)),
    };
    let judged = judged(root, &top, &scratch, environ, interrupt, program, limit);
    let shown = Text::from_os(scratch.as_os_str());
    let removed = top.found().and_then(|found| {
        if found {
            removed(&scratch)
                .map_err(|error| format!("the scratch tree {shown} cannot be removed: {error}"))
        } else {
            Ok(())
        }
    });
    let lines = match judged.and_then(|lines| {
        interrupt
            .check()
            .map(|()| lines)
            .map_err(Stopped::Interrupted)
    }) {
        Ok(lines) => lines,
        Err(stop) => return Err(interrupt.check().err().map_or(stop, Stopped::Interrupted)),
    };
    removed.map_err(Stopped::Scratch)?;
    let lines = match lines {
        Ok(lines) => with_runs(root, lines),
        Err(line) => vec![line],
    };
    interrupt.check().map_err(Stopped::Interrupted)?;
    Ok(lines)
}

pub(super) fn unopened(scratch: &Path, unheld: &Unheld, interrupt: &Interrupt) -> Stopped {
    let sentence = match unheld {
        Unheld::Unopened(error) => {
            if fs::symlink_metadata(scratch).is_ok_and(|status| own(&status)) {
                let _ = fs::remove_dir(scratch);
            }
            format!(
                "the scratch tree {} cannot be read: {error}",
                Text::from_os(scratch.as_os_str())
            )
        }
        Unheld::Foreign => foreign(scratch),
    };
    interrupt
        .check()
        .err()
        .map_or(Stopped::Scratch(sentence), Stopped::Interrupted)
}

fn with_runs(root: &Path, mut lines: Vec<Text>) -> Vec<Text> {
    let runs = match listing::runs(root) {
        Ok(runs) => runs,
        Err(error) => return vec![unlisted(&error)],
    };
    for run in runs {
        let where_ = Text::from_os(run.as_os_str());
        match read_json(&root.join(&run))
            .map_err(Text::from)
            .and_then(|record| receipt::build(&where_, &record))
        {
            Ok(refusals) => lines.extend(refusals),
            Err(reason) => lines.push(text!(where_, " cannot be read: ", reason)),
        }
    }
    lines
}

/// `judged` reads `chaos/project.yaml` and `chaos/ledger.json`, copies `chaos` to `scratch`, and
/// replays the receipts whose `run_of` value differs from `"fences"`. Ahead of the first judge it
/// copies the files that the digest of `chaos_judges` hashes to `scratch`, once; a failed copy refuses
/// each receipt whose judge would start. A `ledger` error replaces all
/// accumulated refusals with one diagnostic. `Ok(Err)` carries the receipt-listing error.
fn judged(
    root: &Path,
    top: &Top,
    scratch: &Path,
    environ: &[(OsString, OsString)],
    interrupt: &Interrupt,
    program: &Path,
    limit: Duration,
) -> Result<Result<Vec<Text>, Text>, Stopped> {
    let mut refusals = Vec::new();
    let ledger = match ledger(root, scratch, &mut refusals) {
        Ok(ledger) => ledger,
        Err(reason) => {
            return Ok(Ok(vec![text!(
                "cannot read chaos/project.yaml, chaos/ledger.json or chaos/: ",
                reason
            )]));
        }
    };
    let receipts = match listing::receipts(root) {
        Ok(receipts) => receipts,
        Err(error) => return Ok(Err(unlisted(&error))),
    };
    let copied = std::cell::OnceCell::new();
    let copy_once = || {
        copied
            .get_or_init(|| sources(root, scratch).map_err(|error| Text::from(error.to_string())))
            .clone()
    };
    let judging = Judging {
        top,
        environ,
        interrupt,
        limit,
        ledger: &ledger,
        program,
        sources: &copy_once,
    };
    for receipt in receipts {
        if run_of(&receipt) == "fences" {
            continue;
        }
        let where_ = Text::from_os(receipt.as_os_str());
        let replayed = match read_json(&root.join(&receipt)) {
            Ok(data) => receipt::replay(&judging, &receipt, &data),
            Err(reason) => Err(Failed::Reason(Text::from(reason))),
        };
        match replayed {
            Ok(lines) => refusals.extend(lines),
            Err(Failed::Reason(reason)) => {
                refusals.push(text!(where_, " cannot be replayed: ", reason));
            }
            Err(Failed::Interrupted(stop)) => return Err(Stopped::Interrupted(stop)),
            Err(Failed::Scratch(sentence)) => return Err(Stopped::Scratch(sentence)),
        }
    }
    Ok(Ok(refusals))
}

fn ledger(root: &Path, scratch: &Path, refusals: &mut Vec<Text>) -> Result<Ledger, Text> {
    let project = receipt::read_record(&root.join("chaos/project.yaml"))
        .map_err(|error| error.to_string())
        .and_then(|bytes| String::from_utf8(bytes).map_err(|error| error.to_string()))
        .map_err(|reason| text!("chaos/project.yaml: ", reason))?;
    if !listed(&newlines(project)) {
        refusals.push(Text::from(
            "chaos/project.yaml has no out_of_scope list or an empty one",
        ));
    }
    let ledger = read_json(&root.join("chaos/ledger.json"))
        .map_err(Text::from)
        .and_then(|ledger| Ledger::new(&ledger))
        .map_err(|reason| text!("chaos/ledger.json: ", reason))?;
    copy(&root.join("chaos"), &scratch.join("chaos"))
        .map_err(|error| Text::from(error.to_string()))?;
    Ok(ledger)
}

/// `sources` copies each path of `judges::files("chaos_judges")` from `root` to the same path under
/// `scratch`, below [`judges::PACKAGE`], and makes the directories above each copy at mode 0700. A judge
/// started in `scratch` then computes `judges::tree_digest` over the same bytes as over `root`.
pub(super) fn sources(root: &Path, scratch: &Path) -> Result<(), PathError> {
    let files = judges::files("chaos_judges").expect("the build hashes the judges' directory");
    for file in files {
        let relative = Path::new(judges::PACKAGE).join(file);
        let target = scratch.join(&relative);
        if let Some(parent) = target.parent() {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)
                .map_err(|error| PathError::new(parent, error))?;
        }
        copy_file(&root.join(&relative), &target)?;
    }
    Ok(())
}

/// `listed` accepts an unindented `out_of_scope:` header with optional trailing spaces or tabs when the
/// next nonblank, noncomment line matches `item`.
fn listed(project: &str) -> bool {
    std::iter::once(0)
        .chain(project.match_indices('\n').map(|(at, _)| at + 1))
        .any(|start| listed_at(&project[start..]))
}

fn listed_at(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("out_of_scope:") else {
        return false;
    };
    let Some(mut rest) = rest.trim_start_matches([' ', '\t']).strip_prefix('\n') else {
        return false;
    };
    loop {
        let end = rest.find('\n');
        let line = &rest[..end.unwrap_or(rest.len())];
        if item(line) {
            return true;
        }
        let content = line.trim_start_matches([' ', '\t']);
        match end {
            Some(end) if content.is_empty() || content.starts_with('#') => rest = &rest[end + 1..],
            _ => return false,
        }
    }
}

fn item(line: &str) -> bool {
    let indented = line.trim_start_matches([' ', '\t']);
    let Some(after) = indented.strip_prefix('-') else {
        return false;
    };
    let spaced = after.trim_start_matches([' ', '\t']);
    indented.len() < line.len()
        && spaced.len() < after.len()
        && spaced
            .chars()
            .next()
            .is_some_and(|first| !is_space(u32::from(first)))
}

fn removed(scratch: &Path) -> io::Result<()> {
    let gone = |result: io::Result<()>| match result {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    };
    match gone(fs::remove_dir_all(scratch)) {
        Err(error)
            if error.kind() == io::ErrorKind::PermissionDenied
                && fs::symlink_metadata(scratch).is_ok_and(|status| status.is_dir()) =>
        {
            opened(scratch);
            gone(fs::remove_dir_all(scratch))
        }
        other => other,
    }
}

fn opened(directory: &Path) {
    let _ = fs::set_permissions(directory, fs::Permissions::from_mode(0o700));
    if let Ok(entries) = fs::read_dir(directory) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                opened(&entry.path());
            }
        }
    }
}

fn unlisted(error: &crate::ownership::PathError) -> Text {
    text!("cannot list the receipts or the runs: ", error.to_string())
}
