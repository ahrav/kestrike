//! The in-use check pins each configfs directory it reads beneath the
//! host's root.

use std::ffi::{CStr, CString};
use std::fs;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::fixture::{Fixture, inotify_premise, make_fifo, mountinfo, not_run, release, run_body};
use super::host::Host;
use super::identity::IdentityError;
use crate::exact_child;

const REFUSED: Result<(), IdentityError> = Err(IdentityError::Unverifiable("configfs"));

const CHILD_DEADLINE: Duration = Duration::from_secs(60);
const DESCRIPTORS: u32 = 1024;
/// [`in_a_copy_by`] starts this reap timeout after `kill` returns, whatever
/// `kill` returned.
const COPY_REAP: Duration = Duration::from_secs(5);
/// [`ended`] caps each sleep between two waits for a copy at this interval
/// and at the time left to its deadline.
const COPY_POLL: Duration = Duration::from_millis(10);

pub(crate) const NO_USER_NAMESPACE: i32 = 3;
pub(crate) const NO_ID_MAP: i32 = 4;
pub(crate) const NO_CHROOT: i32 = 5;
pub(crate) const NO_MOUNT: i32 = 6;
pub(crate) const MOUNT_FAILED: i32 = 16;
const PIN_REFUSED: i32 = 10;
const LISTING_READ: i32 = 11;
const WALK_REACHED: i32 = 12;
const ANSWERED: i32 = 13;
const IDLE: i32 = 14;
const IN_USE: i32 = 15;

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

/// A new user namespace grants its creator the capabilities `chroot` and
/// `mount` require.
pub(crate) fn own_user_namespace(more: libc::c_int) -> Result<(), i32> {
    crate::exact_child::child_only();
    // SAFETY: both calls read this process's credentials.
    let (user, group) = unsafe { (libc::geteuid(), libc::getegid()) };
    // SAFETY: `unshare` takes its flags by value, and the forked copy has
    // one thread.
    if unsafe { libc::unshare(libc::CLONE_NEWUSER | more) } != 0 {
        return Err(NO_USER_NAMESPACE);
    }
    let mapped = fs::write("/proc/self/setgroups", "deny").is_ok()
        && fs::write("/proc/self/uid_map", format!("0 {user} 1")).is_ok()
        && fs::write("/proc/self/gid_map", format!("0 {group} 1")).is_ok();
    if mapped { Ok(()) } else { Err(NO_ID_MAP) }
}

fn checked_under(root: &Path) -> i32 {
    if let Err(refused) = own_user_namespace(0) {
        return refused;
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
        unwatched: true,
        ..Host::system()
    };
    match host.check_unused("nvme1n1").map(drop) {
        Err(IdentityError::Unverifiable("configfs")) => PIN_REFUSED,
        Err(IdentityError::Unverifiable("targets")) => LISTING_READ,
        // Each label of a refused reading of the processes.
        Err(IdentityError::Unverifiable(label))
            if label.starts_with("processes-") || label.starts_with("rings-") =>
        {
            WALK_REACHED
        }
        _ => ANSWERED,
    }
}

pub(crate) fn in_a_copy(run: impl FnOnce() -> i32) -> i32 {
    let (copy, _run) = forked(run);
    let mut status = 0;
    // SAFETY: `status` is a valid, writable `c_int`, and `copy` is this
    // process's child.
    assert_eq!(unsafe { libc::waitpid(copy, &mut status, 0) }, copy);
    exit_code(status)
}

