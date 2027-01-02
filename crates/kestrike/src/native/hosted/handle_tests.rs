//! The public handle over a table with no engine: the cases turn the polling side by hand, so each answer is the case's own.
//!
//! A loan and a completion return their entry once, in their drop; a put is held against the bytes written on its loan, and a write fills the loan's room and no more; a wait blocks to its request's deadline; a completion reads the driver's terminal as given, each value through its own accessor, absence never as zero; the counters join the table's with the engine's last report, which stays the last finished turn's, and read the port's link as the last look wrote it; a read of the endpoints' rows copies the last report's rows whole, in endpoint order, or none, and neither the report nor the read allocates; the table stands while a handle, a loan or a taken completion holds it; and a ticket is valid with the runtime that issued it alone.

use std::sync::Arc;

use super::handle::{
    Completion, Counters, Handle, Lent, PeerRow, PortRead, Recoveries, Refusal, Shell, Submitted,
    Taken, Ticket, micros,
};
use super::lock::Report;
use super::runtime::StartError;
use crate::failover::identity::Exhid;
use crate::native::bringup;
use crate::native::{Link, PortCounts};
use crate::net::driver::table::{Started, Table, Work};
use crate::net::driver::{self, Limits, Object, Outcome, Request, Submit, Terminal};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration, Tenure};
use crate::net::{
    ActiveSession, AdmissionRefusals, FetchReport, SessionObserved, SessionState, Status,
};
use crate::storage::CacheVersion;

const LIMITS: Limits = Limits {
    metadata_cap: 4,
    body_cap: 12,
};

const KEY: [u8; 32] = [7; 32];

/// A deadline no case reaches: one minute, in microseconds.
const FAR_US: u64 = 60_000_000;

fn shell(entries: u32) -> Arc<Shell> {
    Shell::new(Table::new(entries, LIMITS), 1)
}

/// A get whose deadline no case reaches.
fn get(handle: &Handle) -> Ticket {
    let submitted = handle.get(KEY, 0, handle.now_us() + FAR_US);
    submitted.expect("the table takes the get").ticket
}

/// One polling turn with no engine: every request the table starts is answered by `answer`, which gets the request and the turn's time, and retires in the same turn. Returns the requests the turn started.
fn turn(shell: &Shell, mut answer: impl FnMut(Submit, u64) -> Terminal) -> Vec<Request> {
    let (mut work, mut reports, mut started) = (Vec::new(), Vec::new(), Vec::new());
    let (now_us, _) = shell.lock.drain(&mut work);
    for next in work {
        let Work::Start {
            started: key,
            submit,
        } = next
        else {
            continue;
        };
        started.push(submit.request);
        reports.push(Report::Admitted {
            started: key,
            admitted_us: now_us,
        });
        let terminal = answer(submit, now_us);
        reports.push(Report::Ended {
            started: key,
            terminal,
        });
        reports.push(Report::Retired { started: key });
    }
    let refused = shell.lock.publish(&mut reports);
    assert_eq!(refused, 0, "the table takes each report of a turn");
    started
}

/// A turn that answers every started request `outcome`, with no status, endpoint or object.
fn answer(shell: &Shell, outcome: Outcome) -> Vec<Request> {
    turn(shell, |submit, now_us| {
        Terminal::of(submit, outcome, now_us)
    })
}

fn done(taken: Taken) -> Completion {
    match taken {
        Taken::Done(completion) => completion,
        other => panic!("the request has its completion: {other:?}"),
    }
}

/// A loan of `handle` with `bytes` written.
fn written(handle: &Handle, bytes: &[u8]) -> Lent {
    let mut lent = handle.lend().expect("the table lends an entry");
    assert!(lent.write(bytes), "the bytes fit the buffer");
    lent
}

/// A put of `lent` at version 1 with a deadline no case reaches.
fn put(
    lent: Lent,
    handle: &Handle,
    metadata_len: u32,
    body_len: u32,
) -> Result<Submitted, Refusal> {
    let deadline_us = handle.now_us() + FAR_US;
    lent.put(KEY, 1, metadata_len, body_len, 1_000, 0, deadline_us)
        .map_err(|refused| refused.cause)
}

#[test]
fn a_handle_is_shared_between_threads_and_its_loans_and_completions_move_between_them() {
    fn shared<T: Send + Sync + Clone>() {}
    fn moved<T: Send>() {}
    shared::<Handle>();
    moved::<Lent>();
    moved::<Completion>();
    moved::<Taken>();
    assert_eq!(format!("{:?}", shell(1).handle()), "Handle { .. }");
}

#[test]
fn a_dropped_loan_returns_its_entry() {
    let handle = shell(1).handle();
    let lent = handle.lend().expect("the one entry is free");
    assert_eq!(handle.lend().unwrap_err().cause, Refusal::Busy);
    drop(lent);
    assert_eq!(handle.counters().entries_in_use, 0);
    assert!(
        handle.lend().is_ok(),
        "the dropped loan's entry is lent again"
    );
}

#[test]
fn a_dropped_completion_returns_its_entry_once_its_request_retired() {
    let shell = shell(1);
    let handle = shell.handle();
    let ticket = get(&handle);
    assert_eq!(answer(&shell, Outcome::Missing), [Request::Get]);
    let completion = done(handle.take(ticket));
    assert_eq!(completion.outcome(), Outcome::Missing);
    assert_eq!(
        handle.lend().unwrap_err().cause,
        Refusal::Busy,
        "a completion that is held holds its entry"
    );
    drop(completion);
    assert_eq!(handle.counters().entries_in_use, 0);
    assert!(
        handle.lend().is_ok(),
        "the dropped completion's entry is lent again"
    );
}

#[test]
fn a_put_past_the_bytes_written_on_its_loan_is_refused_whatever_an_earlier_loan_wrote() {
    let shell = shell(1);
    let handle = shell.handle();
    drop(written(&handle, b"abc"));
    let lent = written(&handle, b"xy");
    assert_eq!(lent.written(), 2, "the count starts at zero on every loan");
    assert_eq!(put(lent, &handle, 0, 3), Err(Refusal::Invalid));
    assert_eq!(
        answer(&shell, Outcome::Published),
        [],
        "the refused put queued no work"
    );
    assert_eq!(handle.counters().entries_in_use, 0);
    assert!(
        handle.lend().is_ok(),
        "the refused put's entry is lent again"
    );
}

#[test]
fn a_put_inside_the_cap_and_above_the_written_count_is_refused_on_a_fresh_loan() {
    let shell = shell(1);
    let handle = shell.handle();
    let lent = written(&handle, b"m");
    const { assert!(LIMITS.body_cap >= 2) };
    assert_eq!(put(lent, &handle, 1, 1), Err(Refusal::Invalid));
    let unwritten = handle
        .lend()
        .expect("the refused put's entry is lent again");
    assert_eq!(put(unwritten, &handle, 0, 1), Err(Refusal::Invalid));
    let lengths = handle
        .lend()
        .expect("the refused put's entry is lent again");
    assert_eq!(
        put(lengths, &handle, u32::MAX, u32::MAX),
        Err(Refusal::Invalid),
        "lengths whose sum passes every count"
    );
    assert_eq!(answer(&shell, Outcome::Published), []);
}

/// A put whose body length and time to live trade places is refused. On a one-entry table a loan with 13 bytes written, one of metadata and twelve of body, meant to live seven milliseconds, is put with the last two numbers in each other's place: the lengths then sum to eight, below the count, and the put is refused `Invalid`, starts no request and returns its entry. A fresh loan with the same bytes, put with the numbers in their order, is admitted and carries all thirteen.
#[test]
fn a_put_whose_body_length_and_time_to_live_trade_places_is_refused() {
    let shell = shell(1);
    let handle = shell.handle();
    let object = *b"m-twelve-body";
    let deadline_us = handle.now_us() + FAR_US;
    let traded = written(&handle, &object).put(KEY, 1, 1, 7, 12, 0, deadline_us);
    assert_eq!(traded.unwrap_err().cause, Refusal::Invalid);
    assert_eq!(
        answer(&shell, Outcome::Published),
        [],
        "the next turn starts no request"
    );
    assert_eq!(handle.counters().entries_in_use, 0);
    let meant = written(&handle, &object).put(KEY, 1, 1, 12, 7, 0, deadline_us);
    let submitted = meant.expect("the lengths in their order sum to the bytes written");
    let mut carried = Vec::new();
    let started = turn(&shell, |submit, now_us| {
        carried.extend_from_slice(&submit.buffer[..13]);
        Terminal::of(submit, Outcome::Published, now_us)
    });
    let put = Request::Put {
        version: CacheVersion(1),
        metadata_len: 1,
        body_len: 12,
        ttl_ms: 7,
    };
    assert_eq!(started, [put]);
    assert_eq!(carried, object);
    let completion = done(handle.wait(submitted.ticket));
    assert_eq!(completion.outcome(), Outcome::Published);
}

