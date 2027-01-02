//! The boundary's request calls, over a runtime with no dataplane behind it whose polling thread a case scripts: an owner in one map, the handle's loopback.
//!
//! A refused argument leaves its out-parameter as the case stood it and starts, lends and spends nothing; a loan is written, put once and released once, and a spent token names nothing again; each number of a request reaches the handle in its own place; a completion's record holds each value in the member of its name, with absence under its presence member; every call behind a stop answers the stop's cause or outcome, and what was taken or lent ahead of it stays readable; every call on a contained runtime answers the containment's cause or outcome; each result of a rekey has a record of its own, with its decision where a turn claimed it, and reaches its caller through the call; the all-zero ticket names no request; a wait blocks with the tables' lock released; and four threads' gets each reach a terminal or a refusal while a fifth stops the runtime.
//!
//! No case writes the value of an enumerator but the six numbers of a rekey's result: the header's numbers are held in the C interface's own test targets, and the cases here write those six out as `kestrike.h` defines them, so that no result of a rekey is held to a number the boundary's own mapper made.

use std::collections::{BTreeSet, HashMap};
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

use super::super::config_tests::config;
use super::super::handle::Shell;
use super::super::lock::Report;
use super::super::{Config, Outcome, Refusal, Rekeyed};
use super::abi::{
    self, ABSENT, CANCEL_ENDED, CANCEL_NOTHING, Completion, CountersRecord, HandleToken,
    LendResult, LoanToken, OK, PRESENT, Put, REFUSED, RekeyResult, STOP_CONTAINED, StopReport,
    SubmitResult, TAKEN_DONE, TAKEN_GONE, TAKEN_PENDING, Taken, Ticket,
};
use super::calls_tests::{
    COUNTERS, PROMPT, Plain, counters, handle_of, now_us, proven, sentinel, started_over, stop,
};
use super::{requests, tables};
use crate::native::bringup::ReleaseReport;
use crate::net::driver::rekey_slot::Decided;
use crate::net::driver::table::Work;
use crate::net::driver::{Object, Request, Submit, Terminal};
use crate::net::{EntropyError, Status};
use crate::storage::CacheVersion;

// SAFETY: a ticket's two integers and three more.
unsafe impl Plain for SubmitResult {}
// SAFETY: a loan's token, two integers, and three more.
unsafe impl Plain for LendResult {}
// SAFETY: a completion's integers and its one raw pointer, and the state's integer.
unsafe impl Plain for Taken {}
// SAFETY: five integers.
unsafe impl Plain for RekeyResult {}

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

/// The key and the key epoch of the cases' rekeys: bytes no case's configuration holds as its credential, and an epoch above every 16-bit number, which is none a case's configuration starts at.
const NEW_KEY: [u8; 32] = [0x5D; 32];
const NEW_EPOCH: u32 = (1 << 16) + 9;

fn rekey(
    handle: HandleToken,
    key_epoch: u32,
    key: *const u8,
    deadline_us: u64,
    result: *mut RekeyResult,
) -> i32 {
    // SAFETY: each case passes a null key or the 32 bytes of a constant, and a null pointer, a result of its own frame or a pointer off the record's alignment, which the boundary refuses ahead of any write.
    unsafe { requests::rekey(handle, key_epoch, key, deadline_us, result) }
}

/// The polling side of a case's runtime: each request a turn starts is handed to `answer` with the turn's time, and the terminal `answer` gives is published and the request retired in that turn. A request `answer` gives no terminal for is never answered: it ends at its deadline, at a cancel, at the stop or at a containment.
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
        // A report of a request that a cancel, the stop or a containment ended first is refused, and is dropped here.
        shell.lock.publish(&mut reports);
        reports.clear();
    }
}

/// An owner in one map: a put stores the bytes of its loan under its key and reads published, a get reads them back complete, with its key's first byte as the allocation where the object holds a byte and with no allocation for an object of no bytes, or reads missing, and an invalidate forgets the key and is acknowledged. A get of a key whose first byte is [`HELD`] is never answered.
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
                        allocation: (!bytes.is_empty()).then(|| u64::from(submit.key[0])),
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
///
/// # Safety
///
/// `completion` is a record that a take or a wait wrote, and the slice is read ahead of the release that names the request's ticket: the tables keep the completion, and with it the entry's buffer, until then.
unsafe fn read(completion: &Completion) -> &[u8] {
    let len = completion.metadata_len as usize + completion.body_len as usize;
    if completion.bytes.is_null() {
        assert_eq!(len, 0, "a record with no bytes states no length");
        return &[];
    }
    // SAFETY: by the caller's contract the record's pointer and lengths name bytes of an entry's buffer that the tables still keep.
    unsafe { std::slice::from_raw_parts(completion.bytes, len) }
}

