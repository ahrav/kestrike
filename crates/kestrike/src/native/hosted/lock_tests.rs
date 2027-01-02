//! The handle's lock over real threads and the production timer: callers on several threads each read their own terminals from one polling thread, a wait returns at its deadline while no polling thread runs, a stop and a cancel wake every waiter, a cancel wakes the polling thread, the instants a turn publishes stand in order, and one request's path through the lock leaves its thread's allocation count unchanged.
//!
//! Every case bounds its waits: a deadline far above the case's own run time stands where a wake must come first, so a lost wake fails the case's time bound and does not hang it.
//!
//! Six further timers stand in for the production one where it cannot show a clause. Under the production clock over a wait that fails its case, a wait on a ticket that names no request and an idle whose time is not ahead of the clock return without a park. Under a clock the case moves by hand, whose wait returns at a signal alone, three waiters parked on one ticket are woken by the take, the turn, the publication, the stop and the containment that ends their request, and the containment wakes the parked polling thread beside them, so a wake that the production timer's own deadline would hide is seen; under it the lock's probe reads where a publication makes its wakes, one for each written entry with a parked caller and each behind the release of the guard its section took. Under the same wait over a clock that moves at each read, the waiters of several entries of one publication each read their own terminal, all with one `end_us`. Under a wait that returns at once, with neither a signal nor its deadline, a wait reads its request pending and waits again, to the same deadline. Under a wait that returns so once on each thread and at a signal alone from then on, the waiters are counted parked a second time and their request's publication wakes them there. Under a clock whose read asks for the table's lock from another thread, each call reads its time on its own side of the lock, three calls that take no lock return beside a held section, and a take of a pending ticket returns while a turn's section holds the lock. Under the hand-moved clock a take answers `Pending` for a queued or a driven request alone.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, Weak, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::lock::probe::{self, Noted};
use super::lock::{Monotonic, Refused, Report, Shared, Timer};
use crate::net::driver::table::{Done, Started, Table, Taken, Ticket, Work};
use crate::net::driver::{Limits, Outcome, Refusal, Request, Terminal};

mod rekey;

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
                    lock.release(read).unwrap();
                }
            })
        })
        .collect();
    for caller in callers {
        caller.join().unwrap();
    }
    lock.close();
    // A polling thread that reads no close turns for good: the join stands behind a bound on the thread's end, so a close that left the turn no word fails the case in place of hanging it.
    while !polling.is_finished() {
        assert!(
            began.elapsed() < PROMPT,
            "the close ends the polling thread"
        );
        thread::yield_now();
    }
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
    let (returned, returns) = mpsc::channel();
    let waiters: Vec<_> = (0..3u64)
        .map(|marker| {
            let (lock, returned) = (Arc::clone(&lock), returned.clone());
            thread::spawn(move || {
                let (ticket, deadline_us) = get_due(&lock, marker, 20_000);
                let expired = lock.wait(ticket);
                returned.send(()).expect("the case counts each return");
                let expired = done(expired);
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
                lock.release(expired).unwrap();
            })
        })
        .collect();
    // A wait that its request's deadline does not bring back fails the case's time bound: a stop then wakes it, so that its thread ends and the case does not hang.
    for _ in 0..3 {
        if returns.recv_timeout(PROMPT).is_err() {
            lock.stop();
            panic!("a wait returned by its request's deadline with no polling side");
        }
    }
    for waiter in waiters {
        waiter.join().unwrap();
    }
    let counters = lock.counters();
    assert_eq!((counters.entries_in_use, counters.busy), (0, 0));
    let held: Vec<_> = (0..3).map(|_| lock.lend().unwrap()).collect();
    let refused = get(&lock, 9, FAR_US).unwrap_err();
    assert_eq!(refused.cause, Refusal::Busy, "a full table answers at once");
    assert_eq!(lock.counters().busy, 1);
    held.into_iter().for_each(|lent| lock.unlend(lent).unwrap());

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
    lock.release(expired).unwrap();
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

/// THE DEADLINE IS THE CALLER'S, on a clock far from zero. The production clock counts microseconds, and a wait under it returns at its request's deadline: on a clock that has run a minute, a wait on a get due 20 milliseconds on returns its expiry inside the bound a timed wait is given. A timer that slept for the deadline's own value, in place of the time left to it, would sleep a minute more.
#[test]
fn a_wait_under_the_production_timer_far_from_zero_returns_at_its_deadline() {
    const AGE: Duration = Duration::from_secs(60);
    let began = Instant::now();
    let clock = Monotonic::started(AGE).expect("the host's clock has run a minute");
    let lock = Arc::new(Shared::new(Table::new(1, LIMITS), clock));
    let (read_us, elapsed) = (lock.now_us(), began.elapsed());
    let micros = |time: Duration| u64::try_from(time.as_micros()).expect("a count of microseconds");
    assert!(
        micros(AGE) <= read_us && read_us <= micros(AGE) + micros(elapsed),
        "the clock reads {read_us} microseconds a minute and at most {elapsed:?} behind its zero"
    );
    let (ticket, deadline_us) = get_due(&lock, 1, 20_000);
    let (returned, returns) = mpsc::channel();
    let waiter = {
        let lock = Arc::clone(&lock);
        thread::spawn(move || {
            let expired = lock.wait(ticket);
            let returned_us = lock.now_us();
            returned.send(()).expect("the case counts the return");
            (done(expired), returned_us)
        })
    };
    // A wait that its deadline does not bring back fails the case's time bound: a stop then wakes it, so that its thread ends.
    if returns.recv_timeout(PROMPT).is_err() {
        lock.stop();
        panic!("a wait returned by its request's deadline on a clock far from zero");
    }
    let (expired, returned_us) = waiter.join().unwrap();
    assert_eq!(expired.terminal().outcome, Outcome::Expired);
    assert!(
        deadline_us <= expired.terminal().decided_us && expired.end_us() <= returned_us,
        "the stamp is the wait's own clock read at or after the deadline"
    );
    assert!(
        returned_us - deadline_us < OVERDUE_US,
        "the timed wait returned {} microseconds past its deadline",
        returned_us - deadline_us
    );
    lock.release(expired).unwrap();
}

/// A start the polling thread hands back waits in its entry again: the polling thread's sleep returns at once, and the next drain gives the request out again with its own buffer, under its entry and generation and another dispatch number, and a report under the key of the start that went back is refused. A start whose admission was reported is the driver's: the lock hands its submit back whole, and the request ends with the terminal the polling thread then publishes.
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
        (again.entry, again.generation),
        (started.entry, started.generation)
    );
    assert_eq!(
        (submit.intended_us, submit.buffer.as_ptr()),
        (7, home),
        "with its own buffer"
    );
    let earlier = Report::Admitted {
        started,
        admitted_us: now_us,
    };
    assert_eq!(
        lock.publish(&mut vec![earlier]),
        1,
        "an admission of the start that went back"
    );
    let started = again;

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
    lock.release(read).unwrap();
}

/// A REFUSED REPORT COMES BACK WHOLE: an admission and a terminal reported under a key that names no start its entry holds, and a retirement no entry owes, stay in the reports with the refused count, the terminal with the buffer it carries, while the admission under the start's own key beside them is consumed. Reported again under its right key the same terminal is the request's own, its retirement frees the entry, and the entry's one buffer is lent again: nothing was lost in the refused call.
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
    let stale = Started {
        generation: started.generation + 1,
        ..started
    };
    let terminal = Terminal::of(submit, Outcome::Complete, now_us);
    let admitted = Report::Admitted {
        started,
        admitted_us: now_us,
    };
    let mut reports = Vec::with_capacity(4);
    reports.extend([
        admitted,
        Report::Admitted {
            started: stale,
            admitted_us: now_us + 1,
        },
        Report::Ended {
            started: stale,
            terminal,
        },
        Report::Retired { started: stale },
    ]);
    let (before, room) = (crate::instrument::allocations(), reports.capacity());
    assert_eq!(lock.publish(&mut reports), 3, "the table refused three");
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
        Some(Report::Admitted {
            started: unplaced,
            admitted_us: unplaced_us,
        }),
        Some(Report::Ended {
            started: key,
            terminal,
        }),
        Some(Report::Retired { started: retired }),
    ) = (back.next(), back.next(), back.next())
    else {
        panic!("the refused admission, terminal and retirement come back, in order");
    };
    assert!(
        back.next().is_none(),
        "the admission under the start's own key was consumed"
    );
    drop(back);
    assert_eq!((unplaced, key, retired), (stale, stale, stale));
    assert_eq!(
        unplaced_us,
        now_us + 1,
        "the refused admission comes back with the time it was reported at, not the taken admission's"
    );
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
    lock.release(read).unwrap();
    assert_eq!(lock.counters().entries_in_use, 0);
    let mut lent = lock.lend().expect("the entry serves again");
    assert_eq!(
        lent.buffer().as_ptr(),
        home,
        "with the one buffer it was started with"
    );
    lock.unlend(lent).unwrap();
}

