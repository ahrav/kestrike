//! The boundary's request calls, over a runtime with no dataplane behind it whose polling thread a case scripts: an owner in one map, the handle's loopback.
//!
//! A refused argument leaves its out-parameter as the case stood it and starts, lends and spends nothing; a loan is written, put once and released once, and a spent token names nothing again; each number of a request reaches the handle in its own place; a completion's record holds each value in the member of its name, with absence under its presence member; every call behind a stop answers the stop's cause or outcome, and what was taken or lent ahead of it stays readable; the all-zero ticket names no request; a wait blocks with the tables' lock released; and four threads' gets each reach a terminal or a refusal while a fifth stops the runtime.
//!
//! No case writes the value of an enumerator: the header's numbers are held in the C interface's own test targets.

use std::collections::{BTreeSet, HashMap};
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

use super::super::config_tests::config;
use super::super::handle::Shell;
use super::super::lock::Report;
use super::super::{Config, Outcome, Refusal};
use super::abi::{
    self, ABSENT, CANCEL_ENDED, CANCEL_NOTHING, Completion, CountersRecord, HandleToken,
    LendResult, LoanToken, OK, PRESENT, Put, REFUSED, StopReport, SubmitResult, TAKEN_DONE,
    TAKEN_GONE, TAKEN_PENDING, Taken, Ticket,
};
use super::calls_tests::{
    COUNTERS, PROMPT, Plain, counters, handle_of, now_us, proven, sentinel, started_over, stop,
};
use super::requests;
use crate::net::Status;
use crate::net::driver::table::Work;
use crate::net::driver::{Object, Request, Submit, Terminal};
use crate::storage::CacheVersion;

impl Plain for SubmitResult {}
impl Plain for LendResult {}
impl Plain for Taken {}

/// The caller's own instant of every request of the cases: a number no clock of a case reaches, so no other instant of a completion equals it.
const INTENDED_US: u64 = 1 << 40;

/// The first byte of a key whose get the cases' owner never answers.
const HELD: u8 = 0xEE;

fn get(handle: HandleToken, key: *const u8, deadline_us: u64, result: *mut SubmitResult) -> i32 {
    // SAFETY: each case passes a null pointer or a key of 32 bytes, and a null pointer or a result of its own frame.
    unsafe { requests::get(handle, key, INTENDED_US, deadline_us, result) }
}

fn invalidate(
    handle: HandleToken,
    key: *const u8,
    deadline_us: u64,
    result: *mut SubmitResult,
) -> i32 {
    // SAFETY: as `get`'s.
    unsafe { requests::invalidate(handle, key, 1, 2, INTENDED_US, deadline_us, result) }
}

fn lend(handle: HandleToken, result: *mut LendResult) -> i32 {
    // SAFETY: each case passes a null pointer or a result of its own frame.
    unsafe { requests::lend(handle, result) }
}

fn lent_write(handle: HandleToken, loan: LoanToken, bytes: &[u8], written: *mut u64) -> i32 {
    let len = u32::try_from(bytes.len()).expect("a case writes a few bytes");
    // SAFETY: the bytes are a slice of the case's own, and `written` is null or a word of its frame.
    unsafe { requests::lent_write(handle, loan, bytes.as_ptr(), len, written) }
}

fn lent_put(
    handle: HandleToken,
    loan: LoanToken,
    put: *const Put,
    result: *mut SubmitResult,
) -> i32 {
    // SAFETY: each case passes a null pointer, a pointer off the record's alignment, which the boundary refuses ahead of any read, or a record of its own frame whose key is null or 32 bytes; and a null pointer or a result of its own frame.
    unsafe { requests::lent_put(handle, loan, put, result) }
}

fn take(handle: HandleToken, ticket: Ticket, taken: *mut Taken) -> i32 {
    // SAFETY: each case passes a null pointer, a pointer off the record's alignment, which the boundary refuses ahead of any write, or a record of its own frame.
    unsafe { requests::take(handle, ticket, taken) }
}

fn wait(handle: HandleToken, ticket: Ticket, taken: *mut Taken) -> i32 {
    // SAFETY: as `take`'s.
    unsafe { requests::wait(handle, ticket, taken) }
}

fn cancel(handle: HandleToken, ticket: Ticket, ended: *mut u32) -> i32 {
    // SAFETY: each case passes a null pointer or a word of its own frame.
    unsafe { requests::cancel(handle, ticket, ended) }
}

/// The polling side of a case's runtime: each request a turn starts is handed to `answer` with the turn's time, and the terminal `answer` gives is published and the request retired in that turn. A request `answer` gives no terminal for is never answered: it ends at its deadline, at a cancel or at the stop.
fn serving(
    mut answer: impl FnMut(&Shell, Submit, u64) -> Option<Terminal> + Send + 'static,
) -> impl FnMut(&Shell, &mut Vec<Work>, u64) + Send + 'static {
    let mut reports = Vec::new();
    move |shell, work, now_us| {
        for next in work.drain(..) {
            let Work::Start { started, submit } = next else {
                continue;
            };
            if let Some(terminal) = answer(shell, submit, now_us) {
                reports.push(Report::Ended { started, terminal });
                reports.push(Report::Retired { started });
            }
        }
        // A report of a request that a cancel or the stop ended first is refused, and is dropped here.
        shell.lock.publish(&mut reports);
        reports.clear();
    }
}

