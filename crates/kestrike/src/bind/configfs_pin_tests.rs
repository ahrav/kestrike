//! The in-use check pins each configfs directory it reads beneath the
//! host's root.

use std::ffi::CString;
use std::fs;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::thread;
use std::time::Duration;

use super::fixture::{Fixture, make_fifo, mountinfo, release};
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

#[test]
fn a_conventional_configfs_directory_whose_parent_is_a_file_or_a_link_refuses() {
    let file = Fixture::new(4096);
    fs::remove_dir_all(file.host.sys.join("kernel")).unwrap();
    file.file("sys/kernel", "");
    assert_eq!(
        file.host.check_unused("nvme1n1").map(drop),
        REFUSED,
        "sys/kernel a regular file: the open beneath the root fails with ENOTDIR"
    );
    let link = Fixture::new(4096);
    let kernel = link.host.sys.join("kernel");
    fs::rename(&kernel, link.host.sys.join("kernel-kept")).unwrap();
    symlink("kernel-kept", &kernel).unwrap();
    assert!(
        kernel.join("uevent_seqnum").exists(),
        "premise: every entry of sys/kernel reads through the link"
    );
    assert_eq!(
        link.host.check_unused("nvme1n1").map(drop),
        REFUSED,
        "sys/kernel a link: the open beneath the root follows no link"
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

const TABLE: &str =
    "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\nconfigfs /config configfs rw 0 0\n";

/// The check reads the swap table after it pins the configfs directories.
/// With a FIFO as the swap table, `change` runs at that read.
fn checked_after(fixture: &Fixture, change: impl FnOnce() + Send) -> Result<(), IdentityError> {
    let swaps = fixture.host.proc.join("swaps");
    fs::remove_file(&swaps).unwrap();
    make_fifo(&swaps);
    thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut sink = fs::OpenOptions::new().write(true).open(&swaps).unwrap();
            change();
            let _sent = sink.write_all(b"Filename Type Size Used Priority\n");
        });
        let checked = fixture.host.check_unused("nvme1n1").map(drop);
        let _reader = release(&swaps);
        writer.join().unwrap();
        checked
    })
}

fn checked_with_a_second_table(second: &str) -> Result<(), IdentityError> {
    let fixture = Fixture::new(4096);
    fixture.mounts(TABLE);
    let table = fixture.host.proc.join("thread-self/mountinfo");
    checked_after(&fixture, || {
        fs::write(&table, mountinfo(second, "/")).unwrap();
    })
}

#[test]
fn a_path_renamed_behind_the_pin_still_reads_the_held_listing() {
    let fixture = Fixture::new(4096);
    fixture.mounts(&TABLE.replace("/config", "/mnt/config"));
    let namespace = "mnt/config/nvmet/subsystems/nqn.2026-12.test:export/namespaces/1";
    fixture.file(&format!("{namespace}/device_path"), "/dev/nvme1n1\n");
    fixture.file(&format!("{namespace}/enable"), "1\n");
    let checked = checked_after(&fixture, || {
        fs::rename(fixture.root.join("mnt"), fixture.root.join("moved")).unwrap();
        fs::create_dir_all(fixture.root.join("mnt/config")).unwrap();
    });
    assert!(
        fixture.root.join("moved/config/nvmet").exists()
            && !fixture.root.join("mnt/config/nvmet").exists(),
        "premise: the listing moved and an empty directory stands at the listed path"
    );
    assert_eq!(
        checked,
        Err(IdentityError::InUse("nvme1n1".into())),
        "the export under the held directory, with /mnt renamed behind the pin"
    );
}

#[test]
fn a_held_directory_inside_the_mount_whose_id_its_record_carries_refuses() {
    let fixture = Fixture::new(4096);
    let config = fixture.root.join("config");
    fs::create_dir_all(&config).unwrap();
    let held = fs::File::open(&config).unwrap();
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", held.as_raw_fd())).unwrap();
    let id: u64 = (info.lines())
        .find_map(|line| line.strip_prefix("mnt_id:\t"))
        .and_then(|id| id.trim().parse().ok())
        .expect("premise: procfs reports the descriptor's mount ID");
    let record =
        |id: u64, at: &str, kind: &str| format!("{id} {id} 0:25 / {at} rw - {kind} {kind} rw\n");
    let (root, sysfs) = (record(id + 1, "/", "xfs"), record(id + 2, "/sys", "sysfs"));
    fixture.table(&format!(
        "{root}{sysfs}{}",
        record(id, "/config", "configfs")
    ));
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Ok(()),
        "premise: the planted mount ID matches the record"
    );
    let live = Host {
        file_nodes: false,
        ..fixture.host.clone()
    };
    assert_eq!(
        live.check_unused("nvme1n1").map(drop),
        REFUSED,
        "statx gives the held directory the record's mount ID {id} and no mount-root attribute"
    );
}

#[test]
fn a_stack_listed_with_its_top_record_first_plants_the_top_record_s_mount_id() {
    let fixture = Fixture::new(4096);
    let namespace = "config/nvmet/subsystems/nqn.2026-12.test:export/namespaces/1";
    fixture.file(&format!("{namespace}/device_path"), "/dev/nvme1n1\n");
    fixture.file(&format!("{namespace}/enable"), "1\n");
    fixture.table(
        "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n21 20 0:25 / /sys rw - sysfs sysfs rw\n\
         23 22 0:30 / /config rw - configfs configfs rw\n\
         22 20 0:30 / /config rw - configfs configfs rw\n",
    );
    assert_eq!(
        fs::read_to_string(fixture.root.join("config/.mount-id")).unwrap(),
        "23\n",
        "the record stacked on top, listed first"
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "the export under the configfs mount on top of the stack"
    );
}

#[test]
fn a_second_table_that_gives_a_held_mount_id_to_another_type_refuses() {
    assert_eq!(
        checked_with_a_second_table(TABLE),
        Ok(()),
        "premise: the same table at the second read"
    );
    let retyped = TABLE.replace("configfs /config configfs", "tmpfs /config tmpfs");
    assert_ne!(retyped, TABLE, "premise: the record is replaced");
    assert_eq!(
        checked_with_a_second_table(&retyped),
        REFUSED,
        "the held mount ID names a tmpfs at /config in the second table"
    );
}

#[test]
fn a_second_table_that_moves_a_held_configfs_mount_refuses() {
    let moved = TABLE.replace("/config", "/moved");
    assert_ne!(moved, TABLE, "premise: the record is replaced");
    assert_eq!(
        checked_with_a_second_table(&moved),
        REFUSED,
        "the held mount ID names a configfs at /moved in the second table"
    );
}

#[test]
fn a_second_table_that_lists_a_mount_inside_a_held_configfs_mount_refuses() {
    let covered = format!("{TABLE}tmpfs /config/nvmet tmpfs rw 0 0\n");
    assert_eq!(
        checked_with_a_second_table(&covered),
        REFUSED,
        "the second table lists a mount at /config/nvmet"
    );
}
