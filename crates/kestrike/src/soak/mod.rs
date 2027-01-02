//! The production-volume soak: one owner-thread tool that drives the
//! canonical fill, read, invalidate, release and pressure workload against
//! one [`Volume`], checks every byte it reads against content it generates
//! itself, and keeps every unfinished operation in a bounded ledger.
//!
//! The workload draws each decision through the simulation's choice
//! contract, one recording chooser per window, so a seed fixes the inputs
//! while completions and timing are observed. A window ends once
//! `cut_every` operations settled or [`STEPS_PER_WINDOW`] steps ran, so a
//! device that settles nothing bounds the tape a window records; its cut
//! writes the identities still unresolved, which carry into the next
//! window, and the digest of the window's decision tape. Admission keeps the ledger within its capacity,
//! and each checkpoint requires the storage's lease credits equal to the
//! leases the ledger holds. A ledger at capacity refuses the next operation
//! as inconclusive, drops nothing and cuts the window.
//!
//! The receipt is JSON lines under the shared artifact envelope, section
//! `soak`: one line per cut and one final lifecycle line, each carrying
//! cumulative Cancelled, Stalled and Missing violation counts. The lifecycle
//! line's `session` is the session the volume opened under, zero for a
//! bootstrap that never opened, and its `tenure_session` is the session the
//! run's serving authority holds, taken from the soak store before attach. [`Soak::close`]
//! releases every held lease, performs read-back, cuts the window if a step ran or an entry settled since the
//! last cut, polls terminals and overdue reads,
//! requests cancellation of every live read, then closes the
//! volume until it quiesces within its patience; a stop the volume does not
//! prove leaves the receipt counting the commands the table still owns.
//!
//! The soak stands in for the invalidation feed: it gives a feed position only to an
//! invalidation that returned `Ok` and advances coverage to it.

mod acceptance;
#[cfg(test)]
mod acceptance_tests;
mod bound;
mod failure;
mod inputs;
mod marked;
mod monitor;
mod open;
mod output;
#[cfg(test)]
mod output_tests;
mod partial;
mod policy;

use monitor::{Publication, Read};
#[cfg(test)]
mod bound_tests;
#[cfg(test)]
mod first_format_tests;
#[cfg(test)]
mod full_ledger_tests;
#[cfg(test)]
mod held_lease_tests;
#[cfg(test)]
mod monitor_tests;
#[cfg(test)]
mod reach_tests;
mod receipt;
mod release;
#[cfg(test)]
mod release_tests;
mod run_lines;
#[cfg(test)]
mod scripted;
#[cfg(test)]
mod second_failure_tests;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
mod second_host_tests;
#[cfg(test)]
mod second_store_tests;
#[cfg(test)]
mod shared_store_tests;
#[cfg(test)]
pub(crate) mod stepped;
pub(crate) mod store;
#[cfg(test)]
mod unserving_tests;
#[cfg(all(test, target_os = "linux"))]
mod writer_tests;

pub use acceptance::{
    CORE_AT_ZERO, Judged, Selected, Unjudged, core_bounded, device_acceptance, exit_status, helped,
    limits_as_errors, selected,
};
#[cfg(test)]
pub(crate) use bound::complain_within;
pub use bound::{
    BoundConfig, CLOCK_BRACKET_NS, CLOCK_READ_ATTEMPTS, SMOKE_BOUND, complain, names_mappings,
    owner_clock_reading, soak_bound, soak_status, startup_notice,
};
pub(crate) use bound::{core_below, cpu_below, current_cpu};
pub use failure::{FillCause, ReceiptError};
pub use inputs::{Given, InForce, environment_refusal, no_iommu};
#[cfg(any(test, feature = "measure"))]
pub(crate) use open::{Step, begin_replay, format, read_step, window_open};
#[cfg(test)]
pub(crate) use output::writers_joined;
pub use receipt::Receipt;
pub(crate) use receipt::digested;
pub(crate) use release::OwnUnregister;
#[cfg(test)]
pub(crate) use scripted::{FAULT, Fault, SHARD_WRITES};
#[cfg(test)]
pub(crate) use store::{
    gated_client, planted, recorded_tenure_authority, tenancy, tenure_authority,
};

#[cfg(any(test, feature = "measure"))]
pub(crate) use store::{
    Draw, Records, RecordsRefused, Tenancy, bounded_limits, draw, draw_bounded,
};
pub use store::{Locked, STORE_DIR, recorded_layout};

use std::io::Write;
use std::num::NonZeroU8;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::host::renewal::Renewal;
use crate::sim::action::ActionKind as Action;
use crate::sim::choice::{Candidate, Chooser, Domain, Site};
use crate::storage::{
    BeginError, Decision, Disk, ExtentLease, FillPublishError, FillReserveError, FormatId,
    InvalidateError, LookupError, MaintainError, MaintainReport, MetadataOutcome, OpenReason,
    Platform, QuiesceProgress, Quiesced, ReadEvent, ReadOp, ReadRefusal, ReadStatus, ReceiveError,
    Refusal, RefusalReason, Registration, RemovedMember, Storage, StoreLabel, SubmitRefusal,
    Volume, WorkBudget, WritableFill,
};

/// The actions the soak draws among, in code order, the order the chooser's candidates require.
const WORKLOAD: [Action; 6] = [
    Action::Fill,
    Action::Acquire,
    Action::Read,
    Action::Release,
    Action::Invalidate,
    Action::Pressure,
];

fn candidate(action: Action) -> Candidate {
    let mut bytes = [0u8; 16];
    bytes[0] = action as u8;
    Candidate(bytes)
}

#[cfg(test)]
thread_local! {
    pub(crate) static PLANT_NO_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(crate) static CLOSE_AT_LOOKUP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(crate) static AT_ADVANCE: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static AT_FLUSH: std::cell::RefCell<Option<Box<dyn FnMut() -> bool>>> = const { std::cell::RefCell::new(None) };
    /// `Witnesses::served` as the thread's last poll ahead of a close left it.
    pub(crate) static SERVED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(crate) static AT_READ_BACK: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static AT_QUIESCE: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static AT_EXPIRY: std::cell::RefCell<Option<AtExpiry>> = const { std::cell::RefCell::new(None) };
    pub(crate) static ABORTED: std::cell::Cell<Option<Aborted>> = const { std::cell::Cell::new(None) };
    pub(crate) static AT_ENTRY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(crate) static AGE_FILL: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
    pub(crate) static IN_BUDGET: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(crate) type AtExpiry = Box<dyn FnMut(bool)>;

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AbortSite {
    Entry,
    Poll,
    FinalTake,
}

/// The test build records an `Aborted` where the soak aborts a fill: `failed` is whether a failed write terminal was applied, `outstanding` counts the fill's write commands still awaiting a terminal, and `site` is the close's entry, a poll's pause step or the close's final take.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Aborted {
    pub(crate) key: u8,
    pub(crate) failed: bool,
    pub(crate) outstanding: u32,
    pub(crate) site: AbortSite,
}

const ACTOR: u16 = 1;
const fn site(site: u16) -> Site {
    Site {
        domain: Domain::Workload,
        actor: ACTOR,
        site,
    }
}
const ACTION: Site = site(1);
const KEY: Site = site(2);
const LENGTH: Site = site(3);
const TRIES: usize = 4;
/// Steps a window holds at most; each step records up to three decisions.
pub const STEPS_PER_WINDOW: u32 = 4096;

/// A due shard-record read fails the run [`SoakFailure::Unrenewed`] where it is the [`CLOSED_READS`]th in a row
/// to return [`open::Step::Closed`]. The close asks for no such count: it fails the run so at one sample of the
/// record window that reads closed.
pub const CLOSED_READS: u32 = 3;

#[derive(Debug, Clone, Copy)]
pub struct SoakConfig {
    pub seed: u64,
    /// Keys the workload spans, each `key(n)` for `n` below it.
    pub keys: NonZeroU8,
    /// The largest body a fill draws; every fill carries no metadata.
    pub body_cap: usize,
    /// Ledger capacity: held leases, live reads and the open fill at once.
    /// `bound::admit` requires `capacity > pressure + SHAPE.read_ops + 1`.
    pub capacity: usize,
    /// Leases the soak holds at most, below `capacity`.
    pub pressure: usize,
    /// Settled operations per window.
    pub cut_every: u32,
    /// How long each read's verdict, one fill's writes, the close's read
    /// drain, its quiesce, or the controller's disable may each take. Read
    /// deadlines, a fill's age and the close's drain and quiesce use microseconds since the run began.
    pub patience: Duration,
}

/// The workload the tool and the hardware smoke run.
pub const SMOKE: SoakConfig = SoakConfig {
    seed: 1,
    keys: NonZeroU8::new(32).unwrap(),
    body_cap: 200_000,
    capacity: 16,
    pressure: 4,
    cut_every: 64,
    patience: Duration::from_secs(30),
};

pub fn key(n: u8) -> [u8; 32] {
    let mut key = [0u8; 32];
    key[..8].copy_from_slice(b"soak-key");
    key[31] = n;
    key
}

/// Generation `generation` of key `n`, `len` bytes: a function of the three only.
pub fn content(n: u8, generation: u32, len: usize) -> Vec<u8> {
    let mut state = (u64::from(n) << 32 | u64::from(generation)) ^ 0x9E37_79B9_7F4A_7C15;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect()
}