/// A REFUSED REPORT COMES BACK WHOLE, over two entries whose live keys the polling side transposed: each terminal reported under the other request's key is refused for the buffer it carries and comes back with that buffer, and reported under its own key each ends its own request, both entries retire, and both are lent again with the buffers they were started with.
#[test]
fn two_terminals_under_each_other_s_live_keys_come_back_and_each_entry_serves_again() {
    transposed_terminals_come_back(LIMITS);
}

/// The same over entries of one byte, the least room a start's table has, with the byte in the body's limit and in the metadata's: two buffers of one byte stand at two places, so each terminal reported under the other request's live key is refused and handed back whole, as at sixteen bytes.
#[test]
fn at_one_byte_of_room_two_terminals_under_each_other_s_live_keys_come_back() {
    for (metadata_cap, body_cap) in [(0, 1), (1, 0)] {
        transposed_terminals_come_back(Limits {
            metadata_cap,
            body_cap,
        });
    }
}

/// Two requests of a table of `limits` driven in one turn, their terminals reported under each other's live keys and then under their own.
fn transposed_terminals_come_back(limits: Limits) {
    let lock: Lock = Arc::new(Shared::new(Table::new(2, limits), Monotonic::start()));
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
        lock.release(read).unwrap();
    }
    assert_eq!(lock.counters().entries_in_use, 0);
    let mut lent = [(); 2].map(|()| lock.lend().expect("both entries serve again"));
    let mut again = lent.each_mut().map(|lent| lent.buffer().as_ptr());
    again.sort_unstable();
    let mut homes = homes;
    homes.sort_unstable();
    assert_eq!(again, homes, "with the buffers they were started with");
    for lent in lent {
        lock.unlend(lent).unwrap();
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
    let refused = lock
        .put(lent, KEY, put(0), 7, lock.now_us() + FAR_US)
        .unwrap();
    assert_eq!(
        refused.unwrap_err(),
        Refused {
            cause: Refusal::Invalid,
            attempted_us: lent_us
        }
    );

    // A put refused ahead of its queueing carries the lend's attempt as well, read off the loan and not off the clock at the refusal, and returns its entry.
    let lent = lock.lend().expect("the refused put returned its entry");
    let lent_us = lent.attempted_us();
    while lock.now_us() <= lent_us {
        std::hint::spin_loop();
    }
    assert_eq!(
        lock.refuse(lent).unwrap(),
        Refused {
            cause: Refusal::Invalid,
            attempted_us: lent_us
        },
        "the clock has moved past the lend, and the refusal still names the lend's attempt"
    );

    let mut lent = lock.lend().expect("the refused put returned its entry");
    let lent_us = lent.attempted_us();
    lent.buffer()[..3].copy_from_slice(b"abc");
    let submitted = lock
        .put(lent, KEY, put(1), 7, lock.now_us() + FAR_US)
        .unwrap();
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
    // A polling thread whose turns read no cancel turns for good: the join stands behind a bound on the thread's end, so a cancel that left the turn no word fails the case in place of hanging it.
    while !polling.is_finished() {
        assert!(
            began.elapsed() < PROMPT,
            "a turn behind the cancel takes it"
        );
        thread::yield_now();
    }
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
    lock.release(read).unwrap();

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
    let put = lock.put(lent, KEY, Request::Get, 1, deadline_us).unwrap();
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
    lock.release(own).unwrap();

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

/// What a case that moves the clock by hand shares with its timer: the time, and the count of the waits that began.
#[derive(Default)]
struct Hand {
    now_us: AtomicU64,
    parked: AtomicUsize,
}

/// A clock its case moves by hand, over a wait that no deadline ends: it returns at a signal, or with none where the condition hands it back so, and no deadline comes by itself, so a waiter that no call wakes stays parked, or parks again, and fails its case's time bound. Each wait is counted where it begins, under the table's lock. A thread that holds a reading of its own ([`OWN_US`]) reads that one in the hand's place.
struct Signalled(Arc<Hand>);

thread_local! {
    /// A reading of [`Signalled`]'s clock that the calling thread holds for itself: a waiter of [`parked_readers`] holds the hand's reading as it stood where the waiter was started, which no later move of the hand reaches.
    static OWN_US: Cell<Option<u64>> = const { Cell::new(None) };
}

impl Timer for Signalled {
    fn now_us(&self) -> u64 {
        OWN_US
            .get()
            .unwrap_or_else(|| self.0.now_us.load(Ordering::SeqCst))
    }

    fn wait<'a>(
        &self,
        table: MutexGuard<'a, Table>,
        wake: &Condvar,
        _until_us: u64,
    ) -> MutexGuard<'a, Table> {
        self.0.parked.fetch_add(1, Ordering::SeqCst);
        wake.wait(table).unwrap_or_else(PoisonError::into_inner)
    }
}

/// The polling thread's idle makes no timed wait where its time is not ahead of the clock. At the clock's own reading, which an idle sleep of zero asks for, and at a time behind it, the call returns without parking, over a timer whose wait fails the case. A time ahead of the clock still parks: over a clock that reads zero and a wait that returns at a signal alone, an idle to the clock's reading parks nothing and an idle one microsecond ahead parks until the close signals it. A time that comes between the idle's two reads of the clock, the one at its entry and the one under the lock, asks for no wait either: over a clock that moves one microsecond at each read, an idle one microsecond ahead returns from under the lock and parks nothing.
#[test]
fn an_idle_whose_time_is_not_ahead_of_the_clock_returns_without_a_wait() {
    let lock = Shared::new(Table::new(1, LIMITS), NoPark(Monotonic::start()));
    lock.idle(lock.now_us());
    lock.idle(0);
    let hand = Arc::new(Hand::default());
    let table = Table::new(1, LIMITS);
    let lock = Arc::new(Shared::new(table, Signalled(Arc::clone(&hand))));
    lock.idle(0);
    let parked = || hand.parked.load(Ordering::SeqCst);
    assert_eq!(parked(), 0, "a time at the clock's reading parks nothing");
    let polling = {
        let lock = Arc::clone(&lock);
        thread::spawn(move || lock.idle(1))
    };
    let began = Instant::now();
    while parked() == 0 {
        assert!(began.elapsed() < PROMPT, "a time ahead of the clock parks");
        thread::yield_now();
    }
    lock.close();
    // The wait returns at a signal alone, so an idle the close did not signal stays parked for good: the join stands behind a bound on the thread's end, and a missed wake fails the case in place of hanging it.
    let closed = Instant::now();
    while !polling.is_finished() {
        assert!(closed.elapsed() < PROMPT, "the close wakes the parked idle");
        thread::yield_now();
    }
    polling.join().expect("the woken idle returned");
    assert_eq!(parked(), 1);
    let hand = Arc::new(Hand::default());
    let timer = Ticking(Signalled(Arc::clone(&hand)));
    let lock = Arc::new(Shared::new(Table::new(1, LIMITS), timer));
    let polling = {
        let lock = Arc::clone(&lock);
        thread::spawn(move || lock.idle(1))
    };
    // An idle that parked here stays parked for good, so the join stands behind a bound on the thread's end.
    let began = Instant::now();
    while !polling.is_finished() {
        assert!(
            began.elapsed() < PROMPT,
            "a time that came under the lock asks for no wait"
        );
        thread::yield_now();
    }
    polling.join().expect("the idle returned");
    assert_eq!(hand.parked.load(Ordering::SeqCst), 0);
}

/// The waiters of one case's ticket, three of them, and what each read once it returned: its request's outcome, or what its case reads of the terminal, or `None` for `Gone`.
const WAITERS: usize = 3;
type Parked<R = Outcome> = (mpsc::Receiver<Option<R>>, Vec<JoinHandle<()>>);

/// A lock over `entries` entries under `timer`, with one get queued for each entry and due at `deadline_us`; the gets are marked from 1, in the order of the returned tickets.
fn queued_gets<T: Timer>(
    entries: u32,
    timer: T,
    deadline_us: u64,
) -> (Arc<Shared<T>>, Vec<Ticket>) {
    let lock = Arc::new(Shared::new(Table::new(entries, LIMITS), timer));
    let tickets = (1..=u64::from(entries))
        .map(|mark| {
            let queued = lock.submit(KEY, Request::Get, mark, deadline_us);
            queued.expect("a free entry takes the get").ticket
        })
        .collect();
    (lock, tickets)
}

/// A lock over one entry whose clock reads zero and moves by hand, with one get queued whose deadline is `DUE_US`.
const DUE_US: u64 = 10;
fn signalled() -> (Arc<Shared<Signalled>>, Arc<Hand>, Ticket) {
    let hand = Arc::new(Hand::default());
    let (lock, tickets) = queued_gets(1, Signalled(Arc::clone(&hand)), DUE_US);
    (lock, hand, tickets[0])
}

/// [`parked_readers`] under the hand-moved clock, each waiter sending its request's outcome.
fn parked_waiters(lock: &Arc<Shared<Signalled>>, hand: &Hand, ticket: Ticket) -> Parked {
    parked_readers(lock, hand, ticket, |done| done.terminal().outcome)
}