/// A loan of the handle with `bytes` written, which the write counted.
fn lent(handle: HandleToken, bytes: &[u8]) -> LoanToken {
    let mut result = sentinel::<LendResult>();
    assert_eq!(lend(handle, &mut result), OK);
    assert_eq!(result.loan_present, PRESENT, "the handle lends an entry");
    assert_eq!(
        (result.attempted_us, result.cause),
        (0, 0),
        "a lend's record with a loan states no refusal"
    );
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

/// A loan counts what its writes copy, from zero, and its put publishes exactly those bytes: two writes read back as one object, metadata then body. A write that passes the room left is refused with nothing copied, nothing counted and nothing written through its out-parameter. A put spends its loan, and so does a release: the spent token then writes, puts and releases nothing and writes no out-parameter, also once its place holds a later loan under another generation, which it does whatever order the places are lent in, since three more loans hold every other place meanwhile. A put whose two lengths differ from the count is refused by the handle under its own cause, with no ticket, and has spent the loan and returned its entry. An object of no bytes is a hit: complete, with no bytes, both lengths zero and no allocation.
#[test]
fn a_loan_is_written_put_once_and_released_once_and_its_spent_token_names_nothing() {
    let (runtime, handle) = owned(4);
    let (key, room) = ([3; 32], config().metadata_cap + config().body_cap);

    let loan = lent(handle, b"meta");
    // Three more loans stand until the spent token's rows end, so the place the first loan leaves is the one free place, whatever order the places are lent in.
    let beside = [lent(handle, b"1"), lent(handle, b"2"), lent(handle, b"3")];
    let mut written = 0;
    assert_eq!(lent_write(handle, loan, b"body!", &mut written), OK);
    assert_eq!(written, 9, "the second write counts behind the first");
    let over = vec![0; room as usize - 8];
    let mut unwritten = u64::MAX;
    assert_eq!(lent_write(handle, loan, &over, &mut unwritten), REFUSED);
    assert_eq!(
        unwritten,
        u64::MAX,
        "a write that does not fit wrote no count"
    );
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
    let spent = |loan| {
        let (mut unwritten, mut unanswered) = (u64::MAX, sentinel::<SubmitResult>());
        assert_eq!(lent_write(handle, loan, b"x", &mut unwritten), REFUSED);
        assert_eq!(lent_put(handle, loan, &put, &mut unanswered), REFUSED);
        assert_eq!(requests::lent_release(handle, loan), REFUSED);
        let untouched = (u64::MAX, sentinel::<SubmitResult>());
        assert_eq!(
            (unwritten, unanswered),
            untouched,
            "a spent token wrote nothing"
        );
    };
    spent(loan);
    let again = lent(handle, b"other");
    assert_eq!(again.slot, loan.slot, "the one free place is lent again");
    assert_ne!(again.generation, loan.generation);
    spent(loan);
    assert_eq!(requests::lent_release(handle, again), OK);
    assert_eq!(requests::lent_release(handle, again), REFUSED);
    for loan in beside {
        assert_eq!(requests::lent_release(handle, loan), OK);
    }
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
    // SAFETY: the record is one its wait wrote, and the case does not release its ticket.
    assert_eq!(unsafe { read(&whole) }, b"metabody!");
    assert_eq!((whole.metadata_len, whole.body_len), (4, 5));
    let missing = got(handle, &[4; 32]);
    let none = waited(handle, missing);
    assert_eq!(none.outcome, abi::outcome(Outcome::Missing));
    // SAFETY: as the read of `whole` above.
    assert_eq!((unsafe { read(&none) }, none.bytes), (&[][..], ptr::null()));
    // An object with no byte is a hit and no miss: complete, with both lengths zero, no bytes and no allocation.
    stored(handle, &[6; 32], b"", b"");
    let empty = waited(handle, got(handle, &[6; 32]));
    assert_eq!(empty.outcome, abi::outcome(Outcome::Complete));
    // SAFETY: as the read of `whole` above.
    assert_eq!(
        (unsafe { read(&empty) }, empty.bytes),
        (&[][..], ptr::null())
    );
    assert_eq!((empty.metadata_len, empty.body_len), (0, 0));
    assert_eq!((empty.allocation_present, empty.allocation), (ABSENT, 0));
    ended(runtime);
}

/// A handle's loans stand apart, as many as its entries and no more. Over four entries four loans are lent at once, each in a place of its own, and each then takes a write of its own; a fifth lend is answered with no loan, under the busy cause; the four hold four entries. Each is put under its own key, and each object reads back with its own bytes: a table of fewer places than entries, and a token that lost its slot, read otherwise. Behind the last release no entry is in use.
#[test]
fn four_loans_stand_apart_and_a_fifth_lend_reads_busy() {
    let (runtime, handle) = owned(4);
    let loans: Vec<LoanToken> = (0..4u8)
        .map(|which| lent(handle, &[which + 1; 3]))
        .collect();
    let slots: BTreeSet<u32> = loans.iter().map(|loan| loan.slot).collect();
    assert_eq!(slots.len(), 4, "each loan stands in a place of its own");
    let mut fifth = sentinel::<LendResult>();
    assert_eq!(lend(handle, &mut fifth), OK);
    let busy = (ABSENT, abi::cause(Refusal::Busy), NO_LOAN);
    assert_eq!((fifth.loan_present, fifth.cause, fifth.loan), busy);
    assert_eq!(in_use(handle), 4, "four loans hold four entries");

    for (which, loan) in (0..4u8).zip(&loans) {
        let mut written = 0;
        assert_eq!(lent_write(handle, *loan, &[which + 11], &mut written), OK);
        assert_eq!(written, 4, "each loan counts its own bytes");
    }
    for (which, loan) in (0..4u8).zip(&loans) {
        let key = [which + 1; 32];
        let put = stating(handle, &key, 1, 3);
        let mut result = sentinel::<SubmitResult>();
        assert_eq!(lent_put(handle, *loan, &put, &mut result), OK);
        assert_eq!(result.ticket_present, PRESENT, "the handle takes the put");
        let published = waited(handle, result.ticket);
        assert_eq!(published.outcome, abi::outcome(Outcome::Published));
        assert_eq!(requests::completion_release(handle, result.ticket), OK);
    }
    for which in 0..4u8 {
        let ticket = got(handle, &[which + 1; 32]);
        let whole = waited(handle, ticket);
        let own = [which + 1, which + 1, which + 1, which + 11];
        // SAFETY: the record is one its wait wrote, read ahead of its ticket's release below.
        let held = unsafe { read(&whole) };
        assert_eq!(held, &own[..], "each object holds its own loan's bytes");
        assert_eq!(requests::completion_release(handle, ticket), OK);
    }
    assert_eq!(in_use(handle), 0, "each loan returned its entry once");
    ended(runtime);
}

/// A loan that one call works on stands out of its place, and every other call that names it meanwhile is refused and spends nothing. The loan is taken out as a write takes it; a write, a put and a release that name it are each refused, with their out-parameters as the case stood them and the loan's entry still in use; put back, the loan takes its write and its put as if no call had met it.
#[test]
fn a_loan_that_is_out_for_a_write_is_refused_to_every_other_call_and_spent_by_none() {
    let (runtime, handle) = owned(4);
    let key = [7; 32];
    let loan = lent(handle, b"m");
    let out = tables::loan_out(handle, loan).expect("the loan stands in its place");

    let (mut unwritten, mut unanswered) = (u64::MAX, sentinel::<SubmitResult>());
    let put = stating(handle, &key, 1, 0);
    assert_eq!(lent_write(handle, loan, b"x", &mut unwritten), REFUSED);
    assert_eq!(lent_put(handle, loan, &put, &mut unanswered), REFUSED);
    assert_eq!(requests::lent_release(handle, loan), REFUSED);
    let untouched = (u64::MAX, sentinel::<SubmitResult>());
    assert_eq!(
        (unwritten, unanswered),
        untouched,
        "a call that met the loan out wrote nothing"
    );
    assert_eq!(in_use(handle), 1, "no refused call returned the entry");

    let back = tables::loan_back(handle, loan, out);
    assert!(back.is_ok(), "the loan's place waited for it");
    let mut written = 0;
    assert_eq!(lent_write(handle, loan, b"body", &mut written), OK);
    assert_eq!(written, 5, "no refused call wrote on the loan");
    let put = stating(handle, &key, 1, 4);
    let mut result = sentinel::<SubmitResult>();
    assert_eq!(lent_put(handle, loan, &put, &mut result), OK);
    assert_eq!(result.ticket_present, PRESENT, "no refused call spent it");
    let published = waited(handle, result.ticket);
    assert_eq!(published.outcome, abi::outcome(Outcome::Published));
    assert_eq!(requests::completion_release(handle, result.ticket), OK);
    ended(runtime);
}

/// Each number of a request reaches the handle in its own place. The polling side tells each submit as the handle queued it, and a get, an invalidate and a put read there with the key, the caller's instant, the deadline, the invalidate's two versions, and the put's version, two lengths and time to live that the caller stated, every one a number no other of the case holds, and each number of 64 bits one whose two halves differ from every other's: a call that crossed two of them, dropped one, kept half of one or passed a number of its own reads another submit, or is refused where the case reads a ticket.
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
    // A number of 64 bits that differs from every other of the case in its high half and in its low: a call that kept one half alone reads another submit.
    let wide = |low: u64| (low << 32) | low;
    let deadline_us = far(handle);
    let mut result = sentinel::<SubmitResult>();

    let (key, intended, deadline) = (keys[0].as_ptr(), wide(31), deadline_us + wide(1));
    // SAFETY: the key is 32 bytes of this frame, and the result a record of it.
    let code = unsafe { requests::get(handle, key, intended, deadline, &mut result) };
    assert_eq!((code, result.ticket_present), (OK, PRESENT));
    let got = seen
        .recv_timeout(PROMPT)
        .expect("the polling side saw the get");
    assert_eq!(got, ((keys[0], Request::Get), wide(31), deadline));

    let (key, deadline) = (keys[1].as_ptr(), deadline_us + wide(2));
    let (low, high) = (wide(11), wide(12));
    // SAFETY: as the get's.
    let code =
        unsafe { requests::invalidate(handle, key, low, high, wide(32), deadline, &mut result) };
    assert_eq!((code, result.ticket_present), (OK, PRESENT));
    let invalidated = (seen.recv_timeout(PROMPT)).expect("the polling side saw the invalidate");
    let range = Request::Invalidate { low, high };
    assert_eq!(invalidated, ((keys[1], range), wide(32), deadline));

    let loan = lent(handle, b"abc");
    let put = Put {
        key: keys[2].as_ptr(),
        version: wide(13),
        intended_us: wide(33),
        deadline_us: deadline_us + wide(3),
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
        version: CacheVersion(wide(13)),
        metadata_len: 1,
        body_len: 2,
        ttl_ms: 14_000,
    };
    assert_eq!(
        stored,
        ((keys[2], request), wide(33), deadline_us + wide(3))
    );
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

/// A completion's record holds each value of the handle's completion in the member of its name, and absence under a presence member, never as a zero. The polling side answers a get complete at endpoint 1 with an object whose two lengths and allocation differ and whose five instants stand in strict order, each read off the clock behind the one before; a put failed with the owner's status at endpoint 0 and no admission; and an invalidate acknowledged at endpoint 3 with an admission and no status: so a record that crossed two members, wrote a number of its own for the endpoint, read a present endpoint 0 as absent or read one value's presence off another's, reads another value. The complete get's endpoint reads present with its number beside the bytes the get returns, and a failed get that names no endpoint reads it absent: so a record that wrote the endpoint only for a completion with no bytes, one that read the endpoint's presence off the outcome, and one that took the number 1 for the absent tag, each read another value. A complete get that was admitted and names no endpoint reads its admission present and its endpoint absent: so a record that reads an endpoint present where either of the two is present reads another value. The complete get's record points into the entry's own buffer, where the polling side wrote the bytes: the boundary copies none. A failed get whose terminal names an object gives no bytes and, beside them, no length. A kept completion is released by its own ticket alone: the ticket of its entry at another generation releases nothing.
#[test]
fn a_completion_s_record_holds_each_value_in_the_member_of_its_name() {
    let (told, instants) = mpsc::channel();
    let answer = move |shell: &Shell, mut submit: Submit, _| {
        // Where the entry's buffer stands, which no move of the submit or of its terminal changes.
        let buffer_at = submit.buffer.as_ptr() as usize;
        let admitted_us = later(shell, submit.attempted_us);
        let decided_us = later(shell, admitted_us);
        let terminal = match submit.request {
            Request::Get if submit.key[0] == 3 => {
                // A complete get that was admitted and names no endpoint: the one terminal of the case whose admission stands beside an absent endpoint.
                submit.buffer[..2].copy_from_slice(b"mb");
                let mut terminal = Terminal::of(submit, Outcome::Complete, decided_us);
                let object = Object {
                    metadata_len: 1,
                    body_len: 1,
                    allocation: None,
                };
                (terminal.object, terminal.admitted_us) = (Some(object), Some(admitted_us));
                terminal
            }
            Request::Get if submit.key[0] == 2 => {
                // A terminal no engine publishes: a get that failed and names an object all the same.
                let mut terminal = Terminal::of(submit, Outcome::Failed, decided_us);
                terminal.object = Some(Object {
                    metadata_len: 3,
                    body_len: 5,
                    allocation: None,
                });
                terminal
            }
            Request::Get => {
                submit.buffer[..8].copy_from_slice(b"mmmbbbbb");
                let mut terminal = Terminal::of(submit, Outcome::Complete, decided_us);
                let object = Object {
                    metadata_len: 3,
                    body_len: 5,
                    allocation: Some(77),
                };
                (terminal.object, terminal.admitted_us) = (Some(object), Some(admitted_us));
                terminal.endpoint = Some(1);
                terminal
            }
            Request::Put { .. } => {
                let mut terminal = Terminal::of(submit, Outcome::Failed, decided_us);
                (terminal.status, terminal.endpoint) = (Some(Status::Contended), Some(0));
                terminal
            }
            Request::Invalidate { .. } => {
                let mut terminal = Terminal::of(submit, Outcome::Acknowledged, decided_us);
                (terminal.endpoint, terminal.admitted_us) = (Some(3), Some(admitted_us));
                terminal
            }
        };
        // The turn's publication reads its end behind the deciding instant.
        later(shell, decided_us);
        let _ = told.send((admitted_us, decided_us, buffer_at));
        Some(terminal)
    };
    let runtime = started_over(&config(), proven(), serving(answer), || {});
    let handle = handle_of(runtime);

    let mut result = sentinel::<SubmitResult>();
    assert_eq!(get(handle, [1; 32].as_ptr(), far(handle), &mut result), OK);
    let whole = waited(handle, result.ticket);
    assert_eq!(whole.outcome, abi::outcome(Outcome::Complete));
    let (admitted_us, decided_us, buffer_at) = instants
        .recv_timeout(PROMPT)
        .expect("the turn told its instants");
    assert_eq!((whole.metadata_len, whole.body_len), (3, 5));
    assert_eq!(
        whole.bytes as usize, buffer_at,
        "the record points into the entry's own buffer: the boundary copied nothing"
    );
    // SAFETY: the record is one its wait wrote, and the case does not release its ticket.
    assert_eq!(unsafe { read(&whole) }, b"mmmbbbbb", "metadata then body");
    assert_eq!((whole.allocation_present, whole.allocation), (PRESENT, 77));
    assert_eq!((whole.status_present, whole.status), (ABSENT, 0));
    // A completion that returns bytes reads its endpoint present, under its own number.
    assert_eq!((whole.endpoint_present, whole.endpoint), (PRESENT, 1));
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
    assert_eq!(failed.outcome, abi::outcome(Outcome::Failed));
    let (_, decided_us, _) = instants
        .recv_timeout(PROMPT)
        .expect("the turn told its instants");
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

    // An acknowledged invalidate at endpoint 3 with an admission, no status and no object: a present endpoint reads its own number, and each presence member follows its own value and no other's.
    let mut purge = sentinel::<SubmitResult>();
    let purged = invalidate(handle, [1; 32].as_ptr(), far(handle), &mut purge);
    assert_eq!((purged, purge.ticket_present), (OK, PRESENT));
    let acknowledged = waited(handle, purge.ticket);
    assert_eq!(acknowledged.outcome, abi::outcome(Outcome::Acknowledged));
    let (admitted_us, _, _) = instants
        .recv_timeout(PROMPT)
        .expect("the turn told its instants");
    let at_three = (PRESENT, 3);
    assert_eq!(
        (acknowledged.endpoint_present, acknowledged.endpoint),
        at_three
    );
    assert_eq!(
        (acknowledged.status_present, acknowledged.status),
        (ABSENT, 0)
    );
    assert_eq!(
        (acknowledged.admitted_present, acknowledged.admitted_us),
        (PRESENT, admitted_us)
    );
    assert_eq!(
        (acknowledged.allocation_present, acknowledged.allocation),
        (ABSENT, 0)
    );
    assert!(acknowledged.bytes.is_null());
    assert_eq!(requests::completion_release(handle, purge.ticket), OK);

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

    // A complete get that was admitted and names no endpoint: its admission reads present, with its instant, and its endpoint absent, so neither presence is read off the other's value.
    let unnamed = got(handle, &[3; 32]);
    let admitted = waited(handle, unnamed);
    assert_eq!(admitted.outcome, abi::outcome(Outcome::Complete));
    let (admitted_us, _, _) = instants
        .recv_timeout(PROMPT)
        .expect("the turn told its instants");
    assert_eq!(
        (admitted.admitted_present, admitted.admitted_us),
        (PRESENT, admitted_us)
    );
    assert_eq!(
        (admitted.endpoint_present, admitted.endpoint),
        (ABSENT, 0),
        "an admission names no endpoint"
    );
    assert_eq!((admitted.metadata_len, admitted.body_len), (1, 1));
    assert_eq!(requests::completion_release(handle, unnamed), OK);

    // A record gives its two lengths beside the pointer they sum to: a completion with no bytes reads both as zero, also where its terminal names an object. That terminal names no endpoint, and its record reads the endpoint absent, under the outcome the put's present endpoint stands under.
    let odd = got(handle, &[2; 32]);
    let failed = waited(handle, odd);
    assert_eq!(failed.outcome, abi::outcome(Outcome::Failed));
    assert!(failed.bytes.is_null(), "a failed get gives no bytes");
    assert_eq!(
        (failed.metadata_len, failed.body_len),
        (0, 0),
        "no bytes, so no length"
    );
    assert_eq!(
        (failed.endpoint_present, failed.endpoint),
        (ABSENT, 0),
        "no endpoint named, so none read"
    );
    assert_eq!(requests::completion_release(handle, odd), OK);
    // SAFETY: as the first read of `whole`: its ticket is not released.
    let stands = unsafe { read(&whole) };
    assert_eq!(stands, b"mmmbbbbb", "the other completion's bytes stand");
    ended(runtime);
}

/// Behind a stop every call answers the stop's cause or outcome, and what a caller took or was lent ahead of it stays readable. A get, an invalidate and a lend are refused under the stopped cause, each with an `attempted_us` between a read of the handle's clock ahead of the call and one behind it; a loan lent ahead of the stop still takes a write, and its put is refused under that cause, with an `attempted_us` between the clock's reads ahead of its lend and behind it, and spends it; a get that had no terminal reads the stopped outcome through a wait; and the bytes of a completion taken ahead of the stop read as they did, from the entry's buffer the completion keeps, until its one release.
#[test]
fn every_call_behind_a_stop_answers_stopped_and_what_was_taken_or_lent_stays_readable() {
    let (runtime, handle) = owned(4);
    let key = [5; 32];
    stored(handle, &key, b"m", b"body");
    let taken_ahead = got(handle, &key);
    let ahead = waited(handle, taken_ahead);
    // SAFETY: the record is one its wait wrote, and its ticket is released at the case's end.
    assert_eq!(unsafe { read(&ahead) }, b"mbody");
    // The handle's clock, read through its token: a refusal's `attempted_us` stands between a read ahead of its call and one behind it.
    let clock = || {
        let mut now = 0;
        assert_eq!(now_us(handle, &mut now), OK);
        now
    };
    let lend_ahead = clock();
    let loan = lent(handle, b"m");
    let lend_behind = clock();
    assert!(
        lend_ahead > 0,
        "the clock has left zero, so no stamp of the case is one"
    );
    let pending = got(handle, &[HELD; 32]);

    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(runtime, &mut report), OK);
    let stopped = (PRESENT, abi::outcome(Outcome::Stopped));
    assert_eq!((report.outcome_present, report.outcome), stopped);

    let refused = (ABSENT, abi::cause(Refusal::Stopped));
    let deadline_us = far(handle);
    let mut result = sentinel::<SubmitResult>();
    let entered = clock();
    assert_eq!(get(handle, key.as_ptr(), deadline_us, &mut result), OK);
    assert_eq!((result.ticket_present, result.cause), refused);
    assert!(
        entered <= result.attempted_us && result.attempted_us <= clock(),
        "a refused get's `attempted_us` stands between the clock's reads ahead of its call and behind it"
    );
    let mut result = sentinel::<SubmitResult>();
    let entered = clock();
    assert_eq!(
        invalidate(handle, key.as_ptr(), deadline_us, &mut result),
        OK
    );
    assert_eq!((result.ticket_present, result.cause), refused);
    assert!(
        entered <= result.attempted_us && result.attempted_us <= clock(),
        "a refused invalidate's `attempted_us` stands between the clock's reads ahead of its call and behind it"
    );
    let mut lending = sentinel::<LendResult>();
    let entered = clock();
    assert_eq!(lend(handle, &mut lending), OK);
    assert_eq!((lending.loan_present, lending.cause), refused);
    assert_eq!(lending.loan, NO_LOAN);
    assert!(
        entered <= lending.attempted_us && lending.attempted_us <= clock(),
        "a refused lend's `attempted_us` stands between the clock's reads ahead of its call and behind it"
    );

    let mut written = 0;
    assert_eq!(lent_write(handle, loan, b"body", &mut written), OK);
    assert_eq!(written, 5, "a loan held across the stop stays valid");
    let mut result = sentinel::<SubmitResult>();
    assert_eq!(
        lent_put(handle, loan, &stating(handle, &key, 1, 4), &mut result),
        OK
    );
    assert_eq!((result.ticket_present, result.cause), refused);
    assert!(
        lend_ahead <= result.attempted_us && result.attempted_us <= lend_behind,
        "a refused put's `attempted_us` stands between the clock's reads ahead of its lend and behind it"
    );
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

    // SAFETY: as the first read of `ahead`: its ticket's release stands below.
    let behind = unsafe { read(&ahead) };
    assert_eq!(
        behind, b"mbody",
        "the kept completion reads behind the stop"
    );
    assert_eq!(requests::completion_release(handle, taken_ahead), OK);
    assert_eq!(requests::completion_release(handle, taken_ahead), REFUSED);
}

