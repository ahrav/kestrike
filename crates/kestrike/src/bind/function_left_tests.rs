use crate::bind::attachment_change_tests::{ROOT, SYSFS, V2, World, X};
use crate::bind::host::Host;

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
