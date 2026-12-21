//! The boundary's calls: over a runtime with no dataplane behind it, whose polling thread a case scripts, and over the hosted client's start that skips the native stages, the bring-up's scripted ones.
//!
//! A refusal leaves every byte of its out-parameter as the case stood it; a start refused at its head words reads those two words alone and calls no start; each start error has a number of its own; a stop spends its runtime once and the handle's calls stay behind it; and the counters' record holds each counter in the member of its name. No case writes the value of an enumerator or of a result: each reads it through the boundary's own names.

use std::convert::Infallible;
use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::super::config_tests::{self, config};
use super::super::handle::Shell;
use super::super::runtime::{Failure, Told, spawn};
use super::super::{Config, ConfigError, Counters, Outcome, Runtime, Stage, StartError};
use super::abi::{
    self, ABSENT, CountersRecord, HandleToken, OK, PANICKED, PRESENT, REFUSED, RuntimeToken,
    START_CONFIG_RECORD, START_STARTED, StartResult, StopReport, VERSION,
};
use super::configuration_tests::{Stated, stated};
use super::{calls, tables};
use crate::native::bringup::{self, Cause, Held, Release, ReleaseReport, ReleaseStage};
use crate::native::bringup_tests::{UP, hosted_start, process_latch};
use crate::net::driver::table::Table;
use crate::net::{AdmissionRefusals, FetchReport, OutcomeCounts};
use crate::storage::{EngineBudgetExceeded, PoolKind};

/// A value of `T` whose every byte is `0xA5`: what a case stands in an out-parameter ahead of a call, to read back that a refusal wrote nothing.
fn sentinel<T: Copy>() -> T {
    let mut value = MaybeUninit::<T>::uninit();
    // SAFETY: the cases ask for records of integers alone, which take every bit pattern, and the write fills the whole value.
    unsafe {
        value.as_mut_ptr().write_bytes(0xA5, 1);
        value.assume_init()
    }
}

/// The boundary's start over `start`, with `record` and `result` as a C caller passes them.
fn start_over(
    record: *const abi::Config,
    result: *mut StartResult,
    start: impl FnOnce(Config) -> Result<Runtime, StartError>,
) -> i32 {
    // SAFETY: each case passes a null pointer, a record whose pointers name storage the case holds, two head words that are not the library's own, or a pointer, a count or a length that the boundary refuses ahead of any read or write, which is the property under test.
    unsafe { calls::start_over(record, result, start) }
}

/// A start no refused record reaches.
fn unreached(_: Config) -> Result<Runtime, StartError> {
    panic!("a refused record calls no start")
}

/// A runtime with no dataplane behind it: its polling thread tells its starter at once, takes no request and, once admission closes, runs `at_close` and returns `release`.
fn bare(
    config: &Config,
    release: Release<Infallible>,
    at_close: impl FnOnce() + Send + 'static,
) -> Result<Runtime, StartError> {
    let shell = Shell::new(Table::new(config.entries, config.limits()));
    polled(shell, release, at_close)
}

/// [`bare`], over a shell the case made.
fn polled(
    shell: Arc<Shell>,
    release: Release<Infallible>,
    at_close: impl FnOnce() + Send + 'static,
) -> Result<Runtime, StartError> {
    spawn(shell, move |shell: &Shell, tell: &mpsc::Sender<Told>| {
        drop(tell.send(Ok(Vec::new())));
        let mut work = Vec::new();
        loop {
            let (now_us, closed) = shell.lock.drain(&mut work);
            if closed {
                at_close();
                return release;
            }
            shell.lock.idle(now_us + 1_000);
        }
    })
}

/// The release of a runtime whose port's stop was proven and nothing else ran.
fn proven() -> Release<Infallible> {
    Ok(ReleaseReport {
        stages: vec![ReleaseStage::PortStop],
    })
}

/// Starts a bare runtime that ends with `release` through the boundary, and returns its token.
fn started(release: Release<Infallible>) -> RuntimeToken {
    started_behind(release, || {})
}

