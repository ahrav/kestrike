//! A score identifies the proof helper's `artifact.json` by its path from the run's work directory
//! and by the SHA-256 of its bytes.
//!
//! The run hands each rerun its own directory, `<work>/proof/artifacts/<label>`. The label is
//! `head-<n>` for a rerun on the head and `plant-<id>` for a rerun on a plant. The helper makes one
//! directory there and writes `artifact.json` into it, with its exit, its test, its target and the
//! tree's revision. [`named`] finds that file and digests the bytes of one [`read`]. The lane's judge
//! calls [`read`] at the scored path and compares the resulting SHA-256 with the scored digest.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::files::strerror;
use crate::json::{Object, Value};
use crate::text::Text;

/// The file of a rerun's directory that holds the helper's record.
pub(super) const RECORD: &str = "artifact.json";

/// The label of a rerun on the head: this text, then the rerun's number.
pub(super) const HEAD_LABEL: &str = "head-";

/// The label of a rerun on a plant: this text, then the plant's id.
pub(super) const PLANT_LABEL: &str = "plant-";

/// The most bytes of a rerun's record that the plant runner accepts; its read takes one byte more
/// to decide. The bound is this reader's rule and a guard of its memory: the helper writes its
/// record with no cap, and its record of one attempt holds under 64 KiB. The record is the
/// runner's `artifact.json`, and the number is the one bound of that record, which stands with the
/// runner's contract in `red_green/runner.rs` for each of its readers.
pub(super) const LOG_BOUND: u64 = crate::red_green::runner::ARTIFACT_BYTES;

/// A rerun's record as a score names it: its path from the work directory, and the SHA-256 of its
/// bytes as 64 lowercase hexadecimal digits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProofLog {
    path: PathBuf,
    sha256: String,
}

impl ProofLog {
    /// `member` is the object a score holds for the record: `path`, then `sha256`.
    pub(super) fn member(&self) -> Value {
        let mut named = Object::new();
        named.insert("path", Value::String(Text::from_os(self.path.as_os_str())));
        named.insert("sha256", Value::String(Text::from(self.sha256.as_str())));
        Value::Object(named)
    }
}

/// `bounded` opens `path` once in nonblocking mode with the extra open flags `flags` and reads the
/// opened file from its start.
///
/// # Errors
///
/// `bounded` returns an error if opening `path` or reading its metadata fails, the opened file is not
/// a regular file, the read fails, or the file holds more than `bound` bytes.
pub(super) fn bounded(path: &Path, flags: libc::c_int, bound: u64) -> io::Result<Vec<u8>> {
    let file = regular(path, flags)?.ok_or_else(|| io::Error::other("it is no regular file"))?;
    let mut bytes = Vec::new();
    file.take(bound.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > bound {
        return Err(io::Error::other(format!(
            "it holds more than {bound} bytes"
        )));
    }
    Ok(bytes)
}

/// `regular` checks and returns the same open file, so replacing `path` after the open cannot change which
/// file the caller receives.
pub(super) fn regular(path: &Path, flags: libc::c_int) -> io::Result<Option<File>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | flags)
        .open(path)?;
    let regular = file.metadata()?.is_file();
    Ok(regular.then_some(file))
}

/// `read` is [`bounded`] by [`LOG_BOUND`] with `O_NOFOLLOW`, which rejects a symlink at the final
/// component of `path`.
///
/// # Errors
///
/// As [`bounded`].
pub(super) fn read(path: &Path) -> io::Result<Vec<u8>> {
    bounded(path, libc::O_NOFOLLOW, LOG_BOUND)
}

/// For a rerun directory `kept` under `work`, `named` returns the work-relative path to the
/// [`RECORD`] in the one entry of `kept`, with the digest of the bytes of one [`read`].
///
/// # Errors
///
/// `named` returns the I/O error as text if `read_dir` fails or its sole item is an error. If the
/// iterator yields zero or two items, `named` reports the entry count as zero or more than
/// one. If [`read`] fails, `named` returns its error as text. `named` examines at most two entries
/// of `kept`.
pub(super) fn named(work: &Path, kept: &Path) -> Result<ProofLog, String> {
    let mut listed = fs::read_dir(kept).map_err(|error| strerror(&error))?;
    let entry = match (listed.next(), listed.next()) {
        (Some(entry), None) => entry.map_err(|error| strerror(&error))?,
        (None, _) => return Err(String::from("the rerun's directory holds no entry")),
        (Some(_), Some(_)) => {
            return Err(String::from(
                "the rerun's directory holds more than one entry",
            ));
        }
    };
    let record = entry.path().join(RECORD);
    let bytes = read(&record).map_err(|error| strerror(&error))?;
    Ok(ProofLog {
        path: record.strip_prefix(work).unwrap_or(&record).to_path_buf(),
        sha256: crate::python::hexdigest(&bytes),
    })
}

#[cfg(test)]
#[path = "proof_log_tests.rs"]
mod tests;
