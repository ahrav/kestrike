//! The completion table's cases: each refusal and what it leaves, one request from its submit to its entry's next generation, the terminals a take, a stop and an unstarted deadline write, a cancel in each state, and a buffer that moves and is never copied. One case holds the refusals to their order, one the dropped results to the count of the late ones, and one the calls to the allocation count read after `Table::new`.

use super::operation::{Limits, Outcome, Refusal, Request, Terminal};
use super::table::{Counters, Done, Table, Taken, Ticket, Work};

/// The caps of every case's table: a buffer of 16 bytes.
const LIMITS: Limits = Limits {
    metadata_cap: 4,
    body_cap: 12,
};

const KEY: [u8; 32] = [7; 32];

/// A get of [`KEY`] submitted at `now_us` with its deadline `wait_us` later, marked by `intended_us`.
fn get(table: &mut Table, intended_us: u64, now_us: u64, wait_us: u64) -> Result<Ticket, Refusal> {
    table.submit(KEY, Request::Get, intended_us, now_us + wait_us, now_us)
}

/// The polling side's next work as a started request: its entry, and the terminal a turn at `now_us` answers it with.
fn start(table: &mut Table, now_us: u64, outcome: Outcome) -> (u32, Terminal) {
    match table.next(now_us) {
        Some(Work::Start { entry, submit }) => (entry, Terminal::of(submit, outcome, now_us)),
        other => panic!("the table hands a queued request on: {other:?}"),
    }
}

fn done(taken: Taken) -> Done {
    match taken {
        Taken::Done(done) => done,
        other => panic!("the take removes a terminal: {other:?}"),
    }
}

fn stamps(done: &Done) -> (Outcome, u64, u64, Option<u64>) {
    let terminal = done.terminal();
    (
        terminal.outcome,
        terminal.decided_us,
        done.end_us(),
        terminal.admitted_us,
    )
}

fn put(metadata_len: u32, body_len: u32, ttl_ms: u32) -> Request {
    Request::Put {
        version: crate::storage::CacheVersion(1),
        metadata_len,
        body_len,
        ttl_ms,
    }
}

fn counters(entries_in_use: u32, busy: u64, late_results: u64) -> Counters {
    Counters {
        entries_in_use,
        busy,
        late_results,
    }
}

/// A table with no free entry refuses a lend and a submit `Busy`, counts each, and leaves its requests as they were.
#[test]
fn a_full_table_refuses_busy_and_leaves_its_requests_as_they_were() {
    let mut table = Table::new(2, LIMITS);
    let lent = table.lend(10).unwrap();
    let queued = get(&mut table, 1, 11, 100).unwrap();
    assert_eq!(table.counters(), counters(2, 0, 0));

    assert_eq!(get(&mut table, 2, 12, 100), Err(Refusal::Busy));
    assert_eq!(table.lend(13).unwrap_err(), Refusal::Busy);
    assert_eq!(table.counters(), counters(2, 2, 0));
    assert!(
        matches!(table.take(queued, 14), Taken::Pending { deadline_us: 111 }),
        "the queued request is untouched"
    );
    table.unlend(lent);
    assert_eq!(table.counters(), counters(1, 2, 0));
    assert!(
        get(&mut table, 3, 15, 100).is_ok(),
        "the returned entry serves"
    );
}

