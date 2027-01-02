//! One function for each lifecycle call of `kestrike.h` (the version, the start, the stop, the handle, the clock, the counters and the endpoints' rows), the one guard every exported item runs its call under, and the one write of an out-record, which the request calls of `requests` share.
//!
//! Invariants owned by this module:
//!
//! - NO PANIC CROSSES: an exported item's body is one call of [`guarded`], which catches a panic of the call it runs and returns the type's own value for it, so no unwind reaches a C frame.
//! - A REFUSAL WRITES NOTHING: every out-parameter is written by [`answered`] alone, once, behind every check and every call of the handle, so a call that returns anything but [`OK`] has written no byte through it, but for one: a contained start, which writes what it holds beside its own number. The rows of [`counters_peers`] are the one write beside it: that call writes them behind its last check, where nothing can refuse it any more, and `answer` then writes its count.
//! - THE HEAD WORDS ARE READ FIRST AND ALONE: a start reads the record's size and then its version, and nothing else of the record, until both are the library's own, and it compares them ahead of every other refusal but one, a record pointer that cannot hold the two words. A start refused there has read no other byte, formed no reference to the record, called no start of the handle and written nothing, and it spends no start of the process.
//! - THE PLACES STAND AHEAD OF THE NATIVE BRING-UP: a start prepares the places of its runtime's loans and kept completions, and the room of its slot, behind the hosted start's checks and its one reservation and ahead of the completion table, the polling thread and every stage, in the call that holds the reservation. A preparation the allocator refuses returns the number of `entries` with nothing written and nothing kept, and gives the reservation back: no port was started and the process's start is unspent.
//! - A C HOST READS WHY ITS ENVIRONMENT DID NOT START: a start that ends with its environment's stage not completed echoes the log that stage kept to the stream the native libraries log to and waits that destination's one bounded wait behind it, on the polling thread and ahead of the call's return ([`Refused`]). A start whose environment's stage completed echoes nothing.

use super::super::super::bringup;
use super::super::runtime::{HeldStart, Observer, Rig, launched, native, start_reserved};
use super::super::{Config, Counters, PeerRow, Runtime, StartError, StopReport};
use super::abi::{
    self, ABSENT, OK, PANICKED, PRESENT, REFUSED, STAGES, START_CONFIG_ENTRIES,
    START_CONFIG_RECORD, START_CONTAINED,
};
use super::{checks, configuration, tables};
use crate::net::ownership::{Shard, Tenure};
use crate::net::{ActiveSession, AdmissionRefusals, FetchReport, OutcomeCounts, SessionObserved};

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

/// Writes what `call` answers through `out` and returns the number it answers beside it, or returns the number `call` refuses with, with nothing written. An `out` that is null or off `T`'s alignment is refused ahead of `call`.
///
/// # Safety
///
/// `out` is null, off `T`'s alignment, which is refused ahead of `call` and of any write, or, where `call` answers, valid for the write of a `T`.
pub(super) unsafe fn answered<T>(out: *mut T, call: impl FnOnce() -> Result<(T, i32), i32>) -> i32 {
    if !checks::placed(out.cast_const()) {
        return REFUSED;
    }
    match call() {
        Ok((value, number)) => {
            // SAFETY: `out` is not null and stands on `T`'s alignment, and by the caller's contract it is valid for this write.
            unsafe { out.write(value) };
            number
        }
        Err(refused) => refused,
    }
}

/// [`answered`] for a call whose every answer returns [`OK`].
///
/// # Safety
///
/// As [`answered`].
pub(super) unsafe fn answer<T>(out: *mut T, call: impl FnOnce() -> Result<T, i32>) -> i32 {
    // SAFETY: the caller's contract.
    unsafe { answered(out, || call().map(|value| (value, OK))) }
}

/// The generation of the interface's ABI.
pub fn version() -> u32 {
    abi::VERSION
}

