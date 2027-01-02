//! The controller lookup judges a miss by the mount table of the thread that
//! opens the listing.
//!
//! With `view` as its root, the thread sees only mounts reachable from
//! `view` in `thread-self/mountinfo`, while `self/mountinfo` shows the
//! leader's whole sysfs at `/sys`.

use std::ffi::CString;
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use super::configfs_pin_tests::{in_a_copy, mounted, own_user_namespace};
use super::fixture::{Fixture, VOLUME, not_run, run_body};
use super::host::Host;
use super::identity::{IdentityError, PLANTED_ROOT};
use super::kind::DeviceRequest;
use crate::exact_child;

const CHILD_DEADLINE: Duration = Duration::from_secs(60);

const ABSENT: &str = "vol-0fedcba9876543210";

const NO_USER_NAMESPACE: i32 = 3;
const NO_ID_MAP: i32 = 4;
const NO_FS_UNSHARE: i32 = 5;
const NO_PROC_DIRECTORY: i32 = 6;
const NO_CHROOT: i32 = 7;
const NO_LEADER_TABLE: i32 = 8;
const LEADER_VIEW_ANSWERED: i32 = 9;
const LEADER_TABLE_ANSWERED: i32 = 10;
const ANSWERED_BY_LEADER_TABLE: i32 = 11;
const THREAD_ANSWERED: i32 = 12;
const NO_MOUNT_NAMESPACE: i32 = 13;
const NO_BIND: i32 = 14;
const ONE_VIEW: i32 = 15;

fn leader_lookup() -> Result<(), IdentityError> {
    Host::system()
        .resolve(&DeviceRequest::ebs(ABSENT))
        .map(drop)
}

fn thread_lookups(view: &Path) -> i32 {
    crate::exact_child::child_only();
    let Ok(leader) = fs::read("/proc/self/mountinfo") else {
        return NO_LEADER_TABLE;
    };
    for task in ["self", "thread-self"] {
        let copied = view.join("leader").join(task);
        if fs::create_dir_all(&copied).is_err()
            || fs::write(copied.join("mountinfo"), &leader).is_err()
        {
            return NO_LEADER_TABLE;
        }
    }
    // The `/leader` lookup models the leader's view: its table with the
    // mount ID of its root directory.
    let planted = fs::File::open("/")
        .and_then(|held| fs::read(format!("/proc/thread-self/fdinfo/{}", held.as_raw_fd())))
        .and_then(|entry| fs::write(view.join("leader").join(PLANTED_ROOT), entry));
    if planted.is_err() {
        return NO_LEADER_TABLE;
    }
    let table = String::from_utf8_lossy(&leader);
    let mut sysfs = table.lines().filter_map(|record| {
        let (head, tail) = record.split_once(" - ")?;
        let mut fields = head.split(' ');
        let id = fields.next()?;
        (fields.nth(3)? == "/sys" && tail.starts_with("sysfs ")).then_some(id)
    });
    let Some(id) = sysfs.next_back() else {
        return NO_LEADER_TABLE;
    };
    if fs::write(view.join("sys/.mount-id"), format!("{id}\n")).is_err() {
        return NO_LEADER_TABLE;
    }
    let aliases = view.join("proc/thread-self/fd");
    let linked = fs::create_dir_all(&aliases).is_ok()
        && (0..1024)
            .all(|fd| std::os::unix::fs::symlink("/sys", aliases.join(fd.to_string())).is_ok());
    if !linked {
        return NO_LEADER_TABLE;
    }
    // SAFETY: `unshare` takes no memory arguments; `CLONE_FS` gives this
    // thread its own root and working directory.
    if unsafe { libc::unshare(libc::CLONE_FS) } != 0 {
        return NO_FS_UNSHARE;
    }
    if std::env::set_current_dir("/proc").is_err() {
        return NO_PROC_DIRECTORY;
    }
    let Ok(root) = CString::new(view.as_os_str().as_bytes()) else {
        return NO_CHROOT;
    };
    // SAFETY: `root` is a NUL-terminated string that outlives the call.
    if unsafe { libc::chroot(root.as_ptr()) } != 0 {
        return NO_CHROOT;
    }
    let lookup = |proc: &str| {
        let host = Host {
            proc: PathBuf::from(proc),
            file_nodes: proc == "/leader",
            ..Host::system()
        };
        host.resolve(&DeviceRequest::ebs(ABSENT)).map(drop)
    };
    if lookup("/leader") != Err(IdentityError::NotFound) {
        return LEADER_TABLE_ANSWERED;
    }
    match lookup(".") {
        Err(IdentityError::Unverifiable("controllers")) => 0,
        Err(IdentityError::NotFound) => ANSWERED_BY_LEADER_TABLE,
        _ => THREAD_ANSWERED,
    }
}

