use std::ffi::{CStr, OsString};
use std::fs::{self, File, TryLockError};
use std::io::{self, Read as _};
use std::os::fd::{AsRawFd as _, BorrowedFd, FromRawFd as _, IntoRawFd as _, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rustix::io::{FdFlags, fcntl_dupfd_cloexec, fcntl_setfd};
use rustix::process::{
    DumpableBehavior, parent_process_death_signal, set_dumpable_behavior,
    set_parent_process_death_signal,
};

use super::{
    ACK, ANSWER_MS, Arranged, FLOOR, GO, GROUPED, HANDED, HANDLED, Held, Info, PASSED, Queued,
    REPORT, Record, SPARE, Sender, TAKEN, UNHANDED, UNREQUESTED, UNSIGNALLED, WATCHED, Word, ZERO,
    acknowledge, answer, answered, arranged, exempt, followed, handed, hung_up, look, named_by,
    own_child, pair, polled, queued, received, record, said, sent, signalled, stands, told, turned,
    unwaited,
};
use crate::chaos_harness::Stopper;
use crate::chaos_harness::tests::{STARTED, UNHANDLED, UNWATCHED, alone};
use crate::fixtures::tests::script;
use crate::json::Integer;
use crate::paths::tests::Scratch;
use crate::process::{Interrupt, pidfd};
use crate::process_support::{Pinned, marker};
use crate::restart::bounded::bounded_started;
use crate::restart::{Start, case_id, passed, rerun, rerun_failed, started_again, started_alone};
use crate::rust_tokens::{self, Bracket, Kind};
use crate::stand_in::waitable;

const START: &str = "KESTRIKE_TOOLS_WATCHER_ROLE";
const BENCH: &str = "KESTRIKE_TOOLS_WATCHER_BENCH";
const TOKEN: &str = "KESTRIKE_TOOLS_WATCHER_TOKEN";
const CAPABLE: &str = "KESTRIKE_TOOLS_WATCHER_CAPABLE";

/// `held` names two live processes of one group: the sleeping stand-in and its looping child,
/// in that order. `descriptors` lists the targets of the stand-in's descriptors. The loop
/// requests 2,400 sleeps of 0.05 seconds, and the stand-in requests one 120-second sleep. Both
/// exceed the observation window.
const HOLDS: &str = r#"#!/bin/sh
(i=0; while [ "$i" -lt 2400 ]; do /usr/bin/sleep 0.05; i=$((i+1)); done) &
for d in /proc/$$/fd/*; do /usr/bin/readlink "$d"; done > "$PWD/descriptors"
echo "$$ $!" > "$PWD/held.new" && /usr/bin/mv "$PWD/held.new" "$PWD/held"
exec /usr/bin/sleep 120
"#;

/// `left` names the looping child of a stand-in that has exited.
const LEAVES: &str = r#"#!/bin/sh
(i=0; while [ "$i" -lt 2400 ]; do /usr/bin/sleep 0.05; i=$((i+1)); done) &
echo "$!" > "$PWD/left"
"#;

const LIMIT: Duration = Duration::from_secs(60);
const BOUND: Duration = Duration::from_secs(10);
/// A start through `fork` copies the page tables of the test process, which beside the library's
/// other cases can take minutes once that process has grown to many gigabytes. It then returns once
/// every copy of the child's end of its close-on-exec socket pair has closed, and a child that
/// another thread forks while that end is open holds a copy until it runs its program or ends. The
/// wait for a start runs far past both.
const FORK_WAIT: Duration = Duration::from_secs(600);

const UNHELD: &str = "the case holds its role unreaped";
const UNWAITED: &str = "left no status to wait for";

const ALL: Arranged = Arranged {
    withheld: true,
    handled: true,
    watched: true,
    grouped: true,
    #[cfg(target_env = "gnu")]
    fixed: true,
};

fn ran(bench: &Path, name: &str) -> bool {
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::new(&interrupt, &Integer::from(3600_u64));
    let argv = [bench.join(name).into_os_string(), OsString::from("sweep")];
    let environ = vec![(OsString::from(TOKEN), bench.as_os_str().to_owned())];
    let (out, err) = (
        bench.join(format!("{name}.out")),
        bench.join(format!("{name}.err")),
    );
    matches!(stopper.run(&argv, &environ, bench, &out, &err), Ok(Some(0)))
}

/// The empty `pre_exec` hook forces the standard library to use `fork`, so the child runs the
/// fork handlers. The sleeper requests an hour, past [`FORK_WAIT`] and every bound that follows a
/// start, so it cannot sleep its time out while the return of its start is held; a sleeper that
/// has ended was ended.
fn sleeper() -> Command {
    let mut sleeper = Command::new("/usr/bin/sleep");
    sleeper
        .arg("3600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: the hook calls nothing.
    unsafe {
        sleeper.pre_exec(|| Ok(()));
    }
    sleeper
}

fn plain(bench: &Path) {
    let mut sleeper = sleeper();
    sleeper.env(TOKEN, bench);
    // The hook runs after the fork handler and clears the parent-death signal that the handler
    // set. The sleeper inherits the role's process group, so a group signal through the
    // sleeper's descriptor has an empty target. The abort case observes the sleeper's
    // termination.
    // SAFETY: the hook runs between `fork` and `exec` and makes one `prctl` system call.
    unsafe {
        sleeper.pre_exec(|| Ok(set_parent_process_death_signal(None)?));
    }
    let id = sleeper.spawn().expect("the plain sleeper starts").id();
    fs::write(bench.join("plain"), format!("{id}\n")).expect("the role writes the id");
}

fn aborts(bench: &Path) -> ! {
    assert_eq!(arranged(), ALL);
    let kept = [&REPORT, &SPARE].map(|kept| kept.load(Ordering::SeqCst));
    assert!(
        kept.iter().all(|&kept| kept >= FLOOR),
        "the role keeps the record socket on a standard stream's number: {kept:?}"
    );
    plain(bench);
    assert!(ran(bench, "leaves"), "the stand-in that exits ran");
    let held = bench.to_owned();
    std::thread::spawn(move || ran(&held, "holds"));
    let mut rest = Vec::new();
    let _an_error_ends_the_wait_too = io::stdin().read_to_end(&mut rest);
    // Clearing dumpability suppresses both core-file creation and core-handler invocation on
    // `SIGABRT`.
    set_dumpable_behavior(DumpableBehavior::NotDumpable).expect("the role turns its core dump off");
    std::process::abort()
}

fn ids(bench: &Path, name: &str) -> Vec<libc::pid_t> {
    let line = marker(&bench.join(name)).expect("the stand-in's marker reads");
    let line = String::from_utf8(line).expect("a marker is text");
    assert!(line.ends_with('\n'), "{name} holds a whole line: {line:?}");
    let parsed = |id: &str| id.parse().expect("a process id");
    line.split_whitespace().map(parsed).collect()
}

fn shown(output: &Output) -> String {
    format!(
        "{}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn settled(child: Child, input: Option<ChildStdin>) -> Output {
    drop(input);
    bounded_started(child, LIMIT)
}

/// `ended_carriers` sends SIGKILL to each process that `Pinned::carrying` pins by the bench's
/// token and counts each pinned carrier, regardless of whether the SIGKILL attempt succeeds.
fn ended_carriers(bench: &Path) -> usize {
    let token = [TOKEN.as_bytes(), b"=", bench.as_os_str().as_bytes()].concat();
    let carries = |id: &libc::pid_t| {
        fs::read(format!("/proc/{id}/environ"))
            .is_ok_and(|environ| environ.split(|&byte| byte == 0).any(|entry| entry == token))
    };
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<libc::pid_t>().ok())
        .filter(carries)
        .filter_map(|id| Pinned::carrying(id, TOKEN, bench.as_os_str()).ok())
        .fold(0, |found, carrier| {
            let _a_reaped_carrier_takes_none = carrier.signal(libc::SIGKILL);
            carrier.released();
            found + 1
        })
}

const SWEEPS: usize = 50;

/// A second sweep can find a carrier forked during the first scan of `/proc`, so `cleared`
/// requires two sweeps in a row that find none, within [`SWEEPS`] sweeps.
fn cleared(mut sweep: impl FnMut() -> usize) -> bool {
    let mut empty = 0;
    for _ in 0..SWEEPS {
        empty = if sweep() == 0 { empty + 1 } else { 0 };
        if empty == 2 {
            return true;
        }
    }
    false
}

#[test]
fn a_sweep_ends_behind_two_empty_sweeps_in_a_row() {
    let mut found = [0, 3, 0, 1, 0, 0, 7].into_iter();
    assert!(cleared(|| found.next().expect("the sweep ended")));
    assert_eq!(found.next(), Some(7), "the sweeps that ran");
    let mut sweeps = 0;
    let alternating = cleared(|| {
        sweeps += 1;
        sweeps % 2
    });
    assert!(!alternating, "a process showed in every second sweep");
    assert_eq!(sweeps, SWEEPS);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    Abort,
    GroupKill,
}

fn leaves_nothing(name: &str, ending: Ending, streams_closed: bool) {
    if started_again(START).is_some() {
        let bench = PathBuf::from(std::env::var_os(BENCH).expect("the role is given its bench"));
        aborts(&bench);
    }
    ended_role_leaves_nothing(name, ending, streams_closed);
}

fn ended_role_leaves_nothing(name: &str, ending: Ending, streams_closed: bool) {
    if let Err(reaped) = waitable() {
        panic!("{UNHELD}: {reaped}");
    }
    let bench = Scratch::new("watcher");
    let body = || role_leaves_nothing(&bench.0, name, ending, streams_closed);
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(body));
    let cleared = cleared(|| ended_carriers(&bench.0));
    if let Err(failure) = outcome {
        std::panic::resume_unwind(failure);
    }
    assert!(
        cleared,
        "a process that carries the bench's token showed through {SWEEPS} sweeps"
    );
}

fn role_leaves_nothing(bench: &Path, name: &str, ending: Ending, streams_closed: bool) {
    script(&bench.join("holds"), HOLDS);
    script(&bench.join("leaves"), LEAVES);
    let path = bench.join("pre-push.lock");
    let lock = File::create_new(&path).expect("the lock file is made");
    lock.try_lock().expect("the case takes its lock");
    let descriptor = lock.as_raw_fd();
    let (mut role, start) = role(name, bench);
    role.process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: the hook makes `fcntl` system calls on descriptors that stay open in the child,
    // and `fcntl` is async-signal-safe after `fork`.
    unsafe {
        role.pre_exec(move || {
            fcntl_setfd(BorrowedFd::borrow_raw(descriptor), FdFlags::empty())?;
            for stream in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
                if streams_closed {
                    fcntl_setfd(BorrowedFd::borrow_raw(stream), FdFlags::CLOEXEC)?;
                }
            }
            Ok(())
        });
    }
    let mut child = role.spawn().expect("the role starts");
    drop(lock);
    let input = child.stdin.take();
    let running = Pinned::child(&child);
    let cutoff = Instant::now() + LIMIT;
    while !bench.join("held").exists() {
        if running.ended() || Instant::now() >= cutoff {
            drop(running);
            let output = settled(child, input);
            panic!("the role's stand-ins did not start: {}", shown(&output));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let held = ["held", "left", "plain"]
        .map(|name| ids(bench, name))
        .concat();
    assert_eq!(held.len(), 4, "{held:?}");
    let pin = |&id: &libc::pid_t| {
        Pinned::carrying(id, TOKEN, bench.as_os_str())
            .unwrap_or_else(|error| panic!("the process {id} of {held:?}: {error}"))
    };
    let pinned: Vec<Pinned> = held.iter().map(pin).collect();
    let again = File::open(&path).expect("the lock file opens");
    assert!(
        matches!(again.try_lock(), Err(TryLockError::WouldBlock)),
        "the running role holds the lock it was started with"
    );

    let expected = match ending {
        Ending::Abort => libc::SIGABRT,
        Ending::GroupKill => {
            signalled(&running, libc::SIGKILL, libc::PIDFD_SIGNAL_PROCESS_GROUP)
                .expect("the role's group takes the signal through the role's descriptor");
            libc::SIGKILL
        }
    };
    running.released();
    let output = settled(child, input);
    assert_eq!(output.status.signal(), Some(expected), "{}", shown(&output));
    start.expect_taken();
    let reaped = Instant::now();
    let free = || again.try_lock().is_ok();
    while !(pinned.iter().all(Pinned::ended) && free()) && reaped.elapsed() < BOUND {
        std::thread::sleep(Duration::from_millis(5));
    }
    let names = [
        "the stand-in that slept",
        "its looping child",
        "the looping child of the stand-in that exited",
        "the sleeper in the role's group",
    ];
    for (process, name) in pinned.iter().zip(names) {
        assert!(
            process.ended(),
            "{name} ran on {BOUND:?} past the role's end"
        );
    }
    assert!(free(), "the lock stayed held {BOUND:?} past the role's end");

    let listed = marker(&bench.join("descriptors")).expect("the stand-in's listing reads");
    let listed = String::from_utf8(listed).expect("a listing is text");
    let lists = |target: &Path| listed.lines().any(|line| Path::new(line) == target);
    assert!(
        lists(&bench.join("holds.err")),
        "the stand-in listed its descriptors: {listed}"
    );
    assert!(
        !lists(&path),
        "the stand-in held a descriptor of the lock: {listed}"
    );
}

#[test]
fn an_aborted_process_leaves_no_stand_in_running_and_no_holder_of_the_lock_it_started_with() {
    const NAME: &str =
        "an_aborted_process_leaves_no_stand_in_running_and_no_holder_of_the_lock_it_started_with";
    leaves_nothing(NAME, Ending::Abort, false);
}

#[test]
fn a_process_whose_group_is_killed_leaves_no_stand_in_running() {
    const NAME: &str = "a_process_whose_group_is_killed_leaves_no_stand_in_running";
    leaves_nothing(NAME, Ending::GroupKill, false);
}

#[test]
fn a_process_started_with_two_standard_streams_closed_leaves_no_stand_in_running() {
    const NAME: &str =
        "a_process_started_with_two_standard_streams_closed_leaves_no_stand_in_running";
    leaves_nothing(NAME, Ending::Abort, true);
}

struct Owned {
    id: libc::pid_t,
    pin: OwnedFd,
    reaped: bool,
}

impl Owned {
    fn forked(id: libc::pid_t) -> Self {
        let Some(pin) = own_child(id) else {
            panic!("the forked child {id} {UNWAITED}: no descriptor of an unreaped child opens");
        };
        Self {
            id,
            pin,
            reaped: false,
        }
    }

    fn started(child: Child) -> Self {
        Self::forked(libc::pid_t::try_from(child.id()).expect("an id fits"))
    }

    fn status(&mut self) -> Option<libc::c_int> {
        let mut status = 0;
        loop {
            // SAFETY: `status` remains writable until `waitpid` returns.
            match unsafe { libc::waitpid(self.id, &raw mut status, libc::WNOHANG) } {
                0 => return None,
                reaped if reaped == self.id => {
                    self.reaped = true;
                    return Some(status);
                }
                _ => {
                    let error = io::Error::last_os_error();
                    if error.kind() != io::ErrorKind::Interrupted {
                        self.reaped = true;
                        panic!("the forked child {} {UNWAITED}: {error}", self.id);
                    }
                }
            }
        }
    }

    fn within(self, bound: Duration, name: &str) -> libc::c_int {
        self.until(Instant::now(), bound, name)
    }

    fn until(mut self, begun: Instant, bound: Duration, name: &str) -> libc::c_int {
        loop {
            if let Some(status) = self.status() {
                return status;
            }
            if begun.elapsed() >= bound {
                panic!("{name} ran on {bound:?}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn ended(self, name: &str) -> ExitStatus {
        ExitStatus::from_raw(self.within(BOUND, name))
    }

    fn sleeps(&self) -> bool {
        fs::read_to_string(format!("/proc/{}/stat", self.id))
            .is_ok_and(|stat| stat.contains(" (sleep) S "))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        if self.reaped {
            return;
        }
        let sent = signalled(&self.pin, libc::SIGKILL, 0).is_ok();
        if !sent || readable_within(&self.pin, ANSWER_MS) {
            let mut status = 0;
            // SAFETY: `status` remains writable until `waitpid` returns.
            unsafe { libc::waitpid(self.id, &raw mut status, libc::WNOHANG) };
        }
    }
}

fn exit_of(child: libc::pid_t) -> Option<libc::c_int> {
    exit_within(child, BOUND)
}

fn exit_within(child: libc::pid_t, bound: Duration) -> Option<libc::c_int> {
    let status = Owned::forked(child).within(bound, "the forked child");
    libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status))
}

fn forked(body: impl FnOnce() -> libc::c_int) -> libc::pid_t {
    // SAFETY: If the parent is multithreaded at `fork`, `body` must use only async-signal-safe
    // operations in the child. The child calls `_exit` if `body` returns.
    let child = unsafe { libc::fork() };
    if child == 0 {
        let status = body();
        // SAFETY: `_exit` is async-signal-safe after `fork`.
        unsafe { libc::_exit(status) };
    }
    assert!(child > 0, "the case forks: {}", io::Error::last_os_error());
    child
}

fn thread_end_ends_its_sleeper() {
    thread_end_ends_a_sleeper_started_within(BOUND);
}

/// The case takes the sleeper from its forking thread within `wait` and then sees it sleep within
/// `wait` again, both while that thread runs. The kill it asserts stands behind the thread's end
/// and keeps [`BOUND`].
fn thread_end_ends_a_sleeper_started_within(wait: Duration) {
    let (started, taken) = mpsc::channel();
    let (release, held) = mpsc::channel::<()>();
    let forking = std::thread::spawn(move || {
        let sleeper = sleeper().spawn().expect("the sleeper starts");
        started
            .send(Owned::started(sleeper))
            .expect("the case takes the sleeper");
        let _the_case_dropped_its_end = held.recv();
    });
    let sleeper = taken.recv_timeout(wait).expect("the sleeper started");
    let begun = Instant::now();
    while !sleeper.sleeps() {
        assert!(
            begun.elapsed() < wait,
            "the sleeper did not sleep while the thread that forked it ran"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(release);
    forking.join().expect("the forking thread ends");
    let status = sleeper.ended("the sleeper of an ended thread");
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
}

#[test]
fn a_forked_child_gets_sigkill_when_the_thread_that_forked_it_ends() {
    thread_end_ends_a_sleeper_started_within(FORK_WAIT);
}

#[test]
fn a_child_started_inside_exempt_outlives_the_thread_that_forked_it() {
    let forking = std::thread::spawn(|| {
        let spared = exempt(|| sleeper().spawn()).expect("the exempt sleeper starts");
        let spared = Owned::started(spared);
        let covered = sleeper().spawn().expect("the covered sleeper starts");
        (spared, Owned::started(covered))
    });
    let (mut spared, covered) = forking.join().expect("the forking thread ends");
    let status = covered.ended("the covered sleeper of an ended thread");
    let begun = Instant::now();
    let outlived = loop {
        match spared.status() {
            None if spared.sleeps() => break Ok(()),
            None if begun.elapsed() < BOUND => std::thread::sleep(Duration::from_millis(5)),
            None => break Err(format!("did not sleep in {BOUND:?}")),
            Some(status) => {
                let status = ExitStatus::from_raw(status);
                break Err(format!("ended with that thread: {status}"));
            }
        }
    };
    drop(spared);
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    if let Err(read) = outlived {
        panic!("the exempt sleeper of an ended thread {read}");
    }
}

fn death_signal() -> libc::c_int {
    match parent_process_death_signal() {
        Ok(Some(signal)) => signal.as_raw(),
        Ok(None) => 0,
        Err(_) => 255,
    }
}

#[test]
fn exempt_covers_the_calling_thread_alone_and_ends_with_its_call() {
    let requested = || exit_of(forked(death_signal));
    let (entered, inside) = mpsc::channel();
    let (release, held) = mpsc::channel::<()>();
    let other = std::thread::spawn(move || {
        exempt(|| {
            entered.send(()).expect("the case waits for the thread");
            let _the_case_dropped_its_end = held.recv();
        });
    });
    inside
        .recv_timeout(BOUND)
        .expect("the other thread is inside exempt");
    assert_eq!(
        requested(),
        Some(libc::SIGKILL),
        "a fork beside an exempt thread"
    );
    assert_eq!(exempt(requested), Some(0), "a fork inside exempt");
    let nested = exempt(|| {
        exempt(|| ());
        requested()
    });
    assert_eq!(nested, Some(0), "a fork behind an inner exempt");
    assert_eq!(requested(), Some(libc::SIGKILL), "a fork behind exempt");
    drop(release);
    other.join().expect("the other thread ends");
}

fn nested() -> libc::c_int {
    // SAFETY: `fork`, `waitpid` and `_exit` are async-signal-safe, and `status` outlives the
    // `waitpid` that writes it.
    unsafe {
        let grandchild = libc::fork();
        if grandchild < 0 {
            return 2;
        }
        if grandchild == 0 {
            libc::_exit(libc::c_int::from(death_signal() != 0));
        }
        let mut status = 0;
        let reaped = libc::waitpid(grandchild, &raw mut status, 0) == grandchild;
        let passed = reaped && libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0;
        libc::c_int::from(!passed)
    }
}

#[test]
fn a_child_of_a_forked_child_starts_outside_the_fork_handler() {
    assert_eq!(
        exit_of(forked(nested)),
        Some(0),
        "the grandchild ended in the fork handler (1), or the inner fork failed (2)"
    );
    let unforked = forked(
        || match filtered([libc::SYS_clone, libc::SYS_clone3], None, REFUSED) {
            Ok(()) => nested(),
            Err(_) => 3,
        },
    );
    assert_eq!(
        exit_of(unforked),
        Some(2),
        "a child whose inner fork the kernel refuses"
    );
}

#[test]
fn the_watcher_answers_group_support_for_a_successful_group_probe_alone() {
    let refused = |code| Err(io::Error::from_raw_os_error(code));
    assert_eq!(answer(&Ok(()), &Ok(())), Some(GROUPED));
    for code in [libc::EINVAL, libc::EPERM, libc::ESRCH, libc::ENOSYS] {
        assert_eq!(answer(&Ok(()), &refused(code)), Some(WATCHED), "{code}");
    }
    assert_eq!(answer(&refused(libc::EPERM), &Ok(())), None);
}

#[test]
fn an_ended_leader_is_dropped_for_a_group_probe_that_finds_no_process_alone() {
    let refused = |code| Err(io::Error::from_raw_os_error(code));
    assert!(!stands(&refused(libc::ESRCH)), "an empty group is held");
    assert!(stands(&Ok(())), "a group with a member is dropped");
    for code in [libc::EPERM, libc::EACCES, libc::EINVAL, libc::ENOSYS] {
        assert!(stands(&refused(code)), "{code} drops the leader");
    }
}

#[test]
fn a_process_descriptor_is_given_for_an_unreaped_child_of_the_process_alone() {
    let parent = libc::pid_t::try_from(std::os::unix::process::parent_id()).expect("an id fits");
    assert!(
        own_child(parent).is_none(),
        "the parent of this process is given as its child"
    );
    let sleeper = Owned::started(sleeper().spawn().expect("the sleeper starts"));
    let id = sleeper.id;
    signalled(&sleeper.pin, libc::SIGKILL, 0).expect("the descriptor takes the signal");
    let status = sleeper.ended("the signalled sleeper");
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    assert!(own_child(id).is_none(), "a reaped child's number is held");
}

/// `own_child` owns a descriptor 0 that `pidfd_open` returns only where the kernel's record of
/// descriptor 0 names the asked child. The role asks three times for one child that stands
/// unreaped. With descriptor 0 closed, the kernel opens the child's descriptor at 0, and
/// `own_child` returns it. A filter then answers each `pidfd_open` of the thread with 0, which
/// opens nothing: over the null device at 0, and over a descriptor of a second child at 0,
/// `own_child` returns `None` and descriptor 0 names the file it named. The case rejects an open
/// that owns every returned 0, which closes the standard input of its process where the wait
/// through it fails, and one that owns a process descriptor of another child than the asked one.
#[test]
fn a_returned_descriptor_0_is_owned_only_where_it_names_the_asked_child() {
    use std::os::unix::fs::MetadataExt as _;

    const NAME: &str = "a_returned_descriptor_0_is_owned_only_where_it_names_the_asked_child";
    if started_again(START).is_none() {
        return again(NAME, |_| ());
    }
    let zero = || fs::metadata("/proc/self/fd/0").map(|file| (file.dev(), file.ino()));
    let [child, other] = [(); 2].map(|()| forked(|| 0));
    let other = own_child(other).expect("the second child is held");
    let null = File::open("/dev/null").expect("the null device opens");
    // SAFETY: `close` takes a descriptor's number by value, and the role reads no standard input.
    let closed = unsafe { libc::close(0) };
    assert_eq!(closed, 0, "premise: descriptor 0 stood open");
    let genuine = own_child(child).map(|pin| pin.into_raw_fd());
    assert_eq!(genuine, Some(0), "a descriptor 0 of the asked child");
    crate::process_support::call_answered(libc::SYS_pidfd_open, 0);
    let rows = [
        ("the null device", null.as_raw_fd()),
        ("a descriptor of another child", other.as_raw_fd()),
    ];
    for (row, stood) in rows {
        // SAFETY: `dup2` takes two descriptors' numbers by value. Descriptor 0 is owned by no
        // value: the role closed its standard input, and `genuine` gave its descriptor up.
        let placed = unsafe { libc::dup2(stood, 0) };
        assert_eq!(placed, 0, "premise: {row} stands at 0");
        let before = zero().expect("premise: descriptor 0 is open");
        let owned = own_child(child).map(|pin| pin.into_raw_fd());
        assert_eq!((owned, zero().ok()), (None, Some(before)), "{row}");
    }
}

/// `named_by` holds the four bounds of the library's check of a returned descriptor 0,
/// `zero_names` of `crates/kestrike-tools/src/process.rs`: an open that does not block, a
/// regular file alone, a record shorter than 4,096 bytes, and exactly one line that opens
/// `Pid:` and a tab and whose value is the asked id in decimal. Each of the first rows is a
/// regular file of the case, and the first holds a record in the form that the kernel writes
/// for a process descriptor. The last two rows are FIFOs that hold that record, each asked on
/// a thread of its own. The first FIFO has no writer: an open that waits for one gives no
/// answer inside [`BOUND`], and the case then opens a writer, which ends that wait. The second
/// has a writer, which the case closes once the FIFO's bytes are read, so a check that reads a
/// file of any kind reads the record to its end and takes it. The case rejects a check that
/// trims what follows `Pid:`, one that reads a record of any length, one that takes the bytes
/// of a file that is no regular file, and one whose open waits.
#[test]
fn a_record_names_a_process_inside_the_four_bounds_of_the_library_s_check_alone() {
    use std::io::Write as _;

    const ID: libc::pid_t = 4242;
    let scratch = Scratch::new("watcher-record");
    let record = |line: &str| {
        format!("pos:\t0\nflags:\t02000002\nmnt_id:\t16\nino:\t77\n{line}NSpid:\t4242\n")
    };
    let of_length = |length: usize| {
        let text = record("Pid:\t4242\n");
        let text = format!("{text}{}\n", "x".repeat(length - text.len() - 1));
        assert_eq!(text.len(), length, "premise: the record's length");
        text
    };
    let rows = [
        (
            "a process descriptor's record",
            record("Pid:\t4242\n"),
            true,
        ),
        ("a space in the tab's place", record("Pid: 4242\n"), false),
        ("a space behind the id", record("Pid:\t4242 \n"), false),
        ("a zero ahead of the id", record("Pid:\t04242\n"), false),
        ("another id", record("Pid:\t4243\n"), false),
        ("no line of a process", record(""), false),
        (
            "two lines of the process",
            record("Pid:\t4242\nPid:\t4242\n"),
            false,
        ),
        ("one byte below the bound's length", of_length(4095), true),
        ("the bound's length", of_length(4096), false),
    ];
    let file = scratch.0.join("record");
    let mut found = Vec::new();
    for (row, text, _) in &rows {
        fs::write(&file, text).expect("premise: the record is written");
        found.push((*row, Some(named_by(&file, ID))));
    }
    let fifos = [
        ("a FIFO that holds the record and has no writer", false),
        (
            "a FIFO that holds the record and whose writer closes behind a read of it",
            true,
        ),
    ];
    for (row, written) in fifos {
        let fifo = scratch
            .0
            .join(if written { "written" } else { "unwritten" });
        let name = std::ffi::CString::new(fifo.as_os_str().as_bytes());
        let name = name.expect("a path holds no NUL");
        // SAFETY: `name` is a NUL-terminated path that outlives the call.
        let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
        assert_eq!(made, 0, "premise: {row}: the FIFO is made");
        let unwaited = |write: bool| {
            let mut end = File::options();
            end.read(!write).write(write).custom_flags(libc::O_NONBLOCK);
            end.open(&fifo)
        };
        let kept = unwaited(false).expect("premise: the FIFO opens for a read");
        let mut writer = unwaited(true).expect("premise: the FIFO opens for a write");
        let filled = writer.write_all(record("Pid:\t4242\n").as_bytes());
        filled.expect("premise: the FIFO takes the record");
        let mut writer = written.then_some(writer);
        let (told, answer) = mpsc::channel();
        let asked = fifo.clone();
        std::thread::spawn(move || told.send(named_by(&asked, ID)));
        let begun = Instant::now();
        let answered = loop {
            match answer.recv_timeout(Duration::from_millis(5)) {
                Ok(names) => break Some(names),
                Err(_) if begun.elapsed() > BOUND => break None,
                Err(_) if rustix::io::ioctl_fionread(&kept) == Ok(0) => drop(writer.take()),
                Err(_) => {}
            }
        };
        // The open of a writer ends the wait of an open that waited for one.
        drop(unwaited(true));
        found.push((row, answered));
    }
    let mut expected: Vec<_> = rows
        .iter()
        .map(|(row, _, names)| (*row, Some(*names)))
        .collect();
    expected.extend(fifos.map(|(row, _)| (row, Some(false))));
    assert_eq!(found, expected);
}

fn readable_within(socket: &OwnedFd, wait: libc::c_int) -> bool {
    let mut look = look(socket.as_raw_fd());
    let (begun, wait) = (
        Instant::now(),
        Duration::from_millis(wait.unsigned_abs().into()),
    );
    loop {
        let left = wait
            .saturating_sub(begun.elapsed())
            .as_nanos()
            .div_ceil(1_000_000);
        let left = libc::c_int::try_from(left).unwrap_or(libc::c_int::MAX);
        // SAFETY: `poll` reads and writes the one entry `look`.
        match unsafe { libc::poll(&raw mut look, 1, left) } {
            -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
            found => return found == 1,
        }
    }
}

fn readable(socket: &OwnedFd) -> bool {
    readable_within(socket, ANSWER_MS)
}

fn named(pin: &OwnedFd) -> String {
    let shown = fs::read_to_string(format!("/proc/self/fdinfo/{}", pin.as_raw_fd()))
        .expect("the descriptor's record reads");
    let named = shown.lines().find_map(|line| line.strip_prefix("Pid:"));
    named.map(str::trim).unwrap_or(&shown).to_owned()
}

fn handing(near: &OwnedFd, wait: libc::c_int) -> libc::pid_t {
    forked(|| libc::c_int::from(!handed(near.as_raw_fd(), wait)))
}

fn handed_record(far: &OwnedFd) -> OwnedFd {
    assert!(readable(far), "the record arrives");
    match record(far) {
        Record::Handed(pin) => pin,
        _ => panic!("the record is whole"),
    }
}

#[test]
fn a_handoff_ends_once_the_receiver_holds_a_process_descriptor_of_the_sender() {
    let [far, near] = pair().expect("the record socket is made");
    let sender = handing(&near, ANSWER_MS);
    assert!(readable(&far), "the record arrives");
    let mut held = Vec::<Held>::new();
    assert!(received(&far, &mut held), "the socket stays open");
    let [child] = &held[..] else {
        panic!("the receiver holds {} descriptors", held.len());
    };
    assert_eq!(named(&child.pin), sender.to_string());
    assert_eq!(exit_of(sender), Some(0), "the handoff ends");
}

#[test]
fn a_handoff_sends_its_record_again_behind_a_signal_of_another_sender() {
    let [far, near] = pair().expect("the record socket is made");
    let sender = handing(&near, ANSWER_MS);
    let pin = handed_record(&far);
    signalled(&pin, ACK, 0).expect("the plain signal is sent");
    let again = handed_record(&far);
    assert_eq!(named(&again), sender.to_string());
    acknowledge(&again).expect("the acknowledgment is queued");
    assert_eq!(exit_of(sender), Some(0), "the handoff ends");
}

/// The queued [`ACK`] uses `acknowledge`'s record format with `value` as its payload.
fn queued_with(pin: &OwnedFd, value: u8) -> io::Result<()> {
    // SAFETY: all-zero bytes are a valid `siginfo_t`.
    let mut info = Info {
        whole: unsafe { std::mem::zeroed() },
    };
    info.queued = Queued {
        signal: ACK,
        error: 0,
        code: libc::SI_QUEUE,
        sender: Sender {
            process: 0,
            user: 0,
            value: libc::sigval {
                sival_ptr: std::ptr::without_provenance_mut(usize::from(value)),
            },
        },
    };
    info.whole.si_signo = ACK;
    info.whole.si_errno = 0;
    info.whole.si_code = libc::SI_QUEUE;
    queued(pin, ACK, &raw const info, 0)
}

#[test]
fn a_handoff_sends_its_record_again_behind_a_queued_signal_of_another_value() {
    let [far, near] = pair().expect("the record socket is made");
    let sender = handing(&near, ANSWER_MS);
    let pin = handed_record(&far);
    queued_with(&pin, HANDED + 1).expect("the signal of another value is queued");
    let again = handed_record(&far);
    assert_eq!(named(&again), sender.to_string());
    acknowledge(&again).expect("the acknowledgment is queued");
    assert_eq!(exit_of(sender), Some(0), "the handoff ends");
}

/// The role sends `STRIPPED` for an [`ACK`] record of `SI_USER` with sender 0 and user 0.
const STRIPPED: u8 = b'u';
/// The role sends `KEPT` for any other [`ACK`] record.
const KEPT: u8 = b'k';

/// Under a soft `RLIMIT_SIGPENDING` of 0, the role blocks [`ACK`], sends [`GO`], reports the
/// form of the next [`ACK`] record as [`STRIPPED`] or [`KEPT`], and then calls `handed`. Status
/// 2 means setup failed or the role failed to send `form`; status 3 means `sigtimedwait` timed
/// out or failed.
fn hands_over_at_the_pending_signal_limit(near: &OwnedFd) -> libc::c_int {
    // SAFETY: all-zero bytes are a valid `rlimit`, `sigset_t`, `siginfo_t` and `timespec`. Each
    // call reads or writes locals that outlive it. `sigtimedwait` fills `info` before the
    // accessors read it.
    let form = unsafe {
        let mut limit: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_SIGPENDING, &raw mut limit) != 0 {
            return 2;
        }
        limit.rlim_cur = 0;
        let mut wake: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut wake);
        libc::sigaddset(&raw mut wake, ACK);
        if libc::setrlimit(libc::RLIMIT_SIGPENDING, &raw const limit) != 0
            || libc::sigprocmask(libc::SIG_BLOCK, &raw const wake, std::ptr::null_mut()) != 0
            || !said(near, GO)
        {
            return 2;
        }
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let mut pause: libc::timespec = std::mem::zeroed();
        pause.tv_sec = 10;
        if libc::sigtimedwait(&raw const wake, &raw mut info, &raw const pause) != ACK {
            return 3;
        }
        match info.si_code == libc::SI_USER && info.si_pid() == 0 && info.si_uid() == 0 {
            true => STRIPPED,
            false => KEPT,
        }
    };
    if !said(near, form) {
        return 2;
    }
    libc::c_int::from(!handed(near.as_raw_fd(), ANSWER_MS))
}

/// At a pending-signal limit of 0 the kernel strips the record of a queued acknowledgment, and the
/// handoff ends on the stripped record. The case waits [`ANSWER_MS`] for each of the role's two
/// answers and for the handed record, and [`BOUND`] for the role's end; the role waits ten seconds
/// for its first acknowledgment, and `handed` waits [`ANSWER_MS`] for its own.
#[test]
fn a_handoff_ends_on_the_record_the_kernel_strips_at_the_pending_signal_limit() {
    let [far, near] = pair().expect("the record socket is made");
    let role = Owned::forked(forked(|| hands_over_at_the_pending_signal_limit(&near)));
    assert_eq!(
        answered(&far, ANSWER_MS),
        Some(GO),
        "the role blocks the signal under its limit"
    );
    acknowledge(&role.pin).expect("the first acknowledgment is queued");
    assert_eq!(
        answered(&far, ANSWER_MS),
        Some(STRIPPED),
        "the kernel strips a queued record at a pending-signal limit of 0"
    );
    let pin = handed_record(&far);
    acknowledge(&pin).expect("the acknowledgment is queued");
    let status = role.within(BOUND, "the role");
    let exit = libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status));
    assert_eq!(exit, Some(0), "the handoff ends");
}

#[test]
fn an_empty_record_is_refused_with_its_descriptor_and_the_next_handoff_is_taken() {
    let [far, near] = pair().expect("the record socket is made");
    let [kept, carried] = pair().expect("the carried socket is made");
    assert!(
        sent(near.as_raw_fd(), &[], [carried.as_raw_fd()], &mut 0),
        "an empty record with a descriptor is sent"
    );
    drop(carried);
    let sender = handing(&near, ANSWER_MS);
    let mut held = Vec::<Held>::new();
    while held.is_empty() {
        assert!(readable(&far), "a record arrives");
        assert!(
            received(&far, &mut held),
            "an empty record closed the socket"
        );
    }
    let [child] = &held[..] else {
        panic!("the receiver holds {} descriptors", held.len());
    };
    assert_eq!(named(&child.pin), sender.to_string());
    assert_eq!(exit_of(sender), Some(0), "the handoff ends");
    assert!(
        readable(&kept),
        "the receiver kept the descriptor of the empty record"
    );
    assert!(
        matches!(record(&kept), Record::Closed),
        "the peer is closed"
    );

    // SAFETY: `send` reads no byte for a length of 0.
    let empty = unsafe { libc::send(near.as_raw_fd(), [0_u8; 0].as_ptr().cast(), 0, 0) };
    assert_eq!(empty, 0, "an empty record without a descriptor is sent");
    assert!(readable(&far), "the empty record arrives");
    assert!(
        received(&far, &mut held),
        "an empty record closed the socket"
    );
    assert_eq!(held.len(), 1, "an empty record is held");
    drop(near);
    assert!(readable(&far), "the end of the socket shows");
    assert!(!received(&far, &mut held), "the ended socket stays open");
}

fn filled_socket() -> [OwnedFd; 2] {
    let [far, near] = pair().expect("the record socket is made");
    let byte = [HANDED];
    // SAFETY: `send` requires a buffer readable for the requested byte count throughout the call.
    while unsafe {
        libc::send(
            near.as_raw_fd(),
            byte.as_ptr().cast(),
            1,
            libc::MSG_DONTWAIT,
        )
    } == 1
    {}
    [far, near]
}

fn each_handoff_fails() {
    let [far, near] = pair().expect("the record socket is made");
    drop(far);
    assert_eq!(
        exit_of(handing(&near, ANSWER_MS)),
        Some(1),
        "the socket is closed"
    );

    let [far, near] = filled_socket();
    let begun = Instant::now();
    assert_eq!(exit_of(handing(&near, 200)), Some(1), "the socket is full");
    let took = begun.elapsed();
    assert!(
        took >= Duration::from_millis(200),
        "the sender of a full socket gave up in {took:?}"
    );
    drop(far);

    let [far, near] = filled_socket();
    let sender = handing(&near, ANSWER_MS);
    let mut held = Vec::<Held>::new();
    while held.is_empty() {
        assert!(readable(&far), "a record arrives");
        assert!(received(&far, &mut held), "the socket stays open");
    }
    assert_eq!(named(&held[0].pin), sender.to_string());
    assert_eq!(
        exit_of(sender),
        Some(0),
        "the sender of a full socket hands over once the receiver reads"
    );

    let [far, near] = pair().expect("the record socket is made");
    assert!(said(&near, HANDED), "a record without a descriptor is sent");
    let mut held = Vec::<Held>::new();
    assert!(received(&far, &mut held), "the socket stays open");
    assert!(held.is_empty(), "a record without a descriptor is held");
    let sender = handing(&near, 200);
    let _held_unacknowledged = handed_record(&far);
    assert_eq!(
        exit_of(sender),
        Some(1),
        "the receiver sent no acknowledgment"
    );
}

#[test]
fn a_handoff_fails_on_a_closed_socket_a_full_socket_and_an_unacknowledged_record() {
    const NAME: &str =
        "a_handoff_fails_on_a_closed_socket_a_full_socket_and_an_unacknowledged_record";
    if started_again(START).is_some() {
        each_handoff_fails();
        return;
    }
    again(NAME, |_| ());
}

#[repr(C)]
struct CapabilityHeader {
    version: u32,
    pid: libc::c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CapabilityWord {
    effective: u32,
    permitted: u32,
    inheritable: u32,
}

const SYS_ADMIN_AND_SYS_RESOURCE: u32 = 1 << 21 | 1 << 24;

fn unprivileged() -> io::Result<()> {
    let (header, mut sets) = capabilities()?;
    sets[0].effective &= !SYS_ADMIN_AND_SYS_RESOURCE;
    // SAFETY: `header` and `sets` are readable for the version-3 header and its two words until
    // `capset` returns.
    let set = unsafe {
        libc::syscall(
            libc::SYS_capset,
            (&raw const header) as Word,
            sets.as_ptr() as Word,
            ZERO,
            ZERO,
            ZERO,
            ZERO,
        )
    };
    match set {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn capabilities() -> io::Result<(CapabilityHeader, [CapabilityWord; 2])> {
    let mut header = CapabilityHeader {
        version: 0x2008_0522,
        pid: 0,
    };
    let mut sets = [CapabilityWord::default(); 2];
    // SAFETY: `header` is a version-3 header of `capget` with a `pid` of 0 for the calling
    // thread, and `sets` is writable for the two words that a version-3 call fills.
    let got = unsafe {
        libc::syscall(
            libc::SYS_capget,
            (&raw mut header) as Word,
            sets.as_mut_ptr() as Word,
            ZERO,
            ZERO,
            ZERO,
            ZERO,
        )
    };
    match got {
        0 => Ok((header, sets)),
        _ => Err(io::Error::last_os_error()),
    }
}

fn effective() -> [u32; 2] {
    let (_, sets) = capabilities().expect("the thread's capability sets read");
    sets.map(|word| word.effective)
}

const CROWDED: u8 = b'c';

fn sending(near: RawFd, limit: libc::rlim_t, told: Option<RawFd>) -> libc::c_int {
    if unprivileged().is_err() {
        return 2;
    }
    if !capabilities().is_ok_and(|(_, sets)| sets[0].effective & SYS_ADMIN_AND_SYS_RESOURCE == 0) {
        return 6;
    }
    // SAFETY: all-zero bytes form a valid `rlimit` value, which `getrlimit` writes and
    // `setrlimit` reads.
    let lowered = unsafe {
        let mut bound: libc::rlimit = std::mem::zeroed();
        libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut bound) == 0 && limit <= bound.rlim_max && {
            bound.rlim_cur = limit;
            libc::setrlimit(libc::RLIMIT_NOFILE, &raw const bound) == 0
        }
    };
    if !lowered {
        return 3;
    }
    if sent(near, &[HANDED], [near], &mut 0) {
        return 0;
    }
    if io::Error::last_os_error().raw_os_error() != Some(libc::ETOOMANYREFS) {
        return 4;
    }
    let Some(told) = told else {
        return 1;
    };
    let crowded = CROWDED;
    // SAFETY: `send` reads the one byte of `crowded`.
    if unsafe { libc::send(told, (&raw const crowded).cast(), 1, libc::MSG_NOSIGNAL) } != 1 {
        return 5;
    }
    libc::c_int::from(!sent(near, &[HANDED], [near], &mut 250))
}

fn taken(limit: libc::rlim_t) -> bool {
    let [_far, near] = pair().expect("the probe's socket is made");
    let probe = forked(|| sending(near.as_raw_fd(), limit, None));
    match exit_of(probe) {
        Some(0) => true,
        Some(1) => false,
        other => panic!("the probing sender ended with {other:?}"),
    }
}

fn in_flight() -> libc::rlim_t {
    let (mut low, mut high) = (0, 0);
    while !taken(high) {
        low = high + 1;
        high = (high * 2).max(1);
        assert!(
            high <= 4096,
            "over 4096 descriptors of this user are in flight"
        );
    }
    while low < high {
        let middle = low + (high - low) / 2;
        match taken(middle) {
            true => high = middle,
            false => low = middle + 1,
        }
    }
    low
}

const CROWD: libc::rlim_t = 64;

fn a_send_waits() {
    let held = effective();
    if std::env::var_os(CAPABLE).is_some() {
        assert_eq!(
            held[0] & SYS_ADMIN_AND_SYS_RESOURCE,
            SYS_ADMIN_AND_SYS_RESOURCE,
            "the role's thread holds CAP_SYS_ADMIN and CAP_SYS_RESOURCE"
        );
    }
    let others = in_flight();
    let [crowd, crowding] = pair().expect("the crowding socket is made");
    let spare = crowding.as_raw_fd();
    for _ in 0..CROWD {
        assert!(
            sent(spare, &[HANDED], [spare], &mut 0),
            "a descriptor goes in flight"
        );
    }
    let [far, near] = pair().expect("the record socket is made");
    let [told, tell] = pair().expect("the telling socket is made");
    let sender = forked(|| {
        // SAFETY: `close` is async-signal-safe after `fork`.
        unsafe {
            libc::close(crowd.as_raw_fd());
            libc::close(spare);
        }
        sending(near.as_raw_fd(), others + CROWD / 2, Some(tell.as_raw_fd()))
    });
    let told = answered(&told, ANSWER_MS);
    if told != Some(CROWDED) {
        drop((crowd, crowding));
        let ended = exit_of(sender);
        panic!(
            "the kernel refuses the sender's first send while the crowd is in flight: the sender \
             told {told:?} beside {others} descriptors of the user and ended with {ended:?}"
        );
    }
    drop((crowd, crowding));
    assert_eq!(
        exit_of(sender),
        Some(0),
        "the sender clears its capabilities (2, 6), sets its limit (3), sends (1, 4) and tells \
         its refused send (5)"
    );
    assert!(readable(&far), "the record arrives");
    assert_eq!(
        effective(),
        held,
        "the case's thread keeps its capabilities"
    );
}

fn written(path: &CStr, text: &[u8]) -> io::Result<()> {
    let flags = rustix::fs::OFlags::WRONLY | rustix::fs::OFlags::CLOEXEC;
    let file = rustix::fs::open(path, flags, rustix::fs::Mode::empty())?;
    match rustix::io::write(&file, text)? {
        wrote if wrote == text.len() => Ok(()),
        _ => Err(io::ErrorKind::WriteZero.into()),
    }
}

fn namespace_root(user: &[u8], group: &[u8]) -> io::Result<()> {
    // SAFETY: `unshare` takes its sole argument, a flag word, by value.
    let entered = unsafe {
        libc::syscall(
            libc::SYS_unshare,
            Word::from(libc::CLONE_NEWUSER),
            ZERO,
            ZERO,
            ZERO,
            ZERO,
            ZERO,
        )
    };
    if entered != 0 {
        return Err(io::Error::last_os_error());
    }
    written(c"/proc/self/setgroups", b"deny")?;
    written(c"/proc/self/uid_map", user)?;
    written(c"/proc/self/gid_map", group)
}

fn in_a_user_namespace(role: &mut Command) {
    let user = format!("0 {} 1\n", rustix::process::getuid().as_raw());
    let group = format!("0 {} 1\n", rustix::process::getgid().as_raw());
    // SAFETY: `namespace_root` must use only async-signal-safe operations in the `pre_exec`
    // callback after `fork`.
    unsafe {
        role.pre_exec(move || namespace_root(user.as_bytes(), group.as_bytes()));
    }
}

#[test]
fn a_send_waits_while_the_descriptors_in_flight_exceed_the_sender_s_limit() {
    const NAME: &str = "a_send_waits_while_the_descriptors_in_flight_exceed_the_sender_s_limit";
    if started_again(START).is_some() {
        a_send_waits();
        return;
    }
    let capable = effective()[0] & SYS_ADMIN_AND_SYS_RESOURCE == SYS_ADMIN_AND_SYS_RESOURCE;
    for (beside, privileged) in [(0, false), (CROWD / 2 + 8, false), (0, true)] {
        let [gate, kept] = pair().expect("the gate is made");
        let holder = forked(|| {
            let low = libc::c_uint::try_from(gate.as_raw_fd()).unwrap_or(0);
            let alone = (low <= 3 || super::close_range(3, low - 1, 0))
                && super::close_range(low + 1, libc::c_uint::MAX, 0);
            let Ok([_other, others]) = pair() else {
                return 2;
            };
            let spare = others.as_raw_fd();
            let crowded = (0..beside).all(|_| sent(spare, &[HANDED], [spare], &mut 0));
            told_and_released(&gate, alone && crowded, HOLD_MS)
        });
        assert_eq!(
            answered(&kept, ANSWER_MS),
            Some(HANDED),
            "{beside} descriptors go in flight beside the role"
        );
        let mut role = launcher();
        if privileged {
            role.env(CAPABLE, "1");
            if !capable {
                in_a_user_namespace(&mut role);
            }
        }
        rerun(role, module_path!(), NAME, START);
        assert!(said(&kept, HANDED), "the holder is released");
        assert_eq!(exit_of(holder), Some(0), "the holder ends");
    }
}

fn launcher() -> Command {
    Command::new(std::env::current_exe().expect("the test executable"))
}

fn role(name: &str, bench: &Path) -> (Command, Start) {
    let mut role = launcher();
    role.args(["--exact", "--test-threads=1"])
        .arg(case_id(module_path!(), name))
        .env(BENCH, bench);
    let start = Start::of(&mut role, START);
    (role, start)
}

fn again(name: &str, prepare: impl FnOnce(&mut Command)) {
    let mut role = launcher();
    prepare(&mut role);
    rerun(role, module_path!(), name, START);
}

fn limit_to(soft: libc::rlim_t) -> io::Result<libc::rlimit> {
    // SAFETY: all-zero bytes form a valid `rlimit` value, which `getrlimit` writes and
    // `setrlimit` reads.
    unsafe {
        let mut found: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut found) != 0 {
            return Err(io::Error::last_os_error());
        }
        let limit = libc::rlimit {
            rlim_cur: found.rlim_max.min(soft),
            ..found
        };
        match libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit) {
            0 => Ok(found),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

fn limited(soft: libc::rlim_t) -> libc::rlimit {
    limit_to(soft).unwrap_or_else(|error| panic!("the limit is set: {error}"))
}

fn filled(with: impl std::os::fd::AsFd) -> Vec<OwnedFd> {
    limited(64);
    let mut copies = Vec::with_capacity(64);
    let full = loop {
        match fcntl_dupfd_cloexec(&with, FLOOR) {
            Ok(copy) => copies.push(copy),
            Err(error) => break error,
        }
    };
    assert_eq!(full, rustix::io::Errno::MFILE, "{full}");
    copies
}

#[test]
fn a_handoff_takes_the_descriptor_slot_of_a_child_that_ended_before_the_same_turn() {
    const NAME: &str =
        "a_handoff_takes_the_descriptor_slot_of_a_child_that_ended_before_the_same_turn";
    if started_again(START).is_some() {
        let [far, near] = pair().expect("the record socket is made");
        let gone = forked(|| 0);
        let pin = own_child(gone).expect("the first child is held");
        assert!(readable(&pin), "the first child ends");
        let mut seen = [look(pin.as_raw_fd())];
        let mut held = vec![Held { pin, ended: false }];
        let sender = handing(&near, 2_000);
        assert!(readable(&far), "the record arrives");
        polled(&mut seen, 0).expect("the first child's descriptor is polled");
        let copies = filled(&far);
        let open = turned(&far, &mut held, &seen, true, arranged().grouped);
        drop(copies);
        assert!(open, "the socket stays open");
        let [child] = &held[..] else {
            panic!("the receiver holds {} descriptors", held.len());
        };
        assert_eq!(named(&child.pin), sender.to_string());
        assert_eq!(exit_of(sender), Some(0), "the handoff ends");
        assert_eq!(exit_of(gone), Some(0), "the first child ended");
        return;
    }
    again(NAME, |_| ());
}

#[test]
fn the_watcher_starts_in_a_descriptor_table_with_two_free_slots() {
    const NAME: &str = "the_watcher_starts_in_a_descriptor_table_with_two_free_slots";
    if started_again(START).is_some() {
        let own = libc::pid_t::try_from(std::process::id()).expect("an id fits");
        let mut copies = filled(io::stdin());
        copies.truncate(copies.len() - 2);
        let begun = Instant::now();
        // At startup `watched` runs ahead of the fork handlers' registration. The call runs exempt
        // from them, so its intermediate closes no spare descriptor and hands nothing to this
        // process's own watcher.
        let started = exempt(|| super::watched(own));
        let took = begun.elapsed();
        drop(copies);
        let ([report, spare], answer) = started.unwrap_or_else(|| {
            panic!(
                "`watched` gave no watcher after {took:?}; the limit of its wait for the \
                 watcher's answer is {ANSWER_MS} ms"
            )
        });
        assert!([WATCHED, GROUPED].contains(&answer), "{answer}");
        assert!(report >= FLOOR && spare >= FLOOR, "{report} {spare}");
        return;
    }
    again(NAME, |_| ());
}

const REFUSED: u32 = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
const ENDED: u32 = libc::SECCOMP_RET_KILL_PROCESS;
const WAITING: [[libc::c_long; 2]; 3] = [
    [libc::SYS_write, libc::SYS_writev],
    [libc::SYS_pwrite64, libc::SYS_pwritev],
    [libc::SYS_sendto, libc::SYS_sendmsg],
];

fn sealed(descriptor: RawFd) {
    let number = u32::try_from(descriptor).expect("a descriptor's number");
    for written in WAITING.into_iter().chain([[libc::SYS_pwritev2; 2]]) {
        filtered(written, Some(number), ENDED).expect("the role's filter is set");
    }
}

#[derive(Clone, Copy)]
enum Taking {
    EachCall,
    FirstOperand(u32),
    SixthOperandOtherThan(u32),
}

fn filtered(calls: [libc::c_long; 2], first: Option<u32>, action: u32) -> io::Result<()> {
    let taking = first.map_or(Taking::EachCall, Taking::FirstOperand);
    sifted(calls, taking, action)
}

fn sifted(calls: [libc::c_long; 2], taking: Taking, action: u32) -> io::Result<()> {
    let step = |code: u32, jt, jf, k| libc::sock_filter {
        code: code as u16,
        jt,
        jf,
        k,
    };
    let (load, equal, give) = (
        libc::BPF_LD | libc::BPF_W | libc::BPF_ABS,
        libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
        libc::BPF_RET | libc::BPF_K,
    );
    let (index, word, same, other) = match taking {
        Taking::EachCall => (0, 0, 1, 1),
        Taking::FirstOperand(word) => (0, word, 1, 0),
        Taking::SixthOperandOtherThan(word) => (5, word, 0, 1),
    };
    let operand = 16 + 8 * index + if cfg!(target_endian = "big") { 4 } else { 0 };
    let mut steps = [
        step(load, 0, 0, 0),
        step(equal, 1, 0, calls[0] as u32),
        step(equal, 0, 2, calls[1] as u32),
        step(load, 0, 0, operand),
        step(equal, same, other, word),
        step(give, 0, 0, libc::SECCOMP_RET_ALLOW),
        step(give, 0, 0, action),
    ];
    let program = libc::sock_fprog {
        len: steps.len() as libc::c_ushort,
        filter: steps.as_mut_ptr(),
    };
    // SAFETY: The filter descriptor and its instruction array must remain readable until the
    // kernel finishes copying the filter.
    let set = unsafe {
        libc::syscall(
            libc::SYS_prctl,
            Word::from(libc::PR_SET_NO_NEW_PRIVS),
            Word::from(true),
            ZERO,
            ZERO,
            ZERO,
            ZERO,
        ) == 0
            && libc::syscall(
                libc::SYS_seccomp,
                libc::SECCOMP_SET_MODE_FILTER as Word,
                ZERO,
                (&raw const program) as Word,
                ZERO,
                ZERO,
                ZERO,
            ) == 0
    };
    match set {
        true => Ok(()),
        false => Err(io::Error::last_os_error()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Failing {
    Handoff,
    HandoffAndSigkill,
    Request,
}

fn touch(marker: &Path) -> Command {
    let mut touch = Command::new("/usr/bin/touch");
    touch.arg(marker);
    // SAFETY: The `pre_exec` hook only constructs `Ok(())`, an async-signal-safe operation after
    // `fork`.
    unsafe {
        touch.pre_exec(|| Ok(()));
    }
    touch
}

fn a_failed_start_ends_the_child(name: &str, failing: Failing) {
    if started_again(START).is_some() {
        let bench = PathBuf::from(std::env::var_os(BENCH).expect("the role is given its bench"));
        let line = if failing == Failing::Request {
            filtered([libc::SYS_prctl; 2], None, REFUSED).expect("the role's filter is installed");
            UNREQUESTED
        } else {
            let [far, near] = pair().expect("the record socket is made");
            drop(far);
            REPORT.store(near.into_raw_fd(), Ordering::SeqCst);
            if failing == Failing::HandoffAndSigkill {
                filtered([libc::SYS_kill; 2], None, REFUSED)
                    .expect("the role's filter is installed");
            }
            UNHANDED
        };
        let mut touch = touch(&bench.join("started"));
        let said = bench.join("said");
        let heard = File::create_new(&said).expect("the file of the child's line is made");
        // SAFETY: `heard` owns its open file descriptor when the unsafe block begins.
        let (kept, status) = unsafe {
            let kept = libc::dup(libc::STDERR_FILENO);
            assert!(kept >= 0, "{}", io::Error::last_os_error());
            assert_eq!(libc::dup2(heard.as_raw_fd(), libc::STDERR_FILENO), 2);
            let status = touch.status();
            assert_eq!(libc::dup2(kept, libc::STDERR_FILENO), 2);
            (libc::close(kept), status.expect("the start returns"))
        };
        assert_eq!(kept, 0, "the role's standard error is put back");
        match failing {
            Failing::HandoffAndSigkill => {
                assert_eq!(status.code(), Some(UNSIGNALLED), "{status}");
            }
            Failing::Handoff | Failing::Request => {
                assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
            }
        }
        assert!(!bench.join("started").exists(), "the program ran");
        let said = fs::read(&said).expect("the child's line reads");
        assert_eq!(
            String::from_utf8_lossy(&said),
            String::from_utf8_lossy(line)
        );
        return;
    }
    let bench = Scratch::new("watcher-handoff");
    again(name, |role| {
        role.env(BENCH, &bench.0);
    });
}

#[test]
fn a_child_whose_handoff_fails_ends_before_its_program_starts() {
    const NAME: &str = "a_child_whose_handoff_fails_ends_before_its_program_starts";
    a_failed_start_ends_the_child(NAME, Failing::Handoff);
}

#[test]
fn a_child_whose_handoff_fails_exits_where_its_own_sigkill_is_refused() {
    const NAME: &str = "a_child_whose_handoff_fails_exits_where_its_own_sigkill_is_refused";
    a_failed_start_ends_the_child(NAME, Failing::HandoffAndSigkill);
}

#[test]
fn a_child_whose_request_for_sigkill_is_refused_ends_before_its_program_starts() {
    const NAME: &str =
        "a_child_whose_request_for_sigkill_is_refused_ends_before_its_program_starts";
    a_failed_start_ends_the_child(NAME, Failing::Request);
}

static FILLING: AtomicBool = AtomicBool::new(false);
static UNMASKING: AtomicBool = AtomicBool::new(false);

/// `before_the_line` runs in `forked` just before the line of a failed start. Where a case set
/// [`FILLING`], it fills descriptor 2, as another writer of a shared pipe can after a check that
/// the pipe has room. Where a case set [`UNMASKING`], it installs a filter that fails each
/// `rt_sigprocmask` call of the child, and the child exits with status 3 if the kernel refuses
/// the filter.
pub(super) fn before_the_line() {
    if FILLING.load(Ordering::SeqCst) {
        fill(libc::STDERR_FILENO);
    }
    if UNMASKING.load(Ordering::SeqCst)
        && filtered([libc::SYS_rt_sigprocmask; 2], None, REFUSED).is_err()
    {
        // SAFETY: `_exit` is async-signal-safe after `fork`.
        unsafe { libc::_exit(3) };
    }
}

/// `fill` uses single-byte writes to consume any space left after the 4096-byte writes.
fn fill(descriptor: RawFd) {
    let part = [b'.'; 4096];
    for size in [part.len(), 1] {
        for _ in 0..part.len() {
            let wrote = unwaited(descriptor, &part[..size]);
            if usize::try_from(wrote).ok() != Some(size) {
                break;
            }
        }
    }
}

/// A successful probe write puts `.` on `descriptor` and makes `full` return false.
fn full(descriptor: RawFd) -> bool {
    unwaited(descriptor, b".") == -1
        && io::Error::last_os_error().raw_os_error() == Some(libc::EAGAIN)
}

/// When `readable_within(stream, 0)` returns false, `drained` returns the accumulated bytes even
/// if a write end remains open.
fn drained(stream: &OwnedFd) -> Vec<u8> {
    let (mut held, mut part) = (Vec::new(), [0; 512]);
    while readable_within(stream, 0) {
        match rustix::io::read(stream, &mut part[..]).expect("the stream reads") {
            0 => break,
            read => held.extend_from_slice(&part[..read]),
        }
    }
    held
}

fn events(descriptor: &OwnedFd) -> libc::c_short {
    let mut seen = [look(descriptor.as_raw_fd())];
    polled(&mut seen, 0).expect("the descriptor is polled");
    seen[0].revents
}

/// The count includes the descriptor that lists `/proc/self/fd`.
fn descriptors() -> usize {
    let listed = fs::read_dir("/proc/self/fd").expect("the descriptors list");
    let listed: io::Result<Vec<_>> = listed.collect();
    listed.expect("each descriptor's entry reads").len()
}

/// `ended_on` fails a start through a record socket whose far end is dropped, with `descriptor`
/// on descriptor 2 in the child, and returns the child's status. The parent samples `begun`
/// after capturing the fork error and before restoring descriptor 2, and the wait's bound counts
/// from `begun`.
///
/// [`REPORT`] identifies that record socket during the fork. `ended_on` then restores the value
/// [`REPORT`] held and closes the socket.
fn ended_on(descriptor: RawFd, name: &str, step: Option<&AtomicBool>) -> ExitStatus {
    let [far, near] = pair().expect("the record socket is made");
    drop(far);
    let found = REPORT.swap(near.as_raw_fd(), Ordering::SeqCst);
    let kept = fcntl_dupfd_cloexec(io::stderr(), FLOOR).expect("the role's standard error is kept");
    step.inspect(|step| step.store(true, Ordering::SeqCst));
    // SAFETY: the role writes nothing while descriptor 2 names `descriptor`. The child runs the
    // fork handler and then `_exit`, an async-signal-safe call.
    let (forked, begun, restored) = unsafe {
        let placed = libc::dup2(descriptor, libc::STDERR_FILENO) == 2;
        let child = if placed { libc::fork() } else { -1 };
        if child == 0 {
            libc::_exit(0);
        }
        let forked = (child, io::Error::last_os_error());
        let begun = Instant::now();
        let restored = libc::dup2(kept.as_raw_fd(), libc::STDERR_FILENO) == 2;
        (forked, begun, restored)
    };
    step.inspect(|step| step.store(false, Ordering::SeqCst));
    REPORT.store(found, Ordering::SeqCst);
    drop((near, kept));
    let (child, error) = forked;
    assert!(
        child > 0,
        "the case places {name} on descriptor 2 and forks: {error}"
    );
    let child = Owned::forked(child);
    assert!(restored, "the role's standard error is put back");
    let name = format!("the child of {name}");
    ExitStatus::from_raw(child.until(begun, BOUND, &name))
}

/// The role keeps `heard` open and unread while `ended_on` waits, so a blocking write to the
/// full pipe would outlast [`BOUND`].
#[test]
fn a_failed_start_whose_pipe_on_descriptor_2_fills_ahead_of_its_line_ends_by_sigkill() {
    const NAME: &str =
        "a_failed_start_whose_pipe_on_descriptor_2_fills_ahead_of_its_line_ends_by_sigkill";
    if started_alone(START, &case_id(module_path!(), NAME)).is_none() {
        again(NAME, |_| ());
        return;
    }
    let (mut heard, said) = io::pipe().expect("the pipe is made");
    let status = ended_on(said.as_raw_fd(), "a full pipe", Some(&FILLING));
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    let full = full(said.as_raw_fd());
    assert!(full, "the step filled the pipe ahead of the line");
    drop(said);
    let mut held = Vec::new();
    heard.read_to_end(&mut held).expect("the pipe reads");
    assert!(
        held.iter().all(|byte| *byte == b'.'),
        "the full pipe holds the step's bytes and no byte of the line"
    );
}

/// A role inherits its starter's disposition and mask. `defaulted` restores the default action
/// of `signal` and unblocks it in the calling thread.
fn defaulted(signal: libc::c_int) -> bool {
    // SAFETY: `SIG_DFL` is a valid disposition of `signal`, and `set` is a valid signal set that
    // outlives the calls that write and read it.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::signal(signal, libc::SIG_DFL) != libc::SIG_ERR
            && libc::sigemptyset(&raw mut set) == 0
            && libc::sigaddset(&raw mut set, signal) == 0
            && libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const set, std::ptr::null_mut()) == 0
    }
}

/// With the default disposition, a write to descriptor 2 can terminate the child with SIGPIPE.
#[test]
fn a_failed_start_whose_descriptor_2_has_no_reader_ends_by_sigkill() {
    const NAME: &str = "a_failed_start_whose_descriptor_2_has_no_reader_ends_by_sigkill";
    if started_alone(START, &case_id(module_path!(), NAME)).is_none() {
        again(NAME, |_| ());
        return;
    }
    assert!(
        defaulted(libc::SIGPIPE),
        "the role sets SIGPIPE to its default action, unblocked"
    );
    let (heard, said) = io::pipe().expect("the pipe is made");
    drop(heard);
    let (near, far) = std::os::unix::net::UnixStream::pair().expect("the sockets are made");
    drop(near);
    let (sink, taking) = io::pipe().expect("the pipe is made");
    let sink = OwnedFd::from(sink);
    let (peer, joined) = std::os::unix::net::UnixStream::pair().expect("the sockets are made");
    let peer = OwnedFd::from(peer);
    let open = descriptors();
    let rows = [
        (said.as_raw_fd(), "a pipe with no reader"),
        (far.as_raw_fd(), "a socket with no peer"),
        (taking.as_raw_fd(), "a pipe with a reader"),
    ];
    for (descriptor, name) in rows {
        let status = ended_on(descriptor, name, None);
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{name}: {status}");
    }
    assert_eq!(
        String::from_utf8_lossy(&drained(&sink)),
        String::from_utf8_lossy(UNHANDED),
        "a pipe with a reader takes the line"
    );
    for (descriptor, name) in [rows[0], rows[2]] {
        let name = format!("{name} behind a refused signal mask");
        let status = ended_on(descriptor, &name, Some(&UNMASKING));
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{name}: {status}");
    }
    assert_eq!(
        events(&sink),
        0,
        "a pipe with a reader holds no byte of the line behind a refused signal mask"
    );
    let status = ended_on(joined.as_raw_fd(), "a socket with a peer", None);
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    assert_eq!(
        String::from_utf8_lossy(&drained(&peer)),
        String::from_utf8_lossy(UNHANDED),
        "a socket with a peer takes the line of a start behind the refused masks"
    );
    assert_eq!(
        descriptors(),
        open,
        "each failed start closes the record socket it opened"
    );
}

const SIZE: u64 = 1 << 20;

/// `near_its_size_limit` holds the soft file size limit of the process at [`SIZE`] while `write`
/// runs and restores the saved limit when `write` returns normally. `write` receives a file on
/// tmpfs whose offset is its length, `room` bytes below [`SIZE`].
fn near_its_size_limit<T>(room: u64, write: impl FnOnce(&OwnedFd) -> T) -> T {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

    let found = getrlimit(Resource::Fsize);
    let limit = Rlimit {
        current: Some(SIZE),
        ..found
    };
    setrlimit(Resource::Fsize, limit).expect("the file size limit is set");
    let file = rustix::fs::memfd_create("watcher-limit", rustix::fs::MemfdFlags::CLOEXEC)
        .expect("a file on tmpfs is made");
    rustix::fs::ftruncate(&file, SIZE - room).expect("the file is sized");
    let end = rustix::fs::seek(&file, rustix::fs::SeekFrom::End(0));
    assert_eq!(end.expect("the offset moves"), SIZE - room);
    let wrote = write(&file);
    setrlimit(Resource::Fsize, found).expect("the file size limit is put back");
    wrote
}

fn size_limit() -> rustix::process::Rlimit {
    rustix::process::getrlimit(rustix::process::Resource::Fsize)
}

fn length(file: &OwnedFd) -> u64 {
    let found = rustix::fs::fstat(file).expect("the file's record reads");
    u64::try_from(found.st_size).expect("a length is no negative number")
}

/// With the default disposition, a write that starts at the file size limit can terminate the
/// child with SIGXFSZ.
#[test]
fn a_failed_start_whose_descriptor_2_is_a_file_at_its_size_limit_ends_by_sigkill() {
    const NAME: &str =
        "a_failed_start_whose_descriptor_2_is_a_file_at_its_size_limit_ends_by_sigkill";
    if started_alone(START, &case_id(module_path!(), NAME)).is_none() {
        again(NAME, |_| ());
        return;
    }
    assert!(
        defaulted(libc::SIGXFSZ),
        "the role sets SIGXFSZ to its default action, unblocked"
    );
    let found = size_limit();
    let status = near_its_size_limit(0, |file| {
        let status = ended_on(file.as_raw_fd(), "a file at its size limit", None);
        let kept = fs::read(format!("/proc/self/fd/{}", file.as_raw_fd())).expect("the file reads");
        let blank = u64::try_from(kept.len()) == Ok(SIZE) && kept.iter().all(|byte| *byte == 0);
        assert!(blank, "the file holds no byte of the line");
        status
    });
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    assert_eq!(
        size_limit(),
        found,
        "the role's file size limit is put back"
    );
}

/// A blocking write to a terminal whose output is stopped would outlast [`BOUND`].
#[test]
fn a_failed_start_whose_descriptor_2_is_a_terminal_with_stopped_output_ends_by_sigkill() {
    const NAME: &str =
        "a_failed_start_whose_descriptor_2_is_a_terminal_with_stopped_output_ends_by_sigkill";
    if started_alone(START, &case_id(module_path!(), NAME)).is_none() {
        again(NAME, |_| ());
        return;
    }
    let [controller, end] = terminal().expect("a pseudo-terminal opens");
    assert!(
        paired(&controller, &end),
        "the controller reads what its terminal takes"
    );
    // SAFETY: `tcflow` takes both the descriptor and the action by value.
    let stopped = unsafe { libc::tcflow(end.as_raw_fd(), libc::TCOOFF) } == 0;
    let error = io::Error::last_os_error();
    assert!(stopped, "the terminal's output is stopped: {error}");
    let status = ended_on(end.as_raw_fd(), "a terminal with stopped output", None);
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
}

/// `terminal` opens a new pseudo-terminal and returns its controller and its terminal end. The
/// kernel opens the terminal end from the controller's descriptor (`TIOCGPTPEER`), so the
/// terminal end is the controller's peer.
fn terminal() -> io::Result<[OwnedFd; 2]> {
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    // SAFETY: `controller` keeps `raw` valid for `unlockpt` and for the `TIOCGPTPEER` request,
    // whose operands pass by value. Each `OwnedFd` takes a descriptor that `posix_openpt` or the
    // request has just returned.
    unsafe {
        let controller = libc::posix_openpt(flags);
        if controller < 0 {
            return Err(io::Error::last_os_error());
        }
        let controller = OwnedFd::from_raw_fd(controller);
        let raw = controller.as_raw_fd();
        if libc::unlockpt(raw) != 0 {
            return Err(io::Error::last_os_error());
        }
        let end = libc::syscall(
            libc::SYS_ioctl,
            Word::from(raw),
            libc::TIOCGPTPEER as Word,
            Word::from(flags),
            ZERO,
            ZERO,
            ZERO,
        );
        match RawFd::try_from(end) {
            Ok(end) if end >= 0 => Ok([controller, OwnedFd::from_raw_fd(end)]),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

fn paired(controller: &OwnedFd, end: &OwnedFd) -> bool {
    let mut read = [0; 2];
    rustix::io::write(end, b".") == Ok(1)
        && readable(controller)
        && rustix::io::read(controller, &mut read[..]) == Ok(1)
        && read[0] == b'.'
}

/// The pipe and socket receive the line through [`unwaited`].
#[test]
fn the_line_is_written_whole_where_descriptor_2_takes_it_at_once_and_left_out_elsewhere() {
    const NAME: &str =
        "the_line_is_written_whole_where_descriptor_2_takes_it_at_once_and_left_out_elsewhere";
    if started_alone(START, &case_id(module_path!(), NAME)).is_none() {
        again(NAME, |_| ());
        return;
    }
    let (mut heard, said) = io::pipe().expect("the pipe is made");
    let (mut near, far) = std::os::unix::net::UnixStream::pair().expect("the sockets are made");
    let waits_given = |action: u32| {
        for unwritten in [said.as_raw_fd(), far.as_raw_fd()] {
            let number = u32::try_from(unwritten).expect("a descriptor's number");
            for waiting in WAITING {
                filtered(waiting, Some(number), action).expect("the role's filter is set");
            }
        }
        let waiting = Taking::SixthOperandOtherThan(libc::RWF_NOWAIT.unsigned_abs());
        sifted([libc::SYS_pwritev2; 2], waiting, action).expect("the role's filter is set");
    };
    waits_given(REFUSED);
    let byte = libc::iovec {
        iov_base: b".".as_ptr().cast_mut().cast(),
        iov_len: 1,
    };
    // SAFETY: `byte` and the byte it names remain valid until `pwritev2` returns, and the call
    // only reads them.
    let waited = unsafe {
        libc::syscall(
            libc::SYS_pwritev2,
            Word::from(said.as_raw_fd()),
            (&raw const byte) as Word,
            Word::from(1_u8),
            Word::from(-1_i8),
            Word::from(-1_i8),
            ZERO,
        )
    };
    let refused = waited == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    assert!(refused, "a `pwritev2` call without `RWF_NOWAIT` is refused");
    waits_given(ENDED);
    let mut line = vec![0; UNHANDED.len() + 1];
    assert!(told(said.as_raw_fd(), UNHANDED), "a pipe with room");
    let read = heard.read(&mut line).expect("the pipe reads");
    assert_eq!(&line[..read], UNHANDED);
    assert!(told(far.as_raw_fd(), UNHANDED), "a socket with room");
    let read = near.read(&mut line).expect("the socket reads");
    assert_eq!(&line[..read], UNHANDED);
    fill(said.as_raw_fd());
    assert!(full(said.as_raw_fd()), "the pipe is full");
    assert!(!told(said.as_raw_fd(), UNHANDED), "a full pipe");
    fill(far.as_raw_fd());
    assert!(full(far.as_raw_fd()), "the socket is full");
    assert!(!told(far.as_raw_fd(), UNHANDED), "a full socket");
    let memory = rustix::fs::memfd_create("watcher-line", rustix::fs::MemfdFlags::CLOEXEC)
        .expect("a file on tmpfs is made");
    assert!(
        told(memory.as_raw_fd(), UNHANDED),
        "a regular file on tmpfs"
    );
    let kept = fs::read(format!("/proc/self/fd/{}", memory.as_raw_fd()));
    assert_eq!(kept.expect("the file reads"), UNHANDED);
    let found = size_limit();
    near_its_size_limit(5, |short| {
        assert!(
            !told(short.as_raw_fd(), UNHANDED),
            "a regular file with room for five bytes of the line"
        );
        assert_eq!(length(short), SIZE, "the write stops at the size limit");
    });
    assert_eq!(
        size_limit(),
        found,
        "the role's file size limit is put back"
    );
    let [null, zero] = [("/dev/null", 3), ("/dev/zero", 5)].map(|(path, minor)| {
        use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};

        let device = File::options()
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .unwrap_or_else(|error| panic!("{path} opens: {error}"));
        let found = device.metadata().expect("the opened file's record reads");
        assert!(
            found.file_type().is_char_device() && found.rdev() == libc::makedev(1, minor),
            "{path} is the character device of major number 1 and minor number {minor}"
        );
        device
    });
    assert!(told(null.as_raw_fd(), UNHANDED), "the null device");
    sealed(zero.as_raw_fd());
    assert!(
        !told(zero.as_raw_fd(), UNHANDED),
        "a memory device other than the null device"
    );
    let [controller, end] = terminal().expect("a pseudo-terminal opens");
    assert!(
        paired(&controller, &end),
        "the controller reads what its terminal takes"
    );
    let number = u32::try_from(end.as_raw_fd()).expect("a descriptor's number");
    filtered([libc::SYS_ioctl; 2], Some(number), REFUSED).expect("the role's filter is set");
    sealed(end.as_raw_fd());
    assert!(!told(end.as_raw_fd(), UNHANDED), "a terminal");
    assert_eq!(events(&controller), 0, "the terminal holds no line");
    let bench = Scratch::new("watcher-line");
    let named = bench.0.join("fifo");
    let mode = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
    rustix::fs::mknodat(rustix::fs::CWD, &named, rustix::fs::FileType::Fifo, mode, 0)
        .expect("a FIFO is made");
    rustix::fs::chmodat(rustix::fs::CWD, &named, mode, rustix::fs::AtFlags::empty())
        .expect("the FIFO's mode is set");
    let reading = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&named);
    let reading = OwnedFd::from(reading.expect("the FIFO's read end opens"));
    let found = rustix::fs::fstat(&reading).expect("the opened file's record reads");
    assert_eq!(
        found.st_mode & (libc::S_IFMT | 0o7777),
        libc::S_IFIFO | mode.bits(),
        "the opened file is a FIFO whose owner alone reads and writes it"
    );
    let writing = File::options().write(true).open(&named);
    let writing = writing.expect("the FIFO's write end opens");
    let unsupported = unwaited(writing.as_raw_fd(), b".") == -1
        && io::Error::last_os_error().raw_os_error() == Some(libc::EOPNOTSUPP);
    assert!(
        unsupported,
        "this kernel refuses `RWF_NOWAIT` on a named FIFO"
    );
    assert!(!told(writing.as_raw_fd(), UNHANDED), "a named FIFO");
    assert_eq!(events(&reading), 0, "the named FIFO holds no byte");
    // SAFETY: `eventfd` takes its operands by value, and `counter` takes the descriptor the call
    // has just returned.
    let counter = unsafe {
        let counter = libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK);
        assert!(counter >= 0, "{}", io::Error::last_os_error());
        OwnedFd::from_raw_fd(counter)
    };
    let mut count = 1_u64.to_ne_bytes();
    assert_eq!(rustix::io::write(&counter, &count), Ok(count.len()));
    assert!(
        readable_within(&counter, 0),
        "an event counter takes a plain write of eight bytes"
    );
    assert_eq!(rustix::io::read(&counter, &mut count[..]), Ok(count.len()));
    sealed(counter.as_raw_fd());
    assert!(
        !told(counter.as_raw_fd(), &count),
        "an event counter, whose type selects no write"
    );
    assert_eq!(events(&counter), 0, "the event counter holds no count");
    sealed(RawFd::MAX);
    assert!(!told(RawFd::MAX, UNHANDED), "a closed descriptor");
}

#[test]
fn a_process_whose_watcher_does_not_start_requests_sigkill_and_hands_nothing_over() {
    const NAME: &str =
        "a_process_whose_watcher_does_not_start_requests_sigkill_and_hands_nothing_over";
    if started_again(START).is_some() {
        let bench = PathBuf::from(std::env::var_os(BENCH).expect("the role is given its bench"));
        let unwatched = Arranged {
            watched: false,
            grouped: false,
            ..ALL
        };
        assert_eq!(arranged(), unwatched);
        let status = touch(&bench.join("started"))
            .status()
            .expect("the start returns");
        assert!(status.success(), "{status}");
        assert!(bench.join("started").exists(), "the program did not run");
        thread_end_ends_its_sleeper();
        return;
    }
    let bench = Scratch::new("watcher-unwatched");
    again(NAME, |role| {
        role.env(BENCH, &bench.0);
        // SAFETY: `filtered` must use only async-signal-safe operations in the `pre_exec`
        // callback after `fork`.
        unsafe {
            role.pre_exec(|| filtered([libc::SYS_setsid; 2], None, REFUSED));
        }
    });
}

#[test]
fn a_chaos_case_run_alone_fails_in_a_process_whose_watcher_did_not_start() {
    const NAME: &str = "a_chaos_case_run_alone_fails_in_a_process_whose_watcher_did_not_start";
    if started_again(STARTED).is_some() {
        assert!(
            alone(module_path!(), NAME),
            "the guard admits the process that claimed its start"
        );
        return;
    }
    assert!(
        !alone(module_path!(), NAME),
        "the guard starts the case again from the first process"
    );
    let mut unwatched = launcher();
    // SAFETY: `filtered` must use only async-signal-safe operations in the `pre_exec` callback
    // after `fork`.
    unsafe {
        unwatched.pre_exec(|| filtered([libc::SYS_setsid; 2], None, REFUSED));
    }
    let (stdout, _, report) = rerun_failed(unwatched, module_path!(), NAME, STARTED);
    assert!(
        stdout.contains(UNWATCHED),
        "the guard's refusal stands in the child's report:\n{report}"
    );
}

#[test]
fn a_chaos_case_run_alone_fails_in_a_process_whose_fork_handlers_did_not_register() {
    const NAME: &str =
        "a_chaos_case_run_alone_fails_in_a_process_whose_fork_handlers_did_not_register";
    if started_again(START).is_some() {
        HANDLED.store(false, Ordering::SeqCst);
        alone(module_path!(), NAME);
        return;
    }
    let mut role = launcher();
    let admitted = Start::of(&mut role, STARTED);
    let (stdout, _, report) = rerun_failed(role, module_path!(), NAME, START);
    admitted.expect_taken();
    assert!(
        stdout.contains(UNHANDLED),
        "the guard's refusal stands in the role's report:\n{report}"
    );
}

fn ignoring_sigchld(role: &mut Command) {
    // SAFETY: `signal` is async-signal-safe after `fork`.
    unsafe {
        role.pre_exec(|| match libc::signal(libc::SIGCHLD, libc::SIG_IGN) {
            libc::SIG_ERR => Err(io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
}

fn sigchld_ignored() -> bool {
    // SAFETY: all-zero bytes are a valid `sigaction`. With a null new action, `sigaction`
    // copies the installed action into `found`.
    unsafe {
        let mut found: libc::sigaction = std::mem::zeroed();
        libc::sigaction(libc::SIGCHLD, std::ptr::null(), &raw mut found) == 0
            && found.sa_sigaction == libc::SIG_IGN
    }
}

fn refusal(caught: std::thread::Result<impl Sized>) -> String {
    let Err(payload) = caught else {
        panic!("the call returned");
    };
    match payload.downcast::<String>() {
        Ok(text) => *text,
        Err(_) => panic!("the panic carries no formatted message"),
    }
}

#[test]
fn the_group_kill_case_refuses_to_start_a_role_the_kernel_would_reap() {
    const NAME: &str = "the_group_kill_case_refuses_to_start_a_role_the_kernel_would_reap";
    if started_again(START).is_some() {
        let said = refusal(std::panic::catch_unwind(|| {
            ended_role_leaves_nothing(NAME, Ending::GroupKill, false);
        }));
        assert!(said.starts_with(UNHELD), "{said}");
        return;
    }
    again(NAME, ignoring_sigchld);
}

#[test]
fn a_wait_for_a_child_the_kernel_reaped_ends_at_once_and_sends_no_signal() {
    const NAME: &str = "a_wait_for_a_child_the_kernel_reaped_ends_at_once_and_sends_no_signal";
    if started_again(START).is_some() {
        assert!(sigchld_ignored(), "the role handles SIGCHLD");
        let child = forked(|| 0);
        let begun = Instant::now();
        let said = refusal(std::panic::catch_unwind(|| exit_of(child)));
        assert!(said.contains(UNWAITED), "{said}");
        assert!(begun.elapsed() < BOUND, "the wait ran to its bound");
        return;
    }
    again(NAME, ignoring_sigchld);
}

fn a_wait_ends_at_its_bound(name: &str, refused: libc::c_long, ends: bool) {
    if started_again(START).is_some() {
        let [far, near] = pair().expect("the holding socket is made");
        filtered([refused; 2], None, REFUSED).expect("the role's filter is installed");
        let child = forked(|| {
            let mut byte = 0_u8;
            // SAFETY: `close` and `read` are async-signal-safe after `fork`. `byte` remains
            // writable for the one-byte `read`.
            unsafe {
                libc::close(near.as_raw_fd());
                libc::read(far.as_raw_fd(), (&raw mut byte).cast(), 1);
            }
            0
        });
        let bound = Duration::from_millis(300);
        let begun = Instant::now();
        let said = refusal(std::panic::catch_unwind(|| exit_within(child, bound)));
        let took = begun.elapsed();
        assert!(said.contains("ran on 300ms"), "{said}");
        assert!(took >= bound, "the wait gave up in {took:?}");
        assert!(took < BOUND, "the wait ran {took:?}");
        if ends {
            assert!(own_child(child).is_none(), "the child ran on past the wait");
            let sleeper = Owned::started(sleeper().spawn().expect("the sleeper starts"));
            let id = sleeper.id;
            let waited = AssertUnwindSafe(|| sleeper.within(bound, "the sleeper"));
            let said = refusal(std::panic::catch_unwind(waited));
            assert!(said.contains("the sleeper ran on 300ms"), "{said}");
            assert!(own_child(id).is_none(), "the sleeper ran on past the wait");
        } else {
            drop(near);
            assert_eq!(exit_of(child), Some(0), "the child ends with its socket");
        }
        return;
    }
    again(name, |_| ());
}

#[test]
fn a_wait_that_reaches_its_bound_ends_the_child_through_its_process_descriptor() {
    const NAME: &str =
        "a_wait_that_reaches_its_bound_ends_the_child_through_its_process_descriptor";
    a_wait_ends_at_its_bound(NAME, libc::SYS_kill, true);
}

#[test]
fn a_wait_ends_at_its_bound_where_the_child_takes_no_signal() {
    const NAME: &str = "a_wait_ends_at_its_bound_where_the_child_takes_no_signal";
    a_wait_ends_at_its_bound(NAME, libc::SYS_pidfd_send_signal, false);
}

#[test]
fn a_process_started_with_sigchld_ignored_is_arranged_and_keeps_the_disposition() {
    const NAME: &str =
        "a_process_started_with_sigchld_ignored_is_arranged_and_keeps_the_disposition";
    if started_again(START).is_some() {
        let grouped = arranged().grouped;
        assert_eq!(arranged(), Arranged { grouped, ..ALL });
        assert!(sigchld_ignored(), "the role handles SIGCHLD");
        return;
    }
    again(NAME, ignoring_sigchld);
}

const HOLD_MS: libc::c_int = 300_000;

fn told_and_released(gate: &OwnedFd, ready: bool, wait: libc::c_int) -> libc::c_int {
    let told = said(gate, if ready { HANDED } else { CROWDED });
    libc::c_int::from(!(told && answered(gate, wait).is_some()))
}

#[test]
fn the_watcher_of_a_process_that_leads_no_group_answers_the_kernel_s_group_support() {
    const NAME: &str =
        "the_watcher_of_a_process_that_leads_no_group_answers_the_kernel_s_group_support";
    if started_again(START).is_some() {
        let (group, own) = (rustix::process::getpgrp(), rustix::process::getpid());
        assert_ne!(group, own, "the role leads its group");
        let [gate, kept] = pair().expect("the gate is made");
        let leader = forked(|| {
            // SAFETY: `setpgid` is async-signal-safe after `fork`.
            let led = unsafe { libc::setpgid(0, 0) } == 0;
            told_and_released(&gate, led, ANSWER_MS)
        });
        assert_eq!(
            answered(&kept, ANSWER_MS),
            Some(HANDED),
            "the child leads a group"
        );
        let pin = own_child(leader).expect("the leader is held");
        let supported = signalled(&pin, 0, libc::PIDFD_SIGNAL_PROCESS_GROUP).is_ok();
        assert!(said(&kept, HANDED), "the leader is released");
        assert_eq!(exit_of(leader), Some(0), "the leader ends");
        assert_eq!(
            arranged().grouped,
            supported,
            "the watcher's answer beside a group probe of this kernel"
        );
        return;
    }
    // SAFETY: `getppid`, `getpgid` and `setpgid` are async-signal-safe after `fork`.
    again(NAME, |role| unsafe {
        role.pre_exec(|| match libc::setpgid(0, libc::getpgid(libc::getppid())) {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        });
    });
}

static NOTED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

extern "C" fn noted(_signal: libc::c_int) {
    NOTED.fetch_add(1, Ordering::SeqCst);
}

#[test]
fn a_startup_wait_that_signals_interrupt_ends_at_its_bound() {
    const NAME: &str = "a_startup_wait_that_signals_interrupt_ends_at_its_bound";
    if started_again(START).is_some() {
        struct Stopping<'a>(&'a AtomicBool);
        impl Drop for Stopping<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        // SAFETY: All-zero bytes form a valid `sigaction`.
        let (installed, waiting) = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = noted as extern "C" fn(libc::c_int) as libc::sighandler_t;
            let installed = libc::sigaction(libc::SIGUSR1, &raw const action, std::ptr::null_mut());
            (installed, libc::pthread_self())
        };
        assert_eq!(installed, 0, "{}", io::Error::last_os_error());
        let [far, _near] = pair().expect("the silent socket is made");
        let done = AtomicBool::new(false);
        let (answer, took) = std::thread::scope(|scope| {
            scope.spawn(|| {
                let begun = Instant::now();
                while !done.load(Ordering::SeqCst) && begun.elapsed() < Duration::from_secs(3) {
                    // SAFETY: The waiting thread runs the scope, which joins this sender on
                    // return and on unwind, so `waiting` names a live thread.
                    unsafe { libc::pthread_kill(waiting, libc::SIGUSR1) };
                    std::thread::sleep(Duration::from_millis(20));
                }
            });
            let _stopping = Stopping(&done);
            let begun = Instant::now();
            let answer = answered(&far, 300);
            (answer, begun.elapsed())
        });
        assert_eq!(answer, None, "a silent socket answered");
        assert!(
            NOTED.load(Ordering::SeqCst) > 0,
            "no signal reached the waiting thread"
        );
        assert!(
            took >= Duration::from_millis(300),
            "the wait ended in {took:?}"
        );
        assert!(
            took < Duration::from_secs(2),
            "the wait of 300 ms ran {took:?}"
        );
        return;
    }
    again(NAME, |_| ());
}

#[test]
fn the_watcher_drops_an_ended_child_while_the_poll_of_its_whole_set_fails() {
    const NAME: &str = "the_watcher_drops_an_ended_child_while_the_poll_of_its_whole_set_fails";
    if started_again(START).is_some() {
        let [far, near] = pair().expect("the record socket is made");
        let queue = fcntl_dupfd_cloexec(&far, FLOOR).expect("the record socket is copied");
        let gates: [[OwnedFd; 2]; 3] = std::array::from_fn(|_| pair().expect("a gate is made"));
        let process = forked(|| told_and_released(&gates[0][0], true, ANSWER_MS));
        let parent = own_child(process).expect("the stand-in of the test process is held");
        let (done, left) = mpsc::channel();
        let following = std::thread::spawn(move || {
            let _the_case_ended_first = done.send(followed(&far, &parent, false));
        });
        let sender = |gate: &OwnedFd| {
            let hands = || handed(near.as_raw_fd(), ANSWER_MS);
            forked(|| told_and_released(gate, hands(), ANSWER_MS))
        };
        let (leaving, staying) = (sender(&gates[1][0]), sender(&gates[2][0]));
        for gate in &gates {
            assert_eq!(
                answered(&gate[1], ANSWER_MS),
                Some(HANDED),
                "a child is ready"
            );
        }
        let [process, leaving, staying] = [process, leaving, staying].map(Owned::forked);
        let found = limited(2);
        assert!(said(&near, CROWDED), "a record of another form is sent");
        let begun = Instant::now();
        while rustix::io::ioctl_fionread(&queue).expect("the socket's queue reads") != 0 {
            assert!(
                begun.elapsed() < BOUND,
                "the watcher left the record unread"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(said(&gates[1][1], HANDED), "the leaving child is released");
        let staying_id = staying.id;
        let gone = leaving.within(BOUND, "the leaving child");
        assert!(said(&gates[0][1], HANDED), "the stand-in is released");
        let left = left.recv_timeout(BOUND);
        limited(found.rlim_cur);
        let left = left
            .expect("the watcher returns at the end of the stand-in")
            .expect("the end of the stand-in is known");
        following.join().expect("the watcher's thread ends");
        let names: Vec<String> = left.iter().map(|child| named(&child.pin)).collect();
        assert_eq!(names, [staying_id.to_string()], "the children left held");
        assert!(said(&gates[2][1], HANDED), "the staying child is released");
        let ends = [
            gone,
            process.within(BOUND, "the stand-in"),
            staying.within(BOUND, "the staying child"),
        ];
        for status in ends {
            assert!(
                libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
                "{status}"
            );
        }
        return;
    }
    again(NAME, |_| ());
}

fn blocked(signal: libc::c_int) -> bool {
    // SAFETY: all-zero bytes are a valid `sigset_t`. With a null new set, `sigprocmask` copies
    // the thread's mask into `now`.
    unsafe {
        let mut now: libc::sigset_t = std::mem::zeroed();
        libc::sigprocmask(libc::SIG_BLOCK, std::ptr::null(), &raw mut now) == 0
            && libc::sigismember(&raw const now, signal) == 1
    }
}

fn handing_under_a_mask(near: &OwnedFd, wait: libc::c_int, unrestored: bool) -> libc::pid_t {
    forked(|| {
        // SAFETY: all-zero bytes are a valid `sigset_t`, and each signal-set call reads or
        // writes the local set `other`.
        let masked = unsafe {
            let mut other: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&raw mut other);
            libc::sigaddset(&raw mut other, libc::SIGUSR2);
            libc::sigprocmask(libc::SIG_BLOCK, &raw const other, std::ptr::null_mut()) == 0
        };
        let restore = [libc::SYS_rt_sigprocmask; 2];
        let how = Some(libc::SIG_SETMASK.unsigned_abs());
        if !masked || (unrestored && filtered(restore, how, REFUSED).is_err()) {
            return 8;
        }
        let passed = handed(near.as_raw_fd(), wait);
        libc::c_int::from(passed)
            | libc::c_int::from(blocked(libc::SIGUSR2)) << 1
            | libc::c_int::from(blocked(ACK)) << 2
    })
}

#[test]
fn a_handoff_restores_the_signal_mask_it_found_and_fails_where_it_cannot() {
    let [far, near] = pair().expect("the record socket is made");
    let mut held = Vec::<Held>::new();
    for (unrestored, ends) in [(false, 0b011), (true, 0b110)] {
        let sender = handing_under_a_mask(&near, ANSWER_MS, unrestored);
        assert!(readable(&far), "the record arrives");
        assert!(received(&far, &mut held), "the socket stays open");
        assert_eq!(
            exit_of(sender),
            Some(ends),
            "handed (1), SIGUSR2 blocked (2) and the acknowledgment's signal blocked (4), with \
             the restore refused: {unrestored}"
        );
    }
    let sender = handing_under_a_mask(&near, 200, false);
    let _held_unacknowledged = handed_record(&far);
    assert_eq!(
        exit_of(sender),
        Some(0b110),
        "an unacknowledged handoff leaves the acknowledgment's signal blocked"
    );
}

fn carrying(socket: &OwnedFd, text: &[u8], carried: &[RawFd]) -> bool {
    let mut text = libc::iovec {
        iov_base: text.as_ptr().cast_mut().cast(),
        iov_len: text.len(),
    };
    let mut room = [0_u64; 8];
    assert!(
        carried.len() <= 3,
        "a record of the cases carries a few descriptors"
    );
    let width = libc::c_uint::try_from(size_of_val(carried)).expect("a few descriptors");
    // SAFETY: All-zero bytes form a valid `msghdr`.
    unsafe {
        assert!(libc::CMSG_SPACE(width) as usize <= size_of_val(&room));
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &raw mut text;
        message.msg_iovlen = 1;
        if !carried.is_empty() {
            message.msg_control = room.as_mut_ptr().cast();
            message.msg_controllen = libc::CMSG_SPACE(width) as _;
            let header = libc::CMSG_FIRSTHDR(&raw const message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(width) as _;
            let data = libc::CMSG_DATA(header).cast::<RawFd>();
            std::ptr::copy_nonoverlapping(carried.as_ptr(), data, carried.len());
        }
        let whole = text.iov_len as isize;
        libc::sendmsg(socket.as_raw_fd(), &raw const message, libc::MSG_NOSIGNAL) == whole
    }
}

#[test]
fn a_record_of_another_form_is_refused_and_what_it_carries_is_closed() {
    const NAME: &str = "a_record_of_another_form_is_refused_and_what_it_carries_is_closed";
    if started_again(START).is_some() {
        let [far, near] = pair().expect("the record socket is made");
        let [_kept, other] = pair().expect("the other socket is made");
        let own = pidfd(std::process::id()).expect("the role's process descriptor opens");
        let (own, other) = (own.as_raw_fd(), other.as_raw_fd());
        let open = || {
            fs::read_dir("/proc/self/fd")
                .expect("the role's descriptors list")
                .count()
        };
        let before = open();
        let rows: [(&str, &[u8], &[RawFd]); 10] = [
            ("another byte", b"x", &[own]),
            ("two bytes", &[HANDED; 2], &[own]),
            ("three bytes", &[HANDED; 3], &[own]),
            ("no descriptor", &[HANDED], &[]),
            ("two descriptors", &[HANDED], &[own, own]),
            ("three descriptors", &[HANDED], &[own, own, own]),
            ("a descriptor of no process", &[HANDED], &[other]),
            (
                "a passed record with no second descriptor",
                &[PASSED],
                &[own],
            ),
            (
                "a passed record with three descriptors",
                &[PASSED],
                &[own, other, own],
            ),
            (
                "a passed record whose first descriptor names no process",
                &[PASSED],
                &[other, own],
            ),
        ];
        for (name, text, carried) in rows {
            assert!(carrying(&near, text, carried), "{name} is sent");
            assert!(readable(&far), "{name} arrives");
            assert!(matches!(record(&far), Record::Refused), "{name} is taken");
            assert_eq!(open(), before, "{name} left a descriptor open");
        }
        assert!(carrying(&near, &[HANDED], &[own]), "a whole record is sent");
        let pin = handed_record(&far);
        assert_eq!(named(&pin), std::process::id().to_string());
        return;
    }
    again(NAME, |_| ());
}

/// The receiver holds the child of a record that the child's starter passed for it, and queues
/// that child no acknowledgment: the child blocks the acknowledgment's signal ahead of the record
/// and reads none pending behind its receipt. The receiver answers the starter in the child's
/// place: it sends [`TAKEN`] on the socket end that the record carried and closes that end. The
/// case rejects a receiver that refuses the record, one that acknowledges it as it acknowledges
/// a handoff, one that holds the child and tells its starter nothing, and one that keeps the
/// answer's end open.
#[test]
fn a_passed_record_is_held_and_its_child_takes_no_acknowledgment() {
    let [far, near] = pair().expect("the record socket is made");
    let [parent, child] = pair().expect("the release socket is made");
    let blocked = forked(|| {
        // SAFETY: all-zero bytes are a valid `sigset_t`, and each signal-set call reads or writes
        // a local set. Each call is async-signal-safe.
        unsafe {
            let mut wake: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&raw mut wake);
            libc::sigaddset(&raw mut wake, ACK);
            if libc::sigprocmask(libc::SIG_BLOCK, &raw const wake, std::ptr::null_mut()) != 0
                || !said(&child, GO)
                || answered(&child, ANSWER_MS) != Some(GO)
            {
                return 2;
            }
            let mut pending: libc::sigset_t = std::mem::zeroed();
            if libc::sigpending(&raw mut pending) != 0 {
                return 2;
            }
            libc::sigismember(&raw const pending, ACK)
        }
    });
    assert_eq!(answered(&parent, ANSWER_MS), Some(GO), "the child blocks");
    let pin = pidfd(blocked.unsigned_abs()).expect("the child's process descriptor opens");
    let [answer, starter] = pair().expect("the answer's socket is made");
    let carried = [pin.as_raw_fd(), answer.as_raw_fd()];
    let mut left = ANSWER_MS;
    assert!(
        sent(near.as_raw_fd(), &[PASSED], carried, &mut left),
        "the record is sent"
    );
    drop(answer);
    assert!(readable(&far), "the record arrives");
    let mut held = Vec::<Held>::new();
    assert!(received(&far, &mut held), "the socket stays open");
    let names: Vec<String> = held.iter().map(|child| named(&child.pin)).collect();
    let told = (answered(&starter, ANSWER_MS), hung_up(&starter));
    assert!(said(&parent, GO), "the child is released");
    assert_eq!(
        (names, exit_of(blocked)),
        (vec![blocked.to_string()], Some(0)),
        "the receiver holds the child, which reads no acknowledgment pending"
    );
    assert_eq!(
        told,
        (Some(TAKEN), true),
        "the receiver answers the starter and closes the answer's end"
    );
}

/// A passed record that the receiver's descriptor table cannot take whole is refused whole,
/// and its starter reads the close of the answer's end. Each row sends one record, fills the
/// role's descriptor table and frees the row's count of numbers ahead of the read. With one
/// number free the kernel delivers the child's descriptor and not the answer's end; with none
/// it delivers neither. In both rows the receiver holds no child and keeps no descriptor of
/// the record, and the starter's end, which got no byte, reads the end of its stream: the
/// kernel closed each descriptor that it did not deliver. The case rejects a receiver that
/// holds the child of a record whose answer's end it did not get, whose starter would wait out
/// its bound, and a receiver that keeps the delivered descriptor open.
#[test]
fn a_passed_record_cut_at_a_full_table_is_refused_whole_and_its_starter_reads_the_close() {
    const NAME: &str =
        "a_passed_record_cut_at_a_full_table_is_refused_whole_and_its_starter_reads_the_close";
    if started_again(START).is_none() {
        return again(NAME, |_| ());
    }
    let own = pidfd(std::process::id()).expect("the role's process descriptor opens");
    for free in [1, 0] {
        let [far, near] = pair().expect("the record socket is made");
        let [answer, starter] = pair().expect("the answer's socket is made");
        let carried = [own.as_raw_fd(), answer.as_raw_fd()];
        let went = sent(near.as_raw_fd(), &[PASSED], carried, &mut 0);
        drop(answer);
        let mut copies = filled(&far);
        copies.truncate(copies.len() - free);
        let mut held = Vec::<Held>::new();
        let open = received(&far, &mut held);
        let mut left = Vec::new();
        while let Ok(copy) = fcntl_dupfd_cloexec(&far, FLOOR) {
            left.push(copy);
        }
        let left = left.len();
        drop(copies);
        assert!(
            went && open,
            "premise: {free} free: the record is sent and read"
        );
        assert!(held.is_empty(), "{free} free: the receiver holds a child");
        assert_eq!(left, free, "{free} free: the numbers free behind the read");
        assert_eq!(
            (answered(&starter, ANSWER_MS), hung_up(&starter)),
            (None, true),
            "{free} free: the starter reads the close of the answer's end"
        );
    }
}

/// `unread` returns whether `socket` comes to hold `records` unread records of one byte each
/// within [`BOUND`]. The kernel counts the unread bytes of a sequenced-packet socket over all
/// its records (`FIONREAD`).
fn unread(socket: &OwnedFd, records: u64) -> bool {
    let begun = Instant::now();
    loop {
        let bytes = rustix::io::ioctl_fionread(socket);
        if bytes.is_err() || bytes == Ok(records) || begun.elapsed() > BOUND {
            return bytes == Ok(records);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Two starters pass at once: one a process descriptor, which the receiver holds, and one a
/// descriptor that names no process, which the receiver refuses. The receiver reads no record
/// until the socket holds both, so the two starters wait for their answers together, and each
/// reads the answer to its own record, whichever of the two was sent first. The role runs the
/// handoff over a socket of the case, which stands in the place of its watcher's. The case
/// rejects a handoff whose answers travel on a channel that the starters share, where one
/// starter takes the other's answer, and a handoff that returns `Ok` with no answer read.
#[test]
fn two_starters_that_pass_at_once_each_read_the_answer_to_their_own_record() {
    const NAME: &str = "two_starters_that_pass_at_once_each_read_the_answer_to_their_own_record";
    /// Each round sends the two records in the order that the round before it did not.
    const ROUNDS: usize = 16;
    if started_again(START).is_none() {
        return again(NAME, |_| ());
    }
    let [far, near] = pair().expect("the record socket is made");
    let [_kept, other] = pair().expect("the other socket is made");
    let own = pidfd(std::process::id()).expect("the role's process descriptor opens");
    let told = |answer: std::thread::Result<io::Result<()>>| {
        let answer = answer.expect("the starter's thread returns");
        answer.map_err(|error| error.to_string())
    };
    let mut held = Vec::<Held>::new();
    let watchers = REPORT.swap(near.as_raw_fd(), Ordering::SeqCst);
    let rounds: Vec<_> = (0..ROUNDS)
        .map(|round| {
            let sends = match round % 2 {
                0 => [&own, &other],
                _ => [&other, &own],
            };
            std::thread::scope(|scope| {
                let first = scope.spawn(|| passed(sends[0]));
                let one = unread(&far, 1);
                let second = scope.spawn(|| passed(sends[1]));
                let stood = one && unread(&far, 2) && received(&far, &mut held);
                (stood, [first, second].map(|starter| told(starter.join())))
            })
        })
        .collect();
    REPORT.store(watchers, Ordering::SeqCst);
    let refused = || Err("the watcher took no descriptor from the record".to_owned());
    for (round, (stood, answers)) in rounds.into_iter().enumerate() {
        assert!(
            stood,
            "premise: round {round}: the socket held both records at the receiver's read"
        );
        let expected = match round % 2 {
            0 => [Ok(()), refused()],
            _ => [refused(), Ok(())],
        };
        assert_eq!(answers, expected, "round {round}");
    }
    let names: Vec<String> = held.iter().map(|child| named(&child.pin)).collect();
    assert_eq!(
        names,
        vec![std::process::id().to_string(); ROUNDS],
        "the receiver holds the process of each round and nothing else"
    );
}

/// A handoff whose record gets no answer ends at its bound with an error of its own kind. The
/// role runs the handoff over a socket of the case whose receiver reads nothing until the
/// handoff has returned: the answer's end then stands unread inside the record, and the
/// starter reads neither a byte nor a close. The case rejects a handoff that waits with no
/// bound, which gives the case no answer inside three times [`ANSWER_MS`], one that returns
/// `Ok` with no answer read, and one that reads silence as the watcher's refusal. A receiver
/// that reads the record behind the bound holds its process all the same.
#[test]
fn a_handoff_that_gets_no_answer_ends_at_its_bound_as_unanswered() {
    const NAME: &str = "a_handoff_that_gets_no_answer_ends_at_its_bound_as_unanswered";
    if started_again(START).is_none() {
        return again(NAME, |_| ());
    }
    let [far, near] = pair().expect("the record socket is made");
    let own = pidfd(std::process::id()).expect("the role's process descriptor opens");
    let watchers = REPORT.swap(near.as_raw_fd(), Ordering::SeqCst);
    let (told, answer) = mpsc::channel();
    std::thread::spawn(move || {
        let ended = passed(&own).map_err(|error| (error.kind(), error.to_string()));
        told.send(ended)
    });
    let bound = Duration::from_millis(ANSWER_MS.unsigned_abs().into());
    let ended = answer.recv_timeout(bound * 3).ok();
    let mut held = Vec::<Held>::new();
    let open = received(&far, &mut held);
    REPORT.store(watchers, Ordering::SeqCst);
    let unanswered = "the watcher left the record unanswered inside its bound".to_owned();
    assert_eq!(ended, Some(Err((io::ErrorKind::TimedOut, unanswered))));
    let names: Vec<String> = held.iter().map(|child| named(&child.pin)).collect();
    assert_eq!(
        (open, names),
        (true, vec![std::process::id().to_string()]),
        "the receiver takes the record behind the bound"
    );
}

fn narrow_calls(name: &str, text: &str) -> Vec<String> {
    let tokens = rust_tokens::read(text).unwrap_or_else(|refused| {
        let (line, reason) = (refused.line(), refused.reason());
        panic!("{name}: line {line} does not lex: {reason}")
    });
    let entries = tokens.entries();
    let word = |at: usize| {
        let spelled = &text[entries[at].range()];
        spelled.strip_prefix("r#").unwrap_or(spelled)
    };
    let grouped = |at: usize| {
        entries.get(at).is_some_and(|entry| {
            matches!(
                entry.kind(),
                Kind::Group {
                    bracket: Bracket::Parenthesis,
                    ..
                }
            )
        })
    };
    let full = |operand: &Vec<usize>| match operand[..] {
        [zero] => word(zero) == "ZERO",
        [to, colons, from, group] if grouped(group) => {
            [word(to), word(colons), word(from)] == ["Word", "::", "from"]
        }
        [.., cast, to] => [word(cast), word(to)] == ["as", "Word"],
        _ => false,
    };
    let mut found = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        let called = grouped(at + 1) && entries[at + 1].group() == entry.group();
        if !(matches!(entry.kind(), Kind::Ident { .. }) && called) {
            continue;
        }
        let (callee, line) = (word(at), entry.line());
        if ["prctl", "fcntl", "ioctl", "try_clone"].contains(&callee) {
            found.push(format!("{name}:{line}: {callee} is called"));
        }
        if callee != "syscall" {
            continue;
        }
        let mut operands = vec![Vec::new()];
        for (index, _) in tokens.direct_entries(Some(at + 1)).into_iter().flatten() {
            match word(index) {
                "," => operands.push(Vec::new()),
                _ => operands.last_mut().expect("one operand stands").push(index),
            }
        }
        if operands.last().is_some_and(Vec::is_empty) {
            operands.pop();
        }
        if operands.len() != 7 {
            let count = operands.len();
            found.push(format!("{name}:{line}: syscall passes {count} operands"));
        } else if !operands[1..].iter().all(full) {
            found.push(format!("{name}:{line}: syscall passes a narrow operand"));
        }
    }
    found
}

#[test]
fn each_raw_call_of_the_watcher_and_of_its_cases_passes_six_full_words() {
    let sources = [
        ("watched.rs", include_str!("watched.rs")),
        ("watcher.rs", include_str!("watcher.rs")),
        ("watcher_tests.rs", include_str!("watcher_tests.rs")),
    ];
    let found: Vec<String> = sources
        .iter()
        .flat_map(|(name, text)| narrow_calls(name, text))
        .collect();
    assert_eq!(found, Vec::<String>::new());
    let rows = [
        (
            "libc::syscall(libc::SYS_capset, &raw const header, sets.as_ptr())",
            "plant:1: syscall passes 3 operands",
        ),
        (
            "libc::syscall(n, id, ZERO, ZERO, ZERO, ZERO, ZERO)",
            "plant:1: syscall passes a narrow operand",
        ),
        (
            "libc::syscall(n, Word::from(id) as i32, ZERO, ZERO, ZERO, ZERO, ZERO)",
            "plant:1: syscall passes a narrow operand",
        ),
        (
            "libc::prctl(libc::PR_GET_PDEATHSIG, &raw mut death, none, none, none)",
            "plant:1: prctl is called",
        ),
        (
            "let mode = 1;\nlibc::prctl(libc::PR_SET_SECCOMP, mode, &raw const program)",
            "plant:2: prctl is called",
        ),
        (
            "let spare = report.try_clone();",
            "plant:1: try_clone is called",
        ),
        (
            "libc::fcntl(fd, libc::F_SETFD, kept)",
            "plant:1: fcntl is called",
        ),
    ];
    for (text, refusal) in rows {
        assert_eq!(narrow_calls("plant", text), [refusal], "{text}");
    }
    let whole = "libc::syscall(n, Word::from(id), ZERO, (&raw const info) as Word, \
                 flags as Word, sets.as_ptr() as Word, ZERO,)";
    assert_eq!(narrow_calls("plant", whole), Vec::<String>::new());
    let named = "let prctl = libc::prctl;\nlet names = [\"syscall(1)\", \"try_clone()\"];";
    assert_eq!(narrow_calls("plant", named), Vec::<String>::new());
}

/// `prepare` gives the body of the function that `text` registers as the prepare handler of its
/// one call of `pthread_atfork`: the body's tokens other than brackets, joined by one space. It
/// gives a line that says what is missing where `text` holds no such call or no such body.
fn prepare(text: &str) -> String {
    let tokens = rust_tokens::read(text).expect("the source lexes");
    let entries = tokens.entries();
    let word = |at: usize| entries.get(at).map_or("", |entry| &text[entry.range()]);
    let calls: Vec<usize> = (0..entries.len())
        .filter(|at| word(*at) == "pthread_atfork")
        .collect();
    // Each group stands ahead of its contents: `pthread_atfork`, `(..)`, `Some`, `(..)`, the name.
    let [call] = calls[..] else {
        return format!("{} calls of pthread_atfork", calls.len());
    };
    let name = word(call + 4);
    let defined = (0..entries.len()).find(|at| word(*at) == "fn" && word(at + 1) == name);
    let Some(body) = defined
        .map(|at| at + 3)
        .filter(|at| word(*at).starts_with('{'))
    else {
        return format!("no body of a prepare handler named {name:?}");
    };
    let leaves: Vec<&str> = entries[body + 1..]
        .iter()
        .take_while(|entry| entry.range().start < entries[body].range().end)
        .filter(|entry| !matches!(entry.kind(), Kind::Group { .. }))
        .map(|entry| &text[entry.range()])
        .collect();
    leaves.join(" ")
}

/// The prepare handler that `arrange` registers reads the process's id and stores it, and does
/// nothing else: a handler that waits on an initializer or takes the allocator's locks hangs a
/// `fork` that a signal handler makes on a thread it interrupted there. The case reads the
/// handler's body from the source's tokens and turns down a body that also trims.
///
/// The trim is claimed in normal context, by `claim_where_due` with the times the case supplies
/// and a trimmer that counts. No process claims but the one `arrange` ran in, with its handlers
/// registered, behind its first `fork`, and the clock is read for no other. The first call
/// starts the clock and claims nothing; one claim falls due two seconds behind it and one more
/// two seconds behind each claim, with no second claim at one time.
#[test]
fn the_prepare_handler_stores_the_forker_alone_and_a_trim_is_claimed_once_when_due() {
    const STORE: &str = "FORKER . store unsafe libc :: getpid , Ordering :: SeqCst ;";
    assert_eq!(prepare(include_str!("watcher.rs")), STORE);
    let registered = "libc::pthread_atfork(Some(entering), None, Some(forked));";
    let stores = "extern \"C\" fn entering() { \
                  FORKER.store(unsafe { libc::getpid() }, Ordering::SeqCst); }";
    let trims = "extern \"C\" fn entering() { let own = unsafe { libc::getpid() }; \
                 FORKER.store(own, Ordering::SeqCst); \
                 if own == OWNER.load(Ordering::SeqCst) { trim(); } }";
    assert_eq!(prepare(&format!("{registered}\n{stores}")), STORE);
    assert_ne!(prepare(&format!("{registered}\n{trims}")), STORE);
    assert_eq!(prepare(stores), "0 calls of pthread_atfork");

    #[cfg(target_env = "gnu")]
    {
        let (claimed, count) = (
            std::sync::atomic::AtomicU64::new(0),
            std::cell::Cell::new(0),
        );
        let unread = || -> u64 { panic!("the clock is read for a process that may not trim") };
        let trim = || count.set(count.get() + 1);
        for (handled, ids) in [(false, [7, 7, 7]), (true, [7, 7, 8]), (true, [7, 0, 7])] {
            super::claim_where_due(handled, ids, &claimed, unread, trim);
        }
        assert_eq!((claimed.load(Ordering::SeqCst), count.get()), (0, 0));
        let rows = [
            (1, 0),
            (2_000, 0),
            (2_001, 1),
            (2_001, 1),
            (4_000, 1),
            (4_001, 2),
        ];
        for (now, trimmed) in rows {
            super::claim_where_due(true, [7, 7, 7], &claimed, || now, trim);
            assert_eq!(count.get(), trimmed, "at {now} ms");
        }
    }
}

#[test]
fn the_process_that_runs_the_chaos_cases_is_arranged_before_main() {
    let Arranged {
        withheld,
        handled,
        watched,
        ..
    } = arranged();
    assert!(
        withheld,
        "close_range with CLOSE_RANGE_CLOEXEC (Linux 5.11) failed, so a program this process \
         starts inherits the descriptors above 2 that the process was started with"
    );
    assert!(
        handled,
        "pthread_atfork failed, so a forked child requests no SIGKILL and reaches no watcher"
    );
    assert!(
        watched,
        "no watcher answered at startup, so no process ends the children this process leaves"
    );
    let id =
        std::any::type_name_of_val(&the_process_that_runs_the_chaos_cases_is_arranged_before_main);
    let id = id.split_once("::").map_or(id, |(_, path)| path);
    let row = crate::hook::Check::Judges.row();
    let filters: Vec<&str> = row
        .argv
        .iter()
        .copied()
        .skip_while(|&word| word != "--")
        .skip(1)
        .collect();
    assert!(
        !filters.is_empty() && filters.iter().all(|filter| !filter.starts_with('-')),
        "the words behind `--` of the chaos row are filters: {filters:?}"
    );
    assert!(
        filters.iter().any(|filter| id.contains(filter)),
        "no filter of the chaos row, {filters:?}, selects {id}"
    );
}

/// The size in bytes of the block the role frees first and of the run of chunks it then holds.
/// On a 64-bit target the free of a mapped block of this size raises glibc's trim threshold to
/// about twice the block's chunk in a process whose threshold no `mallopt` call has set. On a
/// 32-bit target glibc raises its thresholds for a mapped chunk of at most 512 KiB, and this
/// block raises none.
#[cfg(target_env = "gnu")]
const RUN: usize = 8 << 20;

/// The size in bytes of one chunk of the run: below glibc's mmap threshold of 128 KiB, so each
/// chunk comes from an arena.
#[cfg(target_env = "gnu")]
const CHUNK: usize = 64 << 10;

/// `anonymous` reads the anonymous memory in kilobytes of the process `id`, resident and swapped,
/// from one read of that process's `smaps_rollup`, which the kernel sums from the process's page
/// tables at the read. The sum holds the process's stacks and written data beside its arenas,
/// the private copies of a file's pages that it wrote among them. It holds no page that a file
/// backs, but for the part of a shared-memory object the process maps that is swapped out, which
/// the kernel counts under `Swap:`. It returns `None` where the file does not read or lacks one
/// of the two lines, as for a process that has ended.
#[cfg(target_env = "gnu")]
fn anonymous(id: u32) -> Option<usize> {
    let rollup = fs::read_to_string(format!("/proc/{id}/smaps_rollup")).ok()?;
    let kilobytes = |field: &str| -> Option<usize> {
        let size = rollup.lines().find_map(|line| line.strip_prefix(field))?;
        size.trim().strip_suffix(" kB")?.parse().ok()
    };
    kilobytes("Anonymous:")?.checked_add(kilobytes("Swap:")?)
}

/// `role_s_end` gives the exit status of the role `name` on a line of its own and then the
/// role's standard output and standard error as the blocks of [`crate::restart::reported`] under
/// the role's case id, each stream as [`crate::restart::decoded`] reads it. A libtest summary
/// that the role printed stands quoted there, so it reads as no summary of the case that prints
/// the text.
#[cfg(target_env = "gnu")]
fn role_s_end(name: &str, output: &Output) -> String {
    let report = crate::restart::reported(
        &case_id(module_path!(), name),
        &crate::restart::decoded(&output.stdout),
        &crate::restart::decoded(&output.stderr),
    );
    format!("{}\n{report}", output.status)
}

/// A failed libtest summary of a role goes into the text of [`role_s_end`] quoted: the status
/// stands on the first line, the summary's words stand once for each stream, and no line of the
/// text starts as a summary does. The case turns down a text that copies a stream of the role as
/// it stands, which gives the report of the case that prints it a second summary. Each summary
/// stands under its own stream's header: the standard output's ahead of the header of the quoted
/// standard error, and the standard error's behind it.
#[cfg(target_env = "gnu")]
#[test]
fn a_role_s_failed_summary_stands_quoted_in_the_text_of_its_end() {
    const SUMMARY: &str = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured";
    const OTHER: &str = "test result: FAILED. 2 passed; 3 failed; 0 ignored; 0 measured";
    let output = Output {
        status: ExitStatus::from_raw(101 << 8),
        stdout: format!("running 1 test\ntest a ... FAILED\n\n{SUMMARY}\n").into_bytes(),
        stderr: format!("error: test failed\n{OTHER}\n").into_bytes(),
    };
    let text = role_s_end("a", &output);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.first(), Some(&"exit status: 101"), "{text}");
    let quoted = |line: &str| line.ends_with(SUMMARY) && !line.starts_with("test result:");
    assert_eq!(
        lines.iter().filter(|line| quoted(line)).count(),
        1,
        "{text}"
    );
    let other = |line: &str| line.ends_with(OTHER) && !line.starts_with("test result:");
    assert_eq!(lines.iter().filter(|line| other(line)).count(), 1, "{text}");
    let header = crate::red_green::expected::QUOTED[1];
    let header = lines.iter().position(|line| line.starts_with(header));
    let ahead = lines.iter().position(|line| quoted(line));
    let behind = lines.iter().position(|line| other(line));
    assert!(ahead < header && header < behind, "{text}");
    assert!(
        !lines.iter().any(|line| line.starts_with("test result:")),
        "{text}"
    );
}

/// A process of the test executable returns to the system a run of chunks it frees at the top of
/// an arena, also behind the free of a large mapped block. The role frees a block of [`RUN`]
/// bytes and then holds and frees [`RUN`] bytes of chunks; the case reads the role's anonymous
/// memory from outside the role, ahead of the chunks, with them and behind their free.
///
/// The record of [`arranged`], which the case and the role each read ahead of the readings,
/// rejects a start that makes no `mallopt` call and a start whose call did not take. On a 64-bit
/// target the readings reject a start whose record reads true while glibc still raises its
/// thresholds: under glibc's own setting the free of the block raises the trim threshold to
/// about twice the block's chunk, and the freed chunks stay resident. On a 32-bit target the
/// block raises no threshold, so there the record alone rejects a start. The readings pin neither
/// the option nor the value: a call of another option that ends the raise, or a trim threshold
/// of up to the run's size, passes them.
#[cfg(target_env = "gnu")]
#[test]
fn a_process_started_again_returns_a_freed_run_of_chunks_behind_the_free_of_a_large_block() {
    assert!(arranged().fixed, "`mallopt` took the trim threshold");
    if started_again(START).is_some() {
        let bench = PathBuf::from(std::env::var_os(BENCH).expect("the role is given its bench"));
        // A mark is one byte written to a file the role opens ahead of its first block, and a
        // wait is a read of standard input, whose buffer the first wait makes. So the role's
        // case takes no memory between the run's last chunk and the last reading, and no block
        // of its own stands between the freed run and the arena's top.
        let mut marks = File::create_new(bench.join("marks")).expect("the role opens its marks");
        let mut reached = || {
            io::Write::write_all(&mut marks, b".").expect("the role marks its phase");
            let mut released = [0u8];
            let read = io::stdin().read_exact(&mut released);
            read.expect("the case releases the role behind its reading");
        };
        drop(std::hint::black_box(vec![1u8; RUN]));
        reached();
        let chunks: Vec<Vec<u8>> =
            std::hint::black_box((0..RUN / CHUNK).map(|_| vec![1u8; CHUNK]).collect());
        reached();
        drop(chunks);
        reached();
        return;
    }
    the_role_s_freed_run_read_from_outside();
}

/// `the_role_s_freed_run_read_from_outside` starts the role of
/// `a_process_started_again_returns_a_freed_run_of_chunks_behind_the_free_of_a_large_block` and
/// holds the role's three readings to that case's bounds. It pins the role by the role's id,
/// which names the role alone only while this process holds its children unreaped. In a process
/// that ignores `SIGCHLD` or sets `SA_NOCLDWAIT` on it the kernel would reap the role: there the
/// reader ends in the line [`UNHELD`] and the case fails there, ahead of the role's start. The
/// guard is one read; a disposition changed behind it, or another waiter of the process, stays
/// outside it.
#[cfg(target_env = "gnu")]
fn the_role_s_freed_run_read_from_outside() {
    const NAME: &str =
        "a_process_started_again_returns_a_freed_run_of_chunks_behind_the_free_of_a_large_block";
    const PHASES: [&str; 3] = ["ahead of the run", "with the run", "behind the run's free"];
    if let Err(reaped) = waitable() {
        panic!("{UNHELD}: {reaped}");
    }
    let bench = Scratch::new("watcher-threshold");
    let (mut role, start) = role(NAME, &bench.0);
    role.process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A variable of the caller's environment can set a threshold by itself.
    for (name, _) in std::env::vars_os() {
        let bytes = name.as_encoded_bytes();
        if bytes == b"GLIBC_TUNABLES" || bytes.starts_with(b"MALLOC_") {
            role.env_remove(&name);
        }
    }
    let mut child = role.spawn().expect("the role starts");
    let mut input = child.stdin.take();
    let running = Pinned::child(&child);
    let marks = bench.0.join("marks");
    let mut sizes = Vec::new();
    for (marked, phase) in (0u64..).zip(PHASES) {
        let cutoff = Instant::now() + LIMIT;
        let reached = loop {
            if fs::metadata(&marks).is_ok_and(|marks| marks.len() > marked) {
                break true;
            }
            if running.ended() || Instant::now() >= cutoff {
                break false;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let size = reached.then(|| anonymous(child.id())).flatten();
        let released = input
            .as_mut()
            .is_some_and(|input| io::Write::write_all(input, &[0]).is_ok());
        let Some(size) = size.filter(|_| released) else {
            drop(running);
            let output = settled(child, input);
            panic!(
                "the role did not pass its reading {phase}: {}",
                role_s_end(NAME, &output)
            );
        };
        sizes.push(size);
    }
    running.released();
    let output = settled(child, input);
    assert!(output.status.success(), "{}", role_s_end(NAME, &output));
    start.expect_taken();
    let (before, with, behind) = (sizes[0], sizes[1], sizes[2]);
    // Half the run on each side: the allocator keeps its top padding and returns a free top in
    // whole units of its own, which a later C library can make larger than a page.
    let half = RUN / 2 / 1024;
    assert!(
        with.saturating_sub(before) >= half && behind.saturating_sub(before) < half,
        "{RUN} bytes of chunks at the top of an arena of the role: {before} kB of anonymous \
         memory ahead of them, {with} kB with them and {behind} kB behind their free"
    );
}

/// The case of the trim threshold starts no role in a process that ignores `SIGCHLD`: the kernel
/// would reap the role, and the role's id could then name another process at the pin. The case
/// runs that case's reader in a role started with `SIGCHLD` ignored and turns down a reader that
/// does not end in the line [`UNHELD`] there; it does not hold that the line comes ahead of the
/// role's start.
#[cfg(target_env = "gnu")]
#[test]
fn the_threshold_case_refuses_to_start_a_role_the_kernel_would_reap() {
    const NAME: &str = "the_threshold_case_refuses_to_start_a_role_the_kernel_would_reap";
    if started_again(START).is_some() {
        assert!(sigchld_ignored(), "the role handles SIGCHLD");
        let said = refusal(std::panic::catch_unwind(
            the_role_s_freed_run_read_from_outside,
        ));
        assert!(said.starts_with(UNHELD), "{said}");
        return;
    }
    again(NAME, ignoring_sigchld);
}
