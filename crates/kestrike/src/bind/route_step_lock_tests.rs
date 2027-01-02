//! The host's route-step lock ([`RouteStepLock`]) in a release, in a
//! failed bind's rollback and in a bind of an ENI: its place among the
//! locks its holder has, its hold and its wait.
//!
//! ROUTE-STEP: a replay of the ENI's network state takes the lock last,
//! behind its owner lock and the ENI's device lock, holds it from ahead of
//! its route read to behind its last route command, and acquires no lock
//! under it. A replay that cannot take it runs no route read. A bind of an
//! ENI takes it behind the same two locks, ahead of its last capture of
//! the interface, and holds it through the interface's detach; a bind that
//! cannot take it makes neither that capture nor a driver write. A bind's
//! hold unlocks as it drops, so the bind's own rollback waits for no copy
//! of the open file the hold was taken on. A refusal of a bind's second
//! check of the ENI ahead of its listings' finish adds to that hold what
//! the tool runner awaits each `ip` program it then kills for, up to its
//! cleanup bound, also where a killed program's exit does not come. A second
//! holder waits and goes on once the first lets go. An entry that is a
//! second name of another file is refused ahead of the wait.
//! A failed acquisition ends the release's restore under any device name,
//! and so does the refusal of a kernel that keeps the provided
//! `Kernel::run_holding`, ahead of any lookup of the device; a run's
//! error of that refusal's kind keeps the restore's rerun, and the line
//! of a bind whose rollback met the refusal names the method.
//! The system kernel's `run_holding` starts a program that holds the
//! locked file open, refuses a file held at descriptor 0, 1 or 2 ahead of
//! the start, and starts the program for a file held at descriptor 3.
//!
//! The cases probe each regular file of the fixture's state directory and
//! device lock directory for a lock, so a lock the replay held on any
//! entry of either would show, and read the second holder's request as
//! waiting in `/proc/locks` ([`lock_requests`]). The watched replays run
//! over a record whose routes take two `ip` processes, and the lock's
//! entry is renamed at their route read: the file the replay locked ahead
//! of that read is the one held at its last route command. The bind's
//! case renames the entry ahead of the bind's last capture and finds the
//! renamed file held at the detach.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::fs::{MetadataExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::binder::{BindError, Binder, DeviceState, mappings_path};
use super::binder_tests::{bind_eni, new_binder};
use super::fake_links;
use super::fixture::{
    Action, ENI_BDF, FakeKernel, FakeMetadata, Fixture, ROUTE_READ, assert_exited_children_wait,
    laid, lock_requests, one_answer,
};
use super::host::{Census, Kernel, Started, SysfsKernel};
use super::lock::{
    DeviceLock, LOCK_NAME, ROUTE_STEP_LOCK, ROUTE_STEP_WAIT, RouteStepLock, RouteStepRefusal,
};
use super::lock_state_path_tests::Sleeper;
use super::replay_control;
use super::tool::Running;
use crate::exact_child;

/// The listing of the ENI's addresses that a bind's capture reads.
const SHOW_ADDR: &str = "ip -json -details -N addr show dev ens6";
/// The listing of the ENI's routes that a bind's capture reads.
const SHOW_ROUTE: &str = "ip -4 -o route show table all dev ens6";
/// The routes of the watched replays' record, in listing order: the prefix
/// route of each of the ENI's two addresses, and between them a link route
/// under a protocol number. One `ip` process keeps the number it parsed
/// for the next `proto kernel`, so the replay gives the third route an `ip`
/// process of its own: its route commands run in two batches.
const ROUTES: [&str; 3] = [
    "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003",
    "10.0.2.0/24 proto 250 scope link",
    "10.0.3.0/24 proto kernel scope link src 10.0.3.5",
];
/// The first command of a watched replay's first route batch.
const FIRST_ROUTE: &str =
    "ip route replace 10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 dev if6";
/// The second command of a watched replay's first route batch.
const NUMBERED_ROUTE: &str = "ip route replace 10.0.2.0/24 proto 250 scope link dev if6";
/// The one command of a watched replay's second route batch: its last
/// route command.
const LAST_ROUTE: &str =
    "ip route replace 10.0.3.0/24 proto kernel scope link src 10.0.3.5 dev if6";
/// The last command of the address batch a watched replay runs ahead of
/// the route-step lock.
const LAST_ADDRESS: &str = "ip addr replace 10.0.3.5/24 brd 10.0.3.255 dev if6";
/// The last command of the address batch a replay of the fixture's own
/// record, of one address, runs ahead of the route-step lock.
const LONE_ADDRESS: &str = "ip addr replace 10.0.1.5/24 brd 10.0.1.255 metric 1003 dev if6";
/// The name a watched replay's route read gives the lock's entry, and the
/// instant ahead of a bind's last capture in the bind's case.
const RENAMED: &str = "route-step.lock.renamed";
/// The bound of the second holder's wait and of the wait for it. Both end
/// at once in a run that goes as the case states.
const HELD: Duration = Duration::from_secs(60);
/// The bound of the wait for the answer to a request on an entry of two
/// names. The answer comes at once where the entry is refused.
const ALIASED: Duration = Duration::from_secs(10);
/// The bound of a wait that the case of the wait's end lets run out.
const SHORT: Duration = Duration::from_millis(200);
/// The bound of each of the two requests in the case of a request that
/// outlasts its wait: the first runs it out, and a second that takes a
/// free lock returns well inside it.
const OUTLASTED: Duration = Duration::from_secs(2);
/// The name `waited` of `lock.rs` gives the thread of a request that
/// waits, as a task's `comm` shows it.
const REQUEST_THREAD: &str = "route-step-lock";
/// The deadline of the case that runs in a process of its own.
const ALONE: Duration = Duration::from_secs(60);
/// The sentence of the provided `Kernel::run_holding`'s refusal, which
/// names the method.
const UNSTATED: &str =
    "Kernel::run_holding: this implementation does not say how a started program holds the file";

/// A program that no directory of the tool path holds.
const UNHELD: &str = "kestrike-bind-case-program-that-no-directory-holds";

/// The file of a `flock` line as the kernel prints it there, in its three parts: the major and the minor
/// number of the file's device and the file's inode number.
type FlockKey = (u32, u32, u64);

/// The keys of the exclusive `flock` lines in `printed`, the text of a descriptor's `fdinfo`: of each
/// such line the word that names the lock's file, read in its three parts. The line of an exclusive
/// `flock` reads `lock: <n>: FLOCK ADVISORY WRITE <pid> <major>:<minor>:<inode> 0 EOF`, and the key is
/// its word `<major>:<minor>:<inode>`, the third from the line's end: two numbers that the kernel prints
/// in hexadecimal and one that it prints in decimal. A word of another form is no key, so a reader that
/// took another word of the line, as the `0` behind the key, finds no key in a line that holds one. The
/// line of a shared `flock` reads `READ` where this one reads `WRITE` and gives no key: the route-step
/// lock is taken exclusively, so a shared lock on its file is not the guard's.
fn flock_keys(printed: &str) -> Vec<FlockKey> {
    fn key(line: &str) -> Option<FlockKey> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let exclusive = words.get(2) == Some(&"FLOCK") && words.get(4) == Some(&"WRITE");
        if words.first() != Some(&"lock:") || !exclusive {
            return None;
        }
        let mut parts = words.iter().rev().nth(2)?.split(':');
        let (major, minor, inode) = (parts.next()?, parts.next()?, parts.next()?);
        let key = (
            u32::from_str_radix(major, 16).ok()?,
            u32::from_str_radix(minor, 16).ok()?,
            inode.parse().ok()?,
        );
        parts.next().is_none().then_some(key)
    }
    printed.lines().filter_map(key).collect()
}

/// The text of the `fdinfo` of `held`, a descriptor of the thread that asks. The thread reads it under
/// `/proc/thread-self`, which the kernel resolves to the task that opens it: the table that is looked at
/// is the one that `held` is a number of. A path under a process's number names whichever process has
/// that number where this `/proc` was mounted.
fn own_fdinfo(held: BorrowedFd<'_>) -> String {
    fs::read_to_string(format!("/proc/thread-self/fdinfo/{}", held.as_raw_fd()))
        .expect("premise: a thread reads the `fdinfo` of its own descriptor")
}

/// Whether the descriptor whose `fdinfo` reads `printed` carries the close-on-exec flag: the line
/// `flags:` holds, in octal, the flags of the descriptor's open file and that flag of the descriptor
/// itself. `None` where the text holds no such line that reads. A descriptor that a program holds
/// behind its exec carries none, and the copy of it in the process that started the program can carry
/// it: the two list the same locks, and this flag tells the lines of one from the lines of the other.
fn closes_on_exec(printed: &str) -> Option<bool> {
    let flags = (printed.lines()).find_map(|line| line.strip_prefix("flags:"))?;
    let flags = libc::c_int::from_str_radix(flags.trim(), 8).ok()?;
    Some(flags & libc::O_CLOEXEC != 0)
}

/// The key of the one exclusive `flock` that `held`, a descriptor of this thread, lists in the thread's
/// own `fdinfo` of it ([`own_fdinfo`], [`flock_keys`]). A case reads it ahead of a start and holds what a
/// started program's descriptor lists to it ([`flocks_of`]), so both are the kernel's words for one file
/// in one view: the numbers that a `stat` of the lock's entry gives need not be the ones the kernel
/// prints there. The key says nothing of which file the descriptor holds; [`holds_the_entry`] asks that.
///
/// # Panics
///
/// Where the descriptor lists another count of exclusive `flock` lines than one, and where it carries no
/// close-on-exec flag ([`closes_on_exec`]): a case tells a started program's lines from the lines of
/// this descriptor by that flag.
fn own_flock_key(held: BorrowedFd<'_>) -> FlockKey {
    let own = own_fdinfo(held);
    let keys = flock_keys(&own);
    assert_eq!(
        (keys.len(), closes_on_exec(&own)),
        (1, Some(true)),
        "premise: (the exclusive `flock` lines that the guard's own descriptor lists, whether that \
         descriptor carries the close-on-exec flag): {own:?}"
    );
    keys[0]
}

/// How many exclusive `flock` lines of `printed`, the text of a descriptor's `fdinfo`, hold `key`
/// ([`flock_keys`]).
fn flocks_of(printed: &str, key: FlockKey) -> usize {
    let listed = flock_keys(printed);
    listed.iter().filter(|found| **found == key).count()
}

/// What a case holds of `printed`, the lines that a started program printed of the `fdinfo` of its own
/// descriptor: whether that descriptor carries the close-on-exec flag ([`closes_on_exec`]), and how many
/// of its exclusive `flock` lines hold `key` ([`flocks_of`]). The lines of the program's own descriptor
/// read `Some(false)` first: the program holds it behind its exec. The lines of the descriptor of that
/// number in the process that started the program, which lists the same lock, read `Some(true)`
/// ([`own_flock_key`]), so a program that printed those is told.
fn held_by_the_program(printed: &str, key: FlockKey) -> (Option<bool>, usize) {
    (closes_on_exec(printed), flocks_of(printed, key))
}

