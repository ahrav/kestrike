//! The in-use check pins each configfs directory it reads beneath the
//! host's root.

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::Duration;

use super::fixture::Fixture;
use super::host::Host;
use super::identity::IdentityError;
use crate::exact_child;

const REFUSED: Result<(), IdentityError> = Err(IdentityError::Unverifiable("configfs"));

const CHILD_DEADLINE: Duration = Duration::from_secs(60);
const DESCRIPTORS: u32 = 1024;

const NO_USER_NAMESPACE: i32 = 3;
const NO_ID_MAP: i32 = 4;
const NO_CHROOT: i32 = 5;
const PIN_REFUSED: i32 = 10;
const LISTING_READ: i32 = 11;
const WALK_REACHED: i32 = 12;
const ANSWERED: i32 = 13;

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

/// The fixture gives `/config` and `/decoy` the same mount ID, so the ID
/// alone cannot distinguish them.
fn aliased(alias: &str) -> Fixture {
    let fixture = Fixture::new(4096);
    fixture.mounts(
        "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n\
         tmpfs /sys/kernel/config tmpfs rw 0 0\nconfigfs /config configfs rw 0 0\n",
    );
    let namespace = "config/nvmet/subsystems/nqn.2026-12.test:export/namespaces/1";
    fixture.file(&format!("{namespace}/device_path"), "/dev/absent\n");
    fixture.file(&format!("{namespace}/enable"), "1\n");
    let id = fs::read_to_string(fixture.root.join("config/.mount-id")).unwrap();
    fixture.file("decoy/.mount-id", &id);
    let descriptors = fixture.host.proc.join("self/fd");
    fs::create_dir_all(&descriptors).unwrap();
    for descriptor in 0..DESCRIPTORS {
        symlink(alias, descriptors.join(descriptor.to_string())).unwrap();
    }
    fixture
}

/// A new user namespace grants its creator the capability `chroot`
/// requires.
fn checked_under(root: &Path) -> i32 {
    // SAFETY: both calls read this process's credentials.
    let (user, group) = unsafe { (libc::geteuid(), libc::getegid()) };
    // SAFETY: `unshare` takes its flags by value, and the forked copy has
    // one thread.
    if unsafe { libc::unshare(libc::CLONE_NEWUSER) } != 0 {
        return NO_USER_NAMESPACE;
    }
    let mapped = fs::write("/proc/self/setgroups", "deny").is_ok()
        && fs::write("/proc/self/uid_map", format!("0 {user} 1")).is_ok()
        && fs::write("/proc/self/gid_map", format!("0 {group} 1")).is_ok();
    if !mapped {
        return NO_ID_MAP;
    }
    let Ok(path) = CString::new(root.as_os_str().as_bytes()) else {
        return NO_CHROOT;
    };
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    if unsafe { libc::chroot(path.as_ptr()) } != 0 || std::env::set_current_dir("/").is_err() {
        return NO_CHROOT;
    }
    let host = Host {
        file_nodes: true,
        ..Host::system()
    };
    match host.check_unused("nvme1n1").map(drop) {
        Err(IdentityError::Unverifiable("configfs")) => PIN_REFUSED,
        Err(IdentityError::Unverifiable("targets")) => LISTING_READ,
        Err(IdentityError::Unverifiable("processes")) => WALK_REACHED,
        _ => ANSWERED,
    }
}

fn outcome_under(root: &Path) -> i32 {
    let copy = unsafe { libc::fork() };
    assert!(copy >= 0, "fork failed");
    if copy == 0 {
        let code = std::panic::catch_unwind(|| checked_under(root));
        // SAFETY: `_exit` ends the copy before the harness's exit handlers
        // run.
        unsafe { libc::_exit(code.unwrap_or(101)) };
    }
    let mut status = 0;
    // SAFETY: `status` is a valid, writable `c_int`, and `copy` is this
    // process's child.
    assert_eq!(unsafe { libc::waitpid(copy, &mut status, 0) }, copy);
    assert!(libc::WIFEXITED(status), "the copy ended by a signal");
    match libc::WEXITSTATUS(status) {
        NO_USER_NAMESPACE => panic!("unshare(CLONE_NEWUSER) refused on this host"),
        NO_ID_MAP => panic!("the writes of setgroups, uid_map and gid_map were refused"),
        NO_CHROOT => panic!("chroot refused in the user namespace"),
        code => code,
    }
}

#[test]
fn an_alias_that_reaches_another_directory_than_the_held_one_refuses() {
    exact_child::run(
        "bind::configfs_pin_tests::an_alias_that_reaches_another_directory_than_the_held_one_refuses",
        CHILD_DEADLINE,
        || {
            let held = aliased("/config");
            assert_eq!(
                outcome_under(&held.root),
                LISTING_READ,
                "premise: an alias of the held directory reads its listing, whose namespace \
                 names no node"
            );
            let decoy = aliased("/decoy");
            assert_eq!(
                outcome_under(&decoy.root),
                PIN_REFUSED,
                "an alias that reaches the decoy; {WALK_REACHED} is the decoy read as the \
                 listing, up to the process walk, which refuses in a user namespace"
            );
        },
    );
}
