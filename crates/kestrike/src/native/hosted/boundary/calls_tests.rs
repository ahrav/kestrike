//! The boundary's calls: over a runtime with no dataplane behind it, whose polling thread a case scripts, and over the hosted client's start that skips the native stages, the bring-up's scripted ones.
//!
//! A refusal leaves every byte of its out-parameter as the case stood it; a start refused at its head words reads those two words alone and calls no start; each start error has a number of its own; a start whose places are refused returns the number of `entries` unspent, ahead of every native step; a refused stage returns its number whatever release stands behind it, and a start whose hosted start ends with its network function in reach returns the contained start's number and writes the stages it holds and no token, with that start's polling thread parked behind the notice of the function's state; a contained start writes the same from either half of the hosted start, and a stop that returned on a containment's notice writes its report at once, with the stages the start completed; a stop spends its runtime once and the handle's calls stay behind it; and the counters' record holds each counter in the member of its name. No case but one writes the value of an enumerator or of a result: each reads it through the boundary's own names, and the case of the refused places writes the number its property is.

use std::convert::Infallible;
use std::mem::MaybeUninit;
use std::os::fd::AsFd;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::super::config_tests::{self, config};
use super::super::handle::Shell;
use super::super::handle_tests::quiet;
use super::super::runtime::{Failure, reserved, spawn};
use super::super::{
    Config, ConfigError, Counters, KeyFunction, Outcome, PeerRow, Runtime, Stage, StartError,
    Supervision,
};
use super::abi::{
    self, ABSENT, CountersRecord, HandleToken, OK, PANICKED, PRESENT, REFUSED, RuntimeToken,
    START_CONFIG_RECORD, START_CONTAINED, START_STARTED, StartResult, StopReport, VERSION,
};
use super::configuration_tests::{Stated, stated};
use super::{calls, tables};
use crate::failover::identity::Exhid;
use crate::native::Link;
use crate::native::bringup::{self, Cause, Held, Release, ReleaseReport, ReleaseStage};
use crate::native::bringup_tests::{
    Plant, Script, UP, hosted_start, hosted_start_under, process_latch, run_in_scratch,
};
use crate::native::env::Reservation;
use crate::native::hosted_tests::QUIET;
use crate::net::driver::table::{Table, Work};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration, Tenure};
use crate::net::{
    ActiveSession, AdmissionRefusals, FetchReport, OutcomeCounts, SessionObserved, SessionState,
};
use crate::storage::{EngineBudgetExceeded, PoolKind};

/// The out-records and words of the calls: integers and raw pointers alone, so every bit pattern is a value of each. The cases build a sentinel of no other type, and read through no pointer of one.
///
/// # Safety
///
/// Every bit pattern is a value of the type, the bytes of `0xA5` that [`sentinel`] fills it with among them: its members are integers and raw pointers alone, in a record or an array, with no member of fewer values than its bits.
pub(super) unsafe trait Plain: Copy {}
// SAFETY: an integer.
unsafe impl Plain for u64 {}
// SAFETY: a runtime's token of two integers, two integers and an array of integers.
unsafe impl Plain for StartResult {}
// SAFETY: integers and an array of integers.
unsafe impl Plain for StopReport {}
// SAFETY: two integers.
unsafe impl Plain for HandleToken {}
// SAFETY: integers and arrays of integers.
unsafe impl Plain for CountersRecord {}
// SAFETY: integers and arrays of bytes.
unsafe impl Plain for abi::PeerRow {}
// SAFETY: an integer.
unsafe impl Plain for u32 {}

/// A value of `T` whose every byte is `0xA5`: what a case stands in an out-parameter that a call is to write.
pub(super) fn sentinel<T: Plain>() -> T {
    let mut value = MaybeUninit::<T>::uninit();
    // SAFETY: a `Plain` type takes every bit pattern, and the write fills the whole value.
    unsafe {
        value.as_mut_ptr().write_bytes(0xA5, 1);
        value.assume_init()
    }
}

/// Storage a `T` fits in, with every byte at `0xA5`, the bytes between a `T`'s members among them: what a case passes as the out-parameter of a call that is to write nothing, read back byte for byte. It stands on the heap as whole words, so no move of this value copies it as a `T`, which would leave the bytes between the members without a value. A whole `T` written there, as a refusal must not, leaves those bytes so, which the interpreter lane reports at the read.
struct Untouched<T: Plain>(Vec<u64>, std::marker::PhantomData<T>);

/// A word of [`Untouched`] as it is made.
const UNTOUCHED: u64 = 0xA5A5_A5A5_A5A5_A5A5;

impl<T: Plain> Untouched<T> {
    fn new() -> Self {
        assert!(align_of::<T>() <= align_of::<u64>());
        let words = size_of::<T>().div_ceil(size_of::<u64>());
        Self(vec![UNTOUCHED; words], std::marker::PhantomData)
    }

    /// The storage as a call's out-parameter.
    fn out(&mut self) -> *mut T {
        self.0.as_mut_ptr().cast()
    }

    /// Whether every byte stands as [`new`](Self::new) made it.
    fn untouched(&self) -> bool {
        self.0.iter().all(|&word| word == UNTOUCHED)
    }

    /// What a call wrote there, or `None` where the `T` reads as [`new`](Self::new) made it. The read is a `T`'s own, which takes none of the bytes between its members: a call that wrote a whole `T` left those without a value.
    fn written(&self) -> Option<T>
    where
        T: PartialEq,
    {
        // SAFETY: the storage holds the bytes of a `T` on its alignment, and every bit pattern is a value of a `Plain` type.
        let value = unsafe { self.0.as_ptr().cast::<T>().read() };
        (value != sentinel()).then_some(value)
    }
}

/// The boundary's start over `start`, with `record` and `result` as a C caller passes them. `start` stands in the place of the hosted start's first half and gives its runtime whole, so a case's scripted start runs ahead of the places' own preparation and a record it refuses reaches no preparation; nothing is left to launch.
fn start_over(
    record: *const abi::Config,
    result: *mut StartResult,
    start: impl FnOnce(Config) -> Result<Runtime, StartError>,
) -> i32 {
    // SAFETY: each case passes a null pointer, a record whose pointers name storage the case holds, two head words that are not the library's own, or a pointer, a count or a length that the boundary refuses ahead of any read or write, which is the property under test.
    unsafe { calls::start_over(record, result, start, tables::prepare, Ok) }
}

/// A start no refused record reaches.
fn unreached(_: Config) -> Result<Runtime, StartError> {
    panic!("a refused record calls no start")
}

/// A runtime with no dataplane behind it: its polling thread tells its starter at once and turns until admission closes, handing each turn's work and time to `turn`; it then runs `at_close` and returns `release`.
fn bare(
    config: &Config,
    release: Release<Infallible>,
    turn: impl FnMut(&Shell, &mut Vec<Work>, u64) + Send + 'static,
    at_close: impl FnOnce() + Send + 'static,
) -> Result<Runtime, StartError> {
    let shell = Shell::new(
        Table::new(config.entries, config.limits()),
        config.clients.len(),
    );
    polled(shell, release, turn, at_close)
}

/// [`bare`], over a shell the case made.
fn polled(
    shell: Arc<Shell>,
    release: Release<Infallible>,
    turn: impl FnMut(&Shell, &mut Vec<Work>, u64) + Send + 'static,
    at_close: impl FnOnce() + Send + 'static,
) -> Result<Runtime, StartError> {
    polled_behind(shell, Vec::new(), release, turn, at_close)
}

/// [`polled`], whose start tells `completed` as the bring-up's stages it completed, each with its time.
fn polled_behind(
    shell: Arc<Shell>,
    completed: Vec<(bringup::Stage, u64)>,
    release: Release<Infallible>,
    mut turn: impl FnMut(&Shell, &mut Vec<Work>, u64) + Send + 'static,
    at_close: impl FnOnce() + Send + 'static,
) -> Result<Runtime, StartError> {
    spawn(shell, move |shell, tell| {
        tell.send(Ok(completed));
        let mut work = Vec::new();
        loop {
            let (now_us, closed) = shell.lock.drain(&mut work);
            turn(shell, &mut work, now_us);
            if closed {
                at_close();
                return release;
            }
            shell.lock.idle(now_us + 1_000);
        }
    })
}

/// The release of a runtime whose port's stop was proven and nothing else ran.
pub(super) fn proven() -> Release<Infallible> {
    Ok(ReleaseReport {
        stages: vec![ReleaseStage::PortStop],
    })
}

/// Starts a bare runtime that ends with `release` through the boundary, and returns its token.
fn started(release: Release<Infallible>) -> RuntimeToken {
    started_behind(release, || {})
}

/// [`started`], with `at_close` run on the polling thread once it has read the close of admission. The polling thread answers no request.
fn started_behind(
    release: Release<Infallible>,
    at_close: impl FnOnce() + Send + 'static,
) -> RuntimeToken {
    started_over(&config(), release, |_, _, _| {}, at_close)
}

/// Starts a bare runtime of `config` through the boundary, whose polling thread hands each turn's work to `turn`, and returns its token.
pub(super) fn started_over(
    config: &Config,
    release: Release<Infallible>,
    turn: impl FnMut(&Shell, &mut Vec<Work>, u64) + Send + 'static,
    at_close: impl FnOnce() + Send + 'static,
) -> RuntimeToken {
    let stated = stated(config);
    let mut result = sentinel::<StartResult>();
    let bare = |config: Config| bare(&config, release, turn, at_close);
    let code = start_over(&stated.record, &mut result, bare);
    assert_eq!(code, OK, "the record of a valid configuration starts");
    result.runtime
}

pub(super) fn stop(runtime: RuntimeToken, report: *mut StopReport) -> i32 {
    // SAFETY: each case passes a null pointer or a report of its own frame.
    unsafe { calls::stop(runtime, report) }
}

fn handle(runtime: RuntimeToken, handle: *mut HandleToken) -> i32 {
    // SAFETY: each case passes a null pointer or a token of its own frame.
    unsafe { calls::handle(runtime, handle) }
}

pub(super) fn now_us(handle: HandleToken, now_us: *mut u64) -> i32 {
    // SAFETY: each case passes a null pointer or a word of its own frame.
    unsafe { calls::now_us(handle, now_us) }
}

pub(super) fn counters(handle: HandleToken, size: u32, record: *mut CountersRecord) -> i32 {
    // SAFETY: each case passes a null pointer or a record of its own frame.
    unsafe { calls::counters(handle, size, record) }
}

/// The handle's token of `runtime`, which the boundary writes.
pub(super) fn handle_of(runtime: RuntimeToken) -> HandleToken {
    let mut token = sentinel::<HandleToken>();
    assert_eq!(handle(runtime, &mut token), OK);
    token
}

/// The library's own size of the counters' record, as a C caller's `sizeof` gives it.
pub(super) const COUNTERS: u32 = size_of::<CountersRecord>() as u32;

/// A panic's payload that panics again where it is dropped, and counts its drops.
struct Bomb(Arc<AtomicUsize>);

impl Drop for Bomb {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
        panic!("a payload whose own drop panics");
    }
}