/// An owner in one map: a put stores the bytes of its loan under its key and reads published, a get reads them back complete, with its key's first byte as the allocation, or reads missing, and an invalidate forgets the key and is acknowledged. A get of a key whose first byte is [`HELD`] is never answered.
fn owner() -> impl FnMut(&Shell, Submit, u64) -> Option<Terminal> + Send + 'static {
    let mut objects: HashMap<[u8; 32], (u32, Vec<u8>)> = HashMap::new();
    move |_, mut submit, now_us| {
        let (outcome, object) = match submit.request {
            Request::Get if submit.key[0] == HELD => return None,
            Request::Get => match objects.get(&submit.key) {
                Some((metadata_len, bytes)) => {
                    submit.buffer[..bytes.len()].copy_from_slice(bytes);
                    let object = Object {
                        metadata_len: *metadata_len,
                        body_len: bytes.len() as u32 - metadata_len,
                        allocation: Some(u64::from(submit.key[0])),
                    };
                    (Outcome::Complete, Some(object))
                }
                None => (Outcome::Missing, None),
            },
            Request::Put {
                metadata_len,
                body_len,
                ..
            } => {
                let len = metadata_len as usize + body_len as usize;
                let bytes = submit.buffer[..len].to_vec();
                objects.insert(submit.key, (metadata_len, bytes));
                (Outcome::Published, None)
            }
            Request::Invalidate { .. } => {
                objects.remove(&submit.key);
                (Outcome::Acknowledged, None)
            }
        };
        let mut terminal = Terminal::of(submit, outcome, now_us);
        (terminal.object, terminal.admitted_us) = (object, Some(now_us));
        Some(terminal)
    }
}

/// A runtime of `entries` entries whose polling side is the cases' [`owner`], with its handle's token.
fn owned(entries: u32) -> (abi::RuntimeToken, HandleToken) {
    let config = Config {
        entries,
        ..config()
    };
    let runtime = started_over(&config, proven(), serving(owner()), || {});
    (runtime, handle_of(runtime))
}

/// A deadline no case reaches: one minute past the handle's clock.
fn far(handle: HandleToken) -> u64 {
    let mut now = 0;
    assert_eq!(now_us(handle, &mut now), OK);
    now + 60_000_000
}

/// The ticket of a get of `key` that the handle took.
fn got(handle: HandleToken, key: &[u8; 32]) -> Ticket {
    let mut result = sentinel::<SubmitResult>();
    assert_eq!(get(handle, key.as_ptr(), far(handle), &mut result), OK);
    assert_eq!(result.ticket_present, PRESENT, "the handle takes the get");
    result.ticket
}

/// The completion a wait on `ticket` found and keeps.
fn waited(handle: HandleToken, ticket: Ticket) -> Completion {
    let mut taken = sentinel::<Taken>();
    assert_eq!(wait(handle, ticket, &mut taken), OK);
    assert_eq!(
        taken.state, TAKEN_DONE,
        "a wait reads the request's terminal"
    );
    taken.completion
}

/// The bytes a kept completion's record points to, read where the entry's buffer holds them.
fn read(completion: &Completion) -> &[u8] {
    let len = completion.metadata_len as usize + completion.body_len as usize;
    if completion.bytes.is_null() {
        assert_eq!(len, 0, "a record with no bytes states no length");
        return &[];
    }
    // SAFETY: the record is one a take or a wait wrote, and each case reads it ahead of the release that names its ticket: the tables keep the completion, and with it the entry's buffer, until then.
    unsafe { std::slice::from_raw_parts(completion.bytes, len) }
}

/// A loan of the handle with `bytes` written, which the write counted.
fn lent(handle: HandleToken, bytes: &[u8]) -> LoanToken {
    let mut result = sentinel::<LendResult>();
    assert_eq!(lend(handle, &mut result), OK);
    assert_eq!(result.loan_present, PRESENT, "the handle lends an entry");
    let mut written = u64::MAX;
    assert_eq!(lent_write(handle, result.loan, bytes, &mut written), OK);
    assert_eq!(written, bytes.len() as u64);
    result.loan
}

/// A put's record: `key` at version 1, `metadata_len` bytes of metadata and `body_len` of body, a time to live of one second, a deadline no case reaches.
fn stating(handle: HandleToken, key: &[u8; 32], metadata_len: u32, body_len: u32) -> Put {
    Put {
        key: key.as_ptr(),
        version: 1,
        intended_us: INTENDED_US,
        deadline_us: far(handle),
        metadata_len,
        body_len,
        ttl_ms: 1_000,
    }
}