/// The table returns `Invalid` for invalid requests and `Stopped` for calls after close. A refused put preserves its entry's generation, so the first successful request receives a generation-0 ticket.
#[test]
fn each_refusal_names_its_cause_and_returns_the_entry_at_its_generation() {
    let mut table = Table::new(1, LIMITS);
    let invalid = [
        (Request::Invalidate { low: 2, high: 1 }, 100),
        (put(5, 1, 1), 100),
        (put(1, 13, 1), 100),
        (put(1, 1, 0), 100),
        (Request::Get, 0),
    ];
    for (request, wait_us) in invalid {
        let lent = table.lend(50).unwrap();
        let refused = table.put(lent, KEY, request, 50, 60 + wait_us, 60);
        assert_eq!(refused, Err(Refusal::Invalid), "{request:?}");
        assert_eq!(table.counters(), counters(0, 0, 0), "{request:?}");
    }
    assert_eq!(
        table.submit(KEY, Request::Get, 50, 60, 60),
        Err(Refusal::Invalid),
        "a deadline at the call is not after it"
    );
    let first = get(&mut table, 1, 61, 100).unwrap();
    assert_eq!(
        first.generation, 0,
        "no refusal cost the entry a generation"
    );
    assert!(table.cancel(first));

    let lent = table.lend(70).unwrap();
    table.close();
    assert!(table.closed());
    assert_eq!(
        table.put(lent, KEY, put(1, 1, 1), 70, 200, 71),
        Err(Refusal::Stopped),
        "a put through a buffer lent ahead of the close"
    );
    assert_eq!(get(&mut table, 1, 72, 100), Err(Refusal::Stopped));
    assert_eq!(table.lend(73).unwrap_err(), Refusal::Stopped);
    assert_eq!(table.counters(), counters(0, 0, 0));
}

/// One request from its submit to its entry's next generation: the polling side starts it, its terminal is read once with the buffer the request carried, and the entry takes another request only once that terminal was released and the request reported retired.
#[test]
fn a_request_ends_once_and_its_entry_serves_again_only_once_released_and_retired() {
    let mut table = Table::starting_at(1, LIMITS, 5);
    let mut lent = table.lend(10).unwrap();
    let lent_at = lent.buffer().as_ptr();
    lent.buffer()[..2].copy_from_slice(b"ab");
    assert_eq!(lent.attempted_us(), 10);
    let ticket = table.put(lent, KEY, Request::Get, 9, 500, 20).unwrap();
    assert_eq!(
        ticket,
        Ticket {
            entry: 0,
            generation: 5
        }
    );
    assert!(table.waiting(), "the polling side has a request to take");

    let (entry, terminal) = start(&mut table, 30, Outcome::Complete);
    assert!(table.next(30).is_none() && !table.waiting());
    assert!(matches!(
        table.take(ticket, 31),
        Taken::Pending { deadline_us: 500 }
    ));
    table.admitted(entry, 30);
    assert!(
        table.publish(entry, terminal, 35),
        "the waiters have a terminal"
    );
    assert_eq!(get(&mut table, 2, 36, 100), Err(Refusal::Busy));

    let read = done(table.take(ticket, 600));
    assert_eq!(
        stamps(&read),
        (Outcome::Complete, 30, 35, None),
        "a published terminal stays past the deadline"
    );
    assert_eq!(
        (read.terminal().intended_us, read.terminal().attempted_us),
        (9, 10),
        "the put's attempt is its lend's"
    );
    assert!(matches!(table.take(ticket, 601), Taken::Gone));
    assert!(!table.cancel(ticket), "a taken terminal is not cancelled");

    // Neither the release alone nor the retirement alone frees the entry.
    table.retired(entry);
    assert_eq!(get(&mut table, 3, 602, 100), Err(Refusal::Busy));
    assert_eq!(table.counters(), counters(1, 2, 0));
    table.release(read);
    assert_eq!(table.counters(), counters(0, 2, 0));

    let mut next = table.lend(700).unwrap();
    assert_eq!(
        (next.buffer().as_ptr(), &next.buffer()[..2]),
        (lent_at, &b"ab"[..]),
        "the one buffer came home unmoved and uncopied"
    );
    let next = table.put(next, KEY, Request::Get, 4, 900, 701).unwrap();
    assert_eq!(next.generation, 6, "the entry's next request");
    // A generation mismatch preserves the live request's pending state even when the take's time stands past its deadline.
    let later = Ticket {
        entry: 0,
        generation: 7,
    };
    for other in [ticket, later] {
        assert!(matches!(table.take(other, 1_000), Taken::Gone));
        assert!(!table.cancel(other), "{other:?}");
    }
    assert!(
        matches!(table.take(next, 702), Taken::Pending { deadline_us: 900 }),
        "the live request is as it was"
    );
    let (entry, terminal) = start(&mut table, 703, Outcome::Complete);
    assert_eq!((entry, terminal.intended_us), (0, 4), "and it starts");
}