/// The guard returns its call's answer, and for a call that panics the type's own value: the panic result of a call that returns a code, zero for the version call. A start whose body panics returns that result through the guard and has written nothing. A payload that panics again in its own drop is dropped once, inside the guard: the second panic reaches no caller.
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
    let mut result = Untouched::<StartResult>::new();
    let panicking = |_| panic!("a start that panics");
    let code = calls::guarded(|| start_over(&stated.record, result.out(), panicking));
    assert_eq!(code, PANICKED);
    assert!(result.untouched());

    let drops = Arc::new(AtomicUsize::new(0));
    let bomb = Bomb(Arc::clone(&drops));
    let code = calls::guarded(move || -> i32 { std::panic::panic_any(bomb) });
    assert_eq!((code, drops.load(Ordering::SeqCst)), (PANICKED, 1));
    let bomb = Bomb(Arc::clone(&drops));
    let panicking = move |_| std::panic::panic_any(bomb);
    let code = calls::guarded(|| start_over(&stated.record, result.out(), panicking));
    assert_eq!((code, drops.load(Ordering::SeqCst)), (PANICKED, 2));
    assert!(result.untouched());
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
        // The pair a caller built against the earlier header writes: the record's size did not move with the version.
        (own, VERSION - 1),
        (own, 0),
    ];
    for (size, version) in others {
        let head = Head([size, version]);
        let record: *const abi::Config = (&raw const head).cast();
        let mut result = Untouched::<StartResult>::new();
        let out = result.out();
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
        assert!(result.untouched(), "size {size}, version {version}");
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
        stated.pools[0].kind = abi::pool_kind(PoolKind::ReceiveSmall) + 1;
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
    ("a null list of slots beside a count", |stated| {
        stated.record.slots = std::ptr::null();
    }),
    ("a slot's null list of endpoints beside a count", |stated| {
        stated.slots[0].endpoints = std::ptr::null();
        stated.record.slots = stated.slots.as_ptr();
    }),
    ("a slot's count of endpoints above the cap", |stated| {
        stated.slots[0].endpoints_count = abi::LIST_CAP + 1;
        stated.record.slots = stated.slots.as_ptr();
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
    ("the key function zero", |stated| {
        stated.record.key_function = 0;
    }),
    ("a key function behind the last", |stated| {
        stated.record.key_function = abi::key_function(KeyFunction::KeyNumber) + 1;
    }),
    ("the supervisor zero", |stated| {
        stated.record.supervisor = 0;
    }),
    ("a supervisor behind the set of two", |stated| {
        stated.record.supervisor = abi::supervisor(&Supervision::Parking) + 2;
    }),
    ("a controller's null endpoint beside a length", |stated| {
        controlled(stated, std::ptr::null(), 1);
    }),
    ("a controller's endpoint above the cap", |stated| {
        controlled(stated, b"id".as_ptr(), abi::PATH_CAP + 1);
    }),
    ("a controller's endpoint that is no UTF-8", |stated| {
        controlled(stated, b"\xFF".as_ptr(), 1);
    }),
];

/// Names the controller supervisor in `stated`, the other member of the set of two, with an endpoint's id of `len` bytes at `id`. Each record the cases make with it is refused for the id, ahead of the read of a descriptor.
fn controlled(stated: &mut Stated, id: *const u8, len: u32) {
    stated.record.supervisor = abi::supervisor(&Supervision::Parking) + 1;
    (
        stated.record.controller_endpoint,
        stated.record.controller_endpoint_len,
    ) = (id, len);
}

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
    let mut result = Untouched::<StartResult>::new();
    let out = result.out();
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
    assert!(result.untouched());
}

/// One scripted process: the latch its starts share, the starts whose polling thread reached its stages, and the calls of its starts' reserve.
struct Scripted {
    latch: &'static AtomicBool,
    reached: Arc<AtomicUsize>,
    /// The calls of the reserve a start of this process is given, each counted ahead of its take of the latch.
    reserves: Arc<AtomicUsize>,
}

impl Scripted {
    fn new() -> Self {
        Self {
            latch: process_latch(),
            reached: Arc::default(),
            reserves: Arc::default(),
        }
    }

    /// The reserve of one start of this process: it counts its call and then takes the process's latch.
    fn reserve(&self) -> impl FnOnce() -> Option<Reservation<'static>> + use<> {
        let (latch, reserves) = (self.latch, Arc::clone(&self.reserves));
        move || {
            reserves.fetch_add(1, Ordering::SeqCst);
            Reservation::of(latch)
        }
    }

    /// The calls of the reserve and the starts whose polling thread reached its stages, so far.
    fn counts(&self) -> (usize, usize) {
        let reserves = self.reserves.load(Ordering::SeqCst);
        (reserves, self.reached.load(Ordering::SeqCst))
    }

    /// The hosted client's start over the bring-up's scripted stages, whose acquisition stage `fail` refuses.
    fn start(&self, config: Config, fail: Option<bringup::Stage>) -> Result<Runtime, StartError> {
        let reached = Arc::clone(&self.reached);
        let dataplane = config.dataplane.config();
        let sized = (dataplane.receive, dataplane.reserve);
        hosted_start_under(config, self.latch, self.reserve(), move |script| {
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
        Endpoint::Ring {
            reserve: 1,
            ring: 1,
            batch: 1,
        },
        Endpoint::Overflow,
    ];
    let endpoint = endpoint.into_iter().chain(packets.map(Endpoint::Receive));
    // Each match names every kind of its validator with no catch-all arm, so a later kind stops the cases' build until the lists above hold it.
    for kind in &arena {
        match kind {
            Arena::EmptyNodeMask
            | Arena::NoPools
            | Arena::DuplicateKind(_)
            | Arena::ZeroCount(_)
            | Arena::ZeroBufferLen(_)
            | Arena::MisalignedBufferLen { .. }
            | Arena::BackingOverflow
            | Arena::BackingTooLarge { .. } => {}
        }
    }
    for kind in &packets {
        match kind {
            Packets::Kind | Packets::Layout | Packets::Reserve | Packets::InUse => {}
        }
    }
    let endpoint: Vec<Endpoint> = endpoint.collect();
    for kind in &endpoint {
        match kind {
            Endpoint::NoPeers
            | Endpoint::RequestSlots
            | Endpoint::PeerRequests
            | Endpoint::MissingKind(_)
            | Endpoint::ReceiveRoom { .. }
            | Endpoint::Batch
            | Endpoint::Ring { .. }
            | Endpoint::Overflow
            | Endpoint::Receive(_) => {}
        }
    }
    (arena.map(ConfigError::Arena).into_iter())
        .chain(endpoint.into_iter().map(ConfigError::Endpoint))
        .collect()
}

/// Each enumeration a caller passes in reads back as the member its number names: every pool kind, both page sizes, both no-IOMMU stands and the key function go through the numbering and back, each number is one no other member holds, and none is zero. The word behind the last member's, and zero, read as no member. Of the supervisors the parking one reads back here, and zero as none; the controller one, whose value holds two open files, reads back in the case of its channel.
#[test]
fn each_member_a_caller_passes_in_reads_back_from_its_own_number() {
    use crate::storage::HugepageSize;
    let pages = [HugepageSize::TwoMiB, HugepageSize::OneGiB];
    // Names every page size with no catch-all arm, so a later size stops the cases' build until the list above holds it.
    for size in pages {
        match size {
            HugepageSize::TwoMiB | HugepageSize::OneGiB => {}
        }
    }
    let kinds: Vec<u32> = PoolKind::ALL.into_iter().map(abi::pool_kind).collect();
    for (kind, &number) in PoolKind::ALL.into_iter().zip(&kinds) {
        assert_eq!(abi::pool_kind_of(number), Some(kind));
    }
    let sizes = pages.map(abi::page);
    for (size, number) in pages.into_iter().zip(sizes) {
        assert_eq!(abi::page_of(number), Some(size));
    }
    let stands = [false, true].map(abi::no_iommu);
    for (allowed, number) in [false, true].into_iter().zip(stands) {
        assert_eq!(abi::no_iommu_of(number), Some(allowed));
    }
    // Names every key function with no catch-all arm, so a later member stops the cases' build until the list holds it.
    let functions = [KeyFunction::KeyNumber];
    for function in functions {
        match function {
            KeyFunction::KeyNumber => {}
        }
    }
    let named = functions.map(abi::key_function);
    for (function, number) in functions.into_iter().zip(named) {
        assert_eq!(abi::key_function_of(number), Some(function));
    }
    let parking = abi::supervisor(&Supervision::Parking);
    assert_eq!(abi::supervisor_of(parking), Some(false));
    assert_ne!(parking, 0, "zero numbers no supervisor");
    for numbers in [&kinds[..], &sizes[..], &stands[..], &named[..]] {
        let distinct: std::collections::BTreeSet<u32> = numbers.iter().copied().collect();
        assert_eq!(distinct.len(), numbers.len(), "two members share a number");
        assert!(!distinct.contains(&0), "zero numbers no member");
    }
    let behind = |numbers: &[u32]| numbers.iter().max().expect("a member") + 1;
    assert_eq!(abi::pool_kind_of(behind(&kinds)), None);
    assert_eq!(abi::page_of(behind(&sizes)), None);
    assert_eq!(abi::no_iommu_of(behind(&stands)), None);
    assert_eq!(abi::key_function_of(behind(&named)), None);
    assert_eq!(abi::pool_kind_of(0), None);
    assert_eq!(abi::page_of(0), None);
    assert_eq!(abi::no_iommu_of(0), None);
    assert_eq!(abi::key_function_of(0), None);
    assert_eq!(abi::supervisor_of(0), None);
}

/// Each bound of the handle's own table, stated as a C record: the start returns the number of the field the handle's own check of the same value names, and writes nothing. The record's build judges no value, so the refusal a C caller reads is the handle's.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_refused_field_of_a_record_returns_the_handle_s_number_for_it_and_writes_nothing() {
    for row in config_tests::ROWS.iter() {
        let mut refused = config();
        (row.change)(&mut refused);
        let number = refusal_number(refused.clone());
        let record = stated(&refused);
        let mut result = Untouched::<StartResult>::new();
        let checked = |built: Config| -> Result<Runtime, StartError> {
            let refusal = built.validate().expect_err(row.bound);
            Err(StartError::Config(refusal))
        };
        let code = start_over(&record.record, result.out(), checked);
        assert_eq!(code, number, "{}", row.bound);
        assert!(result.untouched(), "{}", row.bound);
    }
}

/// The number of `entries` among the start errors, as `kestrike.h` writes it: a start whose places are refused is to return this number and no other.
#[cfg(debug_assertions)]
const ENTRIES: i32 = 122;

/// A start whose places the allocator refuses returns the number of `entries`, which is the number of the handle's own refusal of that field, with its out-parameter untouched and its launch not called: no table, no shell, no polling thread and no stage stands behind it. The reservation is given back, so the next start on the same latch comes up. A start that then finds the process's start taken returns the taken start's number and never reaches the preparation. The refusal is the test allocator's scripted one, armed where the start calls the preparation, and it met the preparation's first reservation; the reserve is a scripted process's latch under the hosted start's own first half, and the runtime that comes up is a bare one whose polling thread keeps the held start until it ends.
///
/// The case rejects a preparation behind the launch or ahead of the reservation, another number for a refused preparation, and a refused preparation that keeps the reservation.
#[cfg(debug_assertions)]
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_places_are_refused_returns_the_entries_number_unspent_ahead_of_every_native_step()
{
    use std::cell::Cell;

    let latch = process_latch();
    let valid = config();
    let stated = stated(&valid);
    let reserve = |config: Config| reserved(config, || Reservation::of(latch));

    let mut result = Untouched::<StartResult>::new();
    let (fired, launched) = (Cell::new(0), Cell::new(false));
    let refused = |entries: u32| {
        let before = crate::instrument::refusals();
        crate::instrument::refuse_next();
        let places = tables::prepare(entries);
        fired.set(crate::instrument::refusals() - before);
        places
    };
    let unlaunched = |_| {
        launched.set(true);
        Err(StartError::Started)
    };
    // SAFETY: the record's pointers name storage `stated` holds, and the out-parameter is the case's own.
    let code =
        unsafe { calls::start_over(&stated.record, result.out(), reserve, refused, unlaunched) };
    assert!(!launched.get(), "a refused preparation launches nothing");
    assert_eq!(fired.get(), 1, "the refusal met the preparation");
    assert_eq!(code, ENTRIES);
    let entries = StartError::Config(ConfigError::Entries);
    assert_eq!(code, abi::start_error(&entries));
    assert!(result.untouched());
    assert!(
        !latch.load(Ordering::SeqCst),
        "the reservation is given back"
    );

    let mut result = sentinel::<StartResult>();
    let prepared = Cell::new(0);
    let counted = |entries: u32| {
        prepared.set(prepared.get() + 1);
        tables::prepare(entries)
    };
    let scripted = |held| bare(&valid, proven(), |_, _, _| {}, move || drop(held));
    // SAFETY: as above, and the out-parameter is a result of this frame.
    let code =
        unsafe { calls::start_over(&stated.record, &mut result, reserve, counted, scripted) };
    assert_eq!((code, prepared.get()), (OK, 1), "the next start comes up");
    let mut now = sentinel::<u64>();
    assert_eq!(now_us(handle_of(result.runtime), &mut now), OK);

    let mut taken = Untouched::<StartResult>::new();
    let unreached = |_| panic!("a taken start launches nothing");
    // SAFETY: as above.
    let code =
        unsafe { calls::start_over(&stated.record, taken.out(), reserve, counted, unreached) };
    assert_eq!(code, START_STARTED);
    assert_eq!(prepared.get(), 1, "a taken start prepares nothing");
    assert!(taken.untouched());
    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(result.runtime, &mut report), OK);
}

/// A stop whose polling thread panicked returns the guard's value: the thread's panic comes back through the stop, the token is spent with no report written, a second stop is refused, and the handle given before still answers.
#[test]
fn a_stop_whose_polling_thread_panicked_returns_the_guard_s_value_and_spends_its_token() {
    let runtime = started_behind(proven(), || panic!("a polling thread that panics"));
    let token = handle_of(runtime);
    let mut report = Untouched::<StopReport>::new();
    let code = calls::guarded(|| stop(runtime, report.out()));
    assert_eq!(code, PANICKED);
    assert_eq!(stop(runtime, report.out()), REFUSED);
    assert!(report.untouched());
    let (mut now, mut record) = (0, sentinel::<CountersRecord>());
    assert_eq!(now_us(token, &mut now), OK);
    assert_eq!(counters(token, COUNTERS, &mut record), OK);
}

/// A stop of a contained runtime writes its report at once, on the containment's notice: the call returns [`OK`] while the polling thread still stands at its close, which the case holds there until the report is read, so a stop that joined that thread never returns. The report holds the containment's outcome, no release stage, and, present, the stages the start completed, each by its stage's number among the start errors and in the start's order, with zero behind them. The token is spent: a second stop is refused with nothing written.
///
/// The case rejects a stop that reports a containment's notice as a caught panic, with nothing written; one that writes the stages absent, which a caller reads as leave to end its process; and one that names the stages of a release it never read.
#[test]
fn a_stop_of_a_contained_runtime_writes_its_report_at_once_with_each_stage_the_start_completed() {
    let mut made = None;
    let stated = stated(&config());
    let mut result = sentinel::<StartResult>();
    let completed = [bringup::Stage::Arena, bringup::Stage::PortAttach];
    let (release, held) = mpsc::channel::<()>();
    let start = |config: Config| {
        let shell = Shell::new(
            Table::new(config.entries, config.limits()),
            config.clients.len(),
        );
        made = Some(Arc::clone(&shell));
        let timed = completed.map(|stage| (stage, 1)).to_vec();
        // The polling thread stands at its close until the case lets it go.
        polled_behind(
            shell,
            timed,
            proven(),
            |_, _, _| {},
            move || {
                let _ = held.recv();
            },
        )
    };
    assert_eq!(start_over(&stated.record, &mut result, start), OK);
    made.expect("the start made the shell").contain();
    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(result.runtime, &mut report), OK);
    let StartResult {
        held_count, held, ..
    } = contained_result(&completed);
    let noticed = StopReport {
        outcome_present: PRESENT,
        held_present: ABSENT,
        held: 0,
        stages_present: PRESENT,
        stages_count: held_count,
        stages: held,
        outcome: abi::outcome(Outcome::Contained),
    };
    assert_eq!(report, noticed);
    drop(release);
    let mut second = Untouched::<StopReport>::new();
    assert_eq!(stop(result.runtime, second.out()), REFUSED);
    assert!(second.untouched());
}

