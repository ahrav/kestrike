//! `Lookup` tests call `wait` with a timeout of their own and a resolver
//! that answers late or never. A case that holds a helper's start arms the
//! calling thread's next thread start (`starts`). A case that leaves a
//! thread in a slow exit runs in a child process, the test executable
//! again, so that no other case's drop waits for that thread.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::net::SocketAddr;
use std::panic;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use ureq::Timeout;
use ureq::unversioned::transport::{Buffers, LazyBuffers, NextTimeout, Transport, time};

use super::{
    Drained, IDLE, KEPT, LOOKUPS, Lookup, OWED, PROBING, REACHED, RENEW, Whole, keep, lock, mark,
    unsent_step,
};
use crate::loopback::Hand;
use crate::wire::Step;
use kept_threads::Workers;
use kept_threads::child;
use kept_threads::detaches::process_detaches;
use kept_threads::starts::before_next_start;
use kept_threads::wait::{WAIT, eventually};

/// Bounds the run of a case's child process.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// The timeout ureq hands a lookup with `after` left of the send.
fn within(after: Duration) -> NextTimeout {
    NextTimeout {
        after: time::Duration::Exact(after),
        reason: Timeout::Resolve,
        ..NextTimeout::default()
    }
}

/// The lookup's addresses, or the kind of its I/O error.
fn outcome(found: Result<Vec<SocketAddr>, ureq::Error>) -> Result<Vec<SocketAddr>, io::ErrorKind> {
    found.map_err(|error| match error {
        ureq::Error::Io(error) => error.kind(),
        other => panic!("a lookup's error is an I/O error: {other}"),
    })
}

fn local() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 80))
}

/// Answers 30 ms after it is called.
fn prompt_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    thread::sleep(Duration::from_millis(30));
    Ok(vec![local()])
}

/// This executable holds a thread start: an armed act runs once, on the
/// thread that armed it, before the thread it starts runs. Without this,
/// a case that holds a start would pass in an executable whose starts
/// reach the C library directly.
#[test]
fn an_armed_act_runs_once_before_the_arming_threads_next_start() {
    kept_threads::starts::assert_holds_a_start();
}

/// A lookup's timeout runs from its call, so the start of its helper
/// thread counts against it. The start here takes 400 ms of a lookup that
/// may last 200 ms, and the resolver answers 30 ms after the helper
/// starts: the lookup ends as timed out. A wait that began at the helper's
/// start would take the answer.
#[test]
fn a_lookups_timeout_covers_the_start_of_its_helper() {
    let lookup = Lookup::new(prompt_lookup);
    before_next_start(|| thread::sleep(Duration::from_millis(400)));
    let found = lookup.wait(
        "prompt.invalid:80".to_owned(),
        within(Duration::from_millis(200)),
    );
    assert_eq!(outcome(found), Err(io::ErrorKind::TimedOut));
    let found = lookup.wait(
        "prompt.invalid:80".to_owned(),
        within(Duration::from_millis(200)),
    );
    assert_eq!(outcome(found), Ok(vec![local()]));
}

/// ureq states "no timeout" as a time no clock reading can add to. Such
/// a lookup waits for its answer.
#[test]
fn a_lookup_without_a_timeout_waits_for_its_answer() {
    let lookup = Lookup::new(prompt_lookup);
    let unbounded = NextTimeout {
        after: time::Duration::NotHappening,
        ..within(Duration::ZERO)
    };
    let found = lookup.wait("prompt.invalid:80".to_owned(), unbounded);
    assert_eq!(outcome(found), Ok(vec![local()]));
}

/// Answers `NotFound` after 600 ms.
fn stalled_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    thread::sleep(Duration::from_millis(600));
    Err(io::ErrorKind::NotFound.into())
}

/// A lookup does not wait for another lookup's helper to start. The first
/// lookup's call is held inside the start of its helper for up to two
/// seconds. The second lookup, of the same `Lookup`, starts a helper of
/// its own and ends at its 100 ms timeout while the first start is still
/// held: the hold has not ended when the second lookup returns.
#[test]
fn a_lookup_does_not_wait_for_another_lookups_helper_to_start() {
    let lookup = Lookup::new(stalled_lookup);
    let timeout = Duration::from_millis(100);
    let (entered, enters) = mpsc::channel();
    let (release, held) = mpsc::channel::<()>();
    thread::scope(|scope| {
        let first = scope.spawn(|| {
            before_next_start(move || {
                entered.send(()).unwrap();
                let _ = held.recv_timeout(Duration::from_secs(2));
            });
            outcome(lookup.wait("first.invalid:80".to_owned(), within(timeout)))
        });
        enters.recv_timeout(WAIT).unwrap();
        let second = outcome(lookup.wait("second.invalid:80".to_owned(), within(timeout)));
        let still_held = release.send(()).is_ok();
        assert!(still_held, "the second lookup waited for the first start");
        assert_eq!(second, Err(io::ErrorKind::TimedOut));
        assert_eq!(first.join().unwrap(), Err(io::ErrorKind::TimedOut));
    });
}