/// A take at or after the deadline writes `Expired` with its own clock read, once: a queued request never starts, and a driven one's later result is dropped, counted where it is a result, and never read.
#[test]
fn a_take_at_the_deadline_writes_expired_once_and_a_later_result_is_dropped() {
    let mut table = Table::new(2, LIMITS);
    let queued = get(&mut table, 1, 10, 90).unwrap();
    assert!(matches!(
        table.take(queued, 99),
        Taken::Pending { deadline_us: 100 }
    ));
    let expired = done(table.take(queued, 100));
    assert_eq!(stamps(&expired), (Outcome::Expired, 100, 100, None));
    assert!(
        table.next(101).is_none(),
        "the expired request never starts"
    );
    table.release(expired);
    assert_eq!(table.counters(), counters(0, 0, 0));

    for (outcome, late) in [(Outcome::Complete, 1), (Outcome::Expired, 1)] {
        let driven = get(&mut table, 2, 200, 50).unwrap();
        let (entry, terminal) = start(&mut table, 210, outcome);
        table.admitted(entry, 210);
        let expired = done(table.take(driven, 260));
        assert_eq!(
            stamps(&expired),
            (Outcome::Expired, 260, 260, Some(210)),
            "both stamps are the take's clock read, ten past the deadline, and the admission is the published one"
        );
        assert!(
            !table.publish(entry, terminal, 270),
            "the result is dropped"
        );
        assert!(matches!(table.take(driven, 271), Taken::Gone));
        table.release(expired);
        assert_eq!(table.counters(), counters(1, 0, late));
        table.retired(entry);
        assert_eq!(table.counters(), counters(0, 0, late));
    }
}

/// A cancel ends a request once and unread in each state: a queued one never starts and frees its entry at once, a driven one is handed to the polling side and its result dropped, and a published terminal is discarded; a second cancel and a take find nothing.
#[test]
fn a_cancel_ends_a_request_unread_in_each_state() {
    let mut table = Table::new(1, LIMITS);
    let queued = get(&mut table, 1, 10, 100).unwrap();
    assert!(table.cancel(queued));
    assert!(!table.cancel(queued), "a request is cancelled once");
    assert!(table.next(11).is_none() && !table.waiting());
    assert_eq!(table.counters(), counters(0, 0, 0));

    let driven = get(&mut table, 2, 20, 100).unwrap();
    let (entry, terminal) = start(&mut table, 21, Outcome::Cancelled);
    assert!(table.cancel(driven));
    assert!(matches!(table.take(driven, 22), Taken::Gone));
    assert!(
        matches!(table.next(23), Some(Work::Cancel { entry: at }) if at == entry),
        "the polling side learns of the cancel"
    );
    assert!(!table.publish(entry, terminal, 24));
    assert_eq!(get(&mut table, 3, 25, 100), Err(Refusal::Busy));
    table.retired(entry);
    assert_eq!(table.counters(), counters(0, 1, 0));

    let published = get(&mut table, 4, 30, 100).unwrap();
    let (entry, terminal) = start(&mut table, 31, Outcome::Published);
    assert!(table.publish(entry, terminal, 32));
    assert!(table.cancel(published), "an unread terminal is discarded");
    assert!(matches!(table.take(published, 33), Taken::Gone));
    table.retired(entry);
    assert_eq!(table.counters(), counters(0, 1, 0));
}

/// A cancel the polling side never took does not reach the entry's next request: the retirement of the cancelled request drops it.
#[test]
fn a_cancel_left_untaken_does_not_reach_the_entry_s_next_request() {
    let mut table = Table::new(1, LIMITS);
    let first = get(&mut table, 1, 10, 100).unwrap();
    let (entry, terminal) = start(&mut table, 11, Outcome::Complete);
    assert!(table.cancel(first));
    assert!(!table.publish(entry, terminal, 12));
    table.retired(entry);
    assert_eq!(table.counters(), counters(0, 0, 1));

    let second = get(&mut table, 2, 20, 100).unwrap();
    let (entry, terminal) = start(&mut table, 21, Outcome::Complete);
    assert!(table.next(22).is_none(), "no cancel names the new request");
    assert!(table.publish(entry, terminal, 23));
    assert_eq!(done(table.take(second, 24)).terminal().intended_us, 2);
}