/// [`started`], with `at_close` run on the polling thread once it has read the close of admission.
fn started_behind(
    release: Release<Infallible>,
    at_close: impl FnOnce() + Send + 'static,
) -> RuntimeToken {
    let stated = stated(&config());
    let mut result = sentinel::<StartResult>();
    let bare = |config: Config| bare(&config, release, at_close);
    let code = start_over(&stated.record, &mut result, bare);
    assert_eq!(code, OK, "the record of a valid configuration starts");
    result.runtime
}

fn stop(runtime: RuntimeToken, report: *mut StopReport) -> i32 {
    // SAFETY: each case passes a null pointer or a report of its own frame.
    unsafe { calls::stop(runtime, report) }
}

fn handle(runtime: RuntimeToken, handle: *mut HandleToken) -> i32 {
    // SAFETY: each case passes a null pointer or a token of its own frame.
    unsafe { calls::handle(runtime, handle) }
}

fn now_us(handle: HandleToken, now_us: *mut u64) -> i32 {
    // SAFETY: each case passes a null pointer or a word of its own frame.
    unsafe { calls::now_us(handle, now_us) }
}

fn counters(handle: HandleToken, size: u32, record: *mut CountersRecord) -> i32 {
    // SAFETY: each case passes a null pointer or a record of its own frame.
    unsafe { calls::counters(handle, size, record) }
}

/// The handle's token of `runtime`, which the boundary writes.
fn handle_of(runtime: RuntimeToken) -> HandleToken {
    let mut token = sentinel::<HandleToken>();
    assert_eq!(handle(runtime, &mut token), OK);
    token
}

/// The library's own size of the counters' record, as a C caller's `sizeof` gives it.
const COUNTERS: u32 = size_of::<CountersRecord>() as u32;

/// The guard returns its call's answer, and for a call that panics the type's own value: the panic result of a call that returns a code, zero for the version call. A start whose body panics returns that result through the guard and has written nothing.
#[test]
fn a_panic_inside_a_call_returns_the_guard_s_value_and_writes_nothing() {
    assert_eq!(calls::guarded(|| OK), OK);
    assert_eq!(calls::guarded(calls::version), VERSION);
    assert_eq!(
        calls::guarded(|| -> i32 { panic!("a planted panic") }),
        PANICKED
    );
    assert_eq!(calls::guarded(|| -> u32 { panic!("a planted panic") }), 0);
    let stated = stated(&config());
    let mut result = sentinel::<StartResult>();
    let panicking = |_| panic!("a start that panics");
    let code = calls::guarded(|| start_over(&stated.record, &mut result, panicking));
    assert_eq!(code, PANICKED);
    assert_eq!(result, sentinel());
}

/// The two head words alone, on an allocation of their eight bytes: a read of any other byte of the record is a read outside the allocation, which the interpreter lane reports.
#[repr(C, align(8))]
struct Head([u32; 2]);

/// The two head words on a word's alignment alone: they stand four bytes into an allocation of sixteen whose last four no value holds, so the record's own alignment refuses their address, and a read behind the second word is one the interpreter lane reports.
#[repr(C, align(8))]
struct Offset([u32; 3]);

/// A start whose size or version is not the library's own returns the record's start error, having read the two head words alone, called no start and written nothing. That error comes ahead of every other refusal: the same words on a word's alignment alone, beside no result and beside a misplaced one, return it too.
#[test]
fn a_start_at_another_size_or_version_reads_the_head_words_alone_and_writes_nothing() {
    let own = size_of::<abi::Config>() as u32;
    let others = [
        (own + 1, VERSION),
        (own - 1, VERSION),
        (0, VERSION),
        (own, VERSION + 1),
        (own, 0),
    ];
    for (size, version) in others {
        let head = Head([size, version]);
        let record: *const abi::Config = (&raw const head).cast();
        let mut result = sentinel::<StartResult>();
        let out: *mut StartResult = &mut result;
        let offset = Offset([0, size, version]);
        let words: *const u32 = (&raw const offset).cast();
        let outs = [
            (record, out),
            (words.wrapping_add(1).cast(), out),
            (record, std::ptr::null_mut()),
            (record, out.wrapping_byte_add(4)),
        ];
        for (record, out) in outs {
            let code = start_over(record, out, unreached);
            assert_eq!(code, START_CONFIG_RECORD, "size {size}, version {version}");
        }
        assert_eq!(result, sentinel(), "size {size}, version {version}");
    }
}