/// Stores `metadata` then `body` under `key` at the cases' owner: a loan, one write of each, the put, its published completion and that completion's release.
fn stored(handle: HandleToken, key: &[u8; 32], metadata: &[u8], body: &[u8]) {
    let loan = lent(handle, metadata);
    let mut written = 0;
    assert_eq!(lent_write(handle, loan, body, &mut written), OK);
    let put = stating(handle, key, metadata.len() as u32, body.len() as u32);
    let mut result = sentinel::<SubmitResult>();
    assert_eq!(lent_put(handle, loan, &put, &mut result), OK);
    assert_eq!(result.ticket_present, PRESENT, "the handle takes the put");
    let completion = waited(handle, result.ticket);
    assert_eq!(completion.outcome, abi::outcome(Outcome::Published));
    assert_eq!(requests::completion_release(handle, result.ticket), OK);
}

/// The entries the handle's table holds in use.
fn in_use(handle: HandleToken) -> u64 {
    let mut record = sentinel::<CountersRecord>();
    assert_eq!(counters(handle, COUNTERS, &mut record), OK);
    record.entries_in_use
}

/// Stops a case's runtime, so its polling thread ends with the case.
fn ended(runtime: abi::RuntimeToken) {
    assert_eq!(stop(runtime, &mut sentinel::<StopReport>()), OK);
}

/// A token and a ticket that name nothing: the all-zero ones.
const NO_HANDLE: HandleToken = HandleToken {
    slot: 0,
    generation: 0,
};
const NO_LOAN: LoanToken = LoanToken {
    slot: 0,
    generation: 0,
};
const NO_TICKET: Ticket = Ticket {
    entry: 0,
    generation: 0,
};

/// Every argument the boundary refuses of a request call leaves the call's out-parameter as the case stood it, and starts, lends and spends nothing: a null out-parameter, one off its record's alignment, a handle's token that names nothing, a null key, a null or misplaced put record, null bytes beside a length, and a loan's token that names nothing or names the loan at another generation. Behind them all the handle's table holds the case's one loan and nothing else, and that loan still puts.
#[test]
fn every_refused_argument_of_a_request_call_writes_nothing_and_starts_lends_and_spends_nothing() {
    let (runtime, handle) = owned(4);
    let key = [9; 32];
    let deadline_us = far(handle);
    let loan = lent(handle, b"ab");
    let put = stating(handle, &key, 1, 1);
    let keyless = Put {
        key: ptr::null(),
        ..put
    };
    let later = LoanToken {
        generation: loan.generation + 1,
        ..loan
    };

    for (handle, key) in [(NO_HANDLE, key.as_ptr()), (handle, ptr::null())] {
        let mut result = sentinel::<SubmitResult>();
        assert_eq!(get(handle, key, deadline_us, &mut result), REFUSED);
        assert_eq!(invalidate(handle, key, deadline_us, &mut result), REFUSED);
        assert_eq!(result, sentinel(), "a refused submit wrote nothing");
    }
    assert_eq!(
        get(handle, key.as_ptr(), deadline_us, ptr::null_mut()),
        REFUSED
    );
    let nowhere = ptr::null_mut();
    assert_eq!(
        invalidate(handle, key.as_ptr(), deadline_us, nowhere),
        REFUSED
    );

    let mut lending = sentinel::<LendResult>();
    assert_eq!(lend(NO_HANDLE, &mut lending), REFUSED);
    assert_eq!(lending, sentinel(), "a refused lend wrote nothing");
    assert_eq!(lend(handle, ptr::null_mut()), REFUSED);

    let mut written = u64::MAX;
    for (handle, loan) in [(NO_HANDLE, loan), (handle, NO_LOAN), (handle, later)] {
        assert_eq!(lent_write(handle, loan, b"c", &mut written), REFUSED);
    }
    assert_eq!(lent_write(handle, loan, b"c", ptr::null_mut()), REFUSED);
    // SAFETY: null bytes beside a length are refused ahead of any read, and the word is the case's own.
    let unread = unsafe { requests::lent_write(handle, loan, ptr::null(), 1, &mut written) };
    assert_eq!(unread, REFUSED);
    assert_eq!(written, u64::MAX, "a refused write wrote no count");

    let mut result = sentinel::<SubmitResult>();
    let misplaced = (&raw const put).cast::<u8>().wrapping_add(1).cast::<Put>();
    for (handle, loan, put) in [
        (NO_HANDLE, loan, &raw const put),
        (handle, NO_LOAN, &raw const put),
        (handle, later, &raw const put),
        (handle, loan, &raw const keyless),
        (handle, loan, ptr::null()),
        (handle, loan, misplaced),
    ] {
        assert_eq!(lent_put(handle, loan, put, &mut result), REFUSED);
    }
    assert_eq!(lent_put(handle, loan, &put, ptr::null_mut()), REFUSED);
    assert_eq!(result, sentinel(), "a refused put wrote nothing");
    for (handle, loan) in [(NO_HANDLE, loan), (handle, NO_LOAN), (handle, later)] {
        assert_eq!(requests::lent_release(handle, loan), REFUSED);
    }

    let held = got(handle, &[HELD; 32]);
    let mut taken = sentinel::<Taken>();
    let mut ended = u32::MAX;
    assert_eq!(take(NO_HANDLE, held, &mut taken), REFUSED);
    assert_eq!(wait(NO_HANDLE, held, &mut taken), REFUSED);
    assert_eq!(cancel(NO_HANDLE, held, &mut ended), REFUSED);
    assert_eq!((taken, ended), (sentinel(), u32::MAX));
    let aside = (&raw mut taken)
        .cast::<u8>()
        .wrapping_add(1)
        .cast::<Taken>();
    for taken in [ptr::null_mut(), aside] {
        assert_eq!(take(handle, held, taken), REFUSED);
        assert_eq!(wait(handle, held, taken), REFUSED);
    }
    assert_eq!(cancel(handle, held, ptr::null_mut()), REFUSED);
    assert_eq!(taken, sentinel(), "a refused take wrote nothing");
    for (handle, ticket) in [(NO_HANDLE, held), (handle, held), (handle, NO_TICKET)] {
        let kept_none = requests::completion_release(handle, ticket);
        assert_eq!(kept_none, REFUSED, "no completion is kept under the ticket");
    }

    assert_eq!(in_use(handle), 2, "the loan and the one get, and no more");
    assert_eq!(take(handle, held, &mut taken), OK);
    assert_eq!(taken.state, TAKEN_PENDING, "no refused call ended the get");
    assert_eq!(cancel(handle, held, &mut ended), OK);
    assert_eq!(ended, CANCEL_ENDED);
    let mut result = sentinel::<SubmitResult>();
    assert_eq!(lent_put(handle, loan, &put, &mut result), OK);
    assert_eq!(
        result.ticket_present, PRESENT,
        "no refused call spent the loan"
    );
    let completion = waited(handle, result.ticket);
    assert_eq!(completion.outcome, abi::outcome(Outcome::Published));
    assert_eq!(requests::completion_release(handle, result.ticket), OK);
    self::ended(runtime);
}

