//! One function for each call of `kestrike.h`, and the one guard every exported item runs it under.
//!
//! Invariants owned by this module:
//!
//! - NO PANIC CROSSES: an exported item's body is one call of [`guarded`], which catches a panic of the call it runs and returns the type's own value for it, so no unwind reaches a C frame.
//! - A REFUSAL WRITES NOTHING: every out-parameter is written by [`answer`] alone, once, behind every check and every call of the handle, so a call that returns anything but [`OK`] has written no byte through it.
//! - THE HEAD WORDS ARE READ FIRST AND ALONE: a start reads the record's size and then its version, and nothing else of the record, until both are the library's own, and it compares them ahead of every other refusal but one, a record pointer that cannot hold the two words. A start refused there has read no other byte, formed no reference to the record, called no start of the handle and written nothing, and it spends no start of the process.

use super::super::{Config, Counters, Runtime, StartError, StopReport};
use super::abi::{self, OK, PANICKED, REFUSED, START_CONFIG_RECORD};
use super::{checks, configuration, tables};
use crate::net::{AdmissionRefusals, FetchReport, OutcomeCounts};

/// A type an exported call returns, with the value it returns where its body panicked. A plain value alone: the guard builds none on a call that answers and drops none behind its catch.
pub trait Guarded: Copy {
    const PANICKED: Self;
}

impl Guarded for i32 {
    const PANICKED: Self = PANICKED;
}

/// The version call's: zero, a number no generation of the ABI holds.
impl Guarded for u32 {
    const PANICKED: Self = 0;
}

/// Runs `call` and returns its answer, or the type's panic value where `call` panicked, also where the panic's payload panics in its own drop.
pub fn guarded<T: Guarded>(call: impl FnOnce() -> T) -> T {
    match crate::storage::contain(call) {
        Ok(answer) => answer,
        Err(_) => T::PANICKED,
    }
}

/// Writes what `call` answers through `out` and returns [`OK`], or returns the number `call` refuses with, with nothing written. An `out` that is null or off `T`'s alignment is refused ahead of `call`.
///
/// # Safety
///
/// `out` is null or, where `call` answers, valid for the write of a `T`.
unsafe fn answer<T>(out: *mut T, call: impl FnOnce() -> Result<T, i32>) -> i32 {
    if !checks::placed(out.cast_const()) {
        return REFUSED;
    }
    match call() {
        Ok(value) => {
            // SAFETY: `out` is not null and stands on `T`'s alignment, and by the caller's contract it is valid for this write.
            unsafe { out.write(value) };
            OK
        }
        Err(refused) => refused,
    }
}

/// The generation of the interface's ABI.
pub fn version() -> u32 {
    abi::VERSION
}

/// Starts the process's hosted client from the record at `config` and writes its runtime's token through `result`.
///
/// Returns [`OK`]; [`REFUSED`] for a `config` that is null or off a word's alignment; [`START_CONFIG_RECORD`] for head words that are not the library's own, whatever else the call was passed; behind matching head words [`REFUSED`] for a null or misplaced `result`, for a `config` off the record's alignment and for a record no configuration can be formed from; else the start error's number. Anything but [`OK`] wrote nothing.
///
/// # Safety
///
/// `config` is null, off a word's alignment, or points to a record whose two head words are readable; where those are the library's own size and version and `config` stands on the record's alignment, it points to a whole record; each of its lists and paths whose count or length is neither zero nor above its cap is null, off its element's alignment, or valid for reads of that count or length, and its credential is null or valid for reads of 32 bytes; nothing writes the record, or what its pointers name, while the call runs; `result` is null or, where the start comes up, valid for the write of a result.
pub unsafe fn start(config: *const abi::Config, result: *mut abi::StartResult) -> i32 {
    // SAFETY: the caller's contract.
    unsafe { start_over(config, result, super::super::start) }
}

/// [`start`] over `start`, the hosted start the runtime comes from: the public one, or the crate's own over the scripted stages.
///
/// # Safety
///
/// As [`start`].
pub(super) unsafe fn start_over(
    config: *const abi::Config,
    result: *mut abi::StartResult,
    start: impl FnOnce(Config) -> Result<Runtime, StartError>,
) -> i32 {
    let head = config.cast::<u32>();
    if !checks::placed(head) {
        return REFUSED;
    }
    // SAFETY: THE HEAD WORDS ARE READ FIRST AND ALONE. `head` is not null and stands on a word's alignment, and by the caller's contract the record's first two words are readable and initialized.
    let (size, version) = unsafe { (head.read(), head.add(1).read()) };
    if !checks::head_words(size, version) {
        return START_CONFIG_RECORD;
    }
    let started = || {
        if !checks::placed(config) {
            return Err(REFUSED);
        }
        // SAFETY: both head words are the library's own and `config` stands on the record's alignment, so by the caller's contract it points to a whole record of this build's layout with every member initialized, whose lists, paths and credential are readable as the build reads them.
        let config = unsafe { configuration::build(&*config) }.ok_or(REFUSED)?;
        let runtime = start(config).map_err(|error| abi::start_error(&error))?;
        Ok(abi::StartResult {
            runtime: tables::admit(runtime),
        })
    };
    // SAFETY: the caller's contract.
    unsafe { answer(result, started) }
}

