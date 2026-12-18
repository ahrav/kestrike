//! The handle's lock over real threads and the production timer: callers on several threads each read their own terminals from one polling thread, a wait returns at its deadline while no polling thread runs, a stop and a cancel wake every waiter, a cancel wakes the polling thread, the instants a turn publishes stand in order, and one request's path through the lock leaves its thread's allocation count unchanged.
//!
//! Every case bounds its waits: a deadline far above the case's own run time stands where a wake must come first, so a lost wake fails the case's time bound and does not hang it.

use std::sync::{Arc, Condvar, MutexGuard, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::lock::{Monotonic, Refused, Report, Shared, Timer};
use crate::net::driver::table::{Done, Table, Taken, Ticket, Work};
use crate::net::driver::{Limits, Outcome, Refusal, Request, Terminal};

const LIMITS: Limits = Limits {
    metadata_cap: 4,
    body_cap: 12,
};

const KEY: [u8; 32] = [3; 32];

/// A deadline no case reaches: one minute, in microseconds.
const FAR_US: u64 = 60_000_000;

/// The time a case's wakes must arrive within.
const PROMPT: Duration = Duration::from_secs(20);

/// A timed wait may return up to five seconds after its deadline.
const OVERDUE_US: u64 = 5_000_000;

type Lock = Arc<Shared<Monotonic>>;

fn lock(entries: u32) -> Lock {
    Arc::new(Shared::new(Table::new(entries, LIMITS), Monotonic::start()))
}

/// A get marked `marker` whose deadline is `wait_us` after the call.
fn get(lock: &Lock, marker: u64, wait_us: u64) -> Result<Ticket, Refused> {
    let deadline_us = lock.now_us() + wait_us;
    let submitted = lock.submit(KEY, Request::Get, marker, deadline_us)?;
    assert!(submitted.attempted_us < deadline_us);
    Ok(submitted.ticket)
}

/// If at least `wait_us` elapses between the clock read and the submission, `submit` returns `Refusal::Invalid` and `get_due` retries with a fresh deadline.
fn get_due(lock: &Lock, marker: u64, wait_us: u64) -> (Ticket, u64) {
    loop {
        let deadline_us = lock.now_us() + wait_us;
        match lock.submit(KEY, Request::Get, marker, deadline_us) {
            Ok(submitted) => return (submitted.ticket, deadline_us),
            Err(refused) => assert_eq!(refused.cause, Refusal::Invalid),
        }
    }
}

fn done(taken: Taken) -> Done {
    match taken {
        Taken::Done(done) => done,
        other => panic!("the wait ends with a terminal: {other:?}"),
    }
}

/// A polling thread that answers every request it starts `Complete` in the turn that took it, and ends once admission is closed. It sleeps a minute between turns, so only a signal brings its next turn in time.
fn polling(lock: &Lock) -> JoinHandle<()> {
    let lock = Arc::clone(lock);
    thread::spawn(move || {
        let (mut work, mut reports) = (Vec::with_capacity(16), Vec::new());
        loop {
            let (now_us, closed) = lock.drain(&mut work);
            for next in work.drain(..) {
                let Work::Start { started, submit } = next else {
                    continue;
                };
                assert!(
                    submit.attempted_us <= now_us,
                    "a turn's time is at or after the attempt of each request it starts"
                );
                let terminal = Terminal::of(submit, Outcome::Complete, now_us);
                reports.push(Report::Admitted {
                    started,
                    admitted_us: now_us,
                });
                reports.push(Report::Ended { started, terminal });
                reports.push(Report::Retired { started });
            }
            lock.publish(&mut reports);
            if closed {
                return;
            }
            lock.idle(now_us + FAR_US);
        }
    })
}

/// Four threads each submit 25 gets through one lock and read, for each, the terminal of their own request once, with its instants in order; the table ends with no entry in use and no late result.
#[test]
fn four_threads_each_read_their_own_terminals_from_one_polling_thread() {
    let lock = lock(4);
    let polling = polling(&lock);
    let began = Instant::now();
    let callers: Vec<_> = (0..4u64)
        .map(|caller| {
            let lock = Arc::clone(&lock);
            thread::spawn(move || {
                for request in 0..25 {
                    let marker = caller * 100 + request;
                    // An entry is free again only behind the polling thread's report, so a full table is tried again.
                    let ticket = loop {
                        match get(&lock, marker, FAR_US) {
                            Ok(ticket) => break ticket,
                            Err(refused) => assert_eq!(refused.cause, Refusal::Busy),
                        }
                        thread::yield_now();
                    };
                    let read = done(lock.wait(ticket));
                    let terminal = read.terminal();
                    assert_eq!(
                        (terminal.outcome, terminal.intended_us),
                        (Outcome::Complete, marker)
                    );
                    assert!(
                        terminal.attempted_us <= terminal.decided_us
                            && terminal.decided_us <= read.end_us(),
                        "the instants stand in order"
                    );
                    assert!(matches!(lock.take(ticket), Taken::Gone));
                    lock.release(read);
                }
            })
        })
        .collect();
    for caller in callers {
        caller.join().unwrap();
    }
    lock.close();
    polling.join().unwrap();
    assert!(
        began.elapsed() < PROMPT,
        "each submit and the close woke the polling thread"
    );
    let counters = lock.counters();
    assert_eq!((counters.entries_in_use, counters.late_results), (0, 0));
}

/// While polling is stalled, a submit returns even when the table is full. Each wait returns `Expired` with its own clock stamp satisfying `deadline_us <= decided_us < deadline_us + OVERDUE_US`. The first drain expires the queued request past its deadline with both stamps at the drain's time, and the lock drops and counts the `Complete` published after a cancel.
#[test]
fn a_wait_returns_expired_at_its_deadline_while_the_polling_side_is_stalled() {
    let lock = lock(3);
    let waiters: Vec<_> = (0..3u64)
        .map(|marker| {
            let lock = Arc::clone(&lock);
            thread::spawn(move || {
                let (ticket, deadline_us) = get_due(&lock, marker, 20_000);
                let expired = done(lock.wait(ticket));
                // The caller's own clock, read right behind the wait's return: it bounds when the wait came back, where the stamps are the lock's own.
                let returned_us = lock.now_us();
                let terminal = expired.terminal();
                assert_eq!(
                    (terminal.outcome, terminal.intended_us, terminal.admitted_us),
                    (Outcome::Expired, marker, None)
                );
                assert!(
                    deadline_us <= terminal.decided_us
                        && terminal.decided_us == expired.end_us()
                        && expired.end_us() <= returned_us,
                    "the stamp is the wait's own clock read at or after the deadline"
                );
                assert!(
                    returned_us - deadline_us < OVERDUE_US,
                    "the timed wait returned {} microseconds past its deadline",
                    returned_us - deadline_us
                );
                lock.release(expired);
            })
        })
        .collect();
    for waiter in waiters {
        waiter.join().unwrap();
    }
    let counters = lock.counters();
    assert_eq!((counters.entries_in_use, counters.busy), (0, 0));
    let held: Vec<_> = (0..3).map(|_| lock.lend().unwrap()).collect();
    let refused = get(&lock, 9, FAR_US).unwrap_err();
    assert_eq!(refused.cause, Refusal::Busy, "a full table answers at once");
    assert_eq!(lock.counters().busy, 1);
    held.into_iter().for_each(|lent| lock.unlend(lent));

    let (late, late_us) = get_due(&lock, 10, 50_000);
    let mut work = Vec::new();
    thread::sleep(Duration::from_millis(60));
    let started = get(&lock, 11, FAR_US).unwrap();
    let (now_us, _) = lock.drain(&mut work);
    assert_eq!(work.len(), 1, "the request past its deadline never starts");
    let expired = done(lock.take(late));
    assert_eq!(
        (
            expired.terminal().outcome,
            expired.terminal().decided_us,
            expired.end_us()
        ),
        (Outcome::Expired, now_us, now_us),
        "the drain stamps the expiry it writes with its turn's time"
    );
    assert!(late_us <= now_us, "the turn came behind the deadline");
    lock.release(expired);
    let Some(Work::Start {
        started: key,
        submit,
    }) = work.pop()
    else {
        panic!("the live request starts");
    };
    assert!(lock.cancel(started));
    let terminal = Terminal::of(submit, Outcome::Complete, now_us);
    lock.publish(&mut vec![Report::Ended {
        started: key,
        terminal,
    }]);
    assert!(matches!(lock.take(started), Taken::Gone));
    assert_eq!(lock.counters().late_results, 1);
}

/// A start the polling thread hands back waits in its entry again: the polling thread's sleep returns at once, and the next drain gives the request out under the same key with its own buffer. A start whose admission was reported is the driver's: the lock hands its submit back whole, and the request ends with the terminal the polling thread then publishes.
#[test]
fn a_start_handed_back_is_given_out_again_and_an_admitted_one_is_refused() {
    let lock = lock(1);
    let ticket = get(&lock, 7, FAR_US).unwrap();
    let mut work = Vec::with_capacity(2);
    lock.drain(&mut work);
    let Some(Work::Start { started, submit }) = work.pop() else {
        panic!("the request starts");
    };
    let home = submit.buffer.as_ptr();
    assert!(lock.unstarted(started, submit).is_ok());
    assert!(
        matches!(lock.take(ticket), Taken::Pending { .. }),
        "the request waits under its own ticket"
    );
    let began = Instant::now();
    lock.idle(lock.now_us() + FAR_US);
    assert!(began.elapsed() < PROMPT, "the returned request is work");

    let (now_us, _) = lock.drain(&mut work);
    let Some(Work::Start {
        started: again,
        submit,
    }) = work.pop()
    else {
        panic!("the returned request starts again");
    };
    assert_eq!(
        (again, submit.intended_us, submit.buffer.as_ptr()),
        (started, 7, home),
        "under the same key, with its own buffer"
    );

    let admitted = Report::Admitted {
        started,
        admitted_us: now_us,
    };
    assert_eq!(lock.publish(&mut vec![admitted]), 0);
    let submit = (lock.unstarted(started, submit)).expect_err("an admitted start is the driver's");
    assert_eq!(
        (submit.intended_us, submit.buffer.as_ptr()),
        (7, home),
        "the submit comes back whole"
    );
    let terminal = Terminal::of(submit, Outcome::Complete, now_us);
    assert_eq!(
        lock.publish(&mut vec![Report::Ended { started, terminal }]),
        0
    );
    let read = done(lock.wait(ticket));
    assert_eq!(
        read.terminal().outcome,
        Outcome::Complete,
        "the request ends with the polling thread's own terminal"
    );
    lock.release(read);
}

/// A REFUSED REPORT COMES BACK WHOLE: a terminal reported under a key that names no request its entry holds, and a retirement no entry owes, stay in the reports with the refused count, the terminal with the buffer it carries, while the admission beside them is consumed. Reported again under its right key the same terminal is the request's own, its retirement frees the entry, and the entry's one buffer is lent again: nothing was lost in the refused call.
#[test]
fn a_refused_report_comes_back_whole_and_its_terminal_publishes_under_its_right_key() {
    let lock = lock(1);
    let ticket = get(&lock, 9, FAR_US).unwrap();
    let mut work = Vec::new();
    let (now_us, _) = lock.drain(&mut work);
    let Some(Work::Start { started, submit }) = work.pop() else {
        panic!("the turn starts the request");
    };
    let home = submit.buffer.as_ptr();
    let stale = crate::net::driver::table::Started {
        generation: started.generation + 1,
        ..started
    };
    let terminal = Terminal::of(submit, Outcome::Complete, now_us);
    let admitted = Report::Admitted {
        started,
        admitted_us: now_us,
    };
    let mut reports = Vec::with_capacity(3);
    reports.extend([
        admitted,
        Report::Ended {
            started: stale,
            terminal,
        },
        Report::Retired { started: stale },
    ]);
    let (before, room) = (crate::instrument::allocations(), reports.capacity());
    assert_eq!(lock.publish(&mut reports), 2, "the table refused two");
    assert_eq!(
        (crate::instrument::allocations(), reports.capacity()),
        (before, room),
        "the section allocated nothing"
    );
    assert!(
        matches!(lock.take(ticket), Taken::Pending { .. }),
        "the request has no terminal yet"
    );
    let mut back = reports.drain(..);
    let (
        Some(Report::Ended {
            started: key,
            terminal,
        }),
        Some(Report::Retired { started: retired }),
    ) = (back.next(), back.next())
    else {
        panic!("the refused terminal and the refused retirement come back, in order");
    };
    assert!(back.next().is_none(), "the admission was consumed");
    drop(back);
    assert_eq!((key, retired), (stale, stale));
    assert_eq!(
        (terminal.outcome, terminal.intended_us),
        (Outcome::Complete, 9)
    );
    reports.extend([
        Report::Ended { started, terminal },
        Report::Retired { started },
    ]);
    assert_eq!(lock.publish(&mut reports), 0, "under its right key");
    assert!(reports.is_empty());
    let read = done(lock.wait(ticket));
    assert_eq!(read.terminal().outcome, Outcome::Complete);
    lock.release(read);
    assert_eq!(lock.counters().entries_in_use, 0);
    let mut lent = lock.lend().expect("the entry serves again");
    assert_eq!(
        lent.buffer().as_ptr(),
        home,
        "with the one buffer it was started with"
    );
    lock.unlend(lent);
}

/// A REFUSED REPORT COMES BACK WHOLE, over two entries whose live keys the polling side transposed: each terminal reported under the other request's key is refused for the buffer it carries and comes back with that buffer, and reported under its own key each ends its own request, both entries retire, and both are lent again with the buffers they were started with.
#[test]
fn two_terminals_under_each_other_s_live_keys_come_back_and_each_entry_serves_again() {
    let lock = lock(2);
    let tickets = [5, 6].map(|marker| get(&lock, marker, FAR_US).unwrap());
    let mut work = Vec::new();
    let (now_us, _) = lock.drain(&mut work);
    let mut starts = work.into_iter().map(|work| {
        let Work::Start { started, submit } = work else {
            panic!("the turn starts both requests");
        };
        (started, submit)
    });
    let (Some((first, one)), Some((second, other)), None) =
        (starts.next(), starts.next(), starts.next())
    else {
        panic!("the turn starts both requests");
    };
    let homes = [one.buffer.as_ptr(), other.buffer.as_ptr()];
    assert!(!one.buffer.is_empty(), "the entries' buffers hold bytes");
    let mut reports = Vec::with_capacity(4);
    reports.extend([
        Report::Ended {
            started: second,
            terminal: Terminal::of(one, Outcome::Complete, now_us),
        },
        Report::Ended {
            started: first,
            terminal: Terminal::of(other, Outcome::Complete, now_us),
        },
    ]);
    assert_eq!(lock.publish(&mut reports), 2, "the table refused both");
    for ticket in tickets {
        assert!(
            matches!(lock.take(ticket), Taken::Pending { .. }),
            "neither request has a terminal yet"
        );
    }
    let mut back = reports.drain(..);
    let (
        Some(Report::Ended {
            started: under_second,
            terminal: one,
        }),
        Some(Report::Ended {
            started: under_first,
            terminal: other,
        }),
        None,
    ) = (back.next(), back.next(), back.next())
    else {
        panic!("both refused terminals come back, in order");
    };
    drop(back);
    assert_eq!((under_second, under_first), (second, first));
    assert_eq!((one.intended_us, other.intended_us), (5, 6));
    reports.extend([
        Report::Ended {
            started: first,
            terminal: one,
        },
        Report::Ended {
            started: second,
            terminal: other,
        },
        Report::Retired { started: first },
        Report::Retired { started: second },
    ]);
    assert_eq!(lock.publish(&mut reports), 0, "each under its own key");
    assert!(reports.is_empty());
    for (ticket, marker) in tickets.into_iter().zip([5, 6]) {
        let read = done(lock.wait(ticket));
        let terminal = read.terminal();
        assert_eq!(
            (terminal.outcome, terminal.intended_us),
            (Outcome::Complete, marker),
            "each request reads its own terminal"
        );
        lock.release(read);
    }
    assert_eq!(lock.counters().entries_in_use, 0);
    let mut lent = [(); 2].map(|()| lock.lend().expect("both entries serve again"));
    let mut again = lent.each_mut().map(|lent| lent.buffer().as_ptr());
    again.sort_unstable();
    let mut homes = homes;
    homes.sort_unstable();
    assert_eq!(again, homes, "with the buffers they were started with");
    for lent in lent {
        lock.unlend(lent);
    }
}

/// A stop wakes every waiter: each pending request is read `Stopped` by exactly one of its waiters, with the stop's clock read, and every later call is refused `Stopped`.
#[test]
fn a_stop_wakes_every_waiter_and_ends_each_request_stopped_once() {
    let lock = lock(3);
    let tickets: Vec<_> = (0..3)
        .map(|marker| get(&lock, marker, FAR_US).unwrap())
        .collect();
    // Two waiters stand on the first ticket, one on each other.
    let waiters: Vec<_> = [0, 0, 1, 2]
        .into_iter()
        .map(|at| {
            let (lock, ticket) = (Arc::clone(&lock), tickets[at]);
            thread::spawn(move || match lock.wait(ticket) {
                Taken::Done(stopped) => {
                    let terminal = stopped.terminal();
                    assert_eq!(terminal.outcome, Outcome::Stopped);
                    assert!(terminal.attempted_us <= terminal.decided_us);
                    assert_eq!(terminal.decided_us, stopped.end_us());
                    Some(ticket)
                }
                Taken::Gone => None,
                Taken::Pending { .. } => panic!("a wait never answers pending"),
            })
        })
        .collect();
    thread::sleep(Duration::from_millis(20));
    let began = Instant::now();
    lock.close();
    lock.stop();
    let mut read: Vec<_> = waiters
        .into_iter()
        .filter_map(|waiter| waiter.join().unwrap())
        .collect();
    assert!(began.elapsed() < PROMPT, "the stop woke every waiter");
    read.sort_by_key(|ticket| ticket.entry);
    assert_eq!(read, tickets, "each request is read stopped once");
    assert_eq!(get(&lock, 9, FAR_US).unwrap_err().cause, Refusal::Stopped);
    assert_eq!(lock.lend().unwrap_err().cause, Refusal::Stopped);
}

/// A cancel wakes the waiters of its ticket, which read `Gone`, and a second cancel finds nothing.
#[test]
fn a_cancel_wakes_its_ticket_s_waiters_with_gone() {
    let lock = lock(1);
    let ticket = get(&lock, 1, FAR_US).unwrap();
    let waiter = {
        let lock = Arc::clone(&lock);
        thread::spawn(move || matches!(lock.wait(ticket), Taken::Gone))
    };
    thread::sleep(Duration::from_millis(20));
    let began = Instant::now();
    assert!(lock.cancel(ticket));
    assert!(waiter.join().unwrap(), "the waiter reads gone");
    assert!(began.elapsed() < PROMPT, "the cancel woke the waiter");
    assert!(!lock.cancel(ticket));
    assert_eq!(lock.counters().entries_in_use, 0);
}

/// A put through a lent buffer carries the lend's attempt, refused or taken: the caller writes the buffer outside the lock, and the polling side gets the bytes in the request's own buffer.
#[test]
fn a_put_through_a_lent_buffer_carries_the_lend_s_attempt_and_the_written_bytes() {
    let lock = lock(1);
    let put = |ttl_ms| Request::Put {
        version: crate::storage::CacheVersion(1),
        metadata_len: 1,
        body_len: 2,
        ttl_ms,
    };
    let lent = lock.lend().unwrap();
    let lent_us = lent.attempted_us();
    let refused = lock.put(lent, KEY, put(0), 7, lock.now_us() + FAR_US);
    assert_eq!(
        refused.unwrap_err(),
        Refused {
            cause: Refusal::Invalid,
            attempted_us: lent_us
        }
    );

    let mut lent = lock.lend().expect("the refused put returned its entry");
    let lent_us = lent.attempted_us();
    lent.buffer()[..3].copy_from_slice(b"abc");
    let submitted = lock.put(lent, KEY, put(1), 7, lock.now_us() + FAR_US);
    assert_eq!(submitted.unwrap().attempted_us, lent_us);
    let mut work = Vec::new();
    let (now_us, closed) = lock.drain(&mut work);
    assert!(!closed && lent_us <= now_us);
    let Some(Work::Start { submit, .. }) = work.pop() else {
        panic!("the put starts");
    };
    assert_eq!(
        (&submit.buffer[..3], submit.attempted_us, submit.request),
        (&b"abc"[..], lent_us, put(1))
    );
}

/// When the polling thread publishes `Report::Admitted` alone, `stop` preserves `admitted_us` in the `Stopped` terminal, where `attempted_us <= admitted_us <= decided_us == end_us`.
#[test]
fn an_admission_published_alone_stands_in_the_terminal_a_stop_writes() {
    let lock = lock(1);
    let submitted = lock
        .submit(KEY, Request::Get, 1, lock.now_us() + FAR_US)
        .expect("a free entry takes the request");
    let mut work = Vec::with_capacity(2);
    let (turn_us, closed) = lock.drain(&mut work);
    let Some(Work::Start { started, .. }) = work.pop() else {
        panic!("the request starts");
    };
    assert!(!closed && work.is_empty());
    lock.publish(&mut vec![Report::Admitted {
        started,
        admitted_us: turn_us,
    }]);
    lock.stop();
    let stopped = done(lock.wait(submitted.ticket));
    let terminal = stopped.terminal();
    assert_eq!(
        (
            terminal.outcome,
            terminal.attempted_us,
            terminal.admitted_us
        ),
        (Outcome::Stopped, submitted.attempted_us, Some(turn_us))
    );
    assert!(
        terminal.attempted_us <= turn_us && turn_us <= terminal.decided_us,
        "the admission stands between the attempt and the stop"
    );
    assert_eq!(terminal.decided_us, stopped.end_us());
}

/// A cancel wakes the polling thread before its `FAR_US` deadline. Within `PROMPT` of the cancel, the first nonempty drain after `Work::Start` yields only `Work::Cancel` for the same entry.
#[test]
fn a_cancel_wakes_the_polling_thread_which_takes_it_in_its_next_turn() {
    let lock = lock(1);
    let ticket = get(&lock, 1, FAR_US).unwrap();
    let (begun, starts) = mpsc::channel();
    let polling = {
        let lock = Arc::clone(&lock);
        thread::spawn(move || {
            let mut work = Vec::with_capacity(2);
            let (now_us, _) = lock.drain(&mut work);
            let Some(Work::Start { started, submit }) = work.pop() else {
                panic!("the request starts");
            };
            begun.send(started).unwrap();
            // An idle may return with no signal, so the thread idles again until a turn holds work.
            while work.is_empty() {
                lock.idle(now_us + FAR_US);
                lock.drain(&mut work);
            }
            (work, submit)
        })
    };
    let started = starts
        .recv_timeout(PROMPT)
        .expect("the polling thread starts the request");
    thread::sleep(Duration::from_millis(20));
    let began = Instant::now();
    assert!(lock.cancel(ticket));
    let (work, submit) = polling.join().unwrap();
    assert!(
        began.elapsed() < PROMPT,
        "the cancel woke the polling thread"
    );
    assert!(
        matches!(work[..], [Work::Cancel { started: at }] if at == started),
        "the turn behind the wake holds the cancel of the started request: {work:?}"
    );
    let terminal = Terminal::of(submit, Outcome::Cancelled, lock.now_us());
    lock.publish(&mut vec![
        Report::Ended { started, terminal },
        Report::Retired { started },
    ]);
    let counters = lock.counters();
    assert_eq!((counters.entries_in_use, counters.late_results), (0, 0));
}

/// With `work` and `reports` preallocated to twice `ENTRIES`, one request leaves the calling thread's allocation count unchanged from `submit` through `release`.
#[test]
fn a_request_s_path_through_the_lock_allocates_nothing() {
    const ENTRIES: u32 = 2;
    let lock = lock(ENTRIES);
    let room = 2 * ENTRIES as usize;
    let (mut work, mut reports) = (Vec::with_capacity(room), Vec::with_capacity(room));
    let deadline_us = lock.now_us() + FAR_US;
    let allocations = crate::instrument::allocations();

    let submitted = lock
        .submit(KEY, Request::Get, 1, deadline_us)
        .expect("a free entry takes the request");
    let (now_us, _) = lock.drain(&mut work);
    let Some(Work::Start { started, submit }) = work.pop() else {
        panic!("the request starts");
    };
    let terminal = Terminal::of(submit, Outcome::Complete, now_us);
    reports.push(Report::Ended { started, terminal });
    reports.push(Report::Retired { started });
    lock.publish(&mut reports);
    let read = done(lock.wait(submitted.ticket));
    assert_eq!(read.terminal().outcome, Outcome::Complete);
    lock.release(read);

    assert_eq!(
        crate::instrument::allocations(),
        allocations,
        "a call through the lock allocated"
    );
    assert_eq!(lock.counters().entries_in_use, 0);
}

/// The production clock with a wait that no call may reach: a call that parks fails its case.
struct NoPark(Monotonic);

impl Timer for NoPark {
    fn now_us(&self) -> u64 {
        self.0.now_us()
    }

    fn wait<'a>(
        &self,
        _table: MutexGuard<'a, Table>,
        _wake: &Condvar,
        _until_us: u64,
    ) -> MutexGuard<'a, Table> {
        panic!("a call parked on a condition")
    }
}

