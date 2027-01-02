//! A missed controller lookup answers `NotFound` only for the listing of the
//! sysfs base it holds open.

use std::ffi::{CStr, CString};
use std::fs;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use super::configfs_pin_tests::{NO_MOUNT, in_a_copy, mounted, own_user_namespace};
use super::fixture::{
    Fixture, VOLUME, make_fifo, mountinfo, not_run, release, run_body, temp_base, watched,
};
use super::held_directory::CALLS as OPENS;
use super::host::Host;
use super::identity::IdentityError;
use super::kind::DeviceRequest;
use super::replay_control::ahead_of;
use crate::exact_child;

const CHILD_DEADLINE: Duration = Duration::from_secs(60);
const NO_USER_NAMESPACE: i32 = 3;
const NO_ID_MAP: i32 = 4;
const NO_CHROOT: i32 = 5;
const CERTIFIED: i32 = 10;
const REFUSED: i32 = 11;
const ANSWERED: i32 = 12;

const TABLE: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
const ABSENT: &str = "vol-0fedcba9876543210";
const DEVICE: &str = "devices/pci0000:00/0000:00:04.0/nvme/nvme0";
const CALLS: usize = 2000;

fn missed(fixture: &Fixture) -> Result<(), IdentityError> {
    (fixture.host.resolve(&DeviceRequest::ebs(ABSENT))).map(drop)
}

#[test]
fn a_held_base_that_is_not_the_selected_mount_s_root_certifies_no_miss() {
    let fixture = Fixture::new(4096);
    fixture.mounts(TABLE);
    assert_eq!(
        missed(&fixture),
        Err(IdentityError::NotFound),
        "premise: the planted mount ID of sys is the sysfs record's"
    );
    fixture.file("sys/.mount-id", "99\n");
    assert_eq!(
        missed(&fixture),
        Err(IdentityError::Unverifiable("controllers")),
        "a clean end with no match, the held base on another mount"
    );
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    assert_eq!(
        missed(&fixture),
        Err(IdentityError::Unverifiable("controllers")),
        "a missing listing, the held base on another mount"
    );
    fixture.mounts(TABLE);
    assert_eq!(
        missed(&fixture),
        Err(IdentityError::NotFound),
        "the missing listing under the held root of the selected mount"
    );
}

#[test]
fn the_resolved_root_is_held_with_search_permission_alone_by_the_configfs_check_and_a_missed_lookup()
 {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if fs::metadata("/proc/self").unwrap().uid() == 0 {
        not_run("root reads a directory of mode 0o300");
        return;
    }
    // A fixture below the canonical name of its base, so that the walk of an entry below it opens the entry's
    // own names and no link's.
    let fixture = Fixture::under(&fs::canonicalize(temp_base()).unwrap(), 4096);
    let released_at = fixture.host.proc.join("sys/kernel/osrelease");
    let names = u32::try_from(released_at.components().count()).unwrap() - 1;
    let mode = |mode: u32| {
        fs::set_permissions(&fixture.root, fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o300);
    let listed = fs::read_dir(&fixture.root)
        .map(drop)
        .map_err(|error| error.kind());
    // The release's read by itself, which the check makes once: its opens are counted apart from the
    // check's open of the root, so that neither count can hide a change of the other.
    OPENS.set(0);
    let _ = super::rings::Release::read(&fixture.host);
    let released = OPENS.replace(0);
    OPENS.set(0);
    let unused = fixture.host.check_unused("nvme1n1").map(drop);
    let checked = OPENS.replace(0);
    fixture.mounts(TABLE);
    OPENS.set(0);
    let lookup = missed(&fixture);
    let looked = OPENS.replace(0);
    mode(0o700);
    assert_eq!(
        released,
        names + 3,
        "the bind module's bounded opens on this thread during one held read of the kernel's release, \
         counted by hand. The walk goes from the root directory down: the root directory, each of the \
         {names} names of {released_at:?} in the directory held above it, `osrelease` once more, since the \
         walk's first open of a name asks a directory and a file refuses that, and the held file for \
         reading by its descriptor's path, which gives the text"
    );
    assert_eq!(
        (listed, unused, lookup),
        (
            Err(std::io::ErrorKind::PermissionDenied),
            Ok(()),
            Err(IdentityError::NotFound)
        ),
        "(a listing of the fixture's root at mode 0o300, the unused check of an idle host, a missed lookup): \
         each holds the resolved root by an `O_PATH` open, which needs search permission alone; an open of \
         the root for reading fails, the check then refuses as configfs and the lookup as controllers"
    );
    assert_eq!(
        (checked.checked_sub(released), looked),
        (Some(1), 1),
        "(the bind module's bounded opens on this thread during the unused check beside those of its one \
         read of the release, during the missed lookup). Each makes one: the `O_PATH` open of the resolved \
         root, the one open that it makes by its path. \
         The counter holds that module's opens alone, so a root opened through the standard library's \
         options leaves none. On a GNU target the answers above show no such open, since the flag reaches \
         the kernel there: the standard library clears from its custom flags what the C library's access \
         mask holds, and under a mask that holds `O_PATH` the open asks to read"
    );
}

fn missed_after(fixture: &Fixture, change: impl FnOnce() + Send) -> Result<(), IdentityError> {
    let planted = fixture.host.sys.join(".mount-id");
    let id = fs::read(&planted).unwrap();
    make_fifo(&planted);
    thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut sink = fs::OpenOptions::new().write(true).open(&planted).unwrap();
            change();
            let _sent = sink.write_all(&id);
        });
        let answered = missed(fixture);
        let _reader = release(&planted);
        writer.join().unwrap();
        fs::remove_file(&planted).unwrap();
        fs::write(&planted, &id).unwrap();
        answered
    })
}