/// An entry leaves the middle of the inbox and of the cancel list with both neighbours kept in order.
#[test]
fn an_entry_leaves_the_middle_of_a_list_and_its_neighbours_stay_in_order() {
    let mut table = Table::new(4, LIMITS);
    let first = get(&mut table, 1, 10, 100).unwrap();
    let middle = get(&mut table, 2, 11, 100).unwrap();
    let last = get(&mut table, 3, 12, 100).unwrap();
    assert!(table.cancel(middle), "the middle of three queued requests");
    let fourth = get(&mut table, 4, 13, 100).unwrap();
    let mut started = Vec::new();
    while let Some(work) = table.next(14) {
        match work {
            Work::Start { entry, submit } => started.push((entry, submit)),
            other => panic!("the inbox holds queued requests alone: {other:?}"),
        }
    }
    let order: Vec<u32> = started.iter().map(|(entry, _)| *entry).collect();
    assert_eq!(
        order,
        [first.entry, last.entry, fourth.entry],
        "the inbox keeps submit order around the entry that left"
    );

    for ticket in [first, last, fourth] {
        assert!(table.cancel(ticket));
    }
    let (entry, submit) = started.remove(1);
    assert!(!table.publish(entry, Terminal::of(submit, Outcome::Cancelled, 15), 15));
    table.retired(entry);
    let cancels: Vec<u32> = std::iter::from_fn(|| match table.next(16) {
        Some(Work::Cancel { entry }) => Some(entry),
        None => None,
        other => panic!("the cancel list holds cancels alone: {other:?}"),
    })
    .collect();
    assert_eq!(
        cancels,
        [first.entry, fourth.entry],
        "the retired request's cancel left the middle of the list"
    );
    assert_eq!(table.counters(), counters(2, 0, 0));
}

/// A publication for an entry that owes no terminal is refused and changes nothing: a free entry, a lent one, one whose terminal was published, and an index past the table.
#[test]
fn a_publication_for_an_entry_that_owes_no_terminal_changes_nothing() {
    let mut table = Table::new(3, LIMITS);
    let lent = table.lend(5).unwrap();
    let ticket = get(&mut table, 1, 10, 100).unwrap();
    let (entry, terminal) = start(&mut table, 11, Outcome::Missing);
    assert!(table.publish(entry, terminal, 12));
    let before = table.counters();
    let stray = |marker: u64| {
        let small = Limits {
            metadata_cap: 1,
            body_cap: 1,
        };
        let mut source = Table::new(1, small);
        let _ = get(&mut source, marker, 10, 100).unwrap();
        start(&mut source, 11, Outcome::Complete).1
    };
    let free = (0..table.entries())
        .find(|at| *at != entry && *at != 0)
        .unwrap();
    for at in [0, entry, free, table.entries(), u32::MAX] {
        assert!(
            !table.publish(at, stray(u64::from(at)), 13),
            "entry {at} owes no terminal"
        );
    }
    assert_eq!(
        table.counters(),
        before,
        "a refused publication counts nothing"
    );
    assert_eq!(
        done(table.take(ticket, 14)).terminal().outcome,
        Outcome::Missing,
        "the published terminal stands"
    );
    let mut second = table.lend(15).unwrap();
    assert_eq!(
        second.buffer().len(),
        16,
        "the free entry kept its own buffer"
    );
    table.unlend(second);
    table.unlend(lent);
}

