//! A single-use token identifies a child of the test process that issued it.

mod own;
#[allow(
    dead_code,
    reason = "the tools tests also receive absolute paths and query unclaimed tokens"
)]
mod token;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const PREFIX: &str = "test-start";

/// When `TMPDIR` is relative, `absolute_temp_dir` resolves it against the calling process's
/// working directory.
///
/// # Panics
///
/// `absolute_temp_dir` panics if `TMPDIR` is empty or if it is relative and the process cannot
/// read its working directory.
fn absolute_temp_dir() -> PathBuf {
    let named = std::env::temp_dir();
    std::path::absolute(&named).unwrap_or_else(|error| panic!("{}: {error}", named.display()))
}

pub(crate) fn started_again(variable: &str) -> Option<PathBuf> {
    token::answered(false, variable, || {
        let name = std::env::var_os(variable)?;
        if Path::new(&name).file_name()? != name
            || !name.to_str()?.strip_prefix(PREFIX)?.starts_with('-')
        {
            return None;
        }
        token::claimed(absolute_temp_dir().join(name).into_os_string())
    })
}

/// On drop, `Start` attempts to remove `place` only if it still names the held directory.
pub(crate) struct Start {
    variable: &'static str,
    place: PathBuf,
    own: own::Own,
}

impl Start {
    pub(crate) fn of(variable: &'static str) -> Self {
        let place = crate::scratch::own_dir(&absolute_temp_dir(), PREFIX, 0o700);
        let own = own::Own::of(&place);
        let start = Self {
            variable,
            place,
            own,
        };
        token::expect_child(&start.place);
        start
    }

    pub(crate) fn env(&self) -> (&str, &OsStr) {
        (
            self.variable,
            self.place
                .file_name()
                .filter(|name| name.is_ascii())
                .expect("the generated token directory name is ASCII"),
        )
    }

    pub(crate) fn expect_taken(&self) {
        assert!(
            self.own.taken_at(&self.place),
            "the child took the start token"
        );
    }
}

impl Drop for Start {
    fn drop(&mut self) {
        if self.own.stands_at(&self.place) {
            let _ = std::fs::remove_dir_all(&self.place);
        }
    }
}
