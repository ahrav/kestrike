//! `Kept` tests hold threads on channels, so a thread runs until its test
//! lets it go, and read a list by thread: a thread that still runs stays in
//! its list under every interleaving. Each list is the test's own, and is
//! leaked, as a static's list is never dropped: a list that dropped would
//! drop the handles it still holds.

use std::panic;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::{Kept, forget_payload};
use crate::detaches::detaches;
use crate::wait::{WAIT, eventually};

/// An empty list that is never dropped.
fn leaked<T>() -> &'static Kept<T> {
    Box::leak(Box::new(Kept::new()))
}

/// A thread that returns `value` once the returned sender drops, or after
/// `WAIT`.
fn held<T: Send + 'static>(value: T) -> (JoinHandle<T>, Sender<()>) {
    let (release, holds) = mpsc::channel::<()>();
    let handle = thread::spawn(move || {
        let _ = holds.recv_timeout(WAIT);
        value
    });
    (handle, release)
}

/// A thread that has returned `value`.
fn ended<T: Send + 'static>(value: T) -> JoinHandle<T> {
    let handle = thread::spawn(move || value);
    assert!(eventually(|| handle.is_finished()));
    handle
}

/// A thread that a panic with the payload `payload` has ended. The panic
/// is raised without the hook, so it prints no message.
fn panicked<T: Send + 'static>(payload: impl Send + 'static) -> JoinHandle<T> {
    let handle = thread::spawn(move || panic::resume_unwind(Box::new(payload)));
    assert!(eventually(|| handle.is_finished()));
    handle
}

/// A join leaves the handle of a thread that still runs and gives the
/// caller nothing for it. Once the thread has finished, the next join
/// takes the handle out and gives the caller what the thread returned.
#[test]
fn a_handle_stays_while_its_thread_runs_and_is_joined_once_it_has_finished() {
    let list = leaked();
    let (handle, release) = held(7_u32);
    let thread = handle.thread().id();
    list.keep([handle]);
    let mut outcomes = Vec::new();
    list.join_finished(|outcome| outcomes.push(outcome.unwrap()));
    assert!(outcomes.is_empty());
    assert!(list.holds(thread));
    drop(release);
    assert!(eventually(|| !list.holds_unfinished(thread)));
    assert!(list.holds(thread));
    list.join_finished(|outcome| outcomes.push(outcome.unwrap()));
    assert_eq!(outcomes, [7]);
    assert!(!list.holds(thread));
    assert_eq!(list.held(), 0);
}

/// `keep` returns the number of handles the list holds after it added its
/// own, whether their threads run or have finished.
#[test]
fn keep_returns_the_number_of_handles_the_list_then_holds() {
    let list = leaked();
    let (first, _release_first) = held(());
    let (second, _release_second) = held(());
    assert_eq!(list.keep([first, second]), 2);
    assert_eq!(list.keep([]), 2);
    assert_eq!(list.keep([ended(())]), 3);
    assert_eq!(list.held(), 3);
}

/// `named` counts the kept handles by their threads' name, finished or not.
#[test]
fn named_counts_the_kept_threads_of_one_name() {
    let list = leaked();
    let named = |name: &str| {
        let handle = thread::Builder::new().name(name.to_owned()).spawn(|| ());
        handle.unwrap()
    };
    list.keep([named("reader"), named("reaper"), named("reader"), ended(())]);
    assert_eq!(list.named("reader"), 2);
    assert_eq!(list.named("reaper"), 1);
    assert_eq!(list.named("writer"), 0);
}

/// One join takes every finished thread and no other: it gives the caller
/// the value of the thread that returned and the payload of the thread
/// that panicked, in the order the list took them, and the thread that
/// still runs stays.
#[test]
fn a_join_gives_the_caller_each_finished_threads_result_in_the_lists_order() {
    let list = leaked();
    let (running, _release) = held(1_u32);
    let thread = running.thread().id();
    list.keep([ended(2), running]);
    list.keep([panicked("ended in a panic"), ended(4)]);
    let mut outcomes = Vec::new();
    list.join_finished(|outcome| {
        outcomes.push(outcome.map_err(|payload| *payload.downcast::<&str>().unwrap()));
    });
    assert_eq!(outcomes, [Ok(2), Err("ended in a panic"), Ok(4)]);
    assert!(list.holds(thread));
    assert_eq!(list.held(), 1);
}