/// Starts [`WAITERS`] waiters of `ticket`, under a timer whose waits `hand` counts, and returns once each is parked on its entry's condition: the hand counts that many waits begun, and the entry's own count of parked callers, read under the table's lock, holds them all. A wait that a waiter of another entry began again counts for the hand alone, so it stands for no waiter of this ticket. Each wait began under the table's lock, and the read this call makes last holds the lock only once the last of them released it into its wait. A waiter returns its terminal and sends what `own` read of it.
///
/// THE CASE'S TAKE IS THE ONE THAT CAN END THE REQUEST AT ITS DEADLINE: under [`Signalled`], and under a timer that reads its clock through it, each waiter reads the hand as it stood where the waiter was started ([`OWN_US`]), so a case that moves the hand to the deadline and then takes makes that order itself. [`Ticking`] reads the hand itself; its case moves no clock by hand and takes nothing. The condition may hand a wait back with no signal, and the wait then asks the table again at its thread's reading. A waiter that read the moved hand there would write the expiry and take it, and the case's take would read `Gone` over a right lock. At its own reading it reads `Pending` again and parks again. What a wake brings a waiter, a terminal or `Gone`, it reads at any reading.
fn parked_readers<T: Timer, R: Send + 'static>(
    lock: &Arc<Shared<T>>,
    hand: &Hand,
    ticket: Ticket,
    own: fn(&Done) -> R,
) -> Parked<R> {
    let (read, reads) = mpsc::channel();
    let began = hand.parked.load(Ordering::SeqCst);
    let below_us = hand.now_us.load(Ordering::SeqCst);
    let waiters = (0..WAITERS)
        .map(|_| {
            let (lock, read) = (Arc::clone(lock), read.clone());
            thread::spawn(move || {
                OWN_US.set(Some(below_us));
                let outcome = match lock.wait(ticket) {
                    Taken::Done(done) => {
                        let outcome = own(&done);
                        lock.release(done).unwrap();
                        Some(outcome)
                    }
                    Taken::Gone => None,
                    Taken::Pending { .. } => panic!("a wait never answers pending"),
                };
                read.send(outcome).expect("the case reads each waiter");
            })
        })
        .collect();
    let clock = Instant::now();
    while hand.parked.load(Ordering::SeqCst) < began + WAITERS
        || lock.sleepers(ticket.entry).1 < WAITERS as u32
    {
        assert!(clock.elapsed() < PROMPT, "each waiter reaches its wait");
        thread::yield_now();
    }
    (reads, waiters)
}

/// What the parked waiters read, each within the case's time bound: how many read `Gone`, and what the others read. A waiter that no call woke fails the case here, with its thread left parked and not joined, so that a lost wake fails the case and does not hang it.
fn woken<R>(parked: Parked<R>, woke: &str) -> (usize, Vec<R>) {
    let (reads, waiters) = parked;
    let read: Vec<_> = (0..WAITERS)
        .map_while(|_| reads.recv_timeout(PROMPT).ok())
        .collect();
    assert_eq!(read.len(), WAITERS, "{woke}");
    for waiter in waiters {
        waiter.join().unwrap();
    }
    let gone = read.iter().filter(|read| read.is_none()).count();
    (gone, read.into_iter().flatten().collect())
}

/// NO LOST WAKE for a removed terminal, past two waiters: with three waiters parked on one ticket and no deadline that comes by itself, a take at the deadline writes the expiry and removes it, and every waiter wakes and reads `Gone`. A take that signalled one waiter, or none, leaves the others parked.
#[test]
fn a_take_that_removes_a_terminal_wakes_every_parked_waiter_of_its_ticket() {
    let (lock, hand, ticket) = signalled();
    let parked = parked_waiters(&lock, &hand, ticket);
    hand.now_us.store(DUE_US, Ordering::SeqCst);
    let expired = done(lock.take(ticket));
    assert_eq!(
        (expired.terminal().outcome, expired.terminal().decided_us),
        (Outcome::Expired, DUE_US)
    );
    let read = woken(parked, "the take woke every waiter of its ticket");
    assert_eq!(read, (WAITERS, vec![]), "each waiter reads gone");
    lock.release(expired).unwrap();
    assert_eq!(lock.counters().entries_in_use, 0);
}

/// NO LOST WAKE for a terminal a turn writes: with three waiters parked on a queued request and no deadline that comes by itself, the turn that finds the request at its deadline wakes them; one reads the expiry and the others `Gone`.
#[test]
fn a_turn_that_expires_a_queued_request_wakes_its_parked_waiters() {
    let (lock, hand, ticket) = signalled();
    let parked = parked_waiters(&lock, &hand, ticket);
    hand.now_us.store(DUE_US, Ordering::SeqCst);
    let mut work = Vec::new();
    assert_eq!(lock.drain(&mut work), (DUE_US, false));
    assert!(work.is_empty(), "the request at its deadline never starts");
    let read = woken(parked, "the turn woke the waiters of the expiry");
    assert_eq!(read, (WAITERS - 1, vec![Outcome::Expired]));
    assert_eq!(lock.counters().entries_in_use, 0);
}

/// NO LOST WAKE for a published terminal: with three waiters parked on a driven request and no deadline that comes by itself, the publication of its terminal wakes them; one reads it and the others `Gone`.
#[test]
fn a_published_terminal_wakes_its_request_s_parked_waiters() {
    let (lock, hand, ticket) = signalled();
    let parked = parked_waiters(&lock, &hand, ticket);
    let mut work = Vec::new();
    let (now_us, _) = lock.drain(&mut work);
    let Some(Work::Start { started, submit }) = work.pop() else {
        panic!("the request starts");
    };
    let terminal = Terminal::of(submit, Outcome::Complete, now_us);
    let mut reports = vec![
        Report::Ended { started, terminal },
        Report::Retired { started },
    ];
    assert_eq!(lock.publish(&mut reports), 0);
    let read = woken(parked, "the publication woke the waiters");
    assert_eq!(read, (WAITERS - 1, vec![Outcome::Complete]));
    assert_eq!(lock.counters().entries_in_use, 0);
}

/// The starts of a turn's work, each with the terminal that answers its request `Complete` at `now_us`.
fn completions(work: Vec<Work>, now_us: u64) -> Vec<(Started, Terminal)> {
    work.into_iter()
        .map(|work| {
            let Work::Start { started, submit } = work else {
                panic!("the turn starts each request");
            };
            (started, Terminal::of(submit, Outcome::Complete, now_us))
        })
        .collect()
}

/// No wake of a publication is made inside its section, and each entry it wrote a terminal to while a caller was parked there is woken once. Six requests are driven, and three waiters are parked on each of the first, the third and the sixth. One call then reports, in this order: the first's terminal; the sixth's under a key that names no request, which the table refuses; the second's and the fourth's terminals, which nobody waits for; the fifth's, whose caller cancelled it, a late result the table drops; the third's admission and then its terminal; a retirement no entry owes, refused as well; and the first's retirement. The probe reads the release of the section's guard and behind it two wakes, of the first and of the third entry: none for a written entry with nobody parked, none for the refused terminal, whose entry has parked callers, and no second one for the third's admission or for the first's accepted retirement, whose entries have parked callers too. Nobody is parked on the dropped result's entry in this case. Both refused reports come back in order, the terminal under the key and with the mark it was reported with, the call allocates nothing, the waiters of the first and the third return, and the sixth's stay parked until its cancel. Each refused report takes the place of the first note standing, once with one note and once with two: a call that moved one note where two stood loses the third's note and wakes the fourth's entry in its place. A publication that woke inside its section is read as a wake ahead of the release, and one whose guard was dropped another way than by the lock's one release as wakes with no release.
#[test]
fn a_publication_wakes_each_parked_entry_it_wrote_once_behind_the_release_of_its_lock() {
    let hand = Arc::new(Hand::default());
    let (lock, tickets) = queued_gets(6, Signalled(Arc::clone(&hand)), DUE_US);
    let mut work = Vec::new();
    let (now_us, _) = lock.drain(&mut work);
    let Ok([first, second, third, fourth, fifth, sixth]) =
        <[_; 6]>::try_from(completions(work, now_us))
    else {
        panic!("the turn starts six requests");
    };
    let [beside_first, beside_third, beside_sixth] =
        [0, 2, 5].map(|at| parked_waiters(&lock, &hand, tickets[at]));
    assert!(lock.cancel(tickets[4]), "the fifth's caller cancels it");
    let stale = Started {
        generation: sixth.0.generation + 1,
        ..sixth.0
    };
    let retiring = first.0;
    let admitted = Report::Admitted {
        started: third.0,
        admitted_us: now_us,
    };
    let ended = |(started, terminal)| Report::Ended { started, terminal };
    let mut reports = Vec::with_capacity(9);
    reports.extend([
        ended(first),
        ended((stale, sixth.1)),
        ended(second),
        ended(fourth),
        ended(fifth),
        admitted,
        ended(third),
        Report::Retired { started: stale },
        Report::Retired { started: retiring },
    ]);
    probe::arm(reports.len());
    let (before, room) = (crate::instrument::allocations(), reports.capacity());
    assert_eq!(lock.publish(&mut reports), 2, "the table refused two");
    assert_eq!(
        (crate::instrument::allocations(), reports.capacity()),
        (before, room),
        "the call allocated nothing"
    );
    let noted = probe::noted();
    assert_eq!(
        noted.first(),
        Some(&Noted::Released),
        "the section's guard is released ahead of every wake: {noted:?}"
    );
    // The wakes of one call come in no stated order.
    let owed = [tickets[0].entry, tickets[2].entry].map(Noted::Woke);
    assert!(
        noted.len() == 3 && owed.iter().all(|wake| noted[1..].contains(wake)),
        "one wake for each written entry with a parked caller, and no other: {noted:?}"
    );
    for parked in [beside_first, beside_third] {
        let read = woken(parked, "the publication woke the waiters of both entries");
        assert_eq!(read, (WAITERS - 1, vec![Outcome::Complete]));
    }
    assert!(
        matches!(
            &reports[..],
            [Report::Ended { started, terminal }, Report::Retired { started: retired }]
                if (*started, *retired, terminal.intended_us) == (stale, stale, 6)
        ),
        "the refused terminal and the refused retirement come back, in order: {reports:?}"
    );
    for at in [1, 3] {
        let read = done(lock.take(tickets[at]));
        assert_eq!(read.terminal().outcome, Outcome::Complete, "written unseen");
    }
    assert!(matches!(lock.take(tickets[4]), Taken::Gone));
    assert_eq!(lock.counters().late_results, 1, "the cancelled result");
    assert!(
        matches!(lock.take(tickets[5]), Taken::Pending { .. }),
        "the request of the refused terminal has none yet"
    );
    assert!(lock.cancel(tickets[5]));
    let read = woken(
        beside_sixth,
        "the cancel woke the waiters the refused terminal left",
    );
    assert_eq!(read, (WAITERS, vec![]), "each reads gone");
}