/// Why a soak failed; the first failure ends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoakFailure {
    /// A complete read of key `key` returned bytes other than its generation's content, or a read of it that ended
    /// `Quiesced`, or that the soak's own cancel ended, held bytes that are no first part of that content.
    Bytes {
        key: u8,
        generation: u32,
    },
    /// A Cancelled terminal; the soak authorizes one through its own
    /// accepted `cancel_read` request on that exact read.
    Cancelled {
        run: u64,
        id: u64,
        op: ReadOp,
    },
    /// A live read whose deadline sweep recorded an overdue verdict.
    /// `deadline` is microseconds since the run began.
    Stalled {
        run: u64,
        id: u64,
        op: ReadOp,
        deadline: u64,
    },
    /// A missing publication whose residency obligation still holds.
    Missing {
        key: u8,
        generation: u32,
    },
    /// A read of a published key ended neither complete nor cancelled.
    Read {
        key: u8,
        status: ReadStatus,
    },
    /// The volume refused a read of a published key with `refusal`;
    /// exhausted read operations, exhausted response buffers, a full command
    /// table and a full device queue are the refusals the soak absorbs.
    Refused {
        key: u8,
        refusal: ReadRefusal,
    },
    /// The storage refused to begin a fill of key `key` with `error`. A
    /// key's attempt in progress and full fill slots are the refusals the
    /// soak retries later; the soak's one thread holds no gate between its
    /// calls, so a contended gate is a poisoned one.
    Begin {
        key: u8,
        error: BeginError,
    },
    /// A fill's admission, reservation, receive or publication was refused,
    /// its write failed, or it did not finish within the patience. A full
    /// volume, a full table or pool, the lease limit and a full index are
    /// the refusals the soak retries later.
    Fill {
        key: u8,
        cause: FillCause,
    },
    /// A lookup of a published key failed with `error`. The lease and retain
    /// limits are refusals a later step retries. A Missing lookup is judged
    /// against the publication's residency obligation.
    Lookup {
        key: u8,
        error: LookupError,
    },
    /// An invalidation of a published key failed with `error`; an unpaid
    /// budget is the refusal a later step retries.
    Invalidate {
        key: u8,
        error: InvalidateError,
    },
    /// A coverage advance to the last assigned feed position refused with `error` while the storage was open.
    Coverage {
        error: crate::storage::CoverageError,
    },
    /// The storage's lease credits disagreed with the leases the ledger holds
    /// and the credit its live fill holds.
    Credits {
        leases: usize,
        reported: Option<usize>,
    },
    /// A read ended that the ledger did not hold.
    Untracked,
    Inconclusive,
    /// The volume's bootstrap refused, its format failed, or a metadata write failed for good, with this outcome.
    Metadata {
        outcome: MetadataOutcome,
    },
    /// The volume reached `Readiness::Withheld` while storage admission remained open, ending the soak.
    Withheld,
    /// The serving authority never reached `Serving`, so the volume admitted no fill or read and the run proves
    /// nothing; it replaces a failure [`follows_from_not_serving`](Self::follows_from_not_serving) names and leaves
    /// every other failure.
    NeverServing,
    /// Maintenance found its root gate poisoned, an inner gate busy or
    /// poisoned, a table malformed or a commit contended `contended` times,
    /// or its expiry sweep drew no clock sample. The soak's one thread holds
    /// no gate while it maintains, so the count is poisoned or malformed
    /// state. Maintenance's other refusals pass without failing the run.
    Maintenance {
        contended: usize,
        clock_unavailable: bool,
    },
    /// A SIGTERM, SIGINT or SIGHUP ended the run before its duration. The run's results cover the interval up
    /// to the interruption.
    Interrupted,
    /// `error` classifies the failure to write the receipt line. `withdrawn` holds the cause of an authority
    /// withdrawal, when present.
    Receipt {
        error: ReceiptError,
        withdrawn: Option<crate::failover::serving::Cause>,
    },
    /// `cause` identifies why the owner withdrew.
    Withdrawn {
        cause: crate::failover::serving::Cause,
    },
    /// The store returned an error of class `class` during a shard-record read.
    Records {
        class: crate::failover::report::StoreClass,
        error: crate::storage::store::StoreError,
    },
    /// The tenure's record window closed and no read renewed it. A due shard-record read records this where it
    /// is the [`CLOSED_READS`]th in a row to answer [`open::Step::Closed`]. The close records it with no such
    /// count, where one sample of the window reads closed with no withdrawal behind it: at its entry, at a
    /// blocked pass of its read-back and at the pass that ends the read-back. `reads` counts the consecutive due
    /// reads that answered [`open::Step::Closed`] since the last renewal, zero where none did. `store` comes from
    /// the last of those responses and is `None` where none stands.
    Unrenewed {
        reads: u32,
        store: Option<crate::failover::report::StoreClass>,
    },
    /// On the record basis, the soak requires an enrolled read that ties the tenure's label to the run.
    Label,
}

