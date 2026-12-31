//! The completion table's cases: each refusal and what it leaves, one request from its submit to its entry's next generation, the terminals a take, a stop, a containment and an unstarted deadline write, a cancel in each state, a discharge behind the stop, and a buffer that moves and is never copied. One case holds the refusals to their order, one the dropped results to the count of the late ones, and one the calls to the allocation count read after `Table::new`.

use super::operation::{Limits, Object, Outcome, Refusal, Request, Submit, Terminal, place_of};
use super::table::{Counters, Done, Started, Table, Taken, Ticket, Work};
use crate::net::frame::Status;

/// The caps of every case's table: a buffer of 16 bytes.
const LIMITS: Limits = Limits {
    metadata_cap: 4,
    body_cap: 12,
};

/// The caps of a table whose buffers hold no byte, so that every buffer of it stands at one place.
const EMPTY: Limits = Limits {
    metadata_cap: 0,
    body_cap: 0,
};

const KEY: [u8; 32] = [7; 32];

const INVALIDATE: Request = Request::Invalidate { low: 1, high: 2 };

/// A get of [`KEY`] submitted at `now_us` with its deadline `wait_us` later, marked by `intended_us`.
fn get(table: &mut Table, intended_us: u64, now_us: u64, wait_us: u64) -> Result<Ticket, Refusal> {
    table.submit(KEY, Request::Get, intended_us, now_us + wait_us, now_us)
}

/// The polling side's next work as a start, whole: its key and the submit with the entry's buffer.
fn begin(table: &mut Table, now_us: u64) -> (Started, Submit) {
    match table.next(now_us) {
        Some(Work::Start { started, submit }) => (started, submit),
        other => panic!("the table hands a queued request on: {other:?}"),
    }
}

