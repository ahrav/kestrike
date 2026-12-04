//! [`Host::check_wc`] and each round of [`Host::opened`] join every thread
//! they start before they go on, and [`joined`], which joins for both, does
//! so ahead of a panic of the calling thread's own share.
//!
//! A scoped thread's handle that drops unjoined detaches the thread, and the
//! C library's detach reads the thread's descriptor after it has published
//! the detached state, while a thread that is exiting may free that
//! descriptor. A joined thread has exited before the join returns, so no
//! detach runs beside its exit. The cases assert the order a join gives:
//! every thread a call started has exited once the call has its threads
//! behind it. The ring-pass case of `bind::identity_tests` starts its short
//! threads through [`burst`], and a case holds a burst to the same order.
//!
//! Each case loops its call from [`CALLERS`] threads at once, since the
//! hazard is one of threads exiting beside others that start and end
//! threads. Each caller counts the threads it starts and their exits
//! through a seccomp filter ([`watched`]) whose notifications a thread of
//! the test answers ([`answer`]). That thread also holds an exit for
//! [`HELD`], so a call that does not wait for a thread's exit reads on while
//! the thread is still held and finds the count of exits short.
//!
//! Each case runs its body in a fresh child of the test executable that
//! runs only that case ([`in_a_child`]). The child reports each call it
//! finished, and the case kills a child that has reported nothing for
//! [`SILENCE`]. `PR_SET_NO_NEW_PRIVS` and a seccomp
//! filter last for a thread's life, and a filtered thread whose listener
//! closed cannot end: its `exit` fails with `ENOSYS`, and the C library's
//! thread exit calls it again without end. In the child, the filters, the
//! held exits and a fault of an answering thread end with the child's
//! process.
//!
//! [`Host::opened`] has no answer outside the initial user namespace, so
//! the walk's case has no premise in a process that started in another
//! one: there it reports that it did not run and asserts nothing.
//!
//! A case's assertion waits on events alone: an exit is counted before the
//! kernel lets it go on, and a join returns after it. Of the host a case
//! rests on the seccomp listener [`watched`] asserts, the walk's on the
//! initial user namespace, and each on two things more. The host starts
//! each thread a call asks for: a start it refuses is counted from its
//! report and has no exit, and the walk then has no answer. And no one
//! call of a case takes longer than [`SILENCE`], whatever the load; how
//! long the whole case takes is not bounded.

use std::array;
use std::collections::VecDeque;
use std::fs;
use std::mem;
use std::num::NonZero;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use super::fixture::{Fixture, INITIAL_USERNS, SRCVERSION};
use super::host::Host;
use super::identity_tests::{BURST, burst};
use super::joined_threads::joined;
use super::walk::WALKERS;
use super::wc::{HELPERS, WcModule, sha256};
use crate::exact_child::{self, ExactChild};

/// How long a case's child may write no report before the case takes it
/// for stalled. The child reports that it entered the case's body and each
/// call a caller finished; on an idle host two reports lie under a second
/// apart.
const SILENCE: Duration = Duration::from_secs(60);

/// The threads that loop a call at once.
const CALLERS: usize = 4;

/// How long an exit is held before the count takes it. A call that did
/// not wait for the exit reads the count well inside this span.
const HELD: Duration = Duration::from_millis(5);

/// How long [`answer`] goes on waiting for a thread it counted started,
/// once the caller has exited, before it takes the start for one that
/// failed.
const STRAGGLER: Duration = Duration::from_millis(500);

/// The threads one caller started and those of them that have exited.
#[derive(Default)]
struct Threads {
    started: AtomicUsize,
    exited: AtomicUsize,
}

impl Threads {
    fn started(&self) -> usize {
        self.started.load(Ordering::SeqCst)
    }

    fn exited(&self) -> usize {
        self.exited.load(Ordering::SeqCst)
    }
}

/// A caller's seccomp listener and the caller's thread ID.
type Watch = (OwnedFd, u32);

