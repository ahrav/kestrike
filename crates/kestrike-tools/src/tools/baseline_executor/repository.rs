//! The tool's reads of the repository. Each starts Git in the environment the tool gives its children,
//! in the directory `-C` names, so no read depends on the caller's working directory, and Git reads
//! each object as the repository stores it: `crate::git` sets `GIT_NO_REPLACE_OBJECTS=1` for each start.

use std::ffi::OsStr;
use std::path::Path;

use crate::environ::Environ;
use crate::git::{failed, label, output};

/// `bytes` returns the standard output of `git -C at args`.
///
/// # Errors
///
/// The text of `crate::git::GitError` for a Git that does not start, and the command with Git's
/// standard error for a Git that fails.
pub(super) fn bytes(children: &Environ, at: &Path, args: &[&OsStr]) -> Result<Vec<u8>, String> {
    let mut words = vec![OsStr::new("-C"), at.as_os_str()];
    words.extend_from_slice(args);
    let ran = output(children, &words).map_err(|error| error.to_string())?;
    match ran.status.success() {
        true => Ok(ran.stdout),
        false => Err(failed(&words, &ran.stderr).to_string()),
    }
}

/// `text` is [`bytes`] for an output that is UTF-8.
///
/// # Errors
///
/// As [`bytes`], and the command with `printed no UTF-8` for any other output.
pub(super) fn text(children: &Environ, at: &Path, args: &[&OsStr]) -> Result<String, String> {
    String::from_utf8(bytes(children, at, args)?)
        .map_err(|_| format!("{} printed no UTF-8", label(args)))
}

/// `words` gives `args` the type [`bytes`] and [`text`] take.
pub(super) fn words<const N: usize>(args: [&str; N]) -> [&OsStr; N] {
    args.map(OsStr::new)
}
