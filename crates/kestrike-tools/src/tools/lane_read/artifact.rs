//! `artifact-rows ARTIFACT ROWS` judges the `archives_sha256` of the artifact reference `ARTIFACT`
//! against the SHA-256 of `ROWS`, the archive rows for the reference's install.

use std::ffi::OsStr;

use crate::qualified_envelope::{Refusal, UNPROTECTED_REFERENCE, reference_rows};
use crate::text::{Text, escaped};
use crate::tools::json_field::document::Stop;

/// # Errors
///
/// `artifact_rows` preserves refusal sentences from [`reference_rows`] verbatim and escapes fault
/// messages.
pub fn artifact_rows(artifact: &OsStr, rows: &OsStr) -> Result<String, Stop> {
    match reference_rows(&Text::from_os(artifact), &Text::from_os(rows)) {
        Ok(Some(digest)) => Ok(format!(
            "- artifact reference archives_sha256 {digest}: the SHA-256 of its install's archive rows\n"
        )),
        Ok(None) => Ok(format!("{UNPROTECTED_REFERENCE}\n")),
        Err(Refusal::Sentence(sentence)) => Err(Stop::exit(1, "").after(format!("{sentence}\n"))),
        Err(Refusal::Fault(fault)) => {
            Err(Stop::exit(1, "").after(format!("{}\n", escaped(&fault.to_string()))))
        }
    }
}

#[cfg(test)]
#[path = "artifact_tests.rs"]
mod tests;
