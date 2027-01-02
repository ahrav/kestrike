//! `Pass::still` answers `true` only while every directory that was absent at its `watch` call is still absent: the
//! kernel registers a configfs subsystem's directory with no event, so a listing that appears is seen by its
//! presence alone. These tests hold `Pass::still` to that in the one state where presence is not read by a
//! successful `lstat`: the directory appeared and the `lstat` that looks for it fails with an error other than
//! `NotFound`.
//!
//! The tests make that error as a user other than root, by taking the search permission of the directory's parent
//! away (`EACCES`). Root, which the bind tool runs as, passes that permission check; for root the `lstat` of an
//! existing entry fails when the kernel cannot allocate during the path walk (`ENOMEM`), which a test cannot make,
//! so the test that needs the error returns before its first step as root.

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::{Changes, Pass};
use crate::bind::fixture::{inotify_premise, not_run};

/// A scratch directory of this test, removed with its search permission restored when the test ends.
/// This `Scratch` stays apart from the tools crate's checked helper: that helper is test-build code
/// of the tools crate, and this crate has no dependency edge to it.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let root = crate::scratch::own_dir(
            &crate::bind::fixture::temp_base(),
            &format!("absent-lstat-{name}"),
            0o700,
        );
        fs::create_dir(root.join("config")).expect("premise: the scratch directory is created");
        Self(root)
    }

    /// The parent of the listing, standing in for a configfs mount.
    fn parent(&self) -> PathBuf {
        self.0.join("config")
    }

    fn search(&self, allowed: bool) {
        let mode = if allowed { 0o700 } else { 0o000 };
        fs::set_permissions(self.parent(), fs::Permissions::from_mode(mode))
            .expect("premise: the parent's mode is set");
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::set_permissions(self.parent(), fs::Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A pass that asked to watch `listing` while it did not exist, as `Host::passed_through` asks for
/// `<configfs>/nvmet/subsystems` before the module registers it.
fn watched_absent<'a>(changes: &'a Changes, listing: &Path) -> Pass<'a> {
    let pass = changes.pass().expect("premise: the queue is read");
    let refused = pass
        .watch(listing)
        .expect_err("premise: the listing does not exist yet");
    assert_eq!(
        refused.kind(),
        ErrorKind::NotFound,
        "premise: the watch finds the listing absent"
    );
    assert!(
        matches!(pass.still(), Ok(true)),
        "premise: a pass whose absent listing is still absent has seen no change"
    );
    pass
}

/// The listing appears, with no event because nothing watches its parent, and the `lstat` that looks for it then
/// fails with an error other than `NotFound`. The listing is present, so the pass must not answer `true`: either
/// `false` or the error leaves the caller without an admitted reading.
#[test]
fn a_listing_that_appeared_and_cannot_be_examined_is_not_still_absent() {
    // The `lstat` failure below is a search permission, which root passes.
    // SAFETY: reads the effective user ID.
    if unsafe { libc::geteuid() } == 0 {
        not_run("root searches a directory whatever its mode, so no `lstat` of the listing fails");
        return;
    }
    let scratch = Scratch::new("denied");
    let listing = scratch.parent().join("subsystems");
    let changes = Changes::new().unwrap_or_else(|error| panic!("{}", inotify_premise(error)));
    let pass = watched_absent(&changes, &listing);

    fs::create_dir(&listing).expect("premise: the listing appears");
    scratch.search(false);
    let examined = listing.symlink_metadata();
    assert_eq!(
        examined.as_ref().map(drop).map_err(std::io::Error::kind),
        Err(ErrorKind::PermissionDenied),
        "premise: the listing exists and its lstat fails with an error other than NotFound (this needs a user other than root)"
    );

    let still = pass.still();
    scratch.search(true);
    assert!(
        listing.symlink_metadata().is_ok(),
        "premise: the listing was present while the pass answered"
    );
    assert!(
        !matches!(still, Ok(true)),
        "Pass::still answers true only while every directory that was absent at its watch call is still absent; \
         the listing is present and the pass answered {still:?}"
    );
}

/// The same steps with the parent searchable. The listing's presence is read and
/// the pass answers `false`; and a listing that never appears, under a parent that stays searchable, leaves the
/// pass at `true`.
#[test]
fn a_listing_that_appeared_and_can_be_examined_is_a_change_and_an_absent_one_is_none() {
    let scratch = Scratch::new("readable");
    let listing = scratch.parent().join("subsystems");
    let changes = Changes::new().unwrap_or_else(|error| panic!("{}", inotify_premise(error)));
    let pass = watched_absent(&changes, &listing);
    let other = watched_absent(&changes, &scratch.parent().join("never"));

    fs::create_dir(&listing).expect("premise: the listing appears");
    assert!(
        matches!(pass.still(), Ok(false)),
        "a listing that appeared is a change"
    );
    assert!(
        matches!(other.still(), Ok(true)),
        "a listing that stays absent is none"
    );
}