/// Starts the process's hosted client from the record at `config` and writes its runtime's token through `result`, or, for a start the hosted client returns as contained, the stages that start holds.
///
/// The process that calls this owns the runtime, as the hosted client's own start states it: every other process the service needs is created before this call, and from it until the process exits the process is not to be forked. A refusal ahead of any native step begins no such rule: each [`REFUSED`], [`START_CONFIG_RECORD`] and a configuration the handle refuses. A start that failed behind a native step, a stop that returned and a containment each leave the rule standing. Where the port's stop stays unproven behind a refused stage, or a step of the start's release passed the teardown watchdog's deadline, the hosted client's supervisor is asked to contain and the hosted start returns contained, with no join. This call then returns [`START_CONTAINED`] and writes through `result` the stages the start holds and no token; the supervisor may hold the start's polling thread for the life of the process. A start whose recorded network interface does not stand on `vfio-pci` or shows another device than an ENA by its PCI id, or whose function's `config` refuses its open, is refused under the mappings' number ahead of any native step. This call returns [`START_CONTAINED`] the same way where the hosted start ends at or behind its environment's native initialization with no stop of a port proven, unless its network function's bus mastering is shown off, by a clear that read back or by a read where the start wrote nothing, with no request of its own pending: that start's polling thread tells the containment and parks for good, behind at most one attempt at a notice on the error stream, and the hosted start returns contained. A hosted start whose environment's stage failed at or behind that initialization's call, and handed back no environment, returns contained whatever that read shows: no port of the start holds the function there, and no reset of it can be read back. That decision is the hosted start's alone, made inside its bring-up's release for a start that its registration or its port's attach refuses or whose environment a refused page hold left live and not ready, where it takes the function's reset read back as well and no read alone, and where its bring-up's call returns or unwinds for every other end: the boundary holds no thread of its own and reads no release for it. Behind either return the device may still reach memory the process hands back at its exit, so the process is to stay alive until the host or the device is confirmed contained from outside.
///
/// The places of the runtime's loans and kept completions, one for each entry, and the room of its slot are prepared ahead of the native bring-up, under the start's reservation: behind the hosted start's checks and its one reservation, by the call that won it, and ahead of the completion table, the polling thread and every stage. A preparation the allocator refuses keeps nothing and gives the reservation back, so the start is refused with no port started and the process's start unspent, under the number of `entries`. A start that finds the process's start taken returns ahead of the preparation.
///
/// Returns [`OK`]; [`REFUSED`] for a `config` that is null or off a word's alignment; [`START_CONFIG_RECORD`] for head words that are not the library's own, whatever else the call was passed; behind matching head words [`REFUSED`] for a null or misplaced `result`, for a `config` off the record's alignment and for a record no configuration can be formed from; the number of `entries` also where the places could not be reserved; [`START_CONTAINED`] for a start the hosted client returns as contained, with the stages it holds written and no token; else the start error's number. Anything but [`OK`] and [`START_CONTAINED`] wrote nothing. A stage's number that this returns says of this call that it did not enter native initialization, which is what the thread's and the arena's number say and what the environment's says where it refused ahead of that call, or that its network function's bus mastering read off with no request of its own pending: by a proven stop of the port, by the library's own clear read back, or by a read where the library made no write. The environment's number is returned on no such read where that initialization was entered and failed: that start returns [`START_CONTAINED`], whatever the initialization's log shows of a probe. It does not say whether the release kept memory.
///
/// NOT KEPT at one end, the end that the decision of 2027-01-02 names, "A hosted start whose native initialization was entered and failed ends contained, whatever its network function reads", for the "unless" above and for what a stage's number says: the hosted start claimed its function and entered native initialization; its probe ran or may have run, its environment stage returned no environment, no port showed control and no subsequent reset was read back. NOT KEPT here are safe leave on an earlier environment-stage refusal and the promised ordinary refusal when bus mastering reads off and Transactions Pending then reads clear. The changed linked start returns contained instead. Both promises remain owed; no obligation on a contained start is withdrawn. If this end cannot be ruled out, keep the process and its remaining memory alive until the host or the device is confirmed contained from outside. The return is not confirmation. The failed-client history comes from the code and a scripted card, not a run on a device.
///
/// # Safety
///
/// `config` is null, off a word's alignment, or points to a record whose two head words are readable and initialized; where those are the library's own size and version and `config` stands on the record's alignment, it points to a whole record whose every member is initialized, a pointer beside a count of zero among them; each of its lists and paths whose count or length is neither zero nor above its cap is null, off its element's alignment, or points to that count of initialized elements or bytes in one allocation, each slot's list of endpoints likewise, and its credential is null or points to 32 initialized bytes, and where it names the controller supervisor its endpoint's id is null or points to its length of initialized bytes; the record and what its pointers name, a slot's endpoints among them, stay allocated, and nothing writes them, while the call runs; `result` is null, off its record's alignment, which is refused ahead of any write, or, where the start comes up or is contained, valid for the write of a result.
///
/// # Panics
///
/// With a panic of the hosted start, the polling thread's own among them where it unwound during the bring-up: nothing was written and no token was given. An exported item runs this under [`guarded`], which returns [`PANICKED`] for it.
pub unsafe fn start(config: *const abi::Config, result: *mut abi::StartResult) -> i32 {
    // SAFETY: the caller's contract.
    unsafe { start_over(config, result, start_reserved, tables::prepare, launch) }
}

