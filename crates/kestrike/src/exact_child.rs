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

/// Spawns `command` while no fixture or lock-holding test membership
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