static EXITING: AtomicBool = AtomicBool::new(false);
static EXITED: AtomicBool = AtomicBool::new(false);

/// Takes one second of its thread's exit.
struct SlowExit;

impl Drop for SlowExit {
    fn drop(&mut self) {
        EXITING.store(true, Ordering::SeqCst);
        thread::sleep(Duration::from_secs(1));
        EXITED.store(true, Ordering::SeqCst);
    }
}

thread_local! {
    static EXIT: RefCell<Option<SlowExit>> = const { RefCell::new(None) };
}

struct PanicsAsItDrops;

impl Drop for PanicsAsItDrops {
    fn drop(&mut self) {
        panic::resume_unwind(Box::new("the payload ends in a panic"));
    }
}

/// A target that starts with `dies` ends the helper's thread: the lookup
/// panics with a payload that panics as it drops, on a thread whose exit
/// takes one second. Any other target is not found.
fn dying_lookup(target: &str) -> io::Result<Vec<SocketAddr>> {
    if target.starts_with("dies") {
        EXIT.with(|exit| *exit.borrow_mut() = Some(SlowExit));
        panic::resume_unwind(Box::new(PanicsAsItDrops));
    }
    Err(io::ErrorKind::NotFound.into())
}

/// Lookups do not wait for the exit of a helper whose thread has ended.
/// One lookup ends its helper's thread, whose exit then takes a second.
/// Two lookups of 100 ms each, made at once while that thread is exiting,
/// both get their answers before the exit is over.
#[test]
fn lookups_do_not_wait_for_the_exit_of_a_helper_whose_thread_has_ended() {
    let name = "dial::tests::lookups_do_not_wait_for_the_exit_of_a_helper_whose_thread_has_ended";
    if !child::enters(name, CHILD_DEADLINE) {
        return;
    }
    let lookup = Lookup::new(dying_lookup);
    let died = lookup.wait("dies.invalid:80".to_owned(), within(WAIT));
    assert_eq!(outcome(died), Err(io::ErrorKind::Other));
    assert!(eventually(|| EXITING.load(Ordering::SeqCst)));
    let found: Vec<_> = thread::scope(|scope| {
        let lookups: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    let timeout = within(Duration::from_millis(100));
                    outcome(lookup.wait("lives.invalid:80".to_owned(), timeout))
                })
            })
            .collect();
        lookups
            .into_iter()
            .map(|lookup| lookup.join().unwrap())
            .collect()
    });
    let exited = EXITED.load(Ordering::SeqCst);
    assert!(!exited, "a lookup waited for the dead helper's exit");
    assert_eq!(found, vec![Err(io::ErrorKind::NotFound); 2]);
}

/// Does not answer while its process lives.
fn hung_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    thread::sleep(Duration::from_secs(3600));
    Err(io::ErrorKind::NotFound.into())
}

/// The number of threads of this process.
fn threads() -> usize {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let count = status
        .lines()
        .find_map(|line| line.strip_prefix("Threads:"))
        .unwrap();
    count.trim().parse().unwrap()
}

/// The most helper threads a process keeps for owners that are gone, and
/// with them the helpers of the one `Lookup` alive: a helper starts while
/// fewer than sixteen helpers of dropped owners are still in their jobs.
const BOUND: usize = 15 + LOOKUPS;

/// The helper threads of a process stay under a bound however many
/// `Lookup`s it makes and drops. Each of twelve `Lookup`s in turn makes
/// `LOOKUPS` lookups whose resolver never answers and is dropped with its
/// helpers still in them. The process never holds more than `BOUND`
/// threads beyond those it began with, and a lookup made at the bound is
/// refused without a helper.
#[test]
fn a_process_that_makes_and_drops_lookups_keeps_a_bounded_number_of_helpers() {
    let name =
        "dial::tests::a_process_that_makes_and_drops_lookups_keeps_a_bounded_number_of_helpers";
    if !child::enters(name, CHILD_DEADLINE) {
        return;
    }
    let before = threads();
    let hung = |lookup: &Lookup| {
        let timeout = within(Duration::from_millis(10));
        outcome(lookup.wait("hung.invalid:80".to_owned(), timeout))
    };
    for _ in 0..12 {
        let lookup = Lookup::new(hung_lookup);
        for _ in 0..LOOKUPS {
            let found = hung(&lookup).unwrap_err();
            assert!(
                matches!(found, io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock),
                "{found}"
            );
        }
        drop(lookup);
        let helpers = threads() - before;
        assert!(helpers <= BOUND, "{helpers} helper threads");
    }
    let refused = hung(&Lookup::new(hung_lookup));
    assert_eq!(refused, Err(io::ErrorKind::WouldBlock));
}

/// Answers `NotFound`, after 300 ms for a target that starts with `slow`.
fn mixed_lookup(target: &str) -> io::Result<Vec<SocketAddr>> {
    if target.starts_with("slow") {
        thread::sleep(Duration::from_millis(300));
    }
    Err(io::ErrorKind::NotFound.into())
}