/// The result a contained start writes for `stages`, the stages it holds: the all-zero token, which names nothing, and each stage's own number among the start errors, in the order given, with zero behind them.
fn contained_result(stages: &[bringup::Stage]) -> StartResult {
    let mut held = [0; abi::STAGES];
    for (place, stage) in held.iter_mut().zip(stages) {
        let number = abi::start_error(&refused_at(Stage::Dataplane(*stage)));
        *place = u32::try_from(number).expect("a stage's number");
    }
    StartResult {
        runtime: RuntimeToken {
            slot: 0,
            generation: 0,
        },
        held_present: PRESENT,
        held_count: stages.len() as u32,
        held,
    }
}

/// A contained start returns its own number and writes what it holds and no token: the stages the hosted start names as held, each by its stage's number and in the start's order, under a presence member, beside the all-zero token, which a handle's call and a stop then refuse. It does so from either half of the hosted start, for a start that holds no stage, for one that holds two and for one that holds every stage of the bring-up, whose count is the record's room.
///
/// The case rejects a contained start that returns the guard's number with nothing written, one that writes a token, and one that names the stages out of the start's order or drops the last.
#[test]
fn a_contained_start_returns_its_number_and_writes_the_stages_it_holds_and_no_token() {
    assert_eq!(UP.len(), abi::STAGES, "the record holds every stage");
    let valid = stated(&config());
    let two = [bringup::Stage::Arena, bringup::Stage::PortAttach];
    for held in [&[][..], &two[..], &UP[..]] {
        let contained = || StartError::Contained {
            held: held.to_vec(),
        };
        let mut first = sentinel::<StartResult>();
        let number = start_over(&valid.record, &mut first, |_| Err(contained()));
        assert_eq!(number, START_CONTAINED, "the first half");
        let mut second = sentinel::<StartResult>();
        let launch = |_: Config| Err(contained());
        // SAFETY: the record's pointers name storage `valid` holds, and the out-parameter is this frame's own.
        let number =
            unsafe { calls::start_over(&valid.record, &mut second, Ok, tables::prepare, launch) };
        assert_eq!(number, START_CONTAINED, "the second half");
        for result in [first, second] {
            assert_eq!(result, contained_result(held));
            let mut token = Untouched::<HandleToken>::new();
            assert_eq!(handle(result.runtime, token.out()), REFUSED);
            let mut report = Untouched::<StopReport>::new();
            assert_eq!(stop(result.runtime, report.out()), REFUSED);
            assert!(token.untouched() && report.untouched());
        }
    }
}

/// Each start error has a number of its own. Every refusal of the handle's own table of bounds, and every kind of a validator's refusal that the handle groups under a name, takes the number of the field name the handle's `field` gives it: each of the 26 names has one number and no two names the same one. Each of the nineteen stages has one, a contained start has one, and none of them is another kind's number or a result every call returns.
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
    assert_eq!(names.len(), 26, "the field names the handle gives");
    let up = UP.map(Stage::Dataplane);
    let stages = [Stage::Thread, Stage::Memory, Stage::Driver];
    for stage in stages.into_iter().chain(up) {
        // Names every stage of a hosted start with no catch-all arm, so a later stage stops the cases' build until the list above holds it.
        match stage {
            Stage::Thread | Stage::Memory | Stage::Driver | Stage::Dataplane(_) => {}
        }
        let number = abi::start_error(&refused_at(stage));
        let before = numbers.insert(number, "a stage");
        assert_eq!(before, None, "{stage:?} shares {number}");
    }
    for kind in [
        START_STARTED,
        START_CONTAINED,
        START_CONFIG_RECORD,
        OK,
        REFUSED,
        PANICKED,
    ] {
        assert_eq!(numbers.insert(kind, "a kind"), None, "{kind} is used twice");
    }
    assert_eq!(abi::start_error(&StartError::Started), START_STARTED);
    let contained = StartError::Contained { held: Vec::new() };
    assert_eq!(abi::start_error(&contained), START_CONTAINED);
    assert_eq!(numbers.len(), 26 + 19 + 6);
}

/// A cause no number reads: the boundary gives a refused stage alone.
fn cause() -> Failure {
    Failure::Budget(EngineBudgetExceeded {
        limit: 0,
        used: 0,
        requested: 1,
    })
}

/// A start error for a refusal at `stage`, with a cause and a release no number reads.
fn refused_at(stage: Stage) -> StartError {
    StartError::stage(stage, cause(), Ok(ReleaseReport::default()), Vec::new())
}

/// The hosted client reports this reason before parking the start thread when the network function may still reach memory.
const IN_REACH_NOTICE: &str = "the client's network function may still reach memory: no stop of its port is proven, and the function is not shown stopped, which takes its bus mastering off and no request of its own pending";

/// The hosted client writes this notice to stderr before parking the start thread.
const IN_REACH_LINES: &str = "kestrike: the client's network function may still reach memory: no stop of its port is proven, and the function is not shown stopped, which takes its bus mastering off and no request of its own pending; custody stays held until the host is contained\nkestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n";

/// What the parking function's hook read on the thread that parks, behind the notice's attempt and ahead of the park: the notice it was given, and whether `SIGPIPE` stood pending on that thread. The thread blocks the signal ahead of its notice, so a write that a pipe nobody reads refused leaves the signal pending there, and a write that was taken, or none, leaves it clear.
#[derive(Debug, PartialEq, Eq)]
struct Holding {
    notice: String,
    pipe_pending: bool,
}

/// A park with the notice of a function in reach, whose write left `SIGPIPE` pending or clear.
fn holding(pipe_pending: bool) -> Holding {
    Holding {
        notice: IN_REACH_NOTICE.to_owned(),
        pipe_pending,
    }
}

/// A call of the boundary's start that returned: its number, what it wrote into the caller's result, where that does not stand untouched behind the return, and the stage the launch's own release held at, where it held.
#[derive(Debug, PartialEq, Eq)]
struct Returned {
    number: i32,
    written: Option<StartResult>,
    held: Option<ReleaseStage>,
}

/// A return of `number` with the caller's result untouched, behind a launch whose release held at `held`, where it held.
fn returned(number: i32, held: Option<ReleaseStage>) -> Ended {
    let returned = Returned {
        number,
        written: None,
        held,
    };
    Ended {
        returned,
        parked: None,
    }
}

/// When the network function remains in reach, a contained start returns [`START_CONTAINED`] and writes into the caller's result the stages it holds, `stages`, and no token. The polling thread parks after writing the state notice; `pipe_pending` records whether that write left `SIGPIPE` pending.
fn contained(pipe_pending: bool, stages: &[bringup::Stage]) -> Ended {
    let returned = Returned {
        number: START_CONTAINED,
        written: Some(contained_result(stages)),
        held: None,
    };
    Ended {
        returned,
        parked: Some(holding(pipe_pending)),
    }
}

/// Whether `signal` stands pending on the calling thread.
fn pending(signal: libc::c_int) -> bool {
    let mut set = MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `sigpending` writes the whole set it is given, and `sigismember` reads the set it wrote.
    unsafe {
        assert_eq!(
            libc::sigpending(set.as_mut_ptr()),
            0,
            "the pending set is read"
        );
        libc::sigismember(set.as_ptr(), signal) == 1
    }
}

/// The number the boundary's start returns over a hosted start that refuses `stage` with `release` behind it and `times` as the stages that completed. The refusal comes from the place of the hosted start's second half, behind the places' preparation, which is where a stage of the public start refuses.
fn refused_with(
    stage: Stage,
    times: Vec<(bringup::Stage, u64)>,
    release: Release<Infallible>,
) -> i32 {
    let valid = stated(&config());
    let mut result = Untouched::<StartResult>::new();
    let refusal = move |_: Config| Err(StartError::stage(stage, cause(), release, times));
    // SAFETY: the record's pointers name storage `valid` holds, and the out-parameter is this frame's own.
    let number =
        unsafe { calls::start_over(&valid.record, result.out(), Ok, tables::prepare, refusal) };
    assert!(result.untouched(), "a refused start writes nothing");
    number
}

/// A refused stage's number comes back whatever release stands behind the refusal, and nothing is written. Two controls put the refusal in the place of the hosted start's second half: a release that ran to its end, and one held behind the port's proven stop. Two launches then run the hosted start itself over the scripted stages, each with a held release it can give and a live function whose clear reads back: a start refused at its port's attach whose arena cannot be unmapped, and one refused at its stations, behind a port whose own stop was shown, whose header pool holds. Each launch's own result names the held stage, the call returns the stage's number, and the caller's result stands untouched. The boundary reads no release and holds no thread for one: the hosted start decides, once, whether a start returns.
///
/// The case rejects a boundary that holds its calling thread on a rule of its own over the refusal's release, beside the hosted start's one decision: one that parks on a refusal at the attach whose release held, and one that reads a completed attach from the stages' times.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_start_returns_its_stage_s_number_whatever_release_stands_behind_it() {
    crate::exact_child::run(HELD_RETURNS, PROMPT, || {
        let attach = bringup::Stage::PortAttach;
        let attached = vec![(bringup::Stage::Arena, 1), (attach, 2)];
        let proven = Err(Held {
            stage: ReleaseStage::PortClose,
            cause: Cause::Expired,
            ran: vec![ReleaseStage::PortStop, ReleaseStage::Undo],
        });
        let rows = [
            (
                "a release that ran to its end",
                attached.clone(),
                Ok(ReleaseReport::default()),
            ),
            ("a hold behind the port's proven stop", attached, proven),
        ];
        for (form, times, release) in rows {
            // KESTRIKE_START_STAGE_DRIVER.
            assert_eq!(refused_with(Stage::Driver, times, release), 218, "{form}");
        }
        let unmappable = launched(|script| {
            script.fail.set(Some(bringup::Stage::PortAttach));
            script.plant.set(Some(Plant::Unmappable));
        });
        // KESTRIKE_START_STAGE_PORT_ATTACH.
        let held = Some(ReleaseStage::ArenaRelease);
        assert_eq!(
            unmappable,
            returned(205, held),
            "an arena that stays mapped"
        );
        let pooled = launched(|script| {
            script.fail.set(Some(bringup::Stage::Stations));
            let pool = Plant::Refuse(ReleaseStage::HeaderPool);
            script.plant.set(Some(pool));
        });
        // KESTRIKE_START_STAGE_STATIONS.
        let held = Some(ReleaseStage::HeaderPool);
        assert_eq!(pooled, returned(214, held), "a header pool that holds");
    });
}

/// The case above by its whole name: a wrong rule parks one of its launches, and the child's deadline then ends it.
const HELD_RETURNS: &str = "native::hosted::boundary::calls_tests::a_refused_start_returns_its_stage_s_number_whatever_release_stands_behind_it";

/// If the polling thread parks, `parked` records the `Holding` its hook observed immediately before the park.
#[derive(Debug, PartialEq, Eq)]
struct Ended {
    returned: Returned,
    parked: Option<Holding>,
}

/// Runs the boundary's start, on a thread of its own, over the hosted client's start over the bring-up's scripted stages, which `script` scripts on the hosted start's polling thread ahead of its stages, and says how it ended. The scripted start stands in the place of the hosted start's second half, behind the places' preparation, which is where the public start runs its stages and parks.
///
/// THE RESULT STAYS WITH ITS CALLER: the storage the call may write stands on the calling thread through the call, as a C caller's does. That thread reads it where its launch begins, ahead of the call it can block in, and again behind the return.
///
/// The calling thread sends `Returned` before dropping the call's result.
///
/// The polling thread's hook sends `Holding` immediately before a park. A contained start signals its containment before parking, so `launched` accepts `Returned` and `Holding` in either order. If the polling thread exits, the channel disconnects once both the hook and the calling thread have dropped their senders. Each case that parks runs in its own process because the parked thread lives until process exit.
fn launched(script: impl FnOnce(&Script) + Send + 'static) -> Ended {
    let (tell, told) = mpsc::channel::<Result<Returned, Holding>>();
    let start = thread::spawn(move || {
        let valid = stated(&config());
        let mut result = Untouched::<StartResult>::new();
        let out = result.out();
        let parked = tell.clone();
        let held = Arc::new(Mutex::new(None));
        let (noted, result) = (Arc::clone(&held), &result);
        let hosted = move |config: Config| {
            assert!(result.untouched(), "a write ahead of the launch");
            let started = hosted_start(config, process_latch(), move |scripted| {
                script(scripted);
                // This closure runs on the hosted start's polling thread, the one that parks.
                crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                    let _ = parked.send(Err(Holding {
                        notice: why.to_owned(),
                        pipe_pending: pending(libc::SIGPIPE),
                    }));
                })));
                Box::new(|_| {})
            });
            if let Err(StartError::Stage(refusal)) = &started {
                let stage = refusal.release.as_ref().err().map(|held| held.stage);
                *noted.lock().unwrap() = stage;
            }
            started
        };
        // SAFETY: the record's pointers name storage `valid` holds, and the out-parameter is this thread's own.
        let number = unsafe { calls::start_over(&valid.record, out, Ok, tables::prepare, hosted) };
        let returned = Returned {
            number,
            written: result.written(),
            held: *held.lock().unwrap(),
        };
        let _ = tell.send(Ok(returned));
    });
    let mut parked = None;
    let returned = loop {
        let told = told.recv_timeout(PROMPT);
        match told.expect("the start returns inside the bound") {
            Ok(returned) => break returned,
            Err(holding) => parked = Some(holding),
        }
    };
    start.join().expect("a start that returned ends its thread");
    if parked.is_none() {
        parked = match told.recv_timeout(PROMPT) {
            Ok(Err(holding)) => Some(holding),
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
            other => panic!("the polling thread neither parked nor ended: {other:?}"),
        };
    }
    Ended { returned, parked }
}

/// [`launched`] for a start whose port's attach refuses and whose scripted network function reads `function` as its command register from the environment's stage on, where the case gives one.
fn refused_at_the_attach(function: Option<u16>) -> Ended {
    launched(move |script| {
        script.fail.set(Some(bringup::Stage::PortAttach));
        script.function.set(function);
    })
}