/// One record no configuration can be formed from: what it holds, and the change of a valid record that makes it.
type Unformed = (&'static str, fn(&mut Stated));

/// Each kind of argument the boundary refuses in a configuration record.
const UNFORMED: &[Unformed] = &[
    ("a null list of pools beside a count", |stated| {
        stated.record.pools = std::ptr::null();
    }),
    ("a list of pools off its alignment", |stated| {
        stated.record.pools = stated.record.pools.wrapping_byte_add(1);
    }),
    ("a count of pools above the cap", |stated| {
        stated.record.pools_count = abi::LIST_CAP + 1;
    }),
    ("a pool of the kind zero", |stated| {
        stated.pools[0].kind = 0;
        stated.record.pools = stated.pools.as_ptr();
    }),
    ("a pool of a kind behind the last", |stated| {
        stated.pools[0].kind = abi::pool_kind(PoolKind::Reservation) + 1;
        stated.record.pools = stated.pools.as_ptr();
    }),
    ("a null list of nodes beside a count", |stated| {
        stated.record.nodes = std::ptr::null();
    }),
    ("a node the mask cannot hold", |stated| {
        stated.nodes[0] = crate::storage::MAX_NODES as u32;
        stated.record.nodes = stated.nodes.as_ptr();
    }),
    ("a null list of peers beside a count", |stated| {
        stated.record.peers = std::ptr::null();
    }),
    ("a null list of clients beside a count", |stated| {
        stated.record.clients = std::ptr::null();
    }),
    ("a null hugepage directory beside a length", |stated| {
        stated.record.hugepage_dir = std::ptr::null();
    }),
    ("a hugepage directory above the cap", |stated| {
        stated.record.hugepage_dir_len = abi::PATH_CAP + 1;
    }),
    ("a null mappings path beside a length", |stated| {
        stated.record.mappings = std::ptr::null();
    }),
    ("a null credential", |stated| {
        stated.record.key = std::ptr::null();
    }),
    ("the page size zero", |stated| stated.record.page = 0),
    ("a page size behind the last", |stated| {
        stated.record.page = abi::page(crate::storage::HugepageSize::OneGiB) + 1;
    }),
    ("the no-IOMMU word zero", |stated| {
        stated.record.no_iommu = 0;
    }),
    ("a no-IOMMU word behind the last", |stated| {
        stated.record.no_iommu = abi::no_iommu(true) + 1;
    }),
];

/// A valid record's bytes four bytes into storage on the record's alignment: its head words are the library's own where they stand, and the record's alignment refuses their address.
#[repr(C, align(8))]
struct Shifted {
    _lead: u32,
    record: [u8; size_of::<abi::Config>()],
    _tail: u32,
}

/// Every argument of a start that the boundary refuses returns the refusal, calls no start and leaves the result as it stood: a record pointer that is null or off a word's alignment, a record with the library's own head words that stands off the record's alignment, a null or misplaced result, and each record no configuration can be formed from.
#[test]
fn every_refused_argument_of_a_start_calls_no_start_and_writes_nothing() {
    let valid = stated(&config());
    let record: *const abi::Config = &valid.record;
    let mut result = sentinel::<StartResult>();
    let out: *mut StartResult = &mut result;
    let mut shifted = Shifted {
        _lead: 0,
        record: [0; size_of::<abi::Config>()],
        _tail: 0,
    };
    // SAFETY: both stand in this frame, apart, each of the record's size; the copy moves bytes and reads none as a value.
    unsafe {
        record
            .cast::<u8>()
            .copy_to_nonoverlapping(shifted.record.as_mut_ptr(), shifted.record.len())
    };
    let misplaced = [
        (std::ptr::null(), out),
        (record.wrapping_byte_add(1), out),
        (shifted.record.as_ptr().cast(), out),
        (record, std::ptr::null_mut()),
        (record, out.wrapping_byte_add(4)),
    ];
    for (record, out) in misplaced {
        assert_eq!(start_over(record, out, unreached), REFUSED);
    }
    for (held, change) in UNFORMED {
        let mut unformed = stated(&config());
        change(&mut unformed);
        let code = start_over(&unformed.record, out, unreached);
        assert_eq!(code, REFUSED, "{held}");
    }
    assert_eq!(result, sentinel());
}

/// One scripted process: the latch its starts share, and the starts whose polling thread reached its stages.
struct Scripted {
    latch: &'static AtomicBool,
    reached: Arc<AtomicUsize>,
}

impl Scripted {
    fn new() -> Self {
        Self {
            latch: process_latch(),
            reached: Arc::default(),
        }
    }

    /// The hosted client's start over the bring-up's scripted stages, whose acquisition stage `fail` refuses.
    fn start(&self, config: Config, fail: Option<bringup::Stage>) -> Result<Runtime, StartError> {
        let reached = Arc::clone(&self.reached);
        let dataplane = config.dataplane.config();
        let sized = (dataplane.receive, dataplane.reserve);
        hosted_start(config, self.latch, move |script| {
            reached.fetch_add(1, Ordering::SeqCst);
            script.fail.set(fail);
            script.sized.set(Some(sized));
            Box::new(|_| {})
        })
    }
}

/// The number the boundary gives the handle's own refusal of `config`.
fn refusal_number(config: Config) -> i32 {
    let refused = config.validate().expect_err("the handle refuses the value");
    abi::start_error(&StartError::Config(refused))
}

/// Every kind of the three validators' refusals that the handle's `field` groups under a name, built directly: the kinds no bound of the handle's own table yields are among them.
fn grouped() -> Vec<ConfigError> {
    use crate::net::{EndpointConfigError as Endpoint, PacketPoolError as Packets};
    use crate::storage::BufferConfigError as Arena;
    let kind = PoolKind::PacketReceive;
    let arena = [
        Arena::EmptyNodeMask,
        Arena::NoPools,
        Arena::DuplicateKind(kind),
        Arena::ZeroCount(kind),
        Arena::ZeroBufferLen(kind),
        Arena::MisalignedBufferLen {
            kind,
            buffer_len: 1,
        },
        Arena::BackingOverflow,
        Arena::BackingTooLarge { backing_len: 1 },
    ];
    let packets = [
        Packets::Kind,
        Packets::Layout,
        Packets::Reserve,
        Packets::InUse,
    ];
    let endpoint = [
        Endpoint::NoPeers,
        Endpoint::RequestSlots,
        Endpoint::PeerRequests,
        Endpoint::MissingKind(kind),
        Endpoint::ReceiveRoom { data_room: 1 },
        Endpoint::Batch,
        Endpoint::Overflow,
    ];
    let endpoint = endpoint.into_iter().chain(packets.map(Endpoint::Receive));
    (arena.map(ConfigError::Arena).into_iter())
        .chain(endpoint.map(ConfigError::Endpoint))
        .collect()
}

/// Each start error has a number of its own. Every refusal of the handle's own table of bounds, and every kind of a validator's refusal that the handle groups under a name, takes the number of the field name the handle's `field` gives it: each of the 23 names has one number and no two names the same one. Each of the nineteen stages has one, and none of them is another kind's number or a result every call returns.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_start_error_has_a_number_of_its_own() {
    let mut numbers = std::collections::BTreeMap::new();
    let mut names = std::collections::BTreeMap::new();
    let bounds = config_tests::ROWS.iter().map(|row| {
        let mut refused = config();
        (row.change)(&mut refused);
        refused.validate().expect_err(row.bound)
    });
    for refused in bounds.chain(grouped()) {
        let name = refused.field();
        let number = abi::start_error(&StartError::Config(refused.clone()));
        let named = *numbers.entry(number).or_insert(name);
        assert_eq!(named, name, "{refused:?}: two names under {number}");
        let numbered = *names.entry(name).or_insert(number);
        assert_eq!(numbered, number, "{refused:?}: two numbers for {name}");
    }
    assert_eq!(names.len(), 23, "the field names the handle gives");
    let up = UP.map(Stage::Dataplane);
    let stages = [Stage::Thread, Stage::Memory, Stage::Driver];
    for stage in stages.into_iter().chain(up) {
        let number = abi::start_error(&refused_at(stage));
        let before = numbers.insert(number, "a stage");
        assert_eq!(before, None, "{stage:?} shares {number}");
    }
    for kind in [START_STARTED, START_CONFIG_RECORD, OK, REFUSED, PANICKED] {
        assert_eq!(numbers.insert(kind, "a kind"), None, "{kind} is used twice");
    }
    assert_eq!(abi::start_error(&StartError::Started), START_STARTED);
    assert_eq!(numbers.len(), 23 + 19 + 5);
}

