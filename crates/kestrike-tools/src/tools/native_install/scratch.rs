//! `scratch` judges the directory in which a script of the controlled build is about to make a
//! scratch directory with `mktemp -d`: the value of `TMPDIR` where it is set and not empty, and
//! `/tmp` otherwise. It prints nothing for a directory the rule admits.
//!
//! The rule is the one the pre-push checks hold for the parent of their worktrees,
//! [`scratch_refusal`]. It reads the directory and each directory its path looks a name up in,
//! from `/` down and through the links on the way. The real user or root owns each, and none
//! gives its group or others write access without the sticky bit. One looked up in a sticky
//! directory that its group or others can write stands on that directory's mount. Under that
//! rule no other account can rename or replace the directory `mktemp -d` makes: a root-owned
//! `/tmp` of mode 1777 is admitted, and a `TMPDIR` of mode 0775 is refused. A path that names
//! no directory is refused too.

use std::env;
use std::ffi::OsString;

use crate::tools::json_field::document::Stop;
use crate::tools::pre_push_checks::scratch_refusal;

/// The verb of an advice that sends the run to another place, as `run outside this container`.
const ACT: &str = "run";

/// `judged` answers for `tmpdir` as the value of `TMPDIR`.
///
/// # Errors
///
/// The `Stop` holds the sentence of [`scratch_refusal`] at exit 1.
pub fn judged(tmpdir: Option<OsString>) -> Result<String, Stop> {
    match scratch_refusal(tmpdir, ACT) {
        None => Ok(String::new()),
        Some(reason) => Err(Stop::refused(reason)),
    }
}

/// `scratch` answers for the `TMPDIR` of the tool's own environment, which `mktemp -d` reads in
/// the script that starts the tool.
///
/// # Errors
///
/// `scratch` returns the `Stop` of [`judged`].
pub fn scratch() -> Result<String, Stop> {
    judged(env::var_os("TMPDIR"))
}

#[cfg(test)]
#[path = "scratch_tests.rs"]
mod tests;
