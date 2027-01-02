//! Loom model of the status cell: one thread publishes and takes, as the publisher's does, beside one that takes, as
//! the agent's caller does. Both run the shipped [`StatusCell::publish`] and [`StatusCell::take`], whose locks, flags
//! and superseded incarnation are Loom's here, so a load can read an older store where nothing orders it behind the
//! last.
//!
//! The reference is [`OneLock`]: in each execution the calls gave, and left, what a cell of one lock gives and leaves
//! for one order of them that keeps each thread's own.
//!
//! Bounds: loom 0.7.2 with a preemption bound of 3, two threads, and the programs named below, of at most three calls
//! of the publisher and two takes beside them, behind at most two publications. The cell's other words and the inbox
//! stand outside the programs.
//!
//! Run with `RUSTFLAGS="--cfg loom" CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_LTO=false cargo test -p kestrike --lib --release link_model`.

use std::cell::Cell;
use std::sync::atomic::Ordering;

use loom::sync::atomic::AtomicBool;
use loom::thread;

use super::tests::{Call, Gave, OneLock, TAKE, made, starting_and_final};
use super::{Status, StatusCell};
use crate::failover::report::Phase;
use crate::net::ownership::{ActivatedEpoch, ShardGeneration};

// `unit_test!` routes this module's tests to the library's test target, the one that the Loom lane builds.
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

thread_local! {
    /// The ordering that each access of a [`Flag`] which asks it gets relaxed. Loom runs a model's threads on the
    /// test's own.
    static RELAXED: Cell<Option<Ordering>> = const { Cell::new(None) };
}

/// The flag of a slot, and of the inbox.
#[derive(Debug, Default)]
pub(super) struct Flag(AtomicBool);

impl Flag {
    pub(super) fn new(value: bool) -> Self {
        Self(AtomicBool::new(value))
    }

    pub(super) fn load(&self, order: Ordering) -> bool {
        self.0.load(asked(order))
    }

    pub(super) fn store(&self, value: bool, order: Ordering) {
        self.0.store(value, asked(order));
    }
}

fn asked(order: Ordering) -> Ordering {
    match RELAXED.get() == Some(order) {
        true => Ordering::Relaxed,
        false => order,
    }
}

/// Whether `lock` gives what `one` and `other` gave, for one order that keeps each one's own, and then `left`.
fn ordered(lock: OneLock, one: &[Gave], other: &[Gave], left: &[Status]) -> bool {
    let behind = |calls: &[Gave], rest: &dyn Fn(OneLock, &[Gave]) -> bool| {
        calls.split_first().is_some_and(|(call, later)| {
            let mut lock = lock;
            lock.gave(call) && rest(lock, later)
        })
    };
    if one.is_empty() && other.is_empty() {
        return lock.gives([], left);
    }
    behind(one, &|lock, later| ordered(lock, later, other, left))
        || behind(other, &|lock, later| ordered(lock, one, later, left))
}

/// The stack of each model thread, in bytes. Loom's own default is too small for frames that hold several statuses.
const STACK: usize = 1 << 20;

/// Starts `run` on a thread of [`STACK`] bytes.
fn started<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> thread::JoinHandle<T> {
    let thread = thread::Builder::new().stack_size(STACK);
    thread.spawn(run).expect("Loom starts each thread")
}

/// What the two threads run in each execution of [`explored`].
struct Program {
    before: Vec<Status>,
    calls: Vec<Call>,
    takes: usize,
}

impl Program {
    /// Runs the program once, holds it to [`OneLock`] and returns what the publisher's calls gave, what the takes
    /// gave, and what further takes find behind both.
    fn run(&self) -> [Vec<Gave>; 3] {
        let (cell, mut lock) = (StatusCell::default(), OneLock::default());
        for &status in &self.before {
            assert!(cell.publish(status), "a publication beside no call");
            lock.publish(status);
        }
        let (publisher, calls) = (cell.clone(), self.calls.clone());
        let other = started(move || -> Vec<Gave> {
            calls.iter().map(|&call| made(&publisher, call)).collect()
        });
        let taken: Vec<Gave> = (0..self.takes).map(|_| made(&cell, TAKE)).collect();
        let published = other.join().unwrap();
        let left: Vec<Status> = std::iter::from_fn(|| cell.take()).collect();
        assert!(
            ordered(lock, &published, &taken, &left) && !cell.waiting(),
            "no order of the calls gives {published:?} beside {taken:?}, and leaves {}",
            left.len()
        );
        let left = left.into_iter().map(|status| Gave::Took(Some(status)));
        [published, taken, left.collect()]
    }
}

/// Runs `calls` beside `takes` takes behind the publications `before`, in every execution of the bounds, holds each to
/// [`OneLock`], and hands `judge` what [`Program::run`] returns.
fn explored(
    before: &[Status],
    calls: &[Call],
    takes: usize,
    judge: impl Fn([Vec<Gave>; 3]) + Send + Sync + 'static,
) {
    let program = std::sync::Arc::new(Program {
        before: before.to_vec(),
        calls: calls.to_vec(),
        takes,
    });
    let mut builder = loom::model::Builder::new();
    builder.preemption_bound = Some(3);
    builder.check(move || {
        let program = program.clone();
        judge(started(move || program.run()).join().unwrap());
    });
}

/// Both slots wait. The publisher's successor supersedes the final status while a take can hold the second slot, and
/// is taken back.
fn retracted_beside_a_take() {
    let [starting, last] = starting_and_final(7);
    let [successor, _] = starting_and_final(8);
    explored(&[starting, last], &[Some(successor), TAKE], 1, |_| {});
}