/// `keep_and_join_finished` adds its handles and joins the finished
/// threads in one call: the thread kept earlier and the finished one among
/// the added are joined, and the added thread that still runs stays.
#[test]
fn one_call_keeps_its_handles_and_joins_every_finished_thread() {
    let list = leaked();
    list.keep([ended("earlier")]);
    let (running, _release) = held("running");
    let thread = running.thread().id();
    let mut outcomes = Vec::new();
    list.keep_and_join_finished([running, ended("added")], |outcome| {
        outcomes.push(outcome.unwrap());
    });
    assert_eq!(outcomes, ["earlier", "added"]);
    assert!(list.holds(thread));
    assert_eq!(list.held(), 1);
}

/// `unfinished` counts the kept threads that still run and not the
/// finished ones, which stay in the list until a join.
#[test]
fn unfinished_counts_the_kept_threads_that_still_run() {
    let list = leaked();
    let (first, release_first) = held(());
    let (second, release_second) = held(());
    list.keep([first, ended(()), second]);
    assert_eq!(list.unfinished(), 2);
    drop(release_first);
    assert!(eventually(|| list.unfinished() == 1));
    drop(release_second);
    assert!(eventually(|| list.unfinished() == 0));
    assert_eq!(list.held(), 3);
}

/// While a test holds a list, a `keep` on another thread waits at the
/// list: it has not returned 50 ms later, and returns once the hold ends.
#[test]
fn a_keep_waits_while_the_list_is_held() {
    let list = leaked::<()>();
    let hold = list.hold();
    let (kept, keeps) = mpsc::channel();
    let keeper = thread::spawn(move || {
        list.keep([ended(())]);
        let _ = kept.send(());
    });
    assert!(keeps.recv_timeout(Duration::from_millis(50)).is_err());
    drop(hold);
    keeps.recv_timeout(WAIT).unwrap();
    keeper.join().unwrap();
    assert_eq!(list.held(), 1);
}

/// The calling thread detaches no thread across the list's calls: not
/// the thread the list keeps while it runs, and not the threads a join
/// takes, whether they returned or panicked.
#[test]
fn a_list_detaches_neither_the_thread_it_keeps_nor_the_threads_it_joins() {
    let list = leaked();
    let (running, _release) = held(());
    let before = detaches();
    list.keep_and_join_finished([running, ended(())], drop);
    list.keep([ended(()), panicked("ended in a panic")]);
    list.join_finished(forget_payload);
    assert_eq!(list.held(), 1);
    assert_eq!(detaches() - before, 0);
}

/// A join whose `outcome` panics gives the handles it has taken out and
/// not yet joined back to the list, and the panic leaves the call: the
/// unwind detaches no thread, and the next join takes the finished threads
/// the first one left.
#[test]
fn a_join_whose_outcome_panics_gives_the_handles_it_has_not_joined_back_to_the_list() {
    let list = leaked();
    list.keep([ended(1_u32), ended(2), ended(3)]);
    let before = detaches();
    let unwound = panic::catch_unwind(|| {
        list.join_finished(|_| panic::resume_unwind(Box::new("the outcome panicked")));
    });
    let payload = unwound.unwrap_err().downcast::<&str>().unwrap();
    assert_eq!(*payload, "the outcome panicked");
    assert_eq!(detaches() - before, 0);
    assert_eq!(list.held(), 2);
    let mut outcomes = Vec::new();
    list.join_finished(|outcome| outcomes.push(outcome.unwrap()));
    assert_eq!(outcomes, [2, 3]);
    assert_eq!(list.held(), 0);
}

/// Records its drop.
struct Dropped(Arc<AtomicBool>);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// `forget_payload` drops the value a thread returned and never drops the
/// payload of a panic that ended a thread.
#[test]
fn a_returned_value_is_dropped_and_a_panics_payload_is_forgotten() {
    let list = leaked();
    let (returned, unwound) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let value = Dropped(Arc::clone(&returned));
    let payload = Dropped(Arc::clone(&unwound));
    list.keep([ended(Some(value)), panicked(payload)]);
    list.join_finished(forget_payload);
    assert_eq!(list.held(), 0);
    assert!(returned.load(Ordering::SeqCst));
    assert!(!unwound.load(Ordering::SeqCst));
}