/// A loan counts what its writes copy, from zero, and its put publishes exactly those bytes: two writes read back as one object, metadata then body. A write that passes the room left is refused with nothing copied and nothing counted. A put spends its loan, and so does a release: the spent token then writes, puts and releases nothing, also once its place holds a later loan under another generation. A put whose two lengths differ from the count is refused by the handle under its own cause, with no ticket, and has spent the loan and returned its entry.
#[test]
fn a_loan_is_written_put_once_and_released_once_and_its_spent_token_names_nothing() {
    let (runtime, handle) = owned(4);
    let (key, room) = ([3; 32], config().metadata_cap + config().body_cap);

    let loan = lent(handle, b"meta");
    let mut written = 0;
    assert_eq!(lent_write(handle, loan, b"body!", &mut written), OK);
    assert_eq!(written, 9, "the second write counts behind the first");
    let over = vec![0; room as usize - 8];
    assert_eq!(lent_write(handle, loan, &over, &mut written), REFUSED);
    assert_eq!(lent_write(handle, loan, b"", &mut written), OK);
    assert_eq!(written, 9, "the refused write copied and counted nothing");
    let mut result = sentinel::<SubmitResult>();
    assert_eq!(
        lent_put(handle, loan, &stating(handle, &key, 4, 5), &mut result),
        OK
    );
    assert_eq!((result.ticket_present, result.cause), (PRESENT, 0));
    let published = waited(handle, result.ticket);
    assert_eq!(published.outcome, abi::outcome(Outcome::Published));
    assert_eq!(requests::completion_release(handle, result.ticket), OK);

    let put = stating(handle, &key, 4, 5);
    assert_eq!(lent_write(handle, loan, b"x", &mut written), REFUSED);
    assert_eq!(lent_put(handle, loan, &put, &mut result), REFUSED);
    assert_eq!(requests::lent_release(handle, loan), REFUSED);
    let again = lent(handle, b"other");
    assert_eq!(again.slot, loan.slot, "the place is lent again");
    assert_ne!(again.generation, loan.generation);
    assert_eq!(lent_write(handle, loan, b"x", &mut written), REFUSED);
    assert_eq!(requests::lent_release(handle, loan), REFUSED);
    assert_eq!(requests::lent_release(handle, again), OK);
    assert_eq!(requests::lent_release(handle, again), REFUSED);
    assert_eq!(in_use(handle), 0, "each loan returned its entry once");

    for (metadata_len, body_len) in [(4, 4), (4, 6)] {
        let short = lent(handle, b"metabody!");
        let put = stating(handle, &[4; 32], metadata_len, body_len);
        assert_eq!(lent_put(handle, short, &put, &mut result), OK);
        let refused = (ABSENT, abi::cause(Refusal::Invalid), NO_TICKET);
        assert_eq!(
            (result.ticket_present, result.cause, result.ticket),
            refused
        );
        assert_eq!(requests::lent_release(handle, short), REFUSED);
    }
    assert_eq!(in_use(handle), 0, "a refused put returned its entry");

    let whole = waited(handle, got(handle, &key));
    assert_eq!(whole.outcome, abi::outcome(Outcome::Complete));
    assert_eq!(read(&whole), b"metabody!");
    assert_eq!((whole.metadata_len, whole.body_len), (4, 5));
    let missing = got(handle, &[4; 32]);
    let none = waited(handle, missing);
    assert_eq!(none.outcome, abi::outcome(Outcome::Missing));
    assert_eq!((read(&none), none.bytes), (&[][..], ptr::null()));
    ended(runtime);
}