fn in_user_namespace(view: &Path) -> i32 {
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
    if leader_lookup() != Err(IdentityError::NotFound) {
        return LEADER_VIEW_ANSWERED;
    }
    thread::scope(|scope| scope.spawn(|| thread_lookups(view)).join()).unwrap_or(101)
}

#[test]
fn a_lookup_on_a_thread_with_its_own_root_judges_a_miss_by_that_thread_s_table() {
    exact_child::run(
        "bind::identity_thread_view_tests::a_lookup_on_a_thread_with_its_own_root_judges_a_miss_by_that_thread_s_table",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(512);
            let view = fixture.root.join("view");
            fs::create_dir_all(view.join("sys")).unwrap();
            // The case forks by itself: its copy's exit code 5 names an `unshare(CLONE_FS)` refused
            // on a thread, and `in_a_copy` reads a copy's 5 as a refused `chroot`.
            let copy = unsafe { libc::fork() };
            assert!(copy >= 0, "fork failed");
            if copy == 0 {
                let code = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    in_user_namespace(&view)
                }));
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
                0 => {}
                NO_USER_NAMESPACE => panic!("unshare(CLONE_NEWUSER) refused on this host"),
                NO_ID_MAP => panic!("the writes of setgroups, uid_map and gid_map were refused"),
                NO_FS_UNSHARE => panic!("unshare(CLONE_FS) refused on the thread"),
                NO_PROC_DIRECTORY => panic!("chdir(/proc) refused on the thread"),
                NO_CHROOT => panic!("chroot refused on the thread"),
                NO_LEADER_TABLE => panic!("premise: the leader's table was not copied"),
                LEADER_VIEW_ANSWERED => {
                    panic!("premise: the leader's lookup of an absent serial is not NotFound")
                }
                LEADER_TABLE_ANSWERED => {
                    panic!("premise: on the thread, the leader's table does not admit the miss")
                }
                ANSWERED_BY_LEADER_TABLE => panic!(
                    "the lookup on the thread answered NotFound by the leader's table, \
                     where its own view holds no whole sysfs"
                ),
                THREAD_ANSWERED => {
                    panic!("the lookup on the thread answered other than Unverifiable(controllers)")
                }
                code => panic!("the copy exited {code}"),
            }
        },
    );
}

fn found_in_its_own_mount_namespace(planted: &Path) -> i32 {
    crate::exact_child::child_only();
    // SAFETY: `unshare` takes its flags by value.
    if unsafe { libc::unshare(libc::CLONE_NEWNS) } != 0 {
        return NO_MOUNT_NAMESPACE;
    }
    if !mounted(planted, Path::new("/sys/class"), c"", libc::MS_BIND) {
        return NO_BIND;
    }
    let lists = |task: &str| {
        fs::read_to_string(format!("/proc/{task}/mountinfo")).is_ok_and(|table| {
            let mut points = table.lines().map(|record| record.split(' ').nth(4));
            points.any(|point| point == Some("/sys/class"))
        })
    };
    if lists("self") || !lists("thread-self") {
        return ONE_VIEW;
    }
    match Host::system().resolve(&DeviceRequest::ebs(VOLUME)) {
        Err(IdentityError::Unverifiable("controllers")) => 0,
        _ => THREAD_ANSWERED,
    }
}

#[test]
fn a_listing_covered_in_the_calling_thread_s_mount_namespace_alone_is_refused() {
    run_body(
        "bind::identity_thread_view_tests::a_listing_covered_in_the_calling_thread_s_mount_namespace_alone_is_refused",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(512);
            let planted = fixture.host.sys.join("class");
            let code = in_a_copy(|| {
                if let Err(refused) = own_user_namespace(0) {
                    return refused;
                }
                let lookup = || found_in_its_own_mount_namespace(&planted);
                thread::scope(|scope| scope.spawn(lookup).join()).unwrap_or(101)
            });
            match code {
                0 => {}
                NO_MOUNT_NAMESPACE => panic!("unshare(CLONE_NEWNS) refused on the thread"),
                NO_BIND => not_run("this host refuses a mount in a user and mount namespace"),
                ONE_VIEW => panic!(
                    "premise: the thread's table lists the mount at /sys/class and the \
                     leader's table lists none"
                ),
                THREAD_ANSWERED => panic!(
                    "the lookup on the thread answered other than Unverifiable(controllers): \
                     the planted listing holds the serial, and the leader's table lists no \
                     mount over it"
                ),
                code => panic!("the copy exited {code}"),
            }
        },
    );
}