/// Puts the calling thread, and every thread it starts from here on, under
/// a seccomp filter that reports each `clone`, `clone3` and `exit` system
/// call to the listener returned, with the calling thread's ID. The kernel
/// copies a thread's filter to each thread it starts, and holds a reported
/// call until the listener's reader answers it.
fn watched() -> Watch {
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: code as u16,
        jt: 0,
        jf: 0,
        k,
    };
    let reported = |call: libc::c_long, jt: u8| libc::sock_filter {
        code: (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16,
        jt,
        jf: 0,
        k: call as u32,
    };
    // The system call's number is the first word of `seccomp_data`.
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
        reported(libc::SYS_exit, 3),
        reported(libc::SYS_clone3, 2),
        reported(libc::SYS_clone, 1),
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, libc::SECCOMP_RET_USER_NOTIF),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    // SAFETY: `PR_SET_NO_NEW_PRIVS` and `gettid` take no memory arguments,
    // and the kernel copies the filter `program` points at during the call.
    let (unprivileged, listener, caller) = unsafe {
        (
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0),
            libc::syscall(
                libc::SYS_seccomp,
                libc::SECCOMP_SET_MODE_FILTER,
                libc::SECCOMP_FILTER_FLAG_NEW_LISTENER,
                &raw const program,
            ),
            libc::gettid(),
        )
    };
    assert!(
        unprivileged == 0 && listener >= 0,
        "premise: this thread installs a seccomp filter with a listener"
    );
    // SAFETY: a nonnegative result is a descriptor this process now owns.
    let listener = unsafe { OwnedFd::from_raw_fd(listener as i32) };
    (listener, caller as u32)
}

/// Answers the reports of the filter a caller installed, letting each call
/// go on, until the caller and every thread counted started have exited.
/// A start is answered at once. An exit is answered [`HELD`] after its
/// report, and the exits wait side by side. Each count moves just before
/// its answer: a join of a thread returns only after the kernel ended the
/// thread, so a caller that joined a thread finds its exit counted.
///
/// A start whose `clone` then failed never exits, so once the caller has
/// exited the wait for the rest ends after [`STRAGGLER`] without a report,
/// or when the kernel reports that no filtered thread is left.
fn answer(watch: &Receiver<Watch>, threads: &Threads) {
    let Ok((listener, caller)) = watch.recv() else {
        return;
    };
    // Lets the reported call go on. The reply fails for a call a signal
    // interrupted, which the kernel reports again.
    let reply = |id: u64, counted: Option<&AtomicUsize>| {
        if let Some(counted) = counted {
            counted.fetch_add(1, Ordering::SeqCst);
        }
        let reply = libc::seccomp_notif_resp {
            id,
            val: 0,
            error: 0,
            flags: libc::SECCOMP_USER_NOTIF_FLAG_CONTINUE as u32,
        };
        // SAFETY: `reply` is one valid reply.
        let sent = unsafe {
            libc::ioctl(
                listener.as_raw_fd(),
                libc::SECCOMP_IOCTL_NOTIF_SEND,
                &raw const reply,
            )
        } == 0;
        if let Some(counted) = counted.filter(|_| !sent) {
            counted.fetch_sub(1, Ordering::SeqCst);
        }
        sent
    };
    // The exits held, each with the instant its answer is due and its thread.
    let mut exits = VecDeque::<(Instant, u64, u32)>::new();
    let (mut live, mut gone) = (1usize, false);
    while live != 0 {
        while let Some(&(_, id, thread)) = exits.front().filter(|exit| exit.0 <= Instant::now()) {
            exits.pop_front();
            let counted = (thread != caller).then_some(&threads.exited);
            if reply(id, counted) {
                live -= 1;
                gone |= thread == caller;
            }
        }
        let wait = match exits.front() {
            Some(&(due, ..)) => {
                due.saturating_duration_since(Instant::now()).as_millis() as i32 + 1
            }
            None if gone => STRAGGLER.as_millis() as i32,
            None => -1,
        };
        let mut ready = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `ready` is one valid `pollfd`.
        let polled = unsafe { libc::poll(&mut ready, 1, wait) };
        if ready.revents & libc::POLLIN == 0 {
            // No report: a held exit is due, the wait for a straggler ran
            // out, or the kernel hung up because no filtered thread is left.
            if polled > 0 || (polled == 0 && exits.is_empty()) {
                return;
            }
            continue;
        }
        // SAFETY: an all-zero report is valid, and the kernel fills it.
        let mut report: libc::seccomp_notif = unsafe { mem::zeroed() };
        // SAFETY: `report` is writable for one report.
        let read = unsafe {
            libc::ioctl(
                listener.as_raw_fd(),
                libc::SECCOMP_IOCTL_NOTIF_RECV,
                &raw mut report,
            )
        };
        if read != 0 {
            continue;
        }
        if libc::c_long::from(report.data.nr) == libc::SYS_exit {
            exits.push_back((Instant::now() + HELD, report.id, report.pid));
        } else if reply(report.id, Some(&threads.started)) {
            live += 1;
        }
    }
}