/// The probe's own reading, on one thread: an armed thread notes a wake it is told of ahead of a release, then that release, then a wake told behind it, in that order; a thread that is not armed notes nothing, and a read disarms the thread. So the case above reads a wake that a publication made inside its section as one ahead of the release, and a publication whose guard was dropped another way than by the lock's one release as one with no release.
#[test]
fn the_wake_probe_notes_a_release_between_the_wakes_around_it() {
    probe::woke(6);
    probe::released();
    assert!(probe::noted().is_empty(), "an unarmed thread notes nothing");
    probe::arm(2);
    probe::woke(7);
    probe::released();
    probe::woke(8);
    assert_eq!(
        probe::noted(),
        [Noted::Woke(7), Noted::Released, Noted::Woke(8)]
    );
    probe::woke(9);
    assert!(probe::noted().is_empty(), "a read disarms the thread");
}

/// [`Signalled`] over a clock that moves one microsecond at each read: two reads never give one time, so the terminals of a call that stamped each with a read of its own would differ in their `end_us`.
struct Ticking(Signalled);

impl Timer for Ticking {
    fn now_us(&self) -> u64 {
        (self.0).0.now_us.fetch_add(1, Ordering::SeqCst)
    }

    fn wait<'a>(
        &self,
        table: MutexGuard<'a, Table>,
        wake: &Condvar,
        until_us: u64,
    ) -> MutexGuard<'a, Table> {
        self.0.wait(table, wake, until_us)
    }
}

/// NO LOST WAKE across the entries of one publication. Four requests are driven, and three waiters are parked on each of the first three, under a wait that returns at a signal alone. One publication of the four terminals wakes them all inside the case's time bound: each ticket's terminal is read once, by a waiter of that ticket, with its own request's mark, and the ticket's other waiters read `Gone`. The fourth's terminal, which nobody waits for, is read by a take. All four carry one `end_us`, behind the turn's time, on a clock that moves at each read. A wake of another entry than the one written, or none, leaves waiters parked.
#[test]
fn the_waiters_of_several_entries_of_one_publication_each_read_their_own_terminal() {
    let hand = Arc::new(Hand::default());
    let timer = Ticking(Signalled(Arc::clone(&hand)));
    let (lock, tickets) = queued_gets(4, timer, FAR_US);
    let mut work = Vec::new();
    let (now_us, _) = lock.drain(&mut work);
    let own = |done: &Done| {
        let terminal = done.terminal();
        (terminal.outcome, terminal.intended_us, done.end_us())
    };
    let parked: Vec<_> = (tickets[..3].iter())
        .map(|ticket| parked_readers(&lock, &hand, *ticket, own))
        .collect();
    let mut reports: Vec<_> = (completions(work, now_us).into_iter())
        .map(|(started, terminal)| Report::Ended { started, terminal })
        .collect();
    assert_eq!(
        lock.publish(&mut reports),
        0,
        "the table took each terminal"
    );
    let end_us = done(lock.take(tickets[3])).end_us();
    assert!(
        now_us < end_us,
        "the end is the publication's own clock read"
    );
    for (mark, parked) in (1..).zip(parked) {
        let read = woken(parked, "the publication woke the waiters of each entry");
        assert_eq!(
            read,
            (WAITERS - 1, vec![(Outcome::Complete, mark, end_us)]),
            "one waiter reads its own request's terminal, ended at the call's one clock read"
        );
    }
}

/// How far past the deadline the clock of [`Unsignalled`] stands when a wait behind its first returns.
const OVERSLEPT_US: u64 = 3;

/// A clock its case reads through [`Hand`], over a wait that never blocks and holds the table throughout. Each wait is asked to `DUE_US`, the deadline of the case's request: the first returns with the clock one microsecond short of it, with neither a signal nor its deadline, and each later one with the clock [`OVERSLEPT_US`] past it. A seventeenth read of the clock, or a seventeenth wait, fails the case: a call that makes so many has reached no deadline.
struct Unsignalled {
    hand: Arc<Hand>,
    reads: AtomicUsize,
}

impl Timer for Unsignalled {
    fn now_us(&self) -> u64 {
        let reads = self.reads.fetch_add(1, Ordering::SeqCst);
        assert!(reads < 16, "a wait reads its clock and reaches no deadline");
        self.hand.now_us.load(Ordering::SeqCst)
    }

    fn wait<'a>(
        &self,
        table: MutexGuard<'a, Table>,
        _wake: &Condvar,
        until_us: u64,
    ) -> MutexGuard<'a, Table> {
        let parks = self.hand.parked.fetch_add(1, Ordering::SeqCst);
        assert!(parks < 16, "a wait parks and reaches no deadline");
        assert_eq!(until_us, DUE_US, "each wait is asked to the deadline");
        let now_us = match parks {
            0 => DUE_US - 1,
            _ => DUE_US + OVERSLEPT_US,
        };
        self.hand.now_us.store(now_us, Ordering::SeqCst);
        table
    }
}

/// A waiter woken with its condition unchanged waits again. A publication signals an entry behind the release of its lock, so its wake can reach a waiter of that entry's next request, which has no terminal; the timer's wait may return so in any case. One wait on a queued get, whose timer first returns short of the deadline with no signal, reads its request pending, parks a second time, to the same deadline, and returns the expiry stamped at its clock read behind that deadline, and behind it the entry counts no parked caller. A wait that took its first return for its deadline would park once, and one that began its interval again would ask for a later time.
#[test]
fn a_wait_woken_with_its_condition_unchanged_waits_again() {
    let hand = Arc::new(Hand::default());
    let timer = Unsignalled {
        hand: Arc::clone(&hand),
        reads: AtomicUsize::new(0),
    };
    let (lock, tickets) = queued_gets(1, timer, DUE_US);
    let expired = done(lock.wait(tickets[0]));
    assert_eq!(
        hand.parked.load(Ordering::SeqCst),
        2,
        "the wait parked again"
    );
    assert_eq!(
        (
            expired.terminal().outcome,
            expired.terminal().decided_us,
            expired.end_us()
        ),
        (
            Outcome::Expired,
            DUE_US + OVERSLEPT_US,
            DUE_US + OVERSLEPT_US
        ),
        "the expiry at the clock read behind the deadline"
    );
    assert_eq!(
        lock.sleepers(tickets[0].entry),
        (false, 0),
        "each park left the entry's count"
    );
}

