//! Each case starts its [`Threads`] on the calling thread's last permitted CPUs.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use crate::net::auth::{BodyKeys, KeyRing};
use crate::net::auth_tests::{KEY, OTHER_KEY};
use crate::net::packet::{PacketLease, PacketPool, test_pool};
use crate::storage::{CpuSet, Crc32c, NicHold};

use super::checker::Checker;
use super::checker_tests::{body, job, keyed, packet, sealed, within};
use super::checkers::{BodyCheckers, Checkers};
use super::job::{Job, Verdict, pass};
use super::runtime::Std;
use super::threads::Threads;
use super::worker::{Empty, Source};

fn last(count: usize) -> Vec<usize> {
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    let cpus: Vec<usize> = permitted.cpus().collect();
    cpus[cpus.len().saturating_sub(count)..].to_vec()
}

fn set_on(threads: &Threads, ring: &KeyRing) -> BodyCheckers<'static, u32> {
    Checkers::start_on(4, threads, ring).expect("the set takes the threads")
}

/// Pushes one frame that `sender` sealed over a body of `len` bytes, unpublished. The lease keeps the frame's packet.
fn pushed<'p>(
    set: &mut BodyCheckers<'static, u32>,
    pool: &'p PacketPool<'static>,
    sender: &KeyRing,
    (place, len): (u32, usize),
) -> PacketLease<'p> {
    let (lease, hold) = packet(pool, &sealed(sender, 1, &body(len)));
    let frame = job(place, 1, &lease, &hold);
    assert!(set.push(hold, frame).is_ok(), "place {place}");
    lease
}

fn taken(set: &mut BodyCheckers<'static, u32>) -> Verdict<u32> {
    let mut verdict = None;
    within("a verdict", || {
        verdict = set.take();
        verdict.is_some()
    });
    verdict.expect("a verdict")
}

fn checked(
    set: &mut BodyCheckers<'static, u32>,
    pool: &PacketPool<'static>,
    sender: &KeyRing,
    frame: (u32, usize),
) -> Verdict<u32> {
    let _lease = pushed(set, pool, sender, frame);
    set.publish();
    taken(set)
}

fn crc(len: usize) -> u32 {
    Crc32c::detect().checksum(&body(len))
}

/// Each set's frames pass under its own key and a frame of the other set's key fails there, on one thread and on two, with both sets' jobs out at once. A thread that ran every worker under the keys of the first it took would pass the second set's foreign frame and fail its own. On two threads a set's two frames of a round go to its two checkers, since the first owes the larger body.
#[test]
fn two_sets_on_the_same_threads_each_check_their_frames_under_their_own_keys() {
    let (first, second) = (keyed(&KEY, 1), keyed(&OTHER_KEY, 1));
    let pool = test_pool(8, 1).unwrap();
    for count in [1, 2] {
        let threads = Threads::start(&last(count)).expect("the threads start");
        let mut sets = [set_on(&threads, &first), set_on(&threads, &second)];
        let mut answers = Vec::new();
        for round in 0..3u32 {
            let mut leases = Vec::new();
            for (at, own, other) in [(0, &first, &second), (1, &second, &first)] {
                let place = round * 4 + at as u32 * 2;
                leases.push(pushed(&mut sets[at], &pool, own, (place, 8192)));
                leases.push(pushed(&mut sets[at], &pool, other, (place + 1, 100)));
                sets[at].publish();
            }
            for set in &mut sets {
                let both = [taken(set), taken(set)];
                answers
                    .extend(both.map(|verdict| (verdict.place, verdict.passed, verdict.checksum)));
            }
        }
        answers.sort_unstable();
        let expected: Vec<_> = (0..12u32)
            .map(|place| match place % 2 {
                0 => (place, true, crc(8192)),
                _ => (place, false, crc(100)),
            })
            .collect();
        assert_eq!(answers, expected, "{} threads", threads.len());
        let [first_set, second_set] = sets;
        assert!(first_set.end().is_empty() && second_set.end().is_empty());
        drop(threads);
        assert_eq!(pool.report().free, 8);
    }
}