/// Each number of a request reaches the handle in its own place. The polling side tells each submit as the handle queued it, and a get, an invalidate and a put read there with the key, the caller's instant, the deadline, the invalidate's two versions, and the put's version, two lengths and time to live that the caller stated, every one a number no other of the case holds: a call that crossed two of them, dropped one or passed a number of its own reads another submit, or is refused where the case reads a ticket.
#[test]
fn each_number_of_a_request_reaches_the_handle_in_its_own_place() {
    let (told, seen) = mpsc::channel();
    let answer = move |_: &Shell, submit: Submit, now_us| {
        let stated = (submit.key, submit.request);
        let _ = told.send((stated, submit.intended_us, submit.deadline_us));
        Some(Terminal::of(submit, Outcome::Failed, now_us))
    };
    let runtime = started_over(&config(), proven(), serving(answer), || {});
    let handle = handle_of(runtime);
    let keys = [[21; 32], [22; 32], [23; 32]];
    let deadline_us = far(handle);
    let mut result = sentinel::<SubmitResult>();

    // SAFETY: the key is 32 bytes of this frame, and the result a record of it.
    let code = unsafe { requests::get(handle, keys[0].as_ptr(), 31, deadline_us + 1, &mut result) };
    assert_eq!((code, result.ticket_present), (OK, PRESENT));
    let got = seen
        .recv_timeout(PROMPT)
        .expect("the polling side saw the get");
    assert_eq!(got, ((keys[0], Request::Get), 31, deadline_us + 1));

    let (key, deadline) = (keys[1].as_ptr(), deadline_us + 2);
    // SAFETY: as the get's.
    let code = unsafe { requests::invalidate(handle, key, 11, 12, 32, deadline, &mut result) };
    assert_eq!((code, result.ticket_present), (OK, PRESENT));
    let invalidated = (seen.recv_timeout(PROMPT)).expect("the polling side saw the invalidate");
    let range = Request::Invalidate { low: 11, high: 12 };
    assert_eq!(invalidated, ((keys[1], range), 32, deadline));

    let loan = lent(handle, b"abc");
    let put = Put {
        key: keys[2].as_ptr(),
        version: 13,
        intended_us: 33,
        deadline_us: deadline_us + 3,
        metadata_len: 1,
        body_len: 2,
        ttl_ms: 14_000,
    };
    assert_eq!(lent_put(handle, loan, &put, &mut result), OK);
    assert_eq!(result.ticket_present, PRESENT);
    let stored = seen
        .recv_timeout(PROMPT)
        .expect("the polling side saw the put");
    let request = Request::Put {
        version: CacheVersion(13),
        metadata_len: 1,
        body_len: 2,
        ttl_ms: 14_000,
    };
    assert_eq!(stored, ((keys[2], request), 33, deadline_us + 3));
    ended(runtime);
}

/// The handle's clock once it reads later than `than_us`.
fn later(shell: &Shell, than_us: u64) -> u64 {
    loop {
        let now_us = shell.lock.now_us();
        if now_us > than_us {
            return now_us;
        }
        std::hint::spin_loop();
    }
}

