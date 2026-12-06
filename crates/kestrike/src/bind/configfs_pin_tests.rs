//! The in-use check pins each configfs directory it reads beneath the
//! host's root.

use std::fs;

use super::fixture::Fixture;
use super::identity::IdentityError;

const REFUSED: Result<(), IdentityError> = Err(IdentityError::Unverifiable("configfs"));

#[test]
fn a_conventional_configfs_directory_whose_parent_is_absent_refuses() {
    let fixture = Fixture::new(4096);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Ok(()),
        "premise: an idle host whose conventional directory is absent under sys/kernel"
    );
    assert!(
        !fixture.host.sys.join("kernel/config").exists(),
        "premise: the conventional directory is absent"
    );
    fs::remove_dir_all(fixture.host.sys.join("kernel")).unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        REFUSED,
        "sys/kernel absent; a check that skips the conventional directory refuses with loops"
    );
}