/// A put publishes the bytes written on its loan, all of them: with five bytes written in two calls, declared lengths that sum to four are refused `Invalid` and queue no work, and a fresh loan with the same five bytes, put with lengths that sum to five, is admitted and its start carries all five.
#[test]
fn a_put_below_the_written_count_is_refused_and_one_of_the_whole_count_carries_the_bytes_written() {
    let shell = shell(1);
    let handle = shell.handle();
    let five = |handle: &Handle| {
        let mut lent = written(handle, b"mb");
        assert!(lent.write(b"ody"), "a second write follows the first");
        assert!(!lent.write(&[0; 12]), "bytes past the room are not written");
        assert_eq!(lent.written(), 5);
        lent
    };
    assert_eq!(put(five(&handle), &handle, 1, 3), Err(Refusal::Invalid));
    assert_eq!(
        answer(&shell, Outcome::Published),
        [],
        "the refused put queued no work"
    );
    assert_eq!(handle.counters().entries_in_use, 0);
    let submitted = put(five(&handle), &handle, 1, 4).expect("lengths that sum to the count");
    let mut carried = Vec::new();
    let started = turn(&shell, |submit, now_us| {
        carried.extend_from_slice(&submit.buffer[..5]);
        Terminal::of(submit, Outcome::Published, now_us)
    });
    let put = Request::Put {
        version: CacheVersion(1),
        metadata_len: 1,
        body_len: 4,
        ttl_ms: 1_000,
    };
    assert_eq!(started, [put]);
    assert_eq!(carried, b"mbody");
    let completion = done(handle.wait(submitted.ticket));
    assert_eq!(completion.outcome(), Outcome::Published);
    assert_eq!(completion.attempted_us(), submitted.attempted_us);
}

/// Each byte limit bounds its own component, and spare room of one pays for none of the other. On a one-entry table a put one byte above its metadata limit and a put one byte above its body limit are each refused `Invalid`, start no request and give the entry back; each loan wrote exactly the bytes its put declares, so the limit is the one cause. A put with both lengths at their limits passes.
#[test]
fn a_put_one_byte_above_either_limit_is_refused_and_one_at_both_limits_is_admitted() {
    let shell = shell(1);
    let handle = shell.handle();
    let whole = [0xA5; (LIMITS.metadata_cap + LIMITS.body_cap) as usize];
    for (metadata_len, body_len) in [(LIMITS.metadata_cap + 1, 0), (0, LIMITS.body_cap + 1)] {
        const { assert!(LIMITS.metadata_cap >= 1 && LIMITS.body_cap >= 1) };
        let declared = (metadata_len + body_len) as usize;
        let lent = written(&handle, &whole[..declared]);
        assert_eq!(
            lent.written(),
            declared,
            "the loan wrote what the put declares"
        );
        assert_eq!(
            put(lent, &handle, metadata_len, body_len),
            Err(Refusal::Invalid),
            "lengths of ({metadata_len}, {body_len}) over as many bytes written"
        );
        assert_eq!(
            answer(&shell, Outcome::Published),
            [],
            "a refused put starts no request"
        );
    }
    let lent = written(&handle, &whole);
    let at_both = put(lent, &handle, LIMITS.metadata_cap, LIMITS.body_cap);
    assert!(at_both.is_ok(), "both lengths at their limits pass");
    assert_eq!(answer(&shell, Outcome::Published).len(), 1);
}

/// A loan's room is both caps of the table: a write that exactly fills what is left is taken, one byte more is not, and a put of both caps, the whole of what the loan wrote, is admitted and carries each byte.
#[test]
fn a_write_that_exactly_fills_the_room_is_taken_and_one_byte_more_is_not() {
    let shell = shell(1);
    let handle = shell.handle();
    let room = (LIMITS.metadata_cap + LIMITS.body_cap) as usize;
    let mut lent = written(&handle, &[1; 3]);
    assert!(
        lent.write(&vec![2; room - 3]),
        "a write that exactly fills the room left is taken"
    );
    assert_eq!(lent.written(), room);
    assert!(!lent.write(&[3]), "a full buffer takes no further byte");
    assert_eq!(lent.written(), room);
    let submitted = put(lent, &handle, LIMITS.metadata_cap, LIMITS.body_cap);
    let submitted = submitted.expect("a put of both caps, all written, is admitted");
    let mut carried = Vec::new();
    turn(&shell, |submit, now_us| {
        carried.extend_from_slice(&submit.buffer);
        Terminal::of(submit, Outcome::Published, now_us)
    });
    let mut filled = vec![1; 3];
    filled.resize(room, 2);
    assert_eq!(carried, filled);
    let completion = done(handle.take(submitted.ticket));
    assert_eq!(completion.outcome(), Outcome::Published);
}

/// A wait blocks for its request: with no polling turn, a wait on a get that has no terminal returns at the get's deadline with the expiry it wrote there, stamped by its own clock read, and never `Pending`. The wait runs on a thread of its own under the case's time bound: one that its deadline does not bring back is woken by a cancel, so that its thread ends and the case fails and does not hang.
#[test]
fn a_wait_on_a_request_with_no_terminal_blocks_to_its_deadline_and_reads_its_expiry() {
    let handle = shell(1).handle();
    let (ticket, deadline_us) = loop {
        let deadline_us = handle.now_us() + 20_000;
        match handle.get(KEY, 0, deadline_us) {
            Ok(submitted) => break (submitted.ticket, deadline_us),
            Err(refused) => assert_eq!(refused.cause, Refusal::Invalid),
        }
    };
    let (waited, waits) = std::sync::mpsc::channel();
    let waiter = {
        let handle = handle.clone();
        std::thread::spawn(move || waited.send(handle.wait(ticket)))
    };
    let Ok(taken) = waits.recv_timeout(std::time::Duration::from_secs(20)) else {
        assert!(handle.cancel(ticket), "the request stands unread");
        panic!("a wait returned by its request's deadline with no polling turn");
    };
    waiter.join().unwrap().expect("the case reads the wait");
    let expired = done(taken);
    assert_eq!(expired.outcome(), Outcome::Expired);
    assert!(
        deadline_us <= expired.decided_us() && expired.decided_us() == expired.end_us(),
        "the wait wrote the expiry with its own clock read at or after the deadline"
    );
    assert!(expired.end_us() <= handle.now_us());
    assert!(
        matches!(handle.wait(ticket), Taken::Gone),
        "it is read once"
    );
}

#[test]
fn a_put_through_a_loan_held_across_a_stop_is_refused_stopped_whatever_it_declares() {
    let shell = shell(2);
    let handle = shell.handle();
    let (whole, short) = (written(&handle, b"abc"), written(&handle, b"a"));
    shell.lock.close();
    shell.lock.stop();
    assert_eq!(put(whole, &handle, 1, 2), Err(Refusal::Stopped));
    assert_eq!(put(short, &handle, 1, 2), Err(Refusal::Stopped));
    assert_eq!(handle.lend().unwrap_err().cause, Refusal::Stopped);
    assert_eq!(handle.counters().entries_in_use, 0);
}

#[test]
fn a_refusal_is_numbered_as_the_contract_numbers_it_and_changes_nothing_but_the_busy_count() {
    assert_eq!(
        [
            Refusal::Busy as u8,
            Refusal::Invalid as u8,
            Refusal::Stopped as u8
        ],
        [1, 2, 3]
    );
    let handle = shell(1).handle();
    let now_us = handle.now_us();
    assert_eq!(
        handle.get(KEY, 0, now_us).unwrap_err().cause,
        Refusal::Invalid
    );
    let backwards = handle.invalidate(KEY, 2, 1, 0, now_us + FAR_US);
    assert_eq!(backwards.unwrap_err().cause, Refusal::Invalid);
    assert_eq!(handle.counters().entries_in_use, 0);
    let ticket = get(&handle);
    let refused = handle.get(KEY, 0, handle.now_us() + FAR_US).unwrap_err();
    assert_eq!(refused.cause, Refusal::Busy);
    assert!(refused.attempted_us >= now_us);
    let counters = handle.counters();
    assert_eq!((counters.entries_in_use, counters.busy), (1, 1));
    assert!(matches!(handle.take(ticket), Taken::Pending));
}

