//! Invariants:
//!
//! - HELD: `push` moves the hold of a job's bytes into `out`, and `take` is the only call that moves it out again, with that job's verdict. Dropping the checker joins its thread before `out` drops.
//! - PANIC: a `take` that finds the thread ended with a job out resumes the thread's panic on the calling thread. The holds of the jobs out stay in `out` until the checker drops.
//! - BURST: Jobs accepted by `push` stay pending until `publish` makes the whole batch visible to the thread. `end` and the checker's drop publish before storing `stop`.

use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use crate::net::auth::{BodyKeys, KeyRing};
use crate::storage::{CpuSet, NicHold};

use super::job::{Held, Job, Refused, Verdict, pass};
use super::ring::{Consumer, Producer, ring};
use super::runtime::{Runtime, Std, Word};
use super::worker::{Copied, Empty, Shared, Source, Worker};

pub(crate) const OWNER_THREAD: &str = "owner-";

pub struct Checker<H, P, R: Runtime = Std> {
    pub(super) jobs: Producer<Job<P>, R>,
    pub(super) out: Box<[Option<H>]>,
    pub(super) pushed: u32,
    pub(super) taken: u32,
    owed: u64,
    keys: Box<Copied>,
    live: Arc<AtomicUsize>,
    mode: Mode<P, R>,
    owner: PhantomData<*const ()>,
}

enum Mode<P, R: Runtime> {
    Thread {
        verdicts: Consumer<Verdict<P>, R>,
        shared: Arc<Shared<R>>,
        handle: Option<JoinHandle<()>>,
    },
    Inline {
        jobs: Consumer<Job<P>, R>,
    },
}

pub type BodyChecker<'a, P> = Checker<NicHold<'a>, P, Std>;

impl<H: Held, P: Copy + Send + 'static> Checker<H, P, Std> {
    pub fn start(capacity: u32, cpu: Option<usize>, ring: &KeyRing) -> std::io::Result<Self> {
        match cpu {
            Some(cpu) => Self::start_with(capacity, cpu, ring, Empty),
            None => Self::inline(capacity, ring).ok_or_else(|| invalid("the job capacity")),
        }
    }

    pub(crate) fn start_with(
        capacity: u32,
        cpu: usize,
        ring: &KeyRing,
        source: impl Source + Send + 'static,
    ) -> std::io::Result<Self> {
        // SAFETY: `push` retains each job's hold in `out` until `take` pops that job's verdict. Dropping the checker joins the worker before `out` drops. Forgetting the checker preserves all outstanding holds. The owner keeps each packet's header and body unchanged while a hold on that packet lives.
        let checked = |keys: &BodyKeys, job: &Job<P>| unsafe { pass(keys, job) };
        Self::started(capacity, cpu, ring, checked, source)
    }

    pub(super) fn started(
        capacity: u32,
        cpu: usize,
        ring: &KeyRing,
        pass: impl FnMut(&BodyKeys, &Job<P>) -> Verdict<P> + Send + 'static,
        source: impl Source + Send + 'static,
    ) -> std::io::Result<Self> {
        let cpus = CpuSet::from_cpus(&[cpu]).ok_or_else(|| invalid("the body-check CPU"))?;
        let (mut checker, worker) =
            Self::threaded(capacity, ring).ok_or_else(|| invalid("the job capacity"))?;
        let (placed, placement) = mpsc::sync_channel(1);
        let calling = std::thread::current();
        let owner = calling
            .name()
            .and_then(|name| name.strip_prefix(OWNER_THREAD));
        let name = owner.map_or_else(
            || "body-check".to_owned(),
            |owner| format!("body-check-{owner}"),
        );
        let builder = std::thread::Builder::new().name(name);
        let adopted = crate::host::panic_note::owner();
        #[expect(
            clippy::disallowed_methods,
            reason = "a start with no CPU, the simulation's, runs each pass on the calling thread"
        )]
        let handle = builder.spawn(move || {
            crate::host::panic_note::adopt(adopted);
            let applied = cpus.apply_current();
            let bound = applied.is_ok();
            let _ = placed.send(applied);
            if bound {
                worker.run(pass, source);
            }
        })?;
        let ended = || std::io::Error::other("the body-check thread ended before its binding");
        match placement.recv().unwrap_or_else(|_| Err(ended())) {
            Ok(()) => {
                if let Mode::Thread { handle: kept, .. } = &mut checker.mode {
                    *kept = Some(handle);
                }
                Ok(checker)
            }
            Err(error) => {
                let _ = handle.join();
                Err(error)
            }
        }
    }
}