/// [`in_a_copy_by`] runs `run` in a copy as [`in_a_copy`] does, with
/// `until` as the deadline of its first wait, through [`finished_by`]. It
/// panics ahead of the fork where `until` has passed, and where `SIGCHLD`
/// is ignored or set with `SA_NOCLDWAIT`, under which an ended copy's
/// process ID could name another process at the `kill`. Each caller runs
/// in a one-case child, in which libtest's main thread waits for the
/// case's result while the case forks, so the copy starts from a process
/// of those two threads; the call panics ahead of the fork where
/// `/proc/self/task` lists more.
pub(crate) fn in_a_copy_by(until: Instant, run: impl FnOnce() -> i32) -> i32 {
    let threads = fs::read_dir("/proc/self/task")
        .unwrap_or_else(|error| panic!("premise: /proc/self/task lists: {error}"))
        .count();
    assert!(
        threads <= 2,
        "premise: a one-case child runs the case's thread and libtest's main thread alone; this \
         process runs {threads} threads"
    );
    let waitable = super::lock_state_path_tests::sigchld(None)
        .unwrap_or_else(|error| panic!("premise: SIGCHLD's action reads: {error}"));
    assert!(
        super::lock_state_path_tests::keeps_ended_children(&waitable),
        "premise: an ended copy stays until this process waits; SIGCHLD is ignored or set with \
         SA_NOCLDWAIT"
    );
    assert!(
        Instant::now() < until,
        "the copies' deadline passed before the copy started"
    );
    let (copy, _run) = forked(run);
    finished_by(copy, until)
}

/// [`finished_by`] returns the exit code of `copy` where its first wait,
/// with `until` as the deadline, reaps it. If that wait returns `None`,
/// [`finished_by`] calls `kill` with `SIGKILL` and `copy`, the positive
/// process ID [`forked`] returned, starts the reap timeout [`COPY_REAP`]
/// and panics. The copy remains unreaped when [`finished_by`] calls `kill`,
/// so its positive process ID identifies the copy alone.
fn finished_by(copy: libc::pid_t, until: Instant) -> i32 {
    if let Some(status) = ended(copy, until) {
        return exit_code(status);
    }
    // SAFETY: `kill` reads no memory. `copy` is positive and names this
    // process's unreaped copy.
    let killed = unsafe { libc::kill(copy, libc::SIGKILL) };
    let reaped = match ended(copy, Instant::now() + COPY_REAP) {
        Some(status) if libc::WIFSIGNALED(status) => {
            format!("ended by signal {}", libc::WTERMSIG(status))
        }
        Some(status) => format!("exited {}", libc::WEXITSTATUS(status)),
        None => "still unreaped".to_owned(),
    };
    panic!(
        "the copy {copy} ran past its deadline: kill returned {killed}, and within {COPY_REAP:?} \
         the copy was {reaped}"
    )
}

/// Forks a copy of this process that runs `run` and exits with its code,
/// or with 101 where `run` panics or returns a code outside 0 to 255. It
/// returns the copy's process ID, which is positive, and the parent's
/// unconsumed `run`, which the caller keeps until the copy is reaped.
fn forked<F: FnOnce() -> i32>(run: F) -> (libc::pid_t, F) {
    crate::exact_child::child_only();
    // SAFETY: the forked copy runs `run` and ends through `_exit`.
    match unsafe { libc::fork() } {
        0 => {
            let code = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
            let code = code.ok().filter(|code| (0..=255).contains(code));
            // SAFETY: `_exit` ends the copy before the harness's exit
            // handlers run.
            unsafe { libc::_exit(code.unwrap_or(101)) }
        }
        copy if copy > 0 => (copy, run),
        _ => panic!("fork failed: {}", io::Error::last_os_error()),
    }
}

/// [`ended`] returns `Some(status)` once `waitpid` reaps `copy`, and `None`
/// once a wait behind a clock reading at or past `until` finds `copy`
/// running. Each wait follows its reading of the clock, so a copy that
/// ended ahead of `until` is reaped before a late reading can end the call.
/// The caller must be the sole reaper of `copy`. Where a wait of the first
/// [`ended`] call fails, the call panics before any `kill`.
fn ended(copy: libc::pid_t, until: Instant) -> Option<libc::c_int> {
    let mut status = 0;
    loop {
        let late = Instant::now() >= until;
        // SAFETY: `status` is a valid, writable `c_int`.
        match unsafe { libc::waitpid(copy, &mut status, libc::WNOHANG) } {
            0 => {}
            found if found == copy => return Some(status),
            _ => panic!("wait for the copy {copy}: {}", io::Error::last_os_error()),
        }
        if late {
            return None;
        }
        let left = until.saturating_duration_since(Instant::now());
        thread::sleep(left.min(COPY_POLL));
    }
}