/// What the boundary's start watches on its polling thread: whether the environment's stage completed.
///
/// A C HOST READS WHY ITS ENVIRONMENT DID NOT START: the start's number for a refused environment stage carries no cause, and the native libraries' own lines of a failed initialization end in the log that stage keeps, which the hosted start writes nowhere. So where the start ends with its environment's stage not completed, the kept log is echoed to the stream the native libraries log to, and the polling thread then waits the destination's one bounded wait, where it polls no port: a host that reads the number has had the lines written to its error stream, where that stream drains, ahead of the call's return. A start whose environment's stage completed echoes nothing, at its refusal and at its stop alike: its log stays kept, as the hosted start keeps it.
#[derive(Default)]
struct Refused {
    environment: bool,
}

impl Observer for Refused {
    fn completed(&mut self, stage: bringup::Stage) {
        self.environment |= stage == bringup::Stage::Environment;
    }

    fn released(&mut self, native_log: Option<String>) {
        if let (false, Some(log)) = (self.environment, native_log) {
            crate::native::env::echo(&log);
            crate::native::log::written();
        }
    }
}

/// The boundary's observer of a start, [`Refused`], which stands in the rig of the boundary's start in the place of the public start's, which watches nothing.
pub(super) fn observer() -> Box<dyn Observer> {
    Box::new(Refused::default())
}

/// The second half of the boundary's start: the hosted start's own, over the process's native rig under the boundary's observer.
fn launch(held: HeldStart) -> Result<Runtime, StartError> {
    launched(held, |config| {
        native(config).map(|rig| Rig {
            observer: observer(),
            ..rig
        })
    })
}

/// [`start`] over the two halves of the hosted start the runtime comes from, `reserve` and `launch`, and over `prepare`, which makes the runtime's places between them: the public start's halves and the tables' own preparation, or the crate's own over the scripted stages.
///
/// THE PLACES STAND AHEAD OF THE NATIVE BRING-UP: `reserve` runs the hosted start's checks and takes its one reservation, and what it returns holds that reservation; `prepare` runs next, in the call that holds it, so a start that reads the process's start taken never reaches it; `launch` then builds the table, the shell and the thread and runs the stages. A `prepare` that gives nothing returns [`START_CONFIG_ENTRIES`] with `launch` not called, and what `reserve` returned is dropped there, which gives the reservation back.
///
/// # Safety
///
/// As [`start`].
pub(super) unsafe fn start_over<H>(
    config: *const abi::Config,
    result: *mut abi::StartResult,
    reserve: impl FnOnce(Config) -> Result<H, StartError>,
    prepare: impl FnOnce(u32) -> Option<tables::Places>,
    launch: impl FnOnce(H) -> Result<Runtime, StartError>,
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
        // SAFETY: both head words are the library's own and `config` stands on the record's alignment, so by the caller's contract it points to a whole record of this build's layout with every member initialized, whose lists, paths, credential and controller's endpoint id are readable as the build reads them.
        let config = unsafe { configuration::build(&*config) }.ok_or(REFUSED)?;
        let entries = config.entries;
        let held = match reserve(config) {
            Ok(held) => held,
            Err(error) => return unstarted(error),
        };
        let places = prepare(entries).ok_or(START_CONFIG_ENTRIES)?;
        match launch(held) {
            Ok(runtime) => {
                let result = abi::StartResult {
                    runtime: tables::admit(runtime, places),
                    held_present: ABSENT,
                    held_count: 0,
                    held: [0; STAGES],
                };
                Ok((result, OK))
            }
            Err(error) => unstarted(error),
        }
    };
    // SAFETY: the caller's contract.
    unsafe { answered(result, started) }
}

