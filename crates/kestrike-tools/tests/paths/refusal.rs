//! The `tools` test executable's build of the checked scratch helper refuses a parent below a
//! directory that group or others can write with no sticky bit. The helper's text is one for both
//! builds, and the library's unit tests hold its rules, among them the refusal of the temporary
//! directory by `new`, which they read from a child process. This case holds what this build adds
//! to the text: the `SHARED` that the includer supplies, by which the lineage check and the strict
//! look above a parent know such a directory, for each of its two bits.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::paths::tests::{Scratch, shared_above};
use crate::scratch_support::scratch_root;

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// A private directory inside a directory that group, others or both can write is refused as a
/// parent by the sentence that names both, ahead of any `mkdir`: the private directory stays empty
/// and keeps the modification time the row gave it, which an entry made and removed there would
/// move. The strict look names the open directory in each row, and names it too where it is
/// sticky, which the lineage check passes. The case makes its directories under the scratch root,
/// whose lineage the strict rule passes, so the open directory is the first member from the root
/// that either rule refuses.
#[test]
fn a_parent_below_a_directory_that_group_or_others_can_write_is_refused_before_mkdir() {
    let scratch = Scratch::within(scratch_root(), "paths-refusal");
    let open = scratch.0.join("open");
    let inner = open.join("inner");
    for path in [&open, &inner] {
        DirBuilder::new()
            .mode(0o700)
            .create(path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
    let listing =
        fs::File::open(&inner).unwrap_or_else(|error| panic!("{}: {error}", inner.display()));
    let sentence = format!(
        "the scratch parent {} lies in {}, which another account owns or which group or others \
         can write without the sticky bit; use a private directory, one that you own and only you \
         can write",
        inner.display(),
        open.display()
    );
    for mode in [0o777, 0o770, 0o702] {
        listing
            .set_modified(UNIX_EPOCH)
            .unwrap_or_else(|error| panic!("{}: {error}", inner.display()));
        set_mode(&open, mode);
        let refused = std::panic::catch_unwind(|| Scratch::within(&inner, "paths-refusal-inner"));
        let strict = shared_above(&inner);
        set_mode(&open, 0o700);
        assert_eq!(strict, std::slice::from_ref(&open), "{mode:o}");
        let panic = refused
            .err()
            .unwrap_or_else(|| panic!("{mode:o}: {} is refused", inner.display()));
        assert_eq!(panic.downcast_ref::<String>(), Some(&sentence), "{mode:o}");
        let entries = fs::read_dir(&inner)
            .unwrap_or_else(|error| panic!("{}: {error}", inner.display()))
            .count();
        assert_eq!(entries, 0, "{mode:o}: the refused parent holds an entry");
        let modified = listing
            .metadata()
            .and_then(|status| status.modified())
            .unwrap_or_else(|error| panic!("{}: {error}", inner.display()));
        assert_eq!(
            modified, UNIX_EPOCH,
            "{mode:o}: an entry was made and removed"
        );
    }
    set_mode(&open, 0o1777);
    let strict = shared_above(&inner);
    let passed = std::panic::catch_unwind(|| Scratch::within(&inner, "paths-refusal-inner"));
    set_mode(&open, 0o700);
    assert_eq!(strict, [open], "1777");
    assert!(passed.is_ok(), "1777: the lineage check passes {inner:?}");
}