/// A start error for a refusal at `stage`, with a cause and a release no number reads.
fn refused_at(stage: Stage) -> StartError {
    let cause = Failure::Budget(EngineBudgetExceeded {
        limit: 0,
        used: 0,
        requested: 1,
    });
    StartError::stage(stage, cause, Ok(ReleaseReport::default()), Vec::new())
}

/// Through the hosted client's start over the scripted stages: a record at another size reads as the record's error with no start called, a configuration the handle refuses as its field's number with no stage reached, and the corrected record then starts in the same process; a second start reads the started number; a refused stage reads its stage's number. Each refusal leaves the result as it stood, and the start that came up writes a token its stop then spends.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_start_returns_its_error_s_number_writes_nothing_and_the_corrected_record_starts() {
    let scene = Scripted::new();
    let start = |config| scene.start(config, None);
    let mut result = sentinel::<StartResult>();
    let mut resized = stated(&config());
    resized.record.size += 1;
    assert_eq!(
        start_over(&resized.record, &mut result, start),
        START_CONFIG_RECORD
    );
    let mut refused = config();
    refused.entries = 0;
    let number = refusal_number(refused.clone());
    let code = start_over(&stated(&refused).record, &mut result, start);
    assert_eq!(code, number, "the handle's refusal of its entries");
    assert_eq!(scene.reached.load(Ordering::SeqCst), 0, "no stage ran");
    assert_eq!(result, sentinel());

    let valid = stated(&config());
    assert_eq!(start_over(&valid.record, &mut result, start), OK);
    let runtime = result.runtime;
    assert_ne!(result, sentinel(), "the start wrote its runtime's token");
    let mut second = sentinel::<StartResult>();
    assert_eq!(start_over(&valid.record, &mut second, start), START_STARTED);
    assert_eq!(second, sentinel());

    // The counters through the boundary are the handle's own, the engine's two reports present once a turn has finished.
    let token = handle_of(runtime);
    let (mut record, mut now) = (sentinel::<CountersRecord>(), 0);
    assert_eq!(now_us(token, &mut now), OK);
    let give_up_us = now + 30_000_000;
    while record.fetch_present != PRESENT {
        assert_eq!(counters(token, COUNTERS, &mut record), OK);
        assert_eq!(now_us(token, &mut now), OK);
        assert!(now < give_up_us, "a turn finishes and leaves its report");
        std::thread::yield_now();
    }
    let own = tables::resolve(token).expect("the token names the handle");
    assert_eq!(record, calls::snapshot(&own.counters()));
    assert_eq!(record.refusals_present, PRESENT);

    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(runtime, &mut report), OK);
    let whole = StopReport {
        outcome_present: PRESENT,
        held_present: ABSENT,
        held: 0,
        outcome: abi::outcome(Outcome::Stopped),
    };
    assert_eq!(report, whole, "the release ran to its end");

    let failing = Scripted::new();
    let stage = bringup::Stage::PortStart;
    let failed = |config| failing.start(config, Some(stage));
    let number = abi::start_error(&refused_at(Stage::Dataplane(stage)));
    assert_eq!(start_over(&valid.record, &mut second, failed), number);
    assert_eq!(second, sentinel());
}