fn exit_code(status: libc::c_int) -> i32 {
    assert!(libc::WIFEXITED(status), "the copy ended by a signal");
    match libc::WEXITSTATUS(status) {
        NO_USER_NAMESPACE => panic!("unshare(CLONE_NEWUSER) refused on this host"),
        NO_ID_MAP => panic!("the writes of setgroups, uid_map and gid_map were refused"),
        NO_CHROOT => panic!("chroot refused in the user namespace"),
        code => code,
    }
}

fn outcome_under(root: &Path) -> i32 {
    in_a_copy(|| checked_under(root))
}

fn panic_text(payload: Box<dyn std::any::Any + Send>) -> String {
    match payload.downcast::<String>() {
        Ok(text) => *text,
        Err(payload) => (*payload.downcast::<&str>().expect("a panic with text")).to_owned(),
    }
}

#[test]
fn a_copy_past_its_deadline_is_killed_by_its_process_id_and_reaped() {
    exact_child::run(
        "bind::configfs_pin_tests::a_copy_past_its_deadline_is_killed_by_its_process_id_and_reaped",
        CHILD_DEADLINE,
        || {
            let soon = Instant::now() + Duration::from_secs(10);
            assert_eq!(
                in_a_copy_by(soon, || 7),
                7,
                "a copy that exits by its deadline"
            );
            assert_eq!(in_a_copy_by(soon, || 256), 101, "a code outside 0 to 255");
            let started = Instant::now();
            let (copy, _run) = forked(|| {
                thread::sleep(Duration::from_secs(20));
                0
            });
            let stopped = std::panic::catch_unwind(|| {
                finished_by(copy, started + Duration::from_millis(200))
            });
            let took = started.elapsed();
            let text = match stopped {
                Ok(code) => panic!("the copy past its deadline returned {code}"),
                Err(payload) => panic_text(payload),
            };
            assert!(
                text.starts_with(&format!(
                    "the copy {copy} ran past its deadline: kill returned 0,"
                )) && text.ends_with("the copy was ended by signal 9"),
                "{text}"
            );
            assert!(took < Duration::from_secs(2) + COPY_REAP, "{took:?}");
            let mut status = 0;
            // SAFETY: `status` is a valid, writable `c_int`.
            let found = unsafe { libc::waitpid(copy, &mut status, libc::WNOHANG) };
            assert_eq!(
                (found, io::Error::last_os_error().raw_os_error()),
                (-1, Some(libc::ECHILD)),
                "the stopped copy is reaped"
            );
            let late = std::panic::catch_unwind(|| in_a_copy_by(started, || 0));
            assert_eq!(
                late.map_err(panic_text),
                Err("the copies' deadline passed before the copy started".to_owned())
            );
        },
    );
}

/// A copy that ends at the code of a refused user namespace, of a refused write of the ID maps or
/// of a refused `chroot` fails its caller through either helper, with the words of what the host
/// refused. The helper's panic comes ahead of the caller's own reading of the code, so a case
/// that takes the helpers fails on a host that refuses one of the three.
#[test]
fn a_copy_that_ends_at_a_refusal_of_the_host_fails_its_caller_with_the_words_of_the_refusal() {
    exact_child::run(
        "bind::configfs_pin_tests::a_copy_that_ends_at_a_refusal_of_the_host_fails_its_caller_with_the_words_of_the_refusal",
        CHILD_DEADLINE,
        || {
            for (code, refused) in [
                (
                    NO_USER_NAMESPACE,
                    "unshare(CLONE_NEWUSER) refused on this host",
                ),
                (
                    NO_ID_MAP,
                    "the writes of setgroups, uid_map and gid_map were refused",
                ),
                (NO_CHROOT, "chroot refused in the user namespace"),
            ] {
                let plain = std::panic::catch_unwind(|| in_a_copy(move || code));
                assert_eq!(
                    plain.map_err(panic_text),
                    Err(refused.to_owned()),
                    "in_a_copy, a copy that exits {code}"
                );
                let soon = Instant::now() + Duration::from_secs(10);
                let bounded = std::panic::catch_unwind(|| in_a_copy_by(soon, move || code));
                assert_eq!(
                    bounded.map_err(panic_text),
                    Err(refused.to_owned()),
                    "in_a_copy_by, a copy that exits {code}"
                );
            }
        },
    );
}