/// Runs `caller` on [`CALLERS`] [`watched`] threads at once, each with the
/// count of its own threads, joins every thread this starts and resumes the
/// first panic among them.
fn beside(caller: impl Fn(&Threads) + Sync) {
    let counts: Vec<Threads> = (0..CALLERS).map(|_| Threads::default()).collect();
    let ended: Vec<thread::Result<()>> = thread::scope(|scope| {
        let started: Vec<_> = counts
            .iter()
            .map(|threads| {
                let (watch, watching) = mpsc::channel();
                let answers = scope.spawn(move || answer(&watching, threads));
                let caller = &caller;
                let calls = scope.spawn(move || {
                    watch.send(watched()).unwrap();
                    caller(threads);
                });
                (calls, answers)
            })
            .collect();
        started
            .into_iter()
            .flat_map(|(calls, answers)| [calls.join(), answers.join()])
            .collect()
    });
    if let Some(panic) = ended.into_iter().find_map(Result::err) {
        panic::resume_unwind(panic);
    }
}

/// Runs `body` as case `id` in a fresh child of the test executable, as
/// [`exact_child::run`] does, and bounds the child's silence in place of
/// its whole run. The wait starts again at each report the child writes
/// ([`finished`]), so a host that runs every call slowly does not end a
/// child that still moves from call to call. A child that writes none for
/// [`SILENCE`] is killed.
///
/// # Panics
///
/// If the calling test's name is not `id`, if the child fails to spawn, or
/// if the child does not complete exactly one passing test after entering
/// `body`.
fn in_a_child(id: &str, body: impl FnOnce()) {
    // The child is credited for the test it entered under `id`, so a case
    // that named another case would pass on the other's body.
    assert_eq!(
        thread::current().name(),
        Some(id),
        "the test on this thread declares another ID"
    );
    if exact_child::is_child(id) {
        exact_child::report(&exact_child::entered(id));
        body();
        return;
    }
    let mut child =
        ExactChild::spawn(id, &[]).unwrap_or_else(|error| panic!("spawn {id}: {error}"));
    // Each report starts the span again. The reports end with a span that
    // held none, or with the output the child closes as it ends, which
    // leaves the child the rest of that span to exit.
    let mut until = Instant::now() + SILENCE;
    while child.next_report(until).is_some() {
        until = Instant::now() + SILENCE;
    }
    let outcome = child.finish(until);
    assert!(
        exact_child::credited(id, &outcome),
        "{id} in a fresh child: {outcome:?}"
    );
}

/// Reports to the case's parent that the calling thread finished `call` of
/// its loop.
fn finished(call: usize) {
    exact_child::report(&format!("finished {call}"));
}

/// The parent credits a case for the test its child entered under `id`,
/// so a case that named another case in `id` would pass on the other's
/// body. [`in_a_child`] refuses an `id` that is not the name of the test
/// that calls it, before it spawns a child.
#[test]
fn a_case_that_names_another_case_is_refused_before_it_spawns() {
    let refused = panic::catch_unwind(|| {
        in_a_child(
            "bind::joined_threads_tests::a_burst_beside_the_ring_pass_returns_once_each_thread_it_started_has_exited",
            || {},
        );
    })
    .expect_err("a case that named another case was credited for the other's body");
    let message = refused
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| refused.downcast_ref::<&str>().copied())
        .unwrap_or_default();
    assert!(message.contains("declares another ID"), "{message}");
}

/// The write-combining check hashes three module files here, so each call
/// starts [`HELPERS`] helpers, and a helper ends as soon as it finds the
/// queue empty. When a call returns, every helper it started has exited.
/// What the case rests on of the host stands at the head of this file.
#[test]
fn the_write_combining_check_returns_once_each_helper_it_started_has_exited() {
    in_a_child(
        "bind::joined_threads_tests::the_write_combining_check_returns_once_each_helper_it_started_has_exited",
        each_call_of_the_check_finds_its_helpers_exited,
    );
}

