//! The calls through a process descriptor, over `sh` children: the signal a caller names is the one the child
//! takes, a wait reads that end as the kernel reports it, and the descriptor reads ready once the child has
//! ended.

use std::os::fd::AsRawFd;
use std::os::unix::process::ExitStatusExt;
use std::time::Duration;

use super::descriptor::{poll, signal, wait};
use super::fixture::spawn_quiet;
use super::tool_tests::spawn_sh;

/// A child that sleeps until a signal ends it, with the process descriptor `of_child` opens for it. The spawn
/// stands behind the fixture's guard, since a child shares this process's open files until it executes.
#[expect(
    clippy::zombie_processes,
    reason = "the case reaps the child through its process descriptor, which a `Child` does not see"
)]
fn sleeper() -> std::os::fd::OwnedFd {
    let quiet = spawn_quiet();
    let child = spawn_sh("exec sleep 60");
    drop(quiet);
    kept_threads::descriptor::of_child(child.id()).expect("the sleeper's descriptor")
}

/// Each of two signals a caller names ends the child as that signal: the wait through the descriptor reads
/// signal 15 behind `SIGTERM` and signal 9 behind `SIGKILL`. Ahead of the signal the descriptor does not read
/// ready and a wait that does not block finds the child running; behind it the descriptor reads ready, and a
/// signal to the reaped child is refused as `ESRCH`. A `signal` that sent one signal whatever its argument
/// would read the same number twice.
#[test]
fn the_signal_a_caller_names_is_the_one_its_child_ends_by() {
    for (named, number) in [(libc::SIGTERM, 15), (libc::SIGKILL, 9)] {
        let child = sleeper();
        let polled = || poll([(Some(child.as_raw_fd()), libc::POLLIN)], Duration::ZERO);
        assert_eq!(polled().unwrap(), [false], "ready ahead of the signal");
        assert_eq!(wait(&child, false).unwrap(), None);
        signal(&child, named).unwrap();
        let ended = wait(&child, true)
            .unwrap()
            .expect("a blocking wait's status");
        assert_eq!((ended.signal(), ended.code()), (Some(number), None));
        assert_eq!(polled().unwrap(), [true], "ready behind the end");
        let refused = signal(&child, named).expect_err("a signal to a reaped child");
        assert_eq!(refused.raw_os_error(), Some(libc::ESRCH), "{refused}");
    }
}