/// No thread of the process detaches a thread across lookups and the drop
/// of their `Lookup`. One lookup times out and three are answered by a
/// second helper; another thread drops the `Lookup` while that helper is
/// idle and the first is still in its lookup, and a later set joins the
/// first once the lookup has ended.
/// The case runs alone in a child process, so the process's count is of
/// these threads only.
#[test]
fn no_thread_of_the_process_detaches_a_lookups_helper() {
    let name = "dial::tests::no_thread_of_the_process_detaches_a_lookups_helper";
    if !child::enters(name, CHILD_DEADLINE) {
        return;
    }
    let before = process_detaches();
    let lookup = Lookup::new(mixed_lookup);
    let timeout = within(Duration::from_millis(50));
    let found = lookup.wait("slow.invalid:80".to_owned(), timeout);
    assert_eq!(outcome(found), Err(io::ErrorKind::TimedOut));
    for _ in 0..3 {
        let found = lookup.wait("absent.invalid:80".to_owned(), within(WAIT));
        assert_eq!(outcome(found), Err(io::ErrorKind::NotFound));
        assert!(eventually(|| lookup.helpers.busy() == 1));
    }
    thread::spawn(move || drop(lookup)).join().unwrap();
    assert!(eventually(|| Workers::orphans_left() == 0));
    assert_eq!(process_detaches() - before, 0);
}

fn other() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 2], 80))
}

const MS: Duration = Duration::from_millis(1);

/// Before `RENEW` (5 s), repeated sends reuse the kept answer for the same
/// target, and a send for another target runs a lookup.
#[test]
fn a_send_under_5_s_takes_the_kept_answer_and_runs_no_lookup() {
    static CLOCK: Hand = Hand::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    fn resolve(_: &str) -> io::Result<Vec<SocketAddr>> {
        RAN.fetch_add(1, Ordering::SeqCst);
        Ok(vec![local()])
    }
    let lookup = Lookup::timed(resolve, || CLOCK.now());
    let send = |target: &str| {
        let found = lookup.found(target.to_owned(), within(Duration::from_secs(1)));
        outcome(found)
    };
    assert_eq!(send("kept.invalid:80"), Ok(vec![local()]));
    CLOCK.set(RENEW - MS);
    for _ in 0..3 {
        assert_eq!(send("kept.invalid:80"), Ok(vec![local()]));
    }
    assert!(eventually(|| lookup.helpers.busy() == 0));
    assert_eq!(RAN.load(Ordering::SeqCst), 1);
    assert_eq!(send("another.invalid:80"), Ok(vec![local()]));
    assert_eq!(RAN.load(Ordering::SeqCst), 2);
}

/// From `RENEW` (5 s) to `KEPT` (30 s), sends reuse the kept answer while
/// one held lookup renews it, and a send after the renewal takes the
/// renewed addresses. A send 1 ms past the first answer's `KEPT` takes the
/// renewed addresses, and the lookup count stays at two.
#[test]
fn from_5_s_one_helper_renews_the_kept_answer_and_it_serves_under_30_s() {
    static CLOCK: Hand = Hand::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    static RELEASED: AtomicBool = AtomicBool::new(false);
    fn resolve(_: &str) -> io::Result<Vec<SocketAddr>> {
        if RAN.fetch_add(1, Ordering::SeqCst) == 0 {
            return Ok(vec![local()]);
        }
        assert!(eventually(|| RELEASED.load(Ordering::SeqCst)));
        Ok(vec![other()])
    }
    let lookup = Lookup::timed(resolve, || CLOCK.now());
    let send = || {
        let timeout = within(Duration::from_secs(1));
        outcome(lookup.found("renewed.invalid:80".to_owned(), timeout))
    };
    assert_eq!(
        (RENEW, KEPT),
        (Duration::from_secs(5), Duration::from_secs(30))
    );
    assert_eq!(send(), Ok(vec![local()]));
    for age in [RENEW, RENEW + MS, KEPT / 2, KEPT - MS] {
        CLOCK.set(age);
        assert_eq!(send(), Ok(vec![local()]));
        assert!(eventually(|| RAN.load(Ordering::SeqCst) == 2));
        assert!(eventually(|| lookup.helpers.busy() == 1));
    }
    assert_eq!(RAN.load(Ordering::SeqCst), 2);
    RELEASED.store(true, Ordering::SeqCst);
    assert!(eventually(|| send() == Ok(vec![other()])));
    assert!(eventually(|| lookup.helpers.busy() == 0));
    CLOCK.set(KEPT + MS);
    assert_eq!(send(), Ok(vec![other()]));
    assert!(eventually(|| lookup.helpers.busy() == 0));
    assert_eq!(RAN.load(Ordering::SeqCst), 2);
}

