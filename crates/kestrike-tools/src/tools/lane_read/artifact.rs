//! `artifact-rows ARTIFACT ROWS SHA256` judges the `archives_sha256` of the artifact reference
//! `ARTIFACT` against the SHA-256 of `ROWS`, the archive rows for the reference's install. `SHA256`
//! is the expected SHA-256 of `ROWS`. `provisioned-apart EVIDENCE INPUTS ARTIFACT KERNEL INITRD QEMU`
//! starts [`provisioned_apart`].
//! After `identity` succeeds for `evidence`, `provisioned_apart` returns an empty string if
//! `reads_in` returns `false` for every nonempty path in `inputs`.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use crate::qualified_envelope::{
    self, ArchiveRows, Refusal, UNPROTECTED_REFERENCE, protected_reference, reference_rows,
};
use crate::text::{Text, escaped};
use crate::tools::json_field::document::Stop;

/// # Errors
///
/// `artifact_rows` preserves refusal sentences from [`reference_rows`] verbatim and escapes fault
/// messages.
pub fn artifact_rows(artifact: &OsStr, rows: &OsStr, measured: &OsStr) -> Result<String, Stop> {
    let rows = ArchiveRows {
        path: Text::from_os(rows),
        measured: Text::from_os(measured),
    };
    match reference_rows(&Text::from_os(artifact), &rows) {
        Ok(Some(digest)) => Ok(format!("{}\n", protected_reference(&digest))),
        Ok(None) => Ok(format!("{UNPROTECTED_REFERENCE}\n")),
        Err(refusal) => Err(refused(refusal)),
    }
}

fn refused(refusal: Refusal) -> Stop {
    let line = match refusal {
        Refusal::Sentence(sentence) => sentence.to_string(),
        Refusal::Fault(fault) => escaped(&fault.to_string()),
    };
    Stop::exit(1, "").after(format!("{line}\n"))
}

pub fn measured_rows(rows: &OsStr, measured: &OsStr) -> Result<String, Stop> {
    let rows = ArchiveRows {
        path: Text::from_os(rows),
        measured: Text::from_os(measured),
    };
    match qualified_envelope::measured_rows(&rows) {
        Ok(line) => Ok(format!("{line}\n")),
        Err(refusal) => Err(refused(refusal)),
    }
}

/// `provisioned-apart` exits with this code when it cannot read the status of `EVIDENCE`, of the
/// working directory or of a directory on a walk, when `fs::read_link` fails for a name that has
/// an entry, and when a walk meets more than `LINKS` symbolic links.
pub const UNRESOLVED: u8 = 3;

const LINKS: usize = 40;

/// `PROVISIONED` labels refusal messages in `INPUTS`, `ARTIFACT`, `KERNEL`, `INITRD`, `QEMU` order.
const PROVISIONED: [&str; 5] = [
    "the guest inputs file",
    "the artifact reference",
    "the guest kernel",
    "the guest initrd",
    "the guest emulator",
];

/// `Unread` identifies the path where the operation failed.
type Unread = (PathBuf, io::Error);

/// After [`identity`] succeeds for `evidence`, `provisioned_apart` returns an empty string if
/// [`reads_in`] returns `false` for every nonempty path in `inputs`.
///
/// # Errors
///
/// For the first path in `inputs` for which [`reads_in`] returns `true`, `provisioned_apart`
/// returns a `Stop` with code 1 and one sentence in `stdout` that starts with the path's label in
/// [`PROVISIONED`]. When [`identity`] or [`reads_in`] returns an error, `provisioned_apart`
/// returns a `Stop` with code [`UNRESOLVED`] and reports the path and cause in `stderr`.
pub fn provisioned_apart(evidence: &OsStr, inputs: [&OsString; 5]) -> Result<String, Stop> {
    let unresolved = |(path, error): Unread| Stop {
        code: UNRESOLVED,
        stdout: String::new(),
        stderr: escaped(&format!("{}: {error}", path.display())),
        named: true,
    };
    let evidence = Path::new(evidence);
    let held = identity(evidence).map_err(unresolved)?;
    for (what, file) in PROVISIONED.iter().zip(inputs) {
        let file = Path::new(file);
        if !file.as_os_str().is_empty() && reads_in(held, file).map_err(unresolved)? {
            let sentence = format!(
                "{what} {} resolves through the evidence directory {}, where the lane writes and \
                 removes files; provision it outside that directory",
                file.display(),
                evidence.display()
            );
            return Err(Stop::exit(1, "").after(format!("{}\n", escaped(&sentence))));
        }
    }
    Ok(String::new())
}

/// `identity` returns the device and inode of the entry that `path` resolves to.
fn identity(path: &Path) -> Result<(u64, u64), Unread> {
    match fs::metadata(path) {
        Ok(found) => Ok((found.dev(), found.ino())),
        Err(error) => Err((path.to_owned(), error)),
    }
}

/// `reads_in` walks the lookup of `file` name by name and returns `true` at the first name that
/// it reads in a directory whose device and inode are `held`. The walk of a relative `file`
/// starts at the root and passes through the working directory.
///
/// `at` holds the directory the walk has reached. The walk puts a symbolic link's target in the
/// link's place, so a `..` step moves `at` to its parent directory.
/// The walk returns `false` when it exhausts the path or encounters a missing entry outside
/// `held`. Inside `held`, a named step returns `true` before entry lookup.
///
/// # Errors
///
/// `reads_in` returns the path and the error of a status or a link that it cannot read, and
/// `file` with `ELOOP` for a walk of more than `LINKS` symbolic links.
fn reads_in(held: (u64, u64), file: &Path) -> Result<bool, Unread> {
    let steps = |path: &Path| -> Vec<(bool, OsString)> {
        let named = |step: &Component<'_>| matches!(step, Component::Normal(_));
        let step = |step: Component<'_>| (named(&step), step.as_os_str().to_owned());
        path.components().rev().map(step).collect()
    };
    let mut ahead = steps(file);
    if file.is_relative() {
        let from = std::env::current_dir().map_err(|error| (PathBuf::from("."), error))?;
        ahead.extend(steps(&from));
    }
    let (mut at, mut links) = (PathBuf::new(), 0);
    while let Some((named, step)) = ahead.pop() {
        if named && identity(&at)? == held {
            return Ok(true);
        }
        at.push(&step);
        if !named {
            continue;
        }
        match fs::read_link(&at) {
            Ok(target) if links < LINKS => {
                links += 1;
                at.pop();
                ahead.extend(steps(&target));
            }
            Ok(_) => return Err((file.to_owned(), io::Error::from_raw_os_error(libc::ELOOP))),
            Err(error) => match error.raw_os_error() {
                Some(libc::EINVAL) => {}
                Some(libc::ENOENT | libc::ENOTDIR) => return Ok(false),
                _ => return Err((at, error)),
            },
        }
    }
    Ok(false)
}

#[cfg(test)]
#[path = "artifact_tests.rs"]
mod tests;