/// [`launched`] for a start refused at its registration whose cleanup fails as well, so the environment counts the registration and its finish holds, over a scripted network function that reads `function` as its command register from the environment's stage on, where the case gives one. The scripted environment holds its port at the recorded address, so the start is shown to control the function.
fn refused_with_a_retained_registration(function: Option<u16>) -> Ended {
    launched(move |script| {
        script.plant.set(Some(Plant::RetainedRegistration));
        script.function.set(function);
    })
}

/// The case below by its whole name: it runs in a process of its own.
const IN_REACH: &str = "native::hosted::boundary::calls_tests::a_start_in_reach_returns_its_contained_number_with_its_polling_thread_parked";

/// The stages a scripted start holds where `refused` refuses: the stages of the bring-up ahead of it, in the start's order.
fn ahead_of(refused: bringup::Stage) -> &'static [bringup::Stage] {
    let at = UP.iter().position(|stage| *stage == refused);
    &UP[..at.expect("a stage of the bring-up")]
}

/// After port attach fails, an unconfirmed bus-mastering clear keeps the polling thread parked after its containment notice. The boundary returns [`START_CONTAINED`] and writes the stages the start holds and no token, because a C caller treats a stage number as permission to exit. If readback confirms the clear, the polling thread exits and the boundary returns the attach error with the caller's output unchanged.
///
/// The case runs in a process of its own: a park writes its notice to the process's error stream, past the test harness's capture, and keeps its thread to the process's end. The parking row stands the error stream on a pipe the case reads to its end: the notice is taken, so no signal of a refused write stands on the parking thread, and what the stream took is the one line, whole.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_in_reach_returns_its_contained_number_with_its_polling_thread_parked() {
    run_in_scratch(IN_REACH, PROMPT, || {
        use std::io::Read as _;
        // KESTRIKE_START_STAGE_PORT_ATTACH.
        let shown = refused_at_the_attach(None);
        assert_eq!(shown, returned(205, None), "a clear read back");
        let (mut read, write) = std::io::pipe().expect("a pipe");
        let parked =
            crate::exact_child::on_standard_error(write.as_fd(), || refused_at_the_attach(Some(0)));
        drop(write);
        let mut line = String::new();
        (read.read_to_string(&mut line)).expect("the error stream's bytes are read");
        let held = contained(false, ahead_of(bringup::Stage::PortAttach));
        assert_eq!(parked.ok(), Some(held), "a clear not shown");
        assert_eq!(line, IN_REACH_LINES);
    });
}

/// The case below by its whole name: it runs in a process of its own.
const PROBED_QUIET: &str = "native::hosted::boundary::calls_tests::a_start_whose_environment_failed_behind_its_probe_returns_its_contained_number_though_its_function_reads_quiet";

/// A start whose environment's stage failed behind its native initialization's probe, and handed back no environment, returns [`START_CONTAINED`], the number 4, over a network function whose command register reads bus mastering off with no request pending: the call writes the one stage the start holds, the arena's, and no token, and the polling thread parks behind the two lines of its notice, whole. A C caller reads a stage's number as its leave to end the process, and that reading shows no stop of a function the probe programmed and no port of the start holds.
///
/// The case runs in a process of its own and stands the error stream on a pipe it reads to its end, as the case of a start in reach does.
///
/// The case rejects a boundary that returns the environment's number, 202, with nothing written, over that reading; one that returns that number and parks its polling thread; and a contained return that writes a token or names another stage than the arena's.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_environment_failed_behind_its_probe_returns_its_contained_number_though_its_function_reads_quiet()
 {
    run_in_scratch(PROBED_QUIET, PROMPT, || {
        use std::io::Read as _;
        assert_eq!(START_CONTAINED, 4, "the number `kestrike.h` writes");
        let (mut read, write) = std::io::pipe().expect("a pipe");
        let parked = crate::exact_child::on_standard_error(write.as_fd(), || {
            launched(|script| {
                script.fail.set(Some(bringup::Stage::Environment));
                script.function.set(Some(QUIET));
            })
        });
        drop(write);
        let mut line = String::new();
        (read.read_to_string(&mut line)).expect("the error stream's bytes are read");
        let held = contained(false, ahead_of(bringup::Stage::Environment));
        assert_eq!(parked.ok(), Some(held), "a quiet reading returns no start");
        assert_eq!(line, IN_REACH_LINES);
    });
}

/// The case below by its whole name: it runs in a process of its own.
const RETAINED: &str = "native::hosted::boundary::calls_tests::a_start_refused_at_its_registration_returns_203_only_behind_a_clear_that_read_back";

/// A start refused at its registration, with the registration retained and the environment's finish held, returns the registration's number only behind a clear that read back. The release stops no port, so no stop is proven; the environment holds its port at the recorded address, which shows the start to control its function. Over a function whose clear reads back, the call returns 203 with the caller's result untouched, the launch's own result names the environment's finish as held, and the scripted function's register reads bus mastering off. Over a function that reads all zeroes from the environment's stage on, the call returns [`START_CONTAINED`] with the two stages ahead of the registration written as held and no token: the hosted start returns contained, and the polling thread parks with the notice, whole.
///
/// The case rejects a boundary that returns the registration's number behind a clear that did not read back; one that parks behind a clear that read back; and a rule that asks for the evidence of control at the port's attach alone, under which the first start parks.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_refused_at_its_registration_returns_203_only_behind_a_clear_that_read_back() {
    run_in_scratch(RETAINED, PROMPT, || {
        let register = Arc::new(Mutex::new(None));
        let left = Arc::clone(&register);
        let shown = launched(move |script| {
            script.plant.set(Some(Plant::RetainedRegistration));
            *left.lock().unwrap() = Some(Arc::clone(&script.counted));
        });
        // KESTRIKE_START_STAGE_REGISTRATION.
        let held = Some(ReleaseStage::EnvironmentFinish);
        assert_eq!(shown, returned(203, held), "a clear read back");
        let steps = register.lock().unwrap().take().expect("the stages ran");
        assert_eq!(steps.function(), Some(QUIET), "bus mastering reads off");
        assert_eq!(steps.clears(), 1, "one clear");
        let parked = refused_with_a_retained_registration(Some(0));
        let held = contained(false, ahead_of(bringup::Stage::Registration));
        assert_eq!(parked, held, "a clear not shown");
    });
}

/// The case below by its whole name: it runs in a process of its own.
const IN_REACH_ON_A_CLOSED_PIPE: &str = "native::hosted::boundary::calls_tests::a_start_in_reach_outlives_its_notice_on_a_pipe_nobody_reads";

/// The process survives the failed notice write, also under a C host's signals. Such a host keeps the default action of `SIGPIPE`, which ends the process, where a program Rust starts ignores the signal; so the case runs in a process of its own, sets the signal back to its default action, unblocks it on the thread that launches the start's thread, whose mask that thread takes and the polling thread it spawns starts with, and makes its standard error a pipe whose read end is closed. A notice written there raises the signal on the thread that writes. The start is refused at its port's attach over a network function whose clear is not shown, and the parking function's hook answers on the polling thread behind the attempt, with the notice and the signal pending on that thread, beside the call's return of [`START_CONTAINED`] with the stages it holds written: the write was made and refused, and the process lives. A start whose polling thread writes the notice with the signal open dies of it ahead of the hook, which ends the child and fails the case, whatever mask the case's process was started under; a park that skips its write leaves no signal pending.
///
/// The case does not tell a park that leaves the signal unblocked. The polling thread blocks `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` on itself as the first act of its body and for its life (`spawn` of `hosted/runtime.rs`), ahead of any park, so the signal is blocked at the notice whatever the park's own mask call does. Two other cases hold the park's own mask. In `storage::device::spdk::connect_tests::a_parked_thread_holds_the_three_write_signals_blocked` a thread that opened the three on itself parks, and its mask reads all three blocked behind the notice's attempt. In the park's row of `native::hosted_tests::a_line_to_a_terminal_that_stops_background_writers_goes_out_and_stops_no_writer` a park that starts with `SIGTTOU` open and at its default action writes its notice from the background of a pseudo-terminal that has `TOSTOP` set, and is not stopped.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_in_reach_outlives_its_notice_on_a_pipe_nobody_reads() {
    run_in_scratch(IN_REACH_ON_A_CLOSED_PIPE, PROMPT, || {
        let (read, write) = std::io::pipe().expect("a pipe");
        drop(read);
        let signal = crate::net::serving::only(libc::SIGPIPE);
        // SAFETY: the default action is a valid one for `SIGPIPE`, and this process runs this case alone; `signal` is an initialized set, a null old mask is valid, and `pthread_sigmask` changes the mask of the calling thread alone.
        let (ignored, unblocked) = unsafe {
            let ignored = libc::signal(libc::SIGPIPE, libc::SIG_DFL);
            let unblocked = libc::pthread_sigmask(libc::SIG_UNBLOCK, &signal, std::ptr::null_mut());
            (ignored, unblocked)
        };
        assert_ne!(ignored, libc::SIG_ERR, "the signal's action is set");
        assert_eq!(unblocked, 0, "the signal is unblocked on this thread");
        let parked =
            crate::exact_child::on_standard_error(write.as_fd(), || refused_at_the_attach(Some(0)));
        // SAFETY: `ignored` is the action the process held for the signal before the case set it.
        unsafe { libc::signal(libc::SIGPIPE, ignored) };
        let alive = Some(contained(true, ahead_of(bringup::Stage::PortAttach)));
        assert_eq!(parked.ok(), alive, "the park answers behind its notice");
    });
}

/// Through the hosted client's start over the scripted stages: a record at another size, and one at another version, read as the record's error with no start called, a configuration the handle refuses as its field's number with no stage reached, and the corrected record then starts in the same process; a second start reads the started number; a refused stage reads its stage's number. Each refusal leaves the result as it stood, and the start that came up writes a token its stop then spends. The counters read through the token are the handle's own, ahead of the stop and behind it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_start_returns_its_error_s_number_writes_nothing_and_the_corrected_record_starts() {
    let scene = Scripted::new();
    let start = |config| scene.start(config, None);
    let mut refusal = Untouched::<StartResult>::new();
    let (mut resized, mut reversioned) = (stated(&config()), stated(&config()));
    resized.record.size += 1;
    reversioned.record.version += 1;
    for record in [&resized.record, &reversioned.record] {
        let code = start_over(record, refusal.out(), start);
        assert_eq!(code, START_CONFIG_RECORD);
    }
    let mut refused = config();
    refused.entries = 0;
    let number = refusal_number(refused.clone());
    let code = start_over(&stated(&refused).record, refusal.out(), start);
    assert_eq!(code, number, "the handle's refusal of its entries");
    assert_eq!(scene.reached.load(Ordering::SeqCst), 0, "no stage ran");
    assert!(refusal.untouched());

    let valid = stated(&config());
    let mut result = sentinel::<StartResult>();
    assert_eq!(start_over(&valid.record, &mut result, start), OK);
    let runtime = result.runtime;
    assert_ne!(result, sentinel(), "the start wrote its runtime's token");
    let code = start_over(&valid.record, refusal.out(), start);
    assert_eq!(code, START_STARTED);
    assert!(refusal.untouched());

    // The counters through the boundary are the handle's own, the engine's fetch report and the driver's counts of refused gets present once a turn has finished.
    let token = handle_of(runtime);
    let mut record = sentinel::<CountersRecord>();
    let waited = Instant::now();
    loop {
        assert_eq!(counters(token, COUNTERS, &mut record), OK);
        if record.fetch_present == PRESENT {
            break;
        }
        let late = waited.elapsed() >= PROMPT;
        assert!(!late, "a turn finishes and leaves its report");
        thread::yield_now();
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
        stages_present: ABSENT,
        stages_count: 0,
        stages: [0; abi::STAGES],
        outcome: abi::outcome(Outcome::Stopped),
    };
    assert_eq!(report, whole, "the release ran to its end");
    let mut behind = sentinel::<CountersRecord>();
    assert_eq!(counters(token, COUNTERS, &mut behind), OK);
    assert_eq!(behind, calls::snapshot(&own.counters()));
    assert_eq!(
        (behind.fetch_present, behind.refusals_present),
        (PRESENT, PRESENT),
        "the reports of the last turn stand behind the stop"
    );

    let failing = Scripted::new();
    let stage = bringup::Stage::PortStart;
    let failed = |config| failing.start(config, Some(stage));
    let number = abi::start_error(&refused_at(Stage::Dataplane(stage)));
    let code = start_over(&valid.record, refusal.out(), failed);
    assert_eq!(code, number);
    assert!(refusal.untouched());
}

const KEPT_LOG: &str = "native::hosted::boundary::calls_tests::a_start_refused_at_its_environment_has_put_the_kept_native_log_on_the_error_stream_at_its_return";

