//! A revision identifies a commit only when Git succeeds and returns a full object id. A stream
//! decoding error takes precedence over the exit status.

use std::ffi::OsStr;
use std::path::Path;

use super::Refusal;
use crate::environ::Environ;
use crate::{git, text::strip_str};

/// Reads HEAD from the caller's trusted checkout using the supplied environment. Git lookup
/// failures return `None`; process and UTF-8 errors refuse the read.
pub fn git_revision(top: &Path, environ: &Environ) -> Result<Option<String>, Refusal> {
    let args = [
        OsStr::new("-C"),
        top.as_os_str(),
        OsStr::new("rev-parse"),
        OsStr::new("--verify"),
        OsStr::new("--quiet"),
        OsStr::new("HEAD^{commit}"),
    ];
    let out = git::output(environ, &args).map_err(|e| Refusal::new(e.to_string()))?;
    let stdout =
        std::str::from_utf8(&out.stdout).map_err(|e| Refusal::new(format!("git stdout: {e}")))?;
    std::str::from_utf8(&out.stderr).map_err(|e| Refusal::new(format!("git stderr: {e}")))?;
    let revision = strip_str(stdout);
    Ok((out.status.success() && git::is_object_id(revision)).then(|| revision.to_owned()))
}