/// If release leaves the port stop unproven, `stop` contains the runtime and reports `Outcome::Contained`. Subsequent `get`, `invalidate`, `lend`, and `lent_put` calls return [`OK`] with `Refusal::Contained` and the corresponding presence flag set to `ABSENT`, even when `lent_put` uses a loan acquired before containment, and a `rekey` returns [`OK`] with its refused result under the same cause and no decision. `take` and `wait` report `Outcome::Contained` for requests pending at containment.
#[test]
fn every_call_on_a_contained_runtime_answers_the_containment_s_cause_or_outcome() {
    let config = Config {
        entries: 4,
        ..config()
    };
    let unproven = Ok(ReleaseReport::default());
    let runtime = started_over(&config, unproven, serving(owner()), || {});
    let handle = handle_of(runtime);
    let key = [5; 32];
    let loan = lent(handle, b"mb");
    let pending = [got(handle, &[HELD; 32]), got(handle, &[HELD; 32])];
    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(runtime, &mut report), OK);
    let contained = abi::outcome(Outcome::Contained);
    assert_eq!(
        (report.outcome_present, report.outcome),
        (PRESENT, contained)
    );

    let refused = (ABSENT, abi::cause(Refusal::Contained));
    let deadline_us = far(handle);
    let mut result = sentinel::<SubmitResult>();
    assert_eq!(get(handle, key.as_ptr(), deadline_us, &mut result), OK);
    assert_eq!((result.ticket_present, result.cause), refused, "a get");
    let mut result = sentinel::<SubmitResult>();
    assert_eq!(
        invalidate(handle, key.as_ptr(), deadline_us, &mut result),
        OK
    );
    assert_eq!((result.ticket_present, result.cause), refused);
    let mut lending = sentinel::<LendResult>();
    assert_eq!(lend(handle, &mut lending), OK);
    assert_eq!((lending.loan_present, lending.cause), refused, "a lend");
    let put = stating(handle, &key, 1, 1);
    let mut result = sentinel::<SubmitResult>();
    assert_eq!(lent_put(handle, loan, &put, &mut result), OK);
    assert_eq!((result.ticket_present, result.cause), refused, "a put");
    assert_eq!(requests::lent_release(handle, loan), REFUSED);
    let mut rekeyed = sentinel::<RekeyResult>();
    let code = rekey(
        handle,
        NEW_EPOCH,
        NEW_KEY.as_ptr(),
        deadline_us,
        &mut rekeyed,
    );
    assert_eq!(code, OK);
    let unclaimed = Rekeyed::Refused {
        cause: Refusal::Contained,
        live: None,
        decision: None,
    };
    assert_eq!(rekeyed, numbered(2, unclaimed), "a rekey");
    assert_eq!((rekeyed.cause_present, rekeyed.cause), (PRESENT, refused.1));

    let [polled, waited_for] = pending;
    let mut taken = sentinel::<Taken>();
    assert_eq!(take(handle, polled, &mut taken), OK);
    let read = (taken.state, taken.completion.outcome);
    assert_eq!(read, (TAKEN_DONE, contained), "a take");
    let ended = waited(handle, waited_for);
    assert_eq!(ended.outcome, contained, "a wait");
    assert!(ended.bytes.is_null());
    for ticket in pending {
        assert_eq!(take(handle, ticket, &mut taken), OK);
        assert_eq!(taken.state, TAKEN_GONE, "a terminal is read once");
        assert_eq!(requests::completion_release(handle, ticket), OK);
        assert_eq!(requests::completion_release(handle, ticket), REFUSED);
    }
}