#[test]
fn a_completion_reads_a_present_status_and_endpoint_as_given_and_absence_never_as_zero() {
    let shell = shell(2);
    let handle = shell.handle();
    let (decided, local) = (get(&handle), get(&handle));
    let mut first = true;
    turn(&shell, |submit, now_us| {
        let mut terminal = Terminal::of(submit, Outcome::Failed, now_us);
        if std::mem::take(&mut first) {
            (terminal.status, terminal.endpoint) = (Some(Status::Contended), Some(0));
        }
        terminal
    });
    let completion = done(handle.take(decided));
    assert_eq!(completion.status(), Some(Status::Contended as u16));
    assert_eq!(completion.status(), Some(3));
    assert_eq!(
        completion.endpoint(),
        Some(0),
        "endpoint 0 is present, not absent"
    );
    let completion = done(handle.take(local));
    assert_eq!(
        (
            completion.status(),
            completion.endpoint(),
            completion.allocation()
        ),
        (None, None, None),
        "what the driver did not observe is absent"
    );
    assert_eq!(
        completion.admitted_us(),
        None,
        "a terminal that names no admission reads none, not its deciding turn's time"
    );
    assert_eq!((completion.metadata_len(), completion.body_len()), (0, 0));
    assert!(completion.bytes().is_empty());
}

/// The runtime's clock once it reads later than `than_us`.
fn later(handle: &Handle, than_us: u64) -> u64 {
    loop {
        let now_us = handle.now_us();
        if now_us > than_us {
            return now_us;
        }
        std::hint::spin_loop();
    }
}

/// A complete get's completion reads its object and each of its instants through that value's own accessor. The polling side publishes two complete gets whose terminals name five instants that all differ: one with an object of one metadata byte and three body bytes at allocation 7, and one with an object of no byte, from which the driver took no fragment, whose allocation is absent and never zero.
#[test]
fn a_complete_get_reads_its_object_and_each_instant_through_its_own_accessor() {
    let shell = shell(2);
    let handle = shell.handle();
    let deadline_us = handle.now_us() + FAR_US;
    let whole = handle.get(KEY, 5, deadline_us);
    let whole = whole.expect("the table takes the get");
    let empty = handle.get(KEY, 6, deadline_us);
    let empty = empty.expect("the table takes the get");
    later(&handle, whole.attempted_us.max(empty.attempted_us));
    let (mut work, mut reports) = (Vec::new(), Vec::new());
    let (turn_us, _) = shell.lock.drain(&mut work);
    let decided_us = later(&handle, turn_us);
    for next in work {
        let Work::Start {
            started,
            mut submit,
        } = next
        else {
            panic!("the turn starts both gets");
        };
        let object = if submit.intended_us == 5 {
            submit.buffer[..4].copy_from_slice(b"mbod");
            Object {
                metadata_len: 1,
                body_len: 3,
                allocation: Some(7),
            }
        } else {
            Object {
                metadata_len: 0,
                body_len: 0,
                allocation: None,
            }
        };
        let mut terminal = Terminal::of(submit, Outcome::Complete, decided_us);
        (terminal.object, terminal.admitted_us) = (Some(object), Some(turn_us));
        reports.extend([
            Report::Ended { started, terminal },
            Report::Retired { started },
        ]);
    }
    later(&handle, decided_us);
    assert_eq!(shell.lock.publish(&mut reports), 0);

    let completion = done(handle.take(whole.ticket));
    assert_eq!(completion.outcome(), Outcome::Complete);
    assert_eq!(completion.bytes(), b"mbod", "metadata then body");
    assert_eq!((completion.metadata_len(), completion.body_len()), (1, 3));
    assert_eq!(completion.allocation(), Some(7));
    assert_eq!(completion.intended_us(), 5);
    assert_eq!(completion.attempted_us(), whole.attempted_us);
    assert_eq!(completion.admitted_us(), Some(turn_us));
    assert_eq!(completion.decided_us(), decided_us);
    let end_us = completion.end_us();
    assert!(
        whole.attempted_us < turn_us && turn_us < decided_us && decided_us < end_us,
        "the instants differ, so each accessor reads its own"
    );
    assert!(end_us <= handle.now_us() && end_us < deadline_us);

    let completion = done(handle.take(empty.ticket));
    assert_eq!(completion.outcome(), Outcome::Complete);
    assert_eq!(
        completion.allocation(),
        None,
        "an allocation the driver did not observe is absent, not zero"
    );
    assert_eq!((completion.metadata_len(), completion.body_len()), (0, 0));
    assert!(completion.bytes().is_empty());
    assert_eq!(completion.intended_us(), 6);
}

#[test]
fn a_completion_s_instants_stand_in_order_and_none_is_the_deadline() {
    let shell = shell(1);
    let handle = shell.handle();
    let deadline_us = handle.now_us() + FAR_US;
    let submitted = handle
        .get(KEY, 5, deadline_us)
        .expect("the table takes the get");
    // The driver's terminal carries the time of the turn that admitted its request.
    turn(&shell, |submit, now_us| {
        let mut terminal = Terminal::of(submit, Outcome::Missing, now_us);
        terminal.admitted_us = Some(now_us);
        terminal
    });
    let completion = done(handle.wait(submitted.ticket));
    let admitted_us = completion
        .admitted_us()
        .expect("the terminal names its admission");
    assert_eq!(completion.intended_us(), 5);
    assert_eq!(completion.attempted_us(), submitted.attempted_us);
    assert!(submitted.attempted_us <= admitted_us);
    assert!(admitted_us <= completion.decided_us());
    assert!(completion.decided_us() <= completion.end_us());
    assert!(completion.end_us() < deadline_us);
}

#[test]
fn the_counters_join_the_table_s_with_the_engine_s_last_report() {
    let shell = shell(1);
    let handle = shell.handle();
    let counters = handle.counters();
    assert_eq!(
        (counters.fetch, counters.refusals),
        (None, None),
        "no turn has finished"
    );
    assert_eq!(counters.poll_turns, 0, "no turn has reported");
    let refusals = AdmissionRefusals {
        request_pressure: 4,
        ..AdmissionRefusals::default()
    };
    let engine = driver::Counters {
        fetch: FetchReport::default(),
        refusals,
        entries_in_use: 0,
        late_results: 2,
        failed_polls: 0,
        last_failure: None,
        strangers: 0,
        received: 0,
        stale: 0,
    };
    shell.report(engine, None, 0);
    assert_eq!(shell.refused_reports(), 0);
    late_result(&shell, &handle);
    let counters = handle.counters();
    assert_eq!(counters.fetch, Some(FetchReport::default()));
    assert_eq!(counters.refusals, Some(refusals));
    assert_eq!(counters.poll_turns, 1, "the one report's one turn");
    assert_eq!(
        counters.late_results, 3,
        "the driver's two and the table's one"
    );
    // The entries in use are a count, published at the width the contract gives every count.
    let in_use: u64 = counters.entries_in_use;
    assert_eq!(in_use, 0);
}

/// The table's own late result: the result of a get published behind its cancel, which is dropped and counted.
fn late_result(shell: &Shell, handle: &Handle) {
    let ticket = get(handle);
    let (mut work, mut reports) = (Vec::new(), Vec::new());
    let (now_us, _) = shell.lock.drain(&mut work);
    let Some(Work::Start { started, submit }) = work.pop() else {
        panic!("the turn starts the get");
    };
    assert!(handle.cancel(ticket));
    let terminal = Terminal::of(submit, Outcome::Complete, now_us);
    reports.extend([
        Report::Ended { started, terminal },
        Report::Retired { started },
    ]);
    assert_eq!(
        shell.lock.publish(&mut reports),
        0,
        "a result behind a cancel is dropped and counted late, not refused"
    );
}

/// The late count saturates: with one late result of the table's beside a driver's report at the largest count, the sum of the two reads the largest count. A plain sum would pass it there, and a counter read neither panics nor wraps.
#[test]
fn the_late_count_saturates_where_the_table_s_and_the_driver_s_sum_would_pass_the_largest_count() {
    let shell = shell(1);
    let handle = shell.handle();
    late_result(&shell, &handle);
    let largest = driver::Counters {
        fetch: FetchReport::default(),
        refusals: AdmissionRefusals::default(),
        entries_in_use: 0,
        late_results: u64::MAX,
        failed_polls: 0,
        last_failure: None,
        strangers: 0,
        received: 0,
        stale: 0,
    };
    shell.report(largest, None, 0);
    assert_eq!(
        handle.counters().late_results,
        u64::MAX,
        "the table's one and the driver's largest count"
    );
}

/// The other entry's buffer of a table of two that `shell` keeps alive, shown by a loan of it at both caps of the table, which is returned.
fn the_other_entry_s_buffer_stands(shell: &Shell) {
    let mut lent = shell.lock.lend().expect("the other entry is free");
    assert_eq!(
        lent.buffer().len(),
        (LIMITS.metadata_cap + LIMITS.body_cap) as usize
    );
    shell.lock.unlend(lent).unwrap();
}