/// A START THE TABLE REFUSES TO TAKE BACK LEAVES ITS REQUEST'S DEADLINE. A queued get is handed out, and its start comes back under a key the table gave to no request, the generation below the start's own in a table whose entries begin at the first, which the table refuses. A wait entered behind that refusal is asked to the request's own deadline at each park, which the timer holds it to: it reads the request pending one microsecond short of that deadline, parks again, and returns the expiry stamped at its clock read behind it. A refused return that moved the request's deadline, to its attempt among others, has the wait ask for another time or return an expiry stamped ahead of the deadline; a take alone does not tell the two apart where it answers `Pending` from the entry's mark.
#[test]
fn a_wait_behind_a_start_the_table_refused_to_take_back_ends_at_the_request_s_own_deadline() {
    let hand = Arc::new(Hand::default());
    let timer = Unsignalled {
        hand: Arc::clone(&hand),
        reads: AtomicUsize::new(0),
    };
    let (lock, tickets) = queued_gets(1, timer, DUE_US);
    let mut work = Vec::with_capacity(1);
    lock.drain(&mut work);
    let Some(Work::Start { started, submit }) = work.pop() else {
        panic!("the request starts");
    };
    let mut unissued = started;
    unissued.generation -= 1;
    let kept = lock.unstarted(unissued, submit);
    assert!(
        kept.is_err(),
        "the table takes back no start under a key it gave to no request"
    );
    let expired = done(lock.wait(tickets[0]));
    assert_eq!(
        hand.parked.load(Ordering::SeqCst),
        2,
        "the wait parked to the request's deadline, short of it and then past it"
    );
    assert_eq!(
        (
            expired.terminal().outcome,
            expired.terminal().decided_us,
            expired.end_us()
        ),
        (
            Outcome::Expired,
            DUE_US + OVERSLEPT_US,
            DUE_US + OVERSLEPT_US
        ),
        "the expiry at the clock read behind the request's own deadline"
    );
}

/// [`Signalled`] behind one return with neither a signal nor a deadline on each thread: a thread's first wait returns at once, the table held throughout, and each later one blocks until a signal. Each is counted where it begins.
struct OnceUnsignalled(Signalled);

impl Timer for OnceUnsignalled {
    fn now_us(&self) -> u64 {
        self.0.now_us()
    }

    fn wait<'a>(
        &self,
        table: MutexGuard<'a, Table>,
        wake: &Condvar,
        until_us: u64,
    ) -> MutexGuard<'a, Table> {
        thread_local! {
            /// Whether the calling thread's first wait has returned.
            static RETURNED: Cell<bool> = const { Cell::new(false) };
        }
        if RETURNED.replace(true) {
            return self.0.wait(table, wake, until_us);
        }
        (self.0).0.parked.fetch_add(1, Ordering::SeqCst);
        table
    }
}

/// A waiter that waits again behind a return with its condition unchanged is counted parked again, and its request's publication wakes it there. Three waiters of one driven request each return once from their wait with neither a signal nor the deadline, read the request pending and park a second time, under a wait that then returns at a signal alone. The lock counts all three on the entry in that second park, and one publication of the request's terminal wakes them inside the case's time bound: one reads the terminal and the others `Gone`. A wait whose second park left the entry's count would leave the entry read as short of its three waiters, and a publication that read nobody parked there would signal nobody.
#[test]
fn a_waiter_parked_again_behind_an_unchanged_condition_is_counted_and_woken_by_its_publication() {
    let hand = Arc::new(Hand::default());
    let timer = OnceUnsignalled(Signalled(Arc::clone(&hand)));
    let (lock, tickets) = queued_gets(1, timer, DUE_US);
    let mut work = Vec::new();
    let (now_us, _) = lock.drain(&mut work);
    let parked = parked_readers(&lock, &hand, tickets[0], |done| done.terminal().outcome);
    assert!(
        hand.parked.load(Ordering::SeqCst) >= 2 * WAITERS,
        "each waiter began a second wait"
    );
    assert_eq!(
        lock.sleepers(tickets[0].entry),
        (false, WAITERS as u32),
        "each is counted in its second park"
    );
    let mut reports: Vec<_> = (completions(work, now_us).into_iter())
        .map(|(started, terminal)| Report::Ended { started, terminal })
        .collect();
    assert_eq!(lock.publish(&mut reports), 0, "the table took the terminal");
    let read = woken(parked, "the publication woke each waiter parked again");
    assert_eq!(read, (WAITERS - 1, vec![Outcome::Complete]));
}

/// NO LOST WAKE for the stop: with three waiters parked on a queued request and no deadline that comes by itself, the stop wakes them; one reads `Stopped` and the others `Gone`.
#[test]
fn a_stop_wakes_the_parked_waiters_of_a_request_it_ends() {
    let (lock, hand, ticket) = signalled();
    let parked = parked_waiters(&lock, &hand, ticket);
    lock.close();
    lock.stop();
    let read = woken(parked, "the stop woke the waiters");
    assert_eq!(read, (WAITERS - 1, vec![Outcome::Stopped]));
}

/// `contain` wakes all three waiters on one ticket and the parked polling thread. One waiter receives `Contained`; the other two receive `Gone`. The second ticket reads `Pending` before `contain` and `Contained` afterward, with a decision time of 5 µs and a deadline of 10 µs. The next turn answers closed, and a lend, a get and the refusal of a put through an earlier loan each answer `Contained`.
#[test]
fn a_containment_wakes_the_parked_waiters_and_the_parked_idle_and_answers_contained() {
    let hand = Arc::new(Hand::default());
    let table = Table::new(3, LIMITS);
    let lock = Arc::new(Shared::new(table, Signalled(Arc::clone(&hand))));
    let submit = |mark: u64| {
        let queued = lock.submit(KEY, Request::Get, mark, DUE_US);
        queued.expect("a free entry takes the get").ticket
    };
    let (waited, unread) = (submit(1), submit(2));
    let lent = lock.lend().expect("the third entry is free");
    // A turn starts both requests, so the table holds no work and the idle parks.
    let mut work = Vec::with_capacity(4);
    assert_eq!(lock.drain(&mut work), (0, false));
    assert_eq!(work.len(), 2, "both requests are driven");
    let polling = {
        let lock = Arc::clone(&lock);
        thread::spawn(move || lock.idle(DUE_US + 1))
    };
    let clock = Instant::now();
    while !lock.sleepers(waited.entry).0 {
        assert!(clock.elapsed() < PROMPT, "the idle reaches its wait");
        thread::yield_now();
    }
    let parked = parked_waiters(&lock, &hand, waited);
    hand.now_us.store(5, Ordering::SeqCst);
    assert!(matches!(
        lock.take(unread),
        Taken::Pending {
            deadline_us: DUE_US
        }
    ));
    assert!(!lock.contained());

    lock.contain();
    let read = woken(parked, "the containment woke the waiters");
    assert_eq!(read, (WAITERS - 1, vec![Outcome::Contained]));
    // `Signalled` returns from a wait only on a signal. The `PROMPT` check makes a missed wake fail the test before `join` can block.
    let contained = Instant::now();
    while !polling.is_finished() {
        let prompt = contained.elapsed() < PROMPT;
        assert!(prompt, "the containment wakes the parked idle");
        thread::yield_now();
    }
    polling.join().expect("the woken idle returned");
    assert!(lock.contained());
    let ended = done(lock.take(unread));
    assert_eq!(
        (ended.terminal().outcome, ended.terminal().decided_us),
        (Outcome::Contained, 5),
        "the take asked the table five microseconds ahead of the deadline"
    );
    assert_eq!(ended.end_us(), 5);
    lock.release(ended).unwrap();
    assert_eq!(
        lock.drain(&mut work),
        (5, true),
        "the turn behind the containment answers closed"
    );
    assert_eq!(work.len(), 2, "a contained table hands out no work");
    assert_eq!(lock.refuse(lent).unwrap().cause, Refusal::Contained);
    assert_eq!(lock.lend().unwrap_err().cause, Refusal::Contained);
    let refused = lock.submit(KEY, Request::Get, 3, FAR_US).unwrap_err();
    assert_eq!(refused.cause, Refusal::Contained);
}

/// A SIGNAL GOES WHERE A THREAD IS PARKED, the marks' side, over a clock the case moves by hand. With nobody parked the lock marks no polling thread and counts no waiter. Three waiters parked on one ticket are counted three, and behind the take that wakes them the count is zero again. A polling thread parked in its idle is marked, and behind the close that wakes it the mark is down. A wait or an idle that parked unmarked would be signalled by no later call, which the lock's model shows in two controls.
#[test]
fn the_lock_counts_its_parked_waiters_and_marks_its_parked_polling_thread_until_each_wakes() {
    let (lock, hand, ticket) = signalled();
    assert_eq!(lock.sleepers(ticket.entry), (false, 0), "nobody is parked");
    let parked = parked_waiters(&lock, &hand, ticket);
    assert_eq!(lock.sleepers(ticket.entry), (false, WAITERS as u32));
    hand.now_us.store(DUE_US, Ordering::SeqCst);
    let expired = done(lock.take(ticket));
    let read = woken(parked, "the take woke every waiter it counted");
    assert_eq!(read, (WAITERS, vec![]), "each waiter reads gone");
    assert_eq!(
        lock.sleepers(ticket.entry),
        (false, 0),
        "each left the count"
    );
    lock.release(expired).unwrap();
    let began = hand.parked.load(Ordering::SeqCst);
    let polling = {
        let lock = Arc::clone(&lock);
        thread::spawn(move || lock.idle(DUE_US + 1))
    };
    let clock = Instant::now();
    while hand.parked.load(Ordering::SeqCst) == began {
        assert!(clock.elapsed() < PROMPT, "the idle reaches its wait");
        thread::yield_now();
    }
    assert_eq!(lock.sleepers(ticket.entry), (true, 0), "the idle is marked");
    lock.close();
    // The idle's wait returns at a signal alone, so the join stands behind a bound on the thread's end: a close that signalled nothing fails the case in place of hanging it.
    let closed = Instant::now();
    while !polling.is_finished() {
        assert!(closed.elapsed() < PROMPT, "the close wakes the marked idle");
        thread::yield_now();
    }
    polling.join().expect("the woken idle returned");
    assert_eq!(lock.sleepers(ticket.entry), (false, 0), "the mark is down");
}