/// The record a take or a wait writes under `state`, a state that is not done, as the record's doc states it: the four presence members absent, no bytes, and zero in every other member.
fn not_done(state: u32) -> Taken {
    let completion = Completion {
        bytes: ptr::null(),
        allocation: 0,
        intended_us: 0,
        attempted_us: 0,
        admitted_us: 0,
        decided_us: 0,
        end_us: 0,
        metadata_len: 0,
        body_len: 0,
        endpoint: 0,
        status_present: ABSENT,
        endpoint_present: ABSENT,
        allocation_present: ABSENT,
        admitted_present: ABSENT,
        status: 0,
        outcome: 0,
    };
    Taken { completion, state }
}

/// The all-zero ticket names no request, beside a live first request whose ticket holds the table's first entry: it passes through a take, a wait and a cancel to the handle, which reads it gone and cancels nothing, and it releases no completion. A take and a wait that find no completion write the whole record of a state that is not done: absent in each presence member and nothing in any other. The first request is untouched: its own ticket still reads it pending and then cancels it, once.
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
    assert_eq!(taken, not_done(TAKEN_GONE), "a gone take's whole record");
    let mut taken = sentinel::<Taken>();
    assert_eq!(wait(handle, NO_TICKET, &mut taken), OK);
    assert_eq!(
        taken,
        not_done(TAKEN_GONE),
        "a gone wait's whole record: no presence member reads zero"
    );
    let mut ended = 0;
    assert_eq!(cancel(handle, NO_TICKET, &mut ended), OK);
    assert_eq!(ended, CANCEL_NOTHING);
    assert_eq!(requests::completion_release(handle, NO_TICKET), REFUSED);

    let mut taken = sentinel::<Taken>();
    assert_eq!(take(handle, first, &mut taken), OK);
    assert_eq!(
        taken,
        not_done(TAKEN_PENDING),
        "the first request stands, and a pending take's whole record"
    );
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