#[test]
fn a_bounded_copy_refuses_to_start_beside_a_further_thread() {
    exact_child::run(
        "bind::configfs_pin_tests::a_bounded_copy_refuses_to_start_beside_a_further_thread",
        CHILD_DEADLINE,
        || {
            let (release, held) = std::sync::mpsc::channel::<()>();
            let further = thread::spawn(move || held.recv());
            let (mut reader, mut writer) = io::pipe().unwrap();
            let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                in_a_copy_by(Instant::now() + CHILD_DEADLINE / 2, move || {
                    writer.write_all(b"ran").unwrap();
                    0
                })
            }));
            release.send(()).unwrap();
            further.join().unwrap().unwrap();
            let mut ran = Vec::new();
            io::Read::read_to_end(&mut reader, &mut ran).unwrap();
            assert_eq!(
                (refused.map_err(panic_text), ran),
                (
                    Err(
                        "premise: a one-case child runs the case's thread and libtest's main \
                         thread alone; this process runs 3 threads"
                            .to_owned()
                    ),
                    Vec::new()
                )
            );
        },
    );
}

#[test]
fn a_bounded_copy_refuses_to_start_where_sigchld_drops_ended_children() {
    use super::lock_state_path_tests::{disposition, sigchld};
    exact_child::run(
        "bind::configfs_pin_tests::a_bounded_copy_refuses_to_start_where_sigchld_drops_ended_children",
        CHILD_DEADLINE,
        || {
            for (handler, flags) in [(libc::SIG_IGN, 0), (libc::SIG_DFL, libc::SA_NOCLDWAIT)] {
                let mut action = disposition(handler);
                action.sa_flags = flags;
                let earlier = sigchld(Some(&action)).unwrap();
                let (mut reader, mut writer) = io::pipe().unwrap();
                let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    in_a_copy_by(Instant::now() + CHILD_DEADLINE / 2, move || {
                        writer.write_all(b"ran").unwrap();
                        0
                    })
                }));
                sigchld(Some(&earlier)).unwrap();
                let mut ran = Vec::new();
                io::Read::read_to_end(&mut reader, &mut ran).unwrap();
                assert_eq!(
                    (refused.map_err(panic_text), ran),
                    (
                        Err(
                            "premise: an ended copy stays until this process waits; SIGCHLD is \
                             ignored or set with SA_NOCLDWAIT"
                                .to_owned()
                        ),
                        Vec::new()
                    ),
                    "SIGCHLD's handler {handler}, flags {flags}"
                );
            }
        },
    );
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

fn live_pins(fixture: &Fixture) -> i32 {
    if let Err(refused) = own_user_namespace(libc::CLONE_NEWNS) {
        return refused;
    }
    let (config, decoy) = (fixture.root.join("config"), fixture.root.join("decoy"));
    let none = Path::new("none");
    if !mounted(none, &config, c"tmpfs", 0) || !mounted(&config, &decoy, c"", libc::MS_BIND) {
        return NO_MOUNT;
    }
    let held = fs::File::open(&config).unwrap();
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", held.as_raw_fd())).unwrap();
    let id = (info.lines())
        .find_map(|line| line.strip_prefix("mnt_id:\t"))
        .expect("premise: procfs reports the descriptor's mount ID");
    drop(held);
    let table = format!(
        "20 20 0:20 / / rw - xfs /dev/nvme0n1p1 rw\n21 21 0:21 / /sys rw - sysfs sysfs rw\n\
         22 22 0:22 / /sys/kernel/config rw - tmpfs tmpfs rw\n\
         {id} {id} 0:23 / /config rw - configfs configfs rw\n"
    );
    fs::write(fixture.host.proc.join("thread-self/mountinfo"), table).unwrap();
    let live = Host {
        file_nodes: false,
        ..fixture.host.clone()
    };
    if live.check_unused("nvme1n1").map(drop) == REFUSED {
        return PIN_REFUSED;
    }
    // SAFETY: `gettid` takes no argument.
    let descriptors = format!("/proc/self/task/{}/fd", unsafe { libc::gettid() });
    let descriptors = Path::new(&descriptors);
    if !mounted(none, descriptors, c"tmpfs", 0) {
        return NO_MOUNT;
    }
    for descriptor in 0..DESCRIPTORS {
        symlink(&decoy, descriptors.join(descriptor.to_string())).unwrap();
    }
    match live.check_unused("nvme1n1").map(drop) == REFUSED {
        true => 0,
        false => ANSWERED,
    }
}