/// When `next` reaches a queued request at or after its deadline, the table records `Expired`, sets both stamps to the time passed to `next`, and returns `Work::Expired` with the entry to wake.
#[test]
fn a_queued_request_at_its_deadline_never_starts() {
    let mut table = Table::new(2, LIMITS);
    let late = get(&mut table, 1, 10, 10).unwrap();
    let live = get(&mut table, 2, 11, 100).unwrap();
    assert!(matches!(
        table.next(25),
        Some(Work::Expired { entry }) if entry == late.entry
    ));
    let (entry, _) = start(&mut table, 25, Outcome::Complete);
    assert_eq!(entry, live.entry, "the later request starts in its turn");
    let expired = done(table.take(late, 26));
    assert_eq!(
        stamps(&expired),
        (Outcome::Expired, 25, 25, None),
        "both stamps are the turn's time, five past the deadline"
    );
    table.release(expired);
    assert_eq!(table.counters(), counters(1, 0, 0));
}

/// `stop` ends queued and driven requests with `Outcome::Stopped`, sets `decided_us` and `end_us` to the stop time, and preserves `admitted_us`. It preserves published terminals and lent buffers, discards pending cancels, and refuses new requests with `Refusal::Stopped`. After `stop`, `publish` drops both a `Complete` and a `Cancelled` and increments `late_results` only for the `Complete`.
#[test]
fn a_stop_ends_every_pending_request_stopped_and_keeps_what_was_written() {
    let mut table = Table::new(5, LIMITS);
    let lent = table.lend(5).unwrap();
    let published = get(&mut table, 1, 10, 100).unwrap();
    let (entry, terminal) = start(&mut table, 11, Outcome::Missing);
    assert!(table.publish(entry, terminal, 12));
    let driven = get(&mut table, 2, 13, 100).unwrap();
    let (entry, result) = start(&mut table, 14, Outcome::Complete);
    table.admitted(entry, 14);
    let cancelled = get(&mut table, 3, 15, 100).unwrap();
    let (unread, ending) = start(&mut table, 16, Outcome::Cancelled);
    assert!(table.cancel(cancelled));
    let queued = get(&mut table, 4, 17, 100).unwrap();

    table.stop(50);
    assert!(table.closed());
    assert!(
        table.next(51).is_none(),
        "the stop hands out neither the queued request nor the pending cancel"
    );
    assert_eq!(
        done(table.take(published, 52)).terminal().outcome,
        Outcome::Missing
    );
    assert!(
        !table.publish(entry, result, 53),
        "the result behind the stop is dropped"
    );
    assert!(!table.publish(unread, ending, 54));
    assert_eq!(
        table.counters().late_results,
        1,
        "the `Complete` is a result, and the `Cancelled` is the cancel's own ending"
    );
    for (ticket, admitted_us) in [(driven, Some(14)), (queued, None)] {
        let stopped = done(table.take(ticket, 400));
        assert_eq!(stamps(&stopped), (Outcome::Stopped, 50, 50, admitted_us));
        assert!(matches!(table.take(ticket, 401), Taken::Gone));
    }
    assert!(matches!(table.take(cancelled, 402), Taken::Gone));
    assert_eq!(
        table.put(lent, KEY, Request::Get, 5, 900, 60),
        Err(Refusal::Stopped),
        "a buffer lent ahead of the stop stays valid and its put is refused"
    );
    assert_eq!(get(&mut table, 5, 61, 100), Err(Refusal::Stopped));
}

/// After `close`, `next` returns the pending cancel and then `None` while a request stands queued. `stop` ends that request with `Outcome::Stopped` and leaves its buffer in its entry, so the release of its terminal frees the entry.
#[test]
fn a_request_queued_at_the_close_never_starts_and_reads_stopped_behind_the_stop() {
    let mut table = Table::new(2, LIMITS);
    let driven = get(&mut table, 1, 10, 100).unwrap();
    let (entry, ending) = start(&mut table, 11, Outcome::Cancelled);
    let queued = get(&mut table, 2, 12, 100).unwrap();
    assert!(table.cancel(driven));

    table.close();
    assert!(table.waiting(), "the close is the polling side's to see");
    assert!(
        matches!(table.next(13), Some(Work::Cancel { entry: at }) if at == entry),
        "a cancel is handed out behind the close"
    );
    assert!(table.next(13).is_none(), "the queued request stays queued");
    assert!(matches!(
        table.take(queued, 14),
        Taken::Pending { deadline_us: 112 }
    ));

    table.stop(15);
    assert!(table.next(16).is_none());
    let stopped = done(table.take(queued, 17));
    assert_eq!(stamps(&stopped), (Outcome::Stopped, 15, 15, None));
    table.release(stopped);
    assert!(!table.publish(entry, ending, 18));
    table.retired(entry);
    assert_eq!(
        table.counters(),
        counters(0, 0, 0),
        "the queued request's buffer stood in its entry"
    );
}