/// Four threads each submit 25 gets of an object of their own and wait each out, while a fifth stops the runtime once the first gets have completed and one more get, of a key the owner never answers, stands outstanding across that stop. Every get reaches its one terminal or its refusal: complete with its own object's bytes, stopped by the stop, or refused under the stopped cause with no ticket. Every completion is released once, and a second release of its ticket is refused. The outstanding get reads the stopped outcome through its wait and is released once, and a get submitted behind the stop is refused under the stopped cause. Behind the last, the handle's table holds no entry in use: the stop discharged the outstanding get, whose buffer the polling side took and never gave back, and its entry left the count with its release.
#[test]
fn four_threads_of_gets_reach_their_terminals_while_a_fifth_stops_the_runtime() {
    const GETS: usize = 25;
    let (runtime, handle) = owned(8);
    let object = |which: u8| ([which + 1; 32], vec![which + 1; 2 + usize::from(which)]);
    for which in 0..4 {
        let (key, bytes) = object(which);
        stored(handle, &key, &bytes[..1], &bytes[1..]);
    }
    // One get of a key the owner never answers stands outstanding across the stop, whatever the four threads' gets have reached by then.
    let outstanding = got(handle, &[HELD; 32]);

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
                        // SAFETY: the record is one this thread's wait wrote, read ahead of the release below.
                        let own = unsafe { read(&completion) };
                        assert_eq!(own, bytes, "the thread's own object");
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
    let (end, stopped) = mpsc::channel();
    let stopping = thread::spawn(move || {
        (gone.recv_timeout(PROMPT)).expect("the first gets completed");
        let mut report = sentinel::<StopReport>();
        let code = stop(runtime, &mut report);
        let _ = end.send((code, report.outcome_present));
    });
    // A stop that does not return leaves the getting threads' gets with no terminal, so its return is waited for ahead of their joins: one PROMPT for the first gets and one for the stop.
    let stop = stopped.recv_timeout(2 * PROMPT);
    assert_eq!(stop, Ok((OK, PRESENT)), "the fifth thread's stop returns");
    stopping.join().expect("the stopping thread ends");

    let (mut complete, mut ended) = (0, 0);
    for getter in getting {
        let (done, stopped, refused) = getter.join().expect("a getting thread ends");
        complete += done;
        ended += done + stopped + refused;
    }
    assert_eq!(ended, 4 * GETS, "each get reached a terminal or a refusal");
    assert!(complete >= 8, "the gets ahead of the stop completed");

    let stood = waited(handle, outstanding);
    assert_eq!(
        stood.outcome,
        abi::outcome(Outcome::Stopped),
        "the get that stood across the stop was ended by it"
    );
    assert_eq!(requests::completion_release(handle, outstanding), OK);
    let again = requests::completion_release(handle, outstanding);
    assert_eq!(again, REFUSED, "a completion is released once");
    let (key, _) = object(0);
    let mut late = sentinel::<SubmitResult>();
    assert_eq!(get(handle, key.as_ptr(), far(handle), &mut late), OK);
    let refused = (ABSENT, abi::cause(Refusal::Stopped));
    assert_eq!((late.ticket_present, late.cause), refused);
    assert_eq!(
        in_use(handle),
        0,
        "each completion was released once, and the stop discharged the outstanding get, whose buffer the polling side took and never gave back"
    );
}

