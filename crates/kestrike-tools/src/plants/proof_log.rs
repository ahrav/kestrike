//! A score identifies the proof helper's `artifact.json` by its path from the run's work directory
//! and by the SHA-256 of its bytes.
//!
//! The run hands each rerun its own directory, `<work>/proof/artifacts/<label>`. The label is
//! `head-<n>` for a rerun on the head and `plant-<id>` for a rerun on a plant. The helper makes one
//! directory there and writes `artifact.json` into it, with its exit, its test, its target and the
//! tree's revision. [`named`] finds that file and digests the bytes of one [`read`]. The lane's judge
//! calls [`read`] at the scored path and compares the resulting SHA-256 with the scored digest.

use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::json::{Object, Value};
use crate::text::Text;

/// The file of a rerun's directory that holds the helper's record.
pub(super) const RECORD: &str = "artifact.json";

/// The label of a rerun on the head: this text, then the rerun's number.
pub(super) const HEAD_LABEL: &str = "head-";

/// The label of a rerun on a plant: this text, then the plant's id.
pub(super) const PLANT_LABEL: &str = "plant-";

/// The most bytes a rerun's record may hold; the helper's record of one attempt holds under 64 KiB.
pub const LOG_BOUND: u64 = 16 << 20;

/// A rerun's record as a score names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProofLog {
    path: PathBuf,
    sha256: String,
}

impl ProofLog {
    /// The record's path from the work directory.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The SHA-256 of the record's bytes as 64 lowercase hexadecimal digits.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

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
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | flags)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("it is no regular file"));
    }
    let mut bytes = Vec::new();
    file.take(bound.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > bound {
        return Err(io::Error::other(format!(
            "it holds more than {bound} bytes"
        )));
    }
    Ok(bytes)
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
/// `named` returns an error if listing `kept` fails, its entry count differs from one, or [`read`]
/// fails.
pub(super) fn named(work: &Path, kept: &Path) -> io::Result<ProofLog> {
    let mut entries = fs::read_dir(kept)?;
    let (Some(first), None) = (entries.next(), entries.next()) else {
        return Err(io::Error::other(
            "the rerun's directory does not hold one entry",
        ));
    };
    let record = first?.path().join(RECORD);
    let bytes = read(&record)?;
    Ok(ProofLog {
        path: record.strip_prefix(work).unwrap_or(&record).to_path_buf(),
        sha256: crate::python::hexdigest(&bytes),
    })
}

#[cfg(test)]
#[path = "proof_log_tests.rs"]
mod tests;
