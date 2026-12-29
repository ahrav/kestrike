//! A revision identifies a commit only when Git succeeds and returns a full object id. A stream
//! decoding error takes precedence over the exit status.

use std::ffi::OsStr;
use std::path::Path;

use super::Refusal;
use crate::environ::Environ;
use crate::{git, text::strip_str};

/// Runs `git -C <top> rev-parse --verify --quiet HEAD^{commit}` on trusted inputs. Repository
/// variables in `environ` can redirect the query. The child receives `GIT_NO_REPLACE_OBJECTS=1`
/// over any supplied value, reads the null device and returns both streams whole. The caller
/// supplies any deadline, permits pipe creation and nonblocking pipe operations, and keeps
/// descriptors 0 through 2 open during launch. The SIGCHLD check
/// reads the disposition once. Until Git's status is collected, the caller keeps SIGCHLD waitable
/// and reserves that status for this query.
///
/// # Errors
///
/// An unobservable child status at admission, a start or wait failure, or invalid UTF-8 in either
/// stream refuses the query. A decodable nonzero exit or an invalid object id gives `None`.
pub fn git_revision(top: &Path, environ: &Environ) -> Result<Option<String>, Refusal> {
    let args = [
        OsStr::new("-C"),
        top.as_os_str(),
        OsStr::new("rev-parse"),
        OsStr::new("--verify"),
        OsStr::new("--quiet"),
        OsStr::new("HEAD^{commit}"),
    ];
    crate::process::refuse_ignored_sigchld().map_err(Refusal::new)?;
    let environ = crate::kani::top::bounded(top, environ).map_err(Refusal::new)?;
    let out = git::output(&environ, &args).map_err(|e| Refusal::new(e.to_string()))?;
    let stdout =
        std::str::from_utf8(&out.stdout).map_err(|e| Refusal::new(format!("git stdout: {e}")))?;
    std::str::from_utf8(&out.stderr).map_err(|e| Refusal::new(format!("git stderr: {e}")))?;
    let revision = strip_str(stdout);
    Ok((out.status.success() && git::is_object_id(revision)).then(|| revision.to_owned()))
}
