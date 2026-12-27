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

/// The longest wait for a child's descriptor to read ready once the child was signalled or has run out.
const ENDED: Duration = Duration::from_secs(10);

/// A sleeper's `Child` until the case has reaped the sleeper through its descriptor and taken the `Child` out.
/// Dropped while it holds the `Child`, as at a failed assertion, it reaps a sleeper that has ended and kills
/// and reaps one that runs, through the `Child` and not through the calls under test.
pub(crate) struct Pending(pub(crate) Option<Child>);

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

impl std::ops::Deref for Pending {
    type Target = Child;

    fn deref(&self) -> &Child {
        self.0.as_ref().expect("the case holds its child")
    }
}

impl std::ops::DerefMut for Pending {
    fn deref_mut(&mut self) -> &mut Child {
        self.0.as_mut().expect("the case holds its child")
    }
}

/// A `sleep` of `seconds`, under a [`Pending`] guard, with the process descriptor `of_child` opens for it.
/// `SIGTERM` has its default action in the sleeper and is not blocked there, whatever disposition and signal
/// mask this process inherited. The spawn
/// stands behind the fixture's guard, since a child shares this process's open files until it executes.
fn sleeper(seconds: &str) -> (Pending, OwnedFd) {
    let mut command = Command::new("sleep");
    command
        .arg(seconds)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let term = crate::net::serving::only(libc::SIGTERM);
    // SAFETY: the closure runs in the forked child ahead of `exec` and makes
    // two calls, `signal` and `sigprocmask`, which are async-signal-safe and
    // change the child's disposition and mask of `SIGTERM` alone. `term` is
    // a `sigset_t` the closure owns, which `sigprocmask` reads, and the null
    // third word asks for no earlier mask.
    unsafe {
        command.pre_exec(move || {
            if libc::signal(libc::SIGTERM, libc::SIG_DFL) == libc::SIG_ERR
                || libc::sigprocmask(libc::SIG_UNBLOCK, &raw const term, std::ptr::null_mut()) != 0
            {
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

/// Whether `process` reads ready within `left`, by one [`poll`].
fn ready(process: &OwnedFd, left: Duration) -> bool {
    poll([(Some(process.as_raw_fd()), libc::POLLIN)], left).unwrap() == [true]
}

/// Polls `process` until it reads ready, and panics with `left_by` where it does not within [`ENDED`].
fn ready_in_bound(process: &OwnedFd, left_by: &str) {
    let until = Instant::now() + ENDED;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if ready(process, left) {
            return;
        }
        assert!(
            !left.is_zero(),
            "{left_by} left the child's descriptor unready for {ENDED:?}"
        );
    }
}

/// Each of two signals a caller names ends the child as that signal: the wait through the descriptor reads
/// signal 15 behind `SIGTERM` and signal 9 behind `SIGKILL`. Ahead of the signal the descriptor does not read
/// ready and a wait that does not block finds no status; behind it the descriptor reads ready within
/// [`ENDED`], and a signal to the reaped child is refused as `ESRCH`. A `signal` that sent one signal
/// whatever its argument would read a number its caller did not name, and one that stopped the child would
/// leave the descriptor unready at the bound.
///
/// Ahead of the signal a second child has ended and no wait has reaped it. The wait through the sleeper's
/// descriptor still finds no status, and the ended child's status stays for the wait through its own
/// descriptor. A wait that named any child of this process would take that status through the sleeper's
/// descriptor. That child starts ahead of the sleeper, since a spawn can wait for other cases' fixtures to
/// end: between the sleeper's spawn and its signal stand the bounded poll of the ended child and short calls.
///
/// Ahead of the turns, a child that ends by itself after a second is waited for with a blocking wait and no
/// poll ahead of it, so the wait is made while the child runs and returns its exit code 0. A `wait` that
/// did not block would return there with no status.
#[test]
fn the_signal_a_caller_names_is_the_one_its_child_ends_by() {
    let (mut running, brief) = sleeper("1");
    let run_out = wait(&brief, true)
        .unwrap()
        .expect("a blocking wait's status");
    drop(running.0.take());
    assert_eq!(run_out.code(), Some(0), "the exit of a `sleep 1`");
    for (named, number) in [(libc::SIGTERM, 15), (libc::SIGKILL, 9)] {
        let (mut passing, passed) = sleeper("0");
        let (mut pending, child) = sleeper("60");
        ready_in_bound(&passed, "a `sleep 0`");
        assert!(!ready(&child, Duration::ZERO), "ready ahead of the signal");
        assert_eq!(
            wait(&child, false).unwrap(),
            None,
            "a status through the sleeper's descriptor beside an ended child"
        );
        let left = wait(&passed, true)
            .unwrap()
            .expect("a blocking wait's status");
        drop(passing.0.take());
        assert_eq!(left.code(), Some(0), "the ended child's own status");
        signal(&child, named).unwrap();
        ready_in_bound(&child, &format!("signal {named}"));
        let ended = wait(&child, true)
            .unwrap()
            .expect("a blocking wait's status");
        drop(pending.0.take());
        assert_eq!((ended.signal(), ended.code()), (Some(number), None));
        assert!(ready(&child, Duration::ZERO), "ready behind the end");
        let refused = signal(&child, named).expect_err("a signal to a reaped child");
        assert_eq!(refused.raw_os_error(), Some(libc::ESRCH), "{refused}");
    }
}
