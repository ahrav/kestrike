//! `digest-prefixes INCLUDEDIR PREFIX LINE` answers which header digest
//! `crates/spdk-sys/native/install.sh record` compares with a record: the digest of the install's
//! raw headers, or the one taken with the install's prefix replaced by the record's. INCLUDEDIR
//! is the install's include root and PREFIX the `prefix` variable of its libdpdk metadata, each
//! the one word that the word `answer` printed for its query, and LINE is the record's target line.
//!
//! The record's include root is the first word of LINE, split at single spaces, that starts with
//! `-I` and is not `-Inative`, without the `-I`. Where that root ends in `/include` and
//! INCLUDEDIR is PREFIX and `/include`, the word prints `record ` and the record's prefix, the
//! root without its final `/include`; a record taken at the root has the empty prefix. Otherwise
//! it prints `raw`: for a line with no include root, for a record's root that does not end in
//! `/include`, and for an install whose include root is another path than its prefix and
//! `/include`. Each comparison is of bytes, with no trimming and no folding of case.
//!
//! `prefixes` of `crates/spdk-sys/native/select.rs` holds the same rule for the build script of
//! `spdk-sys`.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use crate::tools::json_field::document::Stop;

/// The name of an include root under its prefix, with the slash ahead of it.
const INCLUDE: &[u8] = b"/include";

/// `record_prefix` returns the prefix of the record whose target line is `line` where the header
/// digest is taken with `prefix` replaced by it, and `None` where the digest is of the raw bytes.
pub fn record_prefix<'a>(includedir: &[u8], prefix: &[u8], line: &'a [u8]) -> Option<&'a [u8]> {
    let root = line
        .split(|byte| *byte == b' ')
        .find(|word| word.starts_with(b"-I") && *word != b"-Inative")?;
    let record = root[2..].strip_suffix(INCLUDE)?;
    (includedir.strip_suffix(INCLUDE) == Some(prefix)).then_some(record)
}

/// `answered` returns the word's line: `raw`, or `record ` and [`record_prefix`].
///
/// # Errors
///
/// `answered` refuses a record's prefix that is no UTF-8 or holds a line feed: the answer is one
/// line of text, and its reader would take another prefix from it.
pub fn answered(includedir: &OsStr, prefix: &OsStr, line: &OsStr) -> Result<String, Stop> {
    let record = record_prefix(includedir.as_bytes(), prefix.as_bytes(), line.as_bytes());
    let Some(record) = record else {
        return Ok("raw\n".to_owned());
    };
    match std::str::from_utf8(record) {
        Ok(text) if !text.contains('\n') => Ok(format!("record {text}\n")),
        _ => Err(Stop::refused(format!(
            "the record's prefix `{}` is no line of UTF-8 text",
            record.escape_ascii()
        ))),
    }
}

#[cfg(test)]
#[path = "digest_tests.rs"]
mod tests;