/// Each outcome has a number of its own and so has each cause, and none is zero. The lists hold every member the handle has at this writing; the two matches below name each member with no catch-all arm, so a later member stops the cases' build until its match names it, and the lists are extended by hand.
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
        Outcome::Contained,
    ];
    // Names every outcome with no catch-all arm, so a later outcome stops the cases' build until this match names it. The match holds the list above to nothing: whoever adds the arm adds the member to the list by hand.
    for outcome in outcomes {
        match outcome {
            Outcome::Complete
            | Outcome::Missing
            | Outcome::Published
            | Outcome::Acknowledged
            | Outcome::NotStarted
            | Outcome::Failed
            | Outcome::Pressure
            | Outcome::Unknown
            | Outcome::OwnerUnavailable
            | Outcome::Expired
            | Outcome::Cancelled
            | Outcome::Stopped
            | Outcome::Contained => {}
        }
    }
    let numbers: BTreeSet<u8> = outcomes.into_iter().map(abi::outcome).collect();
    assert_eq!(numbers.len(), outcomes.len());
    assert!(!numbers.contains(&0), "zero numbers no outcome");
    let causes = [
        Refusal::Busy,
        Refusal::Invalid,
        Refusal::Stopped,
        Refusal::Contained,
    ];
    // Names every cause with no catch-all arm, as the outcomes' match does.
    for cause in causes {
        match cause {
            Refusal::Busy | Refusal::Invalid | Refusal::Stopped | Refusal::Contained => {}
        }
    }
    let numbers: BTreeSet<u8> = causes.into_iter().map(abi::cause).collect();
    assert_eq!(numbers.len(), causes.len());
    assert!(!numbers.contains(&0), "zero numbers no cause");
}

