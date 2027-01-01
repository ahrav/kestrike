//! Loom kernel for the kept handles: the list's join of finished threads
//! against a keep and a thread's end, and an owner's drop of its worker set
//! against the job's end, over every schedule of the list's lock, a
//! worker's busy flag, its job channel and its thread's end. One kernel
//! hands its job by `offer` to a worker that `reserve` started; the others
//! hand theirs by `run`.
//!
//! Properties at the end of every execution: no handle dropped unjoined,
//! each thread's result reached exactly one join, each job ran once, an
//! owner's drop returned without waiting for a job, and joins by later
//! owners emptied the list.
//!
//! The kernel runs the crate's own `Kept` and `Workers` on the stand-ins
//! of `modeled`. No thread panics in it, so the path on which a call finds
//! a worker's thread ended is not reached, and no thread start fails. A
//! kernel starts at most three threads beside its own. The kernel of two
//! workers checks every schedule of at most five preemptions and the
//! kernel of two owners every schedule of at most four; the others check
//! every schedule.

use std::mem;
use std::sync::atomic::{AtomicUsize as Count, Ordering::SeqCst};
use std::sync::{Arc, PoisonError};

use super::{ORPHANS, Worker, Workers, join, join_finished_orphans};
use crate::Kept;
use crate::modeled::atomic::Ordering;
use crate::modeled::mpsc;
use crate::modeled::thread::{Builder, JoinHandle, dropped_unjoined};

/// Checks `kernel` over every schedule with at most `preemptions`
/// preemptions.
fn bounded(preemptions: usize, kernel: impl Fn() + Sync + Send + 'static) {
    let mut model = loom::model::Builder::new();
    model.preemption_bound = Some(preemptions);
    model.check(kernel);
}

/// A thread that returns `value`.
fn returning(value: usize) -> JoinHandle<usize> {
    Builder::new().spawn(move || value).unwrap()
}

/// Joins the finished threads of `list` until it holds none and returns
/// the sum of what they returned.
fn drained(list: &Kept<usize>) -> usize {
    let mut sum = 0;
    while list.held() > 0 {
        list.join_finished(|outcome| sum += outcome.unwrap());
        loom::thread::yield_now();
    }
    sum
}

/// Makes and drops owners, each of which joins the finished orphans, until
/// the process's list holds none.
fn later_owners_join_the_orphans() {
    while ORPHANS.held() > 0 {
        drop(Workers::new("later", 1));
        loom::thread::yield_now();
    }
}

/// A job that counts its run in the returned count.
fn counted() -> (impl FnOnce() + Send + 'static, Arc<Count>) {
    let ran = Arc::new(Count::new(0));
    let runs = Arc::clone(&ran);
    (
        move || {
            runs.fetch_add(1, SeqCst);
        },
        ran,
    )
}

#[test]
fn a_join_racing_a_keep_and_a_threads_end_joins_each_thread_once() {
    loom::model(|| {
        let list = Arc::new(Kept::new());
        list.keep([returning(1)]);
        let joiner = {
            let list = Arc::clone(&list);
            loom::thread::spawn(move || {
                let mut sum = 0;
                list.join_finished(|outcome| sum += outcome.unwrap());
                sum
            })
        };
        list.keep([returning(2)]);
        let joined = joiner.join().unwrap() + drained(&list);
        assert_eq!(dropped_unjoined(), 0, "a handle dropped unjoined");
        assert_eq!(joined, 3, "a thread's result reached no join, or two");
    });
}

#[test]
fn two_keeps_that_join_the_finished_join_each_thread_once() {
    loom::model(|| {
        let list = Arc::new(Kept::new());
        let other = {
            let list = Arc::clone(&list);
            loom::thread::spawn(move || {
                let mut sum = 0;
                list.keep_and_join_finished([returning(1)], |outcome| sum += outcome.unwrap());
                sum
            })
        };
        let mut joined = 0;
        list.keep_and_join_finished([returning(2)], |outcome| joined += outcome.unwrap());
        joined += other.join().unwrap() + drained(&list);
        assert_eq!(dropped_unjoined(), 0, "a handle dropped unjoined");
        assert_eq!(joined, 3, "a thread's result reached no join, or two");
    });
}

#[test]
fn an_owner_that_drops_as_its_job_ends_joins_or_keeps_its_worker() {
    loom::model(|| {
        let (job, ran) = counted();
        let set = Workers::new("worker", 1);
        set.run(job).unwrap();
        drop(set);
        later_owners_join_the_orphans();
        assert_eq!(dropped_unjoined(), 0, "a handle dropped unjoined");
        assert_eq!(ran.load(SeqCst), 1, "the job ran no time, or twice");
    });
}

#[test]
fn a_second_call_takes_the_idle_worker_or_starts_one_and_the_drop_drops_neither() {
    bounded(5, || {
        let (first, ran_first) = counted();
        let (second, ran_second) = counted();
        let set = Workers::new("worker", 2);
        set.run(first).unwrap();
        set.run(second).unwrap();
        drop(set);
        later_owners_join_the_orphans();
        assert_eq!(dropped_unjoined(), 0, "a handle dropped unjoined");
        assert_eq!(ran_first.load(SeqCst), 1, "the job ran no time, or twice");
        assert_eq!(ran_second.load(SeqCst), 1, "the job ran no time, or twice");
    });
}