/// A request that reuses an entry starts with `admitted_us` set to `None`.
#[test]
fn an_admission_stays_with_its_own_request() {
    let mut table = Table::new(1, LIMITS);
    let first = get(&mut table, 1, 10, 100).unwrap();
    let (entry, terminal) = start(&mut table, 11, Outcome::Complete);
    table.admitted(entry, 11);
    assert!(table.publish(entry, terminal, 12));
    let read = done(table.take(first, 13));
    table.release(read);
    table.retired(entry);
    assert_eq!(table.counters(), counters(0, 0, 0));

    let second = get(&mut table, 2, 20, 10).unwrap();
    assert_eq!((second.entry, second.generation), (first.entry, 1));
    let (entry, _held) = start(&mut table, 21, Outcome::Complete);
    assert_eq!(entry, first.entry);
    let expired = done(table.take(second, 30));
    assert_eq!(stamps(&expired), (Outcome::Expired, 30, 30, None));
}

#[test]
fn a_buffer_holds_exactly_both_caps() {
    let mut table = Table::new(2, LIMITS);
    let mut lent = table.lend(10).unwrap();
    assert_eq!(lent.buffer().len(), 16);
    let _queued = get(&mut table, 1, 11, 100).unwrap();
    let Some(Work::Start { submit, .. }) = table.next(12) else {
        panic!("the get starts");
    };
    assert_eq!(submit.buffer.len(), 16);
    table.unlend(lent);
}

/// An entry at the last generation serves its one request and takes no other: a later ticket could not differ from that one.
#[test]
fn an_entry_at_the_last_generation_takes_no_further_request() {
    let mut table = Table::starting_at(1, LIMITS, u64::MAX);
    let last = get(&mut table, 1, 10, 100).unwrap();
    assert_eq!(last.generation, u64::MAX);
    assert!(table.cancel(last));
    assert_eq!(table.counters(), counters(0, 0, 0));
    assert_eq!(get(&mut table, 2, 11, 100), Err(Refusal::Busy));
    assert!(matches!(table.take(last, 12), Taken::Gone));
}

/// The table returns the first applicable refusal: `Invalid` for a put through `submit`, `Stopped` after close, `Busy` at capacity, then `Invalid` if the request fails validation. Only `Busy` increments the busy counter.
#[test]
fn a_call_with_several_causes_is_refused_for_the_first_in_order() {
    let mut table = Table::new(2, LIMITS);
    assert_eq!(
        table.submit(KEY, put(1, 1, 1), 1, 100, 10),
        Err(Refusal::Invalid),
        "a put goes through a lent buffer"
    );
    assert_eq!(table.counters(), counters(0, 0, 0));
    assert!(!table.waiting(), "the refused put queued nothing");
    let first = get(&mut table, 1, 11, 100).unwrap();
    let untouched = Ticket {
        entry: 0,
        generation: 0,
    };
    assert_eq!(first, untouched, "and it took no entry and no generation");
    assert!(table.cancel(first));

    let held = [table.lend(12).unwrap(), table.lend(13).unwrap()];
    let invalid = Request::Invalidate { low: 2, high: 1 };
    assert_eq!(table.submit(KEY, invalid, 1, 100, 14), Err(Refusal::Busy));
    assert_eq!(
        table.submit(KEY, Request::Get, 1, 14, 14),
        Err(Refusal::Busy),
        "a deadline at the call, at a full table"
    );
    assert_eq!(
        table.submit(KEY, put(1, 1, 1), 1, 100, 15),
        Err(Refusal::Invalid)
    );
    assert_eq!(
        table.counters(),
        counters(2, 2, 0),
        "a put through `submit` is refused ahead of the count"
    );

    table.close();
    assert_eq!(table.lend(16).unwrap_err(), Refusal::Stopped);
    assert_eq!(
        table.submit(KEY, invalid, 1, 100, 17),
        Err(Refusal::Stopped)
    );
    assert_eq!(
        table.submit(KEY, put(1, 1, 1), 1, 100, 17),
        Err(Refusal::Invalid)
    );
    let [valid, unshaped] = held;
    assert_eq!(
        table.put(valid, KEY, put(1, 1, 1), 1, 100, 18),
        Err(Refusal::Stopped)
    );
    assert_eq!(
        table.put(unshaped, KEY, put(5, 1, 1), 1, 100, 19),
        Err(Refusal::Stopped)
    );
    assert_eq!(
        table.counters(),
        counters(0, 2, 0),
        "a closed table counts no call as busy"
    );
}

