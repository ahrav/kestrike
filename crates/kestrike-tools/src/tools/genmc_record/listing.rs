//! The lenient listing of a directory that `genmc-record` and `reach-measure` share. The module
//! builds on every host, where the record itself builds on Linux alone.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::Path;

use crate::text::Text;
use crate::tools::json_field::document::{Stop, backslashed};

/// The entries of `directory`, or none for a directory that is absent, is no directory or
/// refuses its listing by permission.
///
/// # Errors
///
/// `listed` refuses a listing that fails another way.
pub(crate) fn listed(directory: &Path) -> Result<Vec<OsString>, Stop> {
    let shown = backslashed(&Text::from_os(directory.as_os_str()));
    let failed = |error: io::Error| Stop::refused(format!("{shown}: {error}"));
    let listing = match fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound
                    | io::ErrorKind::NotADirectory
                    | io::ErrorKind::PermissionDenied
            ) =>
        {
            return Ok(Vec::new());
        }
        Err(error) => return Err(failed(error)),
    };
    listing
        .map(|entry| entry.map(|entry| entry.file_name()).map_err(failed))
        .collect()
}