/// The table's end today, with a taken completion kept: behind the runtime's reference and every handle, the completion alone keeps the table with its other entry's buffer, and the table goes with the completion's drop.
#[test]
fn a_taken_completion_kept_behind_the_last_handle_keeps_the_table() {
    let shell = shell(2);
    let handle = shell.handle();
    let ticket = get(&handle);
    assert_eq!(answer(&shell, Outcome::Missing), [Request::Get]);
    let completion = done(handle.take(ticket));
    let table = Arc::downgrade(&shell);
    drop((shell, handle));
    let kept = table.upgrade().expect("the completion keeps the table");
    the_other_entry_s_buffer_stands(&kept);
    drop(kept);
    assert_eq!(completion.outcome(), Outcome::Missing);
    drop(completion);
    assert!(
        table.upgrade().is_none(),
        "the table goes with the last value that held it"
    );
}

/// The table's end today, with a loan kept: behind the runtime's reference and every handle, the loan alone keeps the table with its other entry's buffer, and the table goes with the loan's drop.
#[test]
fn a_loan_kept_behind_the_last_handle_keeps_the_table() {
    let shell = shell(2);
    let handle = shell.handle();
    let lent = written(&handle, b"kept");
    let table = Arc::downgrade(&shell);
    drop((shell, handle));
    let kept = table.upgrade().expect("the loan keeps the table");
    the_other_entry_s_buffer_stands(&kept);
    drop(kept);
    assert_eq!(lent.written(), 4);
    drop(lent);
    assert!(
        table.upgrade().is_none(),
        "the table goes with the last value that held it"
    );
}

/// The control of the two cases above: with no loan and no completion kept, the table stands while one handle is left, behind the runtime's reference and a request that ran its whole course, and the last handle's drop frees it.
#[test]
fn with_no_value_kept_the_last_handle_s_drop_frees_the_table() {
    let shell = shell(2);
    let (handle, last) = (shell.handle(), shell.handle());
    let ticket = get(&handle);
    assert_eq!(answer(&shell, Outcome::Missing), [Request::Get]);
    drop(done(handle.take(ticket)));
    drop(written(&handle, b"gone"));
    let table = Arc::downgrade(&shell);
    drop((shell, handle));
    let kept = table.upgrade().expect("one handle is left");
    the_other_entry_s_buffer_stands(&kept);
    drop(kept);
    drop(last);
    assert!(
        table.upgrade().is_none(),
        "the last handle's drop frees the table"
    );
}

/// A result that no one read stays takeable by the one handle that is left, behind the runtime's reference and the handle that submitted it.
#[test]
fn the_last_handle_still_takes_an_unread_result() {
    let shell = shell(1);
    let (handle, last) = (shell.handle(), shell.handle());
    let ticket = get(&handle);
    assert_eq!(answer(&shell, Outcome::Missing), [Request::Get]);
    let table = Arc::downgrade(&shell);
    drop((shell, handle));
    let completion = done(last.take(ticket));
    assert_eq!(completion.outcome(), Outcome::Missing);
    assert!(matches!(last.take(ticket), Taken::Gone), "it is read once");
    drop((completion, last));
    assert!(table.upgrade().is_none());
}

/// The counters' two instants today: the engine's report is the last finished turn's and stays the same between two reads with no turn between them, while the table's two gauges are read at the call. On a table of one entry a loan and a refused second loan move `entries_in_use` and `busy` to one each, and the engine's report in the second read equals the first read's; another finished turn's report then replaces it. The strangers are the report's too: zero with no turn finished, then the count of the last finished turn, which a later turn's count replaces. A snapshot that drops the count reads zero behind a report of seven, and one that adds the reports up reads nineteen behind the second. The count of turns is the report's too: the same in two reads with no turn between them, and one more behind the next report.
#[test]
fn a_last_finished_turn_snapshot_stays_the_same_until_another_turn_finishes() {
    let shell = shell(1);
    let handle = shell.handle();
    assert_eq!(handle.counters().strangers, 0, "no turn has finished");
    let finished = |pressure: u64| driver::Counters {
        fetch: FetchReport::default(),
        refusals: AdmissionRefusals {
            request_pressure: pressure,
            ..AdmissionRefusals::default()
        },
        entries_in_use: 0,
        late_results: 5,
        failed_polls: 0,
        last_failure: None,
        strangers: pressure + 3,
        received: pressure + 20,
        stale: pressure + 40,
    };
    shell.report(finished(4), None, 0);
    let first = handle.counters();
    assert_eq!((first.entries_in_use, first.busy), (0, 0));
    assert_eq!(first.refusals, Some(finished(4).refusals));
    assert_eq!(first.strangers, 7);
    assert_eq!((first.received, first.stale), (24, 44));
    assert_eq!(first.poll_turns, 1);
    let lent = handle.lend().expect("the one entry is free");
    assert_eq!(handle.lend().unwrap_err().cause, Refusal::Busy);
    let second = handle.counters();
    assert_eq!((second.entries_in_use, second.busy), (1, 1));
    assert_eq!(
        (
            second.fetch,
            second.refusals,
            second.late_results,
            second.strangers
        ),
        (
            first.fetch,
            first.refusals,
            first.late_results,
            first.strangers
        ),
        "no turn finished between the two reads"
    );
    assert_eq!(
        second.poll_turns, 1,
        "no turn finished between the two reads"
    );
    shell.report(finished(9), None, 0);
    let third = handle.counters();
    assert_eq!(third.refusals, Some(finished(9).refusals));
    assert_eq!(third.strangers, 12, "the last turn's count, no sum");
    assert_eq!((third.received, third.stale), (29, 49));
    assert_eq!(
        third.poll_turns, 2,
        "the second report's turn beside the first"
    );
    assert_eq!((third.entries_in_use, third.busy), (1, 1));
    drop(lent);
}

/// One endpoint's row whose every value follows from `seed`: the slot, the fault, the count of activating READYs and the active session's nonce, shard and tenure each differ from the same value of a row of another seed, and the admission differs between an odd seed and an even one. A row copied into another's place, and a row that lost a value, shows by one of them.
fn row(seed: u8) -> PeerRow {
    let number = u32::from(seed);
    let active = ActiveSession {
        owner_nonce: [seed; 16],
        shard: Shard::new(number + 1).expect("premise: a shard number"),
        tenure: Tenure {
            generation: ShardGeneration::new(u64::from(seed) + 2).expect("premise: a generation"),
            epoch: ActivatedEpoch::new(2 * number).expect("premise: an activated epoch"),
            host: Exhid::new([seed + 1; 16]).expect("premise: a host identifier"),
        },
    };
    PeerRow {
        slot: number,
        admitted: seed.is_multiple_of(2),
        fault: Shard::new(number + 3),
        session: SessionObserved {
            state: SessionState::Active,
            activations: u64::from(seed) + 4,
            active: Some(active),
        },
        other_version: None,
    }
}

/// A finished turn's counters with nothing counted.
pub(super) fn quiet() -> driver::Counters {
    driver::Counters {
        fetch: FetchReport::default(),
        refusals: AdmissionRefusals::default(),
        entries_in_use: 0,
        late_results: 0,
        failed_polls: 0,
        last_failure: None,
        strangers: 0,
        received: 0,
        stale: 0,
    }
}

/// A shell of one entry made for three endpoints: storage alone, with no runtime and no driver behind it. The cases hand it the rows a polling side would.
fn three_endpoints() -> Arc<Shell> {
    Shell::new(Table::new(1, LIMITS), 3)
}

/// A read of the rows copies the last report's rows, in endpoint order, into a slice that holds them all, and nothing into a shorter one. Ahead of the first report the call returns 0 and leaves the slice as it stood. Behind a report of three rows a slice of three holds them in order, a slice of four holds them with its fourth row as it stood, and a slice of two and one of no row are left as they stood while the call still returns 3. A second report replaces every row. No read leaves a note for the polling thread.
///
/// The case rejects a copy of a prefix into a short slice, a write in another order, rows appended to an earlier report's, a read that answers the room of the storage in place of the rows a report wrote, and a read that leaves the note a call of the counters leaves, which would ask the polling thread a read of the port.
#[test]
fn a_read_of_the_rows_copies_the_last_report_s_rows_in_endpoint_order_or_none() {
    let shell = three_endpoints();
    let handle = shell.handle();
    let stood = row(90);
    let mut read = [stood; 4];
    assert_eq!(handle.peers(&mut read), 0, "no turn has finished");
    assert_eq!(read, [stood; 4]);
    shell.report(quiet(), Some(&mut [row(1), row(2), row(3)].into_iter()), 0);
    assert_eq!(handle.peers(&mut read[..3]), 3);
    assert_eq!(read, [row(1), row(2), row(3), stood]);
    let mut longer = [stood; 4];
    assert_eq!(handle.peers(&mut longer), 3);
    assert_eq!(longer, [row(1), row(2), row(3), stood]);
    let mut short = [stood; 2];
    assert_eq!(
        handle.peers(&mut short),
        3,
        "the count, also where no row is written"
    );
    assert_eq!(short, [stood; 2]);
    assert_eq!(handle.peers(&mut []), 3);
    shell.report(quiet(), Some(&mut [row(4), row(5), row(6)].into_iter()), 0);
    assert_eq!(handle.peers(&mut read[..3]), 3);
    assert_eq!(read, [row(4), row(5), row(6), stood]);
    assert!(!shell.take_note(), "a read of the rows left a note");
}