/// A failed renewal leaves the kept answer in use until `KEPT` (30 s),
/// where the send waits for its own lookup and returns that lookup's
/// error.
#[test]
fn a_failed_renewal_leaves_the_kept_answer_until_30_s_and_the_send_then_fails() {
    static CLOCK: Hand = Hand::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    fn resolve(_: &str) -> io::Result<Vec<SocketAddr>> {
        if RAN.fetch_add(1, Ordering::SeqCst) == 0 {
            return Ok(vec![local()]);
        }
        Err(io::ErrorKind::HostUnreachable.into())
    }
    let lookup = Lookup::timed(resolve, || CLOCK.now());
    let send = || {
        let timeout = within(Duration::from_secs(1));
        outcome(lookup.found("failing.invalid:80".to_owned(), timeout))
    };
    assert_eq!(send(), Ok(vec![local()]));
    for (age, ran) in [(RENEW, 2), (KEPT - MS, 3)] {
        CLOCK.set(age);
        assert_eq!(send(), Ok(vec![local()]));
        assert!(eventually(|| RAN.load(Ordering::SeqCst) == ran));
        assert!(eventually(|| lookup.helpers.busy() == 0));
    }
    CLOCK.set(KEPT);
    assert_eq!(send(), Err(io::ErrorKind::HostUnreachable));
    assert_eq!(RAN.load(Ordering::SeqCst), 4);
}

/// At `KEPT` (30 s), the kept answer expires: the send waits for its own
/// lookup and takes that lookup's addresses.
#[test]
fn at_30_s_a_send_waits_for_a_lookup_of_its_own() {
    static CLOCK: Hand = Hand::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    fn resolve(_: &str) -> io::Result<Vec<SocketAddr>> {
        let first = RAN.fetch_add(1, Ordering::SeqCst) == 0;
        Ok(vec![if first { local() } else { other() }])
    }
    let lookup = Lookup::timed(resolve, || CLOCK.now());
    let send = || {
        let timeout = within(Duration::from_secs(1));
        outcome(lookup.found("aged.invalid:80".to_owned(), timeout))
    };
    assert_eq!(send(), Ok(vec![local()]));
    CLOCK.set(KEPT);
    assert_eq!(send(), Ok(vec![other()]));
    assert_eq!(RAN.load(Ordering::SeqCst), 2);
}

/// A helper that finishes after its caller times out records its answer
/// for later sends.
#[test]
fn an_answer_behind_its_callers_timeout_serves_a_later_send() {
    static RAN: AtomicUsize = AtomicUsize::new(0);
    static RELEASED: AtomicBool = AtomicBool::new(false);
    fn resolve(_: &str) -> io::Result<Vec<SocketAddr>> {
        if RAN.fetch_add(1, Ordering::SeqCst) > 0 {
            return Err(io::ErrorKind::NotFound.into());
        }
        assert!(eventually(|| RELEASED.load(Ordering::SeqCst)));
        Ok(vec![local()])
    }
    let lookup = Lookup::new(resolve);
    let send = || {
        let timeout = within(Duration::from_millis(50));
        outcome(lookup.found("late.invalid:80".to_owned(), timeout))
    };
    assert_eq!(send(), Err(io::ErrorKind::TimedOut));
    RELEASED.store(true, Ordering::SeqCst);
    assert!(eventually(|| send() == Ok(vec![local()])));
}

/// A `Lookup` dropped during a renewal leaves the renewing helper as an
/// orphan, which ends when its lookup returns. The lookup count stays at
/// two through orphan completion.
#[test]
fn a_renewing_helper_ends_with_its_lookup() {
    static CLOCK: Hand = Hand::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    static RELEASED: AtomicBool = AtomicBool::new(false);
    fn resolve(_: &str) -> io::Result<Vec<SocketAddr>> {
        if RAN.fetch_add(1, Ordering::SeqCst) > 0 {
            assert!(eventually(|| RELEASED.load(Ordering::SeqCst)));
        }
        Ok(vec![local()])
    }
    let name = "dial::tests::a_renewing_helper_ends_with_its_lookup";
    if !child::enters(name, CHILD_DEADLINE) {
        return;
    }
    let lookup = Lookup::timed(resolve, || CLOCK.now());
    let send = || {
        let timeout = within(Duration::from_secs(1));
        outcome(lookup.found("dropped.invalid:80".to_owned(), timeout))
    };
    assert_eq!(send(), Ok(vec![local()]));
    CLOCK.set(RENEW);
    assert_eq!(send(), Ok(vec![local()]));
    assert!(eventually(|| RAN.load(Ordering::SeqCst) == 2));
    assert!(eventually(|| lookup.helpers.busy() == 1));
    drop(lookup);
    assert_eq!(Workers::orphans_left(), 1);
    RELEASED.store(true, Ordering::SeqCst);
    assert!(eventually(|| Workers::orphans_left() == 0));
    assert_eq!(RAN.load(Ordering::SeqCst), 2);
}