/// How long a probe waits for the table's lock where its case expects the lock held: behind this bound the probe reads the lock as held.
const HELD: Duration = Duration::from_millis(100);

/// What a probing clock shares with its case: how long the next read's probe waits, the lock it probes, what the probe's thread does while the read stands, the reading it holds the clock at, what each probe found, and the probes' threads.
#[derive(Default)]
struct Probe {
    /// The bound of the next read's probe, in microseconds; zero while no read is to be probed.
    armed_us: AtomicU64,
    lock: OnceLock<Weak<Shared<Probing>>>,
    /// The calls the next probe's thread makes on the lock in place of asking for it: the probe then finds whether those calls returned while the read stood.
    beside: Mutex<Option<Beside>>,
    /// The one reading every read of the clock answers while it is not zero: a call then reads the clock at exactly the time its case gave it.
    fixed_us: AtomicU64,
    free: Mutex<Vec<bool>>,
    probers: Mutex<Vec<JoinHandle<()>>>,
}

type Beside = fn(&Shared<Probing>, &Probe);

/// The production clock, whose armed read asks for the table's lock from another thread and notes whether that thread got it within the armed bound while the read stood. A read under the lock keeps the prober out for the whole of the bound; a read ahead of the lock lets it through. Where the case names calls for the prober to make in place of that ask, the read notes whether they returned within the bound: under a read that stands inside a section, a call that takes no lock returns and one that asks for it stands for the whole of the bound. The case arms [`HELD`] where it expects the prober kept out and [`PROMPT`] where it expects it to return. A prober that a stalled host holds back past `HELD` lets a wrong read pass where the case expects it kept out, and one held back past `PROMPT` fails a right read where the case expects it to return.
struct Probing(Monotonic, Arc<Probe>);

impl Timer for Probing {
    fn now_us(&self) -> u64 {
        let probe = &self.1;
        let bound_us = probe.armed_us.swap(0, Ordering::SeqCst);
        if bound_us != 0 {
            let lock = probe.lock.get().and_then(Weak::upgrade);
            let lock = lock.expect("the case names the lock it probes");
            let (came, comes) = mpsc::channel();
            let beside = probe.beside.lock().unwrap().take();
            let shared = Arc::clone(probe);
            let prober = thread::spawn(move || {
                match beside {
                    Some(beside) => beside(&lock, &shared),
                    None => drop(lock.counters()),
                }
                // The read may have gone on: its end of the channel is closed then.
                let _ = came.send(());
            });
            let bound = Duration::from_micros(bound_us);
            let free = comes.recv_timeout(bound).is_ok();
            probe.free.lock().unwrap().push(free);
            probe.probers.lock().unwrap().push(prober);
        }
        match probe.fixed_us.load(Ordering::SeqCst) {
            0 => self.0.now_us(),
            fixed_us => fixed_us,
        }
    }

    fn wait<'a>(
        &self,
        table: MutexGuard<'a, Table>,
        wake: &Condvar,
        until_us: u64,
    ) -> MutexGuard<'a, Table> {
        self.0.wait(table, wake, until_us)
    }
}

/// INSTANTS, by the side of the table's lock each clock read stands on. A submit, a lend and a put read their time at their entry, ahead of the lock, so another thread takes the lock while the read stands. A turn that takes work, a publication, a take, the stop and a wait read theirs inside the section that writes with it, so another thread gets the lock only behind that section: a time read ahead of the lock can stand before an instant another call published meanwhile. AN EMPTY TURN TAKES NO LOCK: a turn that reads the word false, the first turn of a new table and the turn behind one that took the work, and an idle whose time has come read theirs with no lock, a publication of no report reads none, each of the three returns while another call's section holds the lock, and a turn behind the close reads inside its section again, as does the turn behind that one.
#[test]
fn each_call_reads_its_clock_on_its_own_side_of_the_table_s_lock() {
    let probe = Arc::new(Probe::default());
    let clock = Probing(Monotonic::start(), Arc::clone(&probe));
    let lock = Arc::new(Shared::new(Table::new(2, LIMITS), clock));
    assert!(probe.lock.set(Arc::downgrade(&lock)).is_ok());
    // Whether the table's lock was free while the one clock read of `call` stood, asked for `bound`.
    let free_at = |bound: Duration, call: &mut dyn FnMut()| {
        let bound_us = u64::try_from(bound.as_micros()).expect("a bound of microseconds");
        probe.armed_us.store(bound_us, Ordering::SeqCst);
        call();
        let read = probe.armed_us.load(Ordering::SeqCst) == 0;
        assert!(read, "the call read the clock");
        let free = probe.free.lock().unwrap().pop();
        free.expect("the call's clock read was probed")
    };
    let ahead = |call: &mut dyn FnMut()| free_at(PROMPT, call);
    let inside = |call: &mut dyn FnMut()| !free_at(HELD, call);

    let mut none = Vec::new();
    let mut turned = None;
    let empty = &mut || turned = Some(lock.drain(&mut none));
    assert!(
        ahead(empty),
        "a turn with no work reads its time with no lock"
    );
    assert!(matches!(turned, Some((_, false))), "admission is open");
    assert!(none.is_empty(), "an empty table hands out no work");
    assert!(
        ahead(&mut || lock.idle(0)),
        "an idle whose time has come reads the clock with no lock"
    );
    // A publication of no report stamps nothing, so the read armed here is still owed behind the call.
    probe.armed_us.store(1, Ordering::SeqCst);
    assert_eq!(lock.publish(&mut Vec::new()), 0, "no report, none refused");
    assert_eq!(
        probe.armed_us.swap(0, Ordering::SeqCst),
        1,
        "a publication of no report reads no clock"
    );

    // The requests' deadline stands behind the probes above, each of which may wait for its prober.
    let far_us = lock.now_us() + FAR_US;
    let mut first = None;
    let submit = &mut || first = Some(lock.submit(KEY, Request::Get, 1, far_us));
    assert!(
        ahead(submit),
        "a submit reads its attempt ahead of the lock"
    );
    let first = first.unwrap().expect("a free entry takes the get").ticket;
    let mut lent = None;
    let lend = &mut || lent = Some(lock.lend());
    assert!(ahead(lend), "a lend reads its attempt ahead of the lock");
    let mut lent = lent.unwrap().ok();
    let mut second = None;
    let put = &mut || {
        let lent = lent.take().expect("the other entry is lent");
        second = Some(lock.put(lent, KEY, Request::Get, 2, far_us).unwrap());
    };
    assert!(ahead(put), "a put reads its time ahead of the lock");
    let second = second
        .unwrap()
        .expect("the lent entry takes the get")
        .ticket;

    let mut work = Vec::with_capacity(4);
    let mut turned = None;
    let turn = &mut || turned = Some(lock.drain(&mut work));
    assert!(inside(turn), "a turn reads its time inside its section");
    assert!(matches!(turned, Some((_, false))), "admission is open");
    // The turn that took the work wrote the word from a table it left with none, so the turn directly behind it, ahead of any publication, takes no lock again.
    let mut after = None;
    let next = &mut || after = Some(lock.drain(&mut none));
    assert!(
        ahead(next),
        "a turn behind the one that took the work reads its time with no lock"
    );
    assert!(matches!(after, Some((_, false))), "admission is open");
    assert!(none.is_empty(), "a drained table hands out no work");
    let mut starts = work.into_iter().map(|work| match work {
        Work::Start { started, submit } => (started, submit),
        other => panic!("the turn starts both requests: {other:?}"),
    });
    let (Some((started, submit)), Some(_driven)) = (starts.next(), starts.next()) else {
        panic!("the turn starts both requests");
    };
    let terminal = Terminal::of(submit, Outcome::Complete, lock.now_us());
    let mut reports = vec![
        Report::Ended { started, terminal },
        Report::Retired { started },
    ];
    let mut refused = None;
    let publish = &mut || refused = Some(lock.publish(&mut reports));
    assert!(
        inside(publish),
        "a publication reads its end inside its section"
    );
    assert_eq!(refused, Some(0), "the table took both reports");
    let mut read = None;
    let take = &mut || read = Some(lock.take(first));
    assert!(inside(take), "a take reads its time under the lock");
    let read = done(read.unwrap());
    assert_eq!(read.terminal().outcome, Outcome::Complete);
    lock.release(read).unwrap();
    // The same calls with the lock held. A take reads its time under the lock, as the probe above found, and while that read stands the probe's thread turns the table, which has no work, publishes no report and idles to the clock's own reading, in place of asking for the lock. Each returns while the read stands; one that asked for the lock would stand behind the take's section for the probe's whole bound. The clock stands at one reading for the idle, so the idle's time is exactly the clock's, and an idle that took the lock at the equal time stands behind that section.
    let unlocked: Beside = |lock, probe| {
        let mut none = Vec::new();
        assert!(matches!(lock.drain(&mut none), (_, false)) && none.is_empty());
        assert_eq!(lock.publish(&mut Vec::new()), 0);
        let fixed_us = lock.now_us() + 1;
        probe.fixed_us.store(fixed_us, Ordering::SeqCst);
        lock.idle(fixed_us);
        probe.fixed_us.store(0, Ordering::SeqCst);
    };
    *probe.beside.lock().unwrap() = Some(unlocked);
    let gone = &mut || assert!(matches!(lock.take(first), Taken::Gone));
    assert!(
        ahead(gone),
        "a turn with no work, a publication of no report and a due idle return while a section holds the lock"
    );
    // The close's own store of the word: no stop stands between the close and the turns that read it. The turn's section writes the word from the closed table, so the turn behind it reads the close as well.
    lock.close();
    let mut work = Vec::new();
    let (mut turned, mut again) = (None, None);
    let closed = &mut || turned = Some(lock.drain(&mut work));
    assert!(
        inside(closed),
        "a turn behind the close reads its time inside its section"
    );
    assert!(matches!(turned, Some((_, true))), "admission is closed");
    let closed = &mut || again = Some(lock.drain(&mut work));
    assert!(
        inside(closed),
        "a second turn behind the close reads its time inside its section"
    );
    assert!(matches!(again, Some((_, true))), "admission stays closed");
    assert!(work.is_empty(), "a closed table starts no request");
    assert!(
        inside(&mut || lock.stop()),
        "the stop reads its time under the lock"
    );
    let mut stopped = None;
    let wait = &mut || stopped = Some(lock.wait(second));
    assert!(inside(wait), "a wait reads its time under the lock");
    assert_eq!(done(stopped.unwrap()).terminal().outcome, Outcome::Stopped);
    let probers: Vec<_> = probe.probers.lock().unwrap().drain(..).collect();
    assert_eq!(
        probers.len(),
        14,
        "each of the fourteen calls was probed once"
    );
    for prober in probers {
        prober.join().unwrap();
    }
}