/// A decision above every 32-bit number, so a record that lost its high half reads another value.
const DECISION: u64 = (1 << 32) + 7;

/// Every result the handle's rekey gives, each with whether a turn claimed it and with the number `kestrike.h` defines for its kind: 1 done, 2 refused in each of its four forms, 3 the same epoch, 4 a refused draw, 5 expired and 6 unknown. The list is extended by hand: the match in the case below names each kind of result with no catch-all arm, so a later kind stops the cases' build until the match names it.
fn results() -> [(Rekeyed, bool, u32); 9] {
    let (decision, error) = (DECISION, EntropyError::Zero);
    let unclaimed = |cause| Rekeyed::Refused {
        cause,
        live: None,
        decision: None,
    };
    let live = Rekeyed::Refused {
        cause: Refusal::Busy,
        live: Some(3),
        decision: Some(decision),
    };
    [
        (Rekeyed::Done { decision }, true, 1),
        (live, true, 2),
        (Rekeyed::SameEpoch { decision }, true, 3),
        (Rekeyed::Draw { error, decision }, true, 4),
        (Rekeyed::Unknown { decision }, true, 6),
        (unclaimed(Refusal::Busy), false, 2),
        (unclaimed(Refusal::Stopped), false, 2),
        (unclaimed(Refusal::Contained), false, 2),
        (Rekeyed::Expired, false, 5),
    ]
}

/// The record the boundary forms of `answered`, with `number` in the place of the result's number it formed: the number `kestrike.h` defines for that result, which the case that calls this writes out.
fn numbered(number: u32, answered: Rekeyed) -> RekeyResult {
    RekeyResult {
        result: number,
        ..requests::rekeyed(answered)
    }
}

/// Each result of a rekey has a record of its own: no two of the nine results the handle gives write one record, the six kinds of result have six numbers and none is zero, and each result stands under the number the header defines for its kind, a refusal in each of its four forms under one. The decision stands present, whole, in the record of each result a turn claimed and absent, as zero, in each other; the cause stands present in a refusal's record alone, under its own number among the causes.
///
/// The case rejects a record that gives two kinds of result one number, one that numbers a refusal a turn claimed as a done rekey, one that drops the decision of a claimed refusal or writes one for a rekey no turn claimed, and one that cannot tell a refusal for a live request from one for another rekey's place.
#[test]
fn each_result_of_a_rekey_has_a_record_of_its_own_with_the_decision_of_each_claimed_one() {
    let results = results();
    let records = results.map(|(result, ..)| requests::rekeyed(result));
    for (at, record) in records.iter().enumerate() {
        let twice = records[..at].contains(record);
        assert!(!twice, "{:?} writes another result's record", results[at]);
    }
    let kinds: BTreeSet<u32> = records.iter().map(|record| record.result).collect();
    assert_eq!(kinds.len(), 6, "the kinds of result");
    assert!(!kinds.contains(&0), "zero numbers no result");
    for ((result, claimed, number), record) in results.into_iter().zip(records) {
        let decided = match claimed {
            true => (PRESENT, DECISION),
            false => (ABSENT, 0),
        };
        assert_eq!((record.decision_present, record.decision), decided);
        assert_eq!(record.result, number, "{result:?}");
        let refused = match result {
            Rekeyed::Refused { cause, .. } => (PRESENT, abi::cause(cause)),
            Rekeyed::Done { .. }
            | Rekeyed::SameEpoch { .. }
            | Rekeyed::Draw { .. }
            | Rekeyed::Expired
            | Rekeyed::Unknown { .. } => (ABSENT, 0),
        };
        assert_eq!((record.cause_present, record.cause), refused, "{result:?}");
    }
}

/// What the polling side of a rekey's case does with the rekey its turn claimed, and what the caller and the counters then read: the result, the number the header defines for its kind, the key epoch in force and the count of decided rekeys.
type Claimed = (fn(&Shell), Rekeyed, u32, bool, u64);

/// A rekey reaches its caller through the call under its result's record: the turn that claims it is handed the caller's key epoch and the 32 bytes of its key, and what that turn decides, or a containment behind the claim, is what the call writes, under the number the header defines for that result and with the decision the counters' pair then stands at. A committed rekey leaves the new key epoch in the counters with the count at its decision; a refused one leaves the epoch as it stood ahead of the call with the count at its decision; one a containment left undecided leaves both as they stood, the count below its decision.
///
/// The case rejects a call that passes another epoch or other bytes than its caller's, one that writes another result than the turn's, one that writes a refusal the turn decided under the number of a done rekey, and a counters' record that crosses the key epoch with another member or loses the count.
#[test]
fn a_rekey_reaches_its_caller_under_its_result_s_record_and_the_counters_hold_its_pair() {
    let rows: [Claimed; 5] = [
        (
            |shell| shell.lock.decide_rekey(Decided::Done),
            Rekeyed::Done { decision: 1 },
            1,
            true,
            1,
        ),
        (
            |shell| shell.lock.decide_rekey(Decided::Live(2)),
            Rekeyed::Refused {
                cause: Refusal::Busy,
                live: Some(2),
                decision: Some(1),
            },
            2,
            false,
            1,
        ),
        (
            |shell| shell.lock.decide_rekey(Decided::SameEpoch),
            Rekeyed::SameEpoch { decision: 1 },
            3,
            false,
            1,
        ),
        (
            |shell| shell.lock.decide_rekey(Decided::Draw(EntropyError::Zero)),
            Rekeyed::Draw {
                error: EntropyError::Zero,
                decision: 1,
            },
            4,
            false,
            1,
        ),
        (
            |shell| shell.contain(),
            Rekeyed::Unknown { decision: 1 },
            6,
            false,
            0,
        ),
    ];
    for (claimed, answer, number, committed, decided) in rows {
        let (tell, told) = mpsc::channel();
        let turn = move |shell: &Shell, work: &mut Vec<Work>, _: u64| {
            for next in work.drain(..) {
                if let Work::Rekey(asked) = next {
                    let _ = tell.send((asked.key_epoch(), *asked.key()));
                    claimed(shell);
                }
            }
        };
        let runtime = started_over(&config(), proven(), turn, || {});
        let handle = handle_of(runtime);
        let (stood, _) = pair(handle);
        let mut result = sentinel::<RekeyResult>();
        let deadline_us = far(handle);
        let code = rekey(
            handle,
            NEW_EPOCH,
            NEW_KEY.as_ptr(),
            deadline_us,
            &mut result,
        );
        assert_eq!(code, OK, "{answer:?}");
        assert_eq!(result, numbered(number, answer));
        assert_eq!(told.try_recv(), Ok((NEW_EPOCH, NEW_KEY)), "{answer:?}");
        let key_epoch = match committed {
            true => NEW_EPOCH,
            false => stood,
        };
        assert_eq!(pair(handle), (key_epoch, decided), "{answer:?}");
        // The row whose turn contains its runtime is stopped on that containment's notice, under the number of such a stop; each other row's stop reads its release.
        let noticed = matches!(answer, Rekeyed::Unknown { .. });
        let stopped = stop(runtime, &mut sentinel::<StopReport>());
        let number = if noticed { STOP_CONTAINED } else { OK };
        assert_eq!(stopped, number, "{answer:?}");
    }
}