#[test]
fn a_failed_renewal_starts_again_no_sooner_than_5_s_after_its_start() {
    static CLOCK: Hand = Hand::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    fn resolve(_: &str) -> io::Result<Vec<SocketAddr>> {
        if RAN.fetch_add(1, Ordering::SeqCst) == 0 {
            return Ok(vec![local()]);
        }
        Err(io::ErrorKind::ConnectionRefused.into())
    }
    let lookup = Lookup::timed(resolve, || CLOCK.now());
    let send = |age: Duration| {
        CLOCK.set(age);
        let timeout = within(Duration::from_secs(1));
        let found = outcome(lookup.found("refusing.invalid:80".to_owned(), timeout));
        assert!(eventually(|| !lock(&lookup.kept).renewing));
        found
    };
    assert_eq!(send(Duration::ZERO), Ok(vec![local()]));
    let started = RENEW + Duration::from_secs(1);
    for nth in 0..100 {
        assert_eq!(send(started + 10 * MS * nth), Ok(vec![local()]));
    }
    assert_eq!(RAN.load(Ordering::SeqCst), 2);
    assert_eq!(send(started + RENEW - MS), Ok(vec![local()]));
    assert_eq!(RAN.load(Ordering::SeqCst), 2);
    assert_eq!(send(started + RENEW), Ok(vec![local()]));
    assert_eq!(RAN.load(Ordering::SeqCst), 3);
}

fn refusing(ran: &AtomicUsize) -> io::Result<Vec<SocketAddr>> {
    ran.fetch_add(1, Ordering::SeqCst);
    Err(io::ErrorKind::ConnectionRefused.into())
}

/// The start of the renewing helper's thread moves the clock from 5 s to
/// 9 s, so the lookup reserved at 5 s starts at 9 s, and the next renewal
/// starts `RENEW` after 9 s.
#[test]
fn a_renewal_whose_helper_starts_late_spaces_the_next_from_its_lookups_start() {
    static CLOCK: Hand = Hand::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    const LATE: Duration = Duration::from_secs(9);
    let lookup = Lookup::timed(|_| refusing(&RAN), || CLOCK.now());
    let kept_at = CLOCK.now();
    let first = lock(&lookup.kept).begin();
    keep(&lookup.kept, "late.invalid:80", &[local()], first, kept_at);
    let send = |age: Duration| {
        CLOCK.set(age);
        let timeout = within(Duration::from_secs(1));
        let found = outcome(lookup.found("late.invalid:80".to_owned(), timeout));
        assert!(eventually(|| !lock(&lookup.kept).renewing));
        found
    };
    before_next_start(|| CLOCK.set(LATE));
    assert_eq!(send(RENEW), Ok(vec![local()]));
    assert_eq!(RAN.load(Ordering::SeqCst), 1);
    assert_eq!(lock(&lookup.kept).started, Some(kept_at + LATE));
    assert_eq!(send(LATE + RENEW - MS), Ok(vec![local()]));
    assert_eq!(RAN.load(Ordering::SeqCst), 1);
    assert_eq!(send(LATE + RENEW), Ok(vec![local()]));
    assert_eq!(RAN.load(Ordering::SeqCst), 2);
}

#[test]
fn a_renewal_that_no_helper_takes_records_no_start() {
    static CLOCK: Hand = Hand::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    static RELEASED: AtomicBool = AtomicBool::new(false);
    const S: Duration = Duration::from_secs(1);
    let lookup = Lookup::timed(|_| refusing(&RAN), || CLOCK.now());
    let kept_at = CLOCK.now();
    let first = lock(&lookup.kept).begin();
    keep(&lookup.kept, "busy.invalid:80", &[local()], first, kept_at);
    let send = |age: Duration| {
        CLOCK.set(age);
        let timeout = within(Duration::from_secs(1));
        let found = outcome(lookup.found("busy.invalid:80".to_owned(), timeout));
        assert!(eventually(|| !lock(&lookup.kept).renewing));
        found
    };
    for _ in 0..LOOKUPS {
        let held = || assert!(eventually(|| RELEASED.load(Ordering::SeqCst)));
        lookup.helpers.run(held).unwrap();
    }
    assert_eq!(send(6 * S), Ok(vec![local()]));
    assert_eq!(RAN.load(Ordering::SeqCst), 0);
    assert_eq!(lock(&lookup.kept).started, None);
    RELEASED.store(true, Ordering::SeqCst);
    assert!(eventually(|| lookup.helpers.busy() == 0));
    assert_eq!(send(7 * S), Ok(vec![local()]));
    assert_eq!(RAN.load(Ordering::SeqCst), 1);
    assert_eq!(send(7 * S + RENEW - MS), Ok(vec![local()]));
    assert_eq!(RAN.load(Ordering::SeqCst), 1);
    assert_eq!(send(7 * S + RENEW), Ok(vec![local()]));
    assert_eq!(RAN.load(Ordering::SeqCst), 2);
}