/// The file at `held`, a descriptor of this thread, as the kernel itself names it, in the three parts of
/// a [`FlockKey`] and from no lock line. The device is the one that `/proc/thread-self/mountinfo` lists,
/// as two decimal numbers in its third field, for the mount that the descriptor's own `fdinfo`
/// ([`own_fdinfo`]) names by `mnt_id`: the device of that mount's file system, which is the one a lock
/// line prints, where a `stat` can give another. The inode is the one that a `stat` of the descriptor
/// gives. `None` where no row of the listing shows that mount: the thread's view then names no device
/// for the file, and a case has nothing to hold a key's device to. A case holds the key it read from a
/// lock line to this, so the order of the key's parts and the base of each are held to the kernel's own
/// words on a file that the case holds, as far as the numbers of that file's device tell them apart.
///
/// # Panics
///
/// Where a look fails: the `fdinfo` names no mount, the listing of the mounts cannot be read, the row of
/// the mount holds no device of two decimal numbers, or the descriptor's `stat` fails.
fn file_as_the_kernel_names_it(held: BorrowedFd<'_>) -> Option<FlockKey> {
    let own = own_fdinfo(held);
    let mount = (own.lines().find_map(|line| line.strip_prefix("mnt_id:")))
        .expect("premise: the `fdinfo` of a descriptor names its mount");
    let mounts = fs::read_to_string("/proc/thread-self/mountinfo")
        .expect("premise: a thread reads the listing of its mounts");
    let row = (mounts.lines()).find(|line| line.split(' ').next() == Some(mount.trim()))?;
    let device = row.split(' ').nth(2).and_then(|device| {
        let (major, minor) = device.split_once(':')?;
        Some((major.parse().ok()?, minor.parse().ok()?))
    });
    let (major, minor) =
        device.unwrap_or_else(|| panic!("premise: a mount's row names its device: {row:?}"));
    let inode = (held.try_clone_to_owned().map(fs::File::from))
        .and_then(|file| file.metadata())
        .expect("premise: a `stat` of the descriptor answers")
        .ino();
    Some((major, minor, inode))
}

/// Whether the file that `held`, a guard's descriptor, holds is the one that stands at `entry`, the name
/// of the lock's entry: by the device and the inode that a `stat` of the name and one of the descriptor
/// give ([`laid`]). `None` where no entry stands at the name or a look fails. Both numbers are the file
/// system's, so this look is held to no word of an `fdinfo`, whose device number can be another for the
/// same file; a guard that held a second locked file, which a start would hand on as faithfully, is told
/// here and by no key.
fn holds_the_entry(held: BorrowedFd<'_>, entry: &Path) -> Option<bool> {
    let held = fs::File::from(held.try_clone_to_owned().ok()?);
    laid(entry, &held).map(|(same, _)| same)
}

/// The regular files of the fixture's state directory and device lock
/// directory that hold a lock, each as its directory and its name, sorted.
/// A file holds one where a second open file of it is refused the lock
/// because the lock is held, and none where that file takes the lock. An
/// entry that is no regular file holds none. Each probe runs on the thread
/// of the bind or the release it looks into, so no entry changes between
/// its listing and its open.
///
/// # Panics
///
/// Where a directory cannot be listed, with the error and the directory's
/// path. Where an entry's type cannot be read, where its open fails, and
/// where its lock attempt fails for a cause other than a held lock, with
/// the error and the entry's path. So each entry the result leaves out
/// was looked at: its lock was free, or it is no regular file.
fn locked(fixture: &Fixture) -> Vec<String> {
    let mut locked = Vec::new();
    let dirs = [
        (STATE, fixture.state_dir()),
        (DEVICE_LOCKS, fixture.device_locks()),
    ];
    for (of, dir) in dirs {
        let listed = fs::read_dir(&dir)
            .and_then(Iterator::collect::<io::Result<Vec<_>>>)
            .unwrap_or_else(|error| {
                panic!("premise: the lock probe lists {}: {error}", dir.display())
            });
        for entry in listed {
            let path = entry.path();
            let file = match entry.file_type() {
                Ok(kind) if kind.is_file() => fs::File::open(&path),
                Ok(_) => continue,
                Err(error) => Err(error),
            };
            let held = match file.map(|file| file.try_lock()) {
                Ok(Ok(())) => false,
                Ok(Err(fs::TryLockError::WouldBlock)) => true,
                Ok(Err(fs::TryLockError::Error(error))) | Err(error) => panic!(
                    "premise: the lock probe tells whether {} holds a lock: {error}",
                    path.display()
                ),
            };
            if held {
                locked.push(format!("{of}: {}", entry.file_name().to_string_lossy()));
            }
        }
    }
    locked.sort();
    locked
}

/// What [`locked`] calls the fixture's state directory.
const STATE: &str = "the state directory";
/// What [`locked`] calls the fixture's device lock directory.
const DEVICE_LOCKS: &str = "the device lock directory";

/// Puts a directory at the route-step lock's entry of the fixture's device
/// lock directory, in the place of the entry that a bind of the ENI left
/// there: a bind of an ENI takes the lock and so makes its entry, a
/// regular file, and no directory is made where an entry stands. It
/// answers `Ok` only where the directory stands.
fn directory_at_the_bind_s_entry(fixture: &Fixture) -> Result<(), io::ErrorKind> {
    let at = fixture.device_locks().join(ROUTE_STEP_LOCK);
    fs::remove_file(&at)
        .and_then(|()| fs::create_dir(&at))
        .map_err(|error| error.kind())
}

/// Scripts the fixture's kernel so that a bind of the ENI records two
/// addresses and the routes [`ROUTES`], whose replay takes two route
/// batches.
fn two_route_batches(binder: &Binder<FakeKernel>) {
    let second = fake_links::Address::inet("10.0.3.5", 24, "ens6").broadcast("10.0.3.255");
    let listed = fake_links::addressed(&fake_links::ens6(), &[fake_links::ens6_address(), second]);
    let mut outputs = binder.kernel.outputs.borrow_mut();
    outputs.insert(SHOW_ADDR.into(), Some(listed));
    outputs.insert(SHOW_ROUTE.into(), Some(ROUTES.join("\n") + "\n"));
}

/// Runs `replay` on a binder of a fresh fixture, whose ENI holds two
/// addresses and the routes [`ROUTES`], and returns its answer with the
/// fixture's locked entries at four instants: at the last address command,
/// ahead of the route-step lock's acquisition; at the first listing of the
/// route read; at the last route command, the one command of the second
/// route batch; and behind the replay's return. At the route read it gives
/// the lock's entry the name [`RENAMED`]: a replay that let its lock go
/// behind the read and took the lock again would hold a new entry at its
/// last route command, and the renamed file would be free.
///
/// Each hook holds the binder weakly, so a replay that ends ahead of a
/// hook leaves no cycle that keeps the fixture.
///
/// # Panics
///
/// Where no entry stands at the lock's name at the route read, where the
/// replay passed another count of the three hooks than each once, and
/// where its route commands ran in one `ip` process.
fn watched<T>(replay: impl FnOnce(&Binder<FakeKernel>) -> T) -> (T, [Vec<String>; 4]) {
    let fixture = Rc::new(Fixture::new(4096));
    let binder = Rc::new(new_binder(&fixture));
    two_route_batches(&binder);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let look = {
        let (fixture, seen) = (Rc::clone(&fixture), Rc::clone(&seen));
        move || seen.borrow_mut().push(locked(&fixture))
    };
    let arm = {
        let binder = Rc::downgrade(&binder);
        move |line: &str, action: Action| {
            if let Some(binder) = binder.upgrade() {
                let armed = (line.to_owned(), action);
                binder.kernel.during_run.replace(Some(armed));
            }
        }
    };
    let entry = fixture.device_locks().join(ROUTE_STEP_LOCK);
    let at_the_read = {
        let (look, arm) = (look.clone(), arm.clone());
        move || {
            look();
            fs::rename(&entry, entry.with_file_name(RENAMED))
                .expect("premise: the lock's entry stands at the route read");
            arm(LAST_ROUTE, Box::new(look));
        }
    };
    let at_the_address = {
        let arm = arm.clone();
        move || {
            look();
            arm(ROUTE_READ[0], Box::new(at_the_read));
        }
    };
    arm(LAST_ADDRESS, Box::new(at_the_address));
    let answer = replay(&binder);
    let mut seen = seen.take();
    seen.push(locked(&fixture));
    let instants = <[Vec<String>; 4]>::try_from(seen).unwrap_or_else(|seen| {
        panic!("premise: the replay passed each of its three instants once: {seen:?}")
    });
    let runs = binder.kernel.runs.borrow();
    let starts = binder.kernel.processes.borrow();
    let process_of = |line: &str| {
        let at = runs.iter().rposition(|run| run == line)?;
        starts.iter().rposition(|start| *start <= at)
    };
    let batches = (process_of(FIRST_ROUTE), process_of(LAST_ROUTE));
    assert!(
        matches!(batches, (Some(first), Some(last)) if first < last),
        "premise: the replay's route commands ran in two `ip` processes: {batches:?} of {runs:?}"
    );
    (answer, instants)
}

/// What the fixture's locked entries read at the four instants of
/// [`watched`] where the route-step lock is taken last and nothing under
/// it: the owner lock in the state directory and the ENI's device lock in
/// the device lock directory ahead of it; those two and the route-step
/// lock, an entry of the device lock directory, at the route read; the
/// same two and the file that read renamed at the last route command; and
/// none behind the return.
fn taken_last() -> [Vec<String>; 4] {
    let of = |dir: &str, name: &str| format!("{dir}: {name}");
    let device = of(DEVICE_LOCKS, &format!("{ENI_BDF}.lock"));
    let owner = of(STATE, LOCK_NAME);
    let ahead = vec![device.clone(), owner.clone()];
    let at_the_read = vec![
        device.clone(),
        of(DEVICE_LOCKS, ROUTE_STEP_LOCK),
        owner.clone(),
    ];
    let at_the_last_route = vec![device, of(DEVICE_LOCKS, RENAMED), owner];
    [ahead, at_the_read, at_the_last_route, Vec::new()]
}

/// A release takes the route-step lock with its owner lock and the ENI's
/// device lock held, holds the three from its route read to the last
/// command of its second route batch with no other entry locked, and holds
/// none once it returned.
#[test]
fn a_release_takes_the_route_step_lock_behind_its_other_locks_and_no_lock_under_it() {
    let (released, instants) = watched(|binder| {
        bind_eni(binder, None, &FakeMetadata::new()).expect("premise: the bind succeeds");
        binder.release(&[]).map_err(|error| format!("{error:?}"))
    });
    assert_eq!(
        (released, instants),
        (Ok(()), taken_last()),
        "(the release's answer, the locked entries ahead of the route-step lock, at the route read, at the \
         last route command and behind the release)"
    );
}