/// A stop spends its runtime once, and the handle's calls stay behind it. Ahead of the stop the runtime gives its handle's token, the same one at each call, and the clock read through that token stands between two reads of the handle's own clock; a stop with no report to write spends nothing. Behind the stop a second stop and a handle asked of the runtime are refused, each with nothing written, and the clock and the counters still answer through the token taken before, which names the table the handle keeps.
#[test]
fn a_stop_spends_its_runtime_once_and_the_handle_s_calls_stay_behind_it() {
    let runtime = started(proven());
    let token = handle_of(runtime);
    assert_eq!(handle_of(runtime), token);
    let direct = tables::resolve(token).expect("the token names the runtime's handle");
    let ahead = loop {
        let now_us = direct.now_us();
        if now_us > 0 {
            break now_us;
        }
        std::hint::spin_loop();
    };
    let mut before = 0;
    assert_eq!(now_us(token, &mut before), OK);
    let behind = direct.now_us();
    assert!(
        ahead <= before && before <= behind,
        "the clock is the handle's own: {ahead}, {before}, {behind}"
    );
    assert_eq!(stop(runtime, std::ptr::null_mut()), REFUSED);

    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(runtime, &mut report), OK);
    assert_eq!(report.outcome_present, PRESENT);
    assert_eq!(report.outcome, abi::outcome(Outcome::Stopped));
    assert_eq!((report.held_present, report.held), (ABSENT, 0));

    let mut again = sentinel::<StopReport>();
    assert_eq!(stop(runtime, &mut again), REFUSED);
    assert_eq!(again, sentinel());
    let mut asked = sentinel::<HandleToken>();
    assert_eq!(handle(runtime, &mut asked), REFUSED);
    assert_eq!(asked, sentinel());

    let mut after = 0;
    assert_eq!(now_us(token, &mut after), OK);
    assert!(before <= after, "the clock ran on: {before} then {after}");
    let mut record = sentinel::<CountersRecord>();
    assert_eq!(counters(token, COUNTERS, &mut record), OK);
    assert_eq!((record.entries_in_use, record.busy), (0, 0));
    assert_eq!(
        (record.fetch_present, record.refusals_present),
        (ABSENT, ABSENT),
        "no turn of an engine finished"
    );
}

