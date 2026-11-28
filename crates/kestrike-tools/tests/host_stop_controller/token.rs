//! How a case that starts the test executable again tells that process from any other: the parent
//! creates a token file in a directory of its own and names the directory in a variable, and the
//! started process removes the token. A variable that stands without the token, as one the
//! environment of the whole test run holds, names no child, so a case run under it does its own
//! work.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use super::listing;
use crate::host_stop_support::Scratch;

const TOKEN: &str = "started-again";

/// Creates the token in `place`, where no entry of its name stands, before a parent case starts
/// the test executable again with a variable that names `place`.
pub(crate) fn expect_child(place: &Path) {
    let token = place.join(TOKEN);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&token)
        .unwrap_or_else(|error| panic!("{}: {error}", token.display()));
}

/// The directory `variable` names, when this process is the test executable a parent case started
/// again: the parent created the token there, and this call removes it, so one start is
/// recognized once. A variable that stands without the token names no child, and neither does one
/// whose token cannot be removed.
pub(crate) fn started_again(variable: &str) -> Option<PathBuf> {
    claimed(std::env::var_os(variable)?)
}

/// `place`, when it holds the token and this call removes it.
fn claimed(place: OsString) -> Option<PathBuf> {
    let place = PathBuf::from(place);
    fs::remove_file(place.join(TOKEN)).ok().map(|()| place)
}

/// A directory with no token names no child, and neither does a missing one; a directory with the
/// token names a child once, and the token is gone after it.
#[test]
fn a_directory_names_a_child_once_and_only_with_the_parents_token() {
    let scratch = Scratch::new("token");
    let place = scratch.0.clone().into_os_string();
    assert_eq!(claimed(place.clone()), None, "no token stands");
    let missing = scratch.0.join("missing").into_os_string();
    assert_eq!(claimed(missing), None, "no directory stands");
    expect_child(&scratch.0);
    assert_eq!(claimed(place.clone()), Some(scratch.0.clone()));
    assert_eq!(listing(&scratch.0), Vec::<String>::new());
    assert_eq!(claimed(place), None, "the token names one start");
}