/// The all-zero ticket names no request of a handle's table. With entry 0 lent, and with its first request queued, driven, published and taken, and beside a second request past its deadline, a wait on the all-zero ticket returns `Gone` without parking, a take of it reads `Gone`, a cancel of it reads false and no counter moves; the real ticket still reads pending with its own deadline and then its own terminal, once.
#[test]
fn a_wait_on_the_all_zero_ticket_returns_gone_without_parking() {
    let lock = Shared::new(Table::new(1, LIMITS), NoPark(Monotonic::start()));
    let zero = Ticket {
        entry: 0,
        generation: 0,
    };
    let names_nothing = |phase: &str| {
        let before = lock.counters();
        assert!(matches!(lock.wait(zero), Taken::Gone), "{phase}");
        assert!(matches!(lock.take(zero), Taken::Gone), "{phase}");
        assert!(!lock.cancel(zero), "{phase}");
        assert_eq!(lock.counters(), before, "{phase}");
    };
    let lent = lock.lend().unwrap();
    names_nothing("lent");
    let deadline_us = lock.now_us() + FAR_US;
    let put = lock.put(lent, KEY, Request::Get, 1, deadline_us);
    let real = put.expect("the lent entry takes the request").ticket;
    assert_eq!(real.entry, 0);
    assert_ne!(real, zero, "no issued ticket is all zero");
    names_nothing("queued");
    let mut work = Vec::with_capacity(2);
    let (now_us, _) = lock.drain(&mut work);
    let Some(Work::Start { started, submit }) = work.pop() else {
        panic!("the request starts");
    };
    names_nothing("driven");
    assert!(
        matches!(lock.take(real), Taken::Pending { deadline_us: at } if at == deadline_us),
        "the real request is pending with its own deadline"
    );
    let terminal = Terminal::of(submit, Outcome::Complete, now_us);
    let mut reports = vec![
        Report::Ended { started, terminal },
        Report::Retired { started },
    ];
    assert_eq!(lock.publish(&mut reports), 0, "the table took both reports");
    names_nothing("published");
    let own = done(lock.wait(real));
    assert_eq!(
        (own.terminal().outcome, own.terminal().intended_us),
        (Outcome::Complete, 1),
        "the real ticket's wait reads its own terminal"
    );
    assert!(matches!(lock.wait(real), Taken::Gone), "once");
    names_nothing("taken");
    lock.release(own);

    let late = loop {
        let deadline_us = lock.now_us() + 20_000;
        match lock.submit(KEY, Request::Get, 2, deadline_us) {
            Ok(submitted) => break submitted.ticket,
            Err(refused) => assert_eq!(refused.cause, Refusal::Invalid),
        }
    };
    thread::sleep(Duration::from_millis(30));
    names_nothing("past the deadline");
    let expired = done(lock.wait(late));
    assert_eq!(expired.terminal().outcome, Outcome::Expired);
    names_nothing("expired");
}
