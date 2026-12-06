//! Two mount records with the same parent ID and mount point leave path
//! lookup ambiguous in either row order.

use std::fs;

use super::fixture::{Fixture, VOLUME};
use super::identity::IdentityError;
use super::kind::DeviceRequest;

const ROOT: &str = "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n";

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
}
