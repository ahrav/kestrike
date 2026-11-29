//! A restarted test executable claims a token to identify itself as the child.
//!
//! A parent case creates a token file in a directory of its own and names the directory in an
//! environment variable of the process it starts. The started process removes the token, and
//! that removal makes it the child. A process whose variable names a directory without the token
//! runs the case's own rows.

#[cfg(target_os = "linux")]
mod run;

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
pub(crate) use run::{
    Start, bounded, shell_token, started_by_shell, with_shell_token, without_token,
};

/// The name of the token file in a start's directory.
pub(crate) const TOKEN: &str = "started-again";

/// The child may resolve a relative `place` against a different working directory.
pub(crate) fn expect_child(place: &Path) {
    assert!(
        place.is_absolute(),
        "{} names a directory from the working directory",
        place.display()
    );
    #[cfg(target_os = "linux")]
    run::bound_the_chain();
    let token = place.join(TOKEN);
    File::create_new(&token).unwrap_or_else(|error| panic!("{}: {error}", token.display()));
}

/// An existing token in `place` marks an unclaimed start. Removing the token claims that start.
pub(crate) fn unclaimed(place: &Path) -> bool {
    fs::symlink_metadata(place.join(TOKEN)).is_ok()
}

/// Returns the directory in `variable` when this call removes the parent's token from it, and
/// `None` when `variable` is unset or the token is absent.
///
/// # Panics
///
/// `started_again` panics where an entry at the token's name cannot be removed.
pub(crate) fn started_again(variable: &str) -> Option<PathBuf> {
    claimed(std::env::var_os(variable)?)
}

/// Returns `place` when this call removes the token from it, and `None` when `place` holds no
/// token or is missing.
pub(crate) fn claimed(place: OsString) -> Option<PathBuf> {
    let place = PathBuf::from(place);
    removed(&place.join(TOKEN)).then_some(place)
}

/// Returns `true` if the call removes `token` and `false` if `token` is absent.
fn removed(token: &Path) -> bool {
    match fs::remove_file(token) {
        Ok(()) => true,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            false
        }
        Err(error) => panic!("{} stands and cannot be removed: {error}", token.display()),
    }
}

#[test]
fn a_relative_directory_takes_no_token() {
    let payload =
        std::panic::catch_unwind(|| expect_child(Path::new("kestrike-tools-relative-start")))
            .expect_err("a relative directory is refused");
    let message = payload
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message");
    assert_eq!(
        message,
        "kestrike-tools-relative-start names a directory from the working directory"
    );
    assert!(fs::symlink_metadata("kestrike-tools-relative-start").is_err());
}
