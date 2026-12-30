//! `Workers` tests hand a set jobs that report their thread and wait for
//! the test, count the detaches of the calling thread, and read the
//! process's orphans by thread: a thread that still runs stays among them
//! under every interleaving of other tests' drops. A case that reads the
//! whole process, or starves it, runs alone in a child process.

use std::cell::{Cell, RefCell};
use std::fs;
use std::panic;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use super::{LIVE_ORPHANS, ORPHANS, Workers, lock};
use crate::child;
use crate::detaches::{detaches, process_detaches};
use crate::starts::{before_next_start, refuse_start_after, without_room_for_a_stack};
use crate::wait::{WAIT, eventually};

/// Bounds the run of a case's child process.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// Whether every worker of `set` reads idle.
fn idle(set: &Workers) -> bool {
    lock(&set.workers)
        .iter()
        .all(|worker| !worker.busy.load(Ordering::Acquire))
}

/// Whether the process's orphans hold the handle of `thread`.
fn orphaned(thread: ThreadId) -> bool {
    ORPHANS.holds(thread)
}

/// Hands `set` a job that reports its thread and returns at once.
fn answered(set: &Workers) -> ThreadId {
    let (sender, receiver) = mpsc::channel();
    set.run(move || sender.send(thread::current().id()).unwrap())
        .unwrap();
    receiver.recv_timeout(WAIT).unwrap()
}

/// Hands `set` a job that reports its thread and then waits, up to `WAIT`,
/// until the returned sender drops.
fn held(set: &Workers) -> (ThreadId, Sender<()>) {
    let (sender, receiver) = mpsc::channel();
    let (release, holds) = mpsc::channel::<()>();
    set.run(move || {
        sender.send(thread::current().id()).unwrap();
        let _ = holds.recv_timeout(WAIT);
    })
    .unwrap();
    (receiver.recv_timeout(WAIT).unwrap(), release)
}

/// A worker that has finished its job takes the next one: both jobs run on
/// one thread other than the caller's, under the set's name, the set holds
/// one worker, and the calling thread detaches nothing.
#[test]
fn an_idle_worker_takes_the_next_job() {
    let set = Workers::new("name lookup", 4);
    let before = detaches();
    let first = answered(&set);
    assert!(eventually(|| idle(&set)));
    let (sender, receiver) = mpsc::channel();
    set.run(move || {
        let name = fs::read_to_string("/proc/thread-self/comm").unwrap();
        sender.send((thread::current().id(), name)).unwrap();
    })
    .unwrap();
    let (second, name) = receiver.recv_timeout(WAIT).unwrap();
    assert_eq!(first, second);
    assert_ne!(first, thread::current().id());
    assert_eq!(name, "name lookup\n");
    assert_eq!(lock(&set.workers).len(), 1);
    drop(set);
    assert_eq!(detaches() - before, 0);
}

/// A worker whose thread is starting holds its place in the set. While
/// the one place of a set of cap 1 is taken by a start that is held, a
/// second job is refused with `WouldBlock`, and after the start the set
/// holds one worker.
#[test]
fn a_worker_that_is_starting_holds_its_place_in_the_set() {
    let set = Workers::new("name lookup", 1);
    thread::scope(|scope| {
        let (entered, enters) = mpsc::channel();
        let (release, held) = mpsc::channel::<()>();
        let first = scope.spawn(|| {
            before_next_start(move || {
                entered.send(()).unwrap();
                let _ = held.recv_timeout(WAIT);
            });
            answered(&set)
        });
        enters.recv_timeout(WAIT).unwrap();
        let refused = set.run(|| ());
        assert_eq!(refused.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        release.send(()).unwrap();
        first.join().unwrap();
    });
    assert_eq!(lock(&set.workers).len(), 1);
}

struct Dropped(Arc<Mutex<Vec<ThreadId>>>);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.lock().unwrap().push(thread::current().id());
    }
}