pub(crate) fn registrant_lines(
    outcome: MetadataOutcome,
    seen: impl Iterator<Item = crate::failover::evidence::Pair>,
) -> Option<String> {
    use crate::storage::{GateRefusal, GateStep};
    let refusal = match outcome {
        MetadataOutcome::Unfenced(
            refusal @ (GateRefusal::ForeignRegistrant
            | GateRefusal::CommandFailed(GateStep::Acquire)),
        ) => refusal,
        _ => return None,
    };
    let lines: Vec<String> = seen
        .map(|pair| {
            let host: String = pair.exhid.bytes().iter().map(|byte| format!("{byte:02x}")).collect();
            format!(
                "kestrike-soak: the serving authority's last Report beside {refusal:?} lists another registrant: host ID {host}, key {:#018x}",
                pair.key.encode()
            )
        })
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

impl SoakFailure {
    /// Whether a volume that never reached `Serving` explains this failure: it admits no fill and no read, so a fill
    /// refused by the volume, a refused or incomplete read, or a lookup or invalidation that finds no published key
    /// follow from it. A storage-level begin refusal, bytes that differ, a Cancelled terminal, a stalled read, a
    /// missing publication, or a coverage, ledger, bootstrap, withdrawal, maintenance, interrupt or receipt failure
    /// stands on its own: each of the three monitor failures names a read or a publication the volume admitted.
    pub fn follows_from_not_serving(&self) -> bool {
        match self {
            Self::Fill { .. }
            | Self::Read { .. }
            | Self::Refused { .. }
            | Self::Lookup { .. }
            | Self::Invalidate { .. } => true,
            Self::Bytes { .. }
            | Self::Cancelled { .. }
            | Self::Stalled { .. }
            | Self::Missing { .. }
            | Self::Begin { .. }
            | Self::Coverage { .. }
            | Self::Credits { .. }
            | Self::Untracked
            | Self::Inconclusive
            | Self::Metadata { .. }
            | Self::Withheld
            | Self::NeverServing
            | Self::Maintenance { .. }
            | Self::Interrupted
            | Self::Receipt { .. }
            | Self::Withdrawn { .. }
            | Self::Records { .. }
            | Self::Unrenewed { .. }
            | Self::Label => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inconclusive {
    /// The ledger was full; the soak admitted nothing further.
    Ledger,
}

/// What [`Soak::sample`] read of the record window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sample {
    /// The run is off the record basis, or the window read open and no withdrawal stands behind the sample.
    Open,
    /// The window read closed and no withdrawal stands behind the sample.
    Closed,
    /// A withdrawal stands: one that stood ahead of the call, which then takes no sample, or one that the sample
    /// was the first to see.
    Withdrawn,
}

struct Filling<'s, 'a, P: Platform> {
    id: u64,
    fill: WritableFill<'s, 'a, P>,
    key: u8,
    generation: u32,
    taken: usize,
    bytes: Vec<u8>,
    /// [`Soak::now`] in microseconds when the fill began. The value is signed so that a test can set it below zero.
    begun: i128,
    /// Once `pause()` sets `paused`, the flag stays set for the lifetime of the fill.
    /// During close, the soak calls `pause()` on the open fill.
    /// Each poll of a paused fill returns to `pause()`.
    paused: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Witnesses {
    /// A read the volume refused because every read operation was live.
    pub queue_full: bool,
    /// A read still live across a cut.
    pub held_read: bool,
    /// Maintenance evicted to keep the volume's headroom, or a fill's reservation met a full volume, full object slots or a full index.
    pub near_capacity: bool,
    /// A fill and its exact read after a pressure's leases released.
    pub healed: bool,
    /// A poll ahead of the close observed the serving authority in `Serving`.
    pub served: bool,
}

/// How a soak's close ended.
pub enum Closed<'s, 'a, P: Platform, D: Disk> {
    /// The volume quiesced with every obligation settled.
    Drained(Volume<'s, 'a, P, D>),
    /// The volume's stop stayed unproven; it keeps the custody the receipt names.
    Retained(Volume<'s, 'a, P, D>),
}

pub struct Ended<'s, 'a, P: Platform, D: Disk, W> {
    pub closed: Closed<'s, 'a, P, D>,
    pub failure: Option<SoakFailure>,
    pub replaced: Option<SoakFailure>,
    pub receipt: W,
}

/// One soak over one storage and its volume.
pub struct Soak<'s, 'a, P: Platform, D: Disk, W: Write> {
    storage: &'s Storage<P>,
    volume: Volume<'s, 'a, P, D>,
    reader: Registration<'s, P>,
    config: SoakConfig,
    receipt: W,
    started: Instant,
    chooser: Chooser,
    window: u64,
    settled: u32,
    /// Steps since the last cut.
    stepped: u32,
    /// Each key's expected content and publication allocation, with its
    /// residency obligation. With `fingerprints`, the allocation names the
    /// exact publication.
    published: Vec<Option<Publication>>,
    /// During `read_back`, `whole[key]` records whether a complete read has matched the key's expected bytes
    /// since the call began.
    whole: Vec<bool>,
    /// Each key's index fingerprint, derived once in `Soak::new`, or `0` when
    /// [`Storage::route`] returns `None` (an unindexed or drained storage,
    /// or one with every shard disabled). The soak's shared borrow of the
    /// storage keeps its keyed hash state fixed, so one derivation serves
    /// every publication of the key.
    fingerprints: Vec<u64>,
    next_generation: u32,
    next_id: u64,
    /// The ledger: every held lease and live read, each with its identity,
    /// and the open fill in `filling`.
    leases: Vec<(u64, ExtentLease<'s, P>)>,
    pub(crate) reads: Vec<Read>,
    filling: Option<Filling<'s, 'a, P>>,
    witnesses: Witnesses,
    pressured: bool,
    aborted_fill: bool,
    heal: Option<u64>,
    refused: u64,
    /// The feed position of the last invalidation that returned `Ok`: positions go only to those, in order, so every lower one returned `Ok` and the soak advances coverage to each as it is assigned.
    feed: u64,
    failure: Option<SoakFailure>,
    replaced: Option<SoakFailure>,
    named: bool,
    /// `close` waits for the registrant write to finish before writing its own lines to standard error.
    naming: Option<bound::Complaint>,
    cancelled: u64,
    stalled: u64,
    missing: u64,
    formatted: bool,
    label: Option<store::VolumeLabel>,
    adopted: Option<FormatId>,
    live: bool,
    enrolled: bool,
    closed_reads: u32,
    closed_store: Option<crate::failover::report::StoreClass>,
    closures: u64,
    paused_turns: u64,
    closed_total: u64,
    was_paused: bool,
    closing: bool,
    unheard: bool,
    #[cfg(test)]
    pub(crate) clock: Option<stepped::Stepped>,
    #[cfg(test)]
    observe_cancel: Option<fn(&Read)>,
    events: Vec<ReadEvent<'a>>,
    /// The simulated device each poll ticks.
    #[cfg(test)]
    pub(crate) device: Option<crate::storage::owner_fixture::SimControl>,
    /// The work budget an invalidation gets in place of the soak's own, so a test can exhaust it.
    #[cfg(test)]
    pub(crate) invalidation_budget: Option<usize>,
}

/// Window `window`'s recording chooser, its one actor launched.
fn window_chooser(seed: u64, window: u64) -> Chooser {
    let mut chooser = Chooser::record(seed ^ window, &[ACTION, KEY, LENGTH]);
    chooser.launch(ACTOR);
    chooser
}

fn budget() -> WorkBudget {
    WorkBudget::new(1 << 16)
}

/// Ends the residency obligation of each publication whose key's
/// fingerprint and allocation both equal `removed`'s.
fn end_residency(
    fingerprints: &[u64],
    published: &mut [Option<Publication>],
    removed: RemovedMember,
) {
    for (fingerprint, publication) in fingerprints.iter().zip(published) {
        if *fingerprint == removed.fingerprint
            && let Some(publication) = publication
            && publication.allocation == removed.allocation
        {
            publication.resident = false;
        }
    }
}

impl<'s, 'a, P: Platform, D: Disk, W: Write> Soak<'s, 'a, P, D, W> {
    pub fn new(
        storage: &'s Storage<P>,
        mut volume: Volume<'s, 'a, P, D>,
        reader: Registration<'s, P>,
        config: SoakConfig,
        receipt: W,
    ) -> Self {
        volume.guard_first_format();
        // A `poll_storage` call can emit up to one chunk and one outcome per read operation. It applies terminals while the output has at least two spare slots.
        let events = crate::net::tick_events(&volume.read_shape()).max(8);
        Self {
            storage,
            volume,
            reader,
            config,
            receipt,
            started: Instant::now(),
            chooser: window_chooser(config.seed, 0),
            window: 0,
            settled: 0,
            stepped: 0,
            published: (0..config.keys.get()).map(|_| None).collect(),
            whole: vec![false; usize::from(config.keys.get())],
            fingerprints: (0..config.keys.get())
                .map(|n| {
                    storage
                        .route(&key(n))
                        .map_or(0, |route| route.fingerprint())
                })
                .collect(),
            next_generation: 0,
            next_id: 0,
            leases: Vec::with_capacity(config.capacity),
            reads: Vec::with_capacity(config.capacity),
            witnesses: Witnesses::default(),
            pressured: false,
            aborted_fill: false,
            heal: None,
            filling: None,
            refused: 0,
            feed: 0,
            failure: None,
            replaced: None,
            named: false,
            naming: None,
            cancelled: 0,
            stalled: 0,
            missing: 0,
            formatted: false,
            label: None,
            adopted: None,
            live: false,
            enrolled: false,
            closed_reads: 0,
            closed_store: None,
            closures: 0,
            paused_turns: 0,
            closed_total: 0,
            was_paused: false,
            closing: false,
            unheard: false,
            #[cfg(test)]
            clock: None,
            #[cfg(test)]
            observe_cancel: None,
            events: Vec::with_capacity(events),
            #[cfg(test)]
            device: None,
            #[cfg(test)]
            invalidation_budget: None,
        }
    }

    pub fn failure(&self) -> Option<SoakFailure> {
        self.failure
    }

    pub fn witnesses(&self) -> Witnesses {
        self.witnesses
    }

    pub fn windows(&self) -> u64 {
        self.window
    }

    /// The last assigned feed position.
    #[cfg(test)]
    pub(crate) fn feed(&self) -> u64 {
        self.feed
    }

    /// Whether key `n` holds a published generation.
    #[cfg(test)]
    pub(crate) fn is_published(&self, n: u8) -> bool {
        self.published[usize::from(n)].is_some()
    }

    /// Ledger entries now, each a held lease, a live read or the open fill.
    pub fn unsettled(&self) -> usize {
        self.leases.len() + self.reads.len() + usize::from(self.filling.is_some())
    }

    pub fn unresolved(&self) -> Vec<u64> {
        let leases = self.leases.iter().map(|&(id, _)| id);
        let reads = self.reads.iter().map(|read| read.id);
        leases
            .chain(reads)
            .chain(self.filling.as_ref().map(|filling| filling.id))
            .collect()
    }

    /// Changes what the soak expects of key `n`, so its next complete read mismatches.
    #[cfg(test)]
    pub(crate) fn misremember(&mut self, n: u8, generation: u32, len: usize) {
        if let Some(expected) = &mut self.published[usize::from(n)] {
            expected.generation += generation;
            expected.len += len;
        }
    }

    /// During close, `fail` gives an incoming non-rerun failure precedence over a recorded rerun failure.
    fn fail(&mut self, failure: SoakFailure) {
        let withdrawal = self
            .volume
            .authority_withdrawal()
            .filter(|_| self.witnesses.served);
        let failure = match (failure, withdrawal) {
            (failure, Some(cause)) if failure.follows_from_not_serving() => {
                SoakFailure::Withdrawn { cause }
            }
            (
                SoakFailure::Receipt {
                    error,
                    withdrawn: None,
                },
                withdrawn,
            ) => SoakFailure::Receipt { error, withdrawn },
            (failure, _) => failure,
        };
        let closing = self.closing;
        let served = self.witnesses.served;
        let rerun = |failure: &SoakFailure| {
            failure.reruns() || (!served && failure.follows_from_not_serving())
        };
        let reruns = rerun(&failure);
        let withdraws = matches!(failure, SoakFailure::Withdrawn { .. });
        match (&mut self.failure, failure) {
            (
                Some(SoakFailure::Receipt {
                    withdrawn: withdrawn @ None,
                    ..
                }),
                SoakFailure::Withdrawn { cause },
            ) => *withdrawn = Some(cause),
            (Some(recorded), failure)
                if closing
                    && ((rerun(recorded) && !reruns)
                        || (withdraws && recorded.yields_to_withdrawal())) =>
            {
                self.replaced = Some(std::mem::replace(recorded, failure));
            }
            (recorded, failure) => {
                recorded.get_or_insert(failure);
            }
        }
    }

    /// `interrupt` records that a close request ended the run, so the run fails as
    /// [`SoakFailure::Interrupted`] and its receipt says so.
    pub fn interrupt(&mut self) {
        self.fail(SoakFailure::Interrupted);
    }

    pub(crate) fn begin(&mut self, line: &str, records: Option<&mut Renewal<'_>>) {
        self.record(line, records, true);
    }

    fn room(&self) -> Result<(), Inconclusive> {
        if self.unsettled() >= self.config.capacity {
            return Err(Inconclusive::Ledger);
        }
        Ok(())
    }

    fn admit(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn choose(&mut self, site: Site, bound: u64) -> u64 {
        self.chooser.bounded(site, 0, bound).unwrap_or(0)
    }

    /// Draws and runs one action, then polls the volume; at `cut_every`
    /// settled operations or [`STEPS_PER_WINDOW`] steps, checks the ledger
    /// and cuts the window.
    ///
    /// # Errors
    ///
    /// `Inconclusive` when the ledger refused the action; the soak then
    /// fails as [`SoakFailure::Inconclusive`], since it proves nothing past
    /// that point.
    pub fn step(&mut self) -> Result<(), Inconclusive> {
        self.step_with(None)
    }

    pub(crate) fn step_with(
        &mut self,
        mut records: Option<&mut Renewal<'_>>,
    ) -> Result<(), Inconclusive> {
        if let Some(records) = records.as_deref_mut() {
            self.enrolled |= records.enrolled().is_some();
            if self.renew(records) {
                let _ = self.volume.close();
                self.stepped += 1;
                return Ok(());
            }
        }
        let paused = self.observed_pause();
        let looking = self.volume.looking();
        let outcome = if paused {
            self.paused_turns += 1;
            self.pause();
            Ok(())
        } else if looking {
            Ok(())
        } else {
            self.act()
        };
        self.poll_with(records.as_deref_mut());
        self.stepped += u32::from(!paused && !looking);
        if outcome.is_err() {
            self.refused += 1;
            self.fail(SoakFailure::Inconclusive);
        }
        if self.settled >= self.config.cut_every
            || self.stepped >= STEPS_PER_WINDOW
            || outcome.is_err()
        {
            self.cut(records);
        }
        outcome
    }

    fn act(&mut self) -> Result<(), Inconclusive> {
        let action = self
            .chooser
            .index(ACTION, 0, &WORKLOAD.map(candidate))
            .map_or(Action::Read, |at| WORKLOAD[at]);
        let n = self.choose(KEY, u64::from(self.config.keys.get())) as u8;
        match action {
            Action::Fill => self.fill(n),
            Action::Read => self.read(n),
            Action::Acquire => self.acquire(n),
            Action::Release => self.release(1),
            Action::Invalidate => self.invalidate(n),
            _ => self.pressure(n),
        }
    }

    #[cfg(test)]
    fn aborts(&self, filling: &Filling<'s, 'a, P>, site: AbortSite) {
        ABORTED.set(Some(Aborted {
            key: filling.key,
            failed: filling.fill.terminal_failed(&self.volume),
            outstanding: filling.fill.outstanding_commands(&self.volume),
            site,
        }));
    }

    /// One sample of the record window: the one that each pause check and each `Unrenewed` verdict of the soak
    /// takes.
    ///
    /// A withdrawal that stands ahead ends the call with no reading of the serving clock. The withdrawal is asked
    /// again behind the sample, since the sample can be the first to see one: a suspend is seen at a reading of
    /// the serving clock, which closes the window and withdraws the authority.
    fn sample(&mut self) -> Sample {
        if self.volume.window_basis() != Some(crate::storage::Basis::Record) {
            return Sample::Open;
        }
        if self.volume.authority_withdrawal().is_some() {
            return Sample::Withdrawn;
        }
        let open = self.volume.record_window_open();
        match self.volume.authority_withdrawal() {
            Some(_) => Sample::Withdrawn,
            None if open => Sample::Open,
            None => Sample::Closed,
        }
    }

    /// A record-basis turn pauses when no withdrawal stands ahead of the sample and the sample does not read open.
    /// A window that a withdrawal closed at this sample reads as paused, as one past its end does, and a
    /// withdrawal that stood ahead reads as not paused. A pause blocks workload actions; polling continues.
    fn paused(&mut self) -> bool {
        self.volume.authority_withdrawal().is_none() && self.sample() != Sample::Open
    }

    /// A turn that its shard read does not end calls `observed_pause()`, and so does each sample with a live read
    /// or an open fill ([`observe`](Self::observe)). Where a call sees an open-to-closed transition, `closures`
    /// differs from the admission count of each read admitted ahead of it, even if renewal reopens the window
    /// before the next turn.
    fn observed_pause(&mut self) -> bool {
        let paused = self.paused();
        self.closures += u64::from(paused && !self.was_paused);
        self.was_paused = paused;
        paused
    }

    /// The sample of the record window with a live read or an open fill: it counts an open-to-closed transition
    /// once and returns whether the window read closed. It touches no fill.
    ///
    /// [`gather`](Self::gather) takes it behind a poll's events, whose chunks it grants, and services the open fill
    /// there if the sample read closed or the fill was paused already. [`collect_ready`](Self::collect_ready) takes
    /// it behind its takes where it attempted a held grant or one of its takes ended a write of the open fill that
    /// the volume refused: such a grant, or the take that applied that write, can be the first call to meet the
    /// window's end, and the next turn's shard read can reopen the window, so the closure is counted ahead of that
    /// read.
    fn observe(&mut self) -> bool {
        (!self.reads.is_empty() || self.filling.is_some()) && self.observed_pause()
    }

    pub(crate) fn fill(&mut self, n: u8) -> Result<(), Inconclusive> {
        if self.published[usize::from(n)].is_some() || self.filling.is_some() {
            return Ok(());
        }
        self.room()?;
        let len = 1 + self.choose(LENGTH, self.config.body_cap as u64) as usize;
        let generation = self.next_generation;
        self.next_generation += 1;
        let attempt = match self.storage.begin_fill(
            &key(n),
            crate::storage::CacheVersion(0),
            TRIES,
            &mut budget(),
        ) {
            Ok(attempt) => attempt,
            Err(BeginError::InProgress | BeginError::FillSlotsFull) => {
                return Ok(());
            }
            Err(error) => {
                self.fail(SoakFailure::Begin { key: n, error });
                return Ok(());
            }
        };
        let Decision::Admit(admitted) = self.storage.decide_admission(Some(0), Some(len)) else {
            self.fail(SoakFailure::Fill {
                key: n,
                cause: FillCause::Admission,
            });
            return Ok(());
        };
        let fill = match attempt.reserve_storage(admitted, Some(0), Some(len), TRIES, &mut budget())
        {
            Ok(fill) => fill,
            Err(
                FillReserveError::ObjectSlotsFull
                | FillReserveError::PayloadFull
                | FillReserveError::CleanReserve
                | FillReserveError::IndexFull,
            ) => {
                self.witnesses.near_capacity = true;
                return Ok(());
            }
            Err(
                FillReserveError::RetiredPressure
                | FillReserveError::LeaseLimit
                | FillReserveError::Bootstrapping,
            ) => return Ok(()),
            // A storage-level fill is not asked whether the suffix log can take its record, so neither history
            // cause reaches the soak's fill; either one fails it, as every other cause below does.
            Err(
                FillReserveError::Withdrawn
                | FillReserveError::TornDown
                | FillReserveError::Layout(_)
                | FillReserveError::Closed
                | FillReserveError::BudgetExhausted
                | FillReserveError::Contended
                | FillReserveError::Superseded
                | FillReserveError::Corrupt
                | FillReserveError::WritesFailed
                | FillReserveError::HistoryUnready
                | FillReserveError::HistoryFull,
            ) => {
                self.fail(SoakFailure::Fill {
                    key: n,
                    cause: FillCause::Reservation,
                });
                return Ok(());
            }
        };
        self.filling = Some(Filling {
            id: self.admit(),
            fill,
            key: n,
            generation,
            taken: 0,
            bytes: content(n, generation, len),
            begun: i128::from(self.now()),
            paused: false,
        });
        Ok(())
    }

    /// Streams the open fill's bytes and publishes it once its writes completed.
    fn advance(&mut self) {
        let Some(mut filling) = self.filling.take() else {
            return;
        };
        #[cfg(test)]
        if let Some(mut hook) = AT_ADVANCE.take() {
            hook();
        }
        #[cfg(test)]
        if let Some(age) = AGE_FILL.take() {
            let age = i128::try_from(age.as_micros()).unwrap_or(i128::MAX);
            filling.begun = i128::from(self.now()).saturating_sub(age);
        }
        let progress = filling.fill.progress(&self.volume);
        if filling.paused
            || (progress.failed && !filling.fill.terminal_failed(&self.volume) && self.paused())
        {
            self.filling = Some(filling);
            self.pause();
            return;
        }
        if progress.failed || self.past(self.age(filling.begun)) {
            let cause = match progress.failed {
                true => FillCause::Write,
                false => FillCause::Overdue,
            };
            let key = filling.key;
            self.fail(SoakFailure::Fill { key, cause });
            filling.fill.abort();
            self.settled += 1;
            return;
        }
        if !progress.is_ready() {
            if progress.submitted_units < progress.len_units {
                match filling.fill.receive(
                    &mut self.volume,
                    &filling.bytes[filling.taken..],
                    &mut WorkBudget::with_io(0, usize::MAX, usize::MAX),
                ) {
                    Ok(count) => filling.taken += count,
                    Err(
                        ReceiveError::PoolExhausted
                        | ReceiveError::TableFull
                        | ReceiveError::Bootstrapping
                        | ReceiveError::Budget(_),
                    ) => {}
                    Err(ReceiveError::Closed) if !self.storage.is_closed() && self.paused() => {
                        self.filling = Some(filling);
                        self.pause();
                        return;
                    }
                    Err(_) => {
                        self.fail(SoakFailure::Fill {
                            key: filling.key,
                            cause: FillCause::Receive,
                        });
                        filling.fill.abort();
                        self.settled += 1;
                        return;
                    }
                }
            }
            self.filling = Some(filling);
            return;
        }
        let (n, len) = (filling.key, filling.bytes.len());
        match filling
            .fill
            .publish(&mut self.volume, u64::MAX, TRIES, &mut budget())
        {
            Ok(lease) => {
                self.published[usize::from(n)] = Some(Publication {
                    generation: filling.generation,
                    len,
                    allocation: lease.id(),
                    resident: true,
                });
                drop(lease);
                if self.pressured && self.unsettled() == 0 {
                    self.pressured = false;
                    self.settled += 1;
                    if self.read(n).is_ok() {
                        self.heal = self.reads.last().map(|read| read.id);
                    }
                    return;
                }
            }
            Err(FillPublishError::IndexFull) => {}
            Err(FillPublishError::Closed) if !self.storage.is_closed() && self.paused() => {
                self.aborted_fill = true;
            }
            Err(_) => self.fail(SoakFailure::Fill {
                key: n,
                cause: FillCause::Publication,
            }),
        }
        self.settled += 1;
    }

    fn lookup(&mut self, n: u8) -> Option<ExtentLease<'s, P>> {
        match self.reader.lookup(&key(n), TRIES, &mut budget()) {
            Ok(lease) => Some(lease),
            Err(LookupError::Missing) => {
                if let Some(Publication {
                    generation,
                    resident: true,
                    ..
                }) = &self.published[usize::from(n)]
                {
                    let generation = *generation;
                    self.missing += 1;
                    self.fail(SoakFailure::Missing { key: n, generation });
                }
                self.published[usize::from(n)] = None;
                None
            }
            Err(LookupError::LeaseLimit | LookupError::RetainLimit) => None,
            Err(error) => {
                self.fail(SoakFailure::Lookup { key: n, error });
                None
            }
        }
    }

    fn acquire(&mut self, n: u8) -> Result<(), Inconclusive> {
        if self.published[usize::from(n)].is_none() || self.leases.len() >= self.config.pressure {
            return Ok(());
        }
        self.room()?;
        if let Some(lease) = self.lookup(n) {
            let id = self.admit();
            self.leases.push((id, lease));
        }
        Ok(())
    }

    fn read(&mut self, n: u8) -> Result<(), Inconclusive> {
        let Some(Publication {
            generation, len, ..
        }) = &self.published[usize::from(n)]
        else {
            return Ok(());
        };
        let (generation, len) = (*generation, *len);
        self.room()?;
        let Some(lease) = self.lookup(n) else {
            return Ok(());
        };
        #[cfg(test)]
        if CLOSE_AT_LOOKUP.take() {
            self.storage.close();
        }
        match self.volume.read(lease, u64::MAX) {
            Ok(op) => {
                let id = self.admit();
                let (admitted_at, patience) = (self.now(), self.patience_us());
                self.reads.push(Read {
                    id,
                    run: self.volume.session(),
                    op,
                    admitted_at,
                    deadline: admitted_at.saturating_add(patience),
                    cancellation: None,
                    stalled: false,
                    key: n,
                    generation,
                    len,
                    bytes: Vec::with_capacity(len),
                    closures: self.closures,
                });
            }
            Err(refused) => match refused.refusal {
                ReadRefusal::OpsExhausted => self.witnesses.queue_full = true,
                ReadRefusal::PoolExhausted => {}
                ReadRefusal::Submit(
                    Refusal::TableFull { .. }
                    | Refusal::Device(SubmitRefusal {
                        reason: RefusalReason::QueueFull,
                        ..
                    }),
                ) => {}
                ReadRefusal::Closed | ReadRefusal::Submit(Refusal::Closed)
                    if !self.storage.is_closed() && self.paused() => {}
                refusal => self.fail(SoakFailure::Refused { key: n, refusal }),
            },
        }
        Ok(())
    }

    /// Releases the `count` oldest held leases.
    fn release(&mut self, count: usize) -> Result<(), Inconclusive> {
        let count = count.min(self.leases.len());
        self.leases.drain(..count);
        self.settled += count as u32;
        Ok(())
    }

    pub(crate) fn invalidate(&mut self, n: u8) -> Result<(), Inconclusive> {
        if self.published[usize::from(n)].is_none() {
            return Ok(());
        }
        let mut budget = budget();
        #[cfg(test)]
        if let Some(units) = self.invalidation_budget {
            budget = WorkBudget::new(units);
        }
        match self.storage.invalidate(&key(n), TRIES, &mut budget) {
            Ok(_) => {
                self.published[usize::from(n)] = None;
                self.settled += 1;
                self.assign();
            }
            Err(InvalidateError::BudgetExhausted) => {}
            Err(error) => self.fail(SoakFailure::Invalidate { key: n, error }),
        }
        Ok(())
    }

    /// An open storage over a present device refuses `Closed` only once its epoch count is exhausted, which fails the run.
    fn assign(&mut self) {
        self.feed += 1;
        match self.storage.advance_coverage(self.feed) {
            Ok(_) => {}
            Err(crate::storage::CoverageError::Closed)
                if self.storage.is_closed() || self.volume.is_lost() => {}
            Err(error) => self.fail(SoakFailure::Coverage { error }),
        }
    }

    /// Tops the held leases up to `pressure` with key `n`, issues reads until
    /// the ledger, the volume's read operations or 64 new ledger identities,
    /// the acquired leases included, stop them, then releases the leases; the
    /// next fill into an empty ledger heals.
    pub(crate) fn pressure(&mut self, n: u8) -> Result<(), Inconclusive> {
        let before = self.next_id;
        for _ in 0..self.config.pressure {
            self.acquire(n)?;
        }
        while self.room().is_ok() && self.next_id - before < 64 {
            let issued = self.next_id;
            self.read(n)?;
            if self.next_id == issued {
                break;
            }
        }
        self.release(self.leases.len())?;
        self.pressured |= self.next_id != before;
        Ok(())
    }

    /// The soak volume's metadata outcome.
    #[cfg(test)]
    pub(crate) fn metadata_outcome(&self) -> MetadataOutcome {
        self.volume.metadata_outcome()
    }

    fn check_metadata(&mut self, records: Option<&mut Renewal<'_>>) {
        if self.volume.readiness() == crate::storage::Readiness::Withheld
            && !self.storage.is_closed()
            && !self.volume.is_lost()
        {
            self.fail(SoakFailure::Withheld);
            return;
        }
        self.adopt();
        let outcome = match self.volume.metadata_outcome() {
            MetadataOutcome::Unformatted if records.is_none() && self.enrolled => None,
            MetadataOutcome::Unformatted if self.first_format_held() => {
                Some(MetadataOutcome::Unformatted)
            }
            MetadataOutcome::Unformatted => {
                self.format(records);
                None
            }
            // The soak subscribes to its storage's own feed from its first position once the RESET path's load completes.
            MetadataOutcome::Open
                if self.volume.readiness() == crate::storage::Readiness::Loaded =>
            {
                self.replay(records);
                None
            }
            MetadataOutcome::Bootstrapping | MetadataOutcome::Open => None,
            outcome => Some(outcome),
        };
        if let Some(outcome) = outcome {
            self.fail(SoakFailure::Metadata { outcome });
            self.disown(outcome);
            if !self.named
                && let Some(lines) = registrant_lines(outcome, self.volume.foreign_registrants())
            {
                self.named = true;
                self.naming = bound::Complaint::begun(lines);
            }
        }
    }

    fn first_format_held(&mut self) -> bool {
        let Some(held) = self.volume.first_format_held() else {
            return false;
        };
        if !self.named {
            self.named = true;
            bound::complain(format_args!(
                "kestrike-soak: the first format was held back: {held}"
            ));
        }
        true
    }

    fn adopt(&mut self) {
        let (Some(format), Some(label), None) =
            (self.volume.adoption(), &mut self.label, self.failure)
        else {
            return;
        };
        match label.write(StoreLabel::Committed(format)) {
            Ok(()) => {
                self.volume.adopt();
                self.adopted = Some(format);
                bound::complain(format_args!(
                    "kestrike-soak: soak store: this store held no label record, the form of an earlier build, and this run adopted the volume's roots of format {} as its own; its label record now holds that format committed",
                    open::digits(format)
                ));
            }
            Err(error) => self.fail(open::unwritten(&error)),
        }
    }

    fn disown(&mut self, outcome: MetadataOutcome) {
        let Some(label) = &mut self.label else {
            return;
        };
        let disowned = match (outcome, label.kept()) {
            (_, StoreLabel::Nothing) => false,
            (MetadataOutcome::StaleSession, _) => true,
            (MetadataOutcome::OtherDevice, kept) => kept == StoreLabel::Unrecorded,
            _ => false,
        };
        if disowned && let Err(error) = label.write(StoreLabel::Nothing) {
            open::unmarked(&error);
        }
    }

    fn format(&mut self, records: Option<&mut Renewal<'_>>) {
        let formatted = match &mut self.label {
            Some(_) if self.failure.is_some() => return,
            Some(label) => open::format_kept(&mut self.volume, label),
            None => open::format(&mut self.volume, records),
        };
        match formatted {
            Ok(()) => {
                self.formatted |= self.volume.metadata_outcome() != MetadataOutcome::Unformatted
            }
            Err(failure) => self.fail(failure),
        }
    }

    fn replay(&mut self, records: Option<&mut Renewal<'_>>) {
        if records.is_none() && self.enrolled {
            return;
        }
        let committed = match &mut self.label {
            Some(label) => open::commit_kept(&self.volume, label),
            None => Ok(()),
        };
        let replayed = committed.and_then(|()| open::begin_replay(&mut self.volume, records));
        if let Err(failure) = replayed {
            self.fail(failure);
        }
    }

    fn renew(&mut self, records: &mut Renewal<'_>) -> bool {
        #[cfg(test)]
        if PLANT_NO_READ.get() {
            return false;
        }
        let step = open::read_step(&mut self.volume, records);
        if let (Ok(_), Some(cause)) = (&step, self.volume.authority_withdrawal()) {
            self.fail(SoakFailure::Withdrawn { cause });
            return true;
        }
        match step {
            Ok(open::Step::Idle) => false,
            Ok(open::Step::Renewed) => {
                self.closed_reads = 0;
                self.closed_store = None;
                false
            }
            Ok(open::Step::Closed { store }) => {
                self.closed_reads = self.closed_reads.saturating_add(1);
                self.closed_total = self.closed_total.saturating_add(1);
                self.closed_store = store;
                let ended = self.closed_reads >= CLOSED_READS;
                if ended {
                    self.fail(SoakFailure::Unrenewed {
                        reads: self.closed_reads,
                        store,
                    });
                }
                ended
            }
            Err(failure) => {
                self.fail(failure);
                true
            }
        }
    }

    fn reason(&self) -> OpenReason {
        match self.failure {
            _ if self.live && self.formatted => OpenReason::OpenedFresh,
            _ if self.live => OpenReason::OpenedCold,
            Some(SoakFailure::Records { error, .. }) => OpenReason::SingleReach(
                crate::failover::single_reach::SingleReachCheck::Records(error),
            ),
            _ => OpenReason::Metadata(self.volume.metadata_outcome()),
        }
    }

    pub fn poll(&mut self) {
        self.poll_with(None);
    }

    fn poll_with(&mut self, records: Option<&mut Renewal<'_>>) {
        self.collect(records, true);
    }

    fn maintain(&mut self) {
        let mut report = MaintainReport::default();
        let (fingerprints, published) = (&self.fingerprints, &mut self.published);
        let maintained = self
            .storage
            .maintain_into(&mut budget(), &mut report, |removed| {
                end_residency(fingerprints, published, removed);
            });
        match maintained {
            Ok(None) => {
                self.witnesses.near_capacity |= report.evicted > 0;
                if report.contended > 0 || report.clock_unavailable {
                    self.fail(SoakFailure::Maintenance {
                        contended: report.contended,
                        clock_unavailable: report.clock_unavailable,
                    });
                }
            }
            Err(MaintainError::Poisoned) => self.fail(SoakFailure::Maintenance {
                contended: 1,
                clock_unavailable: false,
            }),
            Ok(Some(_)) | Err(_) => {}
        }
    }

    fn witness_serving(&mut self) {
        if !self.closing {
            self.witnesses.served |=
                self.volume.authority_state() == crate::failover::serving::State::Serving;
            #[cfg(test)]
            SERVED.set(self.witnesses.served);
        }
    }

    fn collect(&mut self, records: Option<&mut Renewal<'_>>, maintains: bool) {
        self.collect_ready(records, maintains, None, false);
    }

    /// One poll of the volume at one reading of the soak's clock, which it returns: the events the poll gives and
    /// the checks behind them, with no sweep of the reads' deadlines.
    fn gather(&mut self, records: Option<&mut Renewal<'_>>, maintains: bool) -> u64 {
        #[cfg(test)]
        if let Some(device) = &self.device {
            device.tick(64);
        }
        if maintains {
            self.maintain();
        }
        self.advance();
        let now = self.now();
        let mut events = std::mem::take(&mut self.events);
        self.volume.poll_storage(now, &mut events);
        self.witness_serving();
        for event in events.drain(..) {
            match event {
                ReadEvent::Chunk { op, chunk, .. } => {
                    if let Some(read) = self.reads.iter_mut().find(|read| read.op == op) {
                        read.bytes.extend_from_slice(chunk.bytes());
                    }
                    drop(chunk);
                    let _ = self.volume.grant_read(op);
                }
                ReadEvent::Done { op, status, .. } => self.done(op, status),
            }
        }
        self.events = events;
        let closed = self.observe();
        if self
            .filling
            .as_ref()
            .is_some_and(|filling| closed || filling.paused)
        {
            self.pause();
        }
        self.check_metadata(records);
        // The replay inside `check_metadata` can take the authority to `Serving`.
        self.witness_serving();
        self.live |= self.volume.readiness() == crate::storage::Readiness::Live;
        now
    }

    /// One poll and the judgment of the reads' deadlines behind it, at the later of `limit` and a reading of the
    /// soak's clock.
    ///
    /// The poll ([`gather`](Self::gather)) is one whole poll and may dispatch: it gives a waiting read its command
    /// and submits what the volume's turn submits, as any poll does. Where no live read's deadline has come at the
    /// poll's reading and `whole` is false, the judgment has nothing to mark and the call ends behind the poll.
    /// Otherwise the soak takes what the device hands over ([`take`](Self::take)) before it judges, and no take
    /// releases a submission that waits: a take's pick reaps the device's completions and leaves each command the
    /// driver holds written and not yet released as it stands, one the poll wrote among them. On a device of kind
    /// `nvme` the poll can also leave a read that the shipped driver accepted and keeps, written to no queue of
    /// the device: a take's pick whose output has room tries to write that read to its queue pair
    /// (`SpdkDisk::submit_held`) and rings no submission doorbell for it, so no take releases it either. The
    /// read stays kept where that pick finds the driver not running, where it finds the driver's registration
    /// no longer ready, which turns the driver gone, and where the native layer refuses the read, which fails
    /// the driver.
    ///
    /// The taking has three exits: an idle take, an empty ledger, where no verdict is left for a take to change,
    /// and the bound. A take is idle where its pick took no entry from the device's queue, of a command or of
    /// none, it applied no terminal, and it left no completion it took waiting. The takes number at most the
    /// command slots the table holds occupied behind the poll, attached and abandoned alike, and one. That bound
    /// counts terminals and no entries of the device's queue. On a driver that defers what it accepts, as the
    /// shipped SPDK driver does, the second read that a take can write is released by no take, so no slot yields
    /// a second terminal within the takes: where each take ends a command, as many takes as the table held
    /// commands end them all, and the one further take leaves room for a single take that ends no command. A
    /// driver that hands a command to its device at the submit can end that second read within the takes. Its
    /// terminal is one the bound did not count: the bound is taken behind the poll, and the terminal settles no
    /// read, since the read that failed left the ledger with its failure in the take that wrote the second read.
    /// A take that applies that terminal and no other spends one of the bound and ends none of the commands the
    /// bound counted, and the one further take leaves room for it as for a take that ends no command. Where the
    /// ledger is empty by then, the taking has ended and that terminal waits for the next whole poll. A take
    /// spends one of the bound however many entries its pick takes, and a take whose pick takes only entries
    /// that end no command spends one and ends none: a completion that matches no command, a part of a read or a
    /// write that the driver itself split, whose end pushes nothing until the command's last part, and a
    /// completion that the driver's layer answers by writing its command again, which the shipped driver's
    /// connect rules out with a transport retry count of 0. Two takes that end none of the counted commands can
    /// end the taking at its bound while a command's completion stands posted, and a device of kind `hdd` whose
    /// reads or writes the driver splits is a sound device that can bring the taking there.
    ///
    /// The judgment reads the clock behind the last take. A read that stands with no verdict and is due at that
    /// reading ends Stalled, one that crossed its deadline while the soak took among them, one whose next command
    /// waits for a grant or for a command slot, one whose command the poll wrote and the driver deferred, and
    /// one whose completion stood posted where the taking ended at its bound; at the close a read that is not
    /// due is cancelled there: the bytes it was given are compared where it ends, a completion it left at the
    /// device is not asked for, and the cancelled read itself records no failure. The
    /// soak holds no time of a completion's arrival: a completion the device hands over while the soak takes is
    /// credited whenever it arrived, and one that first stands ready behind the last take is not asked for. A
    /// driver whose reaping pick takes no entry from its device while a completion waits, as the default of
    /// [`Disk::pick_arrived`] does, leaves each take idle and ends the taking as an idle device does.
    ///
    /// The grants the takes held back follow the judgment, each to a read the ledger still holds and the judgment
    /// did not end Stalled, except where `whole` is set: the close cancels its reads next, and a grant there would
    /// submit a command for the close to abandon.
    ///
    /// The collection samples the record window behind the grants ([`observe`](Self::observe)) in two cases: it
    /// attempted a held grant, or one of its takes ended a write of an open fill that is not paused with no success
    /// and no device failure, as a take does that applies a write behind the window's end. It reads the second
    /// case from the fill's counts ahead of its first take and behind its last: units that left the outstanding
    /// ones and did not join the completed ones. The fill's progress alone does not tell it, since it reads failed
    /// wherever the window admits no fill at the volume's latest sample, also for a fill whose every write
    /// succeeded. At a sample that reads closed the collection pauses an open fill that is not paused yet, as the
    /// poll does; a fill paused ahead of that sample is serviced at the poll alone. A call with neither case takes
    /// no such sample, and the close's collection takes none.
    fn collect_ready(
        &mut self,
        records: Option<&mut Renewal<'_>>,
        maintains: bool,
        limit: Option<u64>,
        whole: bool,
    ) {
        let mut now = self.gather(records, maintains);
        let at = |now: u64| limit.map_or(now, |limit| limit.max(now));
        let first = at(now);
        let due = |read: &Read| first >= read.deadline && !read.stalled;
        if !whole && !self.reads.iter().any(due) {
            return;
        }
        let table = self.volume.table_report();
        // The counts of an open fill that is not paused, ahead of the takes.
        let ahead = (self.filling.as_ref())
            .filter(|filling| !filling.paused)
            .map(|filling| filling.fill.progress(&self.volume));
        let mut ungranted = Vec::new();
        for _ in 0..=table.pending + table.abandoned {
            if self.reads.is_empty() {
                break;
            }
            let busy = self.take(now, &mut ungranted);
            now = self.now();
            if !busy {
                break;
            }
        }
        // Terminals retire obligations before the same boundary sweeps deadlines.
        self.overdue(at(now));
        if !whole {
            let mut attempted = false;
            for op in ungranted {
                // A grant goes to a read the ledger still holds and the judgment did not end Stalled: a command
                // for any other would be device work for a read with a verdict.
                if (self.reads.iter()).any(|read| read.op == op && !read.stalled) {
                    let _ = self.volume.grant_read(op);
                    attempted = true;
                }
            }
            // A take can apply a write behind the window's end, which the volume refuses with no device failure:
            // the write's units leave the outstanding ones and do not join the completed ones. Left unpaused, the
            // fill would have that refusal read on a window that the next turn's shard read reopened, as a failed
            // write. A write that succeeded moves its units from the one count to the other, whatever the window
            // reads behind it, and no take submits a write.
            let refused = (ahead.zip(self.filling.as_ref())).is_some_and(|(ahead, filling)| {
                let behind = filling.fill.progress(&self.volume);
                let ended = (ahead.outstanding_units).saturating_sub(behind.outstanding_units);
                let written = (behind.completed_units).saturating_sub(ahead.completed_units);
                ended > written && !filling.fill.terminal_failed(&self.volume)
            });
            if (attempted || refused)
                && self.observe()
                && (self.filling.as_ref()).is_some_and(|filling| !filling.paused)
            {
                self.pause();
            }
        }
    }

    /// One take of what the device hands over, with no waiting submission released: the volume applies the
    /// terminals one reaping pick gives and verifies what arrived ([`Volume::take_arrived`]), a chunk's bytes
    /// join their read, and an outcome settles its read as at a poll. The take gives no read its next command,
    /// advances no fill and runs no maintenance, and the grant a chunk's read is due joins `ungranted` in place
    /// of being given. It can write one kind of command: the second read of a read that failed its check or, on
    /// the kinds `nvme` and `hdd`, that the device failed or cut short. On a driver that defers what it accepts,
    /// no take releases that read. The shipped SPDK driver is one: on the kinds `ebs` and `hdd` its submit
    /// writes the read to its queue pair, whose submission doorbell the pair's next ordinary poll rings, and on
    /// kind `nvme` it keeps the read, written to no queue, until a pick with room or a `ring` writes it to its
    /// pair (`SpdkDisk::issue`, `SpdkDisk::submit_held`). A take's pick is the reaping pick, which rings no
    /// submission doorbell, and a take advances no fill, whose write a `ring` can follow, so the read stays
    /// accepted and not released through the takes, until a later whole poll. A driver that hands a command to
    /// its device at the submit sends that read within the take, and a later take of the same collection can
    /// apply its terminal ([`collect_ready`](Self::collect_ready)).
    /// `now` is the soak's last reading of its clock. Returns whether the take was busy, the reverse of
    /// idle: its pick took a completion from the device, it applied a terminal, or it left a completion it took
    /// waiting for its verification or its outcome.
    fn take(&mut self, now: u64, ungranted: &mut Vec<ReadOp>) -> bool {
        let mut events = std::mem::take(&mut self.events);
        let taken = self.volume.take_arrived(now, &mut events);
        for event in events.drain(..) {
            match event {
                ReadEvent::Chunk { op, chunk, .. } => {
                    if let Some(read) = self.reads.iter_mut().find(|read| read.op == op) {
                        read.bytes.extend_from_slice(chunk.bytes());
                    }
                    drop(chunk);
                    ungranted.push(op);
                }
                ReadEvent::Done { op, status, .. } => self.done(op, status),
            }
        }
        self.events = events;
        taken.terminals > 0 || taken.waiting || taken.reaped > 0
    }

    fn now(&self) -> u64 {
        #[cfg(test)]
        if let Some(clock) = &self.clock {
            return clock.read();
        }
        u64::try_from(self.started.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    fn patience_us(&self) -> u64 {
        u64::try_from(self.config.patience.as_micros()).unwrap_or(u64::MAX)
    }

    fn past(&self, waited: u128) -> bool {
        let patience = self.config.patience.as_micros();
        patience == 0 || waited > patience
    }

    fn age(&self, begun: i128) -> u128 {
        u128::try_from(i128::from(self.now()).saturating_sub(begun)).unwrap_or(0)
    }

    #[cfg(test)]
    fn removed(&mut self, removed: RemovedMember) {
        end_residency(&self.fingerprints, &mut self.published, removed);
    }

    fn overdue(&mut self, now: u64) {
        let mut first = None;
        for read in &mut self.reads {
            debug_assert!(read.deadline >= read.admitted_at);
            if now >= read.deadline && !read.stalled {
                read.stalled = true;
                self.stalled += 1;
                first.get_or_insert(SoakFailure::Stalled {
                    run: read.run,
                    id: read.id,
                    op: read.op,
                    deadline: read.deadline,
                });
            }
        }
        if let Some(stalled) = first {
            self.fail(stalled);
        }
    }

    fn cancel(&mut self, at: usize) {
        let read = &mut self.reads[at];
        #[cfg(test)]
        if let Some(observe) = self.observe_cancel {
            observe(read);
        }
        read.cancellation = Some(self.volume.cancel_read(read.op));
    }

    fn done(&mut self, op: ReadOp, status: ReadStatus) {
        let Some(at) = self.reads.iter().position(|read| read.op == op) else {
            self.fail(SoakFailure::Untracked);
            return;
        };
        if status == ReadStatus::Cancelled && self.reads[at].cancellation != Some(Ok(())) {
            let read = &self.reads[at];
            let failure = SoakFailure::Cancelled {
                run: read.run,
                id: read.id,
                op,
            };
            self.cancelled += 1;
            self.fail(failure);
        }
        let read = self.reads.swap_remove(at);
        let (key, generation) = (read.key, read.generation);
        match status {
            ReadStatus::Complete if read.bytes == content(key, generation, read.len) => {
                let held = self.published[usize::from(key)].as_ref();
                if held.is_some_and(|held| held.generation == generation) {
                    self.whole[usize::from(key)] = true;
                }
                if self.heal == Some(read.id) {
                    self.witnesses.healed = true;
                }
            }
            ReadStatus::Complete => self.fail(SoakFailure::Bytes { key, generation }),
            // The bytes a read was given are compared whatever ends it: they are the first bytes of the content,
            // and no more of them than the record holds. That stands ahead of any ground that makes a `Quiesced`
            // end the pause's and where the soak's own cancel ended the read. A read that was given no byte has
            // nothing to compare.
            ReadStatus::Quiesced | ReadStatus::Cancelled
                if !content(key, generation, read.len).starts_with(&read.bytes) =>
            {
                self.fail(SoakFailure::Bytes { key, generation });
            }
            ReadStatus::Cancelled => {}
            ReadStatus::Quiesced
                if self.volume.authority_withdrawal().is_none()
                    && (self.paused() || read.closures != self.closures) => {}
            status => self.fail(SoakFailure::Read { key, status }),
        }
        self.settled += 1;
    }

    /// Checks the ledger against the storage's own counts and cuts the window.
    pub fn checkpoint(&mut self) {
        self.cut(None);
    }

    fn cut(&mut self, records: Option<&mut Renewal<'_>>) {
        if !self.reads.is_empty() {
            self.witnesses.held_read = true;
        }
        // A live fill holds two `Shared` credits, the publisher's and its
        // terminal read right's, until it ends; its first lease takes the
        // publisher's, and with no follower joined the other returns.
        let leases =
            self.leases.len() + crate::storage::FILL_CREDITS * usize::from(self.filling.is_some());
        let reported = self.storage.lease_report().map(|report| report.reserved);
        if reported != Some(leases) {
            self.fail(SoakFailure::Credits { leases, reported });
        }
        let chooser = std::mem::replace(
            &mut self.chooser,
            window_chooser(self.config.seed, self.window + 1),
        );
        let tape = Sha256::digest(chooser.recorded());
        let unresolved: Vec<String> = self.unresolved().iter().map(u64::to_string).collect();
        let line = format!(
            "{{\"envelope\": {{\"version\": 1, \"section\": \"soak\"}}, \"soak\": {{\"cut\": {}, \"settled\": {}, \"unresolved\": [{}], \"capacity\": {}, \"leases\": {}, \"credits_reported\": {}, \"tape_sha256\": \"{}\", \"cancelled\": {}, \"stalled\": {}, \"missing\": {}}}}}",
            self.window,
            self.settled,
            unresolved.join(", "),
            self.config.capacity,
            leases,
            reported.map_or_else(|| "null".to_owned(), |reported| reported.to_string()),
            tape.iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
            self.cancelled,
            self.stalled,
            self.missing,
        );
        self.window += 1;
        self.settled = 0;
        self.stepped = 0;
        self.record(&line, records, true);
    }

    fn record(&mut self, line: &str, mut records: Option<&mut Renewal<'_>>, serves: bool) {
        if self.unheard {
            return;
        }
        let begun = Instant::now();
        let mut written = writeln!(self.receipt, "{line}");
        while written.is_ok() {
            let flushed = self.flushed();
            if !matches!(&flushed, Err(error) if error.kind() == std::io::ErrorKind::WouldBlock) {
                written = flushed;
                break;
            }
            self.unheard = begun.elapsed() > self.config.patience;
            if self.unheard {
                written = Err(std::io::ErrorKind::TimedOut.into());
            } else if serves {
                std::thread::yield_now();
                self.serve(records.as_deref_mut());
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        if let Err(error) = written {
            let error = ReceiptError::of(&error);
            self.fail(SoakFailure::Receipt {
                error,
                withdrawn: None,
            });
        }
    }

    fn flushed(&mut self) -> std::io::Result<()> {
        #[cfg(test)]
        if AT_FLUSH.with_borrow_mut(|hook| hook.as_mut().is_some_and(|pending| pending())) {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        self.receipt.flush()
    }

    fn serve(&mut self, mut records: Option<&mut Renewal<'_>>) {
        if self.closing {
            self.pause();
        } else if self.failure.is_none()
            && let Some(records) = records.as_deref_mut()
            && self.renew(records)
        {
            let _ = self.volume.close();
        }
        self.poll_with(records);
    }

    /// An outstanding write keeps the fill open while `self.age(filling.begun) <= self.config.patience`, and at any
    /// age during the close.
    fn pause(&mut self) {
        let Some(mut filling) = self.filling.take() else {
            return;
        };
        filling.paused = true;
        let inside = !self.past(self.age(filling.begun));
        #[cfg(test)]
        if self.closing {
            IN_BUDGET.with_borrow_mut(|seen| seen.push(inside));
        }
        #[cfg(test)]
        let site = match AT_ENTRY.get() {
            true => AbortSite::Entry,
            false => AbortSite::Poll,
        };
        self.end_fill(
            filling,
            self.closing || inside,
            #[cfg(test)]
            site,
        );
    }

    /// An outstanding write keeps `filling` open when `wait` is true. A failed write terminal, or an outstanding
    /// write when `wait` is false, records [`SoakFailure::Fill`]. `end_fill` aborts the fill when `wait` is false
    /// or the outstanding command count is zero.
    fn end_fill(&mut self, filling: Filling<'s, 'a, P>, wait: bool, #[cfg(test)] site: AbortSite) {
        let outstanding = filling.fill.outstanding_commands(&self.volume) > 0;
        let waits = outstanding && wait;
        let failed = filling.fill.terminal_failed(&self.volume);
        if failed || (outstanding && !waits) {
            let cause = match failed {
                true => FillCause::Write,
                false => FillCause::Overdue,
            };
            let key = filling.key;
            self.fail(SoakFailure::Fill { key, cause });
        }
        if waits {
            self.filling = Some(filling);
            return;
        }
        #[cfg(test)]
        self.aborts(&filling, site);
        filling.fill.abort();
        self.aborted_fill = true;
        self.settled += 1;
    }

    fn spent(&self, first: Option<Instant>, #[cfg(test)] head: bool) -> bool {
        #[cfg(test)]
        AT_EXPIRY.with_borrow_mut(|hook| {
            if let Some(hook) = hook {
                hook(head);
            }
        });
        first.is_some_and(|first| first.elapsed() >= self.config.patience)
    }

    /// `read_back` issues one read at a time for each published key until a complete read has matched its bytes
    /// since the call began, and returns the instant of its first submit attempt.
    ///
    /// A pass that owes nothing and is not blocked ends the read-back. On the record basis that pass first samples
    /// the record window and fails the run [`SoakFailure::Unrenewed`] where the sample reads closed and no
    /// withdrawal stands behind it; a blocked pass fails the run so on the same answer, and where its sample sees
    /// a withdrawal it goes to the loop's head, which reports the withdrawal. A return from a pass that owes
    /// nothing with no failure, on the record basis and with no withdrawal standing, therefore follows a sample
    /// that read open. The close takes no sample for this verdict behind the return.
    fn read_back(&mut self) -> Option<Instant> {
        if !self.witnesses.served || self.failure.is_some() {
            return None;
        }
        self.whole.fill(false);
        let patience = u64::try_from(self.config.patience.as_micros()).unwrap_or(u64::MAX);
        let mut owed: Vec<(u64, u8)> = Vec::new();
        let mut begun: Option<(Instant, u64)> = None;
        let mut swept = false;
        loop {
            let first = begun.map(|(first, _)| first);
            if let Some(cause) = self.volume.authority_withdrawal() {
                self.fail(SoakFailure::Withdrawn { cause });
            }
            if self.failure.is_some() {
                return first;
            }
            owed.retain(|(id, _)| self.reads.iter().any(|read| read.id == *id));
            let mut expired = self.spent(
                first,
                #[cfg(test)]
                true,
            );
            // After patience expires, the loop polls and takes what the device hands over before the judgment,
            // so it credits read completions that stood ready at the device: on every pass while `owed` holds a
            // read, and on one pass for a workload read still in `reads`.
            if let Some((_, limit)) = begun
                && expired
                && (!owed.is_empty() || !(swept || self.reads.is_empty()))
            {
                swept = true;
                self.collect_ready(None, false, Some(limit), false);
                continue;
            }
            let mut blocked = false;
            for n in 0..self.config.keys.get() {
                let at = usize::from(n);
                let reading = owed.iter().any(|(_, key)| *key == n);
                if self.published[at].is_none() || self.whole[at] || reading {
                    continue;
                }
                expired = expired
                    || self.spent(
                        begun.map(|(first, _)| first),
                        #[cfg(test)]
                        false,
                    );
                if expired {
                    blocked = true;
                    break;
                }
                let now = self.now();
                let (_, limit) =
                    *begun.get_or_insert_with(|| (Instant::now(), now.saturating_add(patience)));
                let issued = self.next_id;
                let _ = self.read(n);
                if self.failure.is_some() {
                    return begun.map(|(first, _)| first);
                }
                if self.next_id != issued {
                    owed.push((self.next_id, n));
                    if let Some(read) = self.reads.last_mut() {
                        read.deadline = read.deadline.min(limit).max(read.admitted_at);
                    }
                } else if self.published[at].is_some() {
                    blocked = true;
                    break;
                }
            }
            let first = begun.map(|(first, _)| first);
            if owed.is_empty() && !blocked {
                // `Unrenewed` is the verdict of a window that read closed with no withdrawal behind the sample. The
                // pass recorded no failure ahead of this sample, and it records none for a withdrawal, which the
                // close reports. A closure behind this return is the drain's, which takes no sample for this
                // verdict.
                if self.sample() == Sample::Closed {
                    self.fail(SoakFailure::Unrenewed {
                        reads: self.closed_reads,
                        store: self.closed_store,
                    });
                }
                return first;
            }
            if blocked {
                match self.sample() {
                    Sample::Closed => {
                        self.fail(SoakFailure::Unrenewed {
                            reads: self.closed_reads,
                            store: self.closed_store,
                        });
                        return first;
                    }
                    // The loop's head reports the withdrawal, ahead of any verdict of this pass.
                    Sample::Withdrawn => continue,
                    Sample::Open => {}
                }
            }
            if blocked && owed.is_empty() && expired {
                if !swept && !self.reads.is_empty() {
                    continue;
                }
                self.fail(SoakFailure::Inconclusive);
                return first;
            }
            #[cfg(test)]
            AT_READ_BACK.with_borrow_mut(|hook| {
                if let Some(hook) = hook {
                    hook();
                }
            });
            self.collect(None, false);
        }
    }

    fn await_commands(&mut self) {
        let Some(deadline) = self.volume.report_timeout() else {
            return;
        };
        let (begun, bound) = (self.now(), deadline.min(self.patience_us()));
        while self.witnesses.served
            && self.failure.is_none()
            && self.now().saturating_sub(begun) < bound
        {
            let table = self.volume.table_report();
            if table.pending + table.abandoned == 0 {
                break;
            }
            self.poll();
        }
    }

    /// `close` releases every held lease, reads back, and cuts the window when a step ran or an entry settled since the last cut.
    /// Before it requests read cancellation, `close` polls, takes what the device hands over until a take is idle, the ledger holds no read or the takes reach their bound, and judges the reads at the clock it reads behind the last take ([`collect_ready`](Self::collect_ready)): a read whose bytes the poll or a take took is compared and not cancelled, a read past its deadline at that reading ends Stalled, and the cancels then go to every read the ledger still holds, one whose completion stood posted where the taking ended at its bound among them, whose bytes stay unchecked; the bytes a cancelled read was given are compared where it ends. Live reads and the open fill share one `patience` window to drain. The volume gets a separate `patience` window to quiesce.
    ///
    /// The drain polls while a read is live or the open fill has write
    /// commands outstanding, up to the drain's `patience`.
    /// If a fill remains after the drain, `close` records [`SoakFailure::Fill`] with its key when a write terminal reports failure or any command remains outstanding, and aborts the fill.
    /// A fill open at the close ends aborted and unpublished on either basis.
    ///
    /// The final poll lets a `Report` collected during quiescence inform the withdrawal check.
    /// For a `drained` run, `close` processes all collected terminals before the verdict.
    pub fn close(mut self) -> Ended<'s, 'a, P, D, W> {
        self.closing = true;
        if self.witnesses.served
            && self.failure.as_ref().is_none_or(SoakFailure::reruns)
            && self.sample() == Sample::Closed
        {
            self.fail(SoakFailure::Unrenewed {
                reads: self.closed_reads,
                store: self.closed_store,
            });
        }
        #[cfg(test)]
        AT_ENTRY.set(true);
        self.pause();
        #[cfg(test)]
        AT_ENTRY.set(false);
        // Releasing the workload's leases makes their lease rights available to read-back lookups.
        let _ = self.release(self.leases.len());
        let read_back = self.read_back();
        if self.stepped > 0 || self.settled > 0 {
            self.checkpoint();
        }
        self.collect_ready(None, true, None, true);
        for at in 0..self.reads.len() {
            self.cancel(at);
        }
        let (begun, patience) = (self.now(), self.patience_us());
        while (!self.reads.is_empty() || self.filling.is_some())
            && self.now().saturating_sub(begun) < patience
            && read_back.is_none_or(|first| first.elapsed() < self.config.patience)
        {
            self.poll();
        }
        if let Some(filling) = self.filling.take() {
            self.end_fill(
                filling,
                false,
                #[cfg(test)]
                AbortSite::FinalTake,
            );
        }
        self.await_commands();
        let mut begun = self.now();
        let mut waited_behind = false;
        let quiesced = loop {
            #[cfg(test)]
            AT_QUIESCE.with_borrow_mut(|hook| {
                if let Some(hook) = hook {
                    hook();
                }
            });
            let progress = self.volume.close();
            // The stop's `patience` counts from the `close` that ends the volume's wait for following reads.
            let waits = self.volume.close_waits();
            if waited_behind && !waits {
                begun = self.now();
            }
            waited_behind = waits;
            let quiesced = matches!(progress, QuiesceProgress::Quiesced(_));
            // `AllReturned` can leave a final Report pending in the volume, which a poll applies.
            let collected = progress == QuiesceProgress::Quiesced(Quiesced::AllReturned)
                && self.volume.holds_terminals();
            let waited = u128::from(self.now().saturating_sub(begun));
            if quiesced && !collected {
                break quiesced;
            }
            if self.past(waited) {
                if !waits {
                    break quiesced;
                }
                self.volume.close_reaches_quiesce();
            }
            self.poll();
        };
        if self.volume.holds_terminals() || (quiesced && !self.reads.is_empty()) {
            self.poll();
        }
        if let Some(cause) = self.volume.authority_withdrawal() {
            self.fail(SoakFailure::Withdrawn { cause });
        }
        if !self.witnesses.served
            && self
                .failure
                .as_ref()
                .is_none_or(SoakFailure::follows_from_not_serving)
        {
            self.failure = Some(SoakFailure::NeverServing);
        }
        let drained = quiesced && self.unsettled() == 0 && !self.volume.holds_terminals();
        let lifecycle = if drained { "drained" } else { "retained" };
        let table = self.volume.table_report();
        let report = self.volume.report();
        let clock = report.clock;
        let adopted = self.adopted.map_or_else(String::new, |format| {
            format!(
                ", \"adopted_from_earlier_form\": \"{}\"",
                open::digits(format)
            )
        });
        let record = match self.volume.window_basis() {
            Some(crate::storage::Basis::Record) => format!(
                ", \"paused_turns\": {}, \"closed_reads\": {}, \"closures\": {}",
                self.paused_turns, self.closed_total, self.closures
            ),
            _ => String::new(),
        };
        let replaced = match &self.replaced {
            Some(replaced) => format!(", \"replaced\": \"{replaced:?}\""),
            None => String::new(),
        };
        let line = format!(
            "{{\"envelope\": {{\"version\": 1, \"section\": \"soak\"}}, \"soak\": {{\"lifecycle\": \"{lifecycle}\", \"reason_code\": \"{}\", \"session\": {}, \"tenure_session\": {}, \"windows\": {}, \"refused\": {}, \"aborted_fill\": {}, \"unsettled\": {}, \"reads\": {}, \"commands_pending\": {}, \"commands_abandoned\": {}, \"clock_trust\": \"{:?}\", \"absent_expiry\": {}, \"failure\": \"{:?}\", \"witnesses\": \"{:?}\", \"cancelled\": {}, \"stalled\": {}, \"missing\": {}, \"metadata_failed\": {}{record}{replaced}{adopted}}}}}",
            self.reason(),
            self.volume.session(),
            self.volume.tenure_session(),
            self.window,
            self.refused,
            self.aborted_fill,
            self.unsettled(),
            self.reads.len(),
            table.pending,
            table.abandoned,
            clock.trust,
            clock.absent.total(),
            self.failure,
            self.witnesses,
            self.cancelled,
            self.stalled,
            self.missing,
            report.metadata_failed,
        );
        self.record(&line, None, false);
        if let Some(naming) = self.naming.take() {
            naming.ended();
        }
        if let Some(replaced) = &self.replaced {
            bound::complain(bound::replaced_line(replaced));
        }
        Ended {
            closed: if drained {
                Closed::Drained(self.volume)
            } else {
                Closed::Retained(self.volume)
            },
            failure: self.failure,
            replaced: self.replaced,
            receipt: self.receipt,
        }
    }
}