#[test]
fn an_answer_of_an_earlier_lookup_leaves_a_later_lookups_answer_kept() {
    static CLOCK: Hand = Hand::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    static RELEASED: AtomicBool = AtomicBool::new(false);
    static ANSWERED: AtomicBool = AtomicBool::new(false);
    fn resolve(_: &str) -> io::Result<Vec<SocketAddr>> {
        if RAN.fetch_add(1, Ordering::SeqCst) > 0 {
            return Ok(vec![other()]);
        }
        assert!(eventually(|| RELEASED.load(Ordering::SeqCst)));
        ANSWERED.store(true, Ordering::SeqCst);
        Ok(vec![local()])
    }
    let lookup = Lookup::timed(resolve, || CLOCK.now());
    let send = |wait| outcome(lookup.found("raced.invalid:80".to_owned(), within(wait)));
    assert_eq!(
        send(Duration::from_millis(50)),
        Err(io::ErrorKind::TimedOut)
    );
    assert!(eventually(|| RAN.load(Ordering::SeqCst) == 1));
    assert_eq!(send(WAIT), Ok(vec![other()]));
    RELEASED.store(true, Ordering::SeqCst);
    assert!(eventually(|| lookup.helpers.busy() == 0));
    assert!(ANSWERED.load(Ordering::SeqCst));
    assert_eq!(send(WAIT), Ok(vec![other()]));
    assert_eq!(RAN.load(Ordering::SeqCst), 2);
}

#[test]
fn an_answer_of_a_renewal_held_past_30_s_leaves_the_next_lookups_answer_kept() {
    static CLOCK: Hand = Hand::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    static RELEASED: AtomicBool = AtomicBool::new(false);
    static ANSWERED: AtomicBool = AtomicBool::new(false);
    fn resolve(_: &str) -> io::Result<Vec<SocketAddr>> {
        match RAN.fetch_add(1, Ordering::SeqCst) {
            0 => Ok(vec![local()]),
            1 => {
                assert!(eventually(|| RELEASED.load(Ordering::SeqCst)));
                ANSWERED.store(true, Ordering::SeqCst);
                Ok(vec![local()])
            }
            _ => Ok(vec![other()]),
        }
    }
    let lookup = Lookup::timed(resolve, || CLOCK.now());
    let send = || {
        let timeout = within(Duration::from_secs(1));
        outcome(lookup.found("held.invalid:80".to_owned(), timeout))
    };
    assert_eq!(send(), Ok(vec![local()]));
    CLOCK.set(RENEW);
    assert_eq!(send(), Ok(vec![local()]));
    assert!(eventually(|| RAN.load(Ordering::SeqCst) == 2));
    CLOCK.set(KEPT);
    assert_eq!(send(), Ok(vec![other()]));
    RELEASED.store(true, Ordering::SeqCst);
    assert!(eventually(|| !lock(&lookup.kept).renewing));
    assert!(ANSWERED.load(Ordering::SeqCst));
    assert_eq!(send(), Ok(vec![other()]));
    assert_eq!(RAN.load(Ordering::SeqCst), 3);
}

#[test]
fn of_two_overlapping_lookups_the_one_that_began_later_gives_the_kept_answer() {
    let returned = std::time::Instant::now();
    for later_returns_first in [false, true] {
        let kept = std::sync::Mutex::default();
        let mut returns = [local(), other()].map(|found| (found, lock(&kept).begin()));
        if later_returns_first {
            returns.reverse();
        }
        for (found, nth) in returns {
            keep(&kept, "overlapping.invalid:80", &[found], nth, returned);
        }
        let answer = lock(&kept).answer.take().unwrap();
        assert_eq!(answer.found, [other()], "{later_returns_first}");
    }
}

#[test]
fn an_earlier_lookups_answer_behind_the_later_answers_expiry_serves_no_send() {
    static CLOCK: Hand = Hand::new();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    static RELEASED: AtomicBool = AtomicBool::new(false);
    static ANSWERED: AtomicBool = AtomicBool::new(false);
    fn resolve(_: &str) -> io::Result<Vec<SocketAddr>> {
        match RAN.fetch_add(1, Ordering::SeqCst) {
            0 => {
                assert!(eventually(|| RELEASED.load(Ordering::SeqCst)));
                ANSWERED.store(true, Ordering::SeqCst);
                Ok(vec![local()])
            }
            2 => Err(io::ErrorKind::HostUnreachable.into()),
            _ => Ok(vec![other()]),
        }
    }
    let lookup = Lookup::timed(resolve, || CLOCK.now());
    let send = |wait| outcome(lookup.found("expired.invalid:80".to_owned(), within(wait)));
    assert_eq!(
        send(Duration::from_millis(50)),
        Err(io::ErrorKind::TimedOut)
    );
    assert!(eventually(|| RAN.load(Ordering::SeqCst) == 1));
    CLOCK.set(MS);
    assert_eq!(send(WAIT), Ok(vec![other()]));
    CLOCK.set(MS + KEPT);
    assert_eq!(send(WAIT), Err(io::ErrorKind::HostUnreachable));
    assert_eq!(RAN.load(Ordering::SeqCst), 3);
    RELEASED.store(true, Ordering::SeqCst);
    assert!(eventually(|| lookup.helpers.busy() == 0));
    assert!(ANSWERED.load(Ordering::SeqCst));
    let fourth = send(WAIT);
    assert_eq!((fourth, RAN.load(Ordering::SeqCst)), (Ok(vec![other()]), 4));
}