#[test]
fn a_listing_replaced_behind_the_scan_is_not_the_held_base_s_listing() {
    let fixture = Fixture::new(4096);
    fixture.mounts(TABLE);
    assert_eq!(
        missed_after(&fixture, || ()),
        Err(IdentityError::NotFound),
        "premise: the scanned listing is the held base's, with the planted ID read from a FIFO"
    );
    let listing = fixture.host.sys.join("class/nvme");
    let replaced = missed_after(&fixture, || {
        fs::rename(&listing, fixture.host.sys.join("class/moved")).unwrap();
        fs::create_dir(&listing).unwrap();
    });
    assert_eq!(
        replaced,
        Err(IdentityError::Unverifiable("controllers")),
        "another directory stands at class/nvme beneath the held base"
    );
}

fn missed_with_a_second_table(cover: &str) -> Result<(), IdentityError> {
    missed_with_second_records(Some(&mountinfo(&format!("{TABLE}{cover}"), "/")))
}

fn missed_with_second_records(records: Option<&str>) -> Result<(), IdentityError> {
    let fixture = Fixture::new(4096);
    fixture.mounts(TABLE);
    let listing = fixture.host.sys.join("class/nvme");
    fs::rename(listing.join("nvme1"), fixture.host.sys.join("class/hidden")).unwrap();
    // Sysfs lists a controller as a link into `sys/devices`.
    let device = fixture.host.sys.join(DEVICE);
    fs::create_dir_all(device.parent().unwrap()).unwrap();
    fs::rename(listing.join("nvme0"), &device).unwrap();
    symlink(Path::new("../..").join(DEVICE), listing.join("nvme0")).unwrap();
    let table = fixture.host.proc.join("thread-self/mountinfo");
    let (second, at) = (records.map(str::to_owned), table.clone());
    let changed = ahead_of("identityField", move || match second {
        Some(records) => fs::write(&at, records).unwrap(),
        None => fs::remove_file(&at).unwrap(),
    });
    let answered = fixture.host.resolve(&DeviceRequest::ebs(VOLUME));
    drop(changed);
    let stands = fs::read_to_string(&table).ok();
    assert_eq!(stands.as_deref(), records, "premise: the table changed");
    answered.map(drop)
}

#[test]
fn a_cover_of_the_listing_in_the_second_table_alone_certifies_no_miss() {
    assert_eq!(
        missed_with_a_second_table(""),
        Err(IdentityError::NotFound),
        "premise: the listing lacks the serial, and the second table is the first"
    );
    assert_eq!(
        missed_with_a_second_table("tmpfs /sys/class/nvme tmpfs rw 0 0\n"),
        Err(IdentityError::Unverifiable("controllers")),
        "the second table lists a tmpfs at the listing"
    );
    assert_eq!(
        missed_with_a_second_table("tmpfs /sys/class/nvme/nvme0 tmpfs rw 0 0\n"),
        Err(IdentityError::Unverifiable("controllers")),
        "the second table lists a tmpfs inside the listing"
    );
}