/// What a start that gave no runtime answers: a contained start its result, the stages it holds and the all-zero token, which names nothing, beside [`START_CONTAINED`]; every other error its number alone, with nothing to write.
fn unstarted(error: StartError) -> Result<(abi::StartResult, i32), i32> {
    let StartError::Contained { held } = error else {
        return Err(abi::start_error(&error));
    };
    let (held_count, held) = abi::held(held.into_iter());
    let result = abi::StartResult {
        runtime: abi::RuntimeToken {
            slot: 0,
            generation: 0,
        },
        held_present: PRESENT,
        held_count,
        held,
    };
    Ok((result, START_CONTAINED))
}

/// Stops the runtime `runtime` names, which spends the token, and writes what the stop left through `report`. The stop runs with the tables' lock released, and returns as [`Runtime::stop`] does: behind the release, or on the notice of a containment, with no release, in three cases: where the supervisor is asked to contain, behind an unproven stop of the port, where a step of the release passed the teardown watchdog's deadline or where a recovery of the port in place passed its own; where the polling thread parks for a network function in reach; and where a turn of the request driver unwound, while the stop waits or ahead of it, and the polling thread contained the runtime with no supervisor asked. A stop that returned on such a notice read no release: its report holds the containment's outcome, no release stage and, present, the stages the start completed, each of which counts as held; the token is spent, and the process is to stay alive until the host or the device is confirmed contained from outside. A stop that read its release writes those stages absent, and says what it left in the rest of the report alone: admission is closed; the requests that had no terminal were given the report's outcome, the stop's behind the port's proven stop and the containment's where the release shows none, which the stop then contained the runtime for; and what the process still holds follows the held stage, whether or not a handle was asked.
///
/// The token is spent ahead of the hosted stop, which is what closes admission, so a second stop is refused without a wait. A refused stop therefore does not show that admission has closed: only the stop that returned its report shows it, and a request admitted between the two reaches its one terminal by that stop.
///
/// Returns [`OK`], or [`REFUSED`] for a null or misplaced `report` and for a token that names no runtime, a stopped one among them.
///
/// # Safety
///
/// `report` is null, off its record's alignment, which is refused ahead of any write, or valid for the write of a report.
///
/// # Panics
///
/// With the polling thread's own panic, where it unwound, as [`Runtime::stop`] does: the token is spent, no report was written, a second stop is refused, and a handle given before still answers. An exported item runs this under [`guarded`], which returns [`PANICKED`] for it.
pub unsafe fn stop(runtime: abi::RuntimeToken, report: *mut abi::StopReport) -> i32 {
    let stopped = || {
        let runtime = tables::spend(runtime).ok_or(REFUSED)?;
        // The stages the start completed are read ahead of the stop, which consumes the runtime, and into this frame: a stop that returns on a containment's notice allocates nothing behind it, where a refused allocation would end the process the containment keeps.
        let completed = abi::held(runtime.stages().iter().map(|(stage, _)| *stage));
        let StopReport { outcome, release } = runtime.stop();
        // A stop that returned on a containment's notice gives no release: every stage the start completed then counts as held.
        let noticed = release.is_none();
        let (stages_count, stages) = match noticed {
            true => completed,
            false => (0, [0; STAGES]),
        };
        let held = release.and_then(Result::err).map(|held| held.stage);
        Ok(abi::StopReport {
            outcome_present: PRESENT,
            held_present: abi::presence(held.is_some()),
            held: held.map_or(0, abi::release_stage),
            stages_present: abi::presence(noticed),
            stages_count,
            stages,
            outcome: abi::outcome(outcome),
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
/// `handle` is null, off a token's alignment, which is refused ahead of any write, or valid for the write of a token.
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
/// `now_us` is null, off a `u64`'s alignment, which is refused ahead of any write, or valid for the write of a `u64`.
pub unsafe fn now_us(handle: abi::HandleToken, now_us: *mut u64) -> i32 {
    let read = || Ok(tables::resolve(handle).ok_or(REFUSED)?.now_us());
    // SAFETY: the caller's contract.
    unsafe { answer(now_us, read) }
}

/// Writes one snapshot of the runtime's counters through `record`, for a caller whose own size of the record is `size`. The call copies the handle's snapshot and leaves no note for the polling thread: the record maps none of the client port's members, so a call through the boundary asks no read of the port.
///
/// Returns [`OK`], or [`REFUSED`] for a `size` that is not the library's own size of the record, for a null or misplaced `record` and for a token that names no handle.
///
/// # Safety
///
/// `record` is null, off the record's alignment, which is refused ahead of any write, or, where `size` is the library's own size of the record, valid for the write of a record.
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
            &tables::resolve(handle).ok_or(REFUSED)?.counters_unnoted(),
        ))
    };
    // SAFETY: the caller's contract.
    unsafe { answer(record, read) }
}

