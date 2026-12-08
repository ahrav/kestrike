//! A single-use token identifies a child of the test process that issued it.

#[path = "../../../kestrike-tools/tests/restart/own.rs"]
mod own;
#[allow(dead_code, reason = "the tools tests also query unclaimed tokens")]
#[path = "../../../kestrike-tools/tests/restart/token.rs"]
mod token;

use std::path::PathBuf;

pub(crate) use token::started_again;

/// On drop, `Start` attempts to remove `place` only if it still names the held directory.
pub(crate) struct Start {
    variable: &'static str,
    place: PathBuf,
    own: own::Own,
}

impl Start {
    pub(crate) fn of(variable: &'static str) -> Self {
        let place = crate::scratch::own_dir(&std::env::temp_dir(), "test-start", 0o700);
        let own = own::Own::of(&place);
        let start = Self {
            variable,
            place,
            own,
        };
        token::expect_child(&start.place);
        start
    }

    pub(crate) fn env(&self) -> (&str, &str) {
        (
            self.variable,
            self.place.to_str().expect("a UTF-8 token path"),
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