/// A handle is kept from its first token, and nothing before it. Of two runtimes, one is stopped with no handle given and one with its handle's token taken: behind the two stops the first one's shell is gone, by the weak reference the case kept from its start, and a handle token forged from that runtime's numbers names nothing; the second one's shell stands, and its clock answers through the token.
#[test]
fn a_runtime_stopped_with_no_handle_given_keeps_nothing_behind_its_stop() {
    let mut shells = Vec::new();
    let mut started = || {
        let stated = stated(&config());
        let mut result = sentinel::<StartResult>();
        let start = |config: Config| {
            let shell = Shell::new(Table::new(config.entries, config.limits()));
            shells.push(Arc::downgrade(&shell));
            polled(shell, proven(), || {})
        };
        assert_eq!(start_over(&stated.record, &mut result, start), OK);
        result.runtime
    };
    let (unasked, asked) = (started(), started());
    let token = handle_of(asked);
    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(unasked, &mut report), OK);
    assert_eq!(stop(asked, &mut report), OK);
    assert!(
        shells[0].upgrade().is_none(),
        "no handle was given, so the stop dropped the shell"
    );
    assert!(
        shells[1].upgrade().is_some(),
        "a given handle keeps its shell"
    );
    let mut now = sentinel::<u64>();
    let forged = HandleToken {
        slot: unasked.slot,
        generation: unasked.generation,
    };
    assert_eq!(now_us(forged, &mut now), REFUSED);
    assert_eq!(now, sentinel::<u64>());
    assert_eq!(now_us(token, &mut now), OK);
}

