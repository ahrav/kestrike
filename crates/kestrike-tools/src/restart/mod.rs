//! The library's unit tests start their own test executable again through [`Start`].

#[cfg(target_os = "linux")]
mod places;
mod token;

use std::path::Path;
use std::process::Command;

pub(crate) use token::started_again;
use token::{expect_child, unclaimed};

use crate::paths::tests::Scratch;

/// `Start` owns the scratch directory containing a single-use child token.
/// Dropping a `Start` removes the directory, so the caller holds it until the child has ended.
pub(crate) struct Start {
    variable: String,
    made: Scratch,
}

impl Start {
    /// The caller passes [`Start::place`] to the child under the name `variable`.
    pub(crate) fn new(variable: &str) -> Self {
        let made = Scratch::new("start");
        expect_child(&made.0);
        Self {
            variable: variable.to_owned(),
            made,
        }
    }

    pub(crate) fn of(command: &mut Command, variable: &str) -> Self {
        let start = Self::new(variable);
        command.env(variable, start.place());
        start
    }

    pub(crate) fn place(&self) -> &Path {
        &self.made.0
    }

    pub(crate) fn taken(&self) -> bool {
        !unclaimed(&self.made.0)
    }

    /// With `--nocapture`, [`claimed_line`] confirms that a process claimed the start.
    ///
    /// # Panics
    ///
    /// `expect_taken` panics while the token stands in the directory.
    pub(crate) fn expect_taken(&self) {
        assert!(
            self.taken(),
            "no process claimed the start that {} names",
            self.variable
        );
        println!("{}", claimed_line(&self.variable));
    }
}

fn claimed_line(variable: &str) -> String {
    format!("the child claimed the start that {variable} names")
}

#[test]
fn a_start_holds_its_token_until_a_claim_and_its_directory_goes_on_drop() {
    let mut command = Command::new("/bin/true");
    let start = Start::of(&mut command, "A_UNIT_START");
    let place = start.place().to_owned();
    let named: Vec<_> = command.get_envs().collect();
    assert_eq!(
        named,
        [(
            std::ffi::OsStr::new("A_UNIT_START"),
            Some(place.as_os_str())
        )]
    );
    assert_eq!(crate::paths::tests::names_in(&place), [token::TOKEN]);
    assert!(!start.taken());
    let unclaimed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| start.expect_taken()));
    assert!(unclaimed.is_err(), "an unclaimed start fails the case");
    assert_eq!(
        token::claimed(place.clone().into_os_string()),
        Some(place.clone())
    );
    assert!(start.taken());
    start.expect_taken();
    assert_eq!(
        token::claimed(place.clone().into_os_string()),
        None,
        "the token names one start"
    );
    drop(start);
    assert!(
        std::fs::symlink_metadata(&place).is_err(),
        "the directory is gone"
    );
}
