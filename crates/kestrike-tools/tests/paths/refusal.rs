//! The `tools` test executable's build of the checked scratch helper refuses a parent below a
//! directory that group and others can write with no sticky bit. The helper's text is one for both
//! builds, and the library's unit tests hold its rules. This case holds what this build adds to the
//! text: the `SHARED` that `mod.rs` supplies, by which the lineage check and the strict look above
//! a parent know such a directory.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::time::UNIX_EPOCH;

use crate::paths::tests::{Scratch, shared_above};

/// A private directory inside a directory of mode 0777 is refused as a parent by the sentence that
/// names both, ahead of any `mkdir`: the private directory stays empty and keeps the modification
/// time the case gave it, which an entry made and removed there would move. The strict look names
/// the open directory too.
#[test]
fn a_parent_below_a_directory_that_group_and_others_can_write_is_refused_before_mkdir() {
    let scratch = Scratch::new("paths-refusal");
    let open = scratch.0.join("open");
    let inner = open.join("inner");
    for path in [&open, &inner] {
        DirBuilder::new()
            .mode(0o700)
            .create(path)
            .expect("the directory is made");
    }
    let listing = fs::File::open(&inner).expect("the directory opens");
    listing.set_modified(UNIX_EPOCH).expect("the time is set");
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).expect("the mode is set");
    let refused = std::panic::catch_unwind(|| Scratch::within(&inner, "paths-refusal-inner"));
    let strict = shared_above(&inner);
    fs::set_permissions(&open, fs::Permissions::from_mode(0o700)).expect("set to 0700");
    assert!(strict.contains(&open), "{strict:?}");
    let panic = refused.err().expect("the parent is refused");
    let said = panic.downcast_ref::<String>();
    let sentence = format!(
        "the scratch parent {} lies in {}, which another account owns or which group or others \
         can write without the sticky bit; use a private directory, one that you own and only you \
         can write",
        inner.display(),
        open.display()
    );
    assert_eq!(said, Some(&sentence));
    let entries = fs::read_dir(&inner).expect("the directory lists").count();
    assert_eq!(entries, 0, "the refused parent holds an entry");
    let status = listing.metadata().expect("the directory reads");
    let modified = status.modified().expect("the time reads");
    assert_eq!(modified, UNIX_EPOCH, "an entry was made and removed");
}