/// Neither a turn's report nor a read of the rows allocates: the rows stand in the storage the shell was made with. The case counts this thread's allocations around two reports and a read, behind one allocation of its own that shows the counter counts. The reports hand the shell one row more than it was made for, which a write that grew the storage would take with an allocation; the read then finds the three rows the storage holds.
///
/// The case rejects a report that collects its rows into a fresh vector, one that grows the storage, and a read that returns owned rows.
#[test]
fn a_report_and_a_read_of_the_rows_allocate_nothing() {
    let shell = three_endpoints();
    let handle = shell.handle();
    let rows = [row(1), row(2), row(3), row(4)];
    let mut read = [row(90); 3];
    let counted = crate::instrument::allocations();
    drop(std::hint::black_box(Vec::<u8>::with_capacity(1)));
    assert_eq!(
        crate::instrument::allocations(),
        counted + 1,
        "the counter counts this thread's allocations"
    );
    let before = crate::instrument::allocations();
    shell.report(quiet(), Some(&mut rows.into_iter()), 0);
    shell.report(quiet(), Some(&mut rows.into_iter()), 0);
    let count = handle.peers(&mut read);
    assert_eq!(
        crate::instrument::allocations(),
        before,
        "two reports and a read allocated"
    );
    assert_eq!((count, read), (3, [row(1), row(2), row(3)]));
}

/// A report with no rows keeps the rows the shell holds and takes the report's counters: behind a report of three rows beside seven strangers, a report of no rows beside twelve strangers reads the three rows and twelve strangers.
///
/// The case rejects a report with no rows that clears the rows, and one that keeps the earlier report's counters beside its rows.
#[test]
fn a_report_with_no_rows_keeps_the_rows_it_holds_and_takes_the_counters() {
    let shell = three_endpoints();
    let handle = shell.handle();
    let beside = |strangers| driver::Counters {
        strangers,
        ..quiet()
    };
    let rows = [row(1), row(2), row(3)];
    shell.report(beside(7), Some(&mut rows.into_iter()), 0);
    shell.report(beside(12), None, 0);
    let mut read = [row(90); 3];
    assert_eq!((handle.peers(&mut read), read), (3, rows));
    assert_eq!(handle.counters().strangers, 12);
}

/// Each of the four members behind the port's seven is absent until the write that carries it, and no other write carries it. A shell no turn has reported to reads all four absent. The count of refused reports takes none of them: behind it all four are absent still, and behind both writes it leaves all four as they stand. A turn's report carries the driver's two, its count of failed polls and its last failure, and leaves the port's two absent, as they stay over a transport with no port. A look's write carries the port's two and leaves the driver's two as the report wrote them. A look's write of the two alone leaves the seven as the read before wrote them, each count and the instant. A last failure numbered zero reads `Some(Some(0))`, the reading of a refused prepare whose number is zero, and neither absent nor `Some(None)`.
#[test]
fn each_of_the_four_behind_the_port_s_seven_is_absent_until_the_write_that_carries_it() {
    let shell = shell(1);
    let handle = shell.handle();
    let four = || {
        let counters = handle.counters();
        (
            (counters.failed_polls, counters.last_failure),
            (counters.port_resets, counters.port_recoveries),
        )
    };
    let seven = || {
        let counters = handle.counters();
        [
            counters.bw_in_allowance_exceeded,
            counters.bw_out_allowance_exceeded,
            counters.pps_allowance_exceeded,
            counters.conntrack_allowance_exceeded,
            counters.linklocal_allowance_exceeded,
            counters.rx_missed,
            counters.port_read_us,
        ]
    };
    assert_eq!(four(), ((None, None), (None, None)), "no turn has finished");
    shell.refused(2);
    assert_eq!(
        shell.refused_reports(),
        2,
        "the premise: the count was written"
    );
    assert_eq!(four(), ((None, None), (None, None)), "a refused report");
    let finished = driver::Counters {
        fetch: FetchReport::default(),
        refusals: AdmissionRefusals::default(),
        entries_in_use: 0,
        late_results: 0,
        failed_polls: 3,
        last_failure: Some(Some(libc::ESTALE)),
        strangers: 0,
        received: 0,
        stale: 0,
    };
    shell.report(finished, None, 0);
    let failed = (Some(3), Some(Some(libc::ESTALE)));
    assert_eq!(four(), (failed, (None, None)), "a turn's report");
    let read = PortRead {
        counts: PortCounts {
            allowances: [Some(11), Some(22), Some(33), Some(44), Some(55)],
            rx_missed: Some(66),
        },
        read_us: Some(77),
    };
    let none = Recoveries {
        begun: 0,
        left_up: 0,
    };
    shell.port(Some(read), none, Link::Up);
    let written = [11, 22, 33, 44, 55, 66, 77].map(Some);
    assert_eq!(
        (four(), seven()),
        ((failed, (Some(0), Some(0))), written),
        "a look's write of a read"
    );
    let recoveries = Recoveries {
        begun: 2,
        left_up: 1,
    };
    shell.port(None, recoveries, Link::Lost);
    let both = (failed, (Some(2), Some(1)));
    assert_eq!(four(), both, "a look's write of the two alone");
    assert_eq!(seven(), written, "which leaves the seven as the read wrote");
    assert_eq!(handle.counters().link, Link::Lost, "and carries its link");
    shell.refused(1);
    assert_eq!(four(), both, "a refused report behind both writes");
    let zero = driver::Counters {
        failed_polls: 4,
        last_failure: Some(Some(0)),
        ..finished
    };
    shell.report(zero, None, 0);
    assert_eq!(
        four(),
        ((Some(4), Some(Some(0))), (Some(2), Some(1))),
        "a failure numbered zero"
    );
}

/// The snapshot reads the link a look wrote until another look writes. From the runtime's start until a look writes, it reads the link up beside the port's two counts absent, also behind a turn's report, which carries no link: that window ends at the first look's write over a port, and a transport with no port has no look, so its snapshot reads so for good. Behind the write of a look that found one recovery begun, none that left the link up and the link down, the snapshot reads `Down` beside those counts, and it reads the same behind the reports of two later turns and a refused report between them; likewise `Lost`.
///
/// The case rejects a write that reads the link up whatever the look found; a snapshot that reads `Lost` as `Down`, or either from the two counts of recoveries, which are the same in both rows; a link written by the turn's report that follows the look, which reads up behind the look's write; and a turn's report that sets the link back.
#[test]
fn the_link_a_look_wrote_reads_down_or_lost_through_later_turns() {
    for left in [Link::Down, Link::Lost] {
        let shell = shell(1);
        let handle = shell.handle();
        let read = || {
            let counters = handle.counters();
            (
                counters.port_resets,
                counters.port_recoveries,
                counters.link,
            )
        };
        assert_eq!(read(), (None, None, Link::Up), "no look has written");
        shell.report(quiet(), None, 0);
        assert_eq!(read(), (None, None, Link::Up), "a turn's report");
        let failed = Recoveries {
            begun: 1,
            left_up: 0,
        };
        shell.port(None, failed, left);
        assert_eq!(read(), (Some(1), Some(0), left), "the look's write");
        shell.report(quiet(), None, 0);
        shell.refused(1);
        shell.report(quiet(), None, 0);
        assert_eq!(read(), (Some(1), Some(0), left), "behind two later turns");
    }
}

/// Two runtimes' shells, each with one get at entry 0: the first shell's entry was used once before, so its ticket names generation 2, and the second shell's names generation 1, a table's first.
fn two_runtimes() -> ([Arc<Shell>; 2], [Ticket; 2]) {
    let (reused, fresh) = (shell(1), shell(1));
    let handle = reused.handle();
    assert!(
        handle.cancel(get(&handle)),
        "the entry's first request is cancelled unstarted"
    );
    let tickets = [get(&handle), get(&fresh.handle())];
    assert_eq!(
        tickets.map(|ticket| (ticket.entry, ticket.generation)),
        [(0, 2), (0, 1)]
    );
    ([reused, fresh], tickets)
}

#[test]
fn a_runtime_s_own_ticket_takes_its_own_completion() {
    let ([reused, fresh], [own, other]) = two_runtimes();
    answer(&reused, Outcome::Missing);
    answer(&fresh, Outcome::Complete);
    assert_eq!(done(reused.handle().take(own)).outcome(), Outcome::Missing);
    assert_eq!(
        done(fresh.handle().take(other)).outcome(),
        Outcome::Complete
    );
}