/// A token that names nothing is refused by every call that takes one, with nothing written: the all-zero token, a slot no runtime holds, and a live runtime's slot at another generation. A null out-parameter is refused the same way.
#[test]
fn a_token_that_names_nothing_and_a_null_out_parameter_are_refused_with_nothing_written() {
    let runtime = started(proven());
    let token = handle_of(runtime);
    let strangers = [
        (0, 0),
        (u32::MAX, runtime.generation),
        (runtime.slot, runtime.generation + 1),
    ];
    for (slot, generation) in strangers {
        let (runtime, token) = (
            RuntimeToken { slot, generation },
            HandleToken { slot, generation },
        );
        let mut asked = sentinel::<HandleToken>();
        assert_eq!(handle(runtime, &mut asked), REFUSED);
        assert_eq!(asked, sentinel());
        let mut report = sentinel::<StopReport>();
        assert_eq!(stop(runtime, &mut report), REFUSED);
        assert_eq!(report, sentinel());
        let mut now = sentinel::<u64>();
        assert_eq!(now_us(token, &mut now), REFUSED);
        assert_eq!(now, sentinel::<u64>());
        let mut record = sentinel::<CountersRecord>();
        assert_eq!(counters(token, COUNTERS, &mut record), REFUSED);
        assert_eq!(record, sentinel());
    }
    assert_eq!(handle(runtime, std::ptr::null_mut()), REFUSED);
    assert_eq!(now_us(token, std::ptr::null_mut()), REFUSED);
    assert_eq!(counters(token, COUNTERS, std::ptr::null_mut()), REFUSED);
    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(runtime, &mut report), OK, "the runtime was not spent");
}

/// The counters' call at another size than the library's own writes nothing, one byte above, one below and zero alike, and the call at the library's own size then writes the snapshot.
#[test]
fn the_counters_call_at_another_size_writes_nothing_and_the_own_size_then_reads() {
    let runtime = started(proven());
    let token = handle_of(runtime);
    let mut record = sentinel::<CountersRecord>();
    for size in [COUNTERS + 1, COUNTERS - 1, 0] {
        assert_eq!(counters(token, size, &mut record), REFUSED, "size {size}");
        assert_eq!(record, sentinel(), "size {size}");
    }
    assert_eq!(counters(token, COUNTERS, &mut record), OK);
    assert_ne!(record, sentinel());
    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(runtime, &mut report), OK);
}

/// A stop's report states what the release left. A release that ran no port stop gives no outcome and holds nothing; a release held at a stage behind the registration's undo, which shows the port's stop proven, gives the stop's outcome and names the stage it is held at. Each stage a release can be held at has a number of its own, and none is zero, so the report names one stage.
#[test]
fn a_stop_s_report_states_an_unproven_stop_and_a_held_stage() {
    let mut report = sentinel::<StopReport>();
    let unproven = started(Ok(ReleaseReport::default()));
    assert_eq!(stop(unproven, &mut report), OK);
    let nothing = StopReport {
        outcome_present: ABSENT,
        held_present: ABSENT,
        held: 0,
        outcome: 0,
    };
    assert_eq!(report, nothing);

    let held = started(Err(Held {
        stage: ReleaseStage::PortClose,
        cause: Cause::Expired,
        ran: vec![ReleaseStage::PortStop, ReleaseStage::Undo],
    }));
    assert_eq!(stop(held, &mut report), OK);
    let at_the_close = StopReport {
        outcome_present: PRESENT,
        held_present: PRESENT,
        held: abi::release_stage(ReleaseStage::PortClose),
        outcome: abi::outcome(Outcome::Stopped),
    };
    assert_eq!(report, at_the_close);

    let stages = [
        ReleaseStage::PortBack,
        ReleaseStage::CallerStop,
        ReleaseStage::PortStop,
        ReleaseStage::ReceivePool,
        ReleaseStage::HeaderPool,
        ReleaseStage::PayloadPool,
        ReleaseStage::Undo,
        ReleaseStage::PortClose,
        ReleaseStage::CallerDetach,
        ReleaseStage::EnvironmentFinish,
        ReleaseStage::ViewDrop,
        ReleaseStage::ArenaRelease,
    ];
    let numbers: std::collections::BTreeSet<u32> =
        stages.into_iter().map(abi::release_stage).collect();
    assert_eq!(numbers.len(), stages.len(), "two stages share a number");
    assert!(!numbers.contains(&0), "zero numbers no stage");
}

/// The time a wake of another thread must arrive within.
const PROMPT: Duration = Duration::from_secs(30);

