//! Invariants:
//!
//! - `run` collects keys after popping each job and before calling `pass`. For a job pushed after a `post`, `pass` receives the posted keys or newer ones. `run` drops the previous keys when it collects newer ones.
//! - The pass finishes reading the job's bytes before `run` publishes its verdict.
//! - `run` reads `stop` before it pops, and returns when a pop behind a set `stop` finds the ring empty: every job pushed ahead of the stop has its verdict.
//! - On an empty pop, `run` exits if `stopping` is set. Otherwise, it calls `Source::take_one` and idles if the call returns `false`.
//! - Dropping a [`Worker`] stores `ended`, whether `run` returned, unwound or never started.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::net::auth::{BodyKeys, KeyRing};

use super::job::{Job, Verdict};
use super::mail::Mailbox;
use super::ring::{Consumer, Producer};
use super::runtime::{Runtime, Word};

pub(super) struct Copied {
    pub(super) keys: BodyKeys,
    live: Arc<AtomicUsize>,
}

impl Copied {
    pub(super) fn of(ring: &KeyRing, live: &Arc<AtomicUsize>) -> Box<Self> {
        live.fetch_add(1, Ordering::Relaxed);
        Box::new(Self {
            keys: ring.body_keys(),
            live: Arc::clone(live),
        })
    }
}

impl Drop for Copied {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(super) struct Shared<R: Runtime> {
    pub(super) stop: R::Word,
    pub(super) ended: R::Word,
    pub(super) keys: Mailbox<Copied, R>,
}

impl<R: Runtime> Shared<R> {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            stop: R::Word::new(0),
            ended: R::Word::new(0),
            keys: Mailbox::default(),
        })
    }
}

pub(super) struct Worker<P, R: Runtime> {
    pub(super) jobs: Consumer<Job<P>, R>,
    pub(super) verdicts: Producer<Verdict<P>, R>,
    pub(super) shared: Arc<Shared<R>>,
    pub(super) keys: Box<Copied>,
}

/// A second source of work for the checking thread, which calls `take_one` where no job waits. `take_one` takes one unit of work, and returns `false` where it found none.
pub(crate) trait Source {
    fn take_one(&mut self, keys: &BodyKeys) -> bool;
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Empty;

impl Source for Empty {
    #[inline(always)]
    fn take_one(&mut self, _keys: &BodyKeys) -> bool {
        false
    }
}

impl<P, R: Runtime> Worker<P, R> {
    pub(super) fn run(
        mut self,
        mut pass: impl FnMut(&BodyKeys, &Job<P>) -> Verdict<P>,
        mut source: impl Source,
    ) {
        loop {
            let stopping = self.shared.stop.load(Ordering::Acquire) != 0;
            let job = self.jobs.pop();
            if let Some(newer) = self.shared.keys.collect() {
                self.keys = newer;
            }
            match job {
                Some(job) => {
                    let mut verdict = pass(&self.keys.keys, &job);
                    while let Err(full) = self.verdicts.push(verdict) {
                        verdict = full;
                        R::idle();
                    }
                }
                None if stopping => break,
                None if source.take_one(&self.keys.keys) => {}
                None => R::idle(),
            }
        }
    }
}

impl<P, R: Runtime> Drop for Worker<P, R> {
    fn drop(&mut self) {
        self.shared.ended.store(1, Ordering::Release);
    }
}