#[test]
fn a_pin_whose_alias_reaches_the_held_directory_on_another_mount_refuses_by_statx() {
    run_body(
        "bind::configfs_pin_tests::a_pin_whose_alias_reaches_the_held_directory_on_another_mount_refuses_by_statx",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            fs::create_dir_all(fixture.root.join("config")).unwrap();
            fs::create_dir_all(fixture.root.join("decoy")).unwrap();
            match in_a_copy(|| live_pins(&fixture)) {
                0 => {}
                NO_MOUNT => not_run("this host refuses a mount in a user and mount namespace"),
                PIN_REFUSED => panic!(
                    "premise: the pin of a mount's root whose ID its configfs record carries, \
                     read by statx, passes while each alias reaches the held descriptor"
                ),
                ANSWERED => panic!(
                    "each alias reaches a bind of the held mount, of equal device and inode \
                     and another mount ID, and the pin passed"
                ),
                code => panic!("the copy exited {code}"),
            }
        },
    );
}

const TABLE: &str =
    "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\nconfigfs /config configfs rw 0 0\n";

#[derive(Clone, Copy)]
enum Alias {
    Kept,
    Gone,
    Redirected,
    Rebound,
}

pub(crate) fn mounted(source: &Path, over: &Path, kind: &CStr, flags: libc::c_ulong) -> bool {
    mount_code(source, over, kind, flags).is_ok()
}

pub(crate) fn mount_code(
    source: &Path,
    over: &Path,
    kind: &CStr,
    flags: libc::c_ulong,
) -> Result<(), i32> {
    let source = CString::new(source.as_os_str().as_bytes()).unwrap();
    let over = CString::new(over.as_os_str().as_bytes()).unwrap();
    // SAFETY: the three strings are NUL-terminated and outlive the call,
    // and the data pointer is null.
    let result = unsafe {
        libc::mount(
            source.as_ptr(),
            over.as_ptr(),
            kind.as_ptr(),
            flags,
            std::ptr::null(),
        )
    };
    if result == 0 {
        return Ok(());
    }
    match io::Error::last_os_error().raw_os_error() {
        Some(libc::EPERM | libc::EACCES) => Err(NO_MOUNT),
        _ => Err(MOUNT_FAILED),
    }
}