/// The counters' pair of the last rekey decision, as the counters' call writes it: the key epoch in force and the count of decided rekeys.
fn pair(handle: HandleToken) -> (u32, u64) {
    let mut record = sentinel::<CountersRecord>();
    assert_eq!(counters(handle, COUNTERS, &mut record), OK);
    (record.key_epoch, record.rekeys_decided)
}

/// A rekey's refused arguments write nothing and ask no rekey: a null key, a token that names no handle and a null or misplaced result each return the refusal, the result stands as the case stood it, and the counters' pair stands as it stood, at no decision. A rekey whose deadline is not after the call is answered at once, expired, with no cause and no decision, and one behind the runtime's stop is refused with the stop's cause and no decision.
#[test]
fn a_refused_rekey_writes_nothing_and_an_expired_or_a_stopped_one_names_no_decision() {
    let (runtime, handle) = owned(1);
    let stood = pair(handle);
    let deadline_us = far(handle);
    let mut result = sentinel::<RekeyResult>();
    let key = NEW_KEY.as_ptr();
    for (handle, key) in [(NO_HANDLE, key), (handle, ptr::null())] {
        let code = rekey(handle, NEW_EPOCH, key, deadline_us, &mut result);
        assert_eq!(code, REFUSED);
    }
    assert_eq!(result, sentinel(), "a refused rekey wrote nothing");
    let misplaced = (&raw mut result).wrapping_byte_add(1);
    for out in [ptr::null_mut(), misplaced] {
        assert_eq!(rekey(handle, NEW_EPOCH, key, deadline_us, out), REFUSED);
    }
    assert_eq!(result, sentinel(), "a refused rekey wrote nothing");
    assert_eq!(rekey(handle, NEW_EPOCH, key, 0, &mut result), OK);
    assert_eq!(result, numbered(5, Rekeyed::Expired));
    assert_eq!((pair(handle), stood.1), (stood, 0), "no rekey was claimed");
    ended(runtime);
    let stopped = Rekeyed::Refused {
        cause: Refusal::Stopped,
        live: None,
        decision: None,
    };
    assert_eq!(rekey(handle, NEW_EPOCH, key, deadline_us, &mut result), OK);
    assert_eq!(result, numbered(2, stopped));
}

/// Under the allocator's scripted refusal of the thread's next allocation, each of the two tables' constructors gives no table, the refusal having fired once; with no refusal each gives a table whose first place takes a value: a first loan under generation 1, and a kept value under its ticket. The scripted refusal stands in a test build with debug assertions alone.
///
/// The case rejects a table whose constructor aborts where the allocator refuses its places, as a collected table's does: the process ends inside the case.
#[cfg(debug_assertions)]
#[test]
fn a_refused_reservation_gives_no_table_of_loans_and_none_of_kept_completions() {
    let refused = |built: &dyn Fn() -> bool| {
        let before = crate::instrument::refusals();
        crate::instrument::refuse_next();
        let built = built();
        (built, crate::instrument::refusals() - before)
    };
    let loans = || tables::Loans::<u8>::try_new(4).is_some();
    let kept = || tables::Kept::<u8>::try_new(4).is_some();
    assert_eq!(refused(&loans), (false, 1), "the loans");
    assert_eq!(refused(&kept), (false, 1), "the kept completions");
    let Some(mut loans) = tables::Loans::<u8>::try_new(4) else {
        panic!("the allocator gives the loans their places");
    };
    assert_eq!(loans.hold(7), Ok((0, 1)));
    let Some(mut kept) = tables::Kept::<u8>::try_new(4) else {
        panic!("the allocator gives the kept completions their places");
    };
    assert_eq!(kept.keep(0, 9, 7).ok(), Some(&7));
}

/// The places the tables hold for one entry are, on aarch64 Linux, the bytes that the tables' invariant BOUNDED BY THE ENTRIES and the C interface's guide state for a caller who sizes a process's memory: 68 for a loan's place, its record and its place in the free list, and 128 for a kept completion's, 196 an entry. The sizes are read over the handle's own loan and completion, the types the tables store. They are the tables' elements alone and bound no heap beside them.
///
/// The case rejects a loan or a completion that grows, or a table that keeps more beside each, while the two texts still state the old figures: the texts and the figures here change together.
#[cfg(all(target_arch = "aarch64", target_os = "linux"))]
#[test]
fn the_places_of_an_entry_hold_the_bytes_the_guide_states() {
    use super::super::{Completion, Lent};
    let loan = crate::records::Records::<Option<Lent>>::entry_bytes();
    let kept = size_of::<Option<(u64, Completion)>>();
    assert_eq!((loan, kept, loan + kept), (68, 128, 196));
}