#[derive(Debug)]
struct Scripted {
    buffers: LazyBuffers,
    reads: VecDeque<Vec<u8>>,
    writes: usize,
    open: bool,
}

impl Scripted {
    fn new<const N: usize>(input: usize, reads: [&[u8]; N], open: bool) -> Self {
        Self {
            buffers: LazyBuffers::new(input, 1),
            reads: reads.into_iter().map(<[u8]>::to_vec).collect(),
            writes: 0,
            open,
        }
    }
}

impl Transport for Scripted {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, _: usize, _: NextTimeout) -> Result<(), ureq::Error> {
        self.writes += 1;
        Ok(())
    }

    fn await_input(&mut self, _: NextTimeout) -> Result<bool, ureq::Error> {
        let read = self.reads.pop_front().unwrap_or_default();
        self.buffers.input_append_buf()[..read.len()].copy_from_slice(&read);
        self.buffers.input_appended(read.len());
        Ok(!read.is_empty())
    }

    fn is_open(&mut self) -> bool {
        self.open
    }
}

fn drained(scripted: Scripted, probe: &Arc<AtomicU8>) -> Drained<Scripted> {
    Drained {
        transport: scripted,
        probe: Arc::clone(probe),
    }
}

#[test]
fn a_tcp_buffer_that_holds_bytes_reads_as_closed_over_an_open_socket() {
    let probe = Arc::default();
    let mut drained = drained(Scripted::new(64, [b"behind"], true), &probe);
    assert!(drained.is_open());
    assert!(drained.await_input(within(WAIT)).unwrap());
    assert_eq!(drained.buffers().input(), b"behind");
    assert!(!drained.is_open());
    drained.buffers().input_consume(6);
    assert!(drained.is_open());
    assert!(!self::drained(Scripted::new(64, [], false), &probe).is_open());
}

#[test]
fn a_probe_reads_nothing_from_the_socket_and_ends_at_the_tcp_transport() {
    let probe = Arc::default();
    let mut whole = Whole {
        transport: drained(Scripted::new(64, [b"reply"], true), &probe),
        probe,
    };
    assert!(whole.is_open());
    assert_eq!(whole.probe.load(Ordering::SeqCst), IDLE);
    assert!(whole.buffers().input().is_empty());
    assert!(whole.await_input(within(WAIT)).unwrap());
    assert_eq!(whole.buffers().input(), b"reply");
    assert!(!whole.is_open());
    whole.buffers().input_consume(5);
    assert!(whole.is_open());
}

#[test]
fn under_a_probe_the_tcp_side_ends_each_read_and_each_write_itself() {
    #[derive(Debug, Clone, Copy)]
    enum Ask {
        Read,
        Write,
    }
    use Ask::{Read, Write};
    let kind = |ended: Result<bool, ureq::Error>| match ended {
        Err(ureq::Error::Io(error)) => error.kind(),
        other => panic!("a probe's read and write end in an I/O error: {other:?}"),
    };
    let touched = |drained: &Drained<Scripted>| {
        let below = &drained.transport;
        (below.writes, below.reads.len())
    };
    let orders: [(&[Ask], u8); 6] = [
        (&[Read], REACHED),
        (&[Read, Read], REACHED),
        (&[Write], OWED),
        (&[Write, Read], OWED),
        (&[Read, Write], OWED),
        (&[Read, Write, Read], OWED),
    ];
    for (asks, ends_at) in orders {
        let probe = Arc::new(AtomicU8::new(PROBING));
        let mut drained = drained(Scripted::new(64, [b"reply"], true), &probe);
        for ask in asks {
            let (ended, expected) = match ask {
                Read => (drained.await_input(within(WAIT)), io::ErrorKind::WouldBlock),
                Write => (
                    drained.transmit_output(1, within(WAIT)).map(|()| true),
                    io::ErrorKind::ConnectionAborted,
                ),
            };
            assert_eq!(kind(ended), expected, "{asks:?}");
        }
        assert_eq!(probe.load(Ordering::SeqCst), ends_at, "{asks:?}");
        assert_eq!(touched(&drained), (0, 1), "{asks:?}");
        probe.store(IDLE, Ordering::SeqCst);
        drained.transmit_output(1, within(WAIT)).unwrap();
        assert_eq!(touched(&drained), (1, 1), "{asks:?}");
    }
}