fn invalid(what: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, what)
}

impl<H: Held, P: Copy, R: Runtime> Checker<H, P, R> {
    pub fn charge(capacity: u32, peers: usize) -> Option<usize> {
        let slots = capacity.max(1).checked_next_power_of_two()? as usize;
        let a_slot = size_of::<Job<P>>() + size_of::<Verdict<P>>() + size_of::<Option<H>>();
        let a_copy = size_of::<Copied>().checked_add(KeyRing::body_keys_charge(peers))?;
        slots
            .checked_mul(a_slot)?
            .checked_add(a_copy.checked_mul(3)?)
    }

    pub(super) fn threaded(capacity: u32, keys: &KeyRing) -> Option<(Self, Worker<P, R>)> {
        let (jobs, popped) = ring::<Job<P>, R>(capacity).filter(|_| capacity > 0)?;
        let (verdicts, taken) = ring::<Verdict<P>, R>(capacity)?;
        let live = Arc::new(AtomicUsize::new(0));
        let shared = Shared::new();
        let worker = Worker {
            jobs: popped,
            verdicts,
            shared: Arc::clone(&shared),
            keys: Copied::of(keys, &live),
        };
        let mode = Mode::Thread {
            verdicts: taken,
            shared,
            handle: None,
        };
        Some((
            Self::over(jobs, Copied::of(keys, &live), live, mode),
            worker,
        ))
    }

    pub(super) fn inline(capacity: u32, keys: &KeyRing) -> Option<Self> {
        let (jobs, popped) = ring::<Job<P>, R>(capacity).filter(|_| capacity > 0)?;
        let live = Arc::new(AtomicUsize::new(0));
        let mode = Mode::Inline { jobs: popped };
        Some(Self::over(jobs, Copied::of(keys, &live), live, mode))
    }

    fn over(
        jobs: Producer<Job<P>, R>,
        keys: Box<Copied>,
        live: Arc<AtomicUsize>,
        mode: Mode<P, R>,
    ) -> Self {
        Self {
            out: (0..jobs.slots()).map(|_| None).collect(),
            jobs,
            pushed: 0,
            taken: 0,
            owed: 0,
            keys,
            live,
            mode,
            owner: PhantomData,
        }
    }

    pub fn rekey(&mut self, ring: &KeyRing) {
        self.keys = Copied::of(ring, &self.live);
        if let Mode::Thread { shared, .. } = &self.mode {
            drop(shared.keys.post(Copied::of(ring, &self.live)));
        }
    }

    pub fn key_copies(&self) -> usize {
        self.live.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(super) fn census(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.live)
    }

    pub fn on_thread(&self) -> bool {
        matches!(
            self.mode,
            Mode::Thread {
                handle: Some(_),
                ..
            }
        )
    }

    pub fn out(&self) -> u32 {
        self.pushed.wrapping_sub(self.taken)
    }

    /// Whether fewer jobs are out than the checker has slots. The thread releases a job's slot ahead of its verdict, so the job ring then has a free slot.
    #[inline]
    pub fn room(&self) -> bool {
        (self.out() as usize) < self.out.len()
    }

    #[inline]
    pub fn owed(&self) -> u64 {
        self.owed
    }

    #[inline]
    pub fn push(&mut self, hold: H, job: Job<P>) -> Result<(), Refused<H, P>> {
        if !self.room() || !job.lies_in(&hold) {
            return Err(Refused { hold, job });
        }
        let len = job.body_len() as u64;
        match self.jobs.write(job) {
            Ok(()) => {
                self.owed += len;
                let at = self.pushed as usize & (self.out.len() - 1);
                self.out[at] = Some(hold);
                self.pushed = self.pushed.wrapping_add(1);
                Ok(())
            }
            Err(job) => Err(Refused { hold, job }),
        }
    }

    pub fn publish(&mut self) {
        self.jobs.publish();
    }

    pub fn check_here(&self, refused: &Refused<H, P>) -> Option<Verdict<P>> {
        if !refused.job.lies_in(&refused.hold) {
            return None;
        }
        // SAFETY: `refused.hold` lives for the call and keeps the job's packet.
        Some(unsafe { pass(&self.keys.keys, &refused.job) })
    }

