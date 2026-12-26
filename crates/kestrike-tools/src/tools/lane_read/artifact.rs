//! `artifact-rows ARTIFACT ROWS SHA256` judges the `archives_sha256` of the artifact reference
//! `ARTIFACT` against the SHA-256 of `ROWS`, the archive rows for the reference's install. `SHA256`
//! is the expected SHA-256 of `ROWS`. `provisioned-apart WHAT FILE ENTRY...` judges whether any
//! `ENTRY` matches the directory entry named by `FILE` or by a symbolic link between `FILE` and
//! its target.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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

/// `provisioned-apart` uses this exit code when `directory_entry` or `fs::read_link` fails for a
/// path, or when the walk from the file meets more than `LINKS` symbolic links.
pub const UNRESOLVED: u8 = 3;

const LINKS: usize = 40;

/// `provisioned_apart` returns an empty answer when neither `file` nor a symbolic link between
/// `file` and its target names a directory entry at or below a path in `entries`.
///
/// A hard link to the file under another name is a distinct directory entry.
///
/// # Errors
///
/// For the first matching path in `entries`, `provisioned_apart` returns a `Stop` with code 1
/// and one sentence in `stdout` that starts with `what`. When `directory_entry` or
/// `fs::read_link` fails for a path, or the walk meets more than `LINKS` symbolic links, it
/// returns a `Stop` with code [`UNRESOLVED`] and reports the path and cause in `stderr`.
pub fn provisioned_apart(what: &OsStr, file: &OsStr, entries: &[OsString]) -> Result<String, Stop> {
    let file = Path::new(file);
    let unresolved = |path: &Path, error: &io::Error| Stop {
        code: UNRESOLVED,
        stdout: String::new(),
        stderr: escaped(&format!("{}: {error}", path.display())),
        named: true,
    };
    let mut removed = Vec::with_capacity(entries.len());
    for entry in entries {
        let entry = Path::new(entry);
        let named = directory_entry(entry).map_err(|error| unresolved(entry, &error))?;
        removed.push((named, entry));
    }
    let mut at = file.to_path_buf();
    for _ in 0..=LINKS {
        let named = directory_entry(&at).map_err(|error| unresolved(&at, &error))?;
        if let Some((_, entry)) = removed
            .iter()
            .find(|(removed, _)| named.starts_with(removed))
        {
            let sentence = format!(
                "{} {} is at or below {}, which the lane removes at its start; provision it \
                 elsewhere",
                Path::new(what).display(),
                file.display(),
                entry.display()
            );
            return Err(Stop::exit(1, "").after(format!("{}\n", escaped(&sentence))));
        }
        match fs::read_link(&named) {
            Ok(target) => at = named.with_file_name(target),
            Err(error) if error.raw_os_error() == Some(libc::EINVAL) => return Ok(String::new()),
            Err(error) => return Err(unresolved(&at, &error)),
        }
    }
    Err(unresolved(file, &io::Error::from_raw_os_error(libc::ELOOP)))
}

/// `directory_entry` returns the canonical directory of `path` joined with the last name of
/// `path`. It returns `EINVAL` for a `path` without a last name.
fn directory_entry(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from_raw_os_error(libc::EINVAL))?;
    let directory = match path.parent() {
        Some(directory) if !directory.as_os_str().is_empty() => directory,
        _ => Path::new("."),
    };
    Ok(fs::canonicalize(directory)?.join(name))
}

#[cfg(test)]
#[path = "artifact_tests.rs"]
mod tests;