/// The tables' lock is not held across a stop. One thread's stop waits on a polling thread that has read the close of admission and does not return; meanwhile the clock and the counters answer on another thread through the handle's token. A stop that ran under the lock would keep both waiting until the polling thread returned.
#[test]
fn the_clock_and_the_counters_answer_while_a_stop_waits_on_its_thread() {
    let (closed, at_close) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let runtime = started_behind(proven(), move || {
        let _ = closed.send(());
        // The wait ends at the case's send, or where the case unwinds and drops its end.
        let _ = released.recv();
    });
    let token = handle_of(runtime);
    let stopping = thread::spawn(move || stop(runtime, &mut sentinel::<StopReport>()));
    (at_close.recv_timeout(PROMPT)).expect("the stop closed admission and waits on its thread");

    let (answer, answered) = mpsc::channel();
    let reading = thread::spawn(move || {
        let (mut now, mut record) = (0, sentinel::<CountersRecord>());
        let codes = (
            now_us(token, &mut now),
            counters(token, COUNTERS, &mut record),
        );
        let _ = answer.send(codes);
    });
    let codes = answered.recv_timeout(PROMPT);
    let _ = release.send(());
    assert_eq!(codes, Ok((OK, OK)), "both answered while the stop waited");
    assert_eq!(stopping.join().expect("the stopping thread ends"), OK);
    reading.join().expect("the reading thread ends");
}

/// The counters' record holds each counter in the member of its name: every counter of the handle and of the engine's two reports holds a number no other holds, and the record holds that number under the same name. Absent reports read absent, by the presence member's own value and never by a zero.
#[test]
fn a_snapshot_holds_each_counter_in_the_member_of_its_name() {
    let counters = Counters {
        fetch: Some(FetchReport {
            get_retries: 4,
            ack_retries: 5,
            gap_acks: 6,
            parked_answers: 7,
            reordered: 8,
            dropped: 9,
            data_pressure: 10,
            outcomes: OutcomeCounts {
                complete: 11,
                missing: 12,
                pressure: 13,
                failed: 14,
                incomplete: 15,
                timed_out: 16,
                cancelled: 17,
                session_ended: 18,
            },
            gets_per_datagram: std::array::from_fn(|at| 100 + at as u64),
            first_send_us: 19,
            first_sends: std::array::from_fn(|at| 200 + at as u64),
        }),
        refusals: Some(AdmissionRefusals {
            no_session: 20,
            receive_pressure: 21,
            request_pressure: 22,
            unrouted: 23,
        }),
        entries_in_use: 1,
        busy: 2,
        late_results: 3,
    };
    let record = CountersRecord {
        entries_in_use: 1,
        busy: 2,
        late_results: 3,
        fetch_get_retries: 4,
        fetch_ack_retries: 5,
        fetch_gap_acks: 6,
        fetch_parked_answers: 7,
        fetch_reordered: 8,
        fetch_dropped: 9,
        fetch_data_pressure: 10,
        fetch_complete: 11,
        fetch_missing: 12,
        fetch_pressure: 13,
        fetch_failed: 14,
        fetch_incomplete: 15,
        fetch_timed_out: 16,
        fetch_cancelled: 17,
        fetch_session_ended: 18,
        fetch_gets_per_datagram: [100, 101, 102, 103, 104, 105, 106, 107],
        fetch_first_send_us: 19,
        fetch_first_sends: std::array::from_fn(|at| 200 + at as u64),
        refusals_no_session: 20,
        refusals_receive_pressure: 21,
        refusals_request_pressure: 22,
        refusals_unrouted: 23,
        fetch_present: PRESENT,
        refusals_present: PRESENT,
    };
    assert_eq!(calls::snapshot(&counters), record);

    let quiet = Counters {
        fetch: None,
        refusals: None,
        ..counters
    };
    let record = calls::snapshot(&quiet);
    assert_eq!(
        (record.fetch_present, record.refusals_present),
        (ABSENT, ABSENT)
    );
    assert_eq!(
        (record.entries_in_use, record.busy, record.late_results),
        (1, 2, 3)
    );
}