/// A failed bind's rollback restores the ENI through the function a
/// release restores it through: its replay holds the route-step lock at
/// the same instants, behind the bind's owner lock and the ENI's device
/// lock. The bind's write of the ENI to `vfio-pci` fails behind the ENI's
/// unbind from `ena`.
#[test]
fn a_failed_bind_s_rollback_holds_the_route_step_lock_as_a_release_does() {
    let (failed, instants) = watched(|binder| {
        binder.kernel.fail.replace(Some("vfio-pci/bind"));
        let answer = bind_eni(binder, None, &FakeMetadata::new());
        matches!(answer, Err(BindError::Step { step: "bind", .. }))
    });
    assert_eq!(
        (failed, instants),
        (true, taken_last()),
        "(the bind fails at its driver step, the locked entries ahead of the route-step lock, at the route \
         read, at the last route command and behind the bind)"
    );
}

/// A release that cannot take the route-step lock fails its `network` step
/// behind the addresses: it makes no route read, runs no route command and
/// leaves the record as it stood, byte for byte, and its line names the
/// lock and its directory ahead of the error. A directory stands at the
/// lock's entry, which no acquisition opens: the entry's type is read on
/// a pin, and an entry that is no regular file is refused with
/// `PermissionDenied`. The case removes the entry that its own bind left
/// there first ([`directory_at_the_bind_s_entry`]): a bind of an ENI takes
/// the lock and so makes its entry.
#[test]
fn a_release_that_cannot_take_the_route_step_lock_fails_its_network_step_ahead_of_the_route_read() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind succeeds");
    let entry = directory_at_the_bind_s_entry(&fixture);
    let recorded = || fs::read(mappings_path(&fixture.state_dir())).ok();
    let bound = recorded();
    binder.kernel.runs.borrow_mut().clear();
    let answer = binder.release(&[]);
    let runs = binder.kernel.runs.borrow();
    let failed = matches!(
        &answer,
        Err(BindError::Step {
            step: "network",
            error: Some(_),
            ..
        })
    );
    let named = format!(
        "network failed: the route-step lock in {}: {}; device now ",
        fixture.device_locks().display(),
        io::Error::from(io::ErrorKind::PermissionDenied)
    );
    let line = answer.as_ref().map_err(ToString::to_string);
    assert_eq!(
        (
            entry,
            failed,
            line.is_err_and(|line| line.starts_with(&named)),
            bound.is_some() && recorded() == bound,
            runs.last().map(String::as_str),
            runs.iter().any(|run| run == ROUTE_READ[0]),
        ),
        (Ok(()), true, true, true, Some(LONE_ADDRESS), false),
        "(the directory made at the lock's entry, the release fails at its network step, its line names the \
         lock and its directory ahead of the refusal, the record's bytes as the bind left them, the \
         last command run, a route read among the commands): {answer:?} behind {runs:?}"
    );
}

/// The rename tests whether a route-step lock failure triggers a restore
/// retry under `eth0`. A second address batch or a retry wait exposes that
/// retry. The directory that refuses the lock is made behind the removal
/// of the entry that the case's own bind left
/// ([`directory_at_the_bind_s_entry`]): a bind of an ENI takes the lock
/// and so makes its entry.
#[test]
fn a_failed_route_step_acquisition_ends_the_restore_under_a_new_device_name() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind succeeds");
    let entry = directory_at_the_bind_s_entry(&fixture);
    let net = fixture.root.join("sys/class/net");
    let (named, renamed) = (net.join("ens6"), net.join("eth0"));
    let rename = {
        let renamed = renamed.clone();
        move || fs::rename(&named, &renamed).expect("premise: the ENI's device takes a new name")
    };
    (binder.kernel.during_run).replace(Some((LONE_ADDRESS.to_owned(), Box::new(rename))));
    let recorded = || fs::read(mappings_path(&fixture.state_dir())).ok();
    let bound = recorded();
    binder.kernel.runs.borrow_mut().clear();
    let started = binder.kernel.now();
    let answer = binder.release(&[]);
    let waited = binder.kernel.now() - started;
    let runs = binder.kernel.runs.borrow();
    let batches = runs.iter().filter(|run| *run == LONE_ADDRESS).count();
    let named = format!(
        "network failed: the route-step lock in {}: ",
        fixture.device_locks().display()
    );
    let line = answer.as_ref().map_err(ToString::to_string);
    assert_eq!(
        (
            entry,
            renamed.exists(),
            line.is_err_and(|line| line.starts_with(&named)),
            batches,
            waited,
            bound.is_some() && recorded() == bound,
        ),
        (Ok(()), true, true, 1, Duration::ZERO, true),
        "(the directory made at the lock's entry, the device under its new name, the release's line names \
         the lock and its directory, the address batches run, the intervals waited, the record's bytes as \
         the bind left them): {answer:?} behind {runs:?}"
    );
}

/// A kernel that keeps the provided `Kernel::run_holding` refuses each
/// route batch alike and runs none, so a release returns that refusal as
/// it stands: its `network` step fails with the refusal as its cause,
/// behind one address batch, and the release waits no interval and looks
/// the device up no more. The case releases over [`Withholding`] with no
/// live program, which hands the fake kernel every call but that
/// method's.
///
/// The ENI leaves the host right behind the link listing of the route
/// read: as that listing is asked for, the case scripts it as the host
/// stands and moves the device's entry out of `class/net`. A release that
/// went on to the lookup of the device would find none there, wait out
/// its lookups and answer `Network`, with the refusal lost: the wrong
/// build this rejects is a restore that takes the provided body's
/// refusal for a program's error.
#[test]
fn a_release_returns_the_provided_run_holding_s_refusal_ahead_of_any_lookup_of_the_device() {
    let fixture = Rc::new(Fixture::new(4096));
    let binder = Rc::new(Binder {
        host: fixture.host.clone(),
        kernel: Withholding {
            fake: FakeKernel::new(&fixture.host),
            live: Rc::new(Cell::new(false)),
            programs: RefCell::default(),
        },
        state_dir: fixture.state_dir(),
    });
    bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind succeeds");
    let left = fixture.root.join("left");
    let leave = {
        let (fixture, binder, left) = (Rc::clone(&fixture), Rc::downgrade(&binder), left.clone());
        move || {
            let Some(binder) = binder.upgrade() else {
                return;
            };
            let fake = &binder.kernel.fake;
            let listed = fake_links::json(&fake.links());
            let mut queued = fake.queued.borrow_mut();
            let listings = queued.entry(ROUTE_READ[2].to_owned()).or_default();
            listings.push_back(Some(listed));
            fs::rename(fixture.host.sys.join("class/net/ens6"), &left)
                .expect("premise: the ENI's device leaves the host's class");
        }
    };
    let at_the_address = {
        let binder = Rc::downgrade(&binder);
        move || {
            if let Some(binder) = binder.upgrade() {
                let armed: (String, Action) = (ROUTE_READ[2].to_owned(), Box::new(leave));
                binder.kernel.fake.during_run.replace(Some(armed));
            }
        }
    };
    let armed: (String, Action) = (LONE_ADDRESS.to_owned(), Box::new(at_the_address));
    binder.kernel.fake.during_run.replace(Some(armed));
    let recorded = || fs::read(mappings_path(&fixture.state_dir())).ok();
    let bound = recorded();
    binder.kernel.fake.runs.borrow_mut().clear();
    let started = binder.kernel.now();
    let answer = binder.release(&[]);
    let waited = binder.kernel.now() - started;
    let runs = binder.kernel.fake.runs.borrow();
    let batches = runs.iter().filter(|run| *run == LONE_ADDRESS).count();
    let cause = match &answer {
        Err(BindError::Step {
            step: "network",
            error: Some(cause),
            ..
        }) => Some((cause.kind(), cause.to_string())),
        _ => None,
    };
    assert_eq!(
        (
            left.exists(),
            cause,
            batches,
            waited,
            bound.is_some() && recorded() == bound,
        ),
        (
            true,
            Some((io::ErrorKind::Unsupported, UNSTATED.to_owned())),
            1,
            Duration::ZERO,
            true,
        ),
        "(the ENI's device moved out of the host's class, the cause of the release's failed network step, \
         the address batches run, the intervals waited, the record's bytes as the bind left them): \
         {answer:?} behind {runs:?}"
    );
}

/// A failed bind's rollback restores the ENI through the function a
/// release restores it through, so over a kernel that keeps the provided
/// `Kernel::run_holding` the rollback ends at that body's refusal and the
/// bind answers `Unrestored`, with the refusal as the cause of its second
/// error's `network` step. The bind's line prints that pair by its debug
/// print, and an `io::Error` prints the error it carries by that error's
/// own: the line holds the refusal's sentence, which names the method.
/// The bind's write of the ENI to `vfio-pci` fails behind the ENI's unbind
/// from `ena`, over [`Withholding`] with no live program.
///
/// The wrong build this rejects prints the refusal by its type's name:
/// the operator's line then names no method to give a body.
#[test]
fn a_bind_whose_rollback_meets_the_provided_run_holding_s_refusal_names_the_method_in_its_line() {
    let fixture = Fixture::new(4096);
    let binder = Binder {
        host: fixture.host.clone(),
        kernel: Withholding {
            fake: FakeKernel::new(&fixture.host),
            live: Rc::new(Cell::new(false)),
            programs: RefCell::default(),
        },
        state_dir: fixture.state_dir(),
    };
    binder.kernel.fake.fail.replace(Some("vfio-pci/bind"));
    let answer = bind_eni(&binder, None, &FakeMetadata::new());
    let steps = match &answer {
        Err(BindError::Unrestored(pair)) => match &**pair {
            (BindError::Step { step: failed, .. }, BindError::Step { step: restore, .. }) => {
                Some((*failed, *restore))
            }
            _ => None,
        },
        _ => None,
    };
    let line = answer.map_or_else(|error| error.to_string(), |_| String::new());
    assert_eq!(
        (steps, line.contains(UNSTATED)),
        (Some(("bind", "network")), true),
        "(the failed step of the bind and of its rollback, the bind's line holds the refusal's sentence): \
         {line}"
    );
}

/// The provided body's refusal is told from a run's error by its type and
/// not by its kind: an error of kind `Unsupported` that holds the
/// refusal's sentence as its text and no value of that type is a run's
/// error, and keeps the restore's rerun. The fake kernel, which has a
/// body of its own for `Kernel::run_holding`, ends the release's first
/// route batch with such an error, and the ENI's device takes the name
/// `eth0` during the address batch ahead of it. The release looks the
/// device up again and replays under the new name, where its route batch
/// runs: it ends well behind two address batches and two runs handed the
/// lock's file, the second of which ran the route's one command, and
/// leaves no record.
///
/// The wrong build this rejects ends the restore at every error of kind
/// `Unsupported`: there the release fails its `network` step behind one
/// address batch and keeps its record.
#[test]
fn an_unsupported_error_that_is_not_the_provided_body_s_refusal_keeps_the_restore_s_rerun() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind succeeds");
    let net = fixture.root.join("sys/class/net");
    let (named, renamed) = (net.join("ens6"), net.join("eth0"));
    let rename = {
        let renamed = renamed.clone();
        move || fs::rename(&named, &renamed).expect("premise: the ENI's device takes a new name")
    };
    (binder.kernel.during_run).replace(Some((LONE_ADDRESS.to_owned(), Box::new(rename))));
    let unmarked = io::Error::new(io::ErrorKind::Unsupported, UNSTATED);
    binder.kernel.holding_ends.borrow_mut().push_back(unmarked);
    binder.kernel.runs.borrow_mut().clear();
    let answer = binder.release(&[]).map_err(|error| error.to_string());
    let runs = binder.kernel.runs.borrow();
    let batches = runs.iter().filter(|run| *run == LONE_ADDRESS).count();
    let routes = (runs.iter())
        .filter(|run| run.starts_with("ip route replace "))
        .count();
    assert_eq!(
        (
            answer,
            renamed.exists(),
            batches,
            binder.kernel.holding.borrow().len(),
            routes,
            mappings_path(&fixture.state_dir()).exists(),
        ),
        (Ok(()), true, 2, 2, 1, false),
        "(the release's answer, the device under its new name, the address batches run, the runs handed a \
         file, the route commands run, a record left): {runs:?}"
    );
}

