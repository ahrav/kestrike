//! The module
//! builds on every host, where the record itself builds on Linux alone.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::Path;

use crate::text::Text;
use crate::tools::json_field::document::{Stop, backslashed};

/// `listed` follows symbolic links and returns an empty vector when `is_dir(directory)` yields
/// `Ok(false)`.
///
/// # Errors
///
/// `listed` returns an error if `is_dir`, `fs::read_dir`, or reading an entry fails.
pub(crate) fn listed(directory: &Path) -> Result<Vec<OsString>, Stop> {
    let shown = backslashed(&Text::from_os(directory.as_os_str()));
    let failed = |error: io::Error| Stop::refused(format!("{shown}: {error}"));
    if !crate::ownership::is_dir(directory).map_err(|error| failed(error.into_error()))? {
        return Ok(Vec::new());
    }
    fs::read_dir(directory)
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect()
        })
        .map_err(failed)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::paths::tests::Scratch;

    #[test]
    fn a_refused_listing_and_a_denied_lookup_are_refused_with_their_path() {
        // SAFETY: `geteuid` takes no argument and always succeeds.
        if unsafe { libc::geteuid() } == 0 {
            println!("skipped: root passes a closed directory");
            return;
        }
        let scratch = Scratch::new("refused-listing");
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
        let ended = [
            (listed(&unlisted), "/unlisted: "),
            (listed(&below), "/unsearched/below: "),
        ];
        mode(&unlisted, 0o700);
        mode(&scratch.0.join("unsearched"), 0o700);
        for (ended, path) in ended {
            let stop = ended.expect_err(path);
            assert!(stop.code == 1 && stop.stderr.contains(path), "{stop:?}");
        }
        assert_eq!(listed(&scratch.0.join("absent")), Ok(Vec::new()));
        assert_eq!(listed(&unlisted.join("entry")), Ok(Vec::new()));
        assert_eq!(listed(&unlisted), Ok(vec![OsString::from("entry")]));
    }
}