/// The number of a start whose environment's stage failed names no cause, and the native libraries' own lines of that failure stand in the log the stage kept. Through the boundary's start over the scripted stages, under the boundary's own observer, in a child whose refused native start set the native log's destination up and whose error stream is then full: a start whose environment's stage failed behind an entered initialization returns the contained number, with the one stage it holds written and no token, behind the reader that begins to drain the stream [`UNREAD`](crate::native::log_tests::UNREAD) behind the start's begin, and at its return the error stream holds the kept log and nothing else. A start refused behind its environment's stage, which completed with the same log kept, returns with the stream as it stood.
///
/// The case rejects a boundary whose start watches nothing, as the linked start's does, one that echoes the kept log and returns ahead of its write, one that tells the containment and parks ahead of the log's write, and one that echoes the log of a start whose environment came up.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_refused_at_its_environment_has_put_the_kept_native_log_on_the_error_stream_at_its_return()
 {
    use crate::native::bringup_tests::hosted_start_observed;
    use crate::native::log_tests::{CHILD, UNREAD, Unread, refused_start};
    const KEPT: &str = "the environment's own line of a failed initialization\n";
    crate::exact_child::run(KEPT_LOG, CHILD, || {
        let mut error = Unread::standard_error();
        refused_start();
        let full = error.filled_behind(2);
        // The destination keeps its duplicate of the pipe; from here on descriptor 2 is the child's own error stream again, so what a start writes there itself reaches the child's supervisor.
        error.restored();
        let valid = stated(&config());
        let refused = |stage: bringup::Stage, function: Option<u16>| {
            let mut result = Untouched::<StartResult>::new();
            let start = move |config: Config| {
                let dataplane = config.dataplane.config();
                let sized = (dataplane.receive, dataplane.reserve);
                let scripted = move |script: &Script| -> Box<dyn FnMut(u64)> {
                    script.fail.set(Some(stage));
                    script.function.set(function);
                    script.probe.set(Some(KEPT));
                    script.sized.set(Some(sized));
                    Box::new(|_| {})
                };
                hosted_start_observed(config, process_latch(), scripted, calls::observer)
            };
            let code = start_over(&valid.record, result.out(), start);
            // Where the call wrote its result, its members alone are read: a whole record written there leaves the bytes between its members without a value. The sentinel's bytes are read only where nothing was written.
            let written = result.written();
            let untouched = written.is_none() && result.untouched();
            (code, written, untouched, error.held())
        };
        // The stream is full while the first start runs, and its reader takes the fill, once, `UNREAD` behind this line: the kept log reaches the stream behind that drain alone, so a start that returned ahead of it has waited for nothing.
        let reader = error.drained_behind(UNREAD);
        // The start refused at its environment's stage entered its native initialization, which failed, so it ends contained, also over a function that reads its memory space on and bus mastering off: the call returns the contained number in the place of the stage's, with the one stage the start holds written and no token, and the kept log is the one thing that says why the environment did not start.
        let at_the_environment = refused(bringup::Stage::Environment, Some(0x0402));
        let drained = reader.join().expect("the reader ends");
        let behind_it = refused(bringup::Stage::PortStart, None);
        assert_eq!(drained, full, "premise: the reader took the fill whole");
        let number = |stage| abi::start_error(&refused_at(Stage::Dataplane(stage)));
        let held = KEPT.len();
        let arena = Some(contained_result(&UP[..1]));
        assert_eq!(at_the_environment, (START_CONTAINED, arena, false, held));
        let later = number(bringup::Stage::PortStart);
        assert_eq!(
            behind_it,
            (later, None, true, held),
            "a later refusal echoes nothing and leaves every byte of its result as it stood"
        );
        let text = error.read_behind(0, |text| text.len() >= KEPT.len());
        assert_eq!(text, KEPT);
    });
}

const UNFED: &str = "native::hosted::boundary::calls_tests::a_start_contained_behind_its_failed_initialization_is_told_and_parks_where_the_host_gives_no_memory";

/// The environment variable that names its row to a child of the case [`UNFED`].
#[cfg(all(debug_assertions, not(loom)))]
const UNFED_ROW: &str = "KESTRIKE_UNFED_ROW";

/// NO MEMORY THAT A DEVICE CAN STILL WRITE IS GIVEN BACK, where the host gives no memory: a start whose environment's stage failed behind its initialization's entry, with no environment handed back, is held, with every allocation of every thread refused from the return of its initialization to its hold. The hold is the polling thread's park for the linked start and the start through the boundary. For the client program it is the arming of the starter's half of the hold, and the polling thread's own allocations stay refused behind it, through the telling of its refusal, to the drop of its stages. A refused allocation that cannot fail aborts the process, so each row runs in a child process of its own, over the scripted stages, which set the refusal where their initialization returns its failure.
///
/// The rows are the three starts, each over a command register that reads bus mastering off (`0x0402`) and one that reads it on (`0x0406`), and each with a log that holds a probe's line and with one that holds none. The rows of a log with no line pin over a made kernel and library, which give the start a ring, and the start then unpins its arena's range under the refusal. Four rows more stand for each start over the register that reads off: an initialization whose capture is empty, which refuses as one whose log holds a probe's line; one that refused a page hold of the library beside its failure, which refuses by that hold; a kernel that refuses the unmap of the arena, so the release is held at the arena's release; and a made kernel that refuses the unpin of the arena's range. The linked start runs under its own observer, which watches nothing. The start through the boundary runs under the boundary's observer, with a kept native log and a native log's destination that stands, so its echo goes through the destination's queue. The client program runs under its own observer, with the program's reader of the host's free hugepages over a pool directory that holds two page sizes, and makes its count ahead of the arena's release under the refusal. One row more gives the program a pool directory whose last count ahead of the initialization reads nothing.
///
/// Each start ends held: the linked start returns `Contained` with the arena's stage, the start through the boundary returns the contained number with the arena's stage written and no token, each with its polling thread parked with the notice of a function in reach, and the program's starter parks with that notice behind its end record, which names the arena's release as held on the row of the refused unmap and no stage on every other. On the rows of a made ring the arena's range is out of the ring's table and the library's two ranges still stand in it, with the ring not ended; the made kernel records the unpin of the arena's range but where it refuses it. The program's end record holds the count ahead of the arena's release as the pools read at that moment, 9 free pages where the counts ahead of the initialization read 10, and as `unread` on the row whose last count ahead of the initialization read nothing.
///
/// The case rejects a stop of the function that boxes the text of its refusal over a register that reads bus mastering on, an unpin that lists its pieces or grows its list of free slots, a count ahead of the arena's release that lists the pool directory or reports what an earlier count read, a polling thread that copies its release or boxes its refusal behind the arming of its starter's hold, a release whose list of stages asks for memory at its first entry, an echo whose queue copies a line or forms a count by an allocation that cannot fail, and a return of the call that allocates: each meets the refusal, which aborts the child. What the environment's own stage takes for its captured log stands ahead of the scripted initialization's return, and what the program's starter builds behind its armed half is none of the polling thread's.
#[cfg(all(debug_assertions, not(loom)))]
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_contained_behind_its_failed_initialization_is_told_and_parks_where_the_host_gives_no_memory()
 {
    use crate::exact_child::{ExactChild, credited, entered, is_child, report};
    use crate::native::log_tests::CHILD;
    if is_child(UNFED) {
        report(&entered(UNFED));
        let row = std::env::var(UNFED_ROW).expect("the child's row");
        unfed_row(&row);
        return;
    }
    let mut rows = Vec::new();
    for start in ["linked", "c", "program"] {
        for register in ["0402", "0406"] {
            for log in ["line", "made"] {
                rows.push(format!("{start}-{register}-{log}"));
            }
        }
        for log in ["empty", "hold", "unmapped", "stuck"] {
            rows.push(format!("{start}-0402-{log}"));
        }
    }
    rows.push("program-0402-unkept".to_owned());
    // The rows run side by side, each in a child of its own.
    let spawned = |row: String| {
        let env = [(UNFED_ROW, std::ffi::OsStr::new(&row))];
        let child = ExactChild::spawn(UNFED, &env);
        let child = child.unwrap_or_else(|error| panic!("{row}: {error}"));
        (row, child)
    };
    let children: Vec<_> = rows.into_iter().map(spawned).collect();
    let deadline = Instant::now() + CHILD;
    for (row, child) in children {
        let outcome = child.finish(deadline);
        assert!(credited(UNFED, &outcome), "{row}: {outcome:?}");
    }
}

/// The row `row` of the case [`UNFED`], in the child it was given to: `<start>-<register>-<log>`, with `linked`, `c` or `program` as the start, `0402` or `0406` as the command register, and as the log `line` for one that holds a probe's line; `made` for one that holds none, over a made kernel and library; `stuck` for that row over a made kernel that refuses each unpin; `empty` for an empty capture; `hold` for a page hold of the library refused beside the failed call; `unmapped` for an arena whose unmap the kernel refuses; and `unkept` for the program's row whose last count ahead of the initialization reads nothing.
#[cfg(all(debug_assertions, not(loom)))]
fn unfed_row(row: &str) {
    use crate::native::bringup_tests::{LIBRARY_PAGE, STARTED, hosted_start_observed};
    use crate::native::dma::DmaPolicy;
    use crate::native::env::EnvError;
    use crate::native::env::init_tests::{entered_and_failed, entered_and_failed_over};
    use crate::native::hosted_tests::{LIVE, unfed};
    use crate::native::log_tests::{Unread, refused_start};
    use crate::native::pin::{self, PinError, PinStep};
    use crate::native::pin_tests::{Event, Made};
    // Two lines: the second is offered behind the count of the first, which the host gave no memory for, into a queue that holds free slots.
    const KEPT: &str =
        "the environment's own line of a failed initialization\nand the line behind it\n";
    let mut parts = row.split('-');
    let (start, register, log) = (parts.next(), parts.next(), parts.next());
    let register = match register {
        Some("0402") => QUIET,
        Some("0406") => LIVE,
        _ => panic!("{row}: the row's register"),
    };
    let (start, log) = (start.expect("the row's start"), log.expect("the row's log"));
    // The harness's own thread allocates where it begins its wait for this case and not behind it: its state reads `S` once it waits.
    let waits = || {
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        let state = stat.rsplit_once(") ").map(|(_, state)| state);
        state.is_some_and(|state| state.starts_with('S'))
    };
    assert!(
        crate::native::hosted_tests::reaches(waits),
        "the premise: the harness's thread waits"
    );
    // The refusal of the environment's stage as the environment's own initialization gives it for the row's capture and hold, and the made kernel and library the start pins over.
    let page = PinError {
        step: PinStep::Page,
        code: libc::ENOMEM,
    };
    let code = -libc::ENOMEM;
    let (refusal, made) = match log {
        "line" | "unkept" | "unmapped" => (None, None),
        "made" => (Some(entered_and_failed(code)), Some(Made::new())),
        "stuck" => {
            let mut made = Made::new();
            made.stuck = true;
            (Some(entered_and_failed(code)), Some(made))
        }
        "empty" => (Some(entered_and_failed_over(code, "", None)), None),
        "hold" => {
            let refused = entered_and_failed_over(code, "probe report\n", Some(page));
            (Some(refused), None)
        }
        _ => panic!("{row}: the row's log"),
    };
    let premise = match (log, &refusal) {
        ("made" | "stuck", Some(EnvError::Unprobed { .. })) => true,
        ("empty", Some(EnvError::Init(_))) => true,
        ("hold", Some(refused)) => *refused == EnvError::Pin(page),
        ("line" | "unkept" | "unmapped", None) => true,
        _ => false,
    };
    assert!(
        premise,
        "{row}: the premise: the refusal of the row: {refusal:?}"
    );
    let given = unfed::Row {
        register,
        refusal,
        made,
        unmapped: log == "unmapped",
    };
    let made = given.made.clone();
    let in_reach = super::super::runtime::HELD_IN_REACH.to_owned();
    // The library's two ranges still stand in the ring's table behind the unpin of the arena's range, which is out of it, and the ring is not ended. The made kernel records that unpin but where it refuses it.
    let pinned = |made: &Made| {
        let events = made.journal.events();
        let arena = |event: &Event| match *event {
            Event::Pin(va, len) if !STARTED.contains(&va) => Some((va, len)),
            _ => None,
        };
        let arena: Vec<(usize, usize)> = events.iter().filter_map(arena).collect();
        let [(base, extent)] = arena[..] else {
            panic!("{row}: the premise: the arena is one pinned range: {events:?}");
        };
        assert!(
            !pin::covers(base, extent),
            "{row}: the arena's range is out of the table"
        );
        assert_eq!(
            events.contains(&Event::Unpin(base, extent)),
            !made.stuck,
            "{row}: the kernel's unpin of the arena's range: {events:?}"
        );
        for page in STARTED {
            assert!(
                pin::covers(page, LIBRARY_PAGE),
                "{row}: the library's range at {page:#x} stays pinned: {events:?}"
            );
        }
        assert!(!events.contains(&Event::End), "{row}: the ring stands");
    };
    if start == "program" {
        let shown = unfed::program(given, log == "unkept");
        assert_eq!(shown.notice, in_reach, "{row}: the starter parks");
        let ten = "2048kB:10,1048576kB:0";
        let counts = (&*shown.first, &*shown.arena, &*shown.ahead);
        let expected = match log {
            "unkept" => (ten, "unread", "unread"),
            _ => (ten, ten, "2048kB:9,1048576kB:0"),
        };
        assert_eq!(counts, expected, "{row}: the end record's counts");
        let held = if log == "unmapped" {
            "ArenaRelease"
        } else {
            "none"
        };
        assert_eq!(shown.held, held, "{row}: the stage the release is held at");
        if let Some(made) = &made {
            pinned(made);
        }
        return;
    }
    let boundary = start == "c";
    assert!(boundary || start == "linked", "{row}: the row's start");
    // The destination stands over a pipe of the case's own, so the boundary's echo goes through its queue; descriptor 2 is the child's own error stream again behind its setup. The pipe's reader stays to the row's end.
    let _error = boundary.then(|| {
        let error = Unread::standard_error();
        refused_start();
        error.restored();
        error
    });
    let mut config = config();
    config.dataplane.dma = DmaPolicy {
        allow_no_iommu: made.is_some(),
    };
    // Whether the polling thread reached its park, where the refusal ends, and the notice it parked with.
    let parked = Arc::new(AtomicBool::new(false));
    let notice = Arc::new(Mutex::new(None));
    let (at_park, told) = (Arc::clone(&parked), Arc::clone(&notice));
    // An empty capture keeps no log.
    let kept = (log != "empty").then_some(KEPT);
    let begin = move |config: Config| {
        let dataplane = config.dataplane.config();
        let sized = (dataplane.receive, dataplane.reserve);
        let scripted = move |script: &Script| -> Box<dyn FnMut(u64)> {
            script.probe.set(kept);
            script.sized.set(Some(sized));
            given.scripts(script);
            // The maker runs on the polling thread, where the park's hook is set. The hook ends the refusal ahead of its own first allocation.
            crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                crate::instrument::refuse_every(false);
                *told.lock().unwrap() = Some(why.to_owned());
                at_park.store(true, Ordering::SeqCst);
            })));
            Box::new(|_| {})
        };
        match boundary {
            true => hosted_start_observed(config, process_latch(), scripted, calls::observer),
            false => hosted_start(config, process_latch(), scripted),
        }
    };
    let mut result = Untouched::<StartResult>::new();
    let ended = match boundary {
        true => {
            let valid = stated(&config);
            Ok(start_over(&valid.record, result.out(), begin))
        }
        false => Err(begin(config).err()),
    };
    // The calling thread allocates nothing until the park has ended the refusal.
    while !parked.load(Ordering::SeqCst) {
        std::hint::spin_loop();
    }
    let arena = &UP[..1];
    match ended {
        Ok(code) => assert_eq!(
            (code, result.written()),
            (START_CONTAINED, Some(contained_result(arena))),
            "{row}: the call returns contained, with the arena's stage and no token"
        ),
        Err(refused) => {
            let Some(StartError::Contained { held }) = refused else {
                panic!("{row}: the start returns contained");
            };
            assert_eq!(held, arena, "{row}: the start holds its arena's stage");
        }
    }
    let notice = notice.lock().unwrap().clone();
    assert_eq!(notice, Some(in_reach), "{row}: the polling thread parks");
    if let Some(made) = &made {
        pinned(made);
    }
}

