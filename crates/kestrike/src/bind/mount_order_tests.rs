//! Two mount records with the same parent ID and mount point leave path
//! lookup ambiguous in either row order.

use std::fs;

use super::fixture::{Fixture, VOLUME};
use super::identity::IdentityError;
use super::kind::DeviceRequest;

const ROOT: &str =
    "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n19 20 0:24 / /proc rw - proc proc rw\n";

#[test]
fn two_mounts_on_one_parent_at_one_point_read_as_covered_in_either_order() {
    let fixture = Fixture::new(4096);
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    let sysfs = "21 20 0:25 / /sys rw - sysfs sysfs rw\n";
    let tmpfs = "22 20 0:40 / /sys rw - tmpfs tmpfs rw\n";
    let resolve = |rows: &[&str]| {
        fixture.table(&format!("{ROOT}{}", rows.concat()));
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME))
    };
    assert_eq!(
        resolve(&[sysfs]),
        Err(IdentityError::NotFound),
        "premise: the whole sysfs alone answers a missing listing"
    );
    for rows in [[sysfs, tmpfs], [tmpfs, sysfs]] {
        assert_eq!(
            resolve(&rows),
            Err(IdentityError::Unverifiable("controllers")),
            "a tmpfs and a whole sysfs at /sys on one parent: {rows:?}"
        );
    }
    let escaped = "22 20 0:40 / /\\163ys rw - tmpfs tmpfs rw\n";
    for rows in [[sysfs, escaped], [escaped, sysfs]] {
        assert_eq!(
            resolve(&rows),
            Err(IdentityError::Unverifiable("controllers")),
            "the same pair with the tmpfs's point in its escaped form: {rows:?}"
        );
    }
    let siblings = [
        "22 20 0:40 / /sys rw - tmpfs tmpfs rw\n",
        "23 20 0:41 / /sys rw - tmpfs tmpfs rw\n",
    ];
    let on_one = "24 22 0:25 / /sys rw - sysfs sysfs rw\n";
    assert_eq!(
        resolve(&[siblings[0], siblings[1], on_one]),
        Err(IdentityError::Unverifiable("controllers")),
        "a whole sysfs, listed last, stacked on one of two tmpfs siblings at /sys"
    );
    let stacked = "22 21 0:25 / /sys rw - sysfs sysfs rw\n";
    for rows in [[sysfs, stacked], [stacked, sysfs]] {
        assert_eq!(
            resolve(&rows),
            Err(IdentityError::NotFound),
            "a whole sysfs stacked on a whole sysfs by its parent link: {rows:?}"
        );
    }
    let hidden = [
        "22 20 0:40 / /sys/class/nvme rw - tmpfs tmpfs rw\n",
        "23 20 0:41 / /sys/class/nvme rw - tmpfs tmpfs rw\n",
    ];
    assert_eq!(
        resolve(&[sysfs, hidden[0], hidden[1]]),
        Err(IdentityError::NotFound),
        "two siblings of the sysfs at one point below it, which path lookup does not reach"
    );
}

