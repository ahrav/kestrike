//! [`Threads`] is a set of body-check threads that the checkers of several owners share: thread `j` runs checker `j` of each set that took the threads, a turn each in a row.
//!
//! Invariants:
//!
//! - ONE-THREAD: a worker stands on one thread from its hand-over to its drop, so each job ring keeps its one consumer and each verdict ring its one producer, and a checker's verdicts come back in push order, as under a thread of its own.
//! - A-TURN-EACH: a thread gives each worker it holds one turn a round, in the order it took them, and idles only behind a round in which none worked. A turn is one `Worker::turn`, and a second one where the worker then holds jobs it had seen: two batches at the most, so a job stands at most two batches of each other worker behind.
//! - TAKEN: a hand-over sends the worker and then sets the thread's `handed`. The thread clears `handed` ahead of its look at the channel, so a later look finds a worker sent behind that one.
//! - LEFT: a worker leaves its thread at the turn that finds its checker's stop behind an empty job ring, and the thread drops it there. The thread's own end drops each worker it holds and each worker sent and not taken. Every such drop stores the worker's `ended`, so a checker's end and its drop return under either order of the two.
//! - PANIC: a pass that panics ends its thread. Each checker with a worker there then reads `failed`, a `take` of one with a job out panics, and the drop of the [`Threads`] joins every thread and then resumes the first such panic unless its own thread is unwinding.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

use crate::net::auth::BodyKeys;
use crate::storage::CpuSet;

use super::checker::{bound, invalid};
use super::job::{Job, Verdict};
use super::runtime::{Runtime, Std};
use super::worker::{Source, Turn, Worker};

/// One worker with its pass and its source.
trait Lane: Send {
    fn turn(&mut self) -> Turn;
}

struct Seated<P, F, S> {
    worker: Worker<P, Std>,
    pass: F,
    source: S,
}

impl<P, F, S> Lane for Seated<P, F, S>
where
    P: Send,
    F: FnMut(&BodyKeys, &Job<P>) -> Verdict<P> + Send,
    S: Source + Send,
{
    /// One batch, and a second one where the worker holds jobs it had seen when the first ended, so the part of a hand-over that stands at one checker, up to four fragments of it, is checked in a row.
    #[inline]
    fn turn(&mut self) -> Turn {
        let first = self.worker.turn(&mut self.pass, &mut self.source);
        if first == Turn::Worked && self.worker.jobs.seen() != 0 {
            self.worker.turn(&mut self.pass, &mut self.source);
        }
        first
    }
}

struct Signals {
    handed: AtomicU32,
    stop: AtomicU32,
}

struct Seat {
    signals: Arc<Signals>,
    lanes: Sender<Box<dyn Lane>>,
    handle: Option<JoinHandle<()>>,
}

/// Body-check threads for the sets that `Checkers::start_on` makes over them. The drop stops and joins the threads, so the value outlives each such set's last job out.
pub struct Threads {
    seats: Vec<Seat>,
    /// The sets that took the threads.
    places: AtomicUsize,
}

impl Threads {
    /// One thread for each of `cpus`, bound to it, where it polls without rest.
    ///
    /// # Errors
    ///
    /// A CPU past the widest `CpuSet`, a thread that does not start and a binding that fails. The threads started before it are stopped and joined.
    pub fn start(cpus: &[usize]) -> std::io::Result<Self> {
        let mut threads = Self {
            seats: Vec::with_capacity(cpus.len()),
            places: AtomicUsize::new(0),
        };
        for &cpu in cpus {
            let bind = CpuSet::from_cpus(&[cpu]).ok_or_else(|| invalid("the body-check CPU"))?;
            let signals = Arc::new(Signals {
                handed: AtomicU32::new(0),
                stop: AtomicU32::new(0),
            });
            let (lanes, taken) = mpsc::channel();
            let polled = Arc::clone(&signals);
            let handle = bound(bind, move || serve(&polled, &taken))?;
            threads.seats.push(Seat {
                signals,
                lanes,
                handle: Some(handle),
            });
        }
        Ok(threads)
    }

    pub fn len(&self) -> usize {
        self.seats.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seats.is_empty()
    }

    /// The count of the calls before this one: each set takes one place.
    pub(super) fn place(&self) -> usize {
        self.places.fetch_add(1, Ordering::Relaxed)
    }

    /// `seat` hands `worker` to thread `at`, which gives it its first turn in the round behind its next look at the channel.
    ///
    /// # Errors
    ///
    /// A thread that has ended. The worker is dropped, so its checker reads `failed`.
    pub(super) fn seat<P, F, S>(
        &self,
        at: usize,
        worker: Worker<P, Std>,
        pass: F,
        source: S,
    ) -> std::io::Result<()>
    where
        P: Send + 'static,
        F: FnMut(&BodyKeys, &Job<P>) -> Verdict<P> + Send + 'static,
        S: Source + Send + 'static,
    {
        let seat = &self.seats[at];
        let lane = Box::new(Seated {
            worker,
            pass,
            source,
        });
        let ended = |_| std::io::Error::other("the body-check thread ended");
        seat.lanes.send(lane).map_err(ended)?;
        seat.signals.handed.store(1, Ordering::Release);
        Ok(())
    }
}

fn serve(signals: &Signals, taken: &Receiver<Box<dyn Lane>>) {
    let mut lanes: Vec<Box<dyn Lane>> = Vec::new();
    while signals.stop.load(Ordering::Acquire) == 0 {
        if signals.handed.load(Ordering::Acquire) != 0 {
            signals.handed.store(0, Ordering::Release);
            lanes.extend(taken.try_iter());
        }
        let mut worked = false;
        lanes.retain_mut(|lane| match lane.turn() {
            Turn::Worked => {
                worked = true;
                true
            }
            Turn::Idle => true,
            Turn::Ended => false,
        });
        if !worked {
            Std::idle();
        }
    }
}

impl Drop for Threads {
    fn drop(&mut self) {
        for seat in &self.seats {
            seat.signals.stop.store(1, Ordering::Release);
        }
        let joined = self.seats.iter_mut().filter_map(|seat| seat.handle.take());
        let panics: Vec<_> = joined.filter_map(|handle| handle.join().err()).collect();
        if let Some(panic) = panics.into_iter().next()
            && !std::thread::panicking()
        {
            std::panic::resume_unwind(panic);
        }
    }
}
