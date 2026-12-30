//! Invariants:
//!
//! - `run` reads `stop` before taking the first job and collects keys afterward. Every `pass` in the batch uses that key snapshot.
//! - The pass finishes reading the job's bytes before `run` publishes its verdict.
//! - `run` reads `stop` before it pops, and returns when a pop behind a set `stop` finds the ring empty: every job pushed ahead of the stop has its verdict.
//! - On an empty pop, `run` exits if `stopping` is set. Otherwise, it calls `Source::take_one` and idles if the call returns `false`.
//! - `run` publishes pending verdicts when `jobs.seen() == 0` or the batch reaches [`BURST`]. By publication time, `run` has released the corresponding job slots.
//! - `run` is a loop of [`Worker::turn`], which takes one batch at the most and never idles on an empty pop, so a thread that holds several workers runs them in turn and the invariants above hold for each.
//! - Dropping a [`Worker`] releases and publishes the same way and then stores `ended`, whether `run` returned, unwound or never started.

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

/// The batch limit bounds the delay from verdict write to publication to at most one further pass.
const BURST: u32 = 2;

/// What one [`Worker::turn`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Turn {
    /// A batch of jobs or one piece of the source's work.
    Worked,
    /// No job and nothing from the source.
    Idle,
    /// No job behind a set `stop`: the worker has no further turn.
    Ended,
}

impl<P, R: Runtime> Worker<P, R> {
    pub(super) fn run(
        mut self,
        mut pass: impl FnMut(&BodyKeys, &Job<P>) -> Verdict<P>,
        mut source: impl Source,
    ) {
        loop {
            match self.turn(&mut pass, &mut source) {
                Turn::Worked => {}
                Turn::Idle => R::idle(),
                Turn::Ended => break,
            }
        }
    }

    pub(super) fn turn(
        &mut self,
        pass: &mut impl FnMut(&BodyKeys, &Job<P>) -> Verdict<P>,
        source: &mut impl Source,
    ) -> Turn {
        let stopping = self.shared.stop.load(Ordering::Acquire) != 0;
        let mut job = self.jobs.take();
        if let Some(newer) = self.shared.keys.collect() {
            self.keys = newer;
        }
        if job.is_none() {
            if stopping {
                return Turn::Ended;
            }
            return match source.take_one(&self.keys.keys) {
                true => Turn::Worked,
                false => Turn::Idle,
            };
        }
        let mut written = 0;
        while let Some(taken) = job {
            source.take_one(&self.keys.keys);
            let mut verdict = pass(&self.keys.keys, &taken);
            while let Err(full) = self.verdicts.write(verdict) {
                verdict = full;
                R::idle();
            }
            written += 1;
            let ends = self.jobs.seen() == 0 || written == BURST;
            job = if ends { None } else { self.jobs.take() };
        }
        self.hand_back();
        Turn::Worked
    }
}

impl<P, R: Runtime> Worker<P, R> {
    fn hand_back(&mut self) {
        self.jobs.release();
        self.verdicts.publish();
    }
}

impl<P, R: Runtime> Drop for Worker<P, R> {
    fn drop(&mut self) {
        self.hand_back();
        self.shared.ended.store(1, Ordering::Release);
    }
}