    pub fn take(&mut self) -> Option<Verdict<P>> {
        if self.out() == 0 {
            return None;
        }
        let verdict = match &mut self.mode {
            Mode::Thread {
                verdicts,
                shared,
                handle,
            } => match verdicts.pop() {
                Some(verdict) => verdict,
                None if shared.ended.load(Ordering::Acquire) == 0 => return None,
                None => verdicts.pop().unwrap_or_else(|| raise(handle)),
            },
            Mode::Inline { jobs } => {
                let job = jobs.pop()?;
                // SAFETY: the next occupied slot in `out` holds the hold that `push` found to keep this job's packet.
                unsafe { pass(&self.keys.keys, &job) }
            }
        };
        let at = self.taken as usize & (self.out.len() - 1);
        let hold = self.out[at].take();
        let hold = hold.expect("a job out keeps its hold until its verdict is taken");
        let held = hold.bytes().as_ptr_range();
        let (body, len) = verdict.checked().body();
        assert!(
            held.start.addr() <= body && body.saturating_add(len) <= held.end.addr(),
            "verdicts come back in push order"
        );
        self.taken = self.taken.wrapping_add(1);
        self.owed -= len as u64;
        Some(verdict)
    }

    /// True when the checker's thread has a verdict standing for each job out.
    #[cfg(test)]
    pub(crate) fn answered(&self) -> bool {
        match &self.mode {
            Mode::Thread { verdicts, .. } => verdicts.standing() == self.out(),
            Mode::Inline { .. } => true,
        }
    }

    pub fn failed(&self) -> bool {
        match &self.mode {
            Mode::Thread { shared, .. } => shared.ended.load(Ordering::Acquire) != 0,
            Mode::Inline { .. } => false,
        }
    }

    pub fn end(mut self) -> Vec<Verdict<P>> {
        let mut rest = Vec::with_capacity(self.out() as usize);
        self.jobs.publish();
        if let Mode::Thread { shared, .. } = &self.mode {
            shared.stop.store(1, Ordering::Release);
        }
        while self.out() > 0 {
            match self.take() {
                Some(verdict) => rest.push(verdict),
                None => R::idle(),
            }
        }
        self.join();
        rest
    }
}

impl<H, P, R: Runtime> Checker<H, P, R> {
    fn join(&mut self) {
        self.jobs.publish();
        let Mode::Thread { shared, handle, .. } = &mut self.mode else {
            return;
        };
        shared.stop.store(1, Ordering::Release);
        match handle.take() {
            Some(handle) => {
                if let Err(panic) = handle.join()
                    && !std::thread::panicking()
                {
                    std::panic::resume_unwind(panic);
                }
            }
            None => {
                while shared.ended.load(Ordering::Acquire) == 0 {
                    R::idle();
                }
            }
        }
    }
}

impl<H, P, R: Runtime> Drop for Checker<H, P, R> {
    fn drop(&mut self) {
        self.join();
    }
}

fn raise<V>(handle: &mut Option<JoinHandle<()>>) -> V {
    if let Some(Err(panic)) = handle.take().map(JoinHandle::join) {
        std::panic::resume_unwind(panic);
    }
    panic!("the body-check thread ended with a job out");
}

#[cfg(test)]
impl<H, P, R: Runtime> Checker<H, P, R> {
    /// Sets the counts of an idle checker and the positions of its rings to `at`, in the checker and in `worker`, the thread's half of a threaded one.
    pub(super) fn set_positions(&mut self, worker: Option<&mut Worker<P, R>>, at: u32) {
        assert_eq!(self.pushed.wrapping_sub(self.taken), 0, "an idle checker");
        (self.pushed, self.taken) = (at, at);
        (self.jobs.tail, self.jobs.published, self.jobs.head) = (at, at, at);
        self.jobs.shared.head.0.store(at, Ordering::Release);
        self.jobs.shared.tail.0.store(at, Ordering::Release);
        match (&mut self.mode, worker) {
            (Mode::Thread { verdicts, .. }, Some(worker)) => {
                (worker.jobs.head, worker.jobs.released, worker.jobs.tail) = (at, at, at);
                (
                    worker.verdicts.tail,
                    worker.verdicts.published,
                    worker.verdicts.head,
                ) = (at, at, at);
                verdicts.shared.head.0.store(at, Ordering::Release);
                verdicts.shared.tail.0.store(at, Ordering::Release);
                (verdicts.head, verdicts.released, verdicts.tail) = (at, at, at);
            }
            (Mode::Inline { jobs }, None) => {
                (jobs.head, jobs.released, jobs.tail) = (at, at, at);
            }
            _ => panic!("a worker for a threaded checker alone"),
        }
    }

    pub(super) fn positions(&self) -> (u32, u32, u32, u32) {
        (self.pushed, self.taken, self.jobs.tail, self.jobs.head)
    }
}