fn checked_with_the_alias(fixture: &Fixture, alias: Alias) -> i32 {
    let initial = fs::File::open("/proc/self/ns/user").unwrap();
    let link = fixture.host.proc.join("self/ns/user");
    fs::remove_file(&link).unwrap();
    symlink(format!("/proc/self/fd/{}", initial.as_raw_fd()), &link).unwrap();
    if let Err(refused) = own_user_namespace(libc::CLONE_NEWNS) {
        return refused;
    }
    // SAFETY: `gettid` takes no argument.
    let descriptors = format!("/proc/self/task/{}/fd", unsafe { libc::gettid() });
    let descriptors = Path::new(&descriptors);
    let (config, decoy) = (fixture.root.join("config"), fixture.root.join("decoy"));
    let none = Path::new("none");
    let change = || match alias {
        Alias::Kept => true,
        Alias::Gone => mounted(none, descriptors, c"tmpfs", 0),
        Alias::Redirected | Alias::Rebound => {
            // The bind shows the held directory at `decoy` on a mount of
            // its own, whose planted ID and target listing differ.
            let rebound = !matches!(alias, Alias::Rebound)
                || mounted(&config, &decoy, c"", libc::MS_BIND)
                    && mounted(none, &decoy.join("nvmet"), c"tmpfs", 0)
                    && mounted(
                        &fixture.root.join("other-id"),
                        &decoy.join(".mount-id"),
                        c"",
                        libc::MS_BIND,
                    );
            let links: Vec<_> = fs::read_dir(descriptors)
                .unwrap()
                .filter_map(|entry| {
                    let entry = entry.ok()?;
                    Some((entry.file_name(), fs::read_link(entry.path()).ok()?))
                })
                .collect();
            let hidden = rebound && mounted(none, descriptors, c"tmpfs", 0);
            for (descriptor, target) in links.iter().filter(|_| hidden) {
                let target = if *target == config { &decoy } else { target };
                symlink(target, descriptors.join(descriptor)).unwrap();
            }
            hidden
        }
    };
    let refused = AtomicBool::new(false);
    let checked = checked_after(fixture, || refused.store(!change(), Ordering::Relaxed));
    match checked {
        _ if refused.load(Ordering::Relaxed) => NO_MOUNT,
        Ok(()) => IDLE,
        Err(IdentityError::InUse(_)) => IN_USE,
        Err(IdentityError::Unverifiable("configfs")) => PIN_REFUSED,
        Err(_) => ANSWERED,
    }
}

fn outcome_with_the_alias(exported: bool, alias: Alias) -> i32 {
    let fixture = Fixture::new(4096);
    fixture.mounts(TABLE);
    if exported {
        let namespace = "config/nvmet/subsystems/nqn.2026-12.test:export/namespaces/1";
        fixture.file(&format!("{namespace}/device_path"), "/dev/nvme1n1\n");
        fixture.file(&format!("{namespace}/enable"), "1\n");
    }
    let id = fs::read_to_string(fixture.root.join("config/.mount-id")).unwrap();
    fixture.file("decoy/.mount-id", &id);
    fixture.file("other-id", "99\n");
    in_a_copy(|| checked_with_the_alias(&fixture, alias))
}

fn outcome_with_no_configfs_record(alias: Alias) -> i32 {
    let fixture = Fixture::new(4096);
    fixture.mounts(STOCK);
    in_a_copy(|| checked_with_the_alias(&fixture, alias))
}

#[test]
fn an_alias_gone_or_redirected_behind_the_pin_refuses_at_the_closing_read() {
    run_body(
        "bind::configfs_pin_tests::an_alias_gone_or_redirected_behind_the_pin_refuses_at_the_closing_read",
        CHILD_DEADLINE,
        || {
            let cases = [
                (false, Alias::Kept),
                (true, Alias::Kept),
                (true, Alias::Redirected),
                (true, Alias::Gone),
                (true, Alias::Rebound),
            ];
            let recorded = cases.map(|(exported, alias)| outcome_with_the_alias(exported, alias));
            let unrecorded = [Alias::Kept, Alias::Gone].map(outcome_with_no_configfs_record);
            let outcomes: Vec<i32> = recorded.into_iter().chain(unrecorded).collect();
            let expected = [
                IDLE,
                IN_USE,
                PIN_REFUSED,
                PIN_REFUSED,
                PIN_REFUSED,
                IDLE,
                PIN_REFUSED,
            ];
            let mut ran = outcomes.clone();
            for (row, expected) in ran.iter_mut().zip(expected) {
                if *row == NO_MOUNT {
                    *row = expected;
                }
            }
            assert_eq!(
                ran, expected,
                "control: no export and each alias kept; premise: the export read through \
                 the kept alias; then the export with, from behind the pin on, the alias of \
                 its directory led to an empty directory, every alias gone, and the alias \
                 led to the held directory on another mount, whose planted ID differs and \
                 whose target listing a tmpfs covers; {IDLE} is the export passed over with \
                 the chosen directories and mount IDs unchanged. Then a table with no \
                 configfs record, where the pin of the conventional directory's parent \
                 records no mount ID: each alias kept (control), and every alias gone from \
                 behind the pin on"
            );
            if outcomes.contains(&NO_MOUNT) {
                not_run("this host refuses a mount in a user and mount namespace");
            }
        },
    );
}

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
    checked_with_second_records(&mountinfo(second, "/"))
}