/// Refusals and `unlend` preserve generation `u64::MAX` for the next accepted request. The entry retires after serving that request.
#[test]
fn a_refusal_and_an_unlend_leave_an_entry_at_its_last_generation_usable() {
    let mut table = Table::starting_at(1, LIMITS, u64::MAX);
    assert_eq!(
        table.submit(KEY, Request::Get, 1, 10, 10),
        Err(Refusal::Invalid),
        "a deadline at the call"
    );
    let lent = table.lend(11).unwrap();
    table.unlend(lent);
    let lent = table.lend(12).unwrap();
    assert_eq!(
        table.put(lent, KEY, put(1, 1, 0), 1, 100, 13),
        Err(Refusal::Invalid)
    );
    assert_eq!(table.counters(), counters(0, 0, 0));

    let last = get(&mut table, 2, 14, 100).unwrap();
    assert_eq!(last.generation, u64::MAX, "the entry kept its generation");
    let (entry, terminal) = start(&mut table, 15, Outcome::Complete);
    assert!(table.publish(entry, terminal, 16));
    let read = done(table.take(last, 17));
    table.release(read);
    table.retired(entry);
    assert_eq!(table.counters(), counters(0, 0, 0));
    assert_eq!(
        table.lend(18).unwrap_err(),
        Refusal::Busy,
        "the ticketed request retired the entry"
    );
}

/// `publish` drops a terminal that arrives after a cancel. `late_results` stays unchanged for a cancelled put's `NotStarted` and for `Expired`, `Cancelled` and `OwnerUnavailable`, and rises by one for each dropped `Complete` or `Published`.
#[test]
fn a_cancelled_put_s_own_ending_is_not_a_late_result() {
    let mut table = Table::new(1, LIMITS);
    let lent = table.lend(10).unwrap();
    let cancelled = table.put(lent, KEY, put(1, 1, 1), 1, 200, 11).unwrap();
    let (entry, terminal) = start(&mut table, 12, Outcome::NotStarted);
    assert!(table.cancel(cancelled));
    assert!(!table.publish(entry, terminal, 13), "the ending is dropped");
    table.retired(entry);
    assert_eq!(table.counters(), counters(0, 0, 0));

    let endings = [
        (Outcome::Expired, 0),
        (Outcome::Cancelled, 0),
        (Outcome::OwnerUnavailable, 0),
        (Outcome::Complete, 1),
        (Outcome::Published, 2),
    ];
    for (outcome, late) in endings {
        let ticket = get(&mut table, 2, 20, 100).unwrap();
        let (entry, terminal) = start(&mut table, 21, outcome);
        assert!(table.cancel(ticket));
        assert!(!table.publish(entry, terminal, 22), "{outcome:?}");
        table.retired(entry);
        assert_eq!(table.counters(), counters(0, 0, late), "{outcome:?}");
    }
}

