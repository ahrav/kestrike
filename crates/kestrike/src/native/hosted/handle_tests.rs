//! The public handle over a table with no engine: the cases turn the polling side by hand, so each answer is the case's own.
//!
//! A loan and a completion return their entry once, in their drop; a put is held against the bytes written on its loan; a completion reads the driver's terminal as given, absence never as zero; the counters join the table's with the engine's last report; and a ticket is valid with the runtime that issued it alone.

use std::sync::Arc;

use super::handle::{Completion, Handle, Lent, Refusal, Shell, Submitted, Taken, Ticket};
use super::lock::Report;
use crate::net::driver::table::{Table, Work};
use crate::net::driver::{self, Limits, Outcome, Request, Submit, Terminal};
use crate::net::{AdmissionRefusals, FetchReport, Status};
use crate::storage::CacheVersion;

const LIMITS: Limits = Limits {
    metadata_cap: 4,
    body_cap: 12,
};

const KEY: [u8; 32] = [7; 32];

/// A deadline no case reaches: one minute, in microseconds.
const FAR_US: u64 = 60_000_000;

fn shell(entries: u32) -> Arc<Shell> {
    Shell::new(Table::new(entries, LIMITS))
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
        let Work::Start { entry, submit } = next else {
            continue;
        };
        started.push(submit.request);
        reports.push(Report::Admitted {
            entry,
            admitted_us: now_us,
        });
        let terminal = answer(submit, now_us);
        reports.push(Report::Ended { entry, terminal });
        reports.push(Report::Retired { entry });
    }
    shell.lock.publish(&mut reports);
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

#[test]
fn a_put_of_a_written_prefix_is_admitted_and_carries_the_bytes_written() {
    let shell = shell(1);
    let handle = shell.handle();
    let mut lent = written(&handle, b"mb");
    assert!(lent.write(b"ody"), "a second write follows the first");
    assert!(!lent.write(&[0; 12]), "bytes past the room are not written");
    assert_eq!(lent.written(), 5);
    let submitted =
        put(lent, &handle, 1, 3).expect("declared lengths below the count stay admitted");
    let mut carried = Vec::new();
    let started = turn(&shell, |submit, now_us| {
        carried.extend_from_slice(&submit.buffer[..5]);
        Terminal::of(submit, Outcome::Published, now_us)
    });
    let put = Request::Put {
        version: CacheVersion(1),
        metadata_len: 1,
        body_len: 3,
        ttl_ms: 1_000,
    };
    assert_eq!(started, [put]);
    assert_eq!(carried, b"mbody");
    let completion = done(handle.wait(submitted.ticket));
    assert_eq!(completion.outcome(), Outcome::Published);
    assert_eq!(completion.attempted_us(), submitted.attempted_us);
}

/// Each byte limit bounds its own component, and spare room of one pays for none of the other: on a one-entry table, with the entry's buffer written whole, a put one byte above its metadata limit and a put one byte above its body limit are each refused `Invalid`, start no request and give the entry back, though the buffer holds the declared bytes; a put with both lengths at their limits passes.
#[test]
fn a_put_one_byte_above_either_limit_is_refused_and_one_at_both_limits_is_admitted() {
    let shell = shell(1);
    let handle = shell.handle();
    let whole = [0xA5; (LIMITS.metadata_cap + LIMITS.body_cap) as usize];
    for (metadata_len, body_len) in [(LIMITS.metadata_cap + 1, 0), (0, LIMITS.body_cap + 1)] {
        const { assert!(LIMITS.metadata_cap >= 1 && LIMITS.body_cap >= 1) };
        let lent = written(&handle, &whole);
        assert_eq!(
            put(lent, &handle, metadata_len, body_len),
            Err(Refusal::Invalid),
            "lengths of ({metadata_len}, {body_len}) within the buffer's room"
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
    assert_eq!((completion.metadata_len(), completion.body_len()), (0, 0));
    assert!(completion.bytes().is_empty());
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
    let refusals = AdmissionRefusals {
        request_pressure: 4,
        ..AdmissionRefusals::default()
    };
    shell.report(driver::Counters {
        fetch: FetchReport::default(),
        refusals,
        entries_in_use: 0,
        late_results: 2,
        failed_polls: 0,
        last_failure: None,
    });
    // A result published behind a cancel is the table's own late result.
    let ticket = get(&handle);
    let (mut work, mut reports) = (Vec::new(), Vec::new());
    let (now_us, _) = shell.lock.drain(&mut work);
    let Some(Work::Start { entry, submit }) = work.pop() else {
        panic!("the turn starts the get");
    };
    assert!(handle.cancel(ticket));
    let terminal = Terminal::of(submit, Outcome::Complete, now_us);
    reports.extend([Report::Ended { entry, terminal }, Report::Retired { entry }]);
    shell.lock.publish(&mut reports);
    let counters = handle.counters();
    assert_eq!(counters.fetch, Some(FetchReport::default()));
    assert_eq!(counters.refusals, Some(refusals));
    assert_eq!(
        counters.late_results, 3,
        "the driver's two and the table's one"
    );
    assert_eq!(counters.entries_in_use, 0);
}

/// Two runtimes' shells, each with one get at entry 0: the first shell's entry was used once before, so its ticket names generation 1, and the second shell's names generation 0.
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
        [(0, 1), (0, 0)]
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

/// The limit a ticket's two numbers leave: no mark of the runtime that issued it. A change that adds one turns this case.
#[test]
fn a_ticket_of_another_runtime_at_the_same_entry_and_generation_names_that_runtime_s_own_request() {
    let (first, second) = (shell(1), shell(1));
    let (of_first, of_second) = (get(&first.handle()), get(&second.handle()));
    assert_eq!(
        of_first, of_second,
        "both tables issue entry 0 at generation 0"
    );
    answer(&second, Outcome::Complete);
    let read = done(second.handle().take(of_first));
    assert_eq!(
        read.outcome(),
        Outcome::Complete,
        "the second runtime's own request"
    );
    assert!(matches!(first.handle().take(of_first), Taken::Pending));
}
