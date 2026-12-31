//! One function for each call of `kestrike.h` that names a handle beside the clock and the counters: the get, the invalidate, the loan with its write, its put and its release, the take, the wait, the cancel, the completion's release and the rekey.
//!
//! Invariants owned by this module:
//!
//! - THE HANDLE ANSWERS: each call resolves its handle's token and makes the handle's call of its name, with the tables' lock released, and writes what the handle answered: a ticket or a refusal's cause, a loan, a completion, each as its record states it. The boundary refuses only an argument: a null or misplaced pointer, a token or a ticket that names nothing where the call needs one, a loan that another call is writing, and for a write bytes that pass the loan's room left. The calls that name one loan are made one at a time, and a loan refused to a call because another call is writing it, or because the bytes do not fit, is not spent: it stands as it stood and still owes its put or its release.
//! - A REFUSED ARGUMENT CHANGES NOTHING: every check of a call's arguments stands ahead of the first step that changes the handle or the tables, so a call that returns [`REFUSED`] started no request, lent, wrote and spent no loan and took no completion. One refusal is found behind a step: a write whose bytes do not fit takes its loan out of its place, is refused by the loan itself and puts the loan back, so the tables end as they stood, and a second call that names the loan inside that span is refused as beside any write.
//! - ONE COPY OF A PUT: [`lent_write`] is the one call that copies a caller's bytes, into the loan's own buffer, with the loan out of the tables and their lock released; a get's bytes are read where the entry's buffer holds them, and no call copies them.
//! - A COMPLETION'S BYTES LIVE UNTIL ITS RELEASE: a take or a wait that finds a completion keeps it in the tables under its ticket and writes a pointer into the entry's buffer it holds. The buffer stands until [`completion_release`] names that ticket, behind a stop too, and the pointer is read from the completion where the tables keep it.

use std::ptr;

use super::super::{Completion, Handle, PrincipalKey, Refused, Rekeyed, Submitted, Taken, Ticket};
use super::abi::{self, ABSENT, OK, PRESENT, REFUSED};
use super::calls::answer;
use super::{checks, reads, tables};

/// The handle's own ticket of the record `ticket`, member for member.
fn named(ticket: abi::Ticket) -> Ticket {
    Ticket {
        entry: ticket.entry,
        generation: ticket.generation,
    }
}

/// The record of a submit's answer.
fn submitted(answered: Result<Submitted, Refused>) -> abi::SubmitResult {
    match answered {
        Ok(Submitted {
            ticket,
            attempted_us,
        }) => abi::SubmitResult {
            ticket: abi::Ticket {
                entry: ticket.entry,
                generation: ticket.generation,
            },
            attempted_us,
            ticket_present: PRESENT,
            cause: 0,
        },
        Err(Refused {
            cause,
            attempted_us,
        }) => abi::SubmitResult {
            ticket: abi::Ticket {
                entry: 0,
                generation: 0,
            },
            attempted_us,
            ticket_present: ABSENT,
            cause: abi::cause(cause),
        },
    }
}

/// Submits a get of the object under the 32 bytes at `key` and writes its ticket, or its refusal's cause, through `result`.
///
/// Returns [`OK`], or [`REFUSED`] for a null `key`, a null or misplaced `result` and a token that names no handle.
///
/// # Safety
///
/// `key` is null or points to 32 initialized bytes that nothing writes while the call runs; `result` is null, off its record's alignment, which is refused ahead of any write, or valid for the write of a result.
pub unsafe fn get(
    handle: abi::HandleToken,
    key: *const u8,
    intended_us: u64,
    deadline_us: u64,
    result: *mut abi::SubmitResult,
) -> i32 {
    let submit = || {
        // SAFETY: the caller's contract.
        let key = unsafe { reads::key(key) }.ok_or(REFUSED)?;
        let handle = tables::resolve(handle).ok_or(REFUSED)?;
        Ok(submitted(handle.get(key, intended_us, deadline_us)))
    };
    // SAFETY: the caller's contract.
    unsafe { answer(result, submit) }
}

/// Submits an invalidate of the versions `low..=high` of the object under the 32 bytes at `key`, as [`get`] submits a get.
///
/// # Safety
///
/// As [`get`].
pub unsafe fn invalidate(
    handle: abi::HandleToken,
    key: *const u8,
    low: u64,
    high: u64,
    intended_us: u64,
    deadline_us: u64,
    result: *mut abi::SubmitResult,
) -> i32 {
    let submit = || {
        // SAFETY: the caller's contract.
        let key = unsafe { reads::key(key) }.ok_or(REFUSED)?;
        let handle = tables::resolve(handle).ok_or(REFUSED)?;
        Ok(submitted(handle.invalidate(
            key,
            low,
            high,
            intended_us,
            deadline_us,
        )))
    };
    // SAFETY: the caller's contract.
    unsafe { answer(result, submit) }
}