#[test]
fn a_second_table_that_cannot_be_read_or_parsed_refuses_the_miss_as_mounts() {
    let unreadable = Err(IdentityError::Unverifiable("mounts"));
    assert_eq!(
        missed_with_second_records(None),
        unreadable,
        "the table is absent at the read with the sys base held"
    );
    assert_eq!(
        missed_with_second_records(Some("20 20 0:20 / / rw\n")),
        unreadable,
        "the table's one record lacks its separator at the read with the sys base held"
    );
}

#[test]
fn a_mount_in_the_devices_tree_in_the_second_table_alone_certifies_no_miss() {
    assert_eq!(
        missed_with_a_second_table("debugfs /sys/kernel/debug debugfs rw 0 0\n"),
        Err(IdentityError::NotFound),
        "control: the second table lists a mount under sys outside the listing and sys/devices"
    );
    for cover in [
        format!("/sys/{DEVICE}/serial"),
        format!("/sys/{DEVICE}"),
        "/sys/devices".to_owned(),
    ] {
        assert_eq!(
            missed_with_a_second_table(&format!("tmpfs {cover} tmpfs rw 0 0\n")),
            Err(IdentityError::Unverifiable("controllers")),
            "the second table lists a tmpfs at {cover}, on the path of the scanned serial"
        );
    }
}

fn missed_with_the_base_moved(second: Option<&str>) -> (Result<(), IdentityError>, u32) {
    let mut fixture = Fixture::new(4096);
    let link = fixture.root.join("sysalias");
    symlink("sys", &link).unwrap();
    fixture.host.sys = link.clone();
    fixture.mounts(TABLE);
    let table = fixture.host.proc.join("thread-self/mountinfo");
    let staged = fixture.root.join("staged");
    let mut reads = 0;
    let answer = watched(
        || fixture.host.resolve(&DeviceRequest::ebs(ABSENT)).map(drop),
        |path| {
            reads += u32::from(path == table);
            if let Some(second) = second.filter(|_| path == table && reads == 2) {
                fs::rename(fixture.root.join("sys"), fixture.root.join("moved")).unwrap();
                symlink("moved", &staged).unwrap();
                fs::rename(&staged, &link).unwrap();
                fs::write(&table, mountinfo(second, "/")).unwrap();
            }
        },
    );
    (answer, reads)
}

#[test]
fn a_base_placed_elsewhere_in_the_second_table_certifies_no_miss() {
    exact_child::run(
        "bind::held_sysfs_tests::a_base_placed_elsewhere_in_the_second_table_certifies_no_miss",
        CHILD_DEADLINE,
        || {
            const MOVED: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /moved sysfs rw 0 0\n";
            assert_eq!(
                missed_with_the_base_moved(None),
                (Err(IdentityError::NotFound), 2),
                "control: the linked base and the table stay as they are across both reads"
            );
            let covered = format!("{MOVED}tmpfs /moved/devices/virtual tmpfs rw 0 0\n");
            assert_eq!(
                missed_with_the_base_moved(Some(&covered)),
                (Err(IdentityError::Unverifiable("controllers")), 2),
                "at the second read the held directory stands at /moved, the link leads \
                 there, and the table lists the sysfs mount of the same ID at /moved with a \
                 tmpfs inside its devices tree"
            );
            assert_eq!(
                missed_with_the_base_moved(Some(MOVED)),
                (Err(IdentityError::Unverifiable("controllers")), 2),
                "the same move with no mount inside the devices tree: the base's placement \
                 under the second table differs from its placement under the first"
            );
        },
    );
}

