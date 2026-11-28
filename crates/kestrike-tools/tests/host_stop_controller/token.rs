//! How a case that starts the test executable again tells that process from any other: the parent
//! creates a token file in a directory of its own and names the directory in a variable, and the
//! started process removes the token. A variable that stands without the token, as one the
//! environment of the whole test run holds, names no child, so a case run under it does its own
//! work.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use super::listing_top;
use crate::host_stop_support::Scratch;

const TOKEN: &str = "started-again";

/// Creates the token in `place`, where no entry of its name stands, before a parent case starts
/// the test executable again with a variable that names `place`.
pub(crate) fn expect_child(place: &Path) {
    let token = place.join(TOKEN);
    File::create_new(&token).unwrap_or_else(|error| panic!("{}: {error}", token.display()));
}

/// Whether the token still stands in `place`: a started process that took itself for a child has
/// removed it.
pub(crate) fn unclaimed(place: &Path) -> bool {
    fs::symlink_metadata(place.join(TOKEN)).is_ok()
}

/// The directory `variable` names, when this process is the test executable a parent case started
/// again: the parent created the token there, and this call removes it, so one start is
/// recognized once. A variable that stands without the token names no child.
///
/// # Panics
///
/// Where an entry stands at the token's name and cannot be removed, so a process that cannot tell
/// what it is fails in place of doing a parent's work.
pub(crate) fn started_again(variable: &str) -> Option<PathBuf> {
    claimed(std::env::var_os(variable)?)
}

/// `place`, when it holds the token and this call removes it; `None` when no entry stands at the
/// token's name, a missing `place` included.
fn claimed(place: OsString) -> Option<PathBuf> {
    let place = PathBuf::from(place);
    let token = place.join(TOKEN);
    match fs::remove_file(&token) {
        Ok(()) => Some(place),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            None
        }
        Err(error) => panic!("{} stands and cannot be removed: {error}", token.display()),
    }
}

/// A directory with no token names no child, and neither does a missing one; a directory with the
/// token names a child once, and the token is gone after it. An entry at the token's name that
/// cannot be removed as a file, here a directory, panics.
#[test]
fn a_directory_names_a_child_once_and_only_with_the_parents_token() {
    let scratch = Scratch::new("token");
    let place = scratch.0.clone().into_os_string();
    assert_eq!(claimed(place.clone()), None, "no token stands");
    let missing = scratch.0.join("missing").into_os_string();
    assert_eq!(claimed(missing), None, "no directory stands");
    expect_child(&scratch.0);
    assert!(unclaimed(&scratch.0));
    assert_eq!(claimed(place.clone()), Some(scratch.0.clone()));
    assert!(!unclaimed(&scratch.0));
    assert_eq!(listing_top(&scratch.0), Vec::<String>::new());
    assert_eq!(claimed(place.clone()), None, "the token names one start");
    fs::create_dir(scratch.0.join(TOKEN)).expect("a directory takes the token's name");
    let payload = std::panic::catch_unwind(|| claimed(place)).expect_err("the entry stays");
    let message = payload
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message");
    assert!(
        message.contains("stands and cannot be removed"),
        "{message}"
    );
}
