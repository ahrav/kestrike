//! [`ceiling`] ends Git's search for a repository at the checkout's top.

use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::environ::{self, Environ};
use crate::paths;

/// Git stops its search for a repository before it enters a directory this variable lists.
pub(super) const CEILING: &str = "GIT_CEILING_DIRECTORIES";

pub(super) fn ceiling(top: &Path, environ: &Environ) -> Result<Option<OsString>, String> {
    let resolved = paths::resolve(top)
        .map_err(|error| format!("{} cannot be resolved: {error}", top.display()))?;
    let Some(above) = resolved.parent() else {
        return Ok(None);
    };
    if above.as_os_str().as_bytes().contains(&b':') {
        return Err(format!(
            "{} holds a colon, so {CEILING} cannot end Git's search at {}",
            above.display(),
            top.display()
        ));
    }
    let mut value = above.as_os_str().to_owned();
    if let Some(held) = environ::get(environ, CEILING).filter(|held| !held.is_empty()) {
        value.push(":");
        value.push(held);
    }
    Ok(Some(value))
}

#[cfg(all(test, target_os = "linux"))]
#[path = "top_tests.rs"]
mod tests;