/// The number of a client's `fetch_boxes` among the start errors, as `kestrike.h` writes it.
const CLIENTS_FETCH_BOXES: i32 = 126;

/// A complete record with the library's own head words and one refused value, which `change` sets, returns `number` ahead of the start's reservation, and the corrected record starts in the same process. On a scripted process of its own, the record goes through the boundary's start over the hosted start's first half, under the scene's counted reserve: the reserve is not called, no place is prepared and nothing is launched, the answer is `number`, which the calling case writes itself, and the result stands byte for byte as it stood. The corrected record then starts through the boundary over the scripted stages under the same latch: the start returns `OK` behind one call of the reserve and one arrival at the stages, its token's handle answers, and its stop reports the whole release.
///
/// The case that calls this rejects a load that does not judge its member, a refusal made behind the reservation, a refusal under another member's number or under a stage's, and a refused start that writes its result.
fn returned_ahead_of_the_reservation(member: &str, number: i32, change: fn(&mut Config)) {
    use std::cell::Cell;

    let scene = Scripted::new();
    let mut refused = config();
    change(&mut refused);
    let record = stated(&refused);
    let mut result = Untouched::<StartResult>::new();
    let (prepared, launched) = (Cell::new(0), Cell::new(false));
    let first_half = |config: Config| reserved(config, scene.reserve());
    let counted = |entries: u32| {
        prepared.set(prepared.get() + 1);
        tables::prepare(entries)
    };
    // A record the checks let through is read at the reservation it took: its held start is dropped here, ahead of the scripted stages, which hold the fixture's own counts.
    let unlaunched = |_| {
        launched.set(true);
        Err(StartError::Started)
    };
    // SAFETY: the record's pointers name storage `record` holds, and the out-parameter is the case's own.
    let code = unsafe {
        calls::start_over(
            &record.record,
            result.out(),
            first_half,
            counted,
            unlaunched,
        )
    };
    assert_eq!(
        scene.counts(),
        (0, 0),
        "`{member}`: the start took the reservation and returned {code}"
    );
    assert_eq!((prepared.get(), launched.get()), (0, false), "`{member}`");
    assert_eq!(code, number, "`{member}`");
    assert!(result.untouched(), "`{member}`");

    let valid = stated(&config());
    let mut result = sentinel::<StartResult>();
    let start = |config| scene.start(config, None);
    let code = start_over(&valid.record, &mut result, start);
    assert_eq!(code, OK, "`{member}` corrected");
    assert_eq!(scene.counts(), (1, 1), "`{member}` corrected");
    let mut now = sentinel::<u64>();
    assert_eq!(now_us(handle_of(result.runtime), &mut now), OK);
    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(result.runtime, &mut report), OK);
    let whole = StopReport {
        outcome_present: PRESENT,
        held_present: ABSENT,
        held: 0,
        stages_present: ABSENT,
        stages_count: 0,
        stages: [0; abi::STAGES],
        outcome: abi::outcome(Outcome::Stopped),
    };
    assert_eq!(
        report, whole,
        "`{member}` corrected: the release ran to its end"
    );
}

/// A record whose client's fetch boxes are one below its fetch window returns the number of `fetch_boxes` ahead of the start's reservation, and the corrected record starts and stops under the same latch.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn fetch_boxes_below_the_fetch_window_return_their_number_ahead_of_the_reservation_and_the_corrected_record_starts()
 {
    returned_ahead_of_the_reservation("fetch_boxes", CLIENTS_FETCH_BOXES, |config| {
        config.clients[0].fetch.boxes = config.clients[0].fetch.window - 1;
    });
}

/// A record whose clients' fetch boxes together stand one above the receive pool's count less the reserve returns the number of `fetch_boxes` ahead of the start's reservation, and the corrected record starts and stops under the same latch. The fixture's receive pool holds 34 buffers of which the reserve keeps 2, so 33 boxes are one more than the 32 that serve data. The case rejects a load that leaves the bound to the start's driver stage: such a start takes its reservation behind the load's checks and ahead of every stage, and returns the driver's stage's number behind a spent start.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn fetch_boxes_above_the_receive_pool_s_count_less_the_reserve_return_their_number_ahead_of_the_reservation()
 {
    returned_ahead_of_the_reservation("fetch_boxes", CLIENTS_FETCH_BOXES, |config| {
        config.clients[0].fetch.boxes = 33;
    });
}

/// A stop spends its runtime once, and the handle's calls stay behind it. Ahead of the stop the runtime gives its handle's token, the same one at each call, and the clock read through that token stands between two reads of the handle's own clock; a stop with no report to write spends nothing. Behind the stop a second stop and a handle asked of the runtime are refused, each with nothing written, and the clock and the counters still answer through the token taken before: the clock again between two reads of the handle's own, which no fixed answer is.
#[test]
fn a_stop_spends_its_runtime_once_and_the_handle_s_calls_stay_behind_it() {
    let runtime = started(proven());
    let token = handle_of(runtime);
    assert_eq!(handle_of(runtime), token);
    let direct = tables::resolve(token).expect("the token names the runtime's handle");
    // The handle's own clock, read until it stands above `floor`.
    let above = |floor: u64, moves: &str| {
        let waited = Instant::now();
        loop {
            let now_us = direct.now_us();
            if now_us > floor {
                break now_us;
            }
            assert!(waited.elapsed() < PROMPT, "{moves}");
            std::hint::spin_loop();
        }
    };
    let ahead = above(0, "the handle's clock leaves zero");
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

    let mut again = Untouched::<StopReport>::new();
    assert_eq!(stop(runtime, again.out()), REFUSED);
    assert!(again.untouched());
    let mut asked = Untouched::<HandleToken>::new();
    assert_eq!(handle(runtime, asked.out()), REFUSED);
    assert!(asked.untouched());

    // Behind the stop the clock runs on. The boundary's first reading there is the one a frozen clock would keep, so the handle's own clock is read until it stands above a reading of its own behind that one, and the boundary's second reading stands between two of the handle's.
    let mut first = 0;
    assert_eq!(now_us(token, &mut first), OK);
    let reading = direct.now_us();
    let floor = above(reading, "the handle's clock runs on behind the stop");
    let mut second = 0;
    assert_eq!(now_us(token, &mut second), OK);
    let ceiling = direct.now_us();
    assert!(
        before <= first && first <= reading,
        "the clock behind the stop is the handle's own: {before}, {first}, {reading}"
    );
    assert!(
        floor <= second && second <= ceiling,
        "the clock behind the stop runs on: {floor}, {second}, {ceiling}"
    );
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
            let shell = Shell::new(
                Table::new(config.entries, config.limits()),
                config.clients.len(),
            );
            shells.push(Arc::downgrade(&shell));
            polled(shell, proven(), |_, _, _| {}, || {})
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
    let mut refused = Untouched::<u64>::new();
    let forged = HandleToken {
        slot: unasked.slot,
        generation: unasked.generation,
    };
    assert_eq!(now_us(forged, refused.out()), REFUSED);
    assert!(refused.untouched());
    let mut now = 0;
    assert_eq!(now_us(token, &mut now), OK);
}

/// The boundary's counters call leaves no note, and the handle's own call leaves one. Over a shell the case made, whose polling thread takes no note: a call through the boundary with the handle's token and the record's own size returns `OK`, writes its record, the mapping of the handle's copy, and leaves no note where none stood, so a C caller's read of the counters asks the polling thread no read of the port, whose members its record does not map. The handle's own call then leaves its note, and a second call through the boundary leaves that note standing: one take finds it, and a second finds none.
#[test]
fn the_boundary_s_counters_call_writes_its_record_and_leaves_no_note_and_the_handle_s_own_call_leaves_one()
 {
    let mut made = None;
    let stated = stated(&config());
    let mut result = sentinel::<StartResult>();
    let start = |config: Config| {
        let shell = Shell::new(
            Table::new(config.entries, config.limits()),
            config.clients.len(),
        );
        made = Some(Arc::clone(&shell));
        polled(shell, proven(), |_, _, _| {}, || {})
    };
    assert_eq!(start_over(&stated.record, &mut result, start), OK);
    let shell = made.expect("the start made the shell");
    let token = handle_of(result.runtime);
    let own = tables::resolve(token).expect("the token names the handle");

    let mut record = sentinel::<CountersRecord>();
    assert_eq!(counters(token, COUNTERS, &mut record), OK);
    assert_ne!(record, sentinel(), "the call wrote its record");
    assert_eq!(record, calls::snapshot(&own.counters_unnoted()));
    assert!(!shell.take_note(), "the boundary's call left no note");

    let _ = own.counters();
    assert_eq!(counters(token, COUNTERS, &mut record), OK);
    assert!(shell.take_note(), "the handle's own call left its note");
    assert!(!shell.take_note(), "one note, taken once");

    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(result.runtime, &mut report), OK);
}

/// The rows' call allocates nothing and leaves no note. Over a shell the case made, whose polling side reports one row in its first turn and takes no note: a call with room for the row returns `OK` and writes it, this thread's count of allocations stands where it stood ahead of the call, behind one allocation of the case's own that shows the counter counts, and no note stands behind the call, so a C caller's read of the rows asks the polling thread no read of the port.
///
/// The case rejects a call that collects the rows' records into a vector ahead of its write, and one that reads the handle's counters through the call that leaves its note.
#[test]
fn the_rows_call_allocates_nothing_and_leaves_no_note() {
    let mut made = None;
    let stated = stated(&config());
    let mut result = sentinel::<StartResult>();
    let row = held(5, true);
    let start = |config: Config| {
        let shell = Shell::new(
            Table::new(config.entries, config.limits()),
            config.clients.len(),
        );
        made = Some(Arc::clone(&shell));
        polled(shell, proven(), reporting(vec![row]), || {})
    };
    assert_eq!(start_over(&stated.record, &mut result, start), OK);
    let shell = made.expect("the start made the shell");
    let token = handle_of(result.runtime);
    assert_eq!(reported(token), 1);

    let stood = sentinel::<abi::PeerRow>();
    let mut rows = [stood; 2];
    let mut count = u32::MAX;
    let counted = crate::instrument::allocations();
    drop(std::hint::black_box(Vec::<u8>::with_capacity(1)));
    assert_eq!(
        crate::instrument::allocations(),
        counted + 1,
        "the counter counts this thread's allocations"
    );
    let before = crate::instrument::allocations();
    let code = peers(token, ROW, rows.as_mut_ptr(), 2, &mut count);
    assert_eq!(
        crate::instrument::allocations(),
        before,
        "the rows' call allocated"
    );
    assert_eq!((code, count, rows), (OK, 1, [calls::row(&row), stood]));
    assert!(!shell.take_note(), "the rows' call left no note");
    assert_eq!(stop(result.runtime, &mut sentinel::<StopReport>()), OK);
}

/// A token that names nothing is refused by every call that takes one, the rows' call among them, with nothing written: the all-zero token, a slot no runtime holds, and a live runtime's slot at another generation, one above its own and one that differs from it above its low word alone. A null out-parameter is refused the same way.
///
/// The case rejects a rows' call that reads its token's generation in the low word alone, which answers the last of the four tokens.
#[test]
fn a_token_that_names_nothing_and_a_null_out_parameter_are_refused_with_nothing_written() {
    let runtime = started(proven());
    let token = handle_of(runtime);
    let strangers = [
        (0, 0),
        (u32::MAX, runtime.generation),
        (runtime.slot, runtime.generation + 1),
        (runtime.slot, runtime.generation + (1 << 32)),
    ];
    for (slot, generation) in strangers {
        let (runtime, token) = (
            RuntimeToken { slot, generation },
            HandleToken { slot, generation },
        );
        let mut asked = Untouched::<HandleToken>::new();
        assert_eq!(handle(runtime, asked.out()), REFUSED);
        assert!(asked.untouched());
        let mut report = Untouched::<StopReport>::new();
        assert_eq!(stop(runtime, report.out()), REFUSED);
        assert!(report.untouched());
        let mut now = Untouched::<u64>::new();
        assert_eq!(now_us(token, now.out()), REFUSED);
        assert!(now.untouched());
        let mut record = Untouched::<CountersRecord>::new();
        assert_eq!(counters(token, COUNTERS, record.out()), REFUSED);
        assert!(record.untouched());
        let mut rows = Untouched::<abi::PeerRow>::new();
        let mut count = Untouched::<u32>::new();
        assert_eq!(peers(token, ROW, rows.out(), 1, count.out()), REFUSED);
        assert!(rows.untouched() && count.untouched());
    }
    assert_eq!(handle(runtime, std::ptr::null_mut()), REFUSED);
    assert_eq!(now_us(token, std::ptr::null_mut()), REFUSED);
    assert_eq!(counters(token, COUNTERS, std::ptr::null_mut()), REFUSED);
    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(runtime, &mut report), OK, "the runtime was not spent");
}