/// A second holder's acquisition waits while the first holds the lock, and
/// returns the lock once the first lets go. The case reads the second
/// request as waiting in `/proc/locks` before it looks for an answer, so
/// an acquisition that refused at once, or that took the lock beside its
/// holder, shows as an answer ahead of the wait. The second holder's
/// thread is joined only where its answer came, so an acquisition that
/// never returns reaches the case's judgment.
#[test]
fn a_second_holder_of_the_route_step_lock_waits_and_goes_on_once_the_first_ends() {
    let fixture = Fixture::new(4096);
    let locks = fixture.device_locks();
    let first = RouteStepLock::acquire(&locks).map_err(|error| error.kind());
    let (answer, answered) = mpsc::channel();
    let second = {
        let locks = locks.clone();
        thread::spawn(move || {
            let held = RouteStepLock::acquire(&locks);
            let _ = answer.send(held.as_ref().map(drop).map_err(io::Error::kind));
            held
        })
    };
    let until = Instant::now() + HELD;
    let waits = || lock_requests(&locks).contains(&(ROUTE_STEP_LOCK.to_owned(), true));
    let (mut ahead_of_the_wait, mut waited) = (None, false);
    while ahead_of_the_wait.is_none() && !waited && Instant::now() < until {
        waited = waits();
        if !waited {
            ahead_of_the_wait = answered.recv_timeout(Duration::from_millis(2)).ok();
        }
    }
    let while_held = answered.try_recv().ok();
    let taken = first.as_ref().map(drop).map_err(|kind| *kind);
    drop(first);
    let once_free = answered.recv_timeout(HELD).ok();
    if once_free.is_some() {
        drop(second.join());
    }
    assert_eq!(
        (taken, ahead_of_the_wait, waited, while_held, once_free),
        (Ok(()), None, true, None, Some(Ok(()))),
        "(the first holder's acquisition, the second's answer ahead of its wait, its request waiting, its \
         answer while the first holds the lock, its answer once the first let go)"
    );
}

/// An entry of the route-step lock that is a second name of a device
/// lock's entry is refused ahead of the lock request. The case holds the
/// ENI's device lock and links its entry at the route-step lock's name: a
/// request on that file waits for the caller's own device lock, which the
/// caller lets go only once the request returned. The acquisition runs on
/// a thread of its own and answers `PermissionDenied` inside the bound,
/// where a request made on the linked file gives no answer.
#[test]
fn a_route_step_entry_that_is_a_second_name_of_a_held_device_lock_is_refused_and_not_waited_on() {
    let fixture = Fixture::new(4096);
    let locks = fixture.device_locks();
    let device = DeviceLock::acquire(&locks, ENI_BDF);
    let entry = locks.join(format!("{ENI_BDF}.lock"));
    let linked = fs::hard_link(entry, locks.join(ROUTE_STEP_LOCK)).map_err(|error| error.kind());
    let (answer, answered) = mpsc::channel();
    let asked = {
        let locks = locks.clone();
        thread::spawn(move || {
            let taken = RouteStepLock::acquire(&locks);
            let _ = answer.send(taken.map(drop).map_err(|error| error.kind()));
        })
    };
    let answered = answered.recv_timeout(ALIASED).ok();
    let held = device.as_ref().map(drop).map_err(io::Error::kind);
    // The device lock ends here, so a request that waited on it returns and its thread ends.
    drop(device);
    drop(asked.join());
    assert_eq!(
        (held, linked, answered),
        (Ok(()), Ok(()), Some(Err(io::ErrorKind::PermissionDenied))),
        "(the device lock taken, its entry linked at the route-step lock's name, the route-step lock's \
         answer inside the bound)"
    );
}

/// A wait for the lock ends at its bound: while a first guard stands, an
/// acquisition under a short bound answers `TimedOut`, and the first guard
/// still holds the lock. Once the first guard is let go, a plain
/// acquisition takes the lock: the thread that the timed-out wait left in
/// its request holds the lock only until its untaken grant unlocks it, so
/// the plain acquisition, which waits, takes it behind that.
#[test]
fn a_wait_for_the_route_step_lock_ends_at_its_bound_and_leaves_the_lock_to_its_holder() {
    let fixture = Fixture::new(4096);
    let locks = fixture.device_locks();
    let entry = locks.join(ROUTE_STEP_LOCK);
    let first = RouteStepLock::acquire(&locks).map_err(|error| error.kind());
    let waited = RouteStepLock::acquire_within(&locks, SHORT)
        .map(drop)
        .map_err(|error| error.kind());
    let refused = |file: fs::File| matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock));
    let still_held = fs::File::open(&entry).is_ok_and(refused);
    let taken = first.as_ref().map(drop).map_err(|kind| *kind);
    drop(first);
    let behind = RouteStepLock::acquire(&locks)
        .map(drop)
        .map_err(|error| error.kind());
    assert_eq!(
        (taken, waited, still_held, behind),
        (Ok(()), Err(io::ErrorKind::TimedOut), true, Ok(())),
        "(the first guard's acquisition, the answer of a wait under a short bound, the lock held behind \
         that answer, a plain acquisition once the first guard was let go)"
    );
}

/// A request that outlasted its wait holds the lock no longer than its
/// untaken grant does, also where a copy of its open file stands in another
/// process. The lock belongs to the open file, so a child forked while
/// the request waits holds a descriptor of the file the request later
/// takes the lock on, and a close of the request's own descriptor leaves
/// the lock with that child.
///
/// A bind's hold has the lock. A request under a bound of two seconds
/// waits for it, and the case forks a copy of its process once
/// `/proc/locks` has shown that request waiting: a request that waits
/// keeps its file open until the lock comes to it, so the copy holds the
/// request's open file. Where no read of the lock table showed the
/// request waiting ahead of the fork, the case fails at that premise. The
/// bound runs out and the request answers
/// `TimedOut`. The hold is let go, which ends its lock for the copy's
/// descriptor of the hold's file as well; the thread the wait left in its
/// request then takes the lock and ends. A second request, on an open
/// file of its own, takes the lock inside its bound while the copy lives:
/// the copy is ended by the case's own kill behind that request.
///
/// The wrong build this rejects is a request thread that only closes its
/// file where nobody takes its answer. There the copy keeps the lock, and
/// the second request answers `TimedOut`.
///
/// The case runs in a process of its own: the fork copies every
/// descriptor of the process, and in the test executable those are the
/// locks of each case that runs beside this one.
#[test]
fn a_request_that_outlasted_its_wait_leaves_the_route_step_lock_to_no_copy_of_its_open_file() {
    let id = "bind::route_step_lock_tests::\
              a_request_that_outlasted_its_wait_leaves_the_route_step_lock_to_no_copy_of_its_open_file";
    exact_child::run(id, ALONE, || {
        let fixture = Fixture::new(4096);
        let locks = fixture.device_locks();
        let kind = |error: io::Error| error.kind();
        let waits = || lock_requests(&locks).contains(&(ROUTE_STEP_LOCK.to_owned(), true));
        // Whether a thread of this process still stands in a request for the lock.
        let requesting = || {
            (fs::read_dir("/proc/self/task")
                .into_iter()
                .flatten()
                .flatten())
            .any(|task| {
                fs::read_to_string(task.path().join("comm"))
                    .is_ok_and(|name| name.trim_end() == REQUEST_THREAD)
            })
        };
        let hold = RouteStepLock::acquire(&locks)
            .map(RouteStepLock::unlocked_at_drop)
            .map_err(kind);
        let (outlasted, copy, waited_ahead_of_the_fork) = thread::scope(|scope| {
            let request = scope.spawn(|| {
                RouteStepLock::acquire_within(&locks, OUTLASTED)
                    .map(drop)
                    .map_err(kind)
            });
            // A request seen waiting holds its file open from then on, its thread through the
            // bound and behind it, so a copy forked behind that sight holds a descriptor of it.
            // A loop that ends at its deadline with no such sight leaves the premise unmet: the
            // request may then open its file behind the fork.
            let until = Instant::now() + OUTLASTED;
            let mut waited = waits();
            while !waited && Instant::now() < until {
                thread::sleep(Duration::from_millis(2));
                waited = waits();
            }
            let copy = Sleeper::forked();
            let outlasted = request.join().expect("the request's thread ends");
            (outlasted, copy, waited)
        });
        let left_in_its_request = requesting();
        let held = hold.as_ref().map(drop).map_err(|refused| *refused);
        drop(hold);
        let until = Instant::now() + HELD;
        while requesting() && Instant::now() < until {
            thread::sleep(Duration::from_millis(2));
        }
        let request_ended = !requesting();
        let second = RouteStepLock::acquire_within(&locks, OUTLASTED)
            .map(drop)
            .map_err(kind);
        let copy_lived = copy.is_some_and(Sleeper::killed);
        assert_eq!(
            (
                held,
                waited_ahead_of_the_fork,
                outlasted,
                left_in_its_request,
                request_ended,
                second,
                copy_lived
            ),
            (
                Ok(()),
                true,
                Err(io::ErrorKind::TimedOut),
                true,
                true,
                Ok(()),
                true
            ),
            "(the hold's acquisition; premise: the first request was seen waiting ahead of the fork \
             of the copy; that \
             request's answer; premise: its thread stood in the request behind that answer; that thread \
             ended once the hold was let go; a second request behind that; premise: the copy lived \
             until the case killed it behind the second request)"
        );
    });
}

/// A program that the system's kernel starts holding the lock's open file
/// keeps the lock behind its caller's guard, until it has exited. The case
/// takes the lock, starts `sh` through the spawn and the runner a release's
/// route batch goes through, holding the guard's file, and lets the guard
/// go: a second open file is still refused the lock. The program waits for
/// one line of input; the case feeds it that line and finishes the run,
/// which reaps the program, and the lock is then free.
///
/// The case runs in a process of its own. That spawn forks, and a forked
/// child holds every descriptor of its parent until its exec: in the test
/// executable those are the locks of every case that runs beside this one,
/// and a case that lets a lock go and takes it again at once would find it
/// held.
#[test]
fn a_program_started_holding_the_route_step_lock_s_file_keeps_the_lock_until_it_exits() {
    let id = "bind::route_step_lock_tests::\
              a_program_started_holding_the_route_step_lock_s_file_keeps_the_lock_until_it_exits";
    exact_child::run(id, ALONE, || {
        let fixture = Fixture::new(4096);
        let locks = fixture.device_locks();
        let entry = locks.join(ROUTE_STEP_LOCK);
        let held = || {
            let refused =
                |file: fs::File| matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock));
            fs::File::open(&entry).is_ok_and(refused)
        };
        let guard = RouteStepLock::acquire(&locks).map_err(|error| error.kind());
        let started = guard.as_ref().map_err(|kind| *kind).and_then(|guard| {
            SysfsKernel::spawn_holding("sh", &["-c", "read line"], guard.as_fd())
                .map_err(|error| error.kind())
        });
        drop(guard);
        let behind_the_guard = held();
        let ended = started.map(|mut running| {
            running.feed("\n");
            running.run().map_err(|error| error.kind())
        });
        let behind_the_exit = held();
        assert_eq!(
            (ended, behind_the_guard, behind_the_exit),
            (Ok(Ok(String::new())), true, false),
            "(the program's run, the lock held behind the guard's drop while the program lives, the lock \
             held once the program was reaped)"
        );
    });
}