fn each_call_of_the_check_finds_its_helpers_exited() {
    const CALLS: usize = 12;
    let fixture = Fixture::new(512);
    let mut manifest = Fixture::manifest_of(&fixture.host);
    for (name, file) in [
        ("vfio", "/lib/vfio.ko"),
        ("vfio_pci_core", "/lib/vfio-pci-core.ko"),
    ] {
        let bytes = format!("\x7fELF {name}\0srcversion={SRCVERSION}\0");
        fixture.file(&file[1..], &bytes);
        fixture.file(
            &format!("sys/module/{name}/srcversion"),
            &format!("{SRCVERSION}\n"),
        );
        fixture.file(&format!("sys/module/{name}/initstate"), "live\n");
        manifest.modules.push(WcModule {
            name: name.into(),
            file: file.into(),
            sha256: sha256(bytes.as_bytes()),
            srcversion: SRCVERSION.into(),
        });
    }
    beside(|threads| {
        for call in 1..=CALLS {
            assert_eq!(
                fixture.host.check_wc(&manifest),
                Ok(()),
                "premise: the approved modules pass"
            );
            let (started, exited) = (threads.started(), threads.exited());
            assert_eq!(
                started,
                call * HELPERS,
                "premise: each of {call} calls started its helpers"
            );
            assert_eq!(
                exited, started,
                "call {call} of the check returned before each helper it started had exited"
            );
            finished(call);
        }
    });
}

/// The write-combining check runs its own share of the work between its
/// helpers' starts and their joins. A panic of such a share leaves
/// [`joined`], and with it the scope, only once every thread started
/// beside the share has exited: a handle the unwinding dropped would
/// detach its thread beside the thread's exit.
#[test]
fn a_panic_of_the_calling_thread_s_share_leaves_once_each_thread_beside_it_has_exited() {
    in_a_child(
        "bind::joined_threads_tests::a_panic_of_the_calling_thread_s_share_leaves_once_each_thread_beside_it_has_exited",
        each_panic_of_a_share_finds_the_threads_beside_it_exited,
    );
}

fn each_panic_of_a_share_finds_the_threads_beside_it_exited() {
    const CALLS: usize = 12;
    /// What the share panics with. `resume_unwind` raises it without the
    /// panic hook's report.
    const SHARE: &str = "the calling thread's share panics";
    beside(|threads| {
        for call in 1..=CALLS {
            let ended = panic::catch_unwind(AssertUnwindSafe(|| {
                thread::scope(|scope| {
                    let mut started: [_; HELPERS] = array::from_fn(|_| {
                        let started = thread::Builder::new().spawn_scoped(scope, || ());
                        Some(started.expect("premise: the threads start"))
                    });
                    joined::<()>(&mut started, || panic::resume_unwind(Box::new(SHARE)))
                })
            }));
            let (started, exited) = (threads.started(), threads.exited());
            assert_eq!(
                ended.map_err(|panic| panic.downcast_ref::<&str>().copied()),
                Err(Some(SHARE)),
                "premise: the share's own panic leaves the scope"
            );
            assert_eq!(
                started,
                call * HELPERS,
                "premise: each of {call} calls started its threads"
            );
            assert_eq!(
                exited, started,
                "the panic of call {call} left before each thread started beside the share had exited"
            );
            finished(call);
        }
    });
}

/// [`joined`] leaves with a panic only behind every join, and with the
/// first among them: the share's own when the share panics, and else the
/// panic of the first thread in the order of the slots. Here both threads
/// started beside the share panic in every call, and the share panics in
/// every second call.
#[test]
fn a_panic_of_a_started_thread_leaves_behind_the_share_s_once_each_thread_has_exited() {
    in_a_child(
        "bind::joined_threads_tests::a_panic_of_a_started_thread_leaves_behind_the_share_s_once_each_thread_has_exited",
        each_panic_of_a_thread_leaves_in_its_order_with_the_threads_exited,
    );
}

fn each_panic_of_a_thread_leaves_in_its_order_with_the_threads_exited() {
    const CALLS: usize = 12;
    /// What the threads and the share panic with. `resume_unwind` raises
    /// each without the panic hook's report.
    const FIRST: &str = "the thread of the first slot panics";
    const SECOND: &str = "the thread of the second slot panics";
    const SHARE: &str = "the calling thread's share panics";
    beside(|threads| {
        for call in 1..=CALLS {
            let share_panics = call % 2 == 0;
            let ended = panic::catch_unwind(AssertUnwindSafe(|| {
                thread::scope(|scope| {
                    let mut started = [FIRST, SECOND].map(|panic| {
                        let started = thread::Builder::new()
                            .spawn_scoped(scope, move || panic::resume_unwind(Box::new(panic)));
                        Some(started.expect("premise: the threads start"))
                    });
                    joined(&mut started, || {
                        if share_panics {
                            panic::resume_unwind(Box::new(SHARE));
                        }
                    });
                })
            }));
            let (started, exited) = (threads.started(), threads.exited());
            assert_eq!(
                ended.map_err(|panic| panic.downcast_ref::<&str>().copied()),
                Err(Some(if share_panics { SHARE } else { FIRST })),
                "call {call} left with another panic than the share's, or else the first slot's thread's"
            );
            assert_eq!(
                started,
                call * 2,
                "premise: each of {call} calls started its threads"
            );
            assert_eq!(
                exited, started,
                "the panic of call {call} left before each thread started beside the share had exited"
            );
            finished(call);
        }
    });
}

