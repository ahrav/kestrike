//! `Lookup` tests call `wait` with a timeout of their own and a resolver
//! that answers late or never. A case that holds a helper's start arms the
//! calling thread's next thread start (`starts`). A case that leaves a
//! thread in a slow exit runs in a child process, the test executable
//! again, so that no other case's drop waits for that thread.

use std::cell::RefCell;
use std::fs;
use std::io;
use std::net::SocketAddr;
use std::panic;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use ureq::Timeout;
use ureq::unversioned::transport::{NextTimeout, time};

use super::{LOOKUPS, Lookup};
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

static KEPT_LOOKUPS: AtomicUsize = AtomicUsize::new(0);

fn kept_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    KEPT_LOOKUPS.fetch_add(1, Ordering::SeqCst);
    Ok(vec![local()])
}

/// KEPT-ANSWER: the second send for a target inside the kept age takes the
/// recorded addresses and runs no lookup, and a send for another target
/// runs one.
#[test]
fn a_send_inside_the_kept_age_takes_the_kept_answer_and_runs_no_lookup() {
    let lookup = Lookup::aged(
        kept_lookup,
        Duration::from_secs(600),
        Duration::from_secs(600),
    );
    let timeout = Duration::from_secs(1);
    for _ in 0..3 {
        let found = lookup.found("kept.invalid:80".to_owned(), within(timeout));
        assert_eq!(outcome(found), Ok(vec![local()]));
    }
    assert_eq!(KEPT_LOOKUPS.load(Ordering::SeqCst), 1);
    let found = lookup.found("another.invalid:80".to_owned(), within(timeout));
    assert_eq!(outcome(found), Ok(vec![local()]));
    assert_eq!(KEPT_LOOKUPS.load(Ordering::SeqCst), 2);
}

static AGED_LOOKUPS: AtomicUsize = AtomicUsize::new(0);

fn aged_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    AGED_LOOKUPS.fetch_add(1, Ordering::SeqCst);
    Ok(vec![local()])
}

/// A kept answer at the kept age serves no send: with a kept age of zero
/// each send waits for a lookup of its own.
#[test]
fn a_send_at_the_kept_age_waits_for_a_lookup() {
    let lookup = Lookup::aged(aged_lookup, Duration::from_secs(600), Duration::ZERO);
    for sends in 1..=3 {
        let found = lookup.found("aged.invalid:80".to_owned(), within(Duration::from_secs(1)));
        assert_eq!(outcome(found), Ok(vec![local()]));
        assert_eq!(AGED_LOOKUPS.load(Ordering::SeqCst), sends);
    }
}

static LATE_LOOKUPS: AtomicUsize = AtomicUsize::new(0);
static LATE_RELEASED: AtomicBool = AtomicBool::new(false);

/// The first lookup answers once `LATE_RELEASED` is set, and every later
/// one fails.
fn late_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    if LATE_LOOKUPS.fetch_add(1, Ordering::SeqCst) > 0 {
        return Err(io::ErrorKind::NotFound.into());
    }
    assert!(eventually(|| LATE_RELEASED.load(Ordering::SeqCst)));
    Ok(vec![local()])
}

/// KEPT-ANSWER: a helper records its answer where the call that started it
/// has returned. The first send ends at its 50 ms timeout while its lookup
/// is held. Every later lookup fails, so the addresses a later send takes
/// are the ones the first lookup returned behind its caller's timeout.
#[test]
fn an_answer_behind_its_callers_timeout_serves_a_later_send() {
    let lookup = Lookup::aged(
        late_lookup,
        Duration::from_secs(600),
        Duration::from_secs(600),
    );
    let send = || {
        outcome(lookup.found(
            "late.invalid:80".to_owned(),
            within(Duration::from_millis(50)),
        ))
    };
    assert_eq!(send(), Err(io::ErrorKind::TimedOut));
    LATE_RELEASED.store(true, Ordering::SeqCst);
    assert!(eventually(|| send() == Ok(vec![local()])));
}

static RENEWED_LOOKUPS: AtomicUsize = AtomicUsize::new(0);
static RENEWED_RELEASED: AtomicBool = AtomicBool::new(false);

/// The first lookup answers `local()` at once. Every later one answers
/// `other()` once `RENEWED_RELEASED` is set.
fn renewed_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    if RENEWED_LOOKUPS.fetch_add(1, Ordering::SeqCst) == 0 {
        return Ok(vec![local()]);
    }
    assert!(eventually(|| RENEWED_RELEASED.load(Ordering::SeqCst)));
    Ok(vec![other()])
}

/// KEPT-ANSWER: from the renewal age a send takes the kept addresses with
/// no wait and one lookup renews them. With a renewal age of zero the
/// second send starts the renewing lookup, which is held: that send and
/// three more return the first answer inside their 50 ms, and the held
/// lookup is the only one beside the first. Once the renewing lookup
/// returns, a send takes its addresses.
#[test]
fn from_the_renewal_age_one_lookup_renews_the_kept_answer_while_it_serves() {
    let lookup = Lookup::aged(renewed_lookup, Duration::ZERO, Duration::from_secs(600));
    let send = || {
        outcome(lookup.found(
            "renewed.invalid:80".to_owned(),
            within(Duration::from_millis(50)),
        ))
    };
    assert_eq!(send(), Ok(vec![local()]));
    for _ in 0..4 {
        assert_eq!(send(), Ok(vec![local()]));
    }
    assert!(eventually(|| RENEWED_LOOKUPS.load(Ordering::SeqCst) == 2));
    assert_eq!(send(), Ok(vec![local()]));
    assert_eq!(RENEWED_LOOKUPS.load(Ordering::SeqCst), 2);
    RENEWED_RELEASED.store(true, Ordering::SeqCst);
    assert!(eventually(|| send() == Ok(vec![other()])));
}

static FAILING_LOOKUPS: AtomicUsize = AtomicUsize::new(0);

/// The first lookup answers and every later one fails.
fn failing_lookup(_: &str) -> io::Result<Vec<SocketAddr>> {
    if FAILING_LOOKUPS.fetch_add(1, Ordering::SeqCst) == 0 {
        return Ok(vec![local()]);
    }
    Err(io::ErrorKind::NotFound.into())
}

/// A renewing lookup that fails leaves the kept answer in place and clears
/// the renewing mark: each send takes the first answer, and the failed
/// renewals keep coming, one behind the other.
#[test]
fn a_renewal_that_fails_leaves_the_kept_answer_and_is_made_again() {
    let lookup = Lookup::aged(failing_lookup, Duration::ZERO, Duration::from_secs(600));
    let send = || {
        outcome(lookup.found(
            "failing.invalid:80".to_owned(),
            within(Duration::from_secs(1)),
        ))
    };
    assert_eq!(send(), Ok(vec![local()]));
    assert!(eventually(|| {
        assert_eq!(send(), Ok(vec![local()]));
        FAILING_LOOKUPS.load(Ordering::SeqCst) >= 4
    }));
}
