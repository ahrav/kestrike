//! `Workers` is the set of long-lived helper threads of one owner. A call
//! hands its blocking step to an idle worker and waits for the answer only
//! until its own deadline, so no thread starts and none ends on a call's
//! path.
//!
//! No handle of a worker is ever dropped. A dropped `JoinHandle` detaches
//! its thread through `pthread_detach`, and in glibc 2.34 to 2.42 that call
//! reads the thread's descriptor after it has marked the thread detached,
//! when a thread that exits in between has already freed the descriptor.
//! A handle stays in its set while the owner lives and its thread runs.
//! The owner's drop closes each worker's channel and joins the workers
//! that are idle, which end at once. A worker that is inside a job then
//! could run on for as long as its job does, so the drop does not wait
//! for it: its handle goes to the process's list of orphans, and a later
//! drop, or the making of a set, joins it once its thread has finished.
//! The handles still in that list when the process exits are never
//! dropped either: a static has no destructor.
//!
//! Only a drop and the making of a set join. A join waits for the
//! thread's exit, its thread-local destructors included, and nothing
//! bounds those, so a call joins no thread: a worker whose thread has
//! ended by a panic leaves its set for the orphans as the next call
//! finds it. A join forgets the payload of such a panic, so no payload's
//! drop can unwind through the code that holds the other handles.
//!
//! The orphans are bounded for the process. No set starts a worker while
//! `LIVE_ORPHANS` orphans are still in their jobs, so a process whose
//! owners alive at one time hold at most `n` workers never has more than
//! `n + LIVE_ORPHANS - 1` worker threads. The making of a set and the
//! drop of a set join the orphans that have finished, so the list holds
//! the orphans still in their jobs and those that finished since.
//!
//! A set starts a worker only when a call finds none idle, up to its cap.
//! A call that finds every worker of a full set busy is refused, so a job
//! never waits behind another job. The thread of a new worker starts
//! outside the set's lock, so a call never waits for another call's
//! thread start either.
//!
//! An owner whose calls must start no thread starts its workers ahead of
//! them, each by a `reserve`, and hands each job by `offer`, which takes
//! a worker that stands idle or is refused and starts none.

use std::io;
use std::mem;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, PoisonError};
#[cfg(not(all(test, loom)))]
use std::{
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    sync::mpsc::{self, Receiver, Sender},
    sync::{Mutex, MutexGuard},
    thread::{self, JoinHandle},
};

#[cfg(all(test, loom))]
use crate::modeled::{
    Mutex, MutexGuard,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};
use crate::{Kept, forget_payload};

type Job = Box<dyn FnOnce() + Send>;

/// One worker thread, its job channel, and whether a job is on it.
#[derive(Debug)]
struct Worker {
    jobs: Sender<Job>,
    handle: JoinHandle<()>,
    /// Set by the call that hands the worker a job, under the set's lock,
    /// and cleared by the worker once the job has returned and dropped
    /// what it captured. A worker that reads idle has an empty channel.
    busy: Arc<AtomicBool>,
}

/// The helper threads of one owner: at most `cap`, each named `name`.
#[derive(Debug)]
pub struct Workers {
    name: &'static str,
    cap: usize,
    workers: Mutex<Vec<Worker>>,
    /// The places of workers whose threads calls are starting. It is read
    /// and written under the lock of `workers`.
    starting: AtomicUsize,
}

impl Workers {
    /// An empty set. Its threads start with the calls that need them.
    /// The orphans whose threads have finished are joined here as well as
    /// in a drop, which gives their stacks back.
    #[must_use]
    pub fn new(name: &'static str, cap: usize) -> Self {
        join_finished_orphans();
        Self {
            name,
            cap,
            workers: Mutex::new(Vec::new()),
            starting: AtomicUsize::new(0),
        }
    }