/// A completion's record holds each value of the handle's completion in the member of its name, and absence under a presence member, never as a zero. The polling side answers a get complete with an object whose two lengths and allocation differ and whose five instants stand in strict order, each read off the clock behind the one before, and a put failed with the owner's status at endpoint 0 and no admission: so a record that crossed two members, or read a present endpoint 0 as absent, reads another value. A kept completion is released by its own ticket alone: the ticket of its entry at another generation releases nothing.
#[test]
fn a_completion_s_record_holds_each_value_in_the_member_of_its_name() {
    let (told, instants) = mpsc::channel();
    let answer = move |shell: &Shell, mut submit: Submit, _| {
        let admitted_us = later(shell, submit.attempted_us);
        let decided_us = later(shell, admitted_us);
        let terminal = match submit.request {
            Request::Get => {
                submit.buffer[..8].copy_from_slice(b"mmmbbbbb");
                let mut terminal = Terminal::of(submit, Outcome::Complete, decided_us);
                let object = Object {
                    metadata_len: 3,
                    body_len: 5,
                    allocation: Some(77),
                };
                (terminal.object, terminal.admitted_us) = (Some(object), Some(admitted_us));
                terminal
            }
            Request::Put { .. } | Request::Invalidate { .. } => {
                let mut terminal = Terminal::of(submit, Outcome::Failed, decided_us);
                (terminal.status, terminal.endpoint) = (Some(Status::Contended), Some(0));
                terminal
            }
        };
        // The turn's publication reads its end behind the deciding instant.
        later(shell, decided_us);
        let _ = told.send((admitted_us, decided_us));
        Some(terminal)
    };
    let runtime = started_over(&config(), proven(), serving(answer), || {});
    let handle = handle_of(runtime);

    let mut result = sentinel::<SubmitResult>();
    assert_eq!(get(handle, [1; 32].as_ptr(), far(handle), &mut result), OK);
    let whole = waited(handle, result.ticket);
    let (admitted_us, decided_us) = instants.recv().expect("the turn told its instants");
    assert_eq!(whole.outcome, abi::outcome(Outcome::Complete));
    assert_eq!(read(&whole), b"mmmbbbbb", "metadata then body");
    assert_eq!((whole.metadata_len, whole.body_len), (3, 5));
    assert_eq!((whole.allocation_present, whole.allocation), (PRESENT, 77));
    assert_eq!((whole.status_present, whole.status), (ABSENT, 0));
    assert_eq!((whole.endpoint_present, whole.endpoint), (ABSENT, 0));
    assert_eq!(whole.intended_us, INTENDED_US);
    assert_eq!(whole.attempted_us, result.attempted_us);
    assert_eq!(
        (whole.admitted_present, whole.admitted_us),
        (PRESENT, admitted_us)
    );
    assert_eq!(whole.decided_us, decided_us);
    let mut now = 0;
    assert_eq!(now_us(handle, &mut now), OK);
    assert!(
        result.attempted_us < admitted_us
            && admitted_us < decided_us
            && decided_us < whole.end_us
            && whole.end_us <= now
            && now < INTENDED_US,
        "the five instants differ, so each member reads its own"
    );

    let loan = lent(handle, b"ab");
    let put = stating(handle, &[1; 32], 1, 1);
    assert_eq!(lent_put(handle, loan, &put, &mut result), OK);
    let failed = waited(handle, result.ticket);
    let (_, decided_us) = instants.recv().expect("the turn told its instants");
    assert_eq!(failed.outcome, abi::outcome(Outcome::Failed));
    assert_eq!(failed.status_present, PRESENT);
    assert_eq!(failed.status, Status::Contended as u16);
    let at_zero = (PRESENT, 0);
    assert_eq!((failed.endpoint_present, failed.endpoint), at_zero);
    assert_eq!((failed.allocation_present, failed.allocation), (ABSENT, 0));
    assert_eq!((failed.admitted_present, failed.admitted_us), (ABSENT, 0));
    assert_eq!((failed.metadata_len, failed.body_len), (0, 0));
    assert!(failed.bytes.is_null(), "a put's completion has no bytes");
    assert_eq!(failed.attempted_us, result.attempted_us);
    assert_eq!(failed.decided_us, decided_us);

    for generation in [0, result.ticket.generation + 1] {
        let other = Ticket {
            generation,
            ..result.ticket
        };
        let kept = requests::completion_release(handle, other);
        assert_eq!(
            kept, REFUSED,
            "a ticket of another generation releases nothing"
        );
    }
    assert_eq!(requests::completion_release(handle, result.ticket), OK);
    let kept = requests::completion_release(handle, result.ticket);
    assert_eq!(kept, REFUSED, "a completion is released once");
    assert_eq!(
        read(&whole),
        b"mmmbbbbb",
        "the other completion's bytes stand"
    );
    ended(runtime);
}