#[test]
fn a_ticket_of_another_runtime_at_another_generation_reads_gone_and_cancels_nothing() {
    let ([reused, fresh], [of_reused, of_fresh]) = two_runtimes();
    answer(&fresh, Outcome::Complete);
    let handle = fresh.handle();
    assert!(matches!(handle.take(of_reused), Taken::Gone));
    assert!(matches!(handle.wait(of_reused), Taken::Gone));
    assert!(!handle.cancel(of_reused));
    assert_eq!(done(handle.take(of_fresh)).outcome(), Outcome::Complete);
    assert!(!reused.handle().cancel(of_fresh));
}

/// The limit a ticket's two numbers leave: no mark of the runtime that issued it. Two tables' first tickets are one pair, so the first runtime's ticket, given to another runtime, is handed that runtime's own request: a take reads that request's completion and leaves its rightful ticket reading `Gone`, and a cancel ends it unread. A change that adds a mark turns this case.
#[test]
fn a_ticket_of_another_runtime_at_the_same_entry_and_generation_names_that_runtime_s_own_request() {
    let (first, second, third) = (shell(1), shell(1), shell(1));
    let (of_first, of_second) = (get(&first.handle()), get(&second.handle()));
    let of_third = get(&third.handle());
    assert_eq!(
        [of_second, of_third],
        [of_first; 2],
        "every table issues entry 0 at generation 1"
    );
    answer(&second, Outcome::Complete);
    let read = done(second.handle().take(of_first));
    assert_eq!(
        read.outcome(),
        Outcome::Complete,
        "the second runtime's own request"
    );
    assert!(
        matches!(second.handle().take(of_second), Taken::Gone),
        "the request's rightful ticket finds its completion taken"
    );
    assert!(
        third.handle().cancel(of_first),
        "the carried ticket cancels the third runtime's own request"
    );
    assert!(
        matches!(third.handle().wait(of_third), Taken::Gone),
        "the cancelled request ends unread"
    );
    assert!(matches!(first.handle().take(of_first), Taken::Pending));
}

#[test]
fn the_all_zero_ticket_names_no_request_of_a_runtime() {
    let shell = shell(1);
    let handle = shell.handle();
    let zero = Ticket {
        entry: 0,
        generation: 0,
    };
    let own = get(&handle);
    assert_ne!(own, zero, "a table's first ticket names generation 1");
    assert!(matches!(handle.take(zero), Taken::Gone));
    assert!(matches!(handle.wait(zero), Taken::Gone));
    assert!(!handle.cancel(zero));
    answer(&shell, Outcome::Missing);
    assert!(matches!(handle.take(zero), Taken::Gone));
    assert_eq!(done(handle.take(own)).outcome(), Outcome::Missing);
}