/// Storage of a record's alignment that is shorter than the counters' record: a call that reads or writes the record it was passed, or forms a reference to one, ahead of its test of the size, leaves this allocation, which the interpreter lane reports.
#[repr(C, align(8))]
struct Short([u8; 64]);

/// The counters' call at another size than the library's own writes nothing, one byte above, one below and zero alike, and over storage of a smaller size than the record it reads and writes none of it; the call at the library's own size then writes the snapshot.
#[test]
fn the_counters_call_at_another_size_writes_nothing_and_the_own_size_then_reads() {
    let runtime = started(proven());
    let token = handle_of(runtime);
    let mut refused = Untouched::<CountersRecord>::new();
    for size in [COUNTERS + 1, COUNTERS - 1, 0] {
        let code = counters(token, size, refused.out());
        assert_eq!(code, REFUSED, "size {size}");
        assert!(refused.untouched(), "size {size}");
    }
    let mut short = Short([0xA5; 64]);
    let size = size_of::<Short>() as u32;
    assert_eq!(counters(token, size, (&raw mut short).cast()), REFUSED);
    assert!(short.0.iter().all(|&byte| byte == 0xA5));
    let mut record = sentinel::<CountersRecord>();
    assert_eq!(counters(token, COUNTERS, &mut record), OK);
    assert_ne!(record, sentinel());
    let mut report = sentinel::<StopReport>();
    assert_eq!(stop(runtime, &mut report), OK);
}

/// `StopReport` carries `Outcome::Contained` for an unproven port stop and `Outcome::Stopped` for a proven stop. For a held release, completion of `ReleaseStage::Undo` proves the stop. `held_present` independently indicates whether `held` identifies a release stage. A stop that read its release names no stage of the start: `stages_present` reads absent in each of its reports, the contained ones among them, so a caller tells them from a stop that returned on a containment's notice. Each release stage has a unique nonzero ABI value.
#[test]
fn a_stop_s_report_states_an_unproven_stop_and_a_held_stage() {
    let mut report = sentinel::<StopReport>();
    let unproven = started(Ok(ReleaseReport::default()));
    assert_eq!(stop(unproven, &mut report), OK);
    let contained = StopReport {
        outcome_present: PRESENT,
        held_present: ABSENT,
        held: 0,
        stages_present: ABSENT,
        stages_count: 0,
        stages: [0; abi::STAGES],
        outcome: abi::outcome(Outcome::Contained),
    };
    assert_eq!(report, contained);

    let held = started(Err(Held {
        stage: ReleaseStage::PortClose,
        cause: Cause::Expired,
        ran: vec![ReleaseStage::PortStop, ReleaseStage::Undo],
    }));
    assert_eq!(stop(held, &mut report), OK);
    let at_the_close = StopReport {
        held_present: PRESENT,
        held: abi::release_stage(ReleaseStage::PortClose),
        outcome: abi::outcome(Outcome::Stopped),
        ..contained
    };
    assert_eq!(report, at_the_close);

    let unproven_and_held = started(Err(Held {
        stage: ReleaseStage::ReceivePool,
        cause: Cause::Expired,
        ran: vec![ReleaseStage::PortStop],
    }));
    assert_eq!(stop(unproven_and_held, &mut report), OK);
    let at_a_pool = StopReport {
        held_present: PRESENT,
        held: abi::release_stage(ReleaseStage::ReceivePool),
        ..contained
    };
    assert_eq!(report, at_a_pool);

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
    // Names every stage with no catch-all arm, so a later stage stops the cases' build until the list above holds it.
    for stage in stages {
        match stage {
            ReleaseStage::PortBack
            | ReleaseStage::CallerStop
            | ReleaseStage::PortStop
            | ReleaseStage::ReceivePool
            | ReleaseStage::HeaderPool
            | ReleaseStage::PayloadPool
            | ReleaseStage::Undo
            | ReleaseStage::PortClose
            | ReleaseStage::CallerDetach
            | ReleaseStage::EnvironmentFinish
            | ReleaseStage::ViewDrop
            | ReleaseStage::ArenaRelease => {}
        }
    }
    let numbers: std::collections::BTreeSet<u32> =
        stages.into_iter().map(abi::release_stage).collect();
    assert_eq!(numbers.len(), stages.len(), "two stages share a number");
    assert!(!numbers.contains(&0), "zero numbers no stage");
}

/// The time a wake of another thread must arrive within.
pub(super) const PROMPT: Duration = Duration::from_secs(30);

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
    let (end, ended) = mpsc::channel();
    let stopping = thread::spawn(move || {
        let _ = end.send(stop(runtime, &mut sentinel::<StopReport>()));
    });
    (at_close.recv_timeout(PROMPT)).expect("the stop closed admission and waits on its thread");

    let (refuse, refused) = mpsc::channel();
    let again = thread::spawn(move || {
        let mut report = Untouched::<StopReport>::new();
        let code = stop(runtime, report.out());
        let _ = refuse.send((code, report.untouched()));
    });
    let twice = refused.recv_timeout(PROMPT);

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
    let nothing = Ok((REFUSED, true));
    assert_eq!(
        twice, nothing,
        "a second stop is refused while the first waits"
    );
    assert_eq!(codes, Ok((OK, OK)), "both answered while the stop waited");
    let ended = ended.recv_timeout(PROMPT);
    assert_eq!(ended, Ok(OK), "the first stop returns once released");
    stopping.join().expect("the stopping thread ends");
    again.join().expect("the second stop's thread ends");
    reading.join().expect("the reading thread ends");
}

/// A number above every 32-bit one, so a counter that lost its high half on the way reads another value.
const WIDE: u64 = 1 << 32;

/// The counters' record holds each counter in the member of its name: every counter of the handle, of the engine's fetch report and of the driver's counts of refused gets holds a number no other holds, each above the 32-bit ones, and the record holds that number under the same name. An absent report reads absent by its own presence member, whatever the other report is, and its members read zero. The client port's seven members and the four behind them, the driver's failed polls with its last failure and the port's two counts of recoveries, hold numbers of their own, and the port's link reads lost: no member of the record holds one of them, since the record maps none of them. The datagrams received, the frames refused as too late, the count of turns and the longest turn hold numbers of their own, and the record maps none of the four.
#[test]
fn a_snapshot_holds_each_counter_in_the_member_of_its_name() {
    let counters = Counters {
        fetch: Some(FetchReport {
            get_retries: WIDE + 4,
            ack_retries: WIDE + 5,
            gap_acks: WIDE + 6,
            parked_answers: WIDE + 7,
            reordered: WIDE + 8,
            dropped: WIDE + 9,
            data_pressure: WIDE + 10,
            outcomes: OutcomeCounts {
                complete: WIDE + 11,
                missing: WIDE + 12,
                pressure: WIDE + 13,
                failed: WIDE + 14,
                incomplete: WIDE + 15,
                timed_out: WIDE + 16,
                cancelled: WIDE + 17,
                session_ended: WIDE + 18,
            },
            gets_per_datagram: std::array::from_fn(|at| WIDE + 100 + at as u64),
            first_send_us: WIDE + 19,
            first_sends: std::array::from_fn(|at| WIDE + 200 + at as u64),
        }),
        refusals: Some(AdmissionRefusals {
            no_session: WIDE + 20,
            receive_pressure: WIDE + 21,
            request_pressure: WIDE + 22,
            unrouted: WIDE + 23,
        }),
        entries_in_use: WIDE + 1,
        busy: WIDE + 2,
        late_results: WIDE + 3,
        strangers: WIDE + 35,
        received: WIDE + 39,
        stale: WIDE + 40,
        bw_in_allowance_exceeded: Some(WIDE + 24),
        bw_out_allowance_exceeded: Some(WIDE + 25),
        pps_allowance_exceeded: Some(WIDE + 26),
        conntrack_allowance_exceeded: Some(WIDE + 27),
        linklocal_allowance_exceeded: Some(WIDE + 28),
        rx_missed: Some(WIDE + 29),
        port_read_us: Some(WIDE + 30),
        failed_polls: Some(WIDE + 31),
        last_failure: Some(Some(32)),
        port_resets: Some(WIDE + 33),
        port_recoveries: Some(WIDE + 34),
        link: Link::Lost,
        poll_turns: WIDE + 36,
        poll_longest_us: Some(WIDE + 39),
        key_epoch: (1 << 16) + 37,
        rekeys_decided: WIDE + 38,
    };
    // SAFETY: the record is integers alone, and zero is a value of each.
    let nothing: CountersRecord = unsafe { std::mem::zeroed() };
    let quiet = CountersRecord {
        entries_in_use: WIDE + 1,
        busy: WIDE + 2,
        late_results: WIDE + 3,
        strangers: WIDE + 35,
        rekeys_decided: WIDE + 38,
        fetch_present: ABSENT,
        refusals_present: ABSENT,
        key_epoch: (1 << 16) + 37,
        ..nothing
    };
    let refusals_alone = CountersRecord {
        refusals_no_session: WIDE + 20,
        refusals_receive_pressure: WIDE + 21,
        refusals_request_pressure: WIDE + 22,
        refusals_unrouted: WIDE + 23,
        refusals_present: PRESENT,
        ..quiet
    };
    let fetch_alone = CountersRecord {
        fetch_get_retries: WIDE + 4,
        fetch_ack_retries: WIDE + 5,
        fetch_gap_acks: WIDE + 6,
        fetch_parked_answers: WIDE + 7,
        fetch_reordered: WIDE + 8,
        fetch_dropped: WIDE + 9,
        fetch_data_pressure: WIDE + 10,
        fetch_complete: WIDE + 11,
        fetch_missing: WIDE + 12,
        fetch_pressure: WIDE + 13,
        fetch_failed: WIDE + 14,
        fetch_incomplete: WIDE + 15,
        fetch_timed_out: WIDE + 16,
        fetch_cancelled: WIDE + 17,
        fetch_session_ended: WIDE + 18,
        fetch_gets_per_datagram: [100, 101, 102, 103, 104, 105, 106, 107].map(|count| WIDE + count),
        fetch_first_send_us: WIDE + 19,
        fetch_first_sends: std::array::from_fn(|at| WIDE + 200 + at as u64),
        fetch_present: PRESENT,
        ..quiet
    };
    let both = CountersRecord {
        refusals_no_session: WIDE + 20,
        refusals_receive_pressure: WIDE + 21,
        refusals_request_pressure: WIDE + 22,
        refusals_unrouted: WIDE + 23,
        refusals_present: PRESENT,
        ..fetch_alone
    };
    let (fetch, refusals) = (counters.fetch, counters.refusals);
    let rows = [
        (fetch, refusals, both),
        (fetch, None, fetch_alone),
        (None, refusals, refusals_alone),
        (None, None, quiet),
    ];
    for (fetch, refusals, record) in rows {
        let stated = Counters {
            fetch,
            refusals,
            ..counters
        };
        let (fetch, refusals) = (fetch.is_some(), refusals.is_some());
        assert_eq!(
            calls::snapshot(&stated),
            record,
            "the fetch report present: {fetch}; the refusals: {refusals}"
        );
    }
}

/// The rows' call, with each argument as a C caller passes it.
fn peers(
    handle: HandleToken,
    size: u32,
    rows: *mut abi::PeerRow,
    capacity: u32,
    count: *mut u32,
) -> i32 {
    // SAFETY: each case passes a null pointer, a pointer off its alignment, which the call refuses unread, or storage of its own frame that holds `capacity` rows and one count.
    unsafe { calls::counters_peers(handle, size, rows, capacity, count) }
}

/// The library's own size of a row, as a C caller's `sizeof` gives it.
const ROW: u32 = size_of::<abi::PeerRow>() as u32;

/// A row of the handle whose every value follows from `seed`, each member another number: with an active session, admitted and under no fault where `active`, and else opening, not admitted and under a fault.
fn held(seed: u8, active: bool) -> PeerRow {
    let number = u32::from(seed);
    let session = ActiveSession {
        owner_nonce: [seed; 16],
        shard: Shard::new(number + 1).expect("premise: a shard number"),
        tenure: Tenure {
            generation: ShardGeneration::new(WIDE - u64::from(seed))
                .expect("premise: a generation"),
            epoch: ActivatedEpoch::new(2 * number + 6).expect("premise: an activated epoch"),
            host: Exhid::new([seed + 1; 16]).expect("premise: a host identifier"),
        },
    };
    PeerRow {
        slot: number + 2,
        admitted: active,
        fault: Shard::new(number + 3).filter(|_| !active),
        session: SessionObserved {
            state: if active {
                SessionState::Active
            } else {
                SessionState::Opening
            },
            activations: WIDE + u64::from(seed),
            active: active.then_some(session),
        },
        other_version: None,
    }
}