fn false_misses(decoy_has_listing: bool) -> usize {
    let mut fixture = Fixture::new(4096);
    let decoy = fixture.root.join("decoy");
    let made = if decoy_has_listing {
        decoy.join("class/nvme")
    } else {
        decoy
    };
    fs::create_dir_all(made).unwrap();
    let link = fixture.root.join("sysalias");
    symlink("sys", &link).unwrap();
    fixture.host.sys = link.clone();
    fixture.mounts(TABLE);
    let found = fixture.host.resolve(&DeviceRequest::ebs(VOLUME));
    assert!(found.is_ok(), "premise: the stable link finds the serial");
    let staged = fixture.root.join("staged");
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut target = "decoy";
            while !done.load(Ordering::Relaxed) {
                symlink(target, &staged).unwrap();
                fs::rename(&staged, &link).unwrap();
                target = if target == "decoy" { "sys" } else { "decoy" };
            }
        });
        let answers = (0..CALLS).map(|_| fixture.host.resolve(&DeviceRequest::ebs(VOLUME)));
        let missed = answers
            .filter(|answer| matches!(answer, Err(IdentityError::NotFound)))
            .count();
        done.store(true, Ordering::Relaxed);
        missed
    })
}

#[test]
fn a_linked_base_redirected_during_the_lookup_certifies_no_miss() {
    assert_eq!(
        false_misses(false),
        0,
        "of {CALLS} lookups of a listed serial, with the link flipping to a tree with no \
         listing, those that answered NotFound"
    );
    assert_eq!(
        false_misses(true),
        0,
        "of {CALLS} lookups of a listed serial, with the link flipping to a tree with an \
         empty listing, those that answered NotFound"
    );
}

fn missed_under(root: &Path) -> i32 {
    crate::exact_child::child_only();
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
    match Host::system().resolve(&DeviceRequest::ebs(ABSENT)) {
        Err(IdentityError::NotFound) => CERTIFIED,
        Err(IdentityError::Unverifiable("controllers")) => REFUSED,
        _ => ANSWERED,
    }
}

fn missed_on_a_mounted_base(root: &Path, kind: &CStr) -> i32 {
    if let Err(refused) = own_user_namespace(libc::CLONE_NEWNS | libc::CLONE_NEWNET) {
        return refused;
    }
    let sys = root.join("sys");
    if !mounted(Path::new("none"), &sys, kind, 0) {
        return NO_MOUNT;
    }
    let held = fs::File::open(&sys).unwrap();
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", held.as_raw_fd())).unwrap();
    let id = (info.lines())
        .find_map(|line| line.strip_prefix("mnt_id:\t"))
        .expect("premise: procfs reports the descriptor's mount ID");
    let table = format!(
        "1 1 0:20 / / rw - xfs /dev/nvme0n1p1 rw\n{id} {id} 0:21 / /sys rw - sysfs sysfs rw\n"
    );
    fs::write(root.join("proc/thread-self/mountinfo"), table).unwrap();
    let Ok(path) = CString::new(root.as_os_str().as_bytes()) else {
        return NO_CHROOT;
    };
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    if unsafe { libc::chroot(path.as_ptr()) } != 0 || std::env::set_current_dir("/").is_err() {
        return NO_CHROOT;
    }
    match Host::system().resolve(&DeviceRequest::ebs(ABSENT)) {
        Err(IdentityError::NotFound) => CERTIFIED,
        Err(IdentityError::Unverifiable("controllers")) => REFUSED,
        _ => ANSWERED,
    }
}

#[test]
fn a_held_base_that_is_a_mount_s_root_certifies_a_miss_only_on_sysfs() {
    run_body(
        "bind::held_sysfs_tests::a_held_base_that_is_a_mount_s_root_certifies_a_miss_only_on_sysfs",
        CHILD_DEADLINE,
        || {
            let outcomes = [c"sysfs", c"tmpfs"].map(|kind| {
                let fixture = Fixture::new(4096);
                in_a_copy(|| missed_on_a_mounted_base(&fixture.root, kind))
            });
            let expected = [CERTIFIED, REFUSED];
            let mut ran = outcomes;
            for (row, expected) in ran.iter_mut().zip(expected) {
                if *row == NO_MOUNT {
                    *row = expected;
                }
            }
            assert_eq!(
                ran, expected,
                "the base is the root of the mount whose ID its sysfs record carries: a sysfs \
                 mounted there (control), then a tmpfs, which fstatfs alone tells from it"
            );
            if outcomes.contains(&NO_MOUNT) {
                not_run("this host refuses a mount in a user and mount namespace");
            }
        },
    );
}

