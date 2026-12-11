use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::io::Read as _;
use std::os::fd::AsRawFd as _;
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Output, Stdio};
use std::time::{Duration, Instant};

use super::{Arranged, arranged};
use crate::chaos_harness::Stopper;
use crate::fixtures::tests::script;
use crate::json::Integer;
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::process_support::{Pinned, marker};
use crate::restart::bounded::bounded_started;
use crate::restart::guard::case_id;
use crate::restart::{Start, started_again};

const START: &str = "KESTRIKE_TOOLS_WATCHER_ABORTS";
const BENCH: &str = "KESTRIKE_TOOLS_WATCHER_BENCH";
const TOKEN: &str = "KESTRIKE_TOOLS_WATCHER_TOKEN";

/// `held` names two live processes of one group: the sleeping stand-in and its looping child,
/// in that order. `descriptors` lists the targets of the stand-in's descriptors.
const HOLDS: &str = r#"#!/bin/sh
(while :; do /usr/bin/sleep 0.05; done) &
for d in /proc/$$/fd/*; do /usr/bin/readlink "$d"; done > "$PWD/descriptors"
echo "$$ $!" > "$PWD/held.new" && /usr/bin/mv "$PWD/held.new" "$PWD/held"
exec /usr/bin/sleep 600
"#;

/// `left` names the looping child of a stand-in that has exited.
const LEAVES: &str = r#"#!/bin/sh
(while :; do /usr/bin/sleep 0.05; done) &
echo "$!" > "$PWD/left.new" && /usr/bin/mv "$PWD/left.new" "$PWD/left"
"#;

const LIMIT: Duration = Duration::from_secs(60);
const BOUND: Duration = Duration::from_secs(10);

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

fn plain(bench: &Path) {
    let mut sleeper = Command::new("/usr/bin/sleep");
    sleeper
        .arg("600")
        .env(TOKEN, bench)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: the hook runs between `fork` and `exec` and calls `prctl`, which is
    // async-signal-safe and reads its operands as `unsigned long` values.
    unsafe {
        sleeper.pre_exec(|| {
            let none: libc::c_ulong = 0;
            match libc::prctl(libc::PR_SET_PDEATHSIG, none, none, none, none) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        });
    }
    let id = sleeper.spawn().expect("the plain sleeper starts").id();
    fs::write(bench.join("plain.new"), format!("{id}\n")).expect("the role writes the id");
    fs::rename(bench.join("plain.new"), bench.join("plain")).expect("the role names the id");
}

fn aborts(bench: &Path) -> ! {
    let all = Arranged {
        withheld: true,
        handled: true,
        watched: true,
        grouped: true,
    };
    assert_eq!(arranged(), all);
    plain(bench);
    assert!(ran(bench, "leaves"), "the stand-in that exits ran");
    let held = bench.to_owned();
    std::thread::spawn(move || ran(&held, "holds"));
    let mut rest = Vec::new();
    let _an_error_ends_the_wait_too = std::io::stdin().read_to_end(&mut rest);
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

fn settled(child: std::process::Child, input: Option<ChildStdin>) -> Output {
    drop(input);
    bounded_started(child, LIMIT)
}

/// The role starts with a held lock on an inheritable descriptor, as a test executable under the
/// pre-push row's `cargo` does. Each process the role leaves carries the case's token and is held
/// by a pidfd from before the abort, so its end is read from the process itself.
#[test]
fn an_aborted_process_leaves_no_stand_in_running_and_no_holder_of_the_lock_it_started_with() {
    const NAME: &str =
        "an_aborted_process_leaves_no_stand_in_running_and_no_holder_of_the_lock_it_started_with";
    if started_again(START).is_some() {
        let bench = PathBuf::from(std::env::var_os(BENCH).expect("the role is given its bench"));
        aborts(&bench);
    }
    let bench = Scratch::new("watcher");
    script(&bench.0.join("holds"), HOLDS);
    script(&bench.0.join("leaves"), LEAVES);
    let path = bench.0.join("pre-push.lock");
    let lock = File::create_new(&path).expect("the lock file is made");
    lock.try_lock().expect("the case takes its lock");
    let descriptor = lock.as_raw_fd();
    let mut role = Command::new(std::env::current_exe().expect("the test executable"));
    role.args(["--exact", "--test-threads=1"])
        .arg(case_id(module_path!(), NAME))
        .env(BENCH, &bench.0)
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: the hook runs between `fork` and `exec` and calls `fcntl`, which is
    // async-signal-safe and takes three integers.
    unsafe {
        role.pre_exec(move || match libc::fcntl(descriptor, libc::F_SETFD, 0) {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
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
            running.released();
            let output = settled(child, input);
            panic!("the role's stand-ins did not start: {}", shown(&output));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    running.released();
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

    let output = settled(child, input);
    assert_eq!(
        output.status.signal(),
        Some(libc::SIGABRT),
        "{}",
        shown(&output)
    );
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
        assert!(process.ended(), "{name} ran on {BOUND:?} past the abort");
    }
    assert!(free(), "the lock stayed held {BOUND:?} past the abort");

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

/// The sleeper's parent process runs on, so the watcher sends nothing: the signal is the kernel's,
/// at the end of the forking thread.
#[test]
fn a_forked_child_gets_sigkill_when_the_thread_that_forked_it_ends() {
    let forking = std::thread::spawn(|| {
        let mut sleeper = Command::new("/usr/bin/sleep");
        sleeper
            .arg("600")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // SAFETY: the hook calls nothing. With a hook the standard library starts the command
        // through `fork`.
        unsafe {
            sleeper.pre_exec(|| Ok(()));
        }
        sleeper.spawn().expect("the sleeper starts")
    });
    let mut sleeper = forking.join().expect("the forking thread ends");
    let joined = Instant::now();
    let status = loop {
        if let Some(status) = sleeper.try_wait().expect("the sleeper is waited for") {
            break status;
        }
        if joined.elapsed() >= BOUND {
            let _the_bound_is_the_failure = sleeper.kill().and_then(|()| sleeper.wait());
            panic!("the sleeper ran on {BOUND:?} past the end of the thread that forked it");
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
}