#[test]
fn a_tie_at_the_base_covers_a_read_below_it_whichever_row_is_last() {
    let fixture = Fixture::new(4096);
    let first = "21 20 0:25 / /sys rw - sysfs sysfs rw\n";
    let second = "22 20 0:25 / /sys rw - sysfs sysfs rw\n";
    let below = "23 21 0:40 / /sys/class rw - tmpfs tmpfs rw\n";
    let check = |rows: &[&str]| {
        fixture.table(&format!("{ROOT}{}", rows.concat()));
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    assert_eq!(check(&[first]), Ok(()), "premise: one whole sysfs at /sys");
    for rows in [[first, below, second], [second, first, below]] {
        assert_eq!(
            check(&rows),
            Err(IdentityError::Unverifiable("dev")),
            "two whole sysfs mounts at /sys on one parent and a tmpfs on the first: {rows:?}"
        );
    }
}

#[test]
fn two_whole_configfs_mounts_on_one_parent_at_one_point_show_no_listing() {
    let fixture = Fixture::new(4096);
    let sysfs = "21 20 0:25 / /sys rw - sysfs sysfs rw\n";
    let configfs =
        |id: u32, parent: u32| format!("{id} {parent} 0:30 / /config rw - configfs configfs rw\n");
    let check = |rows: &[String]| {
        fixture.table(&format!("{ROOT}{sysfs}{}", rows.concat()));
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    assert_eq!(
        check(&[configfs(22, 20)]),
        Ok(()),
        "premise: one whole configfs at /config"
    );
    assert_eq!(
        check(&[configfs(22, 20), configfs(23, 22)]),
        Ok(()),
        "premise: a second whole configfs stacked on the first by its parent link"
    );
    assert_eq!(
        check(&[configfs(22, 20), configfs(23, 20)]),
        Err(IdentityError::Unverifiable("configfs")),
        "two whole configfs mounts at /config on one parent"
    );
    let alias = "24 20 0:30 / /mnt/config rw - configfs configfs rw\n".to_owned();
    assert_eq!(
        check(&[configfs(22, 20), alias.clone()]),
        Ok(()),
        "premise: one whole configfs at /config and another at /mnt/config"
    );
    assert_eq!(
        check(&[configfs(22, 20), configfs(23, 20), alias]),
        Err(IdentityError::Unverifiable("configfs")),
        "the tied pair at /config beside a whole configfs at /mnt/config"
    );
}

#[test]
fn a_tied_pair_refuses_the_in_use_check_wherever_a_scanned_point_meets_it() {
    let fixture = Fixture::new(4096);
    let sysfs = "21 20 0:25 / /sys rw - sysfs sysfs rw\n";
    let check = |rows: &[&str]| {
        fixture.table(&format!("{ROOT}{}", rows.concat()));
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    let refused = Err(IdentityError::Unverifiable("configfs"));
    let cover = "22 20 0:40 / /sys rw - tmpfs tmpfs rw\n";
    for rows in [[sysfs, cover], [cover, sysfs]] {
        assert_eq!(
            check(&rows),
            Err(IdentityError::Unverifiable("dev")),
            "an entry under a tmpfs and a whole sysfs at /sys on one parent: {rows:?}"
        );
    }
    let below = "25 21 0:30 / /sys/kernel/config rw - configfs configfs rw\n";
    assert_eq!(
        check(&[sysfs, cover, below]),
        Err(IdentityError::Unverifiable("dev")),
        "the pair at /sys with a configfs attached below the sysfs"
    );
    let configfs = "22 20 0:30 / /config rw - configfs configfs rw\n";
    let tmpfs = "23 20 0:40 / /config rw - tmpfs tmpfs rw\n";
    let alias = "24 20 0:30 / /mnt/config rw - configfs configfs rw\n";
    for rows in [[sysfs, configfs, tmpfs], [sysfs, tmpfs, configfs]] {
        assert_eq!(
            check(&rows),
            refused,
            "a tmpfs and a configfs at /config on one parent: {rows:?}"
        );
        assert_eq!(
            check(&[rows[0], rows[1], rows[2], alias]),
            refused,
            "the same pair beside a whole configfs at /mnt/config: {rows:?}"
        );
    }
    let pair = [
        "22 20 0:40 / /mnt rw - tmpfs tmpfs rw\n",
        "23 20 0:41 / /mnt rw - tmpfs tmpfs rw\n",
    ];
    let attached = "24 22 0:30 / /mnt/config rw - configfs configfs rw\n";
    assert_eq!(
        check(&[sysfs, pair[0], attached]),
        Ok(()),
        "premise: a whole configfs on one tmpfs at /mnt"
    );
    assert_eq!(
        check(&[sysfs, pair[0], pair[1], attached]),
        refused,
        "a configfs attached below one of two tied mounts at /mnt"
    );
    let conventional = [
        "22 21 0:40 / /sys/kernel/config rw - tmpfs tmpfs rw\n",
        "23 21 0:41 / /sys/kernel/config rw - tmpfs tmpfs rw\n",
    ];
    assert_eq!(
        check(&[sysfs, conventional[0]]),
        Ok(()),
        "premise: one tmpfs at the conventional directory, which is then left out"
    );
    assert_eq!(
        check(&[sysfs, conventional[0], conventional[1]]),
        refused,
        "two tied mounts at the conventional directory"
    );
}