/// The lines of a descriptor's `fdinfo` ahead of its lock lines, as the kernel prints them.
const UNLOCKED: &str = "pos:\t0\nflags:\t0400002\nmnt_id:\t68\nino:\t9087316\n";
/// The line of an exclusive `flock` in a descriptor's `fdinfo`, as the kernel prints it: the two numbers
/// of the file's device read `fd:1a` there, in hexadecimal, and the file's inode reads in decimal.
const LOCK_LINE: &str = "lock:\t1: FLOCK  ADVISORY  WRITE 116794 fd:1a:9087316 0 EOF\n";
/// The file of [`LOCK_LINE`] as a key: major number 253 and minor number 26 of its device, and its
/// inode 9087316.
const LISTED: FlockKey = (253, 26, 9_087_316);

/// The reader of a lock line's key ([`flocks_of`]) counts a line for a file only where the line is an
/// exclusive `flock` whose three parts are that file's: the major and the minor number of its device, in
/// that order and in hexadecimal, and its inode number in decimal. The lines are fixed, so the case
/// holds the same on every host, whatever device the host's files stand on. The two device numbers of
/// the line differ, and each is above nine and holds a letter in hexadecimal: a reader that took them in
/// each other's places reads another key, and one that read them in decimal reads none. No departure
/// from the line counts for the file: a wrong first part, a wrong second part, the two parts exchanged,
/// a wrong inode, a shared lock in the place of the exclusive one, and no line at all.
///
/// The wrong readers this rejects: one that counts each `flock` line whatever its key, one that reads
/// the two device numbers in decimal, and one that takes a shared lock as it takes an exclusive one.
#[test]
fn a_lock_line_counts_for_a_key_only_as_an_exclusive_flock_of_its_device_and_its_inode() {
    let counted = |line: &str| flocks_of(&format!("{UNLOCKED}{line}"), LISTED);
    assert_eq!(
        counted(LOCK_LINE),
        1,
        "the exclusive `flock` lines of the key {LISTED:?} in a text whose one lock line is {LOCK_LINE:?}"
    );
    let departures = [
        (
            "a wrong first part",
            LOCK_LINE.replace(" fd:1a:", " fe:1a:"),
        ),
        (
            "a wrong second part",
            LOCK_LINE.replace(" fd:1a:", " fd:1b:"),
        ),
        (
            "the two parts exchanged",
            LOCK_LINE.replace(" fd:1a:", " 1a:fd:"),
        ),
        (
            "a wrong inode",
            LOCK_LINE.replace(":9087316 0", ":9087317 0"),
        ),
        ("a shared lock", LOCK_LINE.replace("WRITE", "READ ")),
        ("no line at all", String::new()),
    ];
    let still_counted: Vec<&str> = (departures.iter())
        .filter(|(_, line)| counted(line) != 0)
        .map(|(departure, _)| *departure)
        .collect();
    assert!(
        still_counted.is_empty(),
        "the departures from {LOCK_LINE:?} that still count for the key {LISTED:?}: {still_counted:?}"
    );
}

/// The shell can reuse the descriptor number after exec. A matching
/// `FLOCK` record in the shell's `fdinfo`, one whose key is the key that
/// the guard's own descriptor lists ahead of the call ([`own_flock_key`]),
/// confirms that the descriptor
/// still holds the route-step lock.
///
/// The lock that the program lists is the one on the entry that is named.
/// The case asks that in two looks and compares neither with the other.
/// The file that the guard holds is the entry `route-step.lock` of the
/// lock directory, by the device and the inode that a `stat` of the name
/// and one of the guard's descriptor give ([`holds_the_entry`]). And the
/// key that the program's descriptor lists is the key that the guard's
/// descriptor lists, both as the kernel prints them in an `fdinfo`.
///
/// The key is read in three parts, a device's major and minor number in
/// hexadecimal and an inode number in decimal. The guard's key is held
/// to the guard's file here, where the thread's listing of its mounts
/// shows the descriptor's mount: the key is the device that the kernel
/// lists for that mount and the inode of the descriptor
/// ([`file_as_the_kernel_names_it`]). The device of a `stat` of the
/// lock's entry is not taken for that: a file system can list its locks
/// under another device number than its files read, and the device of
/// the descriptor's mount is the one that a lock line prints. Where no
/// row of the listing shows the mount, the key is held to no device,
/// the assertion's text says so, and the case holds the rest. This look
/// tells a reader that took the two device numbers in each other's
/// places only on a device whose two numbers differ, and one that read
/// them in decimal only on a device with a number above nine; on
/// another device the key reads alike under such a reader and the case
/// holds all the same. The order and the base of the parts are held on
/// every host over fixed lines
/// ([`a_lock_line_counts_for_a_key_only_as_an_exclusive_flock_of_its_device_and_its_inode`]).
///
/// The program reads `/proc/self/fdinfo/<n>` by the redirection of its
/// loop, which the shell itself opens, so the process that opens the
/// file is the one whose descriptor is listed; a path under the shell's
/// number names whichever process has that number where this `/proc`
/// was mounted. The lines are held to be the program's own: they show no
/// close-on-exec flag, which the guard's descriptor of the same number
/// carries ([`held_by_the_program`]). A command that printed the lines
/// of that descriptor in the process that started the program, which
/// lists the same lock under the same key, is told by the flag.
///
/// The wrong builds this rejects: a lock taken on another file than the
/// named entry and handed on faithfully, where the two keys agree and the
/// first look finds another file at the name, or none; and a start that
/// hands the program no descriptor of the guard's file, where the
/// program lists no line of the guard's key.
///
/// The test runs in its own process because a forked child inherits the
/// test process's descriptors until exec.
#[test]
fn the_system_kernel_s_run_holding_starts_a_program_that_holds_the_locked_file_open() {
    let id = "bind::route_step_lock_tests::\
              the_system_kernel_s_run_holding_starts_a_program_that_holds_the_locked_file_open";
    exact_child::run(id, ALONE, || {
        let fixture = Fixture::new(4096);
        let locks = fixture.device_locks();
        let guard = RouteStepLock::acquire(&locks).map_err(|error| error.kind());
        let entry = locks.join(ROUTE_STEP_LOCK);
        let named = (guard.as_ref().map_err(|kind| *kind))
            .map(|guard| holds_the_entry(guard.as_fd(), &entry));
        let key = guard.as_ref().map(|guard| own_flock_key(guard.as_fd()));
        let known =
            (guard.as_ref().ok()).and_then(|guard| file_as_the_kernel_names_it(guard.as_fd()));
        let keyed = known.is_none_or(|known| key.as_ref().ok() == Some(&known));
        let compared = known.map_or_else(
            || "no row shows it, and the key is held to no device here".to_owned(),
            |known| format!("{known:?}"),
        );
        let printed = guard.as_ref().map_err(|kind| *kind).and_then(|guard| {
            let held = guard.as_fd();
            let own = format!(
                "while read -r line; do echo \"$line\"; done < /proc/self/fdinfo/{}",
                held.as_raw_fd()
            );
            (SysfsKernel.run_holding("sh", &["-c", &own], "", held)).map_err(|error| error.kind())
        });
        let own = |printed: &String| {
            let key = key.as_ref().ok()?;
            Some(held_by_the_program(printed, *key))
        };
        let held = printed.as_ref().map(own).map_err(|kind| *kind);
        assert_eq!(
            (named, keyed, held),
            (Ok(Some(true)), true, Ok(Some((Some(false), 1)))),
            "(whether the file that the guard holds is the entry named `route-step.lock`, by the device \
             and the inode that a `stat` of each gives; whether the guard's own key is the device of \
             the descriptor's mount and the descriptor's inode, where a row of the thread's mounts \
             shows that mount: {compared}; of the lines that the program printed of its own \
             descriptor, whether they show the close-on-exec flag, which the guard's descriptor of \
             that number carries, and the exclusive `flock` lines of the guard's own key among them): \
             {printed:?} for the key {key:?}"
        );
    });
}