/// The second set takes its place while the thread already runs the first, and the first set's end returns its job out and leaves the second set's checks running. A thread that looked at its channel at its start alone would give the second set no verdict, and one that ended at its first ended worker would give it none behind the first set's end.
#[test]
fn a_set_takes_its_place_beside_a_running_one_and_its_end_leaves_the_other_s_checks_running() {
    let (first, second) = (keyed(&KEY, 1), keyed(&OTHER_KEY, 1));
    let pool = test_pool(8, 1).unwrap();
    let threads = Threads::start(&last(1)).expect("the thread starts");
    let mut ending = set_on(&threads, &first);
    assert!(checked(&mut ending, &pool, &first, (0, 2048)).passed);
    let mut staying = set_on(&threads, &second);
    assert!(checked(&mut staying, &pool, &second, (1, 2048)).passed);
    assert!(checked(&mut ending, &pool, &first, (2, 100)).passed);
    let lease = pushed(&mut ending, &pool, &first, (3, 4096));
    let rest: Vec<_> = ending.end().iter().map(|v| (v.place, v.passed)).collect();
    assert_eq!(rest, [(3, true)]);
    for place in 4..8 {
        let verdict = checked(&mut staying, &pool, &second, (place, 8192));
        assert_eq!(
            (verdict.place, verdict.passed, verdict.checksum),
            (place, true, crc(8192))
        );
    }
    assert!(!staying.failed());
    assert!(staying.end().is_empty());
    drop((lease, threads));
    assert_eq!(pool.report().free, 8);
}

/// The job is pushed and not published, so the thread never sees it. Behind the drop of the threads the set reads failed, its take panics for the job out, and its drop returns with the packet's hold. A drop of the threads that kept the workers would leave the set's `failed` unset and its drop waiting.
#[test]
fn the_threads_drop_ahead_of_a_set_fails_the_set_and_the_set_s_drop_returns() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    let threads = Threads::start(&last(2)).expect("the threads start");
    let mut set = set_on(&threads, &ring);
    assert!(checked(&mut set, &pool, &ring, (0, 100)).passed);
    let lease = pushed(&mut set, &pool, &ring, (1, 100));
    drop(threads);
    within("the workers' end", || set.failed());
    let taken = catch_unwind(AssertUnwindSafe(|| set.take().map(|verdict| verdict.place)));
    let payload = taken.expect_err("a take with a job out behind the thread's end");
    assert_eq!(
        payload.downcast_ref(),
        Some(&"the body-check thread ended with a job out")
    );
    assert_eq!(set.out(), 1);
    drop(set);
    drop(lease);
    assert_eq!(pool.report().free, 4);
}

/// The planted pass panics on the one thread that also runs a set's worker. That set reads failed though its own pass never panicked, and the drop of the threads resumes the planted panic. A thread that caught the panic and went on would leave the set unfailed, and a drop that swallowed it would return.
#[test]
fn a_pass_that_panics_fails_every_set_on_its_thread_and_the_threads_drop_resumes_it() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    let threads = Threads::start(&last(1)).expect("the thread starts");
    let mut beside = set_on(&threads, &ring);
    assert!(checked(&mut beside, &pool, &ring, (0, 100)).passed);
    let planted = |_: &BodyKeys, _: &Job<u32>| -> Verdict<u32> { panic!("planted in the pass") };
    let (mut panicking, worker) =
        Checker::<NicHold<'static>, u32, Std>::threaded(4, &ring).expect("four slots");
    threads
        .seat(0, worker, planted, Empty)
        .expect("the thread runs");
    let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(100)));
    let frame = job(1, 1, &lease, &hold);
    assert!(panicking.push(hold, frame).is_ok());
    panicking.publish();
    within("the thread's end", || beside.failed() && panicking.failed());
    assert!(beside.end().is_empty());
    let resumed = catch_unwind(AssertUnwindSafe(|| drop(threads)));
    let payload = resumed.expect_err("the drop of threads whose pass panicked");
    assert_eq!(payload.downcast_ref(), Some(&"planted in the pass"));
    drop(panicking);
    drop(lease);
    assert_eq!(pool.report().free, 4);
}

/// Each set pushes one frame, which stands at the checker its ties start on: the first set's at checker 0, the next at the following one, wrapping. Sets that all started at checker 0 would each owe the frame there, and every owner's lone fragment would wait on one thread.
#[test]
fn the_sets_of_one_threads_start_their_ties_on_its_threads_in_turn() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    let threads = Threads::start(&last(2)).expect("the threads start");
    let mut owed = Vec::new();
    for place in 0..3 {
        let mut set = set_on(&threads, &ring);
        let lease = pushed(&mut set, &pool, &ring, (place, 100));
        owed.push(set.owes().position(|bytes| bytes == 100));
        assert_eq!(set.end().len(), 1);
        drop(lease);
    }
    let turns: Vec<_> = (0..3).map(|set| Some(set % threads.len())).collect();
    assert_eq!(owed, turns);
}

struct Units(Arc<AtomicU32>);

/// The thread that holds the source is its one writer.
impl Source for Units {
    fn take_one(&mut self, _: &BodyKeys) -> bool {
        let left = self.0.load(Ordering::Acquire);
        if left > 0 {
            self.0.store(left - 1, Ordering::Release);
        }
        left > 0
    }
}

