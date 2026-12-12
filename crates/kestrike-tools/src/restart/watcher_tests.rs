use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::io::{self, Read as _};
use std::os::fd::{AsRawFd as _, IntoRawFd as _, OwnedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::{
    ANSWER_MS, Arranged, GROUPED, HANDED, Held, REPORT, Record, UNSIGNALLED, WATCHED, answer,
    arranged, exempt, handed, look, own_child, pair, polled, received, record, said, sent,
    signalled, stands, turned,
};
use crate::chaos_harness::Stopper;
use crate::fixtures::tests::script;
use crate::json::Integer;
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::process_support::{Pinned, marker};
use crate::restart::bounded::{bounded, bounded_started};
use crate::restart::guard::case_id;
use crate::restart::{Start, started_again};
use crate::stand_in::waitable;

const START: &str = "KESTRIKE_TOOLS_WATCHER_ROLE";
const BENCH: &str = "KESTRIKE_TOOLS_WATCHER_BENCH";
const TOKEN: &str = "KESTRIKE_TOOLS_WATCHER_TOKEN";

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
const REAP_MS: libc::c_int = 1_000;

const UNHELD: &str = "the case holds its role unreaped";
const UNWAITED: &str = "left no status to wait for";

const ALL: Arranged = Arranged {
    withheld: true,
    handled: true,
    watched: true,
    grouped: true,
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
/// fork handlers.
fn sleeper() -> Command {
    let mut sleeper = Command::new("/usr/bin/sleep");
    sleeper
        .arg("120")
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
    // SAFETY: the hook runs between `fork` and `exec` and calls `prctl`, which reads its
    // operands as `unsigned long` values.
    unsafe {
        sleeper.pre_exec(|| {
            let none: libc::c_ulong = 0;
            match libc::prctl(libc::PR_SET_PDEATHSIG, none, none, none, none) {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            }
        });
    }
    let id = sleeper.spawn().expect("the plain sleeper starts").id();
    fs::write(bench.join("plain"), format!("{id}\n")).expect("the role writes the id");
}

fn aborts(bench: &Path) -> ! {
    assert_eq!(arranged(), ALL);
    plain(bench);
    assert!(ran(bench, "leaves"), "the stand-in that exits ran");
    let held = bench.to_owned();
    std::thread::spawn(move || ran(&held, "holds"));
    let mut rest = Vec::new();
    let _an_error_ends_the_wait_too = io::stdin().read_to_end(&mut rest);
    let off: libc::c_ulong = 0;
    // SAFETY: `prctl` with `PR_SET_DUMPABLE` reads four `unsigned long` operands by value.
    // Clearing dumpability suppresses both core-file creation and core-handler invocation on
    // `SIGABRT`.
    let cleared = unsafe { libc::prctl(libc::PR_SET_DUMPABLE, off, off, off, off) };
    assert_eq!(cleared, 0, "the role turns its core dump off");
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

fn carriers(bench: &Path) -> usize {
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
        .filter(|&id| Pinned::carrying(id, TOKEN, bench.as_os_str()).is_ok())
        .count()
}

struct Swept<'a>(&'a Path);

impl Drop for Swept<'_> {
    fn drop(&mut self) {
        for _ in 0..50 {
            if carriers(self.0) == 0 {
                break;
            }
        }
    }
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
    let _swept = Swept(&bench.0);
    script(&bench.0.join("holds"), HOLDS);
    script(&bench.0.join("leaves"), LEAVES);
    let path = bench.0.join("pre-push.lock");
    let lock = File::create_new(&path).expect("the lock file is made");
    lock.try_lock().expect("the case takes its lock");
    let descriptor = lock.as_raw_fd();
    let mut role = Command::new(std::env::current_exe().expect("the test executable"));
    role.args(["--exact", "--test-threads=1"])
        .arg(case_id(module_path!(), name))
        .env(BENCH, &bench.0)
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (kept, closed) = (0 as libc::c_ulong, libc::FD_CLOEXEC as libc::c_ulong);
    // SAFETY: `fcntl` is async-signal-safe, as the post-`fork` hook requires.
    unsafe {
        role.pre_exec(move || {
            let mut set = libc::fcntl(descriptor, libc::F_SETFD, kept) == 0;
            for stream in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
                set &= !streams_closed || libc::fcntl(stream, libc::F_SETFD, closed) == 0;
            }
            match set {
                true => Ok(()),
                false => Err(io::Error::last_os_error()),
            }
        });
    }
    let start = Start::of(&mut role, START);
    let mut child = role.spawn().expect("the role starts");
    drop(lock);
    let input = child.stdin.take();
    let running = Pinned::child(&child);
    let cutoff = Instant::now() + LIMIT;
    while !bench.0.join("held").exists() {
        if running.ended() || Instant::now() >= cutoff {
            drop(running);
            let output = settled(child, input);
            panic!("the role's stand-ins did not start: {}", shown(&output));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let held = ["held", "left", "plain"]
        .map(|name| ids(&bench.0, name))
        .concat();
    assert_eq!(held.len(), 4, "{held:?}");
    let pin = |&id: &libc::pid_t| {
        Pinned::carrying(id, TOKEN, bench.0.as_os_str())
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

    let listed = marker(&bench.0.join("descriptors")).expect("the stand-in's listing reads");
    let listed = String::from_utf8(listed).expect("a listing is text");
    let lists = |target: &Path| listed.lines().any(|line| Path::new(line) == target);
    assert!(
        lists(&bench.0.join("holds.err")),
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

fn ended(child: &mut Child, name: &str) -> ExitStatus {
    let begun = Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("the child is waited for") {
            return status;
        }
        if begun.elapsed() >= BOUND {
            let _the_bound_is_the_failure = child.kill().and_then(|()| child.wait());
            panic!("{name} ran on {BOUND:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn exit_of(child: libc::pid_t) -> Option<libc::c_int> {
    exit_within(child, BOUND)
}

fn exit_within(child: libc::pid_t, bound: Duration) -> Option<libc::c_int> {
    let Some(pin) = own_child(child) else {
        panic!("the forked child {child} {UNWAITED}: no descriptor of an unreaped child opens");
    };
    let begun = Instant::now();
    let mut status = 0;
    loop {
        // SAFETY: `status` remains writable until `waitpid` returns.
        match unsafe { libc::waitpid(child, &raw mut status, libc::WNOHANG) } {
            0 => {}
            reaped if reaped == child => break,
            _ => {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    panic!("the forked child {child} {UNWAITED}: {error}");
                }
            }
        }
        if begun.elapsed() >= bound {
            let _the_bound_is_the_failure = signalled(&pin, libc::SIGKILL, 0);
            if readable_within(&pin, REAP_MS) {
                // SAFETY: `status` remains writable until `waitpid` returns.
                unsafe { libc::waitpid(child, &raw mut status, libc::WNOHANG) };
            }
            panic!("the forked child ran on {bound:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status))
}

fn sleeps(id: u32) -> bool {
    fs::read_to_string(format!("/proc/{id}/stat")).is_ok_and(|stat| stat.contains(" (sleep) S "))
}

#[test]
fn a_forked_child_gets_sigkill_when_the_thread_that_forked_it_ends() {
    let (started, taken) = mpsc::channel();
    let (release, held) = mpsc::channel::<()>();
    let forking = std::thread::spawn(move || {
        let sleeper = sleeper().spawn().expect("the sleeper starts");
        started.send(sleeper).expect("the case takes the sleeper");
        let _the_case_dropped_its_end = held.recv();
    });
    let mut sleeper = taken.recv_timeout(BOUND).expect("the sleeper started");
    let begun = Instant::now();
    while !sleeps(sleeper.id()) {
        if begun.elapsed() >= BOUND {
            let _the_bound_is_the_failure = sleeper.kill().and_then(|()| sleeper.wait());
            panic!("the sleeper did not sleep while the thread that forked it ran");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(release);
    forking.join().expect("the forking thread ends");
    let status = ended(&mut sleeper, "the sleeper of an ended thread");
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
}

#[test]
fn a_child_started_inside_exempt_outlives_the_thread_that_forked_it() {
    let forking = std::thread::spawn(|| {
        let spared = exempt(|| sleeper().spawn()).expect("the exempt sleeper starts");
        let covered = sleeper().spawn().expect("the covered sleeper starts");
        (spared, covered)
    });
    let (mut spared, mut covered) = forking.join().expect("the forking thread ends");
    let status = ended(&mut covered, "the covered sleeper of an ended thread");
    let begun = Instant::now();
    let outlived = loop {
        match spared.try_wait() {
            Ok(None) if sleeps(spared.id()) => break Ok(()),
            Ok(None) if begun.elapsed() < BOUND => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => break Err(format!("did not sleep in {BOUND:?}")),
            Ok(Some(status)) => break Err(format!("ended with that thread: {status}")),
            Err(error) => break Err(format!("{UNWAITED}: {error}")),
        }
    };
    let _the_case_ends_its_sleeper = spared.kill().and_then(|()| spared.wait());
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    if let Err(read) = outlived {
        panic!("the exempt sleeper of an ended thread {read}");
    }
}

#[test]
fn a_child_of_a_forked_child_starts_outside_the_fork_handler() {
    // SAFETY: the child and the grandchild call `fork`, `prctl`, `waitpid` and `_exit`, and
    // `prctl` writes the signal into `death`, a local of the grandchild.
    let child = unsafe { libc::fork() };
    if child == 0 {
        // SAFETY: `status` and `death` are locals that outlive the calls that write them.
        unsafe {
            let grandchild = libc::fork();
            if grandchild == 0 {
                let (mut death, none): (libc::c_int, libc::c_ulong) = (-1, 0);
                let read = libc::prctl(libc::PR_GET_PDEATHSIG, &raw mut death, none, none, none);
                libc::_exit(if read == 0 && death == 0 { 0 } else { 1 });
            }
            let mut status = 0;
            let reaped = libc::waitpid(grandchild, &raw mut status, 0) == grandchild;
            let passed = reaped && libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0;
            libc::_exit(if passed { 0 } else { 1 });
        }
    }
    assert!(child > 0, "the case forks: {}", io::Error::last_os_error());
    assert_eq!(
        exit_of(child),
        Some(0),
        "the grandchild ended in the fork handler or read a parent-death signal"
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
    let mut child = sleeper().spawn().expect("the sleeper starts");
    let id = libc::pid_t::try_from(child.id()).expect("an id fits");
    let pin = own_child(id).expect("a running child is held");
    signalled(&pin, libc::SIGKILL, 0).expect("the descriptor takes the signal");
    let status = ended(&mut child, "the signalled sleeper");
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    assert!(own_child(id).is_none(), "a reaped child's number is held");
}

fn readable_within(socket: &OwnedFd, wait: libc::c_int) -> bool {
    let mut look = libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `poll` reads and writes the one entry `look`.
    unsafe { libc::poll(&raw mut look, 1, wait) == 1 }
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
    // SAFETY: the child runs `handed` between `fork` and `_exit`, so `handed` must use only
    // async-signal-safe operations.
    let child = unsafe { libc::fork() };
    if child == 0 {
        let passed = handed(near.as_raw_fd(), wait);
        // SAFETY: `_exit` is async-signal-safe after `fork`.
        unsafe { libc::_exit(if passed { 0 } else { 1 }) };
    }
    assert!(child > 0, "the case forks: {}", io::Error::last_os_error());
    child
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
fn an_empty_record_is_refused_with_its_descriptor_and_the_next_handoff_is_taken() {
    let [far, near] = pair().expect("the record socket is made");
    let [kept, carried] = pair().expect("the carried socket is made");
    assert!(
        sent(near.as_raw_fd(), &[], carried.as_raw_fd(), &mut 0),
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

fn each_handoff_fails() {
    let [far, near] = pair().expect("the record socket is made");
    drop(far);
    assert_eq!(
        exit_of(handing(&near, ANSWER_MS)),
        Some(1),
        "the socket is closed"
    );

    let [far, near] = pair().expect("the record socket is made");
    let byte = [HANDED];
    // SAFETY: `send` requires a buffer readable for the requested byte count until the call
    // returns.
    while unsafe {
        libc::send(
            near.as_raw_fd(),
            byte.as_ptr().cast(),
            1,
            libc::MSG_DONTWAIT,
        )
    } == 1
    {}
    assert_eq!(exit_of(handing(&near, 200)), Some(1), "the socket is full");
    drop(far);

    let [far, near] = pair().expect("the record socket is made");
    assert!(said(&near, HANDED), "a record without a descriptor is sent");
    let mut held = Vec::<Held>::new();
    assert!(received(&far, &mut held), "the socket stays open");
    assert!(held.is_empty(), "a record without a descriptor is held");
    let sender = handing(&near, 200);
    assert!(readable(&far), "the record arrives");
    assert!(
        matches!(record(&far), Record::Handed(_)),
        "the record is whole"
    );
    assert_eq!(
        exit_of(sender),
        Some(1),
        "the receiver sent no acknowledgment"
    );
}

/// The case runs in a role of its own, whose test thread is the only thread that forks. The
/// first step's `drop(far)` then closes the last copy of the receiving end before the sender
/// sends.
#[test]
fn a_handoff_fails_on_a_closed_socket_a_full_socket_and_an_unacknowledged_record() {
    const NAME: &str =
        "a_handoff_fails_on_a_closed_socket_a_full_socket_and_an_unacknowledged_record";
    if started_again(START).is_some() {
        each_handoff_fails();
        return;
    }
    let bench = Scratch::new("watcher-refused");
    let (role, start) = role(NAME, &bench.0);
    let output = bounded(role, LIMIT);
    assert!(output.status.success(), "{}", shown(&output));
    start.expect_taken();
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

/// `unprivileged` clears `CAP_SYS_ADMIN` (bit 21) and `CAP_SYS_RESOURCE` (bit 24) in the
/// effective set of the calling thread. Linux applies the in-flight limit of `RLIMIT_NOFILE` to
/// a sender that holds neither capability.
fn unprivileged() -> io::Result<()> {
    let (header, mut sets) = capabilities()?;
    sets[0].effective &= !(1 << 21 | 1 << 24);
    // SAFETY: `header` and `sets` are readable for the version-3 header and its two words until
    // `capset` returns.
    match unsafe { libc::syscall(libc::SYS_capset, &raw const header, sets.as_ptr()) } {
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
    match unsafe { libc::syscall(libc::SYS_capget, &raw mut header, sets.as_mut_ptr()) } {
        0 => Ok((header, sets)),
        _ => Err(io::Error::last_os_error()),
    }
}

fn effective() -> [u32; 2] {
    let (_, sets) = capabilities().expect("the thread's capability sets read");
    sets.map(|word| word.effective)
}

fn sending(near: std::os::fd::RawFd, limit: libc::rlim_t, mut tries: libc::c_int) -> libc::c_int {
    if unprivileged().is_err() {
        return 2;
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
    match lowered {
        true if sent(near, &[HANDED], near, &mut tries) => 0,
        true => 1,
        false => 3,
    }
}

fn taken(limit: libc::rlim_t) -> bool {
    let [_far, near] = pair().expect("the probe's socket is made");
    // SAFETY: the child runs `sending`, which is async-signal-safe, between `fork` and `_exit`.
    let probe = unsafe { libc::fork() };
    if probe == 0 {
        // SAFETY: `_exit` is async-signal-safe after `fork`.
        unsafe { libc::_exit(sending(near.as_raw_fd(), limit, 0)) };
    }
    assert!(probe > 0, "the case forks: {}", io::Error::last_os_error());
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
    let others = in_flight();
    let [crowd, crowding] = pair().expect("the crowding socket is made");
    let spare = crowding.as_raw_fd();
    for _ in 0..CROWD {
        assert!(
            sent(spare, &[HANDED], spare, &mut 0),
            "a descriptor goes in flight"
        );
    }
    let [far, near] = pair().expect("the record socket is made");
    // SAFETY: the child must use only async-signal-safe operations between `fork` and `_exit`.
    let sender = unsafe { libc::fork() };
    if sender == 0 {
        // SAFETY: `close`, `_exit` and `sending` are async-signal-safe after `fork`.
        unsafe {
            libc::close(crowd.as_raw_fd());
            libc::close(spare);
            libc::_exit(sending(near.as_raw_fd(), others + CROWD / 2, 250));
        }
    }
    assert!(sender > 0, "the case forks: {}", io::Error::last_os_error());
    let pin = own_child(sender).expect("the sender is held");
    assert!(!readable_within(&far, 100), "the sender waits");
    assert!(
        !readable_within(&pin, 0),
        "the sender ended while the crowd was in flight"
    );
    drop((crowd, crowding));
    assert_eq!(
        exit_of(sender),
        Some(0),
        "the sender clears its capabilities (2), sets its limit (3) and sends (1)"
    );
    assert!(readable(&far), "the record arrives");
    assert_eq!(
        effective(),
        held,
        "the case's thread keeps its capabilities"
    );
}

#[test]
fn a_send_waits_while_the_descriptors_in_flight_exceed_the_sender_s_limit() {
    const NAME: &str = "a_send_waits_while_the_descriptors_in_flight_exceed_the_sender_s_limit";
    if started_again(START).is_some() {
        a_send_waits();
        return;
    }
    for beside in [0, 8] {
        let [other, others] = pair().expect("the other socket is made");
        let spare = others.as_raw_fd();
        for _ in 0..beside {
            assert!(
                sent(spare, &[HANDED], spare, &mut 0),
                "a descriptor goes in flight"
            );
        }
        let bench = Scratch::new("watcher-crowd");
        let (role, start) = role(NAME, &bench.0);
        let output = bounded(role, LIMIT);
        assert!(
            output.status.success(),
            "{beside} beside: {}",
            shown(&output)
        );
        start.expect_taken();
        drop((other, others));
    }
}

fn role(name: &str, bench: &Path) -> (Command, Start) {
    let mut role = Command::new(std::env::current_exe().expect("the test executable"));
    role.args(["--exact", "--test-threads=1"])
        .arg(case_id(module_path!(), name))
        .env(BENCH, bench);
    let start = Start::of(&mut role, START);
    (role, start)
}

fn filled(with: &OwnedFd) -> Vec<OwnedFd> {
    // SAFETY: all-zero bytes form a valid `rlimit` value, which `getrlimit` writes and
    // `setrlimit` reads.
    let lowered = unsafe {
        let mut limit: libc::rlimit = std::mem::zeroed();
        libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) == 0 && {
            limit.rlim_cur = limit.rlim_max.min(64);
            libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit) == 0
        }
    };
    assert!(lowered, "the limit is set: {}", io::Error::last_os_error());
    let mut copies = Vec::with_capacity(64);
    let full = loop {
        match with.try_clone() {
            Ok(copy) => copies.push(copy),
            Err(error) => break error,
        }
    };
    assert_eq!(full.raw_os_error(), Some(libc::EMFILE), "{full}");
    copies
}

#[test]
fn a_handoff_takes_the_descriptor_slot_of_a_child_that_ended_before_the_same_turn() {
    const NAME: &str =
        "a_handoff_takes_the_descriptor_slot_of_a_child_that_ended_before_the_same_turn";
    if started_again(START).is_some() {
        let [far, near] = pair().expect("the record socket is made");
        // SAFETY: the child calls `_exit`, which is async-signal-safe after `fork`.
        let gone = unsafe { libc::fork() };
        if gone == 0 {
            // SAFETY: `_exit` is async-signal-safe after `fork`.
            unsafe { libc::_exit(0) };
        }
        assert!(gone > 0, "the case forks: {}", io::Error::last_os_error());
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
    let bench = Scratch::new("watcher-slot");
    let (role, start) = role(NAME, &bench.0);
    let output = bounded(role, LIMIT);
    assert!(output.status.success(), "{}", shown(&output));
    start.expect_taken();
}

/// `call_refused` installs a seccomp filter in the calling thread. Under the filter, the system
/// call numbered `call` fails with `EPERM` in the thread and in each child the thread forks.
fn call_refused(call: libc::c_long) -> io::Result<()> {
    let step = |code: u32, jt, jf, k| libc::sock_filter {
        code: code as u16,
        jt,
        jf,
        k,
    };
    let call = call as u32;
    let refused = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
    let mut steps = [
        step(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
        step(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 0, 1, call),
        step(libc::BPF_RET | libc::BPF_K, 0, 0, refused),
        step(libc::BPF_RET | libc::BPF_K, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    let program = libc::sock_fprog {
        len: steps.len() as libc::c_ushort,
        filter: steps.as_mut_ptr(),
    };
    let (on, none): (libc::c_ulong, libc::c_ulong) = (1, 0);
    let mode = libc::c_ulong::from(libc::SECCOMP_MODE_FILTER);
    // SAFETY: `prctl` reads its operands as `unsigned long` values. The kernel copies the
    // `steps.len()` steps behind `program`, and both outlive the call. The first step loads the
    // system call's number, the word at offset 0 of `seccomp_data`.
    let set = unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, on, none, none, none) == 0
            && libc::prctl(libc::PR_SET_SECCOMP, mode, &raw const program, none, none) == 0
    };
    match set {
        true => Ok(()),
        false => Err(io::Error::last_os_error()),
    }
}

fn a_failed_handoff_ends_the_child(name: &str, refused: bool) {
    if started_again(START).is_some() {
        let bench = PathBuf::from(std::env::var_os(BENCH).expect("the role is given its bench"));
        let [far, near] = pair().expect("the record socket is made");
        drop(far);
        REPORT.store(near.into_raw_fd(), Ordering::SeqCst);
        if refused {
            call_refused(libc::SYS_kill).expect("the role's filter is installed");
        }
        let mut touch = Command::new("/usr/bin/touch");
        touch.arg(bench.join("started"));
        // SAFETY: the hook calls nothing.
        unsafe {
            touch.pre_exec(|| Ok(()));
        }
        let status = touch.status().expect("the start returns");
        match refused {
            true => assert_eq!(status.code(), Some(UNSIGNALLED), "{status}"),
            false => assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}"),
        }
        assert!(!bench.join("started").exists(), "the program ran");
        return;
    }
    let bench = Scratch::new("watcher-handoff");
    let (role, start) = role(name, &bench.0);
    let output = bounded(role, LIMIT);
    assert!(output.status.success(), "{}", shown(&output));
    start.expect_taken();
}

#[test]
fn a_child_whose_handoff_fails_ends_before_its_program_starts() {
    const NAME: &str = "a_child_whose_handoff_fails_ends_before_its_program_starts";
    a_failed_handoff_ends_the_child(NAME, false);
}

#[test]
fn a_child_whose_handoff_fails_exits_where_its_own_sigkill_is_refused() {
    const NAME: &str = "a_child_whose_handoff_fails_exits_where_its_own_sigkill_is_refused";
    a_failed_handoff_ends_the_child(NAME, true);
}

fn ignoring_sigchld(role: &mut Command) {
    // SAFETY: `signal` is async-signal-safe, as the post-`fork` hook requires.
    unsafe {
        role.pre_exec(|| match libc::signal(libc::SIGCHLD, libc::SIG_IGN) {
            libc::SIG_ERR => Err(io::Error::last_os_error()),
            _ => Ok(()),
        });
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
    let bench = Scratch::new("watcher-unheld");
    let (mut role, start) = role(NAME, &bench.0);
    ignoring_sigchld(&mut role);
    let output = bounded(role, LIMIT);
    assert!(output.status.success(), "{}", shown(&output));
    start.expect_taken();
}

#[test]
fn a_wait_for_a_child_the_kernel_reaped_ends_at_once_and_sends_no_signal() {
    const NAME: &str = "a_wait_for_a_child_the_kernel_reaped_ends_at_once_and_sends_no_signal";
    if started_again(START).is_some() {
        assert!(waitable().is_err(), "the role handles SIGCHLD");
        // SAFETY: the child calls `_exit`, which is async-signal-safe after `fork`.
        let child = unsafe { libc::fork() };
        if child == 0 {
            // SAFETY: `_exit` is async-signal-safe after `fork`.
            unsafe { libc::_exit(0) };
        }
        assert!(child > 0, "the case forks: {}", io::Error::last_os_error());
        let begun = Instant::now();
        let said = refusal(std::panic::catch_unwind(|| exit_of(child)));
        assert!(said.contains(UNWAITED), "{said}");
        assert!(begun.elapsed() < BOUND, "the wait ran to its bound");
        return;
    }
    let bench = Scratch::new("watcher-unwaited");
    let (mut role, start) = role(NAME, &bench.0);
    ignoring_sigchld(&mut role);
    let output = bounded(role, LIMIT);
    assert!(output.status.success(), "{}", shown(&output));
    start.expect_taken();
}

fn a_wait_ends_at_its_bound(name: &str, refused: libc::c_long, ends: bool) {
    if started_again(START).is_some() {
        let [far, near] = pair().expect("the holding socket is made");
        call_refused(refused).expect("the role's filter is installed");
        // SAFETY: the child calls `close`, `read` and `_exit`, which are async-signal-safe after
        // `fork`.
        let child = unsafe { libc::fork() };
        if child == 0 {
            let mut byte = 0_u8;
            // SAFETY: `close`, `read` and `_exit` are async-signal-safe after `fork`. `byte`
            // remains writable for the one-byte `read`.
            unsafe {
                libc::close(near.as_raw_fd());
                libc::read(far.as_raw_fd(), (&raw mut byte).cast(), 1);
                libc::_exit(0);
            }
        }
        assert!(child > 0, "the case forks: {}", io::Error::last_os_error());
        let begun = Instant::now();
        let said = refusal(std::panic::catch_unwind(|| {
            exit_within(child, Duration::from_millis(300))
        }));
        let took = begun.elapsed();
        assert!(said.contains("ran on 300ms"), "{said}");
        assert!(took < BOUND, "the wait ran {took:?}");
        if ends {
            assert!(own_child(child).is_none(), "the child ran on past the wait");
        } else {
            drop(near);
            assert_eq!(exit_of(child), Some(0), "the child ends with its socket");
        }
        return;
    }
    let bench = Scratch::new("watcher-bound");
    let (role, start) = role(name, &bench.0);
    let output = bounded(role, LIMIT);
    assert!(output.status.success(), "{}", shown(&output));
    start.expect_taken();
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
        assert!(waitable().is_err(), "the role handles SIGCHLD");
        return;
    }
    let bench = Scratch::new("watcher-sigchld");
    let (mut role, start) = role(NAME, &bench.0);
    ignoring_sigchld(&mut role);
    let output = bounded(role, LIMIT);
    assert!(output.status.success(), "{}", shown(&output));
    start.expect_taken();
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
}