/// Writes through `count` the count of the rows the runtime holds, one for each configured endpoint once a turn of the polling thread has finished and none until then, and, where `capacity` holds that many, one row for each endpoint through `rows`, in configuration order, for a caller whose own size of a row is `size`. With a smaller `capacity` it writes the count and no row. Each row is formed once, from the row the handle holds into the caller's record, under the lock of the turn's report and with no copy between; the call allocates nothing and leaves no note for the polling thread.
///
/// Returns [`OK`], or [`REFUSED`], with nothing written, for a `size` that is not the library's own size of a row, for a null or misplaced `count`, for a `rows` that is null or off a row's alignment beside a `capacity` above zero, and for a token that names no handle. A `capacity` of zero reads the count alone, whatever `rows` is.
///
/// # Safety
///
/// `count` is null, off a `u32`'s alignment, which is refused ahead of any write, or valid for the write of a `u32`. Where `size` is the library's own size of a row and `capacity` is above zero, `rows` is null, off a row's alignment, or valid for the write of `capacity` rows.
pub unsafe fn counters_peers(
    handle: abi::HandleToken,
    size: u32,
    rows: *mut abi::PeerRow,
    capacity: u32,
    count: *mut u32,
) -> i32 {
    let read = || {
        if !checks::sized::<abi::PeerRow>(size) {
            return Err(REFUSED);
        }
        // The caller's array is held to the rule of a list with no cap of its own: a capacity of zero reads nothing through `rows`, and any other needs a pointer that can hold a row.
        let room = checks::counted(rows.cast_const(), capacity, u32::MAX).ok_or(REFUSED)?;
        let handle = tables::resolve(handle).ok_or(REFUSED)?;
        // A REFUSAL WRITES NOTHING: no check stands behind this point.
        // SAFETY: where `room` is above zero, `rows` is not null and stands on a row's alignment, and by the caller's contract it is valid for the write of `capacity` rows, which `room` is. The rows the handle holds stand in the runtime's own storage, which is no memory of a caller's to write.
        Ok(handle.peers_with(|held| unsafe { written(held, rows, room) }))
    };
    // SAFETY: the caller's contract.
    unsafe { answer(count, read) }
}