/// A set of cap 2 whose two workers are inside jobs refuses a third job
/// with `WouldBlock`: the job does not run, and the calling thread drops
/// what it captured, once. With one worker free again the set takes a
/// job, on that worker's thread. The calling thread detaches nothing.
#[test]
fn a_set_at_its_cap_refuses_a_job_and_serves_again_once_a_worker_is_free() {
    let set = Workers::new("credential refresh", 2);
    let before = detaches();
    let (first, release_first) = held(&set);
    let (second, _release_second) = held(&set);
    assert_ne!(first, second);
    let dropped = Arc::new(Mutex::new(Vec::new()));
    let captured = Dropped(Arc::clone(&dropped));
    let ran = Arc::new(AtomicBool::new(false));
    let runs = Arc::clone(&ran);
    let refused = set.run(move || {
        let _captured = captured;
        runs.store(true, Ordering::SeqCst);
    });
    assert_eq!(refused.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    assert_eq!(*dropped.lock().unwrap(), [thread::current().id()]);
    assert!(!ran.load(Ordering::SeqCst));
    assert_eq!(lock(&set.workers).len(), 2);
    drop(release_first);
    assert!(eventually(|| {
        lock(&set.workers)
            .iter()
            .any(|worker| !worker.busy.load(Ordering::Acquire))
    }));
    assert_eq!(answered(&set), first);
    assert_eq!(detaches() - before, 0);
}

/// A reserved worker stands idle and takes an offered job on its own
/// thread. `reserve` starts one thread, which runs no job, and the set
/// holds one worker that reads idle; a second reserve of a set of cap 1
/// is refused with `WouldBlock`. The offered job then runs on the
/// reserved worker's thread, under the set's name, and the offer starts
/// no thread: the act the case arms for the calling thread's next start
/// does not run, and the set still holds one worker. The calling thread
/// detaches nothing.
#[test]
fn a_reserved_worker_takes_an_offered_job_and_the_offer_starts_no_thread() {
    let set = Workers::new("name lookup", 1);
    let before = detaches();
    set.reserve().unwrap();
    let reserved = {
        let workers = lock(&set.workers);
        assert_eq!(workers.len(), 1);
        assert!(!workers[0].busy.load(Ordering::Acquire));
        workers[0].handle.thread().id()
    };
    let full = set.reserve();
    assert_eq!(full.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    let started = Rc::new(Cell::new(false));
    let starts = Rc::clone(&started);
    before_next_start(move || starts.set(true));
    let (sender, receiver) = mpsc::channel();
    set.offer(move || {
        let name = fs::read_to_string("/proc/thread-self/comm").unwrap();
        sender.send((thread::current().id(), name)).unwrap();
    })
    .unwrap();
    let (ran_on, name) = receiver.recv_timeout(WAIT).unwrap();
    assert!(!started.get(), "the offer started a thread");
    assert_eq!(ran_on, reserved);
    assert_ne!(ran_on, thread::current().id());
    assert_eq!(name, "name lookup\n");
    assert_eq!(lock(&set.workers).len(), 1);
    assert!(eventually(|| idle(&set)));
    drop(set);
    assert_eq!(detaches() - before, 0);
}

/// An offer to a set with no idle worker is refused with `WouldBlock` and
/// starts no thread, where `run` starts a worker: for an empty set, and
/// for a set of cap 2 whose one reserved worker is inside a job. The job
/// runs nowhere, the calling thread drops what it captured, once, the act
/// the case arms for the calling thread's next start does not run, and
/// the set holds the workers it held. With the worker free again the set
/// takes an offer, on that worker's thread. The calling thread detaches
/// nothing.
#[test]
fn an_offer_to_a_set_with_no_idle_worker_is_refused_and_starts_no_thread() {
    let set = Workers::new("credential refresh", 2);
    let before = detaches();
    let refused = |held: usize| {
        let started = Rc::new(Cell::new(false));
        let starts = Rc::clone(&started);
        before_next_start(move || starts.set(true));
        let dropped = Arc::new(Mutex::new(Vec::new()));
        let captured = Dropped(Arc::clone(&dropped));
        let ran = Arc::new(AtomicBool::new(false));
        let runs = Arc::clone(&ran);
        let refused = set.offer(move || {
            let _captured = captured;
            runs.store(true, Ordering::SeqCst);
        });
        assert_eq!(refused.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        assert!(!started.get(), "the offer started a thread");
        assert_eq!(*dropped.lock().unwrap(), [thread::current().id()]);
        assert!(!ran.load(Ordering::SeqCst));
        assert_eq!(lock(&set.workers).len(), held);
    };
    refused(0);
    set.reserve().unwrap();
    let (sender, receiver) = mpsc::channel();
    let (release, holds) = mpsc::channel::<()>();
    set.offer(move || {
        sender.send(thread::current().id()).unwrap();
        let _ = holds.recv_timeout(WAIT);
    })
    .unwrap();
    let worker = receiver.recv_timeout(WAIT).unwrap();
    refused(1);
    drop(release);
    assert!(eventually(|| idle(&set)));
    let (sender, receiver) = mpsc::channel();
    set.offer(move || sender.send(thread::current().id()).unwrap())
        .unwrap();
    assert_eq!(receiver.recv_timeout(WAIT).unwrap(), worker);
    assert_eq!(detaches() - before, 0);
}

/// A reserve whose worker's thread the operating system refuses returns
/// that error and leaves the set as it stood: empty, with the refused
/// worker's place free, so the next reserve of a set of cap 1 starts its
/// worker. A reserve that kept the place taken would refuse that call
/// with `WouldBlock`.
#[test]
fn a_reserve_whose_thread_cannot_start_leaves_its_place_in_the_set_free() {
    let set = Workers::new("name lookup", 1);
    refuse_start_after(0, || ());
    let refused = set.reserve();
    // `EAGAIN` on Linux.
    assert_eq!(refused.unwrap_err().raw_os_error(), Some(11));
    assert!(lock(&set.workers).is_empty());
    set.reserve().unwrap();
    assert_eq!(lock(&set.workers).len(), 1);
}

/// A panic in a job ends the job and not its worker: the unwind drops the
/// sender the job captured, and the next job runs on the same thread. The
/// panic is raised without the hook, so it prints no message.
#[test]
fn a_panic_in_a_job_leaves_its_worker_serving() {
    let set = Workers::new("name lookup", 1);
    let first = answered(&set);
    assert!(eventually(|| idle(&set)));
    let (sender, receiver) = mpsc::channel::<()>();
    set.run(move || {
        let _captured = sender;
        panic::resume_unwind(Box::new("the job ends in a panic"));
    })
    .unwrap();
    assert_eq!(
        receiver.recv_timeout(WAIT),
        Err(RecvTimeoutError::Disconnected)
    );
    assert!(eventually(|| idle(&set)));
    assert_eq!(answered(&set), first);
}

/// Sets its flag 50 ms into its thread's exit.
struct SlowExit(Arc<AtomicBool>);

impl Drop for SlowExit {
    fn drop(&mut self) {
        thread::sleep(Duration::from_millis(50));
        self.0.store(true, Ordering::SeqCst);
    }
}

thread_local! {
    static EXIT: RefCell<Option<SlowExit>> = const { RefCell::new(None) };
}

/// The owner's drop closes an idle worker's channel and joins the worker:
/// when the drop returns, the worker's thread has run its thread-local
/// destructor, which takes 50 ms of the thread's exit. The calling thread
/// detaches nothing, and the worker is no orphan.
#[test]
fn the_owners_drop_joins_an_idle_worker() {
    let set = Workers::new("name lookup", 4);
    let exited = Arc::new(AtomicBool::new(false));
    let exits = Arc::clone(&exited);
    let (sender, receiver) = mpsc::channel();
    set.run(move || {
        EXIT.with(|exit| *exit.borrow_mut() = Some(SlowExit(exits)));
        sender.send(thread::current().id()).unwrap();
    })
    .unwrap();
    let worker = receiver.recv_timeout(WAIT).unwrap();
    assert!(eventually(|| idle(&set)));
    let before = detaches();
    drop(set);
    assert!(exited.load(Ordering::SeqCst));
    assert_eq!(detaches() - before, 0);
    assert!(!orphaned(worker));
}

/// The owner's drop does not wait for a worker that is inside a job: it
/// returns while the job, which holds for up to `WAIT`, still runs, the
/// calling thread detaches nothing, and the worker's handle is among the
/// orphans. The drop of another set meanwhile does not wait for the
/// orphan either and leaves it in the list. Once the job has ended, the
/// drop of a later set joins the orphan.
#[test]
fn the_owners_drop_leaves_a_busy_worker_to_the_orphans_and_a_later_drop_joins_it() {
    let set = Workers::new("credential refresh", 2);
    let idle_worker = answered(&set);
    assert!(eventually(|| idle(&set)));
    let (busy_worker, release) = held(&set);
    assert_eq!(busy_worker, idle_worker);
    let (second, release_second) = held(&set);
    let before = detaches();
    let start = Instant::now();
    drop(set);
    assert!(start.elapsed() < WAIT / 2, "{:?}", start.elapsed());
    assert_eq!(detaches() - before, 0);
    assert!(orphaned(busy_worker));
    assert!(orphaned(second));
    let start = Instant::now();
    drop(Workers::new("meanwhile", 1));
    assert!(start.elapsed() < WAIT / 2, "{:?}", start.elapsed());
    assert!(orphaned(busy_worker));
    assert!(orphaned(second));
    drop((release, release_second));
    let ended = |thread: ThreadId| !ORPHANS.holds_unfinished(thread);
    assert!(eventually(|| ended(busy_worker) && ended(second)));
    drop(Workers::new("later", 1));
    assert!(!orphaned(busy_worker));
    assert!(!orphaned(second));
    assert_eq!(detaches() - before, 0);
}

struct PanicsAsItDrops;

impl Drop for PanicsAsItDrops {
    fn drop(&mut self) {
        panic::resume_unwind(Box::new("the payload ends in a panic"));
    }
}

/// A job's panic whose payload panics as it drops ends the worker's
/// thread. The next call moves that worker's handle to the orphans and
/// starts another worker: the job runs on a new thread, the set holds one
/// worker, and the calling thread detaches nothing.
#[test]
fn a_worker_whose_thread_has_ended_leaves_the_set_for_the_orphans() {
    let set = Workers::new("name lookup", 1);
    let before = detaches();
    let first = answered(&set);
    assert!(eventually(|| idle(&set)));
    set.run(|| panic::resume_unwind(Box::new(PanicsAsItDrops)))
        .unwrap();
    assert!(eventually(|| {
        lock(&set.workers)
            .iter()
            .all(|worker| worker.handle.is_finished())
    }));
    let second = answered(&set);
    assert_ne!(first, second);
    assert_eq!(lock(&set.workers).len(), 1);
    assert_eq!(detaches() - before, 0);
}

/// The owner's drop joins its own worker whose thread has ended: the
/// worker reads busy, so its handle goes to the orphans, and the drop
/// joins the finished orphans after that. The case runs in a child
/// process, where no other drop takes the orphan first.
#[test]
fn the_owners_drop_joins_its_worker_whose_thread_has_ended() {
    let name = "workers::tests::the_owners_drop_joins_its_worker_whose_thread_has_ended";
    if !child::enters(name, CHILD_DEADLINE) {
        return;
    }
    let set = Workers::new("name lookup", 1);
    let before = detaches();
    let worker = answered(&set);
    assert!(eventually(|| idle(&set)));
    set.run(|| panic::resume_unwind(Box::new(PanicsAsItDrops)))
        .unwrap();
    assert!(eventually(|| {
        lock(&set.workers)
            .iter()
            .all(|worker| worker.handle.is_finished())
    }));
    drop(set);
    assert_eq!(ORPHANS.held(), 0);
    assert!(!orphaned(worker));
    assert_eq!(detaches() - before, 0);
}

/// Panics as it drops, with a payload that panics as it drops.
struct PanicsTwice;

impl Drop for PanicsTwice {
    fn drop(&mut self) {
        panic::resume_unwind(Box::new(PanicsAsItDrops));
    }
}

/// Hands `set` a job that reports its thread and ends in a panic whose
/// payload is a `PanicsTwice`. The worker's thread ends as it drops that
/// payload, with a payload that panics as the thread that joins it drops
/// it.
fn dying(set: &Workers) -> ThreadId {
    let (sender, receiver) = mpsc::channel();
    set.run(move || {
        sender.send(thread::current().id()).unwrap();
        panic::resume_unwind(Box::new(PanicsTwice));
    })
    .unwrap();
    receiver.recv_timeout(WAIT).unwrap()
}

/// Whether `thread`, of a worker of `set` or of an orphan, has finished. A
/// call that finds a worker's thread ended moves its handle from the set
/// to the orphans.
fn finished(set: &Workers, thread: ThreadId) -> bool {
    let in_the_set = lock(&set.workers)
        .iter()
        .any(|worker| worker.handle.thread().id() == thread && worker.handle.is_finished());
    in_the_set || (ORPHANS.holds(thread) && !ORPHANS.holds_unfinished(thread))
}

/// A payload that panics as it drops reaches no thread that joins. Two
/// workers of a set end with such payloads while a third is inside a job.
/// The next call is served, by a new worker, and the owner's drop returns
/// without a panic: it joins both ended workers, leaves the busy one to
/// the orphans, and the calling thread detaches nothing. A join that
/// dropped the first payload would unwind out of the drop and drop the
/// second worker's handle. The case runs in a child process, where no
/// other drop joins the ended workers first.
#[test]
fn a_payload_that_panics_as_it_drops_unwinds_through_no_join() {
    let name = "workers::tests::a_payload_that_panics_as_it_drops_unwinds_through_no_join";
    if !child::enters(name, CHILD_DEADLINE) {
        return;
    }
    let set = Workers::new("name lookup", 4);
    let before = detaches();
    let (busy, _release) = held(&set);
    let ended = [dying(&set), dying(&set)];
    assert!(eventually(
        || finished(&set, ended[0]) && finished(&set, ended[1])
    ));
    let served = panic::catch_unwind(panic::AssertUnwindSafe(|| answered(&set)));
    let served = served.expect("the call let a payload's panic out");
    assert!(![busy, ended[0], ended[1]].contains(&served));
    assert_eq!(lock(&set.workers).len(), 2);
    assert!(eventually(|| {
        let workers = lock(&set.workers);
        let busy = workers
            .iter()
            .filter(|worker| worker.busy.load(Ordering::Acquire));
        busy.count() == 1
    }));
    let dropped = panic::catch_unwind(panic::AssertUnwindSafe(|| drop(set)));
    assert!(dropped.is_ok(), "the drop let a payload's panic out");
    assert_eq!(detaches() - before, 0);
    assert!(!orphaned(ended[0]) && !orphaned(ended[1]));
    assert!(orphaned(busy));
}

/// Drops a set of cap 4 with `count` workers inside jobs that hold until
/// the returned senders drop.
fn orphans(count: usize) -> Vec<Sender<()>> {
    let set = Workers::new("name lookup", 4);
    (0..count).map(|_| held(&set).1).collect()
}

/// The orphans that are still in their jobs.
fn live_orphans() -> usize {
    ORPHANS.unfinished()
}

/// No set starts a worker while `LIVE_ORPHANS` orphans are in their jobs.
/// With one fewer a new set still starts a worker, which its drop joins
/// once it reads idle. At the cap a set that needs a new worker refuses
/// its job with `WouldBlock` and drops it unrun, while a set with an idle
/// worker serves. Once the orphans' jobs have ended, the refused set
/// starts its worker although no orphan has been joined yet, and the
/// making of a set then joins them all. The case runs in a child process,
/// which holds no other orphan.
#[test]
fn no_set_starts_a_worker_while_the_orphans_in_their_jobs_are_at_their_cap() {
    let name =
        "workers::tests::no_set_starts_a_worker_while_the_orphans_in_their_jobs_are_at_their_cap";
    if !child::enters(name, CHILD_DEADLINE) {
        return;
    }
    let standing = Workers::new("credential refresh", 2);
    let first = answered(&standing);
    assert!(eventually(|| idle(&standing)));
    let mut releases = Vec::new();
    while live_orphans() + 4 < LIVE_ORPHANS {
        releases.extend(orphans(4));
    }
    releases.extend(orphans(LIVE_ORPHANS - 1 - live_orphans()));
    assert_eq!(live_orphans(), LIVE_ORPHANS - 1);
    let below = Workers::new("below the cap", 1);
    assert_ne!(answered(&below), first);
    assert!(eventually(|| idle(&below)));
    drop(below);
    releases.extend(orphans(1));
    assert_eq!(live_orphans(), LIVE_ORPHANS);
    let waiting = Workers::new("name lookup", 4);
    let ran = Arc::new(AtomicBool::new(false));
    let runs = Arc::clone(&ran);
    let refused = waiting.run(move || runs.store(true, Ordering::SeqCst));
    assert_eq!(refused.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    assert!(lock(&waiting.workers).is_empty());
    assert_eq!(answered(&standing), first);
    drop(releases);
    assert!(eventually(|| live_orphans() == 0));
    assert_eq!(ORPHANS.held(), LIVE_ORPHANS);
    assert_ne!(answered(&waiting), first);
    assert!(!ran.load(Ordering::SeqCst));
    let _later = Workers::new("later", 1);
    assert_eq!(ORPHANS.held(), 0);
}

/// Sixteen orphans in their jobs are the process's bound.
#[test]
fn a_process_keeps_sixteen_orphans_in_their_jobs() {
    assert_eq!(LIVE_ORPHANS, 16);
}

/// No thread of the process detaches a thread, whichever thread calls,
/// drops or joins. Jobs are answered, one is refused at the cap, one ends
/// in a panic and one ends its worker's thread; another thread drops the
/// owner while one worker is idle and two are inside jobs, and a third
/// makes the set that joins those two once their jobs have ended. The
/// case runs alone in a child process, so the process's count is of
/// these threads only.
#[test]
fn no_thread_of_the_process_detaches_a_worker() {
    let name = "workers::tests::no_thread_of_the_process_detaches_a_worker";
    if !child::enters(name, CHILD_DEADLINE) {
        return;
    }
    let before = process_detaches();
    let set = Workers::new("name lookup", 3);
    let first = answered(&set);
    assert!(eventually(|| idle(&set)));
    assert_eq!(answered(&set), first);
    assert!(eventually(|| idle(&set)));
    set.run(|| panic::resume_unwind(Box::new("the job ends in a panic")))
        .unwrap();
    assert!(eventually(|| idle(&set)));
    set.run(|| panic::resume_unwind(Box::new(PanicsAsItDrops)))
        .unwrap();
    assert!(eventually(|| {
        lock(&set.workers)
            .iter()
            .all(|worker| worker.handle.is_finished())
    }));
    let (inside, release) = held(&set);
    let (_, release_second) = held(&set);
    let (_, release_third) = held(&set);
    assert_eq!(
        set.run(|| ()).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    drop(release_third);
    assert!(eventually(|| set.busy() == 2));
    thread::spawn(move || drop(set)).join().unwrap();
    assert!(orphaned(inside));
    drop((release, release_second));
    let joined = thread::spawn(|| eventually(|| Workers::orphans_left() == 0));
    assert!(joined.join().unwrap());
    assert_eq!(process_detaches() - before, 0);
}

/// A worker whose job ends between the drop's read of its flag and the
/// drop's handing over of its handle is an orphan: no thread detaches it,
/// and a later drop joins it. The case holds the orphans' list, so the
/// drop, on another thread, reads the worker busy, closes its channel and
/// waits for the list. The job then ends and the worker reads idle, and
/// only then does the case let go of the list. A second sender keeps the
/// worker's thread in its loop until the drop has returned, so the handle
/// is still in the list then. A drop that read the flag only after the
/// job had ended joins the worker instead and does not return; the case
/// lets it and tries again with a longer pause before the job's end. The
/// case runs alone in a child process, which holds no other orphan.
#[test]
fn a_worker_that_turns_idle_as_the_drop_hands_it_over_is_an_orphan_a_later_drop_joins() {
    let name = "workers::tests::a_worker_that_turns_idle_as_the_drop_hands_it_over_is_an_orphan_a_later_drop_joins";
    if !child::enters(name, CHILD_DEADLINE) {
        return;
    }
    let before = process_detaches();
    let mut pause = Duration::from_millis(50);
    let worker = loop {
        let set = Workers::new("name lookup", 1);
        let (worker, release) = held(&set);
        let (busy, open) = {
            let workers = lock(&set.workers);
            (Arc::clone(&workers[0].busy), workers[0].jobs.clone())
        };
        let list = ORPHANS.hold();
        let (done, ends) = mpsc::channel();
        let dropper = thread::spawn(move || {
            drop(set);
            let _ = done.send(());
        });
        thread::sleep(pause);
        drop(release);
        assert!(eventually(|| !busy.load(Ordering::Acquire)));
        drop(list);
        let handed_over = ends.recv_timeout(Duration::from_secs(1)).is_ok();
        let listed = orphaned(worker);
        drop(open);
        dropper.join().unwrap();
        if handed_over {
            assert!(listed);
            break worker;
        }
        assert!(pause < WAIT, "the drop never read the worker busy");
        pause *= 4;
    };
    assert!(eventually(|| Workers::orphans_left() == 0));
    assert!(!orphaned(worker));
    assert_eq!(process_detaches() - before, 0);
}

/// With no room for a thread's stack the operating system refuses the
/// worker's thread. `run` returns that error with the set empty, the job
/// never runs, and what it captured is dropped once, by the calling
/// thread. With room again the set takes a job.
#[test]
fn a_worker_that_cannot_start_drops_the_job_once_on_the_caller() {
    let name = "workers::tests::a_worker_that_cannot_start_drops_the_job_once_on_the_caller";
    if !child::enters(name, CHILD_DEADLINE) {
        return;
    }
    let set = Workers::new("name lookup", 4);
    let dropped = Arc::new(Mutex::new(Vec::new()));
    let captured = Dropped(Arc::clone(&dropped));
    let ran = Arc::new(AtomicBool::new(false));
    let runs = Arc::clone(&ran);
    let before = detaches();
    let refused = without_room_for_a_stack(|| {
        set.run(move || {
            let _captured = captured;
            runs.store(true, Ordering::SeqCst);
        })
    });
    // `EAGAIN` on Linux.
    assert_eq!(refused.unwrap_err().raw_os_error(), Some(11));
    assert_eq!(*dropped.lock().unwrap(), [thread::current().id()]);
    assert!(!ran.load(Ordering::SeqCst));
    assert!(lock(&set.workers).is_empty());
    assert_ne!(answered(&set), thread::current().id());
    assert_eq!(detaches() - before, 0);
}