/// A file held at descriptor 0, 1 or 2 cannot be kept by a started
/// program, whose three standard streams take those numbers in the forked
/// child. The system kernel's spawn refuses such a file ahead of the
/// start, with `InvalidInput` in a line that names the descriptor and the
/// least number it takes, and starts no program. The refusal stands ahead
/// of the program's lookup: for a program that no directory of the tool
/// path holds, a file at a stream's number is refused with `InvalidInput`
/// and not with `NotFound`. At that least number, 3, the first that no
/// stream takes, the spawn starts the program holding the file. The case
/// takes the lock and, for each of the four numbers in turn, puts a copy
/// of the lock's descriptor at that number with its close-on-exec flag
/// set, as the tool's own descriptor of the lock carries it, asks for
/// `sh` to be started holding it, and puts back what stood there, with
/// the flag that stood. The program makes a file, its mark, and prints
/// the lines of `/proc/self/fdinfo/3`, which the shell itself opens by
/// the redirection of its loop; a program that did
/// start is run to its exit before the case looks for the mark. At 3 the
/// case counts, in what the program printed, the `flock` lines whose key
/// is the key that the guard's own descriptor lists ahead of the calls
/// ([`own_flock_key`]), as the case of `run_holding` above does: one. As
/// that case does, it holds the lines to be the program's own by the
/// close-on-exec flag, which they do not show and which the case's copy
/// at 3 carries ([`held_by_the_program`]), and it holds the guard's file
/// to the entry that is named,
/// by the device and the inode of a `stat` ([`holds_the_entry`]).
///
/// Each row is asked twice: of the start itself, `SysfsKernel::spawn_holding`,
/// and of the public entry that a release calls, `SysfsKernel::run_holding`,
/// which has to answer each row as its start does. A row's answer has two
/// levels. Outside stands what the entry itself returned: for the start,
/// its refusal or that it returned a started program. Inside stands what
/// the run of a program that the start returned gave. A file at a
/// stream's number is turned down by the start: the row asks for the
/// refusal outside, and a start that returned a program whose run then
/// gave that refusal answers inside and fails the row. The case runs
/// such a program to its end all the same, ahead of its look for the
/// mark. The public entry has one answer for its start and its run, which
/// stands outside.
///
/// The missing program is asked under two spellings: a bare name that no
/// directory of the tool path holds, and a path in the case's own
/// directory at which the case shows that no file stands, by a look that
/// fails with `NotFound`. At descriptor 3 each of the two is answered
/// with the kind `NotFound` and no mark, so the lookup that the refusal
/// stands ahead of is one that fails, for the name and for the path. A
/// failed lookup is held by its kind and the mark and not by its line: a
/// line that names the missing program is as good an answer as one that
/// names nothing. A refusal of the descriptor is held by its line as
/// well, which names the descriptor and the least number.
///
/// The wrong builds this rejects: one that starts the program at a
/// stream's number, where the start answers `Ok`, the mark stands, and
/// the program ran without the lock's file, which a stream of the child
/// replaced at that number; one that turns descriptor 3 back as well,
/// where the start is refused and no mark stands; one that starts the
/// program at 3 as every other program, with no clearing of the flag,
/// where the program holds no file at 3 and prints no line of the lock;
/// one that looks the program up ahead of the refusal, which answers
/// `NotFound` at descriptor 1 for a missing program; one whose start
/// returns a program for a file at a stream's number and leaves the
/// refusal to that program's run; and a public entry that reaches its
/// program by another start than the one that refuses.
///
/// The case runs in a process of its own: it changes its own standard
/// streams, which every case of a shared process writes to, and a spawn
/// that is not refused forks.
#[test]
fn a_lock_held_at_descriptor_0_1_or_2_is_refused_ahead_of_the_start_and_at_3_the_program_starts() {
    let id = "bind::route_step_lock_tests::\
              a_lock_held_at_descriptor_0_1_or_2_is_refused_ahead_of_the_start_and_at_3_the_program_starts";
    exact_child::run(id, ALONE, || {
        let fixture = Fixture::new(4096);
        let locks = fixture.device_locks();
        let guard =
            RouteStepLock::acquire(&locks).expect("premise: the case takes the route-step lock");
        assert_eq!(
            holds_the_entry(guard.as_fd(), &locks.join(ROUTE_STEP_LOCK)),
            Some(true),
            "whether the file that the guard holds is the entry named `route-step.lock`, by the device \
             and the inode that a `stat` of each gives"
        );
        let key = own_flock_key(guard.as_fd());
        let flocks = |printed: String| held_by_the_program(&printed, key);
        let mark = fixture.root.join("started");
        let made = mark.to_str().expect("premise: the fixture's root is UTF-8");
        let absent = fixture.root.join("no-program-stands-here");
        assert_eq!(
            fs::symlink_metadata(&absent)
                .map(drop)
                .map_err(|error| error.kind()),
            Err(io::ErrorKind::NotFound),
            "premise: no file stands at the absent program's path in the case's directory"
        );
        let absent = (absent.to_str()).expect("premise: the fixture's root is UTF-8");
        let own = ": > \"$0\"; while read -r line; do echo \"$line\"; done < /proc/self/fdinfo/3";
        let asked = |direct: bool, number: RawFd, program: &str| {
            // SAFETY: the guard's descriptor is open. The copy at `saved` keeps the open file that stood
            // at `number`, a standard stream of this process at 0, 1 and 2, with `flags` the descriptor
            // flags it stood with; `saved` is -1 where none stood there, as at 3 it may, and a save that
            // fails for another cause than a closed descriptor fails the premise. The copy at `number`
            // is the lock's, and carries the close-on-exec flag.
            let (saved, flags) = unsafe {
                let flags = libc::fcntl(number, libc::F_GETFD);
                let saved = libc::fcntl(number, libc::F_DUPFD_CLOEXEC, 3);
                let closed = io::Error::last_os_error().raw_os_error() == Some(libc::EBADF);
                assert!(
                    saved != -1 || closed,
                    "premise: the save of descriptor {number} fails only where none stood there"
                );
                assert!(libc::dup2(guard.as_fd().as_raw_fd(), number) == number);
                assert!(libc::fcntl(number, libc::F_SETFD, libc::FD_CLOEXEC) == 0);
                (saved, flags)
            };
            // SAFETY: descriptor `number` is the copy of the lock's descriptor made above, which stays
            // open until what stood there is put back behind the call.
            let held = unsafe { BorrowedFd::borrow_raw(number) };
            let args = ["-c", own, made];
            // A refusal as a row holds it: its kind, and its line where the kind is the descriptor's
            // refusal, `InvalidInput`. A failed lookup's line is not held.
            let told = |error: io::Error| {
                let line = (error.kind() == io::ErrorKind::InvalidInput).then(|| error.to_string());
                (error.kind(), line)
            };
            // Outside, what the entry returned; inside, what the run of a program that the start
            // returned gave, which ends that program ahead of the look for the mark.
            let answer = match direct {
                true => SysfsKernel::spawn_holding(program, &args, held)
                    .map(|mut running| {
                        running.feed("");
                        running.run().map(flocks).map_err(told)
                    })
                    .map_err(told),
                false => (SysfsKernel.run_holding(program, &args, "", held))
                    .map(|printed| Ok(flocks(printed)))
                    .map_err(told),
            };
            // SAFETY: `saved` is open and holds what stood at `number`, which goes back there with the
            // flags it stood with, or is -1 where nothing stood there and the copy of the lock's
            // descriptor at `number` is closed.
            unsafe {
                if saved == -1 {
                    assert_eq!(libc::close(number), 0);
                } else {
                    let back = (
                        libc::dup2(saved, number),
                        libc::fcntl(number, libc::F_SETFD, flags),
                        libc::close(saved),
                    );
                    assert_eq!(back, (number, 0, 0));
                }
            }
            let ran = mark.exists();
            let _ = fs::remove_file(&mark);
            (answer, ran)
        };
        let refused = |low: RawFd| {
            let line = format!(
                "SysfsKernel::spawn_holding: the file to hold stands at descriptor {low}, which a started \
                 program's standard streams take: hold it at descriptor 3 or above"
            );
            (Err((io::ErrorKind::InvalidInput, Some(line))), false)
        };
        let missing = || (Err((io::ErrorKind::NotFound, None)), false);
        let rows = [
            (0, "sh"),
            (1, "sh"),
            (2, "sh"),
            (3, "sh"),
            (1, UNHELD),
            (1, absent),
            (3, UNHELD),
            (3, absent),
        ];
        for (direct, entry) in [
            (true, "SysfsKernel::spawn_holding"),
            (false, "SysfsKernel::run_holding"),
        ] {
            assert_eq!(
                rows.map(|(number, program)| asked(direct, number, program)),
                [
                    refused(0),
                    refused(1),
                    refused(2),
                    (Ok(Ok((Some(false), 1))), true),
                    refused(1),
                    refused(1),
                    missing(),
                    missing(),
                ],
                "{entry}: (outside, what the entry returned, and inside what the run of a program that \
                 the start returned gave, at 3 as whether the lines that the program printed of its \
                 descriptor 3 show the close-on-exec flag, which the case's copy at 3 carries, and the \
                 exclusive `flock` lines of the guard's own key among them; whether the program made \
                 its mark), for the lock's file \
                 at descriptors 0, 1, 2 and 3 with `sh`, then at 1 and at 3 with a bare name that no \
                 directory of the tool path holds and with a path at which no file stands"
            );
        }
    });
}

/// A release hands the lock's open file to each of its route batches and
/// to no other run: over a record whose routes take two batches, the fake
/// kernel is handed the inode of `route-step.lock` with each batch's
/// input, and with no address command and no listing.
#[test]
fn a_release_starts_each_route_batch_holding_the_route_step_lock_s_file_and_no_other_run() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    two_route_batches(&binder);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind succeeds");
    let released = binder.release(&[]).map_err(|error| format!("{error:?}"));
    let entry = fs::metadata(fixture.device_locks().join(ROUTE_STEP_LOCK)).map(|entry| entry.ino());
    let holding = binder.kernel.holding.borrow();
    let handed: Vec<(Vec<String>, bool)> = (holding.iter())
        .map(|(input, inode)| {
            let commands = (input.lines()).map(|command| format!("ip {}", command.trim_end()));
            (commands.collect(), entry.as_ref().ok() == Some(inode))
        })
        .collect();
    let batch = |commands: &[&str]| {
        let commands = commands.iter().map(|command| (*command).to_owned());
        (commands.collect::<Vec<_>>(), true)
    };
    assert_eq!(
        (released, handed),
        (
            Ok(()),
            vec![batch(&[FIRST_ROUTE, NUMBERED_ROUTE]), batch(&[LAST_ROUTE])]
        ),
        "(the release's answer, each run that was started holding a file: its commands, and whether the \
         file is the route-step lock's entry)"
    );
}

/// A bind of the ENI takes the route-step lock ahead of its last capture
/// of the interface and holds it through the interface's detach, behind
/// its owner lock and the ENI's device lock, and holds none once it
/// returned. The case reads the fixture's locked entries ahead of the
/// second check's call, so ahead of every read of that capture, at the
/// bind's write that unbinds the ENI from `ena`, and behind the return.
/// At the first of those instants it gives the lock's entry the name
/// [`RENAMED`], as [`watched`] does at a replay's route read, so the file
/// the bind locked ahead of its capture is the one held at the detach.
///
/// The wrong builds this rejects: a lock taken behind the capture's
/// listings, which a route written during those reads can miss; a lock
/// let go ahead of the detach; and a lock let go behind the capture and
/// taken again ahead of the detach, which holds a new entry there and
/// leaves the renamed file free.
#[test]
fn a_bind_holds_the_route_step_lock_from_its_last_capture_of_an_eni_through_its_detach() {
    let fixture = Rc::new(Fixture::new(4096));
    let binder = new_binder(&fixture);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let look = {
        let (fixture, seen) = (Rc::clone(&fixture), Rc::clone(&seen));
        move || seen.borrow_mut().push(locked(&fixture))
    };
    let entry = fixture.device_locks().join(ROUTE_STEP_LOCK);
    let renamed = Rc::new(Cell::new(None));
    let at_the_capture = {
        let (look, renamed) = (look.clone(), Rc::clone(&renamed));
        move || {
            look();
            let named = fs::rename(&entry, entry.with_file_name(RENAMED));
            renamed.set(Some(named.map_err(|error| error.kind())));
        }
    };
    let at_the_capture = replay_control::ahead_of("secondCapture", at_the_capture);
    let at_the_detach = ("ena/unbind", Box::new(look.clone()) as Action);
    binder.kernel.before_write.replace(Some(at_the_detach));
    let bound = bind_eni(&binder, None, &FakeMetadata::new()).map(drop);
    drop(at_the_capture);
    look();
    let [_, ahead_of_the_capture, at_the_detach, none] = taken_last();
    assert_eq!(
        (
            bound.map_err(|error| format!("{error:?}")),
            renamed.take(),
            seen.take()
        ),
        (
            Ok(()),
            Some(Ok(())),
            vec![ahead_of_the_capture, at_the_detach, none]
        ),
        "(the bind's answer, the rename of the lock's entry ahead of the bind's last capture of the ENI, the \
         locked entries ahead of that capture, at the ENI's unbind from ena, where the lock's entry holds \
         its new name, and behind the bind)"
    );
}