/// Lends one entry's buffer of the handle and writes the loan's token, or the lend's refusal, through `result`.
///
/// Returns [`OK`], or [`REFUSED`] for a null or misplaced `result` and a token that names no handle.
///
/// # Safety
///
/// `result` is null, off its record's alignment, which is refused ahead of any write, or valid for the write of a result.
pub unsafe fn lend(handle: abi::HandleToken, result: *mut abi::LendResult) -> i32 {
    let lend = || {
        let lent = match tables::resolve(handle).ok_or(REFUSED)?.lend() {
            Ok(lent) => lent,
            Err(Refused {
                cause,
                attempted_us,
            }) => {
                return Ok(abi::LendResult {
                    loan: abi::LoanToken {
                        slot: 0,
                        generation: 0,
                    },
                    attempted_us,
                    loan_present: ABSENT,
                    cause: abi::cause(cause),
                });
            }
        };
        // BOUNDED BY THE ENTRIES, the tables' invariant: a loan holds an entry of its table, and the loans' places are as many; a place retires only behind 2^64 - 1 loans of its own, which no run reaches. The loan that found none drops here, behind the lock's release.
        let loan = tables::lend(handle, lent)
            .unwrap_or_else(|_unheld| panic!("the handle's loans have a place for each entry"));
        Ok(abi::LendResult {
            loan,
            attempted_us: 0,
            loan_present: PRESENT,
            cause: 0,
        })
    };
    // SAFETY: the caller's contract.
    unsafe { answer(result, lend) }
}

/// Copies the `len` bytes at `bytes` into the loan's buffer behind what the loan already holds, and writes through `written` the bytes the loan then holds: the count its put's two lengths sum to.
///
/// Returns [`OK`], or [`REFUSED`], with nothing copied, for bytes that pass the room left of the two caps, for a null `bytes` beside a `len` above zero, for a null or misplaced `written`, for a loan's or a handle's token that names nothing, a spent loan's among them, and for a loan that another call is writing: the calls that name one loan are made one at a time. A refused write spends nothing: the loan stands as it stood and still owes its put or its release.
///
/// # Safety
///
/// `bytes` is null or points to `len` initialized bytes in one allocation that nothing writes while the call runs: the call forms its slice over the whole `len` ahead of the loan's lookup, whatever room the loan has left. `written` is null, off a `u64`'s alignment, which is refused ahead of any write, or valid for the write of a `u64`.
pub unsafe fn lent_write(
    handle: abi::HandleToken,
    loan: abi::LoanToken,
    bytes: *const u8,
    len: u32,
    written: *mut u64,
) -> i32 {
    let write = || {
        // SAFETY: the caller's contract; a byte has no alignment, and every length is within the cap.
        let bytes = unsafe { reads::list(bytes, len, u32::MAX) }.ok_or(REFUSED)?;
        let mut lent = tables::loan_out(handle, loan).ok_or(REFUSED)?;
        // ONE COPY OF A PUT: the loan is out of the tables and their lock is released.
        let fit = lent.write(bytes);
        let count = lent.written() as u64;
        // Nothing spends a loan that is out, so its place still waits for it. The loan that found none drops here, behind the lock's release.
        tables::loan_back(handle, loan, lent)
            .unwrap_or_else(|_unplaced| panic!("a loan that is out keeps its place"));
        fit.then_some(count).ok_or(REFUSED)
    };
    // SAFETY: the caller's contract.
    unsafe { answer(written, write) }
}

/// Submits a put of the bytes written on `loan` as the record at `put` states it, which spends the loan, and writes the put's ticket, or its refusal's cause, through `result`. A put the handle refuses has spent its loan and returned its entry.
///
/// Returns [`OK`], or [`REFUSED`], with the loan as it stood, for a null or misplaced `put` or `result`, a null key, a loan's or a handle's token that names nothing, and a loan that another call is writing.
///
/// # Safety
///
/// `put` is null, off the record's alignment, which is refused ahead of any read, or points to an initialized record that nothing writes while the call runs, whose key is null or points to 32 initialized bytes that nothing writes meanwhile; `result` is as [`get`]'s.
pub unsafe fn lent_put(
    handle: abi::HandleToken,
    loan: abi::LoanToken,
    put: *const abi::Put,
    result: *mut abi::SubmitResult,
) -> i32 {
    let submit = || {
        if !checks::placed(put) {
            return Err(REFUSED);
        }
        // SAFETY: `put` is not null and stands on the record's alignment, and by the caller's contract it is valid for this read.
        let abi::Put {
            key,
            version,
            intended_us,
            deadline_us,
            metadata_len,
            body_len,
            ttl_ms,
        } = unsafe { put.read() };
        // SAFETY: the caller's contract.
        let key = unsafe { reads::key(key) }.ok_or(REFUSED)?;
        let lent = tables::loan_spend(handle, loan).ok_or(REFUSED)?;
        Ok(submitted(lent.put(
            key,
            version,
            metadata_len,
            body_len,
            ttl_ms,
            intended_us,
            deadline_us,
        )))
    };
    // SAFETY: the caller's contract.
    unsafe { answer(result, submit) }
}