/// A walk over four processes makes one round that queues them, and that
/// round starts one walker per processor, up to [`WALKERS`], and so does
/// the closing pass behind the rounds. Only the walkers call the matcher.
/// When a walker of the closing pass calls it, every walker the round
/// started has exited, and when the walk returns, so has every walker of
/// the closing pass. What the case rests on of the host stands at the
/// head of this file.
#[test]
fn a_round_of_the_walk_ends_once_each_walker_it_started_has_exited() {
    in_a_child(
        "bind::joined_threads_tests::a_round_of_the_walk_ends_once_each_walker_it_started_has_exited",
        each_round_of_the_walk_finds_its_walkers_exited,
    );
}

fn each_round_of_the_walk_finds_its_walkers_exited() {
    const WALKS: usize = 3;
    // The inode the kernel gives the initial user namespace's file. The
    // fixture's table names this process's own namespace, and a walk
    // started in any other has no answer.
    if fs::metadata(INITIAL_USERNS).unwrap().ino() != 0xEFFF_FFFD {
        eprintln!("not run: this test started outside the initial user namespace");
        return;
    }
    let fixture = Fixture::new(4096);
    let target = fixture.host.dev.join("held");
    fs::write(&target, "").unwrap();
    for pid in 500..504 {
        fixture.open(pid, &target);
    }
    let node = Host::node(&target).unwrap();
    let walkers = thread::available_parallelism()
        .map_or(1, NonZero::get)
        .min(WALKERS);
    beside(|threads| {
        for walk in 1..=WALKS {
            // The fewest exits a walker of the closing pass found at a call
            // of the matcher: a call made once more threads had started
            // than the walk's one round starts.
            let round = (walk - 1) * 2 * walkers + walkers;
            let fewest = AtomicUsize::new(usize::MAX);
            let answer = fixture.host.opened(|_| {
                let (started, exited) = (threads.started(), threads.exited());
                if started > round {
                    fewest.fetch_min(exited, Ordering::SeqCst);
                }
                true
            });
            assert_eq!(answer, Some(vec![node]), "premise: the walk answers");
            let fewest = fewest.into_inner();
            assert_ne!(
                fewest,
                usize::MAX,
                "premise: a walker of the closing pass reads a table"
            );
            assert!(
                fewest >= round,
                "the round of walk {walk} ended before each walker it started had exited: \
                 {fewest} of {round} exits"
            );
            assert_eq!(
                threads.started(),
                walk * 2 * walkers,
                "premise: the round and the closing pass of each of {walk} walks started their \
                 walkers"
            );
            assert_eq!(
                threads.exited(),
                threads.started(),
                "walk {walk} returned before each walker it started had exited"
            );
            finished(walk);
        }
    });
}

/// The ring-pass case of `bind::identity_tests` makes its pass beside
/// threads that start [`BURST`] short threads at a time, each time through
/// [`burst`]. When a burst returns, every thread it started has exited: a
/// handle of one that dropped unjoined would detach its thread beside the
/// thread's exit.
#[test]
fn a_burst_beside_the_ring_pass_returns_once_each_thread_it_started_has_exited() {
    in_a_child(
        "bind::joined_threads_tests::a_burst_beside_the_ring_pass_returns_once_each_thread_it_started_has_exited",
        each_burst_finds_its_threads_exited,
    );
}

fn each_burst_finds_its_threads_exited() {
    const CALLS: usize = 12;
    beside(|threads| {
        for call in 1..=CALLS {
            burst();
            let (started, exited) = (threads.started(), threads.exited());
            assert_eq!(
                started,
                call * BURST,
                "premise: each of {call} bursts started its threads"
            );
            assert_eq!(
                exited, started,
                "burst {call} returned before each thread it started had exited"
            );
            finished(call);
        }
    });
}
