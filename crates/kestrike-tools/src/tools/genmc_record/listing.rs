//! The lenient listing of a directory that `genmc-record` and `reach-measure` share. The module
//! builds on every host, where the record itself builds on Linux alone.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::Path;

use crate::text::Text;
use crate::tools::json_field::document::{Stop, backslashed};

/// `names` returns an empty vector if `listing` or any entry yields `PermissionDenied`,
/// discarding any names already collected.
fn names(
    listing: io::Result<impl Iterator<Item = io::Result<OsString>>>,
) -> io::Result<Vec<OsString>> {
    match listing.and_then(Iterator::collect) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Ok(Vec::new()),
        names => names,
    }
}

/// `listed` follows symbolic links and returns an empty vector when `is_dir(directory)` yields
/// `Ok(false)` or when `fs::read_dir` or an entry yields `PermissionDenied`.
///
/// # Errors
///
/// `listed` refuses any `is_dir` error, including `PermissionDenied`, and a listing
/// that fails with an error other than `PermissionDenied`.
pub(crate) fn listed(directory: &Path) -> Result<Vec<OsString>, Stop> {
    let shown = backslashed(&Text::from_os(directory.as_os_str()));
    let failed = |error: io::Error| Stop::refused(format!("{shown}: {error}"));
    if !crate::ownership::is_dir(directory).map_err(|error| failed(error.into_error()))? {
        return Ok(Vec::new());
    }
    let listing = fs::read_dir(directory)
        .map(|listing| listing.map(|entry| entry.map(|entry| entry.file_name())));
    names(listing).map_err(failed)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::paths::tests::Scratch;

    fn listing(last: i32) -> io::Result<std::vec::IntoIter<io::Result<OsString>>> {
        Ok(vec![Ok("a".into()), Err(io::Error::from_raw_os_error(last))].into_iter())
    }

    #[test]
    fn an_entry_that_a_permission_denies_empties_the_listing_and_another_error_is_returned() {
        assert_eq!(names(listing(libc::EACCES)).ok(), Some(Vec::new()));
        let denied = Err::<std::vec::IntoIter<_>, _>(io::Error::from_raw_os_error(libc::EPERM));
        assert_eq!(names(denied).ok(), Some(Vec::new()));
        let failed = names(listing(libc::EIO)).map_err(|error| error.raw_os_error());
        assert_eq!(failed, Err(Some(libc::EIO)));
    }

    #[test]
    fn a_denied_listing_is_empty_and_a_denied_lookup_is_refused() {
        // SAFETY: `geteuid` takes no argument and always succeeds.
        if unsafe { libc::geteuid() } == 0 {
            println!("skipped: root passes a closed directory");
            return;
        }
        let scratch = Scratch::new("lenient-listing");
        let mode = |path: &Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("the mode is set");
        };
        let unlisted = scratch.0.join("unlisted");
        let below = scratch.0.join("unsearched/below");
        for directory in [&unlisted, &below] {
            fs::create_dir_all(directory).expect("the directory is made");
            fs::write(directory.join("entry"), "").expect("the entry is written");
        }
        mode(&unlisted, 0o311);
        mode(&scratch.0.join("unsearched"), 0);
        let (empty, refused) = (listed(&unlisted), listed(&below));
        mode(&unlisted, 0o700);
        mode(&scratch.0.join("unsearched"), 0o700);
        assert_eq!(empty, Ok(Vec::new()));
        let stop = refused.expect_err("the lookup is denied");
        assert!(
            stop.code == 1 && stop.stderr.contains("/unsearched/below: "),
            "{stop:?}"
        );
        assert_eq!(listed(&scratch.0.join("absent")), Ok(Vec::new()));
        assert_eq!(listed(&unlisted.join("entry")), Ok(Vec::new()));
        assert_eq!(listed(&unlisted), Ok(vec![OsString::from("entry")]));
    }
}