fn checked_with_second_records(records: &str) -> Result<(), IdentityError> {
    let fixture = Fixture::new(4096);
    fixture.mounts(TABLE);
    let table = fixture.host.proc.join("thread-self/mountinfo");
    checked_after(&fixture, || {
        fs::write(&table, records).unwrap();
    })
}

fn checked_at_counter_read(
    at: usize,
    change: impl FnOnce(&Path) + Send,
) -> (Result<(), IdentityError>, usize) {
    let fixture = Fixture::new(4096);
    fixture.mounts(TABLE);
    let table = fixture.host.proc.join("thread-self/mountinfo");
    let counter = fixture.host.sys.join("kernel/uevent_seqnum");
    let staged = fixture.root.join("staged");
    make_fifo(&counter);
    let (done, reads) = (AtomicBool::new(false), AtomicUsize::new(0));
    thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut change = Some(change);
            while let Ok(mut sink) = fs::OpenOptions::new().write(true).open(&counter) {
                if done.load(Ordering::Relaxed) {
                    break;
                }
                make_fifo(&staged);
                fs::rename(&staged, &counter).unwrap();
                if reads.fetch_add(1, Ordering::Relaxed) + 1 == at
                    && let Some(change) = change.take()
                {
                    change(&table);
                }
                let _sent = sink.write_all(b"7065\n");
            }
        });
        let checked = fixture.host.check_unused("nvme1n1").map(drop);
        done.store(true, Ordering::Relaxed);
        let _reader = release(&counter);
        writer.join().unwrap();
        (checked, reads.load(Ordering::Relaxed))
    })
}

#[test]
fn a_table_changed_behind_both_configfs_scans_refuses() {
    let (idle, reads) = checked_at_counter_read(0, |_| ());
    assert_eq!(
        (idle, reads >= 4),
        (Ok(()), true),
        "premise: an idle host, and two loop readings that each read the uevent counter twice"
    );
    let moved = mountinfo(&TABLE.replace("/config", "/moved"), "/");
    assert_eq!(
        checked_at_counter_read(reads, |table| fs::write(table, &moved).unwrap()).0,
        REFUSED,
        "the table changes at the last read of the uevent counter, which ends the second \
         loop reading, behind every second configfs reading"
    );
    let unreadable = Err(IdentityError::Unverifiable("mounts"));
    assert_eq!(
        checked_at_counter_read(reads, |table| fs::remove_file(table).unwrap()).0,
        unreadable,
        "the table is absent at the closing read alone"
    );
    assert_eq!(
        checked_at_counter_read(reads, |table| fs::write(table, "20 20 0:20 / / rw\n")
            .unwrap())
        .0,
        unreadable,
        "the table's one record lacks its separator at the closing read alone"
    );
}

#[test]
fn a_second_table_that_changes_a_held_mount_s_id_alone_refuses() {
    let listed = mountinfo(TABLE, "/");
    let renumbered = listed.replace("22 22 0:22 / /config", "23 23 0:22 / /config");
    assert_ne!(
        renumbered, listed,
        "premise: the configfs record carries mount ID 22"
    );
    assert_eq!(
        checked_with_second_records(&renumbered),
        REFUSED,
        "the second table lists a configfs mount of another ID at the pinned directory"
    );
}