/// A bind that cannot take the route-step lock fails its `network` step
/// ahead of its last capture of the ENI: it makes no second read of the
/// ENI's addresses and no driver write, leaves the ENI on `ena` and no
/// record, and its line names the lock and its directory ahead of the
/// error. A directory stands at the lock's entry, in a device lock
/// directory that an acquisition made.
///
/// The wrong build this rejects is a bind that goes on to its capture and
/// its move where the lock's acquisition failed.
#[test]
fn a_bind_that_cannot_take_the_route_step_lock_fails_its_network_step_with_the_eni_unmoved() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    drop(fixture.lock_device(ENI_BDF));
    let entry =
        fs::create_dir(fixture.device_locks().join(ROUTE_STEP_LOCK)).map_err(|error| error.kind());
    let answer = bind_eni(&binder, None, &FakeMetadata::new());
    let runs = binder.kernel.runs.borrow();
    let captures = runs.iter().filter(|run| *run == SHOW_ADDR).count();
    let named = format!(
        "network failed: the route-step lock in {}: {}; device now ",
        fixture.device_locks().display(),
        io::Error::from(io::ErrorKind::PermissionDenied)
    );
    let line = answer.as_ref().map(drop).map_err(ToString::to_string);
    assert_eq!(
        (
            entry,
            line.is_err_and(|line| line.starts_with(&named)),
            captures,
            binder.kernel.writes.borrow().len(),
            fixture.host.driver(ENI_BDF).as_deref(),
            mappings_path(&fixture.state_dir()).exists(),
        ),
        (Ok(()), true, 1, 0, Some("ena"), false),
        "(the directory made at the lock's entry, the bind's line names the network step, the lock and its \
         directory ahead of the refusal, the reads of the ENI's addresses, the driver writes, the ENI's \
         driver, a record left): {answer:?} behind {runs:?}"
    );
}

/// A second descriptor of the one open file that this process holds on
/// `entry`, which shares that file's lock, as the copy does that a child
/// forked from the process holds until its exec. `None` where the process
/// holds another count of descriptors on the entry than one, or where the
/// copy cannot be made.
fn second_descriptor_of(entry: &Path) -> Option<OwnedFd> {
    let file = fs::metadata(entry).ok()?;
    let held: Vec<RawFd> = (fs::read_dir("/proc/self/fd").ok()?.flatten())
        .filter_map(|listed| {
            let number = listed.file_name().to_str()?.parse().ok()?;
            let open = fs::metadata(listed.path()).ok()?;
            (open.dev() == file.dev() && open.ino() == file.ino()).then_some(number)
        })
        .collect();
    let [number] = held[..] else {
        return None;
    };
    // SAFETY: `number` is a descriptor that the bind on this thread holds open on the entry, and that bind
    // stands in the hook that calls this function, so the descriptor stays open for the borrow.
    let borrowed = unsafe { BorrowedFd::borrow_raw(number) };
    borrowed.try_clone_to_owned().ok()
}

/// A bind lets the route-step lock go by an unlock, so its own rollback
/// waits for no copy of the lock's open file that outlives the bind's
/// hold. The case makes such a copy at the bind's unbind of the ENI from
/// `ena`, as a child forked there holds one until its exec, and fails the
/// bind's write to `vfio-pci`: the rollback takes the lock, returns the ENI
/// to `ena` and removes the record, and the bind answers its `bind` step.
///
/// The wrong build this rejects is a bind whose hold only closes its
/// descriptor. There the copy keeps the lock, the rollback's replay waits
/// its 180 seconds for it, and the bind answers `Unrestored` with its
/// record kept.
#[test]
fn a_bind_s_rollback_waits_for_no_copy_of_the_open_file_its_hold_was_taken_on() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let copy = Rc::new(RefCell::new(None));
    let at_the_detach = {
        let entry = fixture.device_locks().join(ROUTE_STEP_LOCK);
        let copy = Rc::clone(&copy);
        move || *copy.borrow_mut() = second_descriptor_of(&entry)
    };
    let armed = ("ena/unbind", Box::new(at_the_detach) as Action);
    binder.kernel.before_write.replace(Some(armed));
    binder.kernel.fail.replace(Some("vfio-pci/bind"));
    let answer = bind_eni(&binder, None, &FakeMetadata::new());
    let failed_at_its_bind = matches!(answer, Err(BindError::Step { step: "bind", .. }));
    assert_eq!(
        (
            copy.borrow().is_some(),
            failed_at_its_bind,
            fixture.host.driver(ENI_BDF).as_deref(),
            mappings_path(&fixture.state_dir()).exists(),
        ),
        (true, true, Some("ena"), false),
        "(premise: a copy of the lock's open file made at the ENI's unbind, the bind fails at its bind \
         step, the ENI's driver behind the rollback, a record left): {answer:?}"
    );
}

/// How long each tracer of [`withheld`] lives, and so how long it keeps
/// its program's exit from the program's parent.
const WITHHELD: Duration = Duration::from_secs(30);
/// The case's threshold on the whole bind whose second check refuses
/// ahead of its listings' finish while the exit of each of its four `ip`
/// programs is withheld. The four are this case's kernel's
/// ([`Withholding`]), which starts a program for each listing of the
/// check. The system kernel has started three by then, the first run of the
/// IPv6 program, the first run of the program of the links and the IPv4
/// rules and the address listing, and none for the IPv4 program,
/// which takes one command a process and starts at its finish. The tool
/// runner awaits each killed program for up to its cleanup bound of 5
/// seconds, 20 seconds for the four where the system kernel's three take
/// 15, and the tracers withhold the exits for [`WITHHELD`]: the threshold
/// stands above the first and below the second.
const INSIDE: Duration = Duration::from_secs(25);
/// The bound of the case's wait for a program's end once its tracer has
/// ended. The kernel hands a killed tracee's exit to its parent as the
/// tracer ends, so the wait ends at once where the program was killed.
const HANDED: Duration = Duration::from_secs(5);

/// Starts a program that waits on its input, as a listing program does
/// ahead of its feed, and a tracer of it in another process, which ends by
/// itself behind [`WITHHELD`]. The kernel shows a killed tracee's exit to
/// its tracer alone until the tracer lets go, so behind a kill the
/// program's parent finds a running child at the program's PID for as long
/// as the tracer lives: the program stands in for one that does not exit
/// on its kill, and the tracer's own end bounds what a wait for it costs.
///
/// The program names the case's own process as a tracer it admits. Yama
/// then admits that process and its descendants, the tracer among them,
/// which its restricted scope asks of a tracee that no ancestor traces. A
/// kernel without that module refuses the option and applies no
/// restriction of Yama's, so the call's answer is not read.
///
/// # Errors
///
/// The program's spawn error, and the tracer's, which carries the error of
/// an attach that the host refused; each names its program.
///
/// # Panics
///
/// Outside a one-case child, and where `SIGCHLD` reads ignored or set with
/// `SA_NOCLDWAIT` ([`assert_exited_children_wait`]).
fn withheld() -> io::Result<(Child, Child)> {
    crate::exact_child::child_only();
    // The case signals each helper through its `Child`, by PID. This is one read of the `SIGCHLD`
    // disposition: while it stands, an exited helper keeps its PID until this process waits for it.
    assert_exited_children_wait();
    let named = |program: &str, error: io::Error| {
        io::Error::new(error.kind(), format!("start {program}: {error}"))
    };
    let admitted = libc::c_ulong::from(std::process::id());
    let mut program = Command::new("cat");
    program
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: the closure runs in the forked child ahead of its exec and makes one `prctl` call, which is
    // async-signal-safe and touches no memory. The C library's wrapper reads four operands behind the
    // option, each an `unsigned long` taken by value: the PID of the admitted tracer, which the option
    // reads, and three zeroes.
    unsafe {
        program.pre_exec(move || {
            let unused: libc::c_ulong = 0;
            libc::prctl(libc::PR_SET_PTRACER, admitted, unused, unused, unused);
            Ok(())
        });
    }
    let mut program = program.spawn().map_err(|error| named("cat", error))?;
    let traced = libc::pid_t::try_from(program.id()).expect("a PID");
    let mut tracer = Command::new("sleep");
    tracer
        .arg(WITHHELD.as_secs().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: the closure runs in the forked child ahead of its exec and makes one `ptrace` call, which is
    // async-signal-safe and allocates nothing. `PTRACE_SEIZE` takes the PID by value and reads a null
    // `addr` and a null `data` as no option. `last_os_error` reads `errno` and builds its value on the
    // stack.
    unsafe {
        tracer.pre_exec(move || {
            let none = std::ptr::null_mut::<libc::c_void>();
            match libc::ptrace(libc::PTRACE_SEIZE, traced, none, none) {
                -1 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            }
        });
    }
    match tracer.spawn() {
        Ok(tracer) => Ok((program, tracer)),
        Err(error) => {
            // The program waits on its input and no tracer holds it: it ends here.
            let _killed = program.kill();
            let _reaped = program.wait();
            Err(named("the tracer, `sleep`, with its attach", error))
        }
    }
}

/// Whether the kernel shows `pid` as ended, a zombie, and reports no exit
/// of it to this process: a wait by PID that neither blocks nor reaps
/// finds a running child there, as it does while a tracer in another
/// process holds a killed program's exit.
fn exit_withheld(pid: u32) -> bool {
    let ended = fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit_once(") ")
            .is_some_and(|(_, state)| state.starts_with('Z'))
    });
    // SAFETY: `info` is a zeroed `siginfo_t` that outlives the call, which writes to it alone; `WNOWAIT`
    // leaves a status for a later wait, and `si_pid` reads the member `waitid` fills, which stays zero
    // where the call reports no child's exit.
    let unreported = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        libc::waitid(libc::P_PID, libc::id_t::from(pid), &raw mut info, flags) == 0
            && info.si_pid() == 0
    };
    ended && unreported
}

/// How the program at `pid` ended, as this process reads it in a wait by
/// PID that reaps it: the signal that ended it, or `None` for an exit. The
/// wait's error number otherwise, `ECHILD` where the program was reaped
/// before, and `None` where the program has not ended by `until`.
fn end_of(pid: u32, until: Instant) -> Result<Option<libc::c_int>, Option<i32>> {
    let pid = libc::pid_t::try_from(pid).expect("a PID");
    let mut status = 0;
    loop {
        // SAFETY: `status` is storage for one `c_int` that outlives the call, which writes to it alone.
        match unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) } {
            0 if Instant::now() < until => thread::sleep(Duration::from_millis(1)),
            0 => return Err(None),
            waited if waited == pid => {
                return Ok(libc::WIFSIGNALED(status).then(|| libc::WTERMSIG(status)));
            }
            _ => return Err(io::Error::last_os_error().raw_os_error()),
        }
    }
}