/// `Held` models the upper transport's response to an input probe.
#[derive(Debug)]
enum Held {
    Input(&'static [u8]),
    /// rustls sends a write it owes ahead of its read.
    Write,
    WriteUnheeded,
    Twice,
}

#[derive(Debug)]
struct Holding {
    below: Drained<Scripted>,
    answer: Option<Held>,
}

impl Transport for Holding {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.below.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.below.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        let held = match self.answer.take() {
            None => return self.below.await_input(timeout),
            Some(Held::Write) => {
                self.below.transmit_output(1, timeout)?;
                return self.below.await_input(timeout);
            }
            Some(Held::WriteUnheeded) => {
                let _ = self.below.transmit_output(1, timeout);
                return self.below.await_input(timeout);
            }
            Some(Held::Twice) => {
                let _ = self.below.await_input(timeout);
                return self.below.await_input(timeout);
            }
            Some(Held::Input(held)) => held,
        };
        let buffers = self.below.buffers();
        buffers.input_append_buf()[..held.len()].copy_from_slice(held);
        buffers.input_appended(held.len());
        Ok(!held.is_empty())
    }

    fn is_open(&mut self) -> bool {
        self.below.is_open()
    }
}

/// `is_open` reports the layer as closed when a probe encounters buffered
/// input, end-of-stream, or a pending write. `Drained` refuses the pending
/// write, so the socket's write count stays 0.
#[test]
fn a_layer_that_answers_a_probe_from_what_it_holds_reads_as_closed() {
    let answers = [
        Held::Input(b"unasked"),
        Held::Input(b""),
        Held::Write,
        Held::WriteUnheeded,
    ];
    for answer in answers {
        let row = format!("{answer:?}");
        let held = match answer {
            Held::Input(held) => held,
            _ => b"",
        };
        let probe = Arc::default();
        let transport = Holding {
            below: drained(Scripted::new(64, [], true), &probe),
            answer: Some(answer),
        };
        let mut whole = Whole { transport, probe };
        assert!(!whole.is_open(), "{row}");
        assert_eq!(whole.probe.load(Ordering::SeqCst), IDLE);
        assert_eq!(whole.transport.below.transport.writes, 0, "{row}");
        assert_eq!(whole.buffers().input(), held);
        whole.buffers().input_consume(held.len());
        assert!(whole.is_open(), "{row}");
    }
}

#[test]
fn a_layer_that_asks_for_input_twice_inside_one_probe_reads_nothing_from_the_socket() {
    let probe = Arc::default();
    let transport = Holding {
        below: drained(Scripted::new(64, [b"reply"], true), &probe),
        answer: Some(Held::Twice),
    };
    let mut whole = Whole { transport, probe };
    assert!(whole.is_open());
    assert_eq!(whole.probe.load(Ordering::SeqCst), IDLE);
    assert_eq!(whole.transport.below.transport.reads.len(), 1);
    assert!(whole.buffers().input().is_empty());
    assert!(whole.await_input(within(WAIT)).unwrap());
    assert_eq!(whole.buffers().input(), b"reply");
}

#[test]
fn a_handshake_error_names_the_certificate_fault_or_the_alert_rustls_gave_it() {
    use rustls::pki_types::ServerName;
    use rustls::{AlertDescription, CertificateError, Error};
    let certificate = Error::InvalidCertificate;
    let another = CertificateError::NotValidForNameContext {
        expected: ServerName::try_from("store.invalid").unwrap(),
        presented: Vec::new(),
    };
    let cases = [
        (
            certificate(CertificateError::UnknownIssuer),
            Step::UnknownIssuer,
        ),
        (certificate(CertificateError::Expired), Step::Expired),
        (
            certificate(CertificateError::NotValidYet),
            Step::NotValidYet,
        ),
        (
            certificate(CertificateError::NotValidForName),
            Step::NotValidForName,
        ),
        (certificate(another), Step::NotValidForName),
        (
            certificate(CertificateError::BadSignature),
            Step::BadCertificate,
        ),
        (
            Error::AlertReceived(AlertDescription::HandshakeFailure),
            Step::Alert(40),
        ),
        (
            Error::AlertReceived(AlertDescription::UnknownCA),
            Step::Alert(48),
        ),
        (Error::NoCertificatesPresented, Step::Handshake),
    ];
    let step = |error: ureq::Error| match mark(Step::Handshake, error) {
        ureq::Error::Io(error) => (unsent_step(&error), error.kind()),
        other => panic!("a marked error is an I/O error: {other}"),
    };
    for (refusal, named) in cases {
        let text = refusal.to_string();
        let error = io::Error::new(io::ErrorKind::InvalidData, refusal);
        let marked = step(ureq::Error::Io(error));
        assert_eq!(marked, (Some(named), io::ErrorKind::InvalidData), "{text}");
    }
    let closed = io::Error::from(io::ErrorKind::UnexpectedEof);
    assert_eq!(
        step(ureq::Error::Io(closed)),
        (Some(Step::Handshake), io::ErrorKind::UnexpectedEof)
    );
    assert_eq!(
        step(ureq::Error::Timeout(Timeout::Connect)),
        (Some(Step::Handshake), io::ErrorKind::TimedOut)
    );
}
