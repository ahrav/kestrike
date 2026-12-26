//! `artifact-rows ARTIFACT ROWS SHA256` judges the `archives_sha256` of the artifact reference
//! `ARTIFACT` against the SHA-256 of `ROWS`, the archive rows for the reference's install. `SHA256`
//! is the expected SHA-256 of `ROWS`. `artifact-apart ARTIFACT ENTRY...` judges whether any
//! `ENTRY` matches the directory entry named by `ARTIFACT` or its fully resolved target.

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

/// `artifact-apart` uses this exit code when `directory_entry` fails for a path or
/// `fs::canonicalize` fails for the artifact.
pub const UNRESOLVED: u8 = 3;

/// `artifact_apart` returns an empty answer when no path in `entries` matches the directory
/// entry named by `artifact` or the fully resolved target of `artifact`.
///
/// A hard link to the reference's file under another name is a distinct directory entry.
///
/// # Errors
///
/// For the first matching path in `entries`, `artifact_apart` returns a `Stop` with code 1 and
/// one sentence in `stdout`. When `directory_entry` fails for a path or `fs::canonicalize` fails
/// for `artifact`, it returns a `Stop` with code [`UNRESOLVED`] and the path and the system's
/// error in `stderr`.
pub fn artifact_apart(artifact: &OsStr, entries: &[OsString]) -> Result<String, Stop> {
    let artifact = Path::new(artifact);
    let unresolved = |path: &Path, error: &io::Error| Stop {
        code: UNRESOLVED,
        stdout: String::new(),
        stderr: escaped(&format!("{}: {error}", path.display())),
        named: true,
    };
    let named = directory_entry(artifact).map_err(|error| unresolved(artifact, &error))?;
    let resolved = fs::canonicalize(artifact).map_err(|error| unresolved(artifact, &error))?;
    for entry in entries {
        let entry = Path::new(entry);
        let removed = directory_entry(entry).map_err(|error| unresolved(entry, &error))?;
        if removed == named || removed == resolved {
            let sentence = format!(
                "the artifact reference {} is at {}, a file the lane removes at its start; \
                 provision the reference under another name",
                artifact.display(),
                entry.display()
            );
            return Err(Stop::exit(1, "").after(format!("{}\n", escaped(&sentence))));
        }
    }
    Ok(String::new())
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