/// A put that still waits in its entry ends `NotStarted`, by a take at its deadline, by the turn that finds it there and by the stop; a get that waits in its entry ends as the stop's. The two puts of the deadline are queued inside a window of 50 milliseconds. Where the thread stalls past that window the table refuses a put whose deadline the clock has reached, and the setup is made again on a fresh table: a refusal with the clock still ahead of the deadline fails the case.
#[test]
fn a_put_that_still_waits_in_its_entry_ends_not_started_at_its_deadline_and_at_the_stop() {
    let queue = |handle: &Handle, deadline_us| {
        let lent = written(handle, b"abc");
        lent.put(KEY, 1, 1, 2, 1_000, 0, deadline_us)
    };
    let mut tries = 0..100;
    let (shell, handle, soon_us, taken, turned) = loop {
        tries
            .next()
            .expect("one try in a hundred stays inside its window");
        let shell = shell(3);
        let handle = shell.handle();
        let soon_us = handle.now_us() + 50_000;
        match (queue(&handle, soon_us), queue(&handle, soon_us)) {
            (Ok(taken), Ok(turned)) => break (shell, handle, soon_us, taken.ticket, turned.ticket),
            refused => assert!(
                handle.now_us() >= soon_us,
                "a put ahead of its deadline was refused: {refused:?}"
            ),
        }
    };
    let put_at = |lent: Lent, deadline_us| {
        let submitted = lent.put(KEY, 1, 1, 2, 1_000, 0, deadline_us);
        submitted.expect("the table takes the put").ticket
    };
    while handle.now_us() < soon_us {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(
        done(handle.take(taken)).outcome(),
        Outcome::NotStarted,
        "a take at the deadline"
    );
    assert_eq!(
        answer(&shell, Outcome::Published),
        [],
        "the turn starts none"
    );
    assert_eq!(
        done(handle.take(turned)).outcome(),
        Outcome::NotStarted,
        "a turn at the deadline"
    );
    let stopped = written(&handle, b"abc");
    let (stopped, read) = (put_at(stopped, handle.now_us() + FAR_US), get(&handle));
    shell.lock.close();
    shell.lock.stop();
    assert_eq!(done(handle.take(stopped)).outcome(), Outcome::NotStarted);
    assert_eq!(
        done(handle.take(read)).outcome(),
        Outcome::Stopped,
        "a get that waits in its entry ends as the stop's"
    );
}

/// A put of three written bytes with `wait_us` to its deadline, drained by one turn of the polling side: its ticket, its start's key, the request the turn holds for it, and the turn's time, which stands at or behind the put's attempt.
fn driven_put(shell: &Arc<Shell>, wait_us: u64) -> (Ticket, Started, Submit, u64) {
    let handle = shell.handle();
    let lent = written(&handle, b"abc");
    let deadline_us = handle.now_us() + wait_us;
    let submitted = lent.put(KEY, 1, 1, 2, 1_000, 0, deadline_us);
    let ticket = submitted.expect("the table takes the put").ticket;
    let mut work = Vec::new();
    let (turn_us, _closed) = shell.lock.drain(&mut work);
    let Some(Work::Start { started, submit }) = work.pop() else {
        panic!("the turn starts the put");
    };
    (ticket, started, submit, turn_us)
}

/// The admission's report through the lock, in its three orders against the ending of a put the polling side holds. Published first, the stamp stands in the terminal a waiter writes, at the deadline and at the proven stop. With the waiter first, the terminal holds no stamp, the report that comes behind it changes nothing, and the ending stays the conservative one of a put a turn started: `Expired` or `Stopped`, not `NotStarted`. With the polling side's own terminal first, the completion reads that terminal's stamp, and the report behind it is counted as refused.
#[test]
fn an_admission_is_carried_by_the_ending_it_was_published_ahead_of() {
    // The count of the reports the table refused of one admission's publication. Each admission is reported at the time of the turn that started its put, as the polling side reports it: a time the table's check of a call's time against the request's attempt holds, where a fixed one stands before the attempt once the shell's clock has run past it.
    let admit = |scene: &Shell, started, admitted_us| {
        let mut reports = vec![Report::Admitted {
            started,
            admitted_us,
        }];
        scene.lock.publish(&mut reports)
    };
    // The waiter's read: a take, repeated to the put's deadline where the put is still pending.
    let ended = |scene: &Arc<Shell>, ticket| loop {
        match scene.handle().take(ticket) {
            Taken::Pending => std::thread::sleep(std::time::Duration::from_millis(1)),
            taken => break done(taken),
        }
    };
    let stop = |scene: &Shell| {
        scene.lock.close();
        scene.lock.stop();
    };
    type Ending = (&'static str, u64, fn(&Shell), Outcome);
    let waiters: [Ending; 2] = [
        ("the deadline", 2_000, |_| {}, Outcome::Expired),
        ("the proven stop", FAR_US, stop, Outcome::Stopped),
    ];
    for (waiter, wait_us, end, outcome) in waiters {
        // The publication first.
        let scene = shell(1);
        let (ticket, started, _held, turn_us) = driven_put(&scene, wait_us);
        assert_eq!(admit(&scene, started, turn_us), 0, "{waiter}");
        end(&scene);
        let completion = ended(&scene, ticket);
        assert_eq!(completion.outcome(), outcome, "{waiter}");
        assert_eq!(completion.admitted_us(), Some(turn_us), "{waiter}");
        // The waiter first.
        let scene = shell(1);
        let (ticket, started, _held, turn_us) = driven_put(&scene, wait_us);
        end(&scene);
        let completion = ended(&scene, ticket);
        assert_eq!(
            admit(&scene, started, turn_us),
            0,
            "{waiter}: the entry still owes its terminal"
        );
        assert_eq!(completion.outcome(), outcome, "{waiter}");
        assert_eq!(completion.admitted_us(), None, "{waiter}");
    }
    // The terminal first: the polling side's own answer carries its own stamp, and a report behind it is refused, since the entry owes no terminal, and changes nothing.
    let scene = shell(1);
    let (ticket, started, submit, turn_us) = driven_put(&scene, FAR_US);
    let mut terminal = Terminal::of(submit, Outcome::Published, scene.lock.now_us());
    terminal.admitted_us = Some(turn_us);
    let mut reports = vec![Report::Ended { started, terminal }];
    assert_eq!(scene.lock.publish(&mut reports), 0);
    assert_eq!(admit(&scene, started, turn_us + 1), 1);
    let completion = ended(&scene, ticket);
    assert_eq!(completion.outcome(), Outcome::Published);
    assert_eq!(completion.admitted_us(), Some(turn_us));
}

/// A shell contained twice tells one notice, which names the stages noted ahead of the first containment. The second containment ends no request and tells nothing, so the first notice stands whole until a start or a stop reads it.
///
/// The case rejects a second containment that tells a notice of its own in the first one's place: the first took the list, so such a notice names no stage.
#[test]
fn a_second_containment_leaves_the_first_notice_standing_with_its_stages() {
    let shell = shell(1);
    let completed = [bringup::Stage::Arena, bringup::Stage::Environment];
    completed.iter().for_each(|stage| shell.acquired(*stage));
    shell.contain();
    shell.contain();
    let held = completed.to_vec();
    let told = Some(Err(StartError::Contained { held }));
    assert_eq!(shell.tell.told(), told);
}

/// One made turn of `us` microseconds on `shell`: its report, which counts it, and behind it its return, which folds its length from two readings `us` apart.
fn timed_turn(shell: &Shell, us: u64) {
    reported(shell);
    shell.turned(1_000, 1_000 + us);
}

/// A report of a turn that changed no counter and no row.
fn reported(shell: &Shell) {
    shell.report(quiet(), None, 0);
}

/// ONE SNAPSHOT STATES THE COUNT AND THE LONGEST TURN FOR ONE RANGE, over made turns. A snapshot opens a span at its own count; turns of 3, 9 and 4 microseconds are counted and return, and a plain snapshot states three turns more and a longest turn of 9. A second opening snapshot states that span's 9 and opens another; turns of 5 and 2 follow, and a snapshot states 5. A runtime that kept the longest turn of its life states 9 there, one that kept its last turn states 4 and then 2, and one whose plain snapshot emptied the maximum states no turn at the second of two snapshots that the case takes at one place.
///
/// The longest turn reads absent, and never zero, where no snapshot has opened a span, where no turn has been counted in the span, and where the last counted turn has not returned: its report counts it, and its length is no part of the maximum until its return. A turn that the opening snapshot counts and that returns behind it belongs to the range ahead of the span, whatever its length. A turn of no whole microsecond is a turn, and reads `Some(0)`.
#[test]
fn a_snapshot_states_the_longest_turn_of_the_turns_counted_since_the_span_opened() {
    let shell = shell(1);
    let handle = shell.handle();
    let read = || {
        let counters = handle.counters();
        (counters.poll_turns, counters.poll_longest_us)
    };
    timed_turn(&shell, 50);
    assert_eq!(
        read(),
        (1, None),
        "no span is open, and a life's turn is no reading"
    );
    // The opening snapshot counts a turn that has reported and not returned: that turn stands ahead of the span.
    reported(&shell);
    let opening = handle.counters_opening();
    assert_eq!((opening.poll_turns, opening.poll_longest_us), (2, None));
    shell.turned(1_000, 1_700);
    assert_eq!(read(), (2, None), "no turn is counted in the span");
    for us in [3, 9] {
        timed_turn(&shell, us);
    }
    reported(&shell);
    assert_eq!(read(), (5, None), "the last counted turn has not returned");
    shell.turned(1_000, 1_004);
    assert_eq!(read(), (5, Some(9)));
    assert_eq!(read(), (5, Some(9)), "a snapshot empties nothing");
    let opening = handle.clone().counters_opening();
    assert_eq!((opening.poll_turns, opening.poll_longest_us), (5, Some(9)));
    for us in [5, 2] {
        timed_turn(&shell, us);
    }
    assert_eq!(read(), (7, Some(5)));
    let _ = handle.counters_opening();
    timed_turn(&shell, 0);
    assert_eq!(read(), (8, Some(0)), "a turn of no whole microsecond");
}

/// The count of turns and the longest turn that a snapshot states.
fn stated(counters: &Counters) -> (u64, Option<u64>) {
    (counters.poll_turns, counters.poll_longest_us)
}

/// A CLOSING SNAPSHOT ENDS ITS SPAN, over made turns. A span opens; turns of 3 and 9 microseconds are counted and return, and a third turn is counted and has not returned. A closing snapshot states three turns more than the opening one and no longest turn. That turn returns with 20, and a turn of 90 is counted and returns. A second closing snapshot states the first one's count and 20: the turn that the first one counted last is in the maximum, and the turn behind it is in neither the count nor the maximum. A call that ended nothing states one turn more and 90 there, and one that stopped the fold at the call itself loses the 20 and states 9.
///
/// A plain snapshot behind the ended span states the runtime's own count and the longest of every turn counted above the opening snapshot's count, the turn of 90 above the span's end among them. An opening snapshot states the same and opens the next span, whose only turn of 5 a plain and a closing snapshot then state as 5.
#[test]
fn a_closing_snapshot_ends_its_span_at_its_own_count_and_counts_no_later_turn() {
    let shell = shell(1);
    let handle = shell.handle();
    timed_turn(&shell, 50);
    assert_eq!(stated(&handle.counters_opening()), (1, None));
    for us in [3, 9] {
        timed_turn(&shell, us);
    }
    reported(&shell);
    assert_eq!(
        stated(&handle.counters_closing()),
        (4, None),
        "the last counted turn has not returned"
    );
    shell.turned(1_000, 1_020);
    assert_eq!(stated(&handle.counters()), (4, Some(20)));
    timed_turn(&shell, 90);
    assert_eq!(stated(&handle.counters_closing()), (4, Some(20)));
    assert_eq!(
        stated(&handle.counters_closing()),
        (4, Some(20)),
        "a closing snapshot of an ended span moves nothing"
    );
    assert_eq!(
        stated(&handle.counters()),
        (5, Some(90)),
        "a plain snapshot reads on above the span's end"
    );
    assert_eq!(stated(&handle.counters_opening()), (5, Some(90)));
    timed_turn(&shell, 5);
    assert_eq!(stated(&handle.counters()), (6, Some(5)));
    assert_eq!(stated(&handle.counters_closing()), (6, Some(5)));
}

/// Where no snapshot has opened a span, a closing snapshot states what a plain one states and ends nothing: the runtime's count, which rises with each turn, and no longest turn. A call that ended a span that was never opened states its first count again behind a later turn. A span opened behind those calls stands open, and its turn is counted and stated. The first closing call leaves the note that a plain snapshot leaves; a closing call that left a note only where a span was opened leaves none there.
#[test]
fn a_closing_snapshot_with_no_span_open_states_the_plain_snapshot_and_ends_nothing() {
    let shell = shell(1);
    let handle = shell.handle();
    assert_eq!(stated(&handle.counters_closing()), (0, None));
    assert!(shell.take_note(), "a closing snapshot with no span open");
    timed_turn(&shell, 7);
    assert_eq!(stated(&handle.counters_closing()), (1, None));
    assert_eq!(stated(&handle.counters()), (1, None));
    timed_turn(&shell, 8);
    assert_eq!(
        stated(&handle.counters_closing()),
        (2, None),
        "the count is the runtime's, and nothing was ended"
    );
    assert_eq!(stated(&handle.counters_opening()), (2, None));
    timed_turn(&shell, 6);
    assert_eq!(stated(&handle.counters()), (3, Some(6)));
}

/// A closing snapshot in a span that counted no turn states the opening snapshot's count and no longest turn, also behind the return of the turn that the opening snapshot counted last: that turn stands ahead of the span, whatever its length. A form that asks only whether the turn of the stated count has returned states a longest turn there, of a span that holds no turn. A turn counted behind the closing snapshot stands above the span's end and is in no closing snapshot of it; a plain snapshot counts it and states its length.
#[test]
fn a_closing_snapshot_of_a_span_that_counted_no_turn_states_no_longest_turn() {
    let shell = shell(1);
    let handle = shell.handle();
    timed_turn(&shell, 50);
    reported(&shell);
    assert_eq!(stated(&handle.counters_opening()), (2, None));
    assert_eq!(stated(&handle.counters_closing()), (2, None));
    shell.turned(1_000, 1_700);
    assert_eq!(
        stated(&handle.counters_closing()),
        (2, None),
        "the returned turn stands ahead of the span"
    );
    timed_turn(&shell, 4);
    assert_eq!(
        stated(&handle.counters_closing()),
        (2, None),
        "a turn above the span's end is in no snapshot of it"
    );
    assert_eq!(stated(&handle.counters()), (3, Some(4)));
}

/// A closing snapshot asked again while the next turn is under way states the span's count and its longest turn: turn N has published its length, and the turn that the runtime counted above N, which has reported and not returned, is no turn of the range. A closing call that asked whether the runtime's last counted turn has returned states no longest turn there, and a caller that waits for that length then waits through each turn that the thread has under way at a read. The plain snapshot at the same place states the runtime's count and no longest turn, since its own last counted turn has published none, and states the turn's 90 behind its return.
#[test]
fn a_closing_snapshot_asked_again_with_a_later_turn_under_way_states_its_count_and_longest_turn() {
    let shell = shell(1);
    let handle = shell.handle();
    assert_eq!(stated(&handle.counters_opening()), (0, None));
    for us in [6, 30] {
        timed_turn(&shell, us);
    }
    assert_eq!(stated(&handle.counters_closing()), (2, Some(30)));
    reported(&shell);
    assert_eq!(
        stated(&handle.counters_closing()),
        (2, Some(30)),
        "the third turn has reported and has not returned"
    );
    assert_eq!(stated(&handle.counters()), (3, None));
    shell.turned(1_000, 1_090);
    assert_eq!(stated(&handle.counters_closing()), (2, Some(30)));
    assert_eq!(stated(&handle.counters()), (3, Some(90)));
}

/// A NOTE WAKES NO THREAD, at a closing snapshot as at the two others: each closing call leaves a note for the polling thread, the one that ends a span and each one asked again while the span stands ended. The case takes the note that stands, closes, and finds one; it closes again, and finds one again. A closing call that stored none asks no read of the port, and a caller that closes again behind a turn that took the first note then waits for a read that no turn makes.
#[test]
fn each_closing_snapshot_leaves_a_note_for_the_polling_thread() {
    let shell = shell(1);
    let handle = shell.handle();
    let _ = handle.counters_opening();
    assert!(shell.take_note(), "the opening snapshot leaves a note");
    assert!(!shell.take_note(), "a note is taken once");
    let _ = handle.counters_closing();
    assert!(shell.take_note(), "the snapshot that ends the span");
    let _ = handle.counters_closing();
    assert!(shell.take_note(), "a snapshot of the ended span");
    assert!(!shell.take_note());
}

/// What a plain and an opening snapshot state of the turns by the rule of one opener, which knows no closing snapshot: the count of the finished turns, and the longest turn among the turns counted above the count of the last opening snapshot, absent where no snapshot has opened a span, where no turn has been counted in it and where the last counted turn has not published its length. The model keeps each turn's length and no maximum, so it shares no word with the shell's report.
#[derive(Default)]
struct OneOpener {
    /// The length of each counted turn, in the order of the counts, and `None` until the turn has published it.
    lengths: Vec<Option<u64>>,
    /// The count at the last opening snapshot, and `None` while none was taken.
    opened: Option<usize>,
}

impl OneOpener {
    /// The count and the longest turn that a snapshot states here.
    fn stated(&self) -> (u64, Option<u64>) {
        let span = self.opened.map_or(&[][..], |from| &self.lengths[from..]);
        let longest = match span.last() {
            Some(Some(_)) => span.iter().flatten().copied().max(),
            _ => None,
        };
        (self.lengths.len() as u64, longest)
    }
}

/// One step of a walk over a shell: a turn's report, its return with its length in microseconds, and a call of the counters, opening, closing or plain.
#[derive(Clone, Copy)]
enum Step {
    Report,
    Return(u64),
    Open,
    Close,
    Plain,
}

/// The plain and the opening snapshot state what the rule of one opener states, whatever closing snapshots stand among them. The case walks one fixed list of reports, returns and calls over a shell, and holds each plain and each opening answer to [`OneOpener`], which is told of no closing call. The closing calls go through a second handle of the runtime, so the handle that is read never closed a span.
///
/// The walk closes a span between a turn's report and its return, behind a turn counted above the span's end, while a turn above the end is under way, and in a span that counted no turn; and it opens a span anew behind an ended one ahead of the return of the ended span's last turn, whose 700 microseconds then stand ahead of the new span. A runtime that states no longest turn once a turn is counted above a span's end fails at the first plain snapshot behind the turn of 90. One that folds a turn into a span that opened at the turn's own count fails at the first longest turn of the walk, on the 800 of the turn that the first opening snapshot counted. One whose opening snapshot leaves a maximum of the span before it fails behind the turn of 4.
#[test]
fn the_plain_and_the_opening_snapshot_state_the_rule_of_one_opener_among_closing_snapshots() {
    use Step::{Close, Open, Plain, Report, Return};
    #[rustfmt::skip]
    let walk = [
        Report, Return(50), Close, Plain,
        Report, Open, Return(800), Plain,
        Report, Return(3), Report, Return(9), Report, Close, Plain, Return(20), Plain,
        Report, Return(90), Close, Plain,
        Report, Close, Plain, Return(2), Close, Plain,
        Open, Plain,
        Report, Close, Open, Return(700), Plain,
        Report, Return(4), Plain, Close, Report, Return(6), Plain, Close, Plain,
        Open, Close, Plain, Report, Return(11), Plain, Close, Plain,
    ];
    let shell = shell(1);
    let (handle, closer) = (shell.handle(), shell.handle());
    let mut model = OneOpener::default();
    for (at, step) in walk.into_iter().enumerate() {
        match step {
            Report => {
                reported(&shell);
                model.lengths.push(None);
            }
            Return(us) => {
                shell.turned(1_000, 1_000 + us);
                *model.lengths.last_mut().expect("a counted turn") = Some(us);
            }
            Close => {
                let _ = closer.counters_closing();
            }
            Plain => {
                let read = stated(&handle.counters());
                assert_eq!(read, model.stated(), "the plain snapshot at step {at}");
            }
            Open => {
                let read = stated(&handle.counters_opening());
                assert_eq!(read, model.stated(), "the opening snapshot at step {at}");
                model.opened = Some(model.lengths.len());
            }
        }
    }
    assert_eq!(model.stated(), (11, Some(11)), "where the walk ends");
}

/// A turn that publishes its length behind the closing snapshot joins the span's maximum and does not take its place. A span opens; a turn of 90 microseconds is counted and returns; a second turn is counted, and a closing snapshot ends the span while that turn has published no length, so it states two turns and no longest turn. The turn publishes 4, and the next closing snapshot states two turns and 90. A fold that writes the length of a turn that publishes behind the span's end in the maximum's place states 4.
#[test]
fn a_turn_that_publishes_behind_the_closing_snapshot_leaves_an_earlier_longer_turn_the_longest() {
    let shell = shell(1);
    let handle = shell.handle();
    assert_eq!(stated(&handle.counters_opening()), (0, None));
    timed_turn(&shell, 90);
    reported(&shell);
    assert_eq!(stated(&handle.counters_closing()), (2, None));
    shell.turned(1_000, 1_004);
    assert_eq!(stated(&handle.counters_closing()), (2, Some(90)));
}

/// Behind a span's end the plain and the opening snapshot state the span's longest turn where the turns above the end are shorter. A span opens; a turn of 90 microseconds is counted and returns; a closing snapshot ends the span at that one turn; and a turn of 4 is counted and returns. A plain snapshot states two turns and 90, and in a second play of the same steps an opening snapshot states the same. A read that states the maximum of the turns above the span's end alone states 4.
#[test]
fn a_plain_and_an_opening_snapshot_state_an_ended_span_s_longer_turn_above_a_shorter_later_one() {
    let play = |read: fn(&Handle) -> Counters| {
        let shell = shell(1);
        let handle = shell.handle();
        assert_eq!(stated(&handle.counters_opening()), (0, None));
        timed_turn(&shell, 90);
        assert_eq!(stated(&handle.counters_closing()), (1, Some(90)));
        timed_turn(&shell, 4);
        stated(&read(&handle))
    };
    assert_eq!(play(Handle::counters), (2, Some(90)), "a plain snapshot");
    assert_eq!(
        play(Handle::counters_opening),
        (2, Some(90)),
        "an opening snapshot"
    );
}

/// A clock's reading is stated in whole microseconds: a million for each of its seconds and one for each whole thousand of its nanoseconds, with the rest dropped. A reading of 2 seconds and 345,678,999 nanoseconds is 2,345,678 microseconds, which a conversion to nanoseconds, to milliseconds or of the seconds alone does not give, and neither does one that rounds up. A reading with a negative member is no reading, and so is one whose microseconds pass a `u64`: neither reads as 0.
#[test]
fn a_clock_s_reading_is_stated_in_whole_microseconds() {
    let read = |tv_sec, tv_nsec| micros(&libc::timespec { tv_sec, tv_nsec });
    assert_eq!(read(2, 345_678_999), Some(2_345_678));
    assert_eq!(read(0, 999), Some(0));
    assert_eq!(read(0, 1_000), Some(1));
    assert_eq!(read(-1, 0), None);
    assert_eq!(read(0, -1), None);
    assert_eq!(read(i64::MAX, 0), None);
}
