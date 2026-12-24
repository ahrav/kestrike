//! Runs one libtest case of this crate in a fresh process of the test
//! executable, through [`kept_threads::child`], which supervises the child
//! and credits it only from its completed one-test run.
//!
//! A child of this crate spawns through [`spawn_quiet`] once no fixture or
//! lock-holding test membership of the parent lives, and the crate opens
//! every lock close-on-exec. The executed child starts with the crate's lock
//! descriptors closed. Callers release every fixture and lock-holding test
//! membership before spawning, because `spawn_quiet` waits for them to end.

use std::io;
use std::time::{Duration, Instant};

use kept_threads::child;
pub(crate) use kept_threads::child::{
    DRAINS, Outcome, credited, entered, is_child, report, signals_sent,
};
use kept_threads::child::{Launch, Launched};

use crate::bind::fixture::spawn_quiet;

/// Spawns `launch` while no fixture or lock-holding test membership
/// lives.
fn quiet(launch: &mut Launch) -> io::Result<Launched> {
    let quiet = spawn_quiet();
    let child = launch.spawn();
    drop(quiet);
    child
}

/// Runs `body` as test `id` in a fresh child, as [`child::run`] does, and
/// blocks until no fixture or lock-holding test membership lives before
/// the child spawns.
///
/// # Panics
///
/// As [`child::run`].
pub(crate) fn run(id: &str, deadline: Duration, body: impl FnOnce()) {
    child::run_through(quiet, id, deadline, body);
}

/// Runs `body` as [`run`] does, in a child whose scratch base is a directory of its own. The parent makes that directory under its own checked scratch base, gives it to the child as its `TMPDIR`, and removes it with everything under it once the child is reaped, whatever the child's outcome. It is for a case whose child ends with a thread parked for good: what that thread holds never drops, so the child removes none of those fixtures' directories itself.
///
/// # Panics
///
/// As [`run`], and where the scratch directory cannot be removed.
pub(crate) fn run_in_scratch(id: &str, deadline: Duration, body: impl FnOnce()) {
    let caller = std::thread::current();
    let declared = "the test on this thread declares another ID";
    assert_eq!(caller.name(), Some(id), "{declared}");
    if is_child(id) {
        report(&entered(id));
        return body();
    }
    let base = crate::bind::fixture::temp_base();
    let root = crate::scratch::own_dir(&base, "child-scratch", 0o700);
    let scratch = root.to_str().expect("the scratch base is UTF-8");
    let spawned = ExactChild::spawn(id, &[("TMPDIR", scratch)]);
    let outcome = spawned.map(|child| child.finish(Instant::now() + deadline));
    let removed = std::fs::remove_dir_all(&root);
    let outcome = outcome.unwrap_or_else(|error| panic!("spawn {id}: {error}"));
    assert!(credited(id, &outcome), "{id} in a fresh child: {outcome:?}");
    removed.unwrap_or_else(|error| panic!("remove {}: {error}", root.display()));
}

/// One supervised child of this crate running one test ID: a
/// [`child::ExactChild`] that spawned through [`spawn_quiet`]. Dropping an
/// unsettled supervisor attempts to kill and reap its child.
pub(crate) struct ExactChild(child::ExactChild);

impl ExactChild {
    /// Starts the current test executable on test `id` alone, with the
    /// marker naming it and `env` added to the child's command. `spawn`
    /// blocks until no fixture or lock-holding test membership lives, so the
    /// caller holds none while it calls `spawn`.
    ///
    /// # Errors
    ///
    /// As [`child::ExactChild::spawn`].
    pub(crate) fn spawn(id: &str, env: &[(&str, &str)]) -> io::Result<Self> {
        child::ExactChild::spawn_through(quiet, id, env).map(Self)
    }

    /// Starts test `id` as [`Self::spawn`] does, through `program` and its
    /// `leading` arguments, which execute the test executable's command line
    /// after them, such as `unshare --net`. The child includes ignored
    /// tests, so an ignored case runs by its exact ID.
    ///
    /// # Errors
    ///
    /// As [`Self::spawn`].
    pub(crate) fn spawn_under(
        program: &str,
        leading: &[&str],
        id: &str,
        env: &[(&str, &str)],
    ) -> io::Result<Self> {
        child::ExactChild::spawn_under_through(quiet, program, leading, id, env).map(Self)
    }

    pub(crate) fn id(&self) -> u32 {
        self.0.id()
    }

    /// As [`child::ExactChild::next_report`].
    pub(crate) fn next_report(&mut self, until: Instant) -> Option<String> {
        self.0.next_report(until)
    }

    /// As [`child::ExactChild::finish`].
    pub(crate) fn finish(self, deadline: Instant) -> Outcome {
        self.0.finish(deadline)
    }

    /// As [`child::ExactChild::finish_observed`].
    pub(crate) fn finish_observed(self, deadline: Instant) -> (Outcome, Vec<String>) {
        self.0.finish_observed(deadline)
    }

    /// As [`child::ExactChild::kill`].
    pub(crate) fn kill(self) -> Outcome {
        self.0.kill()
    }
}

/// `on_standard_error` restores descriptor 2 before returning `body`'s value or panic payload, so subsequent writes to
/// descriptor 2 reach the original standard error. The saved copy is close-on-exec and released on every path; a failed
/// swap or restore makes `on_standard_error` panic. The caller must reserve descriptor 2 for the redirection because
/// descriptor 2 is process-wide.
pub(crate) fn on_standard_error<R>(
    target: std::os::fd::BorrowedFd<'_>,
    body: impl FnOnce() -> R,
) -> std::thread::Result<R> {
    use std::os::fd::{AsFd, AsRawFd};
    let saved = std::io::stderr()
        .as_fd()
        .try_clone_to_owned()
        .expect("descriptor 2 is saved");
    // SAFETY: `target` supplies a live source descriptor, and the caller reserves process-wide standard error for the
    // redirection.
    assert_eq!(
        unsafe { libc::dup2(target.as_raw_fd(), 2) },
        2,
        "descriptor 2 points at the target"
    );
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    // SAFETY: `saved` is a live descriptor this function owns, and `dup2` repoints descriptor 2 at it.
    assert_eq!(
        unsafe { libc::dup2(saved.as_raw_fd(), 2) },
        2,
        "descriptor 2 is restored"
    );
    result
}