/// Each set gives its worker a source of five units, and the one thread takes all ten with no job pushed. A thread that ran a set's jobs and left its source out would take none.
#[test]
fn a_thread_takes_the_units_of_each_set_s_source_where_no_job_waits() {
    let ring = keyed(&KEY, 1);
    let threads = Threads::start(&last(1)).expect("the thread starts");
    let lefts = [5, 5].map(|units| Arc::new(AtomicU32::new(units)));
    let sets = lefts.clone().map(|left| -> BodyCheckers<'static, u32> {
        Checkers::start_on_with(4, &threads, &ring, vec![Units(left)]).expect("the set starts")
    });
    within("ten units", || {
        lefts.iter().all(|left| left.load(Ordering::Acquire) == 0)
    });
    assert!(sets.into_iter().all(|set| set.end().is_empty()));
}

/// Opens the gates at its drop, so a case that fails beside a held pass lets the thread end its workers and the checkers' drops return.
struct Opened([Arc<AtomicU32>; 2]);

impl Drop for Opened {
    fn drop(&mut self) {
        for gate in &self.0 {
            gate.store(1, Ordering::Release);
        }
    }
}

/// Two workers on one thread, with the first's passes of places 0 and 1 held at gates, so the jobs each worker holds at each of its turns are fixed. The second worker's pass of its place 0 comes first: it shows both workers on the thread, the first ahead of the second, before a gate holds the thread. The first worker's five jobs then wait while the second checks its two; the first checks four in one turn, two batches, and its fifth waits behind the job the second took in the meantime. A turn of one batch would check the second worker's last job behind place 2, and a turn of every job seen would check it last.
#[test]
fn a_worker_s_turn_checks_two_batches_of_the_jobs_it_had_seen_and_then_the_next_worker_has_its_turn()
 {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(16, 1).unwrap();
    let threads = Threads::start(&last(1)).expect("the thread starts");
    let order = Arc::new(Mutex::new(Vec::new()));
    let gates = [0, 1].map(|_| Arc::new(AtomicU32::new(0)));
    let recorded = |mark: u32, gates: Option<[Arc<AtomicU32>; 2]>| {
        let seen = Arc::clone(&order);
        move |keys: &BodyKeys, job: &Job<u32>| {
            seen.lock().expect("the order").push(mark + job.place);
            let gate = gates
                .as_ref()
                .and_then(|gates| gates.get(job.place as usize));
            while gate.is_some_and(|gate| gate.load(Ordering::Acquire) == 0) {
                std::hint::spin_loop();
            }
            // SAFETY: each checker keeps its job's hold until this case takes the verdict.
            unsafe { pass(keys, job) }
        }
    };
    let seat = |mark: u32, gates: Option<[Arc<AtomicU32>; 2]>| {
        let (checker, worker) =
            Checker::<NicHold<'static>, u32, Std>::threaded(8, &ring).expect("eight slots");
        threads
            .seat(0, worker, recorded(mark, gates), Empty)
            .expect("the thread runs");
        checker
    };
    let (mut first, mut second) = (seat(0, Some(gates.clone())), seat(100, None));
    let _opened = Opened(gates.clone());
    let mut leases = Vec::new();
    let mut push = |checker: &mut Checker<NicHold<'static>, u32, Std>,
                    places: std::ops::Range<u32>| {
        for place in places {
            let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(100)));
            let frame = job(place, 1, &lease, &hold);
            assert!(checker.push(hold, frame).is_ok(), "place {place}");
            leases.push(lease);
        }
        checker.publish();
    };
    let passes = |count: usize| order.lock().expect("the order").len() == count;
    push(&mut second, 0..1);
    within("the second worker's first pass", || passes(1));
    push(&mut first, 0..1);
    within("the pass of place 0", || passes(2));
    push(&mut first, 1..6);
    push(&mut second, 1..3);
    gates[0].store(1, Ordering::Release);
    within("the pass of place 1", || passes(5));
    push(&mut second, 3..4);
    gates[1].store(1, Ordering::Release);
    within("every pass", || passes(10));
    assert_eq!(
        *order.lock().expect("the order"),
        [100, 0, 101, 102, 1, 2, 3, 4, 103, 5]
    );
    assert_eq!((first.end().len(), second.end().len()), (6, 4));
    drop((leases, threads));
    assert_eq!(pool.report().free, 16);
}

/// A set over no thread holds one inline checker, which passes inside `take`.
#[test]
fn a_set_on_no_thread_checks_on_the_calling_thread() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    let threads = Threads::start(&[]).expect("no thread starts");
    assert_eq!((threads.len(), threads.is_empty()), (0, true));
    let mut set = set_on(&threads, &ring);
    let verdict = checked(&mut set, &pool, &ring, (5, 4096));
    assert_eq!(
        (
            verdict.place,
            verdict.passed,
            verdict.checksum,
            set.threads()
        ),
        (5, true, crc(4096), 0)
    );
}