/// A kernel that starts each program through the fixture's fake kernel and
/// hands that kernel each call of a method the trait requires, and that,
/// once `live` is set, starts each listing run as a [`withheld`] program
/// under the binder's tool runner, a listing run of it, as the system
/// kernel starts one. It forwards none of the provided methods that the
/// fake kernel has bodies of its own for: `run` reaches the fake's through
/// `start`, and the case's bind calls neither `run_within` nor
/// `run_holding`.
///
/// NOT KEPT for two of the three binders that run over this kernel. The
/// bind of
/// `a_check_refused_ahead_of_its_listings_finish_frees_the_route_step_lock_inside_the_cleanup_bound`
/// calls neither method, as that sentence says. The release of
/// `a_release_returns_the_provided_run_holding_s_refusal_ahead_of_any_lookup_of_the_device`
/// and the rollback of the bind of
/// `a_bind_whose_rollback_meets_the_provided_run_holding_s_refusal_names_the_method_in_its_line`
/// each replay a route and so call `run_holding` over this kernel, where
/// they reach the body that the trait provides and its refusal, which
/// those two cases ask for. Of the methods that the trait requires,
/// `start_settled_listing` is not handed to the fake kernel: it has this
/// kernel's own body, below.
struct Withholding {
    fake: FakeKernel,
    live: Rc<Cell<bool>>,
    /// The PID of each live program with its tracer, in the order of their
    /// starts.
    programs: RefCell<Vec<(u32, Child)>>,
}

impl Kernel for Withholding {
    fn write(&self, path: &Path, value: &str) -> io::Result<()> {
        self.fake.write(path, value)
    }

    fn start<'k>(&'k self, program: &str, args: &[&str]) -> io::Result<Box<dyn Started + 'k>> {
        self.fake.start(program, args)
    }

    /// # Panics
    ///
    /// Where the program or its tracer does not start, a refused attach
    /// among the causes: the case's premise needs both.
    fn start_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        stdout: Option<usize>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        if !self.live.get() {
            return self.fake.start_listing(program, args, stdout);
        }
        let (program, tracer) = withheld().unwrap_or_else(|error| {
            panic!(
                "premise: a listing program and its tracer in another process start: {error}; where the \
                 error is the attach's, the host's ptrace scope (`/proc/sys/kernel/yama/ptrace_scope`) \
                 must admit an attach by a descendant of a process that the tracee named"
            )
        });
        self.programs.borrow_mut().push((program.id(), tracer));
        Ok(Box::new(Running::new(program).listing()))
    }

    /// A settled listing run is this kernel's listing run, held to
    /// `census`. The fake answers
    /// a listing from its one scripted table, which nothing writes between
    /// two answers, so its one answer is whole; and a withheld program is
    /// dropped ahead of its feed as the first run of the system kernel's
    /// settled listing run of the IPv6 program is, and that of its
    /// program of the links and the IPv4 rules, a listing run that no
    /// further run has followed. For the IPv4 program, which takes one
    /// command a process, the system kernel has started no process ahead
    /// of the finish and drops none: the program this kernel starts for
    /// that listing is a stricter stand-in, one program more whose reap a
    /// refused check awaits.
    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        Ok(one_answer(self.start_listing(program, args, None)?, census))
    }

    fn solicit(&self, netdev: &str, hop: Ipv4Addr) -> io::Result<()> {
        self.fake.solicit(netdev, hop)
    }

    fn settle(&self, interval: Duration) {
        self.fake.settle(interval);
    }

    fn now(&self) -> Instant {
        self.fake.now()
    }

    fn open_group(&self, path: &Path) -> io::Result<fs::File> {
        self.fake.open_group(path)
    }

    fn group_status(&self, group: &fs::File) -> io::Result<u32> {
        self.fake.group_status(group)
    }

    fn open_device(&self, node: &Path, claim: bool) -> io::Result<fs::File> {
        self.fake.open_device(node, claim)
    }

    fn device_geometry(&self, device: &fs::File) -> io::Result<(u32, u64)> {
        self.fake.device_geometry(device)
    }

    fn block_size(&self, device: &fs::File) -> io::Result<u32> {
        self.fake.block_size(device)
    }

    fn set_block_size(&self, device: &fs::File, size: u32) -> io::Result<()> {
        self.fake.set_block_size(device, size)
    }

    fn sync_device(&self, device: &fs::File) -> io::Result<()> {
        self.fake.sync_device(device)
    }
}

/// A bind whose second check of the ENI refuses ahead of its listings'
/// finish awaits each of that check's four `ip` programs for up to the tool
/// runner's cleanup bound and then returns, also where no program's
/// exit comes, and holds no lock behind its return. That check runs under the host's
/// route-step lock: a bind that waited for a killed program's exit with no
/// bound would keep the lock from every other owner's bind of an ENI and
/// from every release that restores one.
///
/// The case binds the fixture's ENI over a kernel whose listing programs
/// are live from the second check on, each under the binder's tool runner
/// with its exit withheld by a tracer ([`withheld`]). Ahead of that check
/// it reads the fixture's locked entries and links a master at the ENI's
/// device, so the check refuses with `master` ahead of its feed and leaves
/// the four programs to their drops. The system kernel leaves three there,
/// since it starts the IPv4 program's processes at that program's finish:
/// the case's kernel starts a program for that listing as well and so
/// holds the bind to one awaited program more. It judges the bind's answer, the three
/// locks held ahead of the check, the whole bind's time against
/// [`INSIDE`], the locked entries behind the return and how each program
/// ended, on `SIGKILL`, which it reads once that program's tracer has let
/// go.
/// Behind that judgment it holds its premise: at the bind's return each
/// program had ended and its exit was still withheld. The premise is read
/// at the bind's return, ahead of the tracers' end, and judged last,
/// because a bind that waited the tracers out has reaped the four
/// programs by its return, and its failure is the judgment's, on its
/// time. The case ends and reaps each tracer and then each program, and a
/// tracer it does not reach ends behind [`WITHHELD`].
///
/// The wrong build this rejects is a drop of a listing run that waits for
/// its killed program's exit with no bound: there the bind returns only
/// once the tracers have ended, behind [`WITHHELD`], and the judgment
/// fails on [`INSIDE`] with the bind's time in its line.
///
/// The case runs in a process of its own, as each case does that starts a
/// program: a forked child holds every descriptor of its parent until its
/// exec.
#[test]
fn a_check_refused_ahead_of_its_listings_finish_frees_the_route_step_lock_inside_the_cleanup_bound()
{
    let id = "bind::route_step_lock_tests::\
              a_check_refused_ahead_of_its_listings_finish_frees_the_route_step_lock_inside_the_\
              cleanup_bound";
    exact_child::run(id, ALONE, || {
        let fixture = Rc::new(Fixture::new(4096));
        let live = Rc::new(Cell::new(false));
        let binder = Binder {
            host: fixture.host.clone(),
            kernel: Withholding {
                fake: FakeKernel::new(&fixture.host),
                live: Rc::clone(&live),
                programs: RefCell::default(),
            },
            state_dir: fixture.state_dir(),
        };
        let held = Rc::new(Cell::new(None));
        let at_the_check = {
            let (fixture, held) = (Rc::clone(&fixture), Rc::clone(&held));
            move || {
                held.set(Some(locked(&fixture)));
                let net = fixture.host.sys.join("class/net");
                symlink(net.join("ens5"), net.join("ens6/master"))
                    .expect("premise: a master is linked at the ENI's device");
                live.set(true);
            }
        };
        let at_the_check = replay_control::ahead_of("secondCapture", at_the_check);
        let started = Instant::now();
        let answer = bind_eni(&binder, None, &FakeMetadata::new());
        let took = started.elapsed();
        drop(at_the_check);
        let behind = locked(&fixture);
        let mut programs = binder.kernel.programs.take();
        let withheld: Vec<bool> = (programs.iter())
            .map(|(pid, _)| exit_withheld(*pid))
            .collect();
        let ends: Vec<_> = (programs.iter_mut())
            .map(|(pid, tracer)| {
                let _killed = tracer.kill();
                let _reaped = tracer.wait();
                end_of(*pid, Instant::now() + HANDED)
            })
            .collect();
        let [_, ahead_of_the_check, _, none] = taken_last();
        let killed: Result<_, Option<i32>> = Ok(Some(libc::SIGKILL));
        assert_eq!(
            (
                answer.map(drop).map_err(|error| format!("{error:?}")),
                held.take(),
                took < INSIDE,
                behind,
                ends,
            ),
            (
                Err("Eni(Unverifiable(\"master\"))".to_owned()),
                Some(ahead_of_the_check),
                true,
                none,
                vec![killed, killed, killed, killed],
            ),
            "(the bind's answer, the locked entries ahead of its second check of the ENI, the bind returned \
             inside {INSIDE:?}, the locked entries behind the bind, how each of the check's four programs \
             ended once its tracer had let go): the bind returned {took:?} in"
        );
        assert_eq!(
            withheld,
            [true, true, true, true],
            "premise: at the bind's return each of the check's four programs had ended and its exit was \
             still withheld from this process"
        );
    });
}

/// The bind runbook, from the crate's directory.
const RUNBOOK: &str = "../../docs/runbooks/failover/RB-bind-volume.md";

/// Step 3 of the bind runbook routes a bind that could not take the
/// route-step lock by two texts of the tool, and quotes each once: the
/// line the tool prints for the refusal, with `<directory>`, `<error>` and
/// `<state>` for the lock's directory, the acquisition's error and the
/// device's state, and the error of a wait that reached its bound. The
/// case takes that error from a wait under a short bound and puts the
/// bound a bind and a replay wait under in the short one's place.
///
/// The wrong change this rejects is a wording of the refusal or of the
/// wait's error, or a bound of the wait, that changes in the tool while
/// the runbook's item keeps the old text, which an operator then finds
/// under no line of the terminal.
#[test]
fn the_bind_runbook_routes_the_route_step_lock_s_refusal_as_the_tool_prints_it() {
    let fixture = Fixture::new(4096);
    drop(fixture.lock_device(ENI_BDF));
    let locks = fixture.device_locks();
    let held = RouteStepLock::acquire(&locks).map_err(|error| error.kind());
    let outlasted = RouteStepLock::acquire_within(&locks, SHORT).map(drop);
    let wait = outlasted
        .as_ref()
        .map_or_else(ToString::to_string, |()| String::new());
    let wait = wait.replace(&format!("{SHORT:?}"), &format!("{ROUTE_STEP_WAIT:?}"));
    let state = DeviceState {
        bdf: ENI_BDF.to_owned(),
        driver: None,
        driver_override: None,
    };
    let refusal = BindError::Step {
        step: "network",
        error: Some(RouteStepRefusal::error(
            Path::new("<directory>"),
            io::Error::other("<error>"),
        )),
        state: state.clone(),
    };
    let line = format!("kestrike-bind: {refusal}").replace(&format!("{state:?}"), "<state>");
    let runbook = Path::new(env!("CARGO_MANIFEST_DIR")).join(RUNBOOK);
    let text = fs::read_to_string(&runbook)
        .unwrap_or_else(|error| panic!("{}: {error}", runbook.display()));
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let quotes = [format!("`{line}`"), format!("`{wait}`")];
    assert_eq!(
        (
            held.map(drop),
            outlasted.map_err(|error| error.kind()),
            quotes
                .each_ref()
                .map(|quote| words.matches(quote.as_str()).count())
        ),
        (Ok(()), Err(io::ErrorKind::TimedOut), [1, 1]),
        "(premise: the lock taken, premise: a wait for it under a short bound runs out, the times {RUNBOOK} \
         quotes each of {quotes:?})"
    );
}