fn watch(path: &Path) -> OwnedFd {
    // SAFETY: `inotify_init1` takes its flags by value.
    let created = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    let refused = || panic!("{}", inotify_premise(io::Error::last_os_error()));
    if created < 0 {
        refused();
    }
    // SAFETY: `inotify_init1` returned `created` as a fresh descriptor, and
    // `OwnedFd` takes sole ownership.
    let watch = unsafe { OwnedFd::from_raw_fd(created) };
    let path = CString::new(path.as_os_str().as_bytes()).unwrap();
    let mask = libc::IN_CLOSE_NOWRITE;
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    if unsafe { libc::inotify_add_watch(watch.as_raw_fd(), path.as_ptr(), mask) } < 0 {
        refused();
    }
    watch
}

fn events(watch: &OwnedFd) -> usize {
    let mut records = [0u8; 4096];
    let mut count = 0;
    loop {
        // SAFETY: `records` is writable for its length.
        let read = unsafe { libc::read(watch.as_raw_fd(), records.as_mut_ptr().cast(), 4096) };
        match usize::try_from(read) {
            Ok(bytes) if bytes > 0 => count += bytes / 16,
            _ => return count,
        }
    }
}

const STOCK: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";

fn list_reads(
    first: &str,
    change: impl FnOnce(&Path, &Path) + Send,
) -> (Result<(), IdentityError>, [usize; 2]) {
    let fixture = Fixture::new(4096);
    fixture.mounts(first);
    let table = fixture.host.proc.join("thread-self/mountinfo");
    let list = fixture.host.proc.join("filesystems");
    let watch = watch(&list);
    let before = AtomicUsize::new(0);
    let checked = checked_after(&fixture, || {
        before.store(events(&watch), Ordering::Relaxed);
        change(&table, &list);
    });
    (checked, [before.into_inner(), events(&watch)])
}

#[test]
fn a_closing_selection_that_differs_from_the_pins_refuses_with_no_read_of_the_list() {
    assert_eq!(
        list_reads(TABLE, |_, _| ()),
        (Ok(()), [0, 0]),
        "premise: with a configfs record listed, neither read of the table consults the list"
    );
    assert_eq!(
        list_reads(TABLE, |table, _| fs::write(table, mountinfo(STOCK, "/"))
            .unwrap()),
        (REFUSED, [0, 0]),
        "the second table lists no configfs record, so its selection lacks the pinned mount; \
         each count is 1 where proc/filesystems was read, ahead of the second table and \
         from it on"
    );
}

#[test]
fn a_closing_selection_with_no_record_that_matches_the_pins_consults_the_list() {
    assert_eq!(
        list_reads(STOCK, |_, _| ()),
        (Ok(()), [1, 1]),
        "control: no configfs record at either read, and a list that names no configfs"
    );
    let supported = "nodev\tsysfs\nnodev\tconfigfs\n";
    assert_eq!(
        list_reads(STOCK, |_, list| fs::write(list, supported).unwrap()),
        (REFUSED, [1, 1]),
        "the list names configfs at the closing read"
    );
    assert_eq!(
        list_reads(STOCK, |_, list| fs::remove_file(list).unwrap()).0,
        REFUSED,
        "the list is absent at the closing read"
    );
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
fn a_cover_of_a_judged_listing_in_the_second_table_alone_refuses_with_its_label() {
    let rows = [
        ("/sys/class/rnbd-server", "rnbd"),
        ("/sys/bus/xen-backend", "xen-backends"),
        ("/proc/kallsyms", "layouts"),
        ("/proc/1234", "processes-covered"),
    ];
    for (cover, label) in rows {
        let covered = format!("{TABLE}tmpfs {cover} tmpfs rw 0 0\n");
        let first = Fixture::new(4096);
        first.mounts(&covered);
        assert_eq!(
            first.host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::Unverifiable(label)),
            "premise: the first table lists a tmpfs at {cover}"
        );
        assert_eq!(
            checked_with_a_second_table(&covered),
            Err(IdentityError::Unverifiable(label)),
            "the second table alone lists a tmpfs at {cover}"
        );
    }
    assert_eq!(
        checked_with_a_second_table(&format!("{TABLE}tmpfs /mnt tmpfs rw 0 0\n")),
        Ok(()),
        "control: the second table alone lists a tmpfs off every judged path"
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
