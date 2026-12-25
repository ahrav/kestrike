//! The calls through a process descriptor, over `sleep` children: the signal a caller names is the one the child
//! takes, a wait reads that end as the kernel reports it, and the descriptor reads ready once the child has
//! ended.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::descriptor::{poll, signal, wait};
use super::fixture::spawn_quiet;

/// The longest wait for a signalled sleeper's descriptor to read ready.
const ENDED: Duration = Duration::from_secs(10);

/// A sleeper's `Child` until the case has reaped the sleeper through its descriptor and taken the `Child` out.
/// Dropped while it holds the `Child`, as at a failed assertion, it reaps a sleeper that has ended and kills
/// and reaps one that runs, through the `Child` and not through the calls under test.
struct Pending(Option<Child>);

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take()
            && matches!(child.try_wait(), Ok(None))
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// A `sleep` of 60 seconds, under a [`Pending`] guard, with the process descriptor `of_child` opens for it.
/// `SIGTERM` has its default action in the sleeper, whatever disposition this process inherited. The spawn
/// stands behind the fixture's guard, since a child shares this process's open files until it executes.
fn sleeper() -> (Pending, OwnedFd) {
    let mut command = Command::new("sleep");
    command
        .arg("60")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: the closure runs in the forked child ahead of `exec` and makes
    // one `signal` call, which is async-signal-safe and changes the child's
    // disposition of `SIGTERM` alone.
    unsafe {
        command.pre_exec(|| {
            if libc::signal(libc::SIGTERM, libc::SIG_DFL) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let quiet = spawn_quiet();
    let child = command.spawn().expect("spawn the sleeper");
    drop(quiet);
    let id = child.id();
    let pending = Pending(Some(child));
    let process = kept_threads::descriptor::of_child(id).expect("the sleeper's descriptor");
    (pending, process)
}

/// Each of two signals a caller names ends the child as that signal: the wait through the descriptor reads
/// signal 15 behind `SIGTERM` and signal 9 behind `SIGKILL`. Ahead of the signal the descriptor does not read
/// ready and a wait that does not block finds no status; behind it the descriptor reads ready within
/// [`ENDED`], and a signal to the reaped child is refused as `ESRCH`. A `signal` that sent one signal
/// whatever its argument would read a number its caller did not name, and one that stopped the child would
/// leave the descriptor unready at the bound.
#[test]
fn the_signal_a_caller_names_is_the_one_its_child_ends_by() {
    for (named, number) in [(libc::SIGTERM, 15), (libc::SIGKILL, 9)] {
        let (mut pending, child) = sleeper();
        let polled = |left| poll([(Some(child.as_raw_fd()), libc::POLLIN)], left).unwrap();
        assert_eq!(polled(Duration::ZERO), [false], "ready ahead of the signal");
        assert_eq!(wait(&child, false).unwrap(), None);
        signal(&child, named).unwrap();
        let until = Instant::now() + ENDED;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if polled(left) == [true] {
                break;
            }
            assert!(
                !left.is_zero(),
                "signal {named} left the sleeper's descriptor unready for {ENDED:?}"
            );
        }
        let ended = wait(&child, true)
            .unwrap()
            .expect("a blocking wait's status");
        drop(pending.0.take());
        assert_eq!((ended.signal(), ended.code()), (Some(number), None));
        assert_eq!(polled(Duration::ZERO), [true], "ready behind the end");
        let refused = signal(&child, named).expect_err("a signal to a reaped child");
        assert_eq!(refused.raw_os_error(), Some(libc::ESRCH), "{refused}");
    }
}