/// Stops the runtime `runtime` names, which spends the token, and writes what the stop left through `report`. The stop runs with the tables' lock released, and returns as the handle's stop does.
///
/// Returns [`OK`], or [`REFUSED`] for a null or misplaced `report` and for a token that names no runtime, a stopped one among them.
///
/// # Safety
///
/// `report` is null or valid for the write of a report.
pub unsafe fn stop(runtime: abi::RuntimeToken, report: *mut abi::StopReport) -> i32 {
    let stopped = || {
        let StopReport { outcome, release } = tables::spend(runtime).ok_or(REFUSED)?.stop();
        let held = release.err().map(|held| held.stage);
        Ok(abi::StopReport {
            outcome_present: abi::presence(outcome.is_some()),
            held_present: abi::presence(held.is_some()),
            held: held.map_or(0, abi::release_stage),
            outcome: outcome.map_or(0, abi::outcome),
        })
    };
    // SAFETY: the caller's contract.
    unsafe { answer(report, stopped) }
}

/// Writes the token of the handle of the runtime `runtime` names through `handle`.
///
/// Returns [`OK`], or [`REFUSED`] for a null or misplaced `handle` and for a token that names no runtime, a stopped one among them.
///
/// # Safety
///
/// `handle` is null or valid for the write of a token.
pub unsafe fn handle(runtime: abi::RuntimeToken, handle: *mut abi::HandleToken) -> i32 {
    // SAFETY: the caller's contract.
    unsafe { answer(handle, || tables::handle(runtime).ok_or(REFUSED)) }
}

/// Writes the time on the runtime's clock, in microseconds since its start, through `now_us`.
///
/// Returns [`OK`], or [`REFUSED`] for a null or misplaced `now_us` and for a token that names no handle.
///
/// # Safety
///
/// `now_us` is null or valid for the write of a `u64`.
pub unsafe fn now_us(handle: abi::HandleToken, now_us: *mut u64) -> i32 {
    let read = || Ok(tables::resolve(handle).ok_or(REFUSED)?.now_us());
    // SAFETY: the caller's contract.
    unsafe { answer(now_us, read) }
}

/// Writes one snapshot of the runtime's counters through `record`, for a caller whose own size of the record is `size`.
///
/// Returns [`OK`], or [`REFUSED`] for a `size` that is not the library's own size of the record, for a null or misplaced `record` and for a token that names no handle.
///
/// # Safety
///
/// `record` is null or, where `size` is the library's own size of the record, valid for the write of a record.
pub unsafe fn counters(
    handle: abi::HandleToken,
    size: u32,
    record: *mut abi::CountersRecord,
) -> i32 {
    let read = || {
        if !checks::sized::<abi::CountersRecord>(size) {
            return Err(REFUSED);
        }
        Ok(snapshot(
            &tables::resolve(handle).ok_or(REFUSED)?.counters(),
        ))
    };
    // SAFETY: the caller's contract.
    unsafe { answer(record, read) }
}

/// The record of `counters`. Every field of the handle's counters and of the engine's two reports is named here with no rest pattern, so a later member of one stops the build until the record maps it.
pub(super) fn snapshot(counters: &Counters) -> abi::CountersRecord {
    let Counters {
        fetch,
        refusals,
        entries_in_use,
        busy,
        late_results,
    } = *counters;
    let FetchReport {
        get_retries,
        ack_retries,
        gap_acks,
        parked_answers,
        reordered,
        dropped,
        data_pressure,
        outcomes,
        gets_per_datagram,
        first_send_us,
        first_sends,
    } = fetch.unwrap_or_default();
    let OutcomeCounts {
        complete,
        missing,
        pressure,
        failed,
        incomplete,
        timed_out,
        cancelled,
        session_ended,
    } = outcomes;
    let AdmissionRefusals {
        no_session,
        receive_pressure,
        request_pressure,
        unrouted,
    } = refusals.unwrap_or_default();
    abi::CountersRecord {
        entries_in_use,
        busy,
        late_results,
        fetch_get_retries: get_retries,
        fetch_ack_retries: ack_retries,
        fetch_gap_acks: gap_acks,
        fetch_parked_answers: parked_answers,
        fetch_reordered: reordered,
        fetch_dropped: dropped,
        fetch_data_pressure: data_pressure,
        fetch_complete: complete,
        fetch_missing: missing,
        fetch_pressure: pressure,
        fetch_failed: failed,
        fetch_incomplete: incomplete,
        fetch_timed_out: timed_out,
        fetch_cancelled: cancelled,
        fetch_session_ended: session_ended,
        fetch_gets_per_datagram: gets_per_datagram,
        fetch_first_send_us: first_send_us,
        fetch_first_sends: first_sends,
        refusals_no_session: no_session,
        refusals_receive_pressure: receive_pressure,
        refusals_request_pressure: request_pressure,
        refusals_unrouted: unrouted,
        fetch_present: abi::presence(fetch.is_some()),
        refusals_present: abi::presence(refusals.is_some()),
    }
}