/// The polling side's next work as a started request: its key, and the terminal a turn at `now_us` answers it with.
fn start(table: &mut Table, now_us: u64, outcome: Outcome) -> (Started, Terminal) {
    let (started, submit) = begin(table, now_us);
    (started, Terminal::of(submit, outcome, now_us))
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

/// The two instants a terminal carries from its request's caller: the intended time and the attempt's.
fn instants(done: &Done) -> (u64, u64) {
    (done.terminal().intended_us, done.terminal().attempted_us)
}

/// Everything a submit holds: its key, its request, its three instants and the place of its buffer.
fn whole(submit: &Submit) -> ([u8; 32], Request, [u64; 3], (usize, usize)) {
    let instants = [submit.intended_us, submit.attempted_us, submit.deadline_us];
    (
        submit.key,
        submit.request,
        instants,
        place_of(&submit.buffer),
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

/// `request` of [`KEY`], marked by the intended time 1, queued at `now_us` with its deadline `wait_us` later: a put through a buffer lent at that time, a get or an invalidate through `submit`.
fn queue(table: &mut Table, request: Request, now_us: u64, wait_us: u64) -> Ticket {
    let deadline_us = now_us + wait_us;
    if !matches!(request, Request::Put { .. }) {
        return (table.submit(KEY, request, 1, deadline_us, now_us)).unwrap();
    }
    let lent = table.lend(now_us).unwrap();
    (table.put(lent, KEY, request, 1, deadline_us, now_us))
        .unwrap()
        .unwrap()
}

/// A put of two bytes, queued as [`queue`] queues it.
fn queue_put(table: &mut Table, now_us: u64, wait_us: u64) -> Ticket {
    queue(table, put(1, 1, 1), now_us, wait_us)
}

fn counters(entries_in_use: u32, busy: u64, late_results: u64) -> Counters {
    Counters {
        entries_in_use,
        busy,
        late_results,
        key_epoch: 0,
        rekeys_decided: 0,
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
    table.unlend(lent).unwrap();
    assert_eq!(table.counters(), counters(1, 2, 0));
    assert!(
        get(&mut table, 3, 15, 100).is_ok(),
        "the returned entry serves"
    );
}

/// The table returns `Invalid` for invalid requests and `Stopped` for calls after close. A refused put preserves its entry's generation, so the first successful request receives the ticket of the table's first generation, 1.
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
        let refused = table.put(lent, KEY, request, 50, 60 + wait_us, 60).unwrap();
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
        first.generation, 1,
        "no refusal cost the entry a generation"
    );
    assert!(table.cancel(first));

    let lent = table.lend(70).unwrap();
    table.close();
    assert!(table.closed());
    assert_eq!(
        table.put(lent, KEY, put(1, 1, 1), 70, 200, 71).unwrap(),
        Err(Refusal::Stopped),
        "a put through a buffer lent ahead of the close"
    );
    assert_eq!(get(&mut table, 1, 72, 100), Err(Refusal::Stopped));
    assert_eq!(table.lend(73).unwrap_err(), Refusal::Stopped);
    assert_eq!(table.counters(), counters(0, 0, 0));
}

/// One request from its submit to its entry's next generation: the polling side starts it, its terminal is read once with the buffer the request carried, and the entry takes another request only once that terminal was released and the request reported retired, in either order. The entry's next request publishes a terminal the polling side scripted with an object, an endpoint and an admission, and its ticket reads all three. A ticket of another generation neither takes nor cancels that request, pending or published.
#[test]
fn a_request_ends_once_and_its_entry_serves_again_only_once_released_and_retired() {
    let mut table = Table::starting_at(1, LIMITS, 5);
    let mut lent = table.lend(10).unwrap();
    let lent_at = lent.buffer().as_ptr();
    lent.buffer()[..2].copy_from_slice(b"ab");
    assert_eq!(lent.attempted_us(), 10);
    let ticket = table
        .put(lent, KEY, Request::Get, 9, 500, 20)
        .unwrap()
        .unwrap();
    assert_eq!(
        ticket,
        Ticket {
            entry: 0,
            generation: 5
        }
    );
    assert!(table.waiting(), "the polling side has a request to take");

    let (started, terminal) = start(&mut table, 30, Outcome::Complete);
    assert!(table.next(30).is_none() && !table.waiting());
    assert!(matches!(
        table.take(ticket, 31),
        Taken::Pending { deadline_us: 500 }
    ));
    table.admitted(started, 30);
    assert_eq!(
        table.publish(started, terminal, 35),
        Ok(true),
        "this publication wrote the terminal"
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
    assert!(table.retired(started));
    assert_eq!(get(&mut table, 3, 602, 100), Err(Refusal::Busy));
    assert_eq!(table.counters(), counters(1, 2, 0));
    table.release(read).unwrap();
    assert_eq!(table.counters(), counters(0, 2, 0));

    let mut next = table.lend(700).unwrap();
    assert_eq!(
        (next.buffer().as_ptr(), &next.buffer()[..2]),
        (lent_at, &b"ab"[..]),
        "the one buffer came home unmoved and uncopied"
    );
    let next = table
        .put(next, KEY, Request::Get, 4, 900, 701)
        .unwrap()
        .unwrap();
    assert_eq!(next.generation, 6, "the entry's next request");
    // A generation mismatch preserves the live request's pending state even when the take's time stands past its deadline.
    let later = Ticket {
        entry: 0,
        generation: 7,
    };
    let stale = |table: &mut Table, state: &str| {
        for other in [ticket, later] {
            assert!(
                matches!(table.take(other, 1_000), Taken::Gone),
                "{state}: {other:?}"
            );
            assert!(!table.cancel(other), "{state}: {other:?}");
        }
    };
    stale(&mut table, "pending");
    assert!(
        matches!(table.take(next, 702), Taken::Pending { deadline_us: 900 }),
        "the live request is as it was"
    );
    let (started, mut terminal) = start(&mut table, 703, Outcome::Complete);
    assert_eq!(
        (started.entry, terminal.intended_us),
        (0, 4),
        "and it starts"
    );
    let object = Object {
        metadata_len: 1,
        body_len: 1,
        allocation: Some(9),
    };
    let scripted = (Some(object), Some(2), Some(703));
    (terminal.object, terminal.endpoint, terminal.admitted_us) = scripted;
    assert_eq!(table.publish(started, terminal, 704), Ok(true));
    stale(&mut table, "published");
    let read = done(table.take(next, 705));
    let terminal = read.terminal();
    assert_eq!(
        (terminal.object, terminal.endpoint, terminal.admitted_us),
        scripted,
        "the ticket reads what the polling side published"
    );

    // The release ahead of the retirement frees the entry no sooner than the retirement ahead of the release did.
    table.release(read).unwrap();
    assert_eq!(get(&mut table, 5, 706, 100), Err(Refusal::Busy));
    assert!(table.retired(started));
    assert_eq!(table.counters(), counters(0, 3, 0));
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
    assert_eq!(instants(&expired), (1, 10), "the request's own instants");
    assert!(
        table.next(101).is_none(),
        "the expired request never starts"
    );
    table.release(expired).unwrap();
    assert_eq!(table.counters(), counters(0, 0, 0));

    for (outcome, late) in [(Outcome::Complete, 1), (Outcome::Expired, 1)] {
        let driven = get(&mut table, 2, 200, 50).unwrap();
        let (started, terminal) = start(&mut table, 210, outcome);
        table.admitted(started, 210);
        let expired = done(table.take(driven, 260));
        assert_eq!(
            stamps(&expired),
            (Outcome::Expired, 260, 260, Some(210)),
            "both stamps are the take's clock read, ten past the deadline, and the admission is the published one"
        );
        assert_eq!(
            table.publish(started, terminal, 270),
            Ok(false),
            "the result is dropped"
        );
        assert!(matches!(table.take(driven, 271), Taken::Gone));
        table.release(expired).unwrap();
        assert_eq!(table.counters(), counters(1, 0, late));
        assert!(table.retired(started));
        assert_eq!(table.counters(), counters(0, 0, late));
    }
}

/// A cancel ends a request once and unread in each state: a queued one never starts and frees its entry at once, a driven one is handed to the polling side and its result dropped, and a published terminal is discarded, as is one the table built for a queued request at its deadline, which carried no buffer and leaves the entry its own; a second cancel and a take find nothing.
#[test]
fn a_cancel_ends_a_request_unread_in_each_state() {
    let mut table = Table::new(1, LIMITS);
    let queued = get(&mut table, 1, 10, 100).unwrap();
    assert!(table.cancel(queued));
    assert!(!table.cancel(queued), "a request is cancelled once");
    assert!(table.next(11).is_none() && !table.waiting());
    assert_eq!(table.counters(), counters(0, 0, 0));

    let driven = get(&mut table, 2, 20, 100).unwrap();
    let (started, terminal) = start(&mut table, 21, Outcome::Cancelled);
    assert!(table.cancel(driven));
    assert!(matches!(table.take(driven, 22), Taken::Gone));
    assert!(
        matches!(table.next(23), Some(Work::Cancel { started: at }) if at == started),
        "the polling side learns of the cancel"
    );
    assert_eq!(table.publish(started, terminal, 24), Ok(false));
    assert_eq!(get(&mut table, 3, 25, 100), Err(Refusal::Busy));
    assert!(table.retired(started));
    assert_eq!(table.counters(), counters(0, 1, 0));

    let published = get(&mut table, 4, 30, 100).unwrap();
    let (started, terminal) = start(&mut table, 31, Outcome::Published);
    assert_eq!(table.publish(started, terminal, 32), Ok(true));
    assert!(table.cancel(published), "an unread terminal is discarded");
    assert!(matches!(table.take(published, 33), Taken::Gone));
    assert!(table.retired(started));
    assert_eq!(table.counters(), counters(0, 1, 0));

    let built = get(&mut table, 5, 40, 10).unwrap();
    assert!(matches!(table.next(50), Some(Work::Expired { .. })));
    assert!(table.cancel(built), "so is one the table built");
    assert!(matches!(table.take(built, 51), Taken::Gone));
    let mut lent = table.lend(52).unwrap();
    assert_eq!(lent.buffer().len(), 16, "the entry kept its own buffer");
}

/// A cancel the polling side never took does not reach the entry's next request: the retirement of the cancelled request drops it.
#[test]
fn a_cancel_left_untaken_does_not_reach_the_entry_s_next_request() {
    let mut table = Table::new(1, LIMITS);
    let first = get(&mut table, 1, 10, 100).unwrap();
    let (started, terminal) = start(&mut table, 11, Outcome::Complete);
    assert!(table.cancel(first));
    assert_eq!(table.publish(started, terminal, 12), Ok(false));
    assert!(table.retired(started));
    assert_eq!(table.counters(), counters(0, 0, 1));

    let second = get(&mut table, 2, 20, 100).unwrap();
    let (started, terminal) = start(&mut table, 21, Outcome::Complete);
    assert!(table.next(22).is_none(), "no cancel names the new request");
    assert_eq!(table.publish(started, terminal, 23), Ok(true));
    assert_eq!(done(table.take(second, 24)).terminal().intended_us, 2);
}

/// An entry leaves the middle of the inbox and of the cancel list with both neighbours kept in order, and the tail of the inbox leaves behind its predecessor, which a later request is then queued behind.
#[test]
fn an_entry_leaves_the_middle_of_a_list_and_its_neighbours_stay_in_order() {
    let mut table = Table::new(5, LIMITS);
    let first = get(&mut table, 1, 10, 100).unwrap();
    let middle = get(&mut table, 2, 11, 100).unwrap();
    let last = get(&mut table, 3, 12, 100).unwrap();
    assert!(table.cancel(middle), "the middle of three queued requests");
    let fourth = get(&mut table, 4, 13, 100).unwrap();
    let tail = get(&mut table, 5, 13, 100).unwrap();
    assert!(table.cancel(tail), "the tail, behind the fourth request");
    let fifth = get(&mut table, 6, 13, 100).unwrap();
    let mut starts = Vec::new();
    while let Some(work) = table.next(14) {
        match work {
            Work::Start { started, submit } => starts.push((started, submit)),
            other => panic!("the inbox holds queued requests alone: {other:?}"),
        }
    }
    let order: Vec<u32> = starts.iter().map(|(started, _)| started.entry).collect();
    assert_eq!(
        order,
        [first.entry, last.entry, fourth.entry, fifth.entry],
        "the inbox keeps submit order around the entries that left"
    );

    for ticket in [first, last, fourth, fifth] {
        assert!(table.cancel(ticket));
    }
    let (started, submit) = starts.remove(1);
    let ending = Terminal::of(submit, Outcome::Cancelled, 15);
    assert_eq!(table.publish(started, ending, 15), Ok(false));
    assert!(table.retired(started));
    let cancels: Vec<u32> = std::iter::from_fn(|| match table.next(16) {
        Some(Work::Cancel { started }) => Some(started.entry),
        None => None,
        other => panic!("the cancel list holds cancels alone: {other:?}"),
    })
    .collect();
    assert_eq!(
        cancels,
        [first.entry, fourth.entry, fifth.entry],
        "the retired request's cancel left the middle of the list"
    );
    assert_eq!(table.counters(), counters(3, 0, 0));
}

/// A publication for an entry that owes no terminal, or under a key of no request, is refused and changes nothing, and the refused terminal comes back whole: a lent entry, one whose terminal was published, a free one, an index past the table, and the publishing request's own entry under another generation.
#[test]
fn a_publication_for_an_entry_that_owes_no_terminal_changes_nothing() {
    let mut table = Table::new(3, LIMITS);
    let lent = table.lend(5).unwrap();
    let ticket = get(&mut table, 1, 10, 100).unwrap();
    let (started, terminal) = start(&mut table, 11, Outcome::Missing);
    assert_eq!(table.publish(started, terminal, 12), Ok(true));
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
        .find(|at| *at != started.entry && *at != 0)
        .unwrap();
    let keys = [0, started.entry, free, table.entries(), u32::MAX]
        .map(|entry| Started { entry, ..started });
    let other = Started {
        generation: started.generation + 1,
        ..started
    };
    for (marker, key) in (20..).zip(keys.into_iter().chain([other])) {
        let refused = (table.publish(key, stray(marker), 13))
            .expect_err("the entry owes no terminal under that key");
        assert_eq!(
            (refused.outcome, refused.intended_us, refused.decided_us),
            (Outcome::Complete, marker, 11),
            "{key:?}: the refused terminal comes back as it went"
        );
        assert_eq!(refused.into_buffer().len(), 2, "{key:?}: with its buffer");
        if key != started {
            assert!(!table.retired(key), "{key:?}: and it owes no retirement");
        }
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
    table.unlend(second).unwrap();
    table.unlend(lent).unwrap();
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
    let (started, _) = start(&mut table, 25, Outcome::Complete);
    assert_eq!(
        started.entry, live.entry,
        "the later request starts in its turn"
    );
    let expired = done(table.take(late, 26));
    assert_eq!(
        stamps(&expired),
        (Outcome::Expired, 25, 25, None),
        "both stamps are the turn's time, five past the deadline"
    );
    assert_eq!(instants(&expired), (1, 10), "the request's own instants");
    table.release(expired).unwrap();
    assert_eq!(table.counters(), counters(1, 0, 0));
}

/// `stop` ends queued and driven requests with `Outcome::Stopped`, sets `decided_us` and `end_us` to the stop time, and preserves `admitted_us`. It preserves published terminals and lent buffers, discards pending cancels, and refuses new requests with `Refusal::Stopped`. After `stop`, `publish` drops both a `Complete` and a `Cancelled` and increments `late_results` only for the `Complete`.
#[test]
fn a_stop_ends_every_pending_request_stopped_and_keeps_what_was_written() {
    let mut table = Table::new(5, LIMITS);
    let lent = table.lend(5).unwrap();
    let published = get(&mut table, 1, 10, 100).unwrap();
    let (started, terminal) = start(&mut table, 11, Outcome::Missing);
    assert_eq!(table.publish(started, terminal, 12), Ok(true));
    let driven = get(&mut table, 2, 13, 100).unwrap();
    let (held, result) = start(&mut table, 14, Outcome::Complete);
    table.admitted(held, 14);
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
    assert_eq!(
        table.publish(held, result, 53),
        Ok(false),
        "the result behind the stop is dropped"
    );
    assert_eq!(table.publish(unread, ending, 54), Ok(false));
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
        table.put(lent, KEY, Request::Get, 5, 900, 60).unwrap(),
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
    let (started, ending) = start(&mut table, 11, Outcome::Cancelled);
    let queued = get(&mut table, 2, 12, 100).unwrap();
    assert!(table.cancel(driven));

    table.close();
    assert!(table.waiting(), "the close is the polling side's to see");
    assert!(
        matches!(table.next(13), Some(Work::Cancel { started: at }) if at == started),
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
    table.release(stopped).unwrap();
    assert_eq!(table.publish(started, ending, 18), Ok(false));
    assert!(table.retired(started));
    assert_eq!(
        table.counters(),
        counters(0, 0, 0),
        "the queued request's buffer stood in its entry"
    );
}

/// `waiting` reads a cancel's notice and the close each alone. An open table with no request has nothing for the polling side, and neither has one whose only request is driven. A cancel of that request is work with the inbox empty, until a turn takes the notice; and the close is work with the inbox and the cancel list empty.
#[test]
fn a_cancel_s_notice_and_the_close_are_each_work_alone() {
    let mut table = Table::new(1, LIMITS);
    assert!(!table.waiting(), "an open table with no request");
    let ticket = get(&mut table, 1, 10, 100).unwrap();
    let (started, ending) = start(&mut table, 11, Outcome::Cancelled);
    assert!(!table.waiting(), "the driven request left the inbox");

    assert!(table.cancel(ticket));
    assert!(table.waiting(), "the cancel's notice is the only work");
    assert!(matches!(table.next(12), Some(Work::Cancel { started: at }) if at == started));
    assert!(!table.waiting(), "the notice was taken");
    assert_eq!(table.publish(started, ending, 13), Ok(false));
    assert!(table.retired(started));

    table.close();
    assert!(
        table.waiting(),
        "the close is work with nothing queued and no cancel"
    );
    assert!(table.next(14).is_none());
}

/// A request that reuses an entry starts with `admitted_us` set to `None`.
#[test]
fn an_admission_stays_with_its_own_request() {
    let mut table = Table::new(1, LIMITS);
    let first = get(&mut table, 1, 10, 100).unwrap();
    let (started, terminal) = start(&mut table, 11, Outcome::Complete);
    table.admitted(started, 11);
    assert_eq!(table.publish(started, terminal, 12), Ok(true));
    let read = done(table.take(first, 13));
    table.release(read).unwrap();
    assert!(table.retired(started));
    assert_eq!(table.counters(), counters(0, 0, 0));

    let second = get(&mut table, 2, 20, 10).unwrap();
    assert_eq!((second.entry, second.generation), (first.entry, 2));
    let (again, _held) = start(&mut table, 21, Outcome::Complete);
    assert_eq!(again.entry, first.entry);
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
    table.unlend(lent).unwrap();
}

/// A start hands its request out whole. A get, a put and an invalidate, each of a key and of instants of its own, are queued through a loan: the submit `next` returns for each holds the key, the request, the three instants and the entry's own buffer it was queued with, with the byte its loan wrote, under the key of its entry and its generation.
#[test]
fn a_start_hands_out_every_field_its_request_was_queued_with() {
    let mut table = Table::starting_at(3, LIMITS, 4);
    let requests = [
        Request::Get,
        put(1, 2, 3),
        Request::Invalidate { low: 5, high: 6 },
    ];
    let mut queued = Vec::new();
    for (mark, request) in (1u8..).zip(requests) {
        let (key, intended_us) = ([mark; 32], u64::from(mark));
        let (attempted_us, deadline_us) = (10 * intended_us, 100 + intended_us);
        let mut lent = table.lend(attempted_us).unwrap();
        lent.buffer()[0] = mark;
        let instants = [intended_us, attempted_us, deadline_us];
        let handed = (key, request, instants, place_of(lent.buffer()));
        let ticket = (table.put(lent, key, request, intended_us, deadline_us, 50))
            .unwrap()
            .unwrap();
        queued.push((mark, ticket, handed));
    }
    for (mark, ticket, handed) in queued {
        let (started, submit) = begin(&mut table, 60);
        assert_eq!(
            (started.entry, started.generation),
            (ticket.entry, 4),
            "{mark}"
        );
        assert_eq!(whole(&submit), handed, "{mark}");
        assert_eq!(submit.buffer[0], mark, "{mark}: the byte its loan wrote");
    }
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

/// The table returns the first applicable refusal: `Stopped` after close, `Busy` at capacity, then `Invalid` for a put through `submit` and for a request that fails validation. Only `Busy` increments the busy counter.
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
        generation: 1,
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
        Err(Refusal::Busy)
    );
    assert_eq!(
        table.counters(),
        counters(2, 3, 0),
        "a full table refuses a put through `submit` busy, and counts it, ahead of its shape"
    );

    table.close();
    assert_eq!(table.lend(16).unwrap_err(), Refusal::Stopped);
    assert_eq!(
        table.submit(KEY, invalid, 1, 100, 17),
        Err(Refusal::Stopped)
    );
    assert_eq!(
        table.submit(KEY, put(1, 1, 1), 1, 100, 17),
        Err(Refusal::Stopped),
        "a closed table refuses a put through `submit` stopped, ahead of its shape"
    );
    let [valid, unshaped] = held;
    assert_eq!(
        table.put(valid, KEY, put(1, 1, 1), 1, 100, 18).unwrap(),
        Err(Refusal::Stopped)
    );
    assert_eq!(
        table.put(unshaped, KEY, put(5, 1, 1), 1, 100, 19).unwrap(),
        Err(Refusal::Stopped)
    );
    assert_eq!(
        table.counters(),
        counters(0, 3, 0),
        "a closed table counts no call as busy"
    );
}

/// Entries are reused in the order they were freed: a freed entry goes last among the free ones, whether a cancel, an unlend or a refused put freed it, so the entries serve in turn. The loan a refused `submit` took goes back first, for a put, for a deadline at the call and for a reversed interval, so the next tickets name the entries they would have named with no refused call. The table holds four entries, so the three refused calls are no whole turn of the free ones.
#[test]
fn a_freed_entry_serves_last_and_a_refused_submit_keeps_the_order() {
    let mut table = Table::new(4, LIMITS);
    let first = get(&mut table, 1, 10, 100).unwrap();
    assert!(table.cancel(first));
    let second = get(&mut table, 2, 11, 100).unwrap();
    assert_eq!(
        (first.entry, second.entry),
        (0, 1),
        "the entry a cancel freed waits behind the free ones"
    );
    assert!(table.cancel(second));

    let lent = table.lend(12).unwrap();
    table.unlend(lent).unwrap();
    let lent = table.lend(13).unwrap();
    assert_eq!(
        table.put(lent, KEY, put(5, 1, 1), 1, 100, 14).unwrap(),
        Err(Refusal::Invalid)
    );

    assert_eq!(
        table.submit(KEY, put(1, 1, 1), 1, 100, 15),
        Err(Refusal::Invalid),
        "a put through `submit`"
    );
    assert_eq!(
        get(&mut table, 3, 16, 0),
        Err(Refusal::Invalid),
        "a deadline at the call"
    );
    let reversed = Request::Invalidate { low: 2, high: 1 };
    assert_eq!(
        table.submit(KEY, reversed, 1, 100, 17),
        Err(Refusal::Invalid)
    );
    let served = [4, 5, 6, 7].map(|marker| get(&mut table, marker, 18, 100).unwrap());
    assert_eq!(
        served.map(|ticket| (ticket.entry, ticket.generation)),
        [(0, 2), (1, 2), (2, 1), (3, 1)],
        "the cancels, the unlend and the refused put each freed an entry last, and no refused submit moved one"
    );
}

/// A terminal that is not `Complete` shows no byte, whatever object it names. The case builds terminals that neither the driver nor the table writes: on a buffer an earlier loan filled, one of each outcome but `Complete` with an object whose lengths fit the buffer, and each reads empty. A `Complete` one with the same object reads the bytes its own turn wrote into the buffer, as a get's fragments would, and none of the earlier loan's.
#[test]
fn a_terminal_that_is_not_complete_shows_no_byte_of_its_buffer() {
    let mut table = Table::new(1, LIMITS);
    let mut lent = table.lend(1).unwrap();
    lent.buffer().fill(0xAB);
    table.unlend(lent).unwrap();
    let object = Object {
        metadata_len: 4,
        body_len: 12,
        allocation: None,
    };

    let others = [
        Outcome::Missing,
        Outcome::Published,
        Outcome::Acknowledged,
        Outcome::NotStarted,
        Outcome::Failed,
        Outcome::Pressure,
        Outcome::Unknown,
        Outcome::OwnerUnavailable,
        Outcome::Expired,
        Outcome::Cancelled,
        Outcome::Stopped,
    ];
    for outcome in others {
        let ticket = get(&mut table, 1, 2, 100).unwrap();
        let (started, mut terminal) = start(&mut table, 3, outcome);
        terminal.object = Some(object);
        assert_eq!(table.publish(started, terminal, 4), Ok(true));
        let read = done(table.take(ticket, 5));
        assert!(
            read.terminal().bytes().is_empty(),
            "{outcome:?}: the earlier loan's bytes stand in the buffer and none shows"
        );
        table.release(read).unwrap();
        assert!(table.retired(started));
    }

    let complete = get(&mut table, 2, 6, 100).unwrap();
    let (started, mut submit) = begin(&mut table, 7);
    submit.buffer.fill(0xCD);
    let mut terminal = Terminal::of(submit, Outcome::Complete, 7);
    terminal.object = Some(object);
    assert_eq!(table.publish(started, terminal, 8), Ok(true));
    let read = done(table.take(complete, 9));
    assert_eq!(
        read.terminal().bytes(),
        [0xCD; 16],
        "the bytes its own turn wrote"
    );
    table.release(read).unwrap();
    assert!(table.retired(started));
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
    table.unlend(lent).unwrap();
    let lent = table.lend(12).unwrap();
    assert_eq!(
        table.put(lent, KEY, put(1, 1, 0), 1, 100, 13).unwrap(),
        Err(Refusal::Invalid)
    );
    assert_eq!(table.counters(), counters(0, 0, 0));

    let last = get(&mut table, 2, 14, 100).unwrap();
    assert_eq!(last.generation, u64::MAX, "the entry kept its generation");
    let (started, terminal) = start(&mut table, 15, Outcome::Complete);
    assert_eq!(table.publish(started, terminal, 16), Ok(true));
    let read = done(table.take(last, 17));
    table.release(read).unwrap();
    assert!(table.retired(started));
    assert_eq!(table.counters(), counters(0, 0, 0));
    assert_eq!(
        table.lend(18).unwrap_err(),
        Refusal::Busy,
        "the ticketed request retired the entry"
    );
}

/// What ends a request here ahead of the polling side's publication, so that the publication is dropped.
#[derive(Debug, Clone, Copy)]
enum Ahead {
    /// The caller's cancel.
    Cancel,
    /// A take at the deadline, which writes the request's terminal.
    Deadline,
}

/// What a dropped terminal reads: its outcome, its status and its deciding endpoint.
type Reads = (Outcome, Option<Status>, Option<u32>);

/// One dropped publication: the request, whether a turn's admission of it was reported, what ended it here, what the dropped terminal reads, and the late count behind the drop.
type Dropped = (Request, bool, Ahead, Reads, u64);

/// Holds each dropped publication to its late count, each in a table of one entry of its own. The request starts, its admission is reported where the row says so, the row's ending comes ahead, and the polling side then publishes a terminal that reads as the row says. The publication is dropped and the count is read behind that drop. The retirement comes ahead of the release of a terminal the take wrote, which carries no buffer, and the entry stays in use between the two.
fn the_late_count_behind_each(dropped: &[Dropped]) {
    for &(request, admitted, ahead, reads, late) in dropped {
        let row = format!("{request:?}, admitted: {admitted}, behind {ahead:?}, {reads:?}");
        let mut table = Table::new(1, LIMITS);
        let ticket = queue(&mut table, request, 10, 90);
        let (started, mut terminal) = start(&mut table, 20, reads.0);
        (terminal.status, terminal.endpoint) = (reads.1, reads.2);
        if admitted {
            table.admitted(started, 20);
        }
        let written = match ahead {
            Ahead::Cancel => {
                assert!(table.cancel(ticket), "{row}");
                None
            }
            Ahead::Deadline => Some(done(table.take(ticket, 100))),
        };
        assert_eq!(table.publish(started, terminal, 101), Ok(false), "{row}");
        assert_eq!(table.counters().late_results, late, "{row}");
        assert!(table.retired(started), "{row}");
        if let Some(written) = written {
            assert_eq!(
                table.counters().entries_in_use,
                1,
                "{row}: the taken terminal holds the entry behind the retirement"
            );
            table.release(written).unwrap();
        }
        assert_eq!(table.counters(), counters(0, 0, late), "{row}");
    }
}

/// `publish` drops a terminal that arrives after a cancel, and the count follows what the dropped terminal reads. `late_results` stays unchanged for a cancelled put's `NotStarted` and for `Expired`, `Cancelled`, `OwnerUnavailable` and `Stopped`, none of which a reply of the owner decided; for an `Unknown`, whatever its request, here a get's; and for a get's `Failed` that names no deciding endpoint, here one the engine's wait ended with no answer. It rises by one for each of the five outcomes an owner's reply decides, a dropped `Complete`, `Published`, `Missing`, `Pressure` and `Acknowledged`; the last three count with their deciding endpoint and with none.
#[test]
fn a_cancelled_put_s_own_ending_is_not_a_late_result() {
    let (get, put, cancel) = (Request::Get, put(1, 1, 1), Ahead::Cancel);
    let bare = |outcome| (outcome, None, None);
    let replied = |outcome, status| (outcome, status, Some(0));
    let unanswered = (Outcome::Failed, Some(Status::OwnerUnavailable), None);
    let pressure = replied(Outcome::Pressure, Some(Status::ReceivePressure));
    let acknowledged = replied(Outcome::Acknowledged, None);
    the_late_count_behind_each(&[
        (put, false, cancel, bare(Outcome::NotStarted), 0),
        (get, false, cancel, bare(Outcome::Expired), 0),
        (get, false, cancel, bare(Outcome::Cancelled), 0),
        (get, false, cancel, bare(Outcome::OwnerUnavailable), 0),
        (get, false, cancel, bare(Outcome::Stopped), 0),
        (get, true, cancel, bare(Outcome::Complete), 1),
        (get, true, cancel, bare(Outcome::Published), 1),
        (get, true, cancel, unanswered, 0),
        (get, true, cancel, bare(Outcome::Unknown), 0),
        (get, true, cancel, replied(Outcome::Missing, None), 1),
        (get, true, cancel, pressure, 1),
        (INVALIDATE, true, cancel, acknowledged, 1),
        (get, false, cancel, bare(Outcome::Missing), 1),
        (get, false, cancel, bare(Outcome::Acknowledged), 1),
        (get, false, cancel, bare(Outcome::Pressure), 1),
    ]);
}

/// A dropped `Failed` is a late result where a reply decided it. A get's counts with its deciding endpoint and not without: both terminals carry `TooLarge`, which the driver writes for an owner's refusal of the object's size and for the engine's own refusal of an object above the caps, so the endpoint alone decides. A sent invalidate's counts, though its terminal names no endpoint: the activation of a later session decided it. A cancelled, admitted put's counts as the owner settled it, with the cancel's status and its endpoint.
#[test]
fn a_dropped_failed_get_with_a_deciding_endpoint_and_a_failed_invalidate_are_late_results() {
    let (get, put, cancel) = (Request::Get, put(1, 1, 1), Ahead::Cancel);
    let failed = |status, endpoint| (Outcome::Failed, status, endpoint);
    let (too_large, cancelled) = (Some(Status::TooLarge), Some(Status::Cancelled));
    the_late_count_behind_each(&[
        (get, true, cancel, failed(too_large, Some(0)), 1),
        (get, true, cancel, failed(too_large, None), 0),
        (INVALIDATE, true, cancel, failed(None, None), 1),
        (put, true, cancel, failed(cancelled, Some(0)), 1),
    ]);
}

/// The late count rises only where a reply of the owner decided the dropped result, and each row reads it behind its own drop. The caller's cancel drops the `Unknown` that the engine settles for an admitted put under a silent owner, and the `Failed` of a get whose session ended. A take at the deadline drops the `Failed` of a get the engine's wait ended with no answer within its attempts. Each `Failed` carries the status the driver writes with it and names no deciding endpoint, and none of the three counts; the `Published` that an owner's reply gave a cancelled put is the one that does.
#[test]
fn a_dropped_ending_that_no_reply_decided_is_no_late_result() {
    let (get, put) = (Request::Get, put(1, 1, 1));
    let (cancel, deadline) = (Ahead::Cancel, Ahead::Deadline);
    let failed = |status| (Outcome::Failed, Some(status), None);
    the_late_count_behind_each(&[
        (put, true, cancel, (Outcome::Unknown, None, None), 0),
        (get, true, cancel, failed(Status::SessionMismatch), 0),
        (get, true, deadline, failed(Status::OwnerUnavailable), 0),
        (put, true, cancel, (Outcome::Published, None, Some(0)), 1),
    ]);
}

/// A dropped `Stopped` is no late result: the stop is the runtime's own ending, and no reply of the owner decided it. Behind the stop's terminal, which the table wrote, the polling side's `Stopped` for the same request is dropped with the request's own buffer, and the count stays.
#[test]
fn a_dropped_stopped_publication_is_no_late_result() {
    let mut table = Table::new(1, LIMITS);
    let ticket = get(&mut table, 1, 10, 100).unwrap();
    let (started, stopped) = start(&mut table, 11, Outcome::Stopped);
    table.stop(20);
    assert_eq!(
        table.publish(started, stopped, 21),
        Ok(false),
        "the stop's terminal stands"
    );
    assert_eq!(
        table.counters(),
        counters(1, 0, 0),
        "the runtime's own ending is no late result"
    );
    let read = done(table.take(ticket, 22));
    assert_eq!(stamps(&read), (Outcome::Stopped, 20, 20, None));
    table.release(read).unwrap();
    assert!(table.retired(started));
    assert_eq!(table.counters(), counters(0, 0, 0));
}

/// The first `contain` closes admission and ends pending requests as `Contained` at the containment timestamp, preserving reported admission times; a queued put ends `Contained` too, where `stop` writes `NotStarted`. It preserves published terminals and discards pending cancels. Repeated `contain` calls preserve the original timestamps. After containment, the table discards both `Contained` and `Complete` publications. Only `Complete` increments `late_results`: it represents the owner's reply, while `Contained` represents the runtime's own ending. The table refuses a later get, and a put through a buffer lent before the containment, with `Refusal::Contained`.
#[test]
fn a_containment_ends_every_pending_request_contained_and_keeps_what_was_written() {
    let mut table = Table::new(7, LIMITS);
    let lent = table.lend(5).unwrap();
    let published = get(&mut table, 1, 10, 100).unwrap();
    let (started, terminal) = start(&mut table, 11, Outcome::Missing);
    assert_eq!(table.publish(started, terminal, 12), Ok(true));
    let driven = get(&mut table, 2, 13, 100).unwrap();
    let (held, result) = start(&mut table, 14, Outcome::Complete);
    table.admitted(held, 14);
    let silent = get(&mut table, 3, 15, 100).unwrap();
    let (unanswered, ending) = start(&mut table, 16, Outcome::Contained);
    let cancelled = get(&mut table, 4, 17, 100).unwrap();
    let _unread = begin(&mut table, 18);
    assert!(table.cancel(cancelled));
    let queued = get(&mut table, 5, 19, 100).unwrap();
    let unstarted = queue_put(&mut table, 20, 100);

    table.contain(50);
    assert!(table.closed());
    assert!(
        table.next(51).is_none(),
        "the containment hands out neither a queued request nor the pending cancel"
    );
    table.contain(60);
    assert_eq!(
        done(table.take(published, 61)).terminal().outcome,
        Outcome::Missing
    );
    assert_eq!(table.publish(unanswered, ending, 62), Ok(false));
    assert_eq!(
        table.counters().late_results,
        0,
        "the runtime's own ending is dropped uncounted"
    );
    assert_eq!(
        table.publish(held, result, 63),
        Ok(false),
        "the result behind the containment is dropped"
    );
    assert_eq!(table.counters().late_results, 1, "the owner's reply");
    let ended = [
        (driven, Some(14)),
        (silent, None),
        (queued, None),
        (unstarted, None),
    ];
    for (ticket, admitted_us) in ended {
        let contained = done(table.take(ticket, 400));
        assert_eq!(
            stamps(&contained),
            (Outcome::Contained, 50, 50, admitted_us),
            "the first containment's time, read past the deadline"
        );
        assert!(matches!(table.take(ticket, 401), Taken::Gone));
    }
    assert!(matches!(table.take(cancelled, 402), Taken::Gone));
    assert_eq!(
        table.put(lent, KEY, Request::Get, 5, 900, 70).unwrap(),
        Err(Refusal::Contained),
        "a buffer lent ahead of the containment stays valid and its put is refused"
    );
    assert_eq!(get(&mut table, 6, 71, 100), Err(Refusal::Contained));
}

/// `Refusal::Contained` takes precedence over capacity and request-shape errors for lend, submit, and put, including put through an earlier loan. These refusals leave the `Busy` count unchanged. `closed_by` returns `None` while admission is open, `Some(Refusal::Stopped)` after `close`, and `Some(Refusal::Contained)` after a subsequent `contain`.
#[test]
fn a_contained_table_refuses_contained_ahead_of_busy_also_behind_a_close() {
    let mut table = Table::new(2, LIMITS);
    assert_eq!(table.closed_by(), None);
    let held = [table.lend(10).unwrap(), table.lend(11).unwrap()];
    table.close();
    assert_eq!(table.closed_by(), Some(Refusal::Stopped));
    assert_eq!(get(&mut table, 1, 12, 100), Err(Refusal::Stopped));

    table.contain(20);
    assert_eq!(table.closed_by(), Some(Refusal::Contained));
    assert_eq!(table.lend(21).unwrap_err(), Refusal::Contained);
    assert_eq!(get(&mut table, 2, 22, 100), Err(Refusal::Contained));
    assert_eq!(
        table.submit(KEY, put(1, 1, 1), 1, 100, 23),
        Err(Refusal::Contained),
        "a put through `submit`, ahead of its shape"
    );
    let [valid, unshaped] = held;
    assert_eq!(
        table.put(valid, KEY, put(1, 1, 1), 1, 100, 24).unwrap(),
        Err(Refusal::Contained)
    );
    assert_eq!(
        table.put(unshaped, KEY, put(5, 1, 1), 1, 100, 25).unwrap(),
        Err(Refusal::Contained)
    );
    assert_eq!(
        table.counters(),
        counters(0, 0, 0),
        "each refused put returned its entry, and the busy count stays zero"
    );
}

/// The driven get and queued put retain the first call's timestamp and outcomes: `Contained` for both if `contain` runs first; `Stopped` for the get and `NotStarted` for the put if `stop` runs first. After both calls, the table refuses a later get with `Refusal::Contained`.
#[test]
fn a_stop_and_a_containment_keep_each_other_s_terminals_and_the_refusals_read_contained() {
    let pending = |table: &mut Table| {
        let driven = get(table, 1, 10, 90).unwrap();
        let _held = begin(table, 11);
        (driven, queue_put(table, 12, 88))
    };
    let mut table = Table::new(2, LIMITS);
    let (driven, queued) = pending(&mut table);
    table.contain(50);
    table.stop(60);
    for ticket in [driven, queued] {
        let ended = done(table.take(ticket, 61));
        assert_eq!(stamps(&ended), (Outcome::Contained, 50, 50, None));
        table.release(ended).unwrap();
    }
    assert_eq!(
        get(&mut table, 2, 62, 90),
        Err(Refusal::Contained),
        "the stop keeps the containment's cause"
    );

    let mut table = Table::new(2, LIMITS);
    let (driven, queued) = pending(&mut table);
    table.stop(50);
    assert_eq!(table.closed_by(), Some(Refusal::Stopped));
    table.contain(60);
    let stopped = done(table.take(driven, 61));
    assert_eq!(stamps(&stopped), (Outcome::Stopped, 50, 50, None));
    let waited = done(table.take(queued, 62));
    assert_eq!(stamps(&waited), (Outcome::NotStarted, 50, 50, None));
    table.release(waited).unwrap();
    assert_eq!(
        get(&mut table, 2, 63, 90),
        Err(Refusal::Contained),
        "the containment replaces the stop's cause"
    );
}

/// BOUNDED: the tested calls preserve the thread's allocation count measured after `Table::new`, a start's return and a refused publication among them.
#[test]
fn no_call_behind_the_construction_allocates() {
    let mut table = Table::new(3, LIMITS);
    let allocations = crate::instrument::allocations();

    let lent = table.lend(1).unwrap();
    table.unlend(lent).unwrap();
    let lent = table.lend(2).unwrap();
    assert_eq!(
        table.put(lent, KEY, put(5, 1, 1), 2, 100, 3).unwrap(),
        Err(Refusal::Invalid)
    );
    assert_eq!(
        table.submit(KEY, put(1, 1, 1), 3, 100, 4),
        Err(Refusal::Invalid)
    );
    assert_eq!(get(&mut table, 4, 5, 0), Err(Refusal::Invalid));

    let mut lent = table.lend(6).unwrap();
    lent.buffer()[0] = 1;
    let kept = table
        .put(lent, KEY, put(1, 1, 1), 6, 100, 7)
        .unwrap()
        .unwrap();
    let unstarted = get(&mut table, 8, 8, 2).unwrap();
    let held = table.lend(9).unwrap();
    assert_eq!(get(&mut table, 9, 9, 100), Err(Refusal::Busy));
    assert_eq!(table.lend(9).unwrap_err(), Refusal::Busy);
    assert!(table.waiting());
    let (started, terminal) = start(&mut table, 9, Outcome::Published);
    table.admitted(started, 9);
    assert!(matches!(table.take(kept, 9), Taken::Pending { .. }));
    assert!(matches!(table.next(10), Some(Work::Expired { .. })));
    assert_eq!(table.publish(started, terminal, 11), Ok(true));
    let read = done(table.take(kept, 12));
    table.release(read).unwrap();
    assert!(table.retired(started));
    let expired = done(table.take(unstarted, 12));
    table.release(expired).unwrap();
    table.unlend(held).unwrap();

    let late = get(&mut table, 13, 13, 7).unwrap();
    let (started, terminal) = start(&mut table, 14, Outcome::Complete);
    let expired = done(table.take(late, 20));
    assert_eq!(
        table.publish(started, terminal, 21),
        Ok(false),
        "the result is late"
    );
    table.release(expired).unwrap();
    assert!(table.retired(started));

    let queued = get(&mut table, 30, 30, 100).unwrap();
    assert!(table.cancel(queued));
    let driven = get(&mut table, 31, 31, 100).unwrap();
    let (started, terminal) = start(&mut table, 32, Outcome::Cancelled);
    assert!(table.cancel(driven));
    assert!(matches!(table.next(33), Some(Work::Cancel { .. })));
    assert_eq!(table.publish(started, terminal, 34), Ok(false));
    assert!(table.retired(started));
    let unread = get(&mut table, 35, 35, 100).unwrap();
    let (started, terminal) = start(&mut table, 36, Outcome::Missing);
    assert_eq!(table.publish(started, terminal, 37), Ok(true));
    assert!(table.cancel(unread) && !table.cancel(unread));
    assert!(matches!(table.take(unread, 38), Taken::Gone));
    assert!(table.retired(started));

    let returned = get(&mut table, 39, 39, 100).unwrap();
    let (started, submit) = begin(&mut table, 39);
    assert!(table.unstarted(started, submit).is_ok());
    let (started, terminal) = start(&mut table, 39, Outcome::Complete);
    let stale = Started {
        generation: started.generation + 1,
        ..started
    };
    let terminal = (table.publish(stale, terminal, 39)).expect_err("a key of no request");
    assert_eq!(table.publish(started, terminal, 39), Ok(true));
    let read = done(table.take(returned, 39));
    table.release(read).unwrap();
    assert!(table.retired(started));

    let lent = table.lend(40).unwrap();
    let driven = get(&mut table, 41, 41, 100).unwrap();
    let (started, terminal) = start(&mut table, 42, Outcome::Complete);
    let queued = get(&mut table, 43, 43, 100).unwrap();
    table.close();
    assert!(table.closed() && table.next(44).is_none());
    assert_eq!(table.lend(44).unwrap_err(), Refusal::Stopped);
    assert_eq!(get(&mut table, 44, 44, 100), Err(Refusal::Stopped));
    assert_eq!(
        table.put(lent, KEY, Request::Get, 44, 200, 45).unwrap(),
        Err(Refusal::Stopped)
    );
    table.stop(50);
    for ticket in [driven, queued] {
        let stopped = done(table.take(ticket, 51));
        assert_eq!(stopped.terminal().outcome, Outcome::Stopped);
        table.release(stopped).unwrap();
    }
    assert_eq!(table.publish(started, terminal, 52), Ok(false));
    assert!(table.retired(started));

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

/// No formatter of the table's values prints a byte of a buffer. A lent buffer, a started request and a taken terminal each show the buffer's length, so bytes an earlier request left in it reach no log line: here a `Missing` terminal, whose own bytes are none, stands on a buffer full of an earlier loan's marker, and a `Complete` one shows neither that marker nor the two bytes that are its own.
#[test]
fn no_formatted_value_shows_a_byte_of_its_buffer() {
    let mut table = Table::new(1, LIMITS);
    let mut lent = table.lend(1).unwrap();
    lent.buffer().fill(0xAB);
    let shown = format!("{lent:?}");
    assert!(
        shown.contains("room: 16") && !shown.contains("171"),
        "{shown}"
    );
    let ticket = table
        .put(lent, KEY, Request::Get, 2, 100, 3)
        .unwrap()
        .unwrap();
    let work = table.next(4).unwrap();
    let shown = format!("{work:?}");
    assert!(
        shown.contains("room: 16") && !shown.contains("171"),
        "{shown}"
    );
    let Work::Start { started, submit } = work else {
        panic!("the get starts: {shown}");
    };
    let missing = Terminal::of(submit, Outcome::Missing, 5);
    assert_eq!(table.publish(started, missing, 6), Ok(true));
    let taken = table.take(ticket, 7);
    let shown = format!("{taken:?}");
    assert!(
        shown.contains("room: 16") && !shown.contains("171"),
        "{shown}"
    );
    let read = done(taken);
    assert!(read.terminal().bytes().is_empty());
    assert_eq!(
        read.terminal().intended_us,
        2,
        "the formatted terminal is the request's own"
    );
    table.release(read).unwrap();
    assert!(table.retired(started));

    // A `Complete` terminal's own bytes, which differ from the marker, are printed no more than the marker is.
    let ticket = get(&mut table, 3, 8, 100).unwrap();
    let (started, mut submit) = begin(&mut table, 9);
    submit.buffer[..2].fill(0xCD);
    let mut complete = Terminal::of(submit, Outcome::Complete, 10);
    complete.object = Some(Object {
        metadata_len: 1,
        body_len: 1,
        allocation: None,
    });
    assert_eq!(table.publish(started, complete, 11), Ok(true));
    let taken = table.take(ticket, 12);
    let shown = format!("{taken:?}");
    assert!(
        shown.contains("room: 16") && !shown.contains("171") && !shown.contains("205"),
        "{shown}"
    );
    assert_eq!(done(taken).terminal().bytes(), [0xCD; 2]);
}

/// A `Lent` or a `Done` that another table issued names no entry its receiver lent or took a terminal from. Each call that takes one hands it back whole ahead of any change, and the table that issued it then takes it: the receiver's queued request keeps its own buffer, its free entry stays free once, and its counters stand. The loan offered to `unlend` is of the entry that holds the receiver's queued request; the loan offered to `put` and the terminal offered to `release` are of the entry that stands free there.
#[test]
fn a_token_of_another_table_is_refused_ahead_of_any_change() {
    let small = Limits {
        metadata_cap: 1,
        body_cap: 1,
    };
    let mut table = Table::new(2, LIMITS);
    let queued = get(&mut table, 1, 10, 100).unwrap();
    assert_eq!(queued.entry, 0);
    let before = table.counters();

    let mut source = Table::new(2, small);
    let lent = source.lend(11).unwrap();
    let back = table.unlend(lent).expect_err("a loan of another table");
    source.unlend(back).expect("its own table takes the loan");

    let (lent, held) = (source.lend(12).unwrap(), source.lend(13).unwrap());
    let back =
        (table.put(lent, KEY, Request::Get, 1, 100, 14)).expect_err("a loan of another table");
    let theirs = (source.put(back, KEY, Request::Get, 2, 18, 14))
        .expect("its own table takes the loan")
        .expect("and queues its request");
    assert_eq!(
        theirs.entry, 1,
        "the loan and the terminal behind it name the entry that stands free in the receiver"
    );
    source.unlend(held).unwrap();

    let held = source.lend(15).unwrap();
    let taken = done(source.take(theirs, 20));
    let back = table
        .release(taken)
        .expect_err("a terminal of another table");
    source
        .release(back)
        .expect("its own table takes the terminal");
    source.unlend(held).unwrap();
    assert_eq!(source.counters(), counters(0, 0, 0), "each token went home");

    assert_eq!(table.counters(), before, "no refused token moved a count");
    let (_, submit) = begin(&mut table, 21);
    assert_eq!(
        (submit.intended_us, submit.buffer.len()),
        (1, 16),
        "the queued request kept its own buffer"
    );
    let mut free = table.lend(22).unwrap();
    assert_eq!(free.buffer().len(), 16, "the free entry kept its own");
    assert_eq!(
        table.lend(23).unwrap_err(),
        Refusal::Busy,
        "and stands among the free entries once"
    );
    table.unlend(free).unwrap();
}

/// A terminal taken from entry 1 of another table of two entries with the caps `limits`, which carries that entry's buffer where `carried`, with the table it was taken from, which alone takes it back.
fn a_done_of_another_table(limits: Limits, carried: bool) -> (Table, Done) {
    let mut source = Table::new(2, limits);
    let _first = source.lend(30).unwrap();
    let theirs = get(&mut source, 2, 31, 9).unwrap();
    assert_eq!(theirs.entry, 1);
    if carried {
        let (started, terminal) = start(&mut source, 32, Outcome::Complete);
        assert_eq!(source.publish(started, terminal, 33), Ok(true));
    }
    let done = done(source.take(theirs, 40));
    (source, done)
}

/// A token is held to the kind of hold its entry stands under. A `Lent` of another table is refused at an entry whose own taken terminal is out, by `unlend` and by `put`. A `Done` of another table, with a buffer or without, is refused at an entry that is lent, and one without a buffer at an entry whose own taken terminal carries it. A token whose entry lies past the table is refused. Each refusal leaves the table as it was: its own `Lent` and `Done` return, and the lent entry serves next at its first generation, the taken one behind it at its second. The case runs on sixteen-byte buffers and again with zero caps on both sides, where every buffer stands at one place, so no refusal rests on the buffer's place: the kind of hold refuses each token but two, the `Done` with no buffer at the taken entry, which the record of what that entry's terminal carried refuses, and the token past the table, which names no entry.
#[test]
fn a_token_of_the_other_kind_is_refused_at_a_held_entry() {
    for limits in [LIMITS, EMPTY] {
        a_token_of_the_other_kind_is_refused(limits);
    }
}

fn a_token_of_the_other_kind_is_refused(limits: Limits) {
    let mut table = Table::new(2, limits);
    let ticket = get(&mut table, 1, 10, 100).unwrap();
    let (started, terminal) = start(&mut table, 11, Outcome::Complete);
    assert_eq!(table.publish(started, terminal, 12), Ok(true));
    assert!(table.retired(started));
    let own_done = done(table.take(ticket, 13));
    let own_lent = table.lend(14).unwrap();
    assert_eq!(ticket.entry, 0, "entry 0 stands taken and entry 1 lent");
    let before = table.counters();

    let mut source = Table::new(2, limits);
    let mut lent = source.lend(20).unwrap();
    assert_eq!(
        own_done.terminal().stands_at(place_of(lent.buffer())),
        limits == EMPTY,
        "the premise: only buffers that hold no byte share the place the taken entry recorded"
    );
    let lent = table.unlend(lent).expect_err("a loan at a taken entry");
    let lent =
        (table.put(lent, KEY, Request::Get, 1, 100, 22)).expect_err("a loan at a taken entry");
    source.unlend(lent).expect("its own table takes the loan");

    for carried in [true, false] {
        let (mut source, theirs) = a_done_of_another_table(limits, carried);
        let Err(theirs) = table.release(theirs) else {
            panic!("a terminal that carries its buffer ({carried}) at a lent entry");
        };
        source
            .release(theirs)
            .expect("its own table takes the terminal");
    }

    let mut source = Table::new(1, limits);
    let theirs = get(&mut source, 3, 50, 5).unwrap();
    let bare = done(source.take(theirs, 55));
    let bare = table
        .release(bare)
        .expect_err("a terminal with no buffer at an entry taken with its buffer");
    source
        .release(bare)
        .expect("its own table takes the terminal");

    let mut source = Table::new(3, limits);
    let held = [source.lend(60).unwrap(), source.lend(61).unwrap()];
    let past = source.lend(62).unwrap();
    let past = table
        .unlend(past)
        .expect_err("a loan of an entry past the table");
    (held.into_iter().chain([past])).for_each(|lent| source.unlend(lent).unwrap());

    assert_eq!(table.counters(), before, "no refused token moved a count");
    table.unlend(own_lent).unwrap();
    table.release(own_done).unwrap();
    assert_eq!(table.counters(), counters(0, 0, 0));
    let served = [4, 5].map(|marker| get(&mut table, marker, 70, 100).unwrap());
    assert_eq!(
        served.map(|next| (next.entry, next.generation)),
        [(1, 1), (0, 2)],
        "the lent entry came back first and served no request, and the taken one served one"
    );
}

/// A `Lent` of another table is refused at an entry that stands lent here too: the buffer it brings is not the one this table lent. With entry 0 lent in a table of sixteen-byte buffers, a `Lent` of entry 0 of a table of two-byte buffers, and one of a table of the same caps, whose buffer has the recorded length at another address, comes back whole from `put` with a valid get and from `unlend`, ahead of any change: the counters stand, a later get takes the other entry with a whole buffer, a further lend finds no free entry, and the entry's own `Lent` returns.
#[test]
fn a_lent_of_another_table_is_refused_at_a_lent_entry() {
    let small = Limits {
        metadata_cap: 1,
        body_cap: 1,
    };
    let mut table = Table::new(2, LIMITS);
    let mut own = table.lend(10).unwrap();
    let before = table.counters();

    for caps in [small, LIMITS] {
        let room = caps.metadata_cap as usize + caps.body_cap as usize;
        let mut source = Table::new(1, caps);
        let theirs = source.lend(11).unwrap();
        let Err(mut theirs) = table.put(theirs, KEY, Request::Get, 1, 100, 12) else {
            panic!("{caps:?}: a loan of another table");
        };
        assert_eq!(
            theirs.buffer().len(),
            room,
            "{caps:?}: the put moved no buffer"
        );
        assert_eq!(table.counters(), before, "the refused put moved no count");

        let Err(theirs) = table.unlend(theirs) else {
            panic!("{caps:?}: a loan of another table");
        };
        assert_eq!(
            table.counters(),
            before,
            "the refused unlend moved no count"
        );
        source.unlend(theirs).expect("its own table takes the loan");
    }

    let later = get(&mut table, 2, 14, 100).unwrap();
    assert_eq!(later.entry, 1, "the lent entry is not free");
    let (_, submit) = begin(&mut table, 15);
    assert_eq!(submit.buffer.len(), 16, "the get took a whole buffer");
    assert_eq!(
        table.lend(16).unwrap_err(),
        Refusal::Busy,
        "no refused return freed the lent entry"
    );
    assert_eq!(own.buffer().len(), 16);
    table.unlend(own).unwrap();
    assert_eq!(table.counters(), counters(1, 1, 0));
}

/// A `Done` of another table that carries a buffer is refused at an entry whose own taken terminal carries its buffer too: the buffer it brings is not the one this table's terminal took out. The release hands it back ahead of any change: the counters stand, the entry's own `Done` returns, and the entry's next request starts with the entry's own buffer.
#[test]
fn a_done_of_another_table_is_refused_at_an_entry_taken_with_its_buffer() {
    let mut table = Table::new(2, LIMITS);
    let first = table.lend(9).unwrap();
    let ticket = get(&mut table, 1, 10, 100).unwrap();
    assert_eq!(ticket.entry, 1);
    let (started, submit) = begin(&mut table, 11);
    let home = submit.buffer.as_ptr();
    let terminal = Terminal::of(submit, Outcome::Complete, 11);
    assert_eq!(table.publish(started, terminal, 12), Ok(true));
    let own = done(table.take(ticket, 13));
    let before = table.counters();

    let (mut source, theirs) = a_done_of_another_table(LIMITS, true);
    let theirs = table
        .release(theirs)
        .expect_err("a terminal of another table");
    assert_eq!(
        table.counters(),
        before,
        "the refused release moved no count"
    );
    source
        .release(theirs)
        .expect("its own table takes the terminal");

    table.release(own).unwrap();
    assert!(table.retired(started));
    table.unlend(first).unwrap();
    let _next = get(&mut table, 2, 14, 100).unwrap();
    let (again, submit) = begin(&mut table, 15);
    assert_eq!(
        (again.entry, submit.buffer.as_ptr()),
        (1, home),
        "the entry kept its own buffer"
    );
}

/// A `Done` that carries a buffer is refused at an entry whose own taken terminal carried none, where the buffer's place tells nothing. In tables whose buffers hold no byte every buffer stands at one address, so the entry's record of what its terminal carried alone refuses a `Done` of another table that carries its buffer, at an entry whose own terminal a take at the deadline wrote. A `Lent` of such a table is refused at that entry by the kind of hold the entry stands under, which alone tells it there. The release hands it back ahead of any change, and its own table takes it: the counters stand, the entry's own `Done` returns, and the entry is free once its request's dropped publication and retirement came.
#[test]
fn a_done_that_carries_a_buffer_is_refused_at_an_entry_whose_terminal_carried_none() {
    let mut table = Table::new(1, EMPTY);
    let ticket = get(&mut table, 1, 10, 5).unwrap();
    let (started, submit) = begin(&mut table, 11);
    let own = done(table.take(ticket, 15));
    assert_eq!(own.terminal().outcome, Outcome::Expired);
    let before = table.counters();

    let mut source = Table::new(1, EMPTY);
    let loan = source.lend(19).unwrap();
    let loan =
        (table.unlend(loan)).expect_err("a loan at a taken entry, where the place tells nothing");
    source.unlend(loan).expect("its own table takes the loan");
    let theirs = get(&mut source, 2, 20, 100).unwrap();
    let (published, terminal) = start(&mut source, 21, Outcome::Complete);
    assert_eq!(source.publish(published, terminal, 22), Ok(true));
    let carrying = done(source.take(theirs, 23));
    assert!(
        carrying.terminal().stands_at(place_of(&submit.buffer)),
        "the premise: the buffer it carries stands at the place of this entry's own"
    );
    let carrying = table
        .release(carrying)
        .expect_err("a terminal that carries a buffer");
    assert_eq!(
        table.counters(),
        before,
        "the refused release moved no count"
    );
    source
        .release(carrying)
        .expect("its own table takes the terminal");

    table.release(own).unwrap();
    let ending = Terminal::of(submit, Outcome::Expired, 24);
    assert_eq!(table.publish(started, ending, 24), Ok(false));
    assert!(table.retired(started));
    assert_eq!(table.counters(), counters(0, 0, 0));
}

/// A closed table holds a token to its entry's buffer ahead of any answer. With entry 0 taken with its buffer and entry 1 lent, a `Done` of a table of two-byte buffers that carries its buffer comes back from `release`, and a `Lent` of that table comes back from `put` with its two bytes, ahead of the `Stopped` a closed table answers a put with. Nothing changed: each of the two goes home to its own table, the table's own `Lent` goes home through its refused put, its own `Done` through its release, and every count reads zero.
#[test]
fn a_shorter_buffer_of_another_table_is_refused_on_a_closed_table_ahead_of_stopped() {
    let small = Limits {
        metadata_cap: 1,
        body_cap: 1,
    };
    let mut table = Table::new(2, LIMITS);
    let ticket = get(&mut table, 1, 10, 100).unwrap();
    let (started, terminal) = start(&mut table, 11, Outcome::Complete);
    assert_eq!(table.publish(started, terminal, 12), Ok(true));
    assert!(table.retired(started));
    let own_done = done(table.take(ticket, 13));
    let own_lent = table.lend(14).unwrap();
    table.close();

    let mut source = Table::new(2, small);
    let theirs = get(&mut source, 2, 20, 100).unwrap();
    let (published, terminal) = start(&mut source, 21, Outcome::Complete);
    assert_eq!(source.publish(published, terminal, 22), Ok(true));
    let short_done = done(source.take(theirs, 23));
    let short_lent = source.lend(24).unwrap();
    let short_done = table
        .release(short_done)
        .expect_err("a terminal of another table, on a closed table");
    let mut short_lent = (table.put(short_lent, KEY, Request::Get, 1, 100, 25))
        .expect_err("a loan of another table, ahead of the close's answer");
    assert_eq!(short_lent.buffer().len(), 2, "the put moved no buffer");
    source
        .release(short_done)
        .expect("its own table takes the terminal");
    source
        .unlend(short_lent)
        .expect("its own table takes the loan");

    assert_eq!(
        table.put(own_lent, KEY, Request::Get, 1, 100, 26).unwrap(),
        Err(Refusal::Stopped),
        "the table's own loan reads the close"
    );
    table.release(own_done).unwrap();
    assert_eq!(table.counters(), counters(0, 0, 0));
}

/// A start the polling side's driver does not take returns through `unstarted`: the request waits in its entry again under its own ticket, first in the inbox and with its own buffer, and a take at its deadline ends it there, so its entry serves again with no report of the polling side. A key of no request gets its submit back whole.
#[test]
fn a_start_that_returns_unstarted_waits_in_its_entry_again() {
    let mut table = Table::new(2, LIMITS);
    let first = get(&mut table, 1, 10, 90).unwrap();
    let second = get(&mut table, 2, 11, 200).unwrap();
    let (started, submit) = begin(&mut table, 20);
    let home = submit.buffer.as_ptr();
    let stale = Started {
        generation: started.generation + 1,
        ..started
    };
    let was = whole(&submit);
    let submit = (table.unstarted(stale, submit)).expect_err("a key of no request returns nothing");
    assert_eq!(whole(&submit), was, "the submit comes back whole");
    assert!(table.unstarted(started, submit).is_ok());
    assert!(table.waiting(), "the returned request is work again");
    assert!(
        matches!(table.take(first, 21), Taken::Pending { deadline_us: 100 }),
        "it waits under its own ticket"
    );

    let (again, submit) = begin(&mut table, 22);
    assert_eq!(
        (
            again.entry,
            again.generation,
            submit.intended_us,
            submit.buffer.as_ptr()
        ),
        (started.entry, started.generation, 1, home),
        "it starts ahead of the later request, with its own buffer"
    );
    assert!(table.unstarted(again, submit).is_ok());
    let expired = done(table.take(first, 100));
    assert_eq!(stamps(&expired), (Outcome::Expired, 100, 100, None));
    table.release(expired).unwrap();
    assert_eq!(
        table.counters(),
        counters(1, 0, 0),
        "the entry is free with nothing published and nothing retired"
    );
    let (other, _) = begin(&mut table, 101);
    assert_eq!(other.entry, second.entry, "the later request starts");
    let mut lent = table.lend(102).unwrap();
    assert_eq!(lent.buffer().as_ptr(), home, "the buffer came home");
    table.unlend(lent).unwrap();
}

/// A request that ended while its start was out stays ended when the start returns: a take at the deadline and a cancel each keep their ending, the entry is free once the start is back, and a cancel's notice goes with it. Where the start returns while the taken terminal is still held, that terminal keeps the entry until its release.
#[test]
fn a_start_that_returns_behind_its_request_s_end_frees_the_entry() {
    let mut table = Table::new(1, LIMITS);
    let taken = get(&mut table, 3, 10, 10).unwrap();
    let (started, submit) = begin(&mut table, 15);
    let expired = done(table.take(taken, 20));
    table.release(expired).unwrap();
    assert_eq!(
        get(&mut table, 4, 21, 100),
        Err(Refusal::Busy),
        "the start is still out"
    );
    assert!(table.unstarted(started, submit).is_ok());
    assert!(table.next(22).is_none(), "an ended request waits no more");
    assert_eq!(table.counters(), counters(0, 1, 0));

    let held = get(&mut table, 7, 23, 5).unwrap();
    let (started, submit) = begin(&mut table, 24);
    let expired = done(table.take(held, 28));
    assert!(table.unstarted(started, submit).is_ok());
    assert_eq!(
        table.counters(),
        counters(1, 1, 0),
        "the taken terminal keeps the entry behind the start's return"
    );
    table.release(expired).unwrap();
    assert_eq!(table.counters(), counters(0, 1, 0));

    let cancelled = get(&mut table, 5, 30, 100).unwrap();
    let (started, submit) = begin(&mut table, 31);
    assert!(table.cancel(cancelled));
    assert!(table.unstarted(started, submit).is_ok());
    assert!(table.next(32).is_none(), "the notice went with the start");
    assert_eq!(table.counters(), counters(0, 1, 0));
    assert!(
        get(&mut table, 6, 33, 100).is_ok(),
        "the entry serves again"
    );
}

/// A start whose admission was reported is the driver's and does not go back: `unstarted` refuses it, hands the submit back whole and changes nothing, while its request is pending and behind the request's end alike. The put it names stays with the polling side, so its deadline ends it `Expired` with its admission, as a driven put, and no turn hands it out again.
#[test]
fn a_start_whose_admission_was_reported_does_not_go_back() {
    let mut table = Table::new(1, LIMITS);
    let (ticket, started, submit) = a_started_put(&mut table);
    table.admitted(started, 21);
    let submit = the_start_stays_out(&mut table, started, submit);
    assert!(!table.waiting(), "the put waits for no second start");
    let expired = done(table.take(ticket, 100));
    assert_eq!(
        stamps(&expired),
        (Outcome::Expired, 100, 100, Some(21)),
        "the admitted put ends as a driven one"
    );
    table.release(expired).unwrap();
    let submit = the_start_stays_out(&mut table, started, submit);
    let unknown = Terminal::of(submit, Outcome::Unknown, 101);
    assert_eq!(table.publish(started, unknown, 102), Ok(false));
    assert!(table.retired(started));
    assert_eq!(table.counters(), counters(0, 0, 0));
}

/// A put with the polling side, in a table of one entry: queued at 10 for the deadline 100 and started at 20. Its ticket, the key of its start and the start's submit.
fn a_started_put(table: &mut Table) -> (Ticket, Started, Submit) {
    let ticket = queue_put(table, 10, 90);
    let (started, submit) = begin(table, 20);
    (ticket, started, submit)
}

/// `unstarted` refuses the start of a table's one request and hands its submit back whole, and the table's one entry stays in use.
fn the_start_stays_out(table: &mut Table, started: Started, submit: Submit) -> Submit {
    let was = whole(&submit);
    let submit = (table.unstarted(started, submit))
        .expect_err("a start whose admission was reported is the driver's");
    assert_eq!(whole(&submit), was, "the submit comes back whole");
    assert_eq!(table.counters().entries_in_use, 1);
    submit
}

/// An admission reported behind a cancel is recorded, so the start does not go back: `unstarted` refuses it whole, the cancel's notice still stands for the polling side, and the entry serves no lend until its dropped publication and its retirement.
#[test]
fn a_start_admitted_behind_a_cancel_does_not_go_back() {
    let mut table = Table::new(1, LIMITS);
    let (ticket, started, submit) = a_started_put(&mut table);
    assert!(table.cancel(ticket));
    table.admitted(started, 21);
    let submit = the_start_stays_out(&mut table, started, submit);
    assert!(matches!(table.lend(22), Err(Refusal::Busy)));
    let notice = table.next(23);
    assert!(
        matches!(notice, Some(Work::Cancel { started: told }) if told == started),
        "the cancel's notice stands: {notice:?}"
    );
    let ending = Terminal::of(submit, Outcome::Cancelled, 24);
    assert_eq!(table.publish(started, ending, 24), Ok(false));
    assert!(table.retired(started));
    assert_eq!(table.counters(), counters(0, 1, 0));
}

/// An admission reported behind a take at the deadline is recorded, so the start does not go back: with the taken terminal released, `unstarted` refuses it whole, and the entry serves no lend until its dropped publication and its retirement.
#[test]
fn a_start_admitted_behind_a_take_at_the_deadline_does_not_go_back() {
    let mut table = Table::new(1, LIMITS);
    let (ticket, started, submit) = a_started_put(&mut table);
    let expired = done(table.take(ticket, 100));
    table.admitted(started, 101);
    table.release(expired).unwrap();
    let submit = the_start_stays_out(&mut table, started, submit);
    assert!(matches!(table.lend(102), Err(Refusal::Busy)));
    let unknown = Terminal::of(submit, Outcome::Unknown, 103);
    assert_eq!(table.publish(started, unknown, 103), Ok(false));
    assert!(table.retired(started));
    assert_eq!(table.counters(), counters(0, 1, 0));
}

/// An admission reported behind the stop is recorded, so the start does not go back: `unstarted` refuses it whole, the terminal the stop wrote stays as written, with no admission, and the entry stays in use behind that terminal's release until its dropped publication and its retirement.
#[test]
fn a_start_admitted_behind_the_stop_does_not_go_back() {
    let mut table = Table::new(1, LIMITS);
    let (ticket, started, submit) = a_started_put(&mut table);
    table.stop(50);
    table.admitted(started, 51);
    let submit = the_start_stays_out(&mut table, started, submit);
    let stopped = done(table.take(ticket, 52));
    assert_eq!(
        stamps(&stopped),
        (Outcome::Stopped, 50, 50, None),
        "the terminal the stop wrote stays as written"
    );
    table.release(stopped).unwrap();
    assert_eq!(
        table.counters().entries_in_use,
        1,
        "the entry waits for its publication and its retirement"
    );
    let unknown = Terminal::of(submit, Outcome::Unknown, 53);
    assert_eq!(table.publish(started, unknown, 53), Ok(false));
    assert!(table.retired(started));
    assert_eq!(table.counters(), counters(0, 0, 0));
}

/// A reported admission bars its start's return whatever ended the request ahead of the report and wherever that ending's terminal went: a get behind its cancel, a put behind a cancel of the unread terminal the stop wrote, and a put behind the release of the terminal a take at the deadline wrote. The report names the turn at 21, between the start at 20 and the stop at 50 or the take at 100, so the admission's own time decides nothing. Each start is refused whole, no take gets a terminal, and the entry settles only behind the dropped publication and the retirement, when nothing is owed.
#[test]
fn a_start_admitted_behind_its_request_s_discarded_ending_does_not_go_back() {
    type Ending = fn(&mut Table, Ticket);
    let endings: [(Request, Ending); 3] = [
        (Request::Get, |table, ticket| assert!(table.cancel(ticket))),
        (put(1, 1, 1), |table, ticket| {
            table.stop(50);
            assert!(table.cancel(ticket), "the stop's terminal is unread");
        }),
        (put(1, 1, 1), |table, ticket| {
            let expired = done(table.take(ticket, 100));
            table.release(expired).unwrap();
        }),
    ];
    for (at, (request, ending)) in endings.into_iter().enumerate() {
        let mut table = Table::new(1, LIMITS);
        let ticket = queue(&mut table, request, 10, 90);
        let (started, submit) = begin(&mut table, 20);
        ending(&mut table, ticket);
        table.admitted(started, 21);
        let submit = the_start_stays_out(&mut table, started, submit);
        assert!(matches!(table.take(ticket, 101), Taken::Gone), "{at}");
        let unknown = Terminal::of(submit, Outcome::Unknown, 102);
        assert_eq!(table.publish(started, unknown, 102), Ok(false), "{at}");
        assert_eq!(table.counters().entries_in_use, 1, "{at}");
        assert!(table.retired(started), "{at}");
        assert_eq!(table.counters(), counters(0, 0, 0), "{at}");
    }
}

/// An admission reported behind its start's return is ignored: the entry owes no terminal then. The put starts again as another start, under another dispatch number, and returns again, and it ends `NotStarted` at its deadline with no admission.
#[test]
fn an_admission_reported_behind_a_start_s_return_is_ignored() {
    let mut table = Table::new(1, LIMITS);
    let (ticket, started, submit) = a_started_put(&mut table);
    assert!(table.unstarted(started, submit).is_ok());
    assert!(
        !table.admitted(started, 21),
        "an admission behind the start's return names no start"
    );
    let (again, submit) = begin(&mut table, 22);
    assert_eq!(
        (again.entry, again.generation),
        (started.entry, started.generation),
        "the put starts again in its entry at its generation"
    );
    assert_ne!(
        again.dispatch, started.dispatch,
        "as another start, under another dispatch number"
    );
    assert!(
        table.unstarted(again, submit).is_ok(),
        "the ignored report bars no later return"
    );
    let unsent = done(table.take(ticket, 100));
    assert_eq!(stamps(&unsent), (Outcome::NotStarted, 100, 100, None));
    table.release(unsent).unwrap();
    assert_eq!(table.counters(), counters(0, 0, 0));
}

/// A returned start is held to its entry's own request and buffer. Two puts of one key, request and instants differ in their bytes alone, and each start returned under the other's key is refused: its buffer is not the one that entry's turn handed out. A submit that carries the entry's own buffer and differs in its key, its request or one of its three instants is refused as well, and so is one that carries a copy of the buffer. Each comes back whole and nothing changes; each start then returns under its own key, and its put starts again with its own bytes. The entry's own buffer cut one byte short is refused at the end, whether or not the cut kept its address.
#[test]
fn a_start_returned_as_another_request_s_is_refused() {
    let mut table = Table::new(2, LIMITS);
    let _tickets = [0xA, 0xB].map(|byte| {
        let mut lent = table.lend(10).unwrap();
        lent.buffer()[0] = byte;
        table
            .put(lent, KEY, put(1, 0, 1), 1, 100, 11)
            .unwrap()
            .unwrap()
    });
    let (a, of_a) = begin(&mut table, 20);
    let (b, of_b) = begin(&mut table, 20);
    assert_eq!((of_a.buffer[0], of_b.buffer[0]), (0xA, 0xB));
    let was = (whole(&of_a), whole(&of_b));

    let of_b =
        (table.unstarted(a, of_b)).expect_err("the second request's buffer under the first's key");
    let mut of_a =
        (table.unstarted(b, of_a)).expect_err("the first request's buffer under the second's key");
    assert_eq!(
        (whole(&of_a), whole(&of_b), of_a.buffer[0], of_b.buffer[0]),
        (was.0, was.1, 0xA, 0xB),
        "each comes back whole"
    );

    type Change = (&'static str, fn(&mut Submit));
    let changes: [Change; 5] = [
        ("key", |submit| submit.key = [9; 32]),
        ("request", |submit| submit.request = put(1, 1, 1)),
        ("intended_us", |submit| submit.intended_us += 1),
        ("attempted_us", |submit| submit.attempted_us += 1),
        ("deadline_us", |submit| submit.deadline_us += 1),
    ];
    for (field, change) in changes {
        let mut other = Submit {
            buffer: std::mem::take(&mut of_a.buffer),
            ..of_a
        };
        change(&mut other);
        let was = whole(&other);
        let other = (table.unstarted(a, other)).expect_err(field);
        assert_eq!(whole(&other), was, "{field}: it comes back whole");
        of_a.buffer = other.buffer;
    }
    let copy = Submit {
        buffer: of_a.buffer.clone(),
        ..of_a
    };
    assert!(
        table.unstarted(a, copy).is_err(),
        "a copy of the buffer is not the buffer"
    );
    assert!(!table.waiting(), "no refused return queued a request");
    assert_eq!(table.counters(), counters(2, 0, 0));

    assert!(table.unstarted(a, of_a).is_ok());
    assert!(table.unstarted(b, of_b).is_ok());
    let (again, submit) = begin(&mut table, 21);
    assert_eq!((again.entry, submit.buffer[0]), (b.entry, 0xB));
    let (again, submit) = begin(&mut table, 21);
    assert_eq!((again.entry, submit.buffer[0]), (a.entry, 0xA));
    let mut cut = submit.buffer.into_vec();
    cut.truncate(15);
    let short = Submit {
        buffer: cut.into_boxed_slice(),
        ..submit
    };
    assert!(
        table.unstarted(again, short).is_err(),
        "a buffer shorter than the one handed out"
    );
}

/// The debt alone refuses a start that is published, and a second publication; a start that is back is refused by its debt and by its cleared dispatch. In a table whose buffers hold no byte every buffer stands at one address, so a second return of a start, a return behind its publication and a second terminal carry a buffer the address does not tell from the entry's own: each is refused because the entry owes no start, or no terminal.
#[test]
fn the_debt_alone_refuses_a_second_return_and_a_second_publication() {
    let mut table = Table::new(1, EMPTY);
    let _ticket = get(&mut table, 1, 10, 100).unwrap();
    let (started, submit) = begin(&mut table, 20);
    let twin = Submit {
        buffer: Box::default(),
        ..submit
    };
    assert_eq!(
        place_of(&twin.buffer),
        place_of(&submit.buffer),
        "the premise: the twin's buffer stands at the place of the entry's own"
    );
    assert!(table.unstarted(started, submit).is_ok());
    let twin = (table.unstarted(started, twin)).expect_err("the start is back already");

    let (again, terminal) = start(&mut table, 21, Outcome::Complete);
    assert_eq!(
        (again.entry, again.generation),
        (started.entry, started.generation)
    );
    assert_eq!(table.publish(again, terminal, 22), Ok(true));
    let twin = (table.unstarted(again, twin)).expect_err("the start was answered");
    let second = Terminal::of(twin, Outcome::Complete, 23);
    assert!(
        table.publish(again, second, 23).is_err(),
        "the request's one terminal was published"
    );
    assert_eq!(table.counters(), counters(1, 0, 0));
}

/// A published terminal is held to the buffer its request was started with. With three requests with the polling side, a result published under another request's key is refused and handed back whole, also under the key of a cancelled request, where a publication is dropped: nothing is counted and no request gets a terminal. Each result then goes in under its own key, and each ticket reads its own.
#[test]
fn a_terminal_published_under_another_live_request_s_key_is_refused() {
    let mut table = Table::new(3, LIMITS);
    let first = get(&mut table, 1, 10, 100).unwrap();
    let second = get(&mut table, 2, 11, 100).unwrap();
    let cancelled = get(&mut table, 3, 12, 100).unwrap();
    let (a, of_a) = start(&mut table, 20, Outcome::Complete);
    let (b, of_b) = start(&mut table, 20, Outcome::Missing);
    let (c, of_c) = start(&mut table, 20, Outcome::Complete);
    assert!(table.cancel(cancelled));
    let before = table.counters();

    let of_b = (table.publish(a, of_b, 22))
        .expect_err("the second request's result under the first's key");
    let of_a = (table.publish(b, of_a, 22))
        .expect_err("the first request's result under the second's key");
    let of_a = (table.publish(c, of_a, 22))
        .expect_err("a live request's result under a cancelled one's key");
    assert_eq!(
        (of_a.intended_us, of_b.intended_us),
        (1, 2),
        "each comes back whole"
    );
    assert_eq!(
        table.counters(),
        before,
        "no refused publication was counted"
    );
    for ticket in [first, second] {
        assert!(
            matches!(table.take(ticket, 23), Taken::Pending { .. }),
            "no refused publication wrote a terminal"
        );
    }

    assert_eq!(table.publish(a, of_a, 24), Ok(true));
    assert_eq!(table.publish(b, of_b, 24), Ok(true));
    assert_eq!(table.publish(c, of_c, 24), Ok(false));
    for (ticket, own) in [
        (first, (Outcome::Complete, 1)),
        (second, (Outcome::Missing, 2)),
    ] {
        let read = done(table.take(ticket, 25));
        let terminal = read.terminal();
        assert_eq!((terminal.outcome, terminal.intended_us), own);
        table.release(read).unwrap();
    }
    assert_eq!(
        table.counters().late_results,
        1,
        "the cancelled request's own result is the one late result"
    );
}

/// A start that returns waits in its entry for the next terminal writer, also where it returns at or after its deadline. A get whose start is still out when a turn passes its deadline returns behind that turn, waits with no terminal, and ends `Expired` at the next turn of the open table. A put whose start returns behind the close draws no further start and ends `NotStarted` at the stop: the driver did not take it. A start that returns behind the stop leaves the stop's terminal as written, readable, and its entry in use until that terminal is taken and released.
#[test]
fn a_returned_start_ends_at_the_next_terminal_writer() {
    let mut table = Table::new(3, LIMITS);
    let returned = queue_put(&mut table, 10, 90);
    let overdue = get(&mut table, 2, 12, 20).unwrap();
    let stopped = get(&mut table, 3, 13, 100).unwrap();
    let (of_put, put_back) = begin(&mut table, 20);
    let (of_overdue, overdue_back) = begin(&mut table, 20);
    let (of_stopped, stopped_back) = begin(&mut table, 20);

    assert!(
        table.next(33).is_none(),
        "a turn past the get's deadline, with its start still out"
    );
    assert!(table.unstarted(of_overdue, overdue_back).is_ok());
    assert_eq!(
        table.pending(overdue.entry),
        Some((overdue.generation, 32)),
        "the returned get waits with no terminal past its deadline"
    );
    let expired = table.next(40);
    assert!(
        matches!(expired, Some(Work::Expired { entry }) if entry == overdue.entry),
        "the turn past the deadline ends the returned get: {expired:?}"
    );
    let expired = done(table.take(overdue, 41));
    assert_eq!(stamps(&expired), (Outcome::Expired, 40, 40, None));
    table.release(expired).unwrap();

    table.close();
    assert!(table.unstarted(of_put, put_back).is_ok());
    assert!(
        table.next(45).is_none(),
        "a start returned behind the close draws no further start"
    );
    table.stop(50);
    assert!(table.unstarted(of_stopped, stopped_back).is_ok());
    assert_eq!(
        table.counters(),
        counters(2, 0, 0),
        "each unread terminal keeps its entry"
    );
    let ended = done(table.take(stopped, 51));
    assert_eq!(
        stamps(&ended),
        (Outcome::Stopped, 50, 50, None),
        "the start that returned behind the stop kept the stop's terminal"
    );
    table.release(ended).unwrap();
    let unsent = done(table.take(returned, 52));
    assert_eq!(
        stamps(&unsent),
        (Outcome::NotStarted, 50, 50, None),
        "the returned put waited in its entry at the stop"
    );
    table.release(unsent).unwrap();
    assert_eq!(table.counters(), counters(0, 0, 0));
}

/// A report under the key of an earlier request of an entry reaches no later request of that entry. With A retired and B started in the same entry, A's admission stamps nothing of B, B's own result comes back refused under A's key, and A's retirement frees nothing: B's own expiry carries no admission, and its entry stays in use until B's own retirement.
#[test]
fn a_report_under_an_earlier_request_s_key_reaches_no_later_request() {
    let mut table = Table::new(1, LIMITS);
    let first = get(&mut table, 1, 10, 100).unwrap();
    let (a, terminal) = start(&mut table, 11, Outcome::Complete);
    assert_eq!(table.publish(a, terminal, 12), Ok(true));
    let read = done(table.take(first, 13));
    table.release(read).unwrap();
    assert!(table.retired(a));

    let second = get(&mut table, 2, 20, 30).unwrap();
    let (b, result) = start(&mut table, 21, Outcome::Complete);
    assert_eq!((b.entry, b.generation), (a.entry, a.generation + 1));
    table.admitted(a, 22);
    // The entry, its debt and the buffer are B's, as the publication under B's key below shows: A's key differs from B's by its generation and by its dispatch number, and either one refuses the report.
    let result = (table.publish(a, result, 23)).expect_err("B's result under A's key");
    assert!(
        matches!(table.take(second, 24), Taken::Pending { .. }),
        "the refused publication wrote no terminal"
    );
    assert_eq!(table.counters(), counters(1, 0, 0));
    let expired = done(table.take(second, 50));
    assert_eq!(
        stamps(&expired),
        (Outcome::Expired, 50, 50, None),
        "the earlier request's admission stamped nothing of this one"
    );
    table.release(expired).unwrap();
    assert_eq!(table.publish(b, result, 51), Ok(false));
    assert!(!table.retired(a), "the earlier request retires nothing");
    assert_eq!(
        table.counters(),
        counters(1, 0, 1),
        "the entry waits for its own request's retirement"
    );
    assert_eq!(get(&mut table, 3, 52, 100), Err(Refusal::Busy));
    assert!(table.retired(b));
    assert_eq!(table.counters(), counters(0, 1, 1));
}

/// A start that went back and starts again is another start of its request: it bears the request's entry and generation and another dispatch number. Each report under the key of a start that went back is refused with nothing changed: its admission stamps nothing, so the retry still goes back; its return and its terminal come back whole; its retirement frees nothing. A cancel carries the key of the start that is out, and under that key each report applies.
#[test]
fn a_report_for_an_earlier_dispatch_of_a_returned_start_does_not_apply_to_its_retry() {
    let mut table = Table::new(1, LIMITS);
    let ticket = get(&mut table, 1, 10, 100).unwrap();
    let (first, submit) = begin(&mut table, 11);
    table.unstarted(first, submit).expect("the start goes back");
    let (retry, submit) = begin(&mut table, 12);
    assert_eq!(
        (retry.entry, retry.generation),
        (first.entry, first.generation),
        "the retry is a start of the same request"
    );
    assert_ne!(
        retry.dispatch, first.dispatch,
        "each start bears a dispatch number of its own"
    );

    assert!(
        !table.admitted(first, 13),
        "an admission under the earlier dispatch"
    );
    let submit = (table.unstarted(first, submit)).expect_err("a return under the earlier dispatch");
    table
        .unstarted(retry, submit)
        .expect("no admission was stamped, so the retry goes back");
    let (last, submit) = begin(&mut table, 14);
    let terminal = Terminal::of(submit, Outcome::Complete, 15);
    let terminal =
        (table.publish(retry, terminal, 15)).expect_err("a terminal under an earlier dispatch");

    assert!(table.cancel(ticket));
    assert!(
        matches!(table.next(16), Some(Work::Cancel { started }) if started == last),
        "the cancel carries the key of the start that is out"
    );
    assert_eq!(table.publish(last, terminal, 17), Ok(false));
    assert!(
        !table.retired(retry),
        "a retirement under an earlier dispatch, where the entry owes one"
    );
    assert!(table.retired(last));
    assert_eq!(table.counters(), counters(0, 0, 1));
}

/// The ticket of entry 0 at generation 0, which no table built by `Table::new` issues.
const ZERO: Ticket = Ticket {
    entry: 0,
    generation: 0,
};

/// A take of the all-zero ticket at `now_us` reads `Gone`, a cancel of it reads false, and neither moves a counter.
fn the_zero_ticket_names_nothing(table: &mut Table, now_us: u64, phase: &str) {
    let before = table.counters();
    assert!(
        matches!(table.take(ZERO, now_us), Taken::Gone),
        "{phase}: a take of the all-zero ticket reads gone"
    );
    assert!(
        !table.cancel(ZERO),
        "{phase}: a cancel of the all-zero ticket reads false"
    );
    assert_eq!(table.counters(), before, "{phase}");
}

/// The all-zero ticket beside the first real ticket of `table`, whose entry 0 is lent first: in each phase of that request (lent, queued, driven, published, taken) and of a second one that ends at its deadline, the all-zero ticket names nothing, and the real ticket reads pending with its own deadline, then its own completion once, then gone.
fn the_zero_ticket_beside_the_first(mut table: Table) {
    let lent = table.lend(10).unwrap();
    the_zero_ticket_names_nothing(&mut table, 11, "lent");
    let real = table
        .put(lent, KEY, Request::Get, 1, 100, 12)
        .unwrap()
        .unwrap();
    assert_eq!(real.entry, 0);
    assert_ne!(real, ZERO, "no issued ticket is all zero");
    the_zero_ticket_names_nothing(&mut table, 13, "queued");
    let (started, terminal) = start(&mut table, 14, Outcome::Complete);
    the_zero_ticket_names_nothing(&mut table, 15, "driven");
    assert!(
        matches!(table.take(real, 16), Taken::Pending { deadline_us: 100 }),
        "the real request is pending with its own deadline"
    );
    assert_eq!(table.publish(started, terminal, 17), Ok(true));
    the_zero_ticket_names_nothing(&mut table, 18, "published");
    let own = done(table.take(real, 19));
    assert_eq!(
        (own.terminal().outcome, own.terminal().intended_us),
        (Outcome::Complete, 1),
        "the real ticket reads its own completion"
    );
    assert!(matches!(table.take(real, 20), Taken::Gone), "once");
    the_zero_ticket_names_nothing(&mut table, 21, "taken");
    table.release(own).unwrap();
    assert!(table.retired(started));

    let late = get(&mut table, 2, 30, 10).unwrap();
    assert_eq!(late.entry, 0);
    the_zero_ticket_names_nothing(&mut table, 45, "past the deadline");
    let expired = done(table.take(late, 46));
    assert_eq!(
        stamps(&expired),
        (Outcome::Expired, 46, 46, None),
        "the real ticket's own take wrote its expiry"
    );
    the_zero_ticket_names_nothing(&mut table, 47, "expired");
    assert!(matches!(table.take(late, 48), Taken::Gone));
}

/// GENERATIONS: a table of the plain constructor starts at generation 1, so the all-zero ticket names no request of it in any phase of its entry's requests.
#[test]
fn the_all_zero_ticket_names_no_request_of_a_new_table() {
    the_zero_ticket_beside_the_first(Table::new(1, LIMITS));
}

/// The negative control of the case above: a table started at generation 0 issues the all-zero ticket for its first request, and the case fails at that ticket.
#[test]
#[should_panic(expected = "no issued ticket is all zero")]
fn negative_control_a_table_started_at_zero_issues_the_all_zero_ticket() {
    the_zero_ticket_beside_the_first(Table::starting_at(1, LIMITS, 0));
}

/// A take at or after the deadline ends a put that still waits in its entry `NotStarted`, stamped with the take's time: no send call was offered a frame of it. A queued invalidate beside it ends `Expired` there, as a get does: the exception is a put's alone. Each terminal carries its request's own two instants.
#[test]
fn a_take_at_the_deadline_ends_a_queued_put_not_started() {
    let mut table = Table::new(2, LIMITS);
    let queued = queue_put(&mut table, 10, 90);
    let beside = queue(&mut table, INVALIDATE, 11, 89);
    assert!(matches!(
        table.take(queued, 99),
        Taken::Pending { deadline_us: 100 }
    ));
    let ended = done(table.take(queued, 100));
    assert_eq!(stamps(&ended), (Outcome::NotStarted, 100, 100, None));
    assert_eq!(instants(&ended), (1, 10));
    let expired = done(table.take(beside, 100));
    assert_eq!(stamps(&expired), (Outcome::Expired, 100, 100, None));
    assert_eq!(instants(&expired), (1, 11));
    assert!(table.next(101).is_none(), "neither ever starts");
    table.release(ended).unwrap();
    table.release(expired).unwrap();
    assert_eq!(table.counters(), counters(0, 0, 0));
}

/// A turn that finds a queued put at or after its deadline ends it `NotStarted`, stamped with the turn's time, and hands its entry on to wake.
#[test]
fn a_turn_at_the_deadline_ends_a_queued_put_not_started() {
    let mut table = Table::new(1, LIMITS);
    let queued = queue_put(&mut table, 10, 90);
    assert!(matches!(
        table.next(100),
        Some(Work::Expired { entry }) if entry == queued.entry
    ));
    let ended = done(table.take(queued, 105));
    assert_eq!(stamps(&ended), (Outcome::NotStarted, 100, 100, None));
    assert_eq!(instants(&ended), (1, 10), "the request's own instants");
}

/// A stop ends a queued put `NotStarted`, stamped with the stop's time, beside a queued get and a queued invalidate that it ends `Stopped`. Each terminal carries its request's own two instants.
#[test]
fn a_stop_ends_a_queued_put_not_started() {
    let mut table = Table::new(3, LIMITS);
    let queued = queue_put(&mut table, 10, 90);
    let beside = get(&mut table, 2, 11, 90).unwrap();
    let unsent = queue(&mut table, INVALIDATE, 12, 90);
    table.stop(50);
    let ended = done(table.take(queued, 51));
    assert_eq!(stamps(&ended), (Outcome::NotStarted, 50, 50, None));
    assert_eq!(instants(&ended), (1, 10));
    for (ticket, own) in [(beside, (2, 11)), (unsent, (1, 12))] {
        let stopped = done(table.take(ticket, 52));
        assert_eq!(stamps(&stopped), (Outcome::Stopped, 50, 50, None));
        assert_eq!(instants(&stopped), own);
    }
}

/// A take at or after the deadline ends a put the polling side holds `Expired`, as it ends every driven request: a frame of it may have been sent.
#[test]
fn a_take_at_the_deadline_ends_a_driven_put_expired() {
    let mut table = Table::new(1, LIMITS);
    let driven = queue_put(&mut table, 10, 90);
    let _held = begin(&mut table, 20);
    let ended = done(table.take(driven, 100));
    assert_eq!(stamps(&ended), (Outcome::Expired, 100, 100, None));
    assert_eq!(instants(&ended), (1, 10), "the request's own instants");
}

/// A stop ends a put the polling side holds `Stopped`, as it ends every driven request.
#[test]
fn a_stop_ends_a_driven_put_stopped() {
    let mut table = Table::new(1, LIMITS);
    let driven = queue_put(&mut table, 10, 90);
    let _held = begin(&mut table, 20);
    table.stop(50);
    let ended = done(table.take(driven, 51));
    assert_eq!(stamps(&ended), (Outcome::Stopped, 50, 50, None));
    assert_eq!(instants(&ended), (1, 10), "the request's own instants");
}

/// A put the polling side drained and reported no admission of is driven, whatever its absent admission stamp: a waiter at the deadline reads `Expired` at its own time with no polling turn, a stop that comes first writes `Stopped` at the stop's time, and a publication behind either rewrites neither and is counted late.
#[test]
fn a_drained_put_with_no_admission_report_ends_as_a_driven_one() {
    let mut table = Table::new(1, LIMITS);
    let waited = queue_put(&mut table, 10, 90);
    let (started, submit) = begin(&mut table, 20);
    let expired = done(table.take(waited, 100));
    assert_eq!(stamps(&expired), (Outcome::Expired, 100, 100, None));
    let late = Terminal::of(submit, Outcome::Published, 110);
    assert_eq!(table.publish(started, late, 111), Ok(false));
    assert_eq!(
        stamps(&expired),
        (Outcome::Expired, 100, 100, None),
        "the late publication rewrote nothing"
    );
    assert!(matches!(table.take(waited, 112), Taken::Gone));
    assert_eq!(table.counters(), counters(1, 0, 1));

    let mut table = Table::new(1, LIMITS);
    let stopped = queue_put(&mut table, 10, 90);
    let (started, submit) = begin(&mut table, 20);
    table.stop(60);
    let late = Terminal::of(submit, Outcome::Published, 70);
    assert_eq!(table.publish(started, late, 71), Ok(false));
    let read = done(table.take(stopped, 100));
    assert_eq!(
        stamps(&read),
        (Outcome::Stopped, 60, 60, None),
        "the stop's terminal stands at the deadline, behind the late publication"
    );
    assert_eq!(table.counters().late_results, 1);
}

/// A put whose terminal the polling side published first keeps it: neither a stop behind it nor a take at or after the deadline writes another, and the waiter reads the published stamps.
#[test]
fn a_put_published_first_keeps_its_terminal_past_the_stop_and_the_deadline() {
    let mut table = Table::new(1, LIMITS);
    let ticket = queue_put(&mut table, 10, 90);
    let (started, submit) = begin(&mut table, 20);
    let published = Terminal::of(submit, Outcome::Published, 30);
    assert_eq!(table.publish(started, published, 31), Ok(true));
    table.stop(60);
    let read = done(table.take(ticket, 100));
    assert_eq!(stamps(&read), (Outcome::Published, 30, 31, None));
    assert!(matches!(table.take(ticket, 101), Taken::Gone));
    assert_eq!(table.counters().late_results, 0);
}

/// Behind a close with no stop, a put ends at its deadline by its phase and never `Stopped`: the waiter of a queued one reads `NotStarted` and the waiter of a driven one `Expired`, each at its own time and with no polling turn.
#[test]
fn behind_a_close_with_no_stop_a_put_ends_at_its_deadline_by_its_phase() {
    let mut table = Table::new(2, LIMITS);
    let driven = queue_put(&mut table, 10, 90);
    let _held = begin(&mut table, 20);
    let queued = queue_put(&mut table, 21, 79);
    table.close();
    assert!(
        table.next(100).is_none(),
        "a closed table's turn writes no terminal"
    );
    let waited = done(table.take(queued, 100));
    assert_eq!(stamps(&waited), (Outcome::NotStarted, 100, 100, None));
    let expired = done(table.take(driven, 101));
    assert_eq!(stamps(&expired), (Outcome::Expired, 101, 101, None));
}

/// A discharge behind the stop ends what the polling side owes, on the word that this side is gone, and an entry leaves the count of entries in use behind what its request left and no sooner. Five entries stand at the stop: a get the polling side holds, which the stop ends `Stopped`; a get it holds that its caller cancelled; a get whose terminal it published and nobody read; one whose published terminal a take holds; and a loan. The stopped get's terminal is taken ahead of the discharge and held across it. The discharge takes the cancelled get's entry out of the count at once, and behind it the table refuses every report under a start's key. Each other entry leaves as its caller returns what it holds: the stopped get's with the terminal held across the discharge, though its buffer went with the polling side, the two published ones with theirs, and the lent one with its unlend. No call settles a second time the entry whose buffer went with the polling side: behind a second discharge, a cancel and a take of its ticket and a retirement under its start's key the count stays at zero, where a second settle would take it below.
#[test]
fn a_discharge_behind_the_stop_counts_an_entry_only_while_something_of_its_request_stands() {
    let mut table = Table::new(5, LIMITS);
    let [stopped, cancelled, unread, taken] =
        [1, 2, 3, 4].map(|mark| get(&mut table, mark, 10, 90).unwrap());
    let loan = table.lend(11).unwrap();
    let (held, held_submit) = begin(&mut table, 20);
    let (dropped, dropped_submit) = begin(&mut table, 20);
    let (first, answer) = start(&mut table, 20, Outcome::Complete);
    let (second, other) = start(&mut table, 20, Outcome::Complete);
    assert!(table.cancel(cancelled));
    assert_eq!(table.publish(first, answer, 30), Ok(true));
    assert_eq!(table.publish(second, other, 30), Ok(true));
    let read = done(table.take(taken, 31));
    assert_eq!(table.counters(), counters(5, 0, 0));

    table.stop(50);
    assert_eq!(
        table.counters(),
        counters(5, 0, 0),
        "the stop frees no entry the polling side owes for"
    );
    let ended = done(table.take(stopped, 51));
    assert_eq!(stamps(&ended), (Outcome::Stopped, 50, 50, None));
    table.discharge();
    assert_eq!(
        table.counters(),
        counters(4, 0, 0),
        "the cancelled get left nothing but the polling side's debt"
    );
    assert!(!table.admitted(held, 60));
    let late = Terminal::of(held_submit, Outcome::Complete, 60);
    assert!(table.publish(held, late, 61).is_err());
    assert!(table.unstarted(dropped, dropped_submit).is_err());
    assert!(!table.retired(first));
    assert!(!table.retired(second));
    assert_eq!(
        table.counters(),
        counters(4, 0, 0),
        "a report behind the discharge changes nothing, is not counted late, and the terminal held across it holds its entry"
    );
    table.release(ended).unwrap();
    assert_eq!(
        table.counters().entries_in_use,
        3,
        "the entry whose buffer went with the polling side leaves with its terminal"
    );
    let complete = done(table.take(unread, 63));
    assert_eq!(complete.terminal().outcome, Outcome::Complete);
    table.release(complete).unwrap();
    assert_eq!(table.counters().entries_in_use, 2);
    table.release(read).unwrap();
    assert_eq!(table.counters().entries_in_use, 1);
    table.unlend(loan).unwrap();
    assert_eq!(table.counters(), counters(0, 0, 0));
    table.discharge();
    assert!(!table.cancel(stopped) && !table.retired(held));
    assert!(matches!(table.take(stopped, 64), Taken::Gone));
    assert_eq!(
        table.counters(),
        counters(0, 0, 0),
        "no call settles the bufferless entry a second time"
    );
    assert_eq!(table.lend(65).unwrap_err(), Refusal::Stopped);
}

/// A discharge drops each cancel that no turn took, with the request it named, and only an entry whose buffer is home is free behind it. On an open table of two entries the polling side holds two gets that their callers cancelled: it answered the first, whose retirement is still owed, and it holds the second's buffer, with its terminal owed. Behind the discharge the table counts neither entry, holds no work for a turn and hands out no cancel. The first entry, whose buffer is home, takes the next request at the next generation. The second, whose buffer went with the polling side, takes none, so a further get is refused `Busy` with one of the two entries in use.
#[test]
fn a_discharge_drops_each_cancel_no_turn_took_and_frees_only_an_entry_whose_buffer_is_home() {
    let mut table = Table::new(2, LIMITS);
    let [answered, held] = [1, 2].map(|mark| get(&mut table, mark, 10, 90).unwrap());
    let (started, answer) = start(&mut table, 20, Outcome::Complete);
    let _gone = begin(&mut table, 20);
    assert!(table.cancel(answered) && table.cancel(held));
    assert_eq!(
        table.publish(started, answer, 30),
        Ok(false),
        "the cancel came ahead of the answer"
    );
    assert!(table.waiting(), "two cancels wait for a turn");
    assert_eq!(table.counters(), counters(2, 0, 1));
    table.discharge();
    assert_eq!(table.counters(), counters(0, 0, 1));
    assert!(!table.waiting(), "the cancels went with the polling side");
    assert!(table.next(40).is_none());
    let next = get(&mut table, 3, 41, 90).unwrap();
    let after = Ticket {
        entry: answered.entry,
        generation: answered.generation + 1,
    };
    assert_eq!(
        next, after,
        "the entry whose buffer is home takes the next request"
    );
    assert_eq!(
        get(&mut table, 4, 42, 90),
        Err(Refusal::Busy),
        "the entry whose buffer went with the polling side takes none"
    );
    assert_eq!(table.counters(), counters(1, 1, 1));
}