/// Forms the record of each row of `held` through `rows`, in order, where `room` holds them all, and writes none where it does not; returns the count of `held` either way.
///
/// # Safety
///
/// Where `room` is above zero, `rows` is not null, stands on a row's alignment and is valid for the write of `room` rows, none of which `held` covers.
pub(super) unsafe fn written(held: &[PeerRow], rows: *mut abi::PeerRow, room: usize) -> u32 {
    if held.len() <= room {
        for (at, one) in held.iter().enumerate() {
            // SAFETY: `at` is below the count of `held`, which `room` holds, so by the caller's contract `rows.add(at)` stands on a row's alignment within the `room` rows and is valid for the write of this row.
            unsafe { rows.add(at).write(row(one)) };
        }
    }
    // A runtime holds one row for each client of its configuration, whose count the boundary's build holds under the lists' cap, so the count fits its word.
    u32::try_from(held.len()).unwrap_or(u32::MAX)
}

/// The record of `row`. Every member of the driver's row, of the observer's values and of the active session is named here with no rest pattern, so a later member of one stops the build until the record maps it.
pub(super) fn row(row: &PeerRow) -> abi::PeerRow {
    let PeerRow {
        slot,
        admitted,
        fault,
        session:
            SessionObserved {
                state,
                activations,
                active,
            },
        other_version: _,
    } = *row;
    let (owner_nonce, shard, generation, epoch, host) = match active {
        Some(ActiveSession {
            owner_nonce,
            shard,
            tenure:
                Tenure {
                    generation,
                    epoch,
                    host,
                },
        }) => (
            owner_nonce,
            shard.get(),
            generation.get(),
            epoch.get(),
            host.bytes(),
        ),
        None => ([0; 16], 0, 0, 0, [0; 16]),
    };
    abi::PeerRow {
        activations,
        tenure_generation: generation,
        slot,
        admitted: abi::admitted(admitted),
        fault_present: abi::presence(fault.is_some()),
        fault: fault.map_or(0, Shard::get),
        state: abi::session_state(state),
        active_present: abi::presence(active.is_some()),
        shard,
        tenure_epoch: epoch,
        owner_nonce,
        tenure_host: host,
    }
}

/// The record of `counters`. Every field of the handle's counters, of the engine's fetch report and of the request driver's counts of refused gets is named here with no rest pattern, so a later member of one stops the build until the record maps it or this pattern names it as one the record does not map. The pattern names and does not map the members that rulings on the contract's row of the counters keep out of the record, the client port's seven, the four behind them and the port's link, and the count of the polling thread's turns with the longest turn of the span a snapshot opened, for which the record has no member.
pub(super) fn snapshot(counters: &Counters) -> abi::CountersRecord {
    let Counters {
        fetch,
        refusals,
        entries_in_use,
        busy,
        late_results,
        strangers,
        // The datagrams received and the frames refused as too late: the record has no member for either.
        received: _,
        stale: _,
        // The client port's six counts and the instant of their read: the record maps none of the seven and has no member for them. A C mapping of them is a change of its own, with a test of the record's layout and of the exported symbols.
        bw_in_allowance_exceeded: _,
        bw_out_allowance_exceeded: _,
        pps_allowance_exceeded: _,
        conntrack_allowance_exceeded: _,
        linklocal_allowance_exceeded: _,
        rx_missed: _,
        port_read_us: _,
        // The request driver's failed polls with its last failure, and the client port's recoveries begun and those that left the link up: the record maps none of the four and has no member for them, and a C mapping of them is a change of its own, as for the seven.
        failed_polls: _,
        last_failure: _,
        port_resets: _,
        port_recoveries: _,
        // The client port's link: the record maps no link and has no member for one, and a C mapping of it is a change of its own, as for the seven.
        link: _,
        // The count of the polling thread's turns: the record does not map it and has no member for it.
        poll_turns: _,
        // The longest turn of the span a snapshot opened: the record does not map it and has no member for it, so the record's layout and the boundary's symbols stand.
        poll_longest_us: _,
        key_epoch,
        rekeys_decided,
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
        strangers,
        rekeys_decided,
        fetch_present: abi::presence(fetch.is_some()),
        refusals_present: abi::presence(refusals.is_some()),
        key_epoch,
    }
}