#[test]
fn a_planted_host_at_the_root_directory_runs_the_mount_ties() {
    exact_child::run(
        "bind::held_sysfs_tests::a_planted_host_at_the_root_directory_runs_the_mount_ties",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            fixture.mounts(TABLE);
            let planted = Host {
                file_nodes: false,
                ..fixture.host.clone()
            };
            assert_eq!(
                planted.resolve(&DeviceRequest::ebs(ABSENT)).map(drop),
                Err(IdentityError::NotFound),
                "premise: the same tree as a host planted in a directory, whose ties are skipped"
            );
            let copy = unsafe { libc::fork() };
            assert!(copy >= 0, "fork failed");
            if copy == 0 {
                let code = std::panic::catch_unwind(|| missed_under(&fixture.root));
                // SAFETY: `_exit` ends the copy before the harness's exit
                // handlers run.
                unsafe { libc::_exit(code.unwrap_or(101)) };
            }
            let mut status = 0;
            // SAFETY: `status` is a valid, writable `c_int`, and `copy` is
            // this process's child.
            assert_eq!(unsafe { libc::waitpid(copy, &mut status, 0) }, copy);
            assert!(libc::WIFEXITED(status), "the copy ended by a signal");
            match libc::WEXITSTATUS(status) {
                REFUSED => {}
                NO_USER_NAMESPACE => panic!("unshare(CLONE_NEWUSER) refused on this host"),
                NO_ID_MAP => panic!("the writes of setgroups, uid_map and gid_map were refused"),
                NO_CHROOT => panic!("chroot refused in the user namespace"),
                CERTIFIED => panic!("a planted sys at the root directory certified a miss"),
                code => panic!("the copy exited {code}"),
            }
        },
    );
}

const ENI_MAC: [u8; 6] = [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55];
const UNLISTED: i32 = 13;
const ELSEWHERE: i32 = 14;
const UNREAD: i32 = 15;

fn listed_past_covered_aliases(fixture: &Fixture) -> i32 {
    if let Err(refused) = own_user_namespace(libc::CLONE_NEWNS) {
        return refused;
    }
    let listed = || (fixture.host.netdevs_with_mac(ENI_MAC)).map(|found| found == ["ens6"]);
    match listed() {
        Ok(true) => {}
        Ok(false) => return UNLISTED,
        Err(_) => return UNREAD,
    }
    // SAFETY: any thread may call `gettid`, which reads its own thread ID.
    let descriptors = format!("/proc/self/task/{}/fd", unsafe { libc::gettid() });
    let descriptors = Path::new(&descriptors);
    if !mounted(Path::new("none"), descriptors, c"tmpfs", 0) {
        return NO_MOUNT;
    }
    let decoy = fixture.root.join("decoy");
    for descriptor in 0..1024 {
        symlink(&decoy, descriptors.join(descriptor.to_string())).unwrap();
    }
    match listed() {
        Ok(true) => 0,
        Ok(false) => ELSEWHERE,
        Err(_) => UNREAD,
    }
}

#[test]
fn a_class_listing_reads_the_held_directory_where_each_descriptor_alias_reaches_a_decoy() {
    run_body(
        "bind::held_sysfs_tests::a_class_listing_reads_the_held_directory_where_each_descriptor_alias_reaches_a_decoy",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            fixture.mounts(TABLE);
            fixture.file("sys/class/net/ens6/address", "0a:11:22:33:44:55\n");
            fs::create_dir(fixture.root.join("decoy")).unwrap();
            match in_a_copy(|| listed_past_covered_aliases(&fixture)) {
                0 => {}
                NO_MOUNT => not_run("this host refuses a mount in a user and mount namespace"),
                UNLISTED => panic!(
                    "premise: ahead of the cover, the listing of the class names the one device \
                     that carries the MAC"
                ),
                ELSEWHERE => panic!(
                    "each alias of a descriptor reaches an empty decoy, and the listing no longer \
                     names the device of the held class directory"
                ),
                UNREAD => panic!(
                    "a listing of the class ended in an error, ahead of the cover or behind it: \
                     the copy read no list, which shows neither the device nor its absence"
                ),
                code => panic!("the copy exited {code}"),
            }
        },
    );
}