/// BOUNDED: the tested calls preserve the thread's allocation count measured after `Table::new`.
#[test]
fn no_call_behind_the_construction_allocates() {
    let mut table = Table::new(3, LIMITS);
    let allocations = crate::instrument::allocations();

    let lent = table.lend(1).unwrap();
    table.unlend(lent);
    let lent = table.lend(2).unwrap();
    assert_eq!(
        table.put(lent, KEY, put(5, 1, 1), 2, 100, 3),
        Err(Refusal::Invalid)
    );
    assert_eq!(
        table.submit(KEY, put(1, 1, 1), 3, 100, 4),
        Err(Refusal::Invalid)
    );
    assert_eq!(get(&mut table, 4, 5, 0), Err(Refusal::Invalid));

    let mut lent = table.lend(6).unwrap();
    lent.buffer()[0] = 1;
    let kept = table.put(lent, KEY, put(1, 1, 1), 6, 100, 7).unwrap();
    let unstarted = get(&mut table, 8, 8, 2).unwrap();
    let held = table.lend(9).unwrap();
    assert_eq!(get(&mut table, 9, 9, 100), Err(Refusal::Busy));
    assert_eq!(table.lend(9).unwrap_err(), Refusal::Busy);
    assert!(table.waiting());
    let (entry, terminal) = start(&mut table, 9, Outcome::Published);
    table.admitted(entry, 9);
    assert!(matches!(table.take(kept, 9), Taken::Pending { .. }));
    assert!(matches!(table.next(10), Some(Work::Expired { .. })));
    assert!(table.publish(entry, terminal, 11));
    let read = done(table.take(kept, 12));
    table.release(read);
    table.retired(entry);
    let expired = done(table.take(unstarted, 12));
    table.release(expired);
    table.unlend(held);

    let late = get(&mut table, 13, 13, 7).unwrap();
    let (entry, terminal) = start(&mut table, 14, Outcome::Complete);
    let expired = done(table.take(late, 20));
    assert!(!table.publish(entry, terminal, 21), "the result is late");
    table.release(expired);
    table.retired(entry);

    let queued = get(&mut table, 30, 30, 100).unwrap();
    assert!(table.cancel(queued));
    let driven = get(&mut table, 31, 31, 100).unwrap();
    let (entry, terminal) = start(&mut table, 32, Outcome::Cancelled);
    assert!(table.cancel(driven));
    assert!(matches!(table.next(33), Some(Work::Cancel { .. })));
    assert!(!table.publish(entry, terminal, 34));
    table.retired(entry);
    let unread = get(&mut table, 35, 35, 100).unwrap();
    let (entry, terminal) = start(&mut table, 36, Outcome::Missing);
    assert!(table.publish(entry, terminal, 37));
    assert!(table.cancel(unread) && !table.cancel(unread));
    assert!(matches!(table.take(unread, 38), Taken::Gone));
    table.retired(entry);

    let lent = table.lend(40).unwrap();
    let driven = get(&mut table, 41, 41, 100).unwrap();
    let (entry, terminal) = start(&mut table, 42, Outcome::Complete);
    let queued = get(&mut table, 43, 43, 100).unwrap();
    table.close();
    assert!(table.closed() && table.next(44).is_none());
    assert_eq!(table.lend(44).unwrap_err(), Refusal::Stopped);
    assert_eq!(get(&mut table, 44, 44, 100), Err(Refusal::Stopped));
    assert_eq!(
        table.put(lent, KEY, Request::Get, 44, 200, 45),
        Err(Refusal::Stopped)
    );
    table.stop(50);
    for ticket in [driven, queued] {
        let stopped = done(table.take(ticket, 51));
        assert_eq!(stopped.terminal().outcome, Outcome::Stopped);
        table.release(stopped);
    }
    assert!(!table.publish(entry, terminal, 52));
    table.retired(entry);

    assert_eq!(
        crate::instrument::allocations(),
        allocations,
        "a call allocated"
    );
    assert_eq!(
        table.counters(),
        counters(0, 2, 2),
        "every entry came back, behind two refusals at the full table and two dropped results"
    );
}