/// AN EMPTY TURN TAKES NO LOCK, by the turn's time: a turn that answers open read its time ahead of the release of a close. While the one clock read of a turn of a table with no work stands, the probe's thread closes admission, and the close returns there, since that read holds no lock. The turn then reads the word again, finds the close's write and takes its section, which answers closed. One read of the word ahead of the clock's read answers open here, with a time read behind the close's return: the polling side would hand that time to its driver, which ends a request whose deadline came behind the close, where a turn that read its time inside its section ahead of the close ends none.
#[test]
fn a_turn_that_read_its_time_behind_a_close_answers_closed() {
    let probe = Arc::new(Probe::default());
    let clock = Probing(Monotonic::start(), Arc::clone(&probe));
    let lock = Arc::new(Shared::new(Table::new(1, LIMITS), clock));
    assert!(probe.lock.set(Arc::downgrade(&lock)).is_ok());
    let closes: Beside = |lock, _| lock.close();
    *probe.beside.lock().unwrap() = Some(closes);
    let bound_us = u64::try_from(PROMPT.as_micros()).expect("a bound of microseconds");
    probe.armed_us.store(bound_us, Ordering::SeqCst);
    let mut none = Vec::new();
    let (_, closed) = lock.drain(&mut none);
    let returned = probe.free.lock().unwrap().pop();
    assert_eq!(
        returned,
        Some(true),
        "the close returned while the turn's first clock read stood"
    );
    assert!(
        closed,
        "a turn that read its time behind the close answers closed"
    );
    assert!(none.is_empty(), "a closed table hands out no work");
    let probers: Vec<_> = probe.probers.lock().unwrap().drain(..).collect();
    for prober in probers {
        prober.join().unwrap();
    }
}

/// AN EMPTY TURN TAKES NO LOCK, at the lock's construction: the word's first value is the table's own answer. A lock built over a table whose admission is closed answers closed at its first turn, where a first value of false, whatever the table holds, answers open.
#[test]
fn a_lock_built_over_a_closed_table_answers_closed_at_its_first_turn() {
    let mut table = Table::new(1, LIMITS);
    table.close();
    let lock = Shared::new(table, Monotonic::start());
    let mut work = Vec::new();
    assert!(
        matches!(lock.drain(&mut work), (_, true)),
        "the first turn reads the close the table came with"
    );
    assert!(work.is_empty(), "a closed table hands out no work");
}

/// AN EMPTY TURN TAKES NO LOCK behind a stop that no close came ahead of: the stop closes admission itself and writes the word, so the turn behind it answers closed, where a stop that left the word answers open.
#[test]
fn a_turn_behind_a_stop_alone_answers_closed() {
    let lock = Shared::new(Table::new(1, LIMITS), Monotonic::start());
    lock.stop();
    let mut work = Vec::new();
    assert!(
        matches!(lock.drain(&mut work), (_, true)),
        "the turn reads the close the stop made"
    );
    assert!(work.is_empty(), "a stopped table hands out no work");
}

/// AN EMPTY TURN TAKES NO LOCK behind a section that took the table's last work away: the section writes the word false, so the turn behind it reads its time with no lock. Four such sections stand here, each over a table whose one piece of work it removes: a take and a wait that end a queued request at its deadline, the clock held at that deadline, a publication that retires a request whose cancel no turn took, and a discharge that drops such a cancel. A section that left the word as it stood sends the next turn into its own section, where the probe finds the lock held.
#[test]
fn a_turn_behind_a_section_that_took_the_last_work_away_takes_no_lock() {
    let probe = Arc::new(Probe::default());
    let clock = Probing(Monotonic::start(), Arc::clone(&probe));
    let lock = Arc::new(Shared::new(Table::new(1, LIMITS), clock));
    assert!(probe.lock.set(Arc::downgrade(&lock)).is_ok());
    let bound_us = u64::try_from(PROMPT.as_micros()).expect("a bound of microseconds");
    let turn_behind = |removal: &str| {
        probe.armed_us.store(bound_us, Ordering::SeqCst);
        let mut none = Vec::new();
        let turned = lock.drain(&mut none);
        let free = probe.free.lock().unwrap().pop();
        assert_eq!(
            free,
            Some(true),
            "a turn behind {removal} reads its time with no lock"
        );
        assert!(matches!(turned, (_, false)) && none.is_empty());
    };
    let queued = || {
        let deadline_us = lock.now_us() + FAR_US;
        let get = lock.submit(KEY, Request::Get, 1, deadline_us);
        (
            get.expect("the free entry takes the get").ticket,
            deadline_us,
        )
    };
    // The call's one clock read stands at `deadline_us`, so it ends the queued request there.
    let at = |deadline_us: u64, call: &dyn Fn() -> Taken| {
        probe.fixed_us.store(deadline_us, Ordering::SeqCst);
        let expired = done(call());
        probe.fixed_us.store(0, Ordering::SeqCst);
        assert_eq!(expired.terminal().outcome, Outcome::Expired);
        lock.release(expired).unwrap();
    };

    let (ticket, deadline_us) = queued();
    at(deadline_us, &|| lock.take(ticket));
    turn_behind("a take that ended the one queued request");
    let (ticket, deadline_us) = queued();
    at(deadline_us, &|| lock.wait(ticket));
    turn_behind("a wait that ended the one queued request");
    let (ticket, _) = queued();
    let mut work = Vec::with_capacity(2);
    let (now_us, _) = lock.drain(&mut work);
    let Some(Work::Start { started, submit }) = work.pop() else {
        panic!("the request starts");
    };
    assert!(lock.cancel(ticket), "the driven request is cancelled");
    let terminal = Terminal::of(submit, Outcome::Cancelled, now_us);
    let mut reports = vec![
        Report::Ended { started, terminal },
        Report::Retired { started },
    ];
    assert_eq!(lock.publish(&mut reports), 0, "the table took both reports");
    turn_behind("a publication that retired a request whose cancel no turn took");
    let (ticket, _) = queued();
    let (_, closed) = lock.drain(&mut work);
    assert!(
        !closed && matches!(work.pop(), Some(Work::Start { .. })),
        "the request starts"
    );
    assert!(lock.cancel(ticket), "the driven request is cancelled");
    lock.discharge();
    turn_behind("a discharge that dropped the cancel no turn took");

    let probers: Vec<_> = probe.probers.lock().unwrap().drain(..).collect();
    assert_eq!(probers.len(), 4, "each of the four turns was probed once");
    for prober in probers {
        prober.join().unwrap();
    }
}