#[test]
fn a_take_beside_a_retracted_successor_gives_no_superseded_final_status() {
    retracted_beside_a_take();
}

/// The clear of the first slot's flag carries the superseded incarnation to a take that skips that slot's lock. With
/// the clear relaxed, a take reads it and an older incarnation, and gives the superseded final status.
#[test]
#[should_panic(expected = "no order of the calls gives")]
fn negative_control_a_relaxed_clear_lets_a_take_give_a_superseded_final_status() {
    RELAXED.set(Some(Ordering::Release));
    retracted_beside_a_take();
}

/// The same with the take's load of the flag relaxed.
#[test]
#[should_panic(expected = "no order of the calls gives")]
fn negative_control_a_relaxed_look_lets_a_take_give_a_superseded_final_status() {
    RELAXED.set(Some(Ordering::Acquire));
    retracted_beside_a_take();
}

/// An incarnation's status and its final status, a successor with its own final status, a successor taken back ahead
/// of a late final status, a final status behind a later incarnation's status, and a status behind its own final
/// status, which differs from the one that waits, each beside two takes.
#[test]
fn two_takes_beside_a_publisher_give_what_one_lock_gives() {
    let [starting, last] = starting_and_final(7);
    let [successor, later] = starting_and_final(8);
    let again = Status { io: 1, ..starting };
    let programs: [(&[Status], &[Call]); 7] = [
        (&[], &[Some(starting), Some(last)]),
        (&[last], &[Some(successor), Some(later)]),
        (&[last], &[Some(successor), TAKE, Some(later)]),
        (&[last], &[Some(successor), Some(last)]),
        (&[starting, last], &[Some(successor), TAKE]),
        (&[starting, last], &[Some(again)]),
        (&[successor], &[Some(last)]),
    ];
    for (before, calls) in programs {
        explored(before, calls, 2, |_| {});
    }
}

/// Both slots wait, and the publisher's own take empties the first beside one take: of a successor's status, ahead of
/// the successor's final status, and of the status that waited, ahead of a successor's. A take that read the first
/// slot's flag true can then hold that slot empty and refuse the publication.
#[test]
fn a_take_beside_a_first_slot_that_its_publisher_empties_gives_what_one_lock_gives() {
    let [starting, last] = starting_and_final(7);
    let [successor, later] = starting_and_final(8);
    let before = [starting, last];
    explored(&before, &[Some(successor), TAKE, Some(later)], 1, |_| {});
    explored(&before, &[TAKE, Some(successor)], 1, |_| {});
}

/// A call on one slot is refused by no call on the other. A successor's status is accepted beside a take of a lone
/// final status, and a final status beside a take of its incarnation's status, which that take gives.
#[test]
fn a_publication_into_one_slot_and_a_take_of_the_other_refuse_neither() {
    let [starting, last] = starting_and_final(7);
    let [successor, _] = starting_and_final(8);
    let accepted = |published: &[Gave]| {
        assert!(
            matches!(published, [Gave::Published(_, true)]),
            "{published:?}"
        )
    };
    explored(&[last], &[Some(successor)], 1, move |[published, ..]| {
        accepted(&published)
    });
    explored(&[starting], &[Some(last)], 1, move |[calls, taken, _]| {
        accepted(&calls);
        let gave = matches!(taken[..], [Gave::Took(Some(status))] if status == starting);
        assert!(gave, "{taken:?} beside the final status");
    });
}

/// Runs `calls` beside two takes behind `before`, and holds `starts` to the starts that the taken statuses tell in
/// each execution that accepts every publication: the ones that a status carries, and its first where the last taken
/// status was of an earlier run and the status tells of no service. A service, told or taken, sets them back.
fn told_beside_two_takes(before: &[Status], calls: &[Call], starts: u32) {
    explored(before, calls, 2, move |[calls, taken, left]| {
        let accepted = |gave: &Gave| matches!(gave, Gave::Published(_, true));
        if !calls.iter().all(accepted) {
            return;
        }
        let (mut last, mut count) = (None, 0);
        for gave in taken.iter().chain(&left) {
            let Gave::Took(Some(status)) = gave else {
                continue;
            };
            let told = status.told();
            let served = status.served() || told.served;
            if served {
                count = 0;
            }
            count += told.starts + u32::from(!served && last < Some(told.from));
            last = Some(status.incarnation);
        }
        assert_eq!(count, starts, "{taken:?}, then {left:?}");
    });
}

/// Two takes tell each of three starts once, whichever of their statuses a later one replaced. A taker that counts
/// the statuses it is given misses a start where two publications meet ahead of a take.
#[test]
fn two_takes_beside_a_publisher_tell_each_start_once() {
    let [first, second, third] = [7, 8, 9].map(|pid| starting_and_final(pid)[0]);
    told_beside_two_takes(&[], &[Some(first), Some(second), Some(third)], 3);
    told_beside_two_takes(&[first], &[Some(second), Some(third)], 3);
    told_beside_two_takes(&[first, second], &[Some(third)], 3);
}

/// Two takes tell the starts behind a service and none ahead of it, whichever status a later one replaced. A taker
/// that sets its count back at the services it is given misses one that a later status replaced.
#[test]
fn a_service_beside_two_takes_sets_back_the_starts_that_they_tell() {
    let [first, second, third] = [7, 8, 9].map(|pid| starting_and_final(pid)[0]);
    let serving = Status {
        phase: Phase::Serving,
        tenure: ShardGeneration::new(3).zip(ActivatedEpoch::new(4)),
        ..first
    };
    assert!(serving.served());
    told_beside_two_takes(&[first], &[Some(serving), Some(second)], 1);
    told_beside_two_takes(&[first], &[Some(serving), Some(second), Some(third)], 2);
}