    /// `run` hands `job` to an idle worker, or to a new one while the set
    /// holds fewer than `cap`, and returns without waiting for the job. The
    /// worker counts as busy until `job` has returned and its captures have
    /// dropped. A panic in `job` ends the job and not the worker. A worker
    /// whose thread has ended leaves the set for the orphans, unjoined: a
    /// call joins no thread. A new worker's thread starts outside the
    /// set's lock, with its place in the set taken, so a call waits for
    /// no other call's thread start.
    ///
    /// # Errors
    ///
    /// `WouldBlock` when all `cap` workers are busy or starting, or when a
    /// worker would have to start while `LIVE_ORPHANS` orphans are still
    /// in their jobs, or the operating system's error for a worker thread
    /// that cannot start. `job` is then dropped by the calling thread
    /// without having run.
    pub fn run(&self, job: impl FnOnce() + Send + 'static) -> io::Result<()> {
        let job: Job = Box::new(job);
        {
            let mut workers = lock(&self.workers);
            // A worker's thread ends while its owner lives only by a panic
            // that left its loop. A join would wait for that thread's
            // exit, so the handle goes to the orphans and no call joins.
            if workers.iter().any(|worker| worker.handle.is_finished()) {
                let ended = workers.extract_if(.., |worker| worker.handle.is_finished());
                ORPHANS.keep(ended.map(|worker| worker.handle));
            }
            let idle = workers
                .iter()
                .find(|worker| !worker.busy.load(Ordering::Acquire));
            if let Some(idle) = idle {
                idle.busy.store(true, Ordering::Release);
                // A panic leaves the loop only from inside a job, where
                // the worker reads busy.
                idle.jobs
                    .send(job)
                    .expect("a worker that reads idle is in its loop");
                return Ok(());
            }
            let full = workers.len() + self.starting.load(Ordering::Relaxed) >= self.cap;
            if full || orphans_at_their_cap() {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.starting.fetch_add(1, Ordering::Relaxed);
        }
        let started = self.start(job);
        let mut workers = lock(&self.workers);
        self.starting.fetch_sub(1, Ordering::Relaxed);
        workers.push(started?);
        Ok(())
    }

    /// `reserve` starts one worker that stands idle, while the set holds
    /// fewer than `cap`, and hands it no job: the worker's thread waits
    /// for the first job an `offer` or a `run` hands it, and the set
    /// counts the worker as idle from this call's return. The bounds are
    /// those of `run`. A worker whose thread has ended leaves the set for
    /// the orphans first, unjoined. The new worker's thread starts outside
    /// the set's lock, with its place in the set taken, so no other call
    /// waits for the start: the call takes the set's lock for the
    /// admission and again to put the worker into the set, and the
    /// orphans' list for its count.
    ///
    /// # Errors
    ///
    /// `WouldBlock` when the set holds `cap` workers, those that are
    /// starting among them, or when `LIVE_ORPHANS` orphans are still in
    /// their jobs, or the operating system's error for a worker thread
    /// that cannot start. The set then holds the workers it held, and the
    /// place of a thread that did not start is free again.
    pub fn reserve(&self) -> io::Result<()> {
        {
            let mut workers = lock(&self.workers);
            if workers.iter().any(|worker| worker.handle.is_finished()) {
                let ended = workers.extract_if(.., |worker| worker.handle.is_finished());
                ORPHANS.keep(ended.map(|worker| worker.handle));
            }
            let full = workers.len() + self.starting.load(Ordering::Relaxed) >= self.cap;
            if full || orphans_at_their_cap() {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.starting.fetch_add(1, Ordering::Relaxed);
        }
        let started = self.start_idle();
        let mut workers = lock(&self.workers);
        self.starting.fetch_sub(1, Ordering::Relaxed);
        workers.push(started?);
        Ok(())
    }

    /// `offer` hands `job` to a worker that stands idle and returns
    /// without waiting for the job. It starts no thread, joins none and
    /// waits for none: under the set's lock it reads the workers' flags
    /// and sends the job on the idle worker's channel, which has no bound,
    /// and it takes no other lock of this crate. The worker counts as busy
    /// until `job` has returned and its captures have dropped, and a panic
    /// in `job` ends the job and not the worker, as in `run`.
    ///
    /// # Errors
    ///
    /// `WouldBlock` when no worker of the set stands idle: for an empty
    /// set, and for a set whose workers are each inside a job, still
    /// starting, or ended. `job` is then dropped by the calling thread
    /// without having run, and the set holds the workers it held.
    pub fn offer(&self, job: impl FnOnce() + Send + 'static) -> io::Result<()> {
        let job: Job = Box::new(job);
        let workers = lock(&self.workers);
        let idle = workers
            .iter()
            .find(|worker| !worker.busy.load(Ordering::Acquire));
        let Some(idle) = idle else {
            return Err(io::ErrorKind::WouldBlock.into());
        };
        idle.busy.store(true, Ordering::Release);
        // A panic leaves the loop only from inside a job, where the worker
        // reads busy, and a reserved worker holds its channel from its
        // thread's start.
        idle.jobs
            .send(job)
            .expect("a worker that reads idle holds its channel");
        Ok(())
    }

    /// Starts a worker's thread, busy from its start with `job`.
    fn start(&self, job: Job) -> io::Result<Worker> {
        let (jobs, queue) = mpsc::channel::<Job>();
        let busy = Arc::new(AtomicBool::new(true));
        let clears = Arc::clone(&busy);
        let handle = thread::Builder::new()
            .name(self.name.to_owned())
            .spawn(move || work(&queue, &clears))?;
        jobs.send(job)
            .expect("a worker holds its channel until the channel closes");
        Ok(Worker { jobs, handle, busy })
    }

    /// Starts a worker's thread that stands idle, its channel empty.
    fn start_idle(&self) -> io::Result<Worker> {
        let (jobs, queue) = mpsc::channel::<Job>();
        let busy = Arc::new(AtomicBool::new(false));
        let clears = Arc::clone(&busy);
        let handle = thread::Builder::new()
            .name(self.name.to_owned())
            .spawn(move || work(&queue, &clears))?;
        Ok(Worker { jobs, handle, busy })
    }
}

/// Runs each job of `queue` until the channel closes, and marks the worker
/// idle after each.
fn work(queue: &Receiver<Job>, busy: &AtomicBool) {
    while let Ok(job) = queue.recv() {
        // The job is called once and never observed again, so no state it
        // broke is seen after the unwind. A payload that panics as it
        // drops here ends this thread, which the next call finds ended.
        drop(panic::catch_unwind(AssertUnwindSafe(job)));
        busy.store(false, Ordering::Release);
    }
}

impl Drop for Workers {
    /// Closes every worker's channel. An idle worker has an empty channel
    /// and ends at once, so it is joined here. A busy worker ends after its
    /// job, which the drop does not wait for: its handle goes to the
    /// orphans. The orphans whose threads have finished are joined last,
    /// those of this set among them.
    fn drop(&mut self) {
        let workers = mem::take(
            self.workers
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for Worker { jobs, handle, busy } in workers {
            let idle = !busy.load(Ordering::Acquire);
            drop(jobs);
            if idle {
                join(handle);
            } else {
                ORPHANS.keep([handle]);
            }
        }
        join_finished_orphans();
    }
}

/// The handles of workers that were inside a job when their owner
/// dropped, and of workers whose threads ended by a panic.
#[cfg(not(all(test, loom)))]
static ORPHANS: Kept<()> = Kept::new();

#[cfg(all(test, loom))]
loom::lazy_static! {
    /// The model's list is made anew for each execution.
    static ref ORPHANS: Kept<()> = Kept::new();
}

/// The orphans still inside their jobs at which no set starts a worker.
/// An orphan's job can run on without limit, and each owner has its own
/// cap, so without this bound a process that makes and drops owners
/// whose jobs hang would keep one cap's worth of threads for each.
pub const LIVE_ORPHANS: usize = 16;

/// Whether `LIVE_ORPHANS` orphans are still inside their jobs. An orphan
/// whose thread has finished does not count, joined or not.
fn orphans_at_their_cap() -> bool {
    ORPHANS.unfinished() >= LIVE_ORPHANS
}

/// Joins the orphans whose threads have finished, outside the list's lock.
/// Such a thread has left its loop, so its exit is all a join waits for.
fn join_finished_orphans() {
    ORPHANS.join_finished(forget_payload);
}

/// Joins `thread`. The payload of a panic that ended the thread is
/// forgotten, not dropped: a payload whose drop panics would unwind out
/// of the joining code and drop the handles that code still holds.
fn join(thread: JoinHandle<()>) {
    forget_payload(thread.join());
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(all(not(all(test, loom)), any(test, feature = "test-support")))]
impl Workers {
    /// The number of the set's workers that read busy.
    pub fn busy(&self) -> usize {
        let workers = lock(&self.workers);
        let busy = workers
            .iter()
            .filter(|worker| worker.busy.load(Ordering::Acquire));
        busy.count()
    }

    /// Joins the process's orphans that have finished and returns how
    /// many are left.
    pub fn orphans_left() -> usize {
        drop(Workers::new("later", 1));
        ORPHANS.held()
    }
}

#[cfg(all(
    test,
    not(loom),
    target_os = "linux",
    target_env = "gnu",
    target_pointer_width = "64"
))]
#[path = "workers_tests.rs"]
mod tests;

#[cfg(all(test, loom))]
#[path = "kept_model.rs"]
mod kept_model;