/// A row's record holds each value of the handle's row in the member of its name, and marks each absent value. With an active session the five members under `active_present` hold the session's nonce, shard and tenure, and the fault reads absent and zero; with none they read absent and zero, and the fault reads present with its shard. The admission, the fault, the state and the active session are each read from their own value: a session that serves reads beside a fault, no admission and a failed opening, no session beside no fault and no admission, and an admission beside a failed opening and no session. Each state has a number of its own above zero, and so has each of the two admissions.
///
/// The case rejects a record that exchanges two members of one width, the admission and the session's presence among them, whose numbers are the same two; one that writes a present value's member where the value is absent; one presence member for the fault and the session together; an admission, a fault's presence, a state or a session's presence read from another of the four; and two states under one number.
#[test]
fn a_row_s_record_holds_each_value_in_the_member_of_its_name() {
    let with_session = abi::PeerRow {
        activations: WIDE + 7,
        tenure_generation: WIDE - 7,
        slot: 9,
        admitted: abi::admitted(true),
        fault_present: ABSENT,
        fault: 0,
        state: abi::session_state(SessionState::Active),
        active_present: PRESENT,
        shard: 8,
        tenure_epoch: 20,
        owner_nonce: [7; 16],
        tenure_host: [8; 16],
    };
    assert_eq!(calls::row(&held(7, true)), with_session);
    let without = abi::PeerRow {
        activations: WIDE + 7,
        tenure_generation: 0,
        slot: 9,
        admitted: abi::admitted(false),
        fault_present: PRESENT,
        fault: 10,
        state: abi::session_state(SessionState::Opening),
        active_present: ABSENT,
        shard: 0,
        tenure_epoch: 0,
        owner_nonce: [0; 16],
        tenure_host: [0; 16],
    };
    assert_eq!(calls::row(&held(7, false)), without);
    // No one of the admission, the fault, the state and the active session follows from another: a session that serves beside a fault, no admission and a failed opening, no session with nothing else, and an admission beside a failed opening and no session.
    let faulted = PeerRow {
        admitted: false,
        fault: Shard::new(10),
        session: SessionObserved {
            state: SessionState::Failed,
            ..held(7, true).session
        },
        ..held(7, true)
    };
    let beside_a_fault = abi::PeerRow {
        admitted: abi::admitted(false),
        fault_present: PRESENT,
        fault: 10,
        state: abi::session_state(SessionState::Failed),
        ..with_session
    };
    assert_eq!(calls::row(&faulted), beside_a_fault);
    let no_session = |admitted, state| PeerRow {
        admitted,
        fault: None,
        session: SessionObserved {
            state,
            ..held(7, false).session
        },
        ..held(7, false)
    };
    let idle = abi::PeerRow {
        fault_present: ABSENT,
        fault: 0,
        state: abi::session_state(SessionState::Idle),
        ..without
    };
    assert_eq!(calls::row(&no_session(false, SessionState::Idle)), idle);
    let failed = abi::PeerRow {
        admitted: abi::admitted(true),
        state: abi::session_state(SessionState::Failed),
        ..idle
    };
    assert_eq!(calls::row(&no_session(true, SessionState::Failed)), failed);
    let states = [
        SessionState::Idle,
        SessionState::Opening,
        SessionState::Active,
        SessionState::Failed,
    ];
    // Names every state with no catch-all arm, so a later one stops the cases' build until the list holds it.
    for state in states {
        match state {
            SessionState::Idle
            | SessionState::Opening
            | SessionState::Active
            | SessionState::Failed => {}
        }
    }
    let numbers: std::collections::BTreeSet<u32> =
        states.into_iter().map(abi::session_state).collect();
    assert_eq!(numbers.len(), states.len(), "two states share a number");
    assert!(!numbers.contains(&0), "zero numbers no state");
    assert_ne!(abi::admitted(false), abi::admitted(true));
    assert!(abi::admitted(false) != 0 && abi::admitted(true) != 0);
}

/// The rows are written whole or not at all. Into room for three or for four, three rows are written in endpoint order and what stood behind them stays; into room for two or for none, nothing is written; and the count is three each time. No row with no room writes nothing through a null pointer.
///
/// The case rejects a write of the prefix that fits, a write in another order, a write past the rows held, and a count of the rows written in place of the rows held.
#[test]
fn the_rows_are_written_in_order_where_the_room_holds_them_all_and_none_where_it_does_not() {
    let three = [held(1, true), held(2, false), held(3, true)];
    let stood = sentinel::<abi::PeerRow>();
    let write = |room: usize| {
        let mut rows = [stood; 4];
        // SAFETY: the array holds four rows, and `room` is four at the most.
        let count = unsafe { calls::written(&three, rows.as_mut_ptr(), room) };
        (count, rows)
    };
    let records = three.each_ref().map(calls::row);
    let whole = [records[0], records[1], records[2], stood];
    assert_eq!(write(3), (3, whole));
    assert_eq!(write(4), (3, whole));
    assert_eq!(write(2), (3, [stood; 4]), "a row short");
    assert_eq!(write(0), (3, [stood; 4]), "no room");
    // SAFETY: no row is held and the room is zero, so the pointer is not read.
    let none = unsafe { calls::written(&[], std::ptr::null_mut(), 0) };
    assert_eq!(none, 0);
}

/// A polling side that reports `rows` once, beside counters of five strangers, in its first turn.
fn reporting(rows: Vec<PeerRow>) -> impl FnMut(&Shell, &mut Vec<Work>, u64) + Send + 'static {
    let mut reported = false;
    move |shell, _, _| {
        if !std::mem::replace(&mut reported, true) {
            let counters = crate::net::driver::Counters {
                strangers: 5,
                received: 0,
                stale: 0,
                ..quiet()
            };
            shell.report(counters, Some(&mut rows.clone().into_iter()), 0);
        }
    }
}

/// The count of rows the handle holds once the polling side's first turn has reported, read through the call with no room.
fn reported(handle: HandleToken) -> u32 {
    let began = Instant::now();
    loop {
        let mut count = u32::MAX;
        assert_eq!(peers(handle, ROW, std::ptr::null_mut(), 0, &mut count), OK);
        if count > 0 {
            return count;
        }
        assert!(
            began.elapsed() < PROMPT,
            "the polling thread reports its rows"
        );
        thread::yield_now();
    }
}

/// The rows' call over a runtime of one endpoint: with room for the row it writes the count and the row, whose active session reads absent, and leaves the place behind it; with no room it writes the count alone; a capacity above the cap of a configuration's lists is no refusal, and the call writes the one row into such an array; the counters' record of the same turn holds the strangers; and behind the stop the row still reads.
///
/// The case rejects a call that writes a row into a capacity short of the count, one that writes no count there, one that writes past the rows it holds, one that holds the capacity to the lists' cap, and a stop that takes the rows away.
#[test]
fn the_rows_call_writes_the_count_and_the_row_or_the_count_alone() {
    let row = held(4, false);
    let runtime = started_over(&config(), proven(), reporting(vec![row]), || {});
    let handle = handle_of(runtime);
    assert_eq!(reported(handle), 1);
    let stood = sentinel::<abi::PeerRow>();
    let mut rows = [stood; 2];
    let mut count = u32::MAX;
    assert_eq!(peers(handle, ROW, rows.as_mut_ptr(), 2, &mut count), OK);
    assert_eq!((count, rows), (1, [calls::row(&row), stood]));
    assert_eq!(rows[0].active_present, ABSENT);
    let mut rows = [stood; 2];
    let mut count = u32::MAX;
    assert_eq!(peers(handle, ROW, rows.as_mut_ptr(), 0, &mut count), OK);
    assert_eq!(
        (count, rows),
        (1, [stood; 2]),
        "a capacity short of the count"
    );
    let wide = abi::LIST_CAP + 1;
    let mut many = vec![stood; wide as usize];
    let mut count = u32::MAX;
    assert_eq!(peers(handle, ROW, many.as_mut_ptr(), wide, &mut count), OK);
    assert_eq!(
        (count, many[0], many[1]),
        (1, calls::row(&row), stood),
        "a capacity above the lists' cap"
    );
    let mut record = sentinel::<CountersRecord>();
    assert_eq!(counters(handle, COUNTERS, &mut record), OK);
    assert_eq!(record.strangers, 5);
    assert_eq!(stop(runtime, &mut sentinel::<StopReport>()), OK);
    let mut count = u32::MAX;
    assert_eq!(peers(handle, ROW, rows.as_mut_ptr(), 2, &mut count), OK);
    assert_eq!((count, rows[0]), (1, calls::row(&row)), "behind the stop");
}

/// Ahead of the first finished turn the rows' call answers a runtime that holds no row: over a polling side that reports nothing, with room for two rows and with none, it returns `OK`, writes a count of 0 and leaves each row of the array as it stood.
///
/// The case rejects a call that refuses a handle whose runtime has finished no turn, and one that writes an empty row into the room it was given where it holds none.
#[test]
fn the_rows_call_ahead_of_the_first_finished_turn_writes_a_count_of_zero_and_no_row() {
    let runtime = started(proven());
    let handle = handle_of(runtime);
    let stood = sentinel::<abi::PeerRow>();
    for capacity in [2, 0] {
        let mut rows = [stood; 2];
        let mut count = u32::MAX;
        let code = peers(handle, ROW, rows.as_mut_ptr(), capacity, &mut count);
        assert_eq!(
            (code, count, rows),
            (OK, 0, [stood; 2]),
            "a capacity of {capacity}"
        );
    }
    assert_eq!(stop(runtime, &mut sentinel::<StopReport>()), OK);
}

/// A caller that names two endpoints in one slot starts, and its rows show both. The record states a slot of an owner and its standby as a C caller writes it: two peers, two clients and one slot whose list holds both endpoints. Through the boundary the hosted client's start takes it over the bring-up's scripted stages and writes its runtime's token, and the rows' call then writes the count of two and a row for each endpoint, each under slot 0, not admitted and with no active session, since no owner answers there, with the place behind them as it stood. A boundary that reads one endpoint of the slot's list, or a start that refuses the record, fails here. No C program reads these rows: the case holds the calls the header's functions wrap.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_record_of_two_endpoints_in_one_slot_starts_and_the_rows_call_writes_a_row_for_each() {
    let mut pair = config();
    config_tests::paired_at_one_address(&mut pair);
    let scene = Scripted::new();
    let start = |config| scene.start(config, None);
    let mut result = sentinel::<StartResult>();
    assert_eq!(start_over(&stated(&pair).record, &mut result, start), OK);
    let handle = handle_of(result.runtime);
    assert_eq!(
        reported(handle),
        2,
        "a row for each endpoint the slot lists"
    );
    let stood = sentinel::<abi::PeerRow>();
    let mut rows = [stood; 3];
    let mut count = u32::MAX;
    assert_eq!(peers(handle, ROW, rows.as_mut_ptr(), 3, &mut count), OK);
    assert_eq!((count, rows[2]), (2, stood));
    for row in &rows[..2] {
        let read = (row.slot, row.admitted, row.fault_present);
        assert_eq!(read, (0, abi::admitted(false), ABSENT), "{row:?}");
        assert_eq!(
            (row.activations, row.active_present),
            (0, ABSENT),
            "{row:?}"
        );
    }
    assert_eq!(stop(result.runtime, &mut sentinel::<StopReport>()), OK);
}

/// A later client's refusal crosses the boundary under the number of its kind's field, which the header writes: 112, a client's `batch`, for a standby's batch of no datagram, the number the same batch of the first client has. The record has no member for a client's index. A numbering that answers a later client's refusal with 110, the number of the client list, fails here.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_later_client_s_refusal_has_the_number_of_its_kind_s_field() {
    let number = |client: usize| {
        let mut pair = config();
        config_tests::paired(&mut pair);
        pair.clients[client].batch = 0;
        refusal_number(pair)
    };
    assert_eq!([number(0), number(1)], [112, 112]);
}

/// Each refused argument of the rows' call returns `KESTRIKE_REFUSED` and leaves the rows and the count as they stood: a size one above a row's own, one below it and zero, a count that is null or off its alignment, an array that is null beside a capacity or off a row's alignment, and a token that names no handle. A misplaced array is refused over a runtime that holds no row as well, where no write would follow it. The same call with every argument whole then writes the count and the row.
///
/// The case rejects a call that writes the count ahead of its checks, one that reads the array at a size it was not built for, one that takes each size from one up to a row's own, one that takes a misplaced pointer as it is, and one that judges the array only where it holds a row to write.
#[test]
fn every_refused_argument_of_the_rows_call_writes_no_row_and_no_count() {
    let runtime = started_over(&config(), proven(), reporting(vec![held(4, true)]), || {});
    let handle = handle_of(runtime);
    assert_eq!(reported(handle), 1);
    let stood = sentinel::<abi::PeerRow>();
    let mut rows = [stood; 2];
    let mut count = sentinel::<u32>();
    let untouched = count;
    let at = rows.as_mut_ptr();
    let word: *mut u32 = &mut count;
    let nothing = HandleToken {
        slot: u32::MAX,
        generation: handle.generation,
    };
    let unreported = started(proven());
    let rowless = handle_of(unreported);
    let refused = [
        ("another size of a row", peers(handle, ROW + 1, at, 2, word)),
        (
            "one size below a row's own",
            peers(handle, ROW - 1, at, 2, word),
        ),
        ("a size of zero", peers(handle, 0, at, 2, word)),
        (
            "a null count",
            peers(handle, ROW, at, 2, std::ptr::null_mut()),
        ),
        (
            "a count off its alignment",
            peers(handle, ROW, at, 2, word.wrapping_byte_add(1)),
        ),
        (
            "a null array beside a capacity",
            peers(handle, ROW, std::ptr::null_mut(), 1, word),
        ),
        (
            "an array off a row's alignment",
            peers(handle, ROW, at.wrapping_byte_add(4), 1, word),
        ),
        (
            "a token that names nothing",
            peers(nothing, ROW, at, 2, word),
        ),
        (
            "a null array beside a capacity, with no row held",
            peers(rowless, ROW, std::ptr::null_mut(), 1, word),
        ),
        (
            "an array off a row's alignment, with no row held",
            peers(rowless, ROW, at.wrapping_byte_add(4), 1, word),
        ),
    ];
    for (argument, code) in refused {
        assert_eq!(code, REFUSED, "{argument}");
    }
    assert_eq!(stop(unreported, &mut sentinel::<StopReport>()), OK);
    assert_eq!((count, rows), (untouched, [stood; 2]));
    assert_eq!(peers(handle, ROW, at, 2, word), OK);
    assert_eq!((count, rows[0].active_present), (1, PRESENT));
    assert_eq!(stop(runtime, &mut sentinel::<StopReport>()), OK);
}