/// Behind a stop every call answers the stop's cause or outcome, and what a caller took or was lent ahead of it stays readable. A get, an invalidate and a lend are refused under the stopped cause; a loan lent ahead of the stop still takes a write, and its put is refused under that cause and spends it; a get that had no terminal reads the stopped outcome through a wait; and the bytes of a completion taken ahead of the stop read as they did, from the entry's buffer the completion keeps, until its one release.
#[test]
fn every_call_behind_a_stop_answers_stopped_and_what_was_taken_or_lent_stays_readable() {
    let (runtime, handle) = owned(4);
    let key = [5; 32];
    stored(handle, &key, b"m", b"body");
    let taken_ahead = got(handle, &key);
    let ahead = waited(handle, taken_ahead);
    assert_eq!(read(&ahead), b"mbody");
    let loan = lent(handle, b"m");
    let pending = got(handle, &[HELD; 32]);

    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(runtime, &mut report), OK);
    let stopped = (PRESENT, abi::outcome(Outcome::Stopped));
    assert_eq!((report.outcome_present, report.outcome), stopped);

    let refused = (ABSENT, abi::cause(Refusal::Stopped));
    let deadline_us = far(handle);
    let mut result = sentinel::<SubmitResult>();
    assert_eq!(get(handle, key.as_ptr(), deadline_us, &mut result), OK);
    assert_eq!((result.ticket_present, result.cause), refused);
    let mut result = sentinel::<SubmitResult>();
    assert_eq!(
        invalidate(handle, key.as_ptr(), deadline_us, &mut result),
        OK
    );
    assert_eq!((result.ticket_present, result.cause), refused);
    let mut lending = sentinel::<LendResult>();
    assert_eq!(lend(handle, &mut lending), OK);
    assert_eq!((lending.loan_present, lending.cause), refused);
    assert_eq!(lending.loan, NO_LOAN);

    let mut written = 0;
    assert_eq!(lent_write(handle, loan, b"body", &mut written), OK);
    assert_eq!(written, 5, "a loan held across the stop stays valid");
    let mut result = sentinel::<SubmitResult>();
    assert_eq!(
        lent_put(handle, loan, &stating(handle, &key, 1, 4), &mut result),
        OK
    );
    assert_eq!((result.ticket_present, result.cause), refused);
    assert_eq!(requests::lent_release(handle, loan), REFUSED);

    let ended = waited(handle, pending);
    assert_eq!(ended.outcome, abi::outcome(Outcome::Stopped));
    assert!(ended.bytes.is_null());
    let mut cancelled = 0;
    assert_eq!(cancel(handle, pending, &mut cancelled), OK);
    assert_eq!(
        cancelled, CANCEL_NOTHING,
        "a taken request is cancelled no more"
    );
    let mut taken = sentinel::<Taken>();
    assert_eq!(take(handle, pending, &mut taken), OK);
    assert_eq!(taken.state, TAKEN_GONE);
    assert_eq!(requests::completion_release(handle, pending), OK);

    assert_eq!(
        read(&ahead),
        b"mbody",
        "the kept completion reads behind the stop"
    );
    assert_eq!(requests::completion_release(handle, taken_ahead), OK);
    assert_eq!(requests::completion_release(handle, taken_ahead), REFUSED);
}

/// The all-zero ticket names no request, beside a live first request whose ticket holds the table's first entry: it passes through a take, a wait and a cancel to the handle, which reads it gone and cancels nothing, and it releases no completion. The first request is untouched: its own ticket still reads it pending and then cancels it, once.
#[test]
fn the_all_zero_ticket_passes_through_take_wait_and_cancel_beside_a_live_first_request() {
    let (runtime, handle) = owned(4);
    let first = got(handle, &[HELD; 32]);
    assert_eq!(
        first.entry, NO_TICKET.entry,
        "the first request holds entry 0"
    );
    assert_ne!(first.generation, NO_TICKET.generation);

    let mut taken = sentinel::<Taken>();
    assert_eq!(take(handle, NO_TICKET, &mut taken), OK);
    assert_eq!(taken.state, TAKEN_GONE);
    let mut taken = sentinel::<Taken>();
    assert_eq!(wait(handle, NO_TICKET, &mut taken), OK);
    assert_eq!(taken.state, TAKEN_GONE);
    let absent = (ABSENT, ABSENT, ABSENT, ABSENT);
    let gone = taken.completion;
    let presences = (
        gone.status_present,
        gone.endpoint_present,
        gone.allocation_present,
        gone.admitted_present,
    );
    assert_eq!(
        presences, absent,
        "no presence member of a record reads zero"
    );
    let mut ended = 0;
    assert_eq!(cancel(handle, NO_TICKET, &mut ended), OK);
    assert_eq!(ended, CANCEL_NOTHING);
    assert_eq!(requests::completion_release(handle, NO_TICKET), REFUSED);

    assert_eq!(take(handle, first, &mut taken), OK);
    assert_eq!(taken.state, TAKEN_PENDING, "the first request stands");
    assert_eq!(cancel(handle, first, &mut ended), OK);
    assert_eq!(ended, CANCEL_ENDED);
    assert_eq!(cancel(handle, first, &mut ended), OK);
    assert_eq!(ended, CANCEL_NOTHING, "a request is cancelled once");
    self::ended(runtime);
}