#[test]
fn a_call_to_a_full_set_is_refused_or_takes_the_idle_worker() {
    loom::model(|| {
        let (first, ran_first) = counted();
        let (second, ran_second) = counted();
        let set = Workers::new("worker", 1);
        set.run(first).unwrap();
        let taken = set.run(second).is_ok();
        drop(set);
        later_owners_join_the_orphans();
        assert_eq!(dropped_unjoined(), 0, "a handle dropped unjoined");
        assert_eq!(ran_first.load(SeqCst), 1, "the job ran no time, or twice");
        assert_eq!(
            ran_second.load(SeqCst),
            usize::from(taken),
            "a refused job ran, or a taken one did not"
        );
    });
}

/// The job holds until the model lets it go, which it does only after the
/// owner's drop has returned: a drop that waited for the job would never
/// return, and Loom would report the deadlock.
#[test]
fn an_owners_drop_does_not_wait_for_a_job_and_a_later_owner_joins_its_worker() {
    loom::model(|| {
        let (release, held) = mpsc::channel::<()>();
        let set = Workers::new("worker", 1);
        set.run(move || {
            let _ = held.recv();
        })
        .unwrap();
        drop(set);
        assert_eq!(dropped_unjoined(), 0, "a handle dropped unjoined");
        assert_eq!(ORPHANS.held(), 1, "the drop did not keep the busy worker");
        assert_eq!(ORPHANS.unfinished(), 1);
        drop(release);
        later_owners_join_the_orphans();
        assert_eq!(dropped_unjoined(), 0, "a handle dropped unjoined");
    });
}

/// The job is offered to a worker that a reserve started, and holds until
/// the model lets it go, which it does only after the owner's drop has
/// returned. An offer that left its worker reading idle would have the
/// drop join that worker, which never returns, and Loom would report the
/// deadlock.
#[test]
fn an_owners_drop_does_not_wait_for_a_job_offered_to_a_reserved_worker() {
    loom::model(|| {
        let ran = Arc::new(Count::new(0));
        let runs = Arc::clone(&ran);
        let (release, held) = mpsc::channel::<()>();
        let set = Workers::new("worker", 1);
        set.reserve().unwrap();
        set.offer(move || {
            runs.fetch_add(1, SeqCst);
            let _ = held.recv();
        })
        .unwrap();
        drop(set);
        assert_eq!(dropped_unjoined(), 0, "a handle dropped unjoined");
        assert_eq!(ORPHANS.held(), 1, "the drop did not keep the busy worker");
        drop(release);
        later_owners_join_the_orphans();
        assert_eq!(dropped_unjoined(), 0, "a handle dropped unjoined");
        assert_eq!(ran.load(SeqCst), 1, "the job ran no time, or twice");
    });
}

#[test]
fn two_owners_that_drop_at_once_join_each_orphan_once() {
    bounded(4, || {
        let (first, ran_first) = counted();
        let (second, ran_second) = counted();
        let set = Workers::new("worker", 1);
        set.run(first).unwrap();
        let other = loom::thread::spawn(move || {
            let set = Workers::new("worker", 1);
            set.run(second).unwrap();
        });
        drop(set);
        other.join().unwrap();
        later_owners_join_the_orphans();
        assert_eq!(dropped_unjoined(), 0, "a handle dropped unjoined");
        assert_eq!(ran_first.load(SeqCst), 1, "the job ran no time, or twice");
        assert_eq!(ran_second.load(SeqCst), 1, "the job ran no time, or twice");
    });
}

/// The owner's drop with one branch changed: a worker inside a job has its
/// handle dropped where the drop keeps it.
fn drop_that_lets_a_busy_worker_go(mut set: Workers) {
    let workers = mem::take(
        set.workers
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner),
    );
    for Worker { jobs, handle, busy } in workers {
        let idle = !busy.load(Ordering::Acquire);
        drop(jobs);
        if idle {
            join(handle);
        } else {
            drop(handle);
        }
    }
    join_finished_orphans();
}

#[test]
#[should_panic(expected = "a handle dropped unjoined")]
fn negative_control_a_drop_that_lets_a_busy_worker_go_drops_its_handle_unjoined() {
    loom::model(|| {
        let (release, held) = mpsc::channel::<()>();
        let set = Workers::new("worker", 1);
        set.run(move || {
            let _ = held.recv();
        })
        .unwrap();
        drop_that_lets_a_busy_worker_go(set);
        drop(release);
        later_owners_join_the_orphans();
        assert_eq!(dropped_unjoined(), 0, "a handle dropped unjoined");
    });
}

#[test]
#[should_panic(expected = "a handle dropped unjoined")]
fn negative_control_a_list_that_drops_with_a_handle_in_it_drops_it_unjoined() {
    loom::model(|| {
        let list = Kept::new();
        list.keep([returning(1)]);
        drop(list);
        assert_eq!(dropped_unjoined(), 0, "a handle dropped unjoined");
    });
}