/// PENDING NEEDS NO LOCK. A turn's section stands inside the table's lock at its clock read, and while that read stands the probe's thread takes the tickets of the two requests the turn is about to start, one queued by a submit and one by a put, in place of asking for the lock. Each take returns `Pending` with its request's deadline while the read stands; a take that asked for the lock would stand behind the turn's section for the probe's whole bound. The probe's calls capture nothing, so the two requests are ones that thread names by itself: the first request of each of the table's two entries, with deadlines at [`FAR_US`] on the lock's clock and one microsecond behind it.
#[test]
fn a_take_of_a_pending_ticket_returns_while_a_turn_s_section_holds_the_table_s_lock() {
    /// The ticket of an entry's first request.
    fn first(entry: u32) -> Ticket {
        let generation = 1;
        Ticket { entry, generation }
    }
    let probe = Arc::new(Probe::default());
    let clock = Probing(Monotonic::start(), Arc::clone(&probe));
    let lock = Arc::new(Shared::new(Table::new(2, LIMITS), clock));
    assert!(probe.lock.set(Arc::downgrade(&lock)).is_ok());
    let queued = lock.submit(KEY, Request::Get, 1, FAR_US);
    let submitted = queued.expect("a free entry takes the get").ticket;
    let lent = lock.lend().expect("the other entry is lent");
    let queued = lock.put(lent, KEY, Request::Get, 2, FAR_US + 1).unwrap();
    let put = queued.expect("the lent entry takes the get").ticket;
    assert_eq!(
        (submitted, put),
        (first(0), first(1)),
        "the two requests are the first of the table's two entries"
    );

    let takes: Beside = |lock, _| {
        for (entry, deadline_us) in [(0, FAR_US), (1, FAR_US + 1)] {
            let taken = lock.take(first(entry));
            assert!(
                matches!(taken, Taken::Pending { deadline_us: read } if read == deadline_us),
                "each take reads its request pending to its own deadline: {taken:?}"
            );
        }
    };
    *probe.beside.lock().unwrap() = Some(takes);
    let bound_us = u64::try_from(PROMPT.as_micros()).expect("a bound of microseconds");
    probe.armed_us.store(bound_us, Ordering::SeqCst);
    let mut work = Vec::with_capacity(4);
    let (_, closed) = lock.drain(&mut work);
    assert!(!closed, "admission is open");
    // The probe's thread is joined first: a take that read another answer than its request's failed there.
    let probers: Vec<_> = probe.probers.lock().unwrap().drain(..).collect();
    for prober in probers {
        let ended = prober.join();
        assert!(
            ended.is_ok(),
            "each take reads its request pending to its own deadline"
        );
    }
    let returned = probe.free.lock().unwrap().pop();
    assert_eq!(
        returned,
        Some(true),
        "a pending take returns while the turn's section holds the lock"
    );
    assert!(
        matches!(work[..], [Work::Start { .. }, Work::Start { .. }]),
        "the held turn started both requests"
    );
}

/// A take's answer at each state of its ticket, under a clock the case moves by hand, over one entry that six requests take in turn. A queued and a driven request read `Pending` with their deadline; a cancelled one reads `Gone`; a ticket of an earlier generation reads `Gone` beside the entry's next request, which reads `Pending`; a published terminal is read once and then `Gone`; a take at the deadline writes `Expired`; and behind the stop a request reads `Stopped`. A lock that left a request's mark standing behind its cancel, its publication or the stop would answer `Pending` there. Behind an expiry the clock stands at or past the deadline, where a take asks the table whatever the mark reads, so the case moves its clock back by one microsecond behind each of the three expiries, a take's, a turn's and a wait's: a lock that left the mark standing there then answers `Pending` for a request whose terminal is written.
#[test]
fn a_take_answers_pending_for_a_queued_or_driven_request_alone() {
    let hand = Arc::new(Hand::default());
    let lock = Shared::new(Table::new(1, LIMITS), Signalled(Arc::clone(&hand)));
    let pending = |ticket: Ticket, deadline_us: u64| matches!(lock.take(ticket), Taken::Pending { deadline_us: read } if read == deadline_us);
    let submit = |deadline_us: u64| {
        let queued = lock.submit(KEY, Request::Get, deadline_us, deadline_us);
        queued.expect("the free entry takes the get").ticket
    };
    let start = || {
        let mut work = Vec::with_capacity(2);
        let (now_us, _) = lock.drain(&mut work);
        match work.pop() {
            Some(Work::Start { started, submit }) => (started, submit, now_us),
            other => panic!("the turn starts the queued request: {other:?}"),
        }
    };
    let answer = |started: Started, terminal: Terminal| {
        let mut reports = vec![
            Report::Ended { started, terminal },
            Report::Retired { started },
        ];
        assert_eq!(lock.publish(&mut reports), 0, "the table took both reports");
    };

    let first = submit(10);
    assert!(pending(first, 10), "a queued request is pending");
    let past = Ticket {
        entry: first.entry + 1,
        ..first
    };
    assert!(
        matches!(lock.take(past), Taken::Gone),
        "a ticket of an entry past the table names none"
    );
    let (started, submit_first, now_us) = start();
    assert!(pending(first, 10), "a driven request is pending");
    assert!(lock.cancel(first));
    assert!(
        matches!(lock.take(first), Taken::Gone),
        "a cancelled one is gone"
    );
    answer(
        started,
        Terminal::of(submit_first, Outcome::Complete, now_us),
    );

    let second = submit(20);
    assert_eq!(
        (second.entry, second.generation),
        (first.entry, first.generation + 1)
    );
    assert!(
        matches!(lock.take(first), Taken::Gone),
        "an earlier ticket names none"
    );
    assert!(pending(second, 20), "the entry's next request is pending");
    let (started, submit_second, now_us) = start();
    answer(
        started,
        Terminal::of(submit_second, Outcome::Complete, now_us),
    );
    let read = done(lock.take(second));
    assert_eq!(read.terminal().outcome, Outcome::Complete);
    assert!(
        matches!(lock.take(second), Taken::Gone),
        "a terminal is read once"
    );
    lock.release(read).unwrap();

    let third = submit(30);
    hand.now_us.store(29, Ordering::SeqCst);
    assert!(pending(third, 30), "one microsecond ahead of the deadline");
    hand.now_us.store(30, Ordering::SeqCst);
    let read = done(lock.take(third));
    assert_eq!(read.terminal().outcome, Outcome::Expired);
    // The clock stands back ahead of the deadline: a take that found the request's mark standing would answer from it and not from the table.
    hand.now_us.store(29, Ordering::SeqCst);
    assert!(
        matches!(lock.take(third), Taken::Gone),
        "an expiry a take wrote and removed is gone"
    );
    hand.now_us.store(30, Ordering::SeqCst);
    lock.release(read).unwrap();

    let queued = submit(50);
    hand.now_us.store(50, Ordering::SeqCst);
    let mut work = Vec::with_capacity(2);
    lock.drain(&mut work);
    assert!(work.is_empty(), "the turn expired the queued request");
    hand.now_us.store(49, Ordering::SeqCst);
    let read = done(lock.take(queued));
    assert_eq!(read.terminal().outcome, Outcome::Expired);
    hand.now_us.store(50, Ordering::SeqCst);
    lock.release(read).unwrap();

    let waited = submit(60);
    hand.now_us.store(60, Ordering::SeqCst);
    let read = done(lock.wait(waited));
    assert_eq!(read.terminal().outcome, Outcome::Expired);
    hand.now_us.store(59, Ordering::SeqCst);
    assert!(
        matches!(lock.take(waited), Taken::Gone),
        "an expiry a wait wrote and removed is gone"
    );
    hand.now_us.store(60, Ordering::SeqCst);
    lock.release(read).unwrap();

    let last = submit(70);
    assert!(pending(last, 70));
    lock.stop();
    let read = done(lock.take(last));
    assert_eq!(read.terminal().outcome, Outcome::Stopped);
    lock.release(read).unwrap();
}

/// A refused call prints as one line: its cause by name, and what that cause says of the call, for each of the four causes a handle answers.
///
/// The case rejects a line that prints the cause's name alone, and one that gives two causes one sentence.
#[test]
fn a_refused_call_s_line_names_its_cause_and_what_it_says_of_the_call() {
    let rows = [
        (
            Refusal::Busy,
            "the call is refused as Busy: the completion table holds no free entry",
        ),
        (
            Refusal::Invalid,
            "the call is refused as Invalid: the deadline is not after the call, the versions are out of order, a length is above its cap, the time to live is zero, or a put's lengths differ from the bytes written on its loan",
        ),
        (
            Refusal::Stopped,
            "the call is refused as Stopped: admission is closed: the runtime's stop began, or its polling thread has ended",
        ),
        (
            Refusal::Contained,
            "the call is refused as Contained: the runtime is contained: admission is closed from its containment on, in the stop's place where a stop began ahead of it",
        ),
    ];
    for (cause, line) in rows {
        let refused = Refused {
            cause,
            attempted_us: 7,
        };
        assert_eq!(refused.to_string(), line);
    }
}
