//! [`Host::function_left`] returns `true` only when a complete PCI directory scan omits the address, a
//! no-follow lookup returns `NotFound`, and both paths still resolve to the scanned directory.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::time::Duration;

use crate::bind::attachment_change_tests::{ROOT, SYSFS, V2, World, X, opened_on};
use crate::bind::fixture::{answered, listened};
use crate::bind::host::Host;
use crate::exact_child;
use crate::seccomp_tests::reporting;

const CHILD_DEADLINE: Duration = Duration::from_secs(60);
const NO_FOLLOW: u64 = libc::AT_SYMLINK_NOFOLLOW as u64;

fn left_only_under_a_whole_listing(left: impl Fn(&Host, &str) -> bool) {
    let mut world = World::new();
    let host = world.fixture.host.clone();
    assert!(!left(&host, X), "a listed function");
    world.leave(X);
    assert!(left(&host, X), "premise: the whole sysfs lists no X");
    for cover in ["/sys/bus/pci/devices", "/sys/bus/pci", "/sys/bus"] {
        world
            .fixture
            .mounts(&format!("{ROOT}{SYSFS}tmpfs {cover} tmpfs rw 0 0\n"));
        assert!(!left(&host, X), "a mount at {cover}");
    }
    world.fixture.mounts(ROOT);
    assert!(!left(&host, X), "no sysfs at the base");
    for root in ["/bus", "/devices"] {
        world.fixture.rooted_mounts(&[(ROOT, "/"), (SYSFS, root)]);
        assert!(!left(&host, X), "a sysfs subtree {root} at the base");
    }
    world.fixture.mounts(&format!("{ROOT}{SYSFS}"));
    assert!(left(&host, X), "the whole sysfs again");
    world.attach(V2, X);
    assert!(
        !left(&host, "0000:00:1F.0"),
        "a listed function in capitals"
    );
}

/// [`Host::function_left`] returns `true` for an address only under a whole sysfs whose uncovered listing of
/// PCI functions omits the address.
#[test]
fn a_function_has_left_only_under_a_whole_sysfs_whose_listing_no_mount_covers() {
    left_only_under_a_whole_listing(Host::function_left);
}

/// A covering mount makes the listing inconclusive: `left` must return `false` even after the function at
/// [`X`] leaves.
#[test]
#[should_panic(expected = "a mount at /sys/bus/pci/devices")]
fn negative_control_a_judgment_from_the_function_s_attributes_alone_fails_the_table() {
    left_only_under_a_whole_listing(|host, bdf| host.pci_id(bdf).is_none());
}

fn left_world() -> (World, Host, PathBuf) {
    let mut world = World::new();
    let host = world.fixture.host.clone();
    world.leave(X);
    let listing = fs::canonicalize(host.sys.join("bus/pci/devices")).unwrap();
    assert!(host.function_left(X), "premise: the listing omits X");
    (world, host, listing)
}

/// [`Host::function_left`] returns `false` if the scan omits a dangling symlink at the address, or if the
/// lookup of the address fails with `EACCES`.
#[test]
fn a_function_has_left_only_where_a_lookup_of_its_name_that_follows_no_link_finds_no_entry() {
    exact_child::run(
        "bind::identity::function_left_tests::a_function_has_left_only_where_a_lookup_of_its_name_that_follows_no_link_finds_no_entry",
        CHILD_DEADLINE,
        lookup_rows,
    );
}

fn lookup_rows() {
    let (_world, host, listing) = left_world();
    symlink("../../../devices/left", listing.join(X)).unwrap();
    let mut reads = 0;
    let left = answered(
        &reporting(&[libc::SYS_getdents64]),
        || host.function_left(X),
        |call| {
            (opened_on(call).as_deref() == Some(listing.as_path())).then(|| {
                reads += 1;
                Ok(0)
            })
        },
    );
    assert_eq!(
        (left, reads),
        (false, 1),
        "a link at X that leads nowhere and that the listing's one read omitted"
    );
    fs::remove_file(listing.join(X)).unwrap();
    let mut lookups = 0;
    let left = listened(
        &reporting(&[libc::SYS_newfstatat]),
        || host.function_left(X),
        |call| {
            let lookup =
                call.args[3] == NO_FOLLOW && opened_on(call).as_deref() == Some(listing.as_path());
            lookup.then(|| {
                lookups += 1;
                libc::EACCES
            })
        },
    );
    assert_eq!(
        (left, lookups),
        (false, 1),
        "a lookup of X that fails with EACCES"
    );
    assert!(
        host.function_left(X),
        "the same lookup, answered by the kernel"
    );
}

/// [`Host::function_left`] returns `false` if another directory replaces the listing during the scan, at the
/// listing's path or under the held sysfs root.
#[test]
fn a_function_has_left_only_where_the_path_and_the_held_root_both_name_the_scanned_listing() {
    exact_child::run(
        "bind::identity::function_left_tests::a_function_has_left_only_where_the_path_and_the_held_root_both_name_the_scanned_listing",
        CHILD_DEADLINE,
        end_of_scan_rows,
    );
}

fn end_of_scan_rows() {
    for at_the_path_alone in [true, false] {
        let (_world, host, listing) = left_world();
        let sys = fs::canonicalize(&host.sys).unwrap();
        let scanned = sys.join("bus/pci/scanned");
        let replace = || {
            fs::rename(&listing, &scanned).unwrap();
            fs::create_dir(&listing).unwrap();
        };
        let (mut replaced, mut back) = (0, 0);
        let left = listened(
            &reporting(&[libc::SYS_newfstatat]),
            || host.function_left(X),
            |call| {
                let on = opened_on(call)?;
                let lookup = call.args[3] == NO_FOLLOW && on == listing;
                let held = call.args[3] == 0 && on == sys;
                if at_the_path_alone && lookup || !at_the_path_alone && held {
                    replace();
                    replaced += 1;
                } else if held {
                    fs::remove_dir(&listing).unwrap();
                    fs::rename(&scanned, &listing).unwrap();
                    back += 1;
                }
                None
            },
        );
        assert_eq!(
            (left, replaced, back),
            (false, 1, 0),
            "another directory at the listing's path at the scan's end; at the path alone: {at_the_path_alone}"
        );
    }
}