/// The tables' lock is not held across a wait. One thread waits on a get the polling side never answers, whose deadline stands behind the case's patience; meanwhile another thread reads the clock through the handle's token, again and again, and every read answers. A wait that ran under the lock would hold each read to the get's deadline. The cancel that ends the case wakes the waiter, which reads the request gone.
#[test]
fn the_clock_answers_while_a_wait_blocks_on_a_request_with_no_terminal() {
    let (runtime, handle) = owned(4);
    let mut now = 0;
    assert_eq!(now_us(handle, &mut now), OK);
    let beyond = now + PROMPT.as_micros() as u64 + 5_000_000;
    let mut result = sentinel::<SubmitResult>();
    assert_eq!(get(handle, [HELD; 32].as_ptr(), beyond, &mut result), OK);
    let ticket = result.ticket;

    let (entering, entered) = mpsc::channel();
    let waiting = thread::spawn(move || {
        let mut taken = sentinel::<Taken>();
        let _ = entering.send(());
        (wait(handle, ticket, &mut taken), taken.state)
    });
    entered.recv_timeout(PROMPT).expect("the waiter runs");
    let (answer, answered) = mpsc::channel();
    let reading = thread::spawn(move || {
        let mut now = 0;
        let read = (0..200).all(|_| {
            thread::yield_now();
            now_us(handle, &mut now) == OK
        });
        let _ = answer.send(read);
    });
    let read = answered.recv_timeout(PROMPT);
    let mut ended = 0;
    assert_eq!(cancel(handle, ticket, &mut ended), OK);
    assert_eq!(read, Ok(true), "each read answered while the wait blocked");
    assert_eq!(ended, CANCEL_ENDED);
    let woken = waiting.join().expect("the waiting thread ends");
    assert_eq!(woken, (OK, TAKEN_GONE), "the cancel woke the waiter");
    reading.join().expect("the reading thread ends");
    self::ended(runtime);
}

/// Four threads each submit 25 gets of an object of their own and wait each out, while a fifth stops the runtime once the first gets have completed. Every get reaches its one terminal or its refusal: complete with its own object's bytes, stopped by the stop, or refused under the stopped cause with no ticket. Every completion is released once, and a second release of its ticket is refused. Behind the last, the handle's table holds no entry in use.
#[test]
fn four_threads_of_gets_reach_their_terminals_while_a_fifth_stops_the_runtime() {
    const GETS: usize = 25;
    let (runtime, handle) = owned(8);
    let object = |which: u8| ([which + 1; 32], vec![which + 1; 2 + usize::from(which)]);
    for which in 0..4 {
        let (key, bytes) = object(which);
        stored(handle, &key, &bytes[..1], &bytes[1..]);
    }

    let completed = Arc::new(AtomicUsize::new(0));
    let (go, gone) = mpsc::channel();
    let getting: Vec<_> = (0..4)
        .map(|which| {
            let (completed, go) = (Arc::clone(&completed), go.clone());
            thread::spawn(move || {
                let (key, bytes) = object(which);
                let (mut complete, mut stopped, mut refused) = (0, 0, 0);
                for _ in 0..GETS {
                    let mut result = sentinel::<SubmitResult>();
                    assert_eq!(get(handle, key.as_ptr(), far(handle), &mut result), OK);
                    if result.ticket_present == ABSENT {
                        assert_eq!(result.cause, abi::cause(Refusal::Stopped));
                        refused += 1;
                        continue;
                    }
                    let completion = waited(handle, result.ticket);
                    if completion.outcome == abi::outcome(Outcome::Complete) {
                        assert_eq!(read(&completion), bytes, "the thread's own object");
                        complete += 1;
                    } else {
                        assert_eq!(completion.outcome, abi::outcome(Outcome::Stopped));
                        stopped += 1;
                    }
                    assert_eq!(requests::completion_release(handle, result.ticket), OK);
                    let again = requests::completion_release(handle, result.ticket);
                    assert_eq!(again, REFUSED, "a completion is released once");
                    if completed.fetch_add(1, Ordering::Relaxed) + 1 == 8 {
                        let _ = go.send(());
                    }
                }
                (complete, stopped, refused)
            })
        })
        .collect();
    let stopping = thread::spawn(move || {
        (gone.recv_timeout(PROMPT)).expect("the first gets completed");
        let mut report = sentinel::<StopReport>();
        (stop(runtime, &mut report), report.outcome_present)
    });

    let (mut complete, mut ended) = (0, 0);
    for getter in getting {
        let (done, stopped, refused) = getter.join().expect("a getting thread ends");
        complete += done;
        ended += done + stopped + refused;
    }
    let stop = stopping.join().expect("the stopping thread ends");
    assert_eq!(stop, (OK, PRESENT));
    assert_eq!(ended, 4 * GETS, "each get reached a terminal or a refusal");
    assert!(complete >= 8, "the gets ahead of the stop completed");
    assert_eq!(in_use(handle), 0, "each buffer was released once");
}

/// Each outcome has a number of its own and so has each cause, and none is zero: the lists hold every member the handle has, which the boundary's two matches name with no catch-all arm.
#[test]
fn each_outcome_and_each_cause_has_a_number_of_its_own() {
    let outcomes = [
        Outcome::Complete,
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
    let numbers: BTreeSet<u8> = outcomes.into_iter().map(abi::outcome).collect();
    assert_eq!(numbers.len(), outcomes.len());
    assert!(!numbers.contains(&0), "zero numbers no outcome");
    let causes = [Refusal::Busy, Refusal::Invalid, Refusal::Stopped];
    let numbers: BTreeSet<u8> = causes.into_iter().map(abi::cause).collect();
    assert_eq!(numbers.len(), causes.len());
    assert!(!numbers.contains(&0), "zero numbers no cause");
}