/// Returns a loan that was never put, which spends its token and frees its entry.
///
/// Returns [`OK`], or [`REFUSED`] for a loan's or a handle's token that names nothing, a spent loan's among them, and for a loan that another call is writing, which this refusal does not spend: it still owes its put or its release.
pub fn lent_release(handle: abi::HandleToken, loan: abi::LoanToken) -> i32 {
    match tables::loan_spend(handle, loan) {
        // The loan drops here, behind the lock's release, and returns its entry.
        Some(_lent) => OK,
        None => REFUSED,
    }
}

/// The record of a completion, read where the tables keep it.
fn completed(completion: &Completion) -> abi::Completion {
    let bytes = completion.bytes();
    // The two lengths stand beside the pointer they sum to: a completion that gives no bytes reads both as zero, whatever object its terminal names.
    let (metadata_len, body_len) = match bytes.is_empty() {
        true => (0, 0),
        false => (completion.metadata_len(), completion.body_len()),
    };
    let (status, endpoint) = (completion.status(), completion.endpoint());
    let (allocation, admitted_us) = (completion.allocation(), completion.admitted_us());
    abi::Completion {
        bytes: match bytes.is_empty() {
            true => ptr::null(),
            false => bytes.as_ptr(),
        },
        allocation: allocation.unwrap_or(0),
        intended_us: completion.intended_us(),
        attempted_us: completion.attempted_us(),
        admitted_us: admitted_us.unwrap_or(0),
        decided_us: completion.decided_us(),
        end_us: completion.end_us(),
        metadata_len,
        body_len,
        endpoint: endpoint.unwrap_or(0),
        status_present: abi::presence(status.is_some()),
        endpoint_present: abi::presence(endpoint.is_some()),
        allocation_present: abi::presence(allocation.is_some()),
        admitted_present: abi::presence(admitted_us.is_some()),
        status: status.unwrap_or(0),
        outcome: abi::outcome(completion.outcome()),
    }
}

/// What `take`, the handle's take or its wait, finds under `ticket`, with a completion kept in the tables under that ticket.
fn taken(
    handle: abi::HandleToken,
    ticket: abi::Ticket,
    take: impl FnOnce(&Handle, Ticket) -> Taken,
) -> Result<abi::Taken, i32> {
    let ticket = named(ticket);
    let found = take(tables::resolve(handle).ok_or(REFUSED)?, ticket);
    let state = abi::taken(&found);
    let completion = match found {
        Taken::Done(completion) => {
            // BOUNDED BY THE ENTRIES, the tables' invariant: a taken completion holds its entry, so its place holds no earlier one. The completion that found none drops here, behind the lock's release.
            tables::keep(handle, ticket, completion, completed)
                .unwrap_or_else(|_unkept| panic!("a taken completion's entry keeps no earlier one"))
        }
        Taken::Pending | Taken::Gone => abi::Completion {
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
        },
    };
    Ok(abi::Taken { completion, state })
}

/// Reads and removes the completion of `ticket`'s request without waiting, and writes what it found through `taken`. A completion it found is kept until [`completion_release`] names `ticket`, and its bytes stand as long. The calls that name one ticket are the caller's to order: a release beside a take or a wait of the same ticket can end the bytes that call's record names, and gone from a take says nothing of whether a release would answer at that moment.
///
/// Returns [`OK`], or [`REFUSED`] for a null or misplaced `taken` and a token that names no handle. A ticket that names no request is the handle's to answer: it reads gone.
///
/// # Safety
///
/// `taken` is null, off its record's alignment, which is refused ahead of any write, or valid for the write of a record.
pub unsafe fn take(handle: abi::HandleToken, ticket: abi::Ticket, taken: *mut abi::Taken) -> i32 {
    // SAFETY: the caller's contract.
    unsafe { answer(taken, || self::taken(handle, ticket, Handle::take)) }
}

