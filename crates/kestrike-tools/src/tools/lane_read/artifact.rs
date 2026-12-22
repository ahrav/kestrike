//! `artifact-rows ARTIFACT ROWS` judges the `archives_sha256` of the artifact reference `ARTIFACT`
//! against the SHA-256 of `ROWS`, the archive rows for the reference's install.

use std::ffi::OsStr;

use crate::qualified_envelope::{Refusal, reference_rows};
use crate::text::{Text, escaped};
use crate::tools::json_field::document::Stop;

const UNPROTECTED: &str = "- artifact reference holds no archives_sha256: unprotected, an archive of its install outside native-archives.txt can change under it\n";

/// # Errors
///
/// `artifact_rows` preserves refusal sentences from [`reference_rows`] verbatim and escapes fault
/// messages.
pub fn artifact_rows(artifact: &OsStr, rows: &OsStr) -> Result<String, Stop> {
    match reference_rows(&Text::from_os(artifact), &Text::from_os(rows)) {
        Ok(Some(digest)) => Ok(format!(
            "- artifact reference archives_sha256 {digest}: the SHA-256 of its install's archive rows\n"
        )),
        Ok(None) => Ok(UNPROTECTED.to_owned()),
        Err(Refusal::Sentence(sentence)) => Err(Stop::refused(sentence.to_string())),
        Err(Refusal::Fault(fault)) => Err(Stop::refused(escaped(&fault.to_string()))),
    }
}

#[cfg(test)]
#[path = "artifact_tests.rs"]
mod tests;