/// Blocks until `ticket`'s request has its terminal or reaches its deadline, then answers as [`take`] does, under the same rule for the calls that name one ticket. The wait runs with the tables' lock released.
///
/// # Safety
///
/// As [`take`].
pub unsafe fn wait(handle: abi::HandleToken, ticket: abi::Ticket, taken: *mut abi::Taken) -> i32 {
    // SAFETY: the caller's contract.
    unsafe { answer(taken, || self::taken(handle, ticket, Handle::wait)) }
}

/// Cancels `ticket`'s request and writes through `ended` whether this call gave up the ticket's answer, as [`abi::cancelled`] numbers it. A cancel that did discards an unread completion, so a later take or wait reads gone. It says nothing of the request's effect at the owner: a cancelled put may still publish or have published, and an invalidate that was sent may have applied.
///
/// Returns [`OK`], or [`REFUSED`] for a null or misplaced `ended` and a token that names no handle.
///
/// # Safety
///
/// `ended` is null, off a `u32`'s alignment, which is refused ahead of any write, or valid for the write of a `u32`.
pub unsafe fn cancel(handle: abi::HandleToken, ticket: abi::Ticket, ended: *mut u32) -> i32 {
    let cancel = || {
        let handle = tables::resolve(handle).ok_or(REFUSED)?;
        Ok(abi::cancelled(handle.cancel(named(ticket))))
    };
    // SAFETY: the caller's contract.
    unsafe { answer(ended, cancel) }
}

/// Releases the completion a take or a wait kept under `ticket`: the caller's hold of its entry ends, and the pointer to its bytes is dead from this call on. The entry takes a request again once the polling side owes it nothing more and its buffer is back, so the handle's count of entries in use need not fall with a release. The caller orders it behind the take or the wait that wrote the record and behind its last read of the bytes: a release beside that take or wait can end the bytes its record names.
///
/// Returns [`OK`], or [`REFUSED`] for a ticket that keeps no completion, a released one among them, and a token that names no handle.
pub fn completion_release(handle: abi::HandleToken, ticket: abi::Ticket) -> i32 {
    match tables::release(handle, named(ticket)) {
        // The completion drops here, behind the lock's release, and returns its entry.
        Some(_completion) => OK,
        None => REFUSED,
    }
}

/// The record of a rekey's answer. Every field of the handle's result is named here with no rest pattern, so a later one stops the build until the record maps it or this pattern names it as one the record does not map: the count of the live requests behind a refusal and the error of a refused draw, for which the record has no member.
pub(super) fn rekeyed(answered: Rekeyed) -> abi::RekeyResult {
    let (cause, decision) = match answered {
        Rekeyed::Done { decision }
        | Rekeyed::SameEpoch { decision }
        | Rekeyed::Draw { error: _, decision }
        | Rekeyed::Unknown { decision } => (None, Some(decision)),
        Rekeyed::Refused {
            cause,
            live: _,
            decision,
        } => (Some(cause), decision),
        Rekeyed::Expired => (None, None),
    };
    abi::RekeyResult {
        decision: decision.unwrap_or(0),
        result: abi::rekeyed(&answered),
        cause_present: abi::presence(cause.is_some()),
        decision_present: abi::presence(decision.is_some()),
        cause: cause.map_or(0, abi::cause),
    }
}

/// Moves the runtime's one principal to the 32 bytes at `key`, at `key_epoch`, on the client of every endpoint or on none, and writes how the rekey ended through `result`. The call blocks, with the tables' lock released, until the rekey is answered or `deadline_us`, an instant on the runtime's clock, has come, as [`Handle::rekey`] does. The key's bytes are read once, for the call, and the boundary keeps none of them.
///
/// Returns [`OK`], or [`REFUSED`] for a null `key`, a null or misplaced `result` and a token that names no handle.
///
/// # Safety
///
/// As [`get`].
pub unsafe fn rekey(
    handle: abi::HandleToken,
    key_epoch: u32,
    key: *const u8,
    deadline_us: u64,
    result: *mut abi::RekeyResult,
) -> i32 {
    let rekey = || {
        // SAFETY: the caller's contract.
        let key = PrincipalKey::from_bytes(unsafe { reads::key(key) }.ok_or(REFUSED)?);
        let handle = tables::resolve(handle).ok_or(REFUSED)?;
        Ok(rekeyed(handle.rekey(key_epoch, key, deadline_us)))
    };
    // SAFETY: the caller's contract.
    unsafe { answer(result, rekey) }
}
