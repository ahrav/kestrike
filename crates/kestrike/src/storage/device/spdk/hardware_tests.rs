//! The SPDK driver on a disposable EBS volume bound by `kestrike-bind`:
//! the shared `Disk` contract, every outcome-table row, the startup canary,
//! the proven stop and the teardown order, then a volume round trip and a
//! cold start.
//!
//! The volume tests are ignored by default and fail without `KESTRIKE_MAPPINGS`
//! naming the state directory's `mappings` file, so a run without the volume
//! never reports a pass. Each attach of the volume takes its session
//! from the soak store in the mappings file's state directory, creating it
//! on first use and bumping it on every run, so tests and soaks on one bound
//! volume share that store and keep its sessions rising. The store requires
//! a persistent state directory: a 0700 directory of the running user under
//! ancestors only root or that user can write, outside `/run` and
//! `/var/run`, such as one bound with
//! `kestrike-bind --state-dir /var/lib/kestrike`. The host has hugepages reserved. Right before
//! the bind, `scripts/bind-holders.sh` exits 0 for the volume's controller: no process holds the
//! volume's namespace open, which the bind's own check can miss
//! (`docs/runbooks/failover/RB-bind-volume.md`). `kestrike-bind --volume` then binds the volume,
//! and each volume test runs as root,
//! alone in its process, since the environment initializes once per process:
//!
//! ```text
//! sudo KESTRIKE_MAPPINGS=/var/lib/kestrike/mappings \
//!     target/debug/deps/kestrike-<hash> --ignored --exact \
//!     storage::device::spdk::hardware_tests::the_spdk_driver_passes_every_outcome_row_on_the_volume \
//!     --test-threads=1 --nocapture
//! ```
//!
//! and likewise for `the_spdk_driver_meets_the_disk_contract`, which writes
//! the volume's first 16 KiB and also needs `KESTRIKE_IDLE_OBSERVATION_MS`,
//! the milliseconds each idle-buffer observation in the contract lasts.
//!
//! The outcome-row test overwrites the volume's first 512 KiB. After the driver-level
//! rows it attaches a volume over a fresh driver, publishes a record and
//! reads it back byte for byte, then cold starts a third driver with a new
//! session, which trusts nothing the first wrote. Each driver is stopped,
//! its registration undone and its controller detached, in that order.
//!
//! `the_spdk_driver_stops_with_dispatched_reads_and_writes_outstanding`
//! stops the controller while dispatched reads and writes are outstanding,
//! which the host judges by observed completions and by a witness pick
//! that made a native completion poll: custody of the accepted commands,
//! and no count of the commands the device holds. It
//! overwrites the volume's second 64 KiB. Its schedule runs by default over
//! the scripted driver, with its failed-stop, early-drain and partial-drain
//! controls and a
//! control for each further way a witness pick can lack a healthy native
//! poll: a loss ahead of the pick, an output without room, a table that
//! holds no command, a loss behind the pick and a driver that a stop call
//! has reached; one more control holds a
//! loss that the table alone records, behind a healthy poll.
//!
//! The module `pair` holds the two sides of the observation on a pair of
//! hosts over one Multi-Attach io2 volume, the holder's and the non-holder's;
//! its documentation states their commands, their inputs and their lines.

#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

#[cfg(test)]
mod batch;
mod cell;
#[cfg(test)]
mod fence_premise;
#[cfg(not(test))]
mod gated {
    #[expect(
        dead_code,
        reason = "the measuring program lays a record and runs no other step of a gated cycle"
    )]
    pub(super) mod authority;
}
#[cfg(test)]
mod gated;
#[cfg(test)]
mod io2;
#[cfg(test)]
mod io2_ceiling;
#[cfg(test)]
mod io2_duties;
#[cfg(test)]
mod io2_journal;
#[cfg(test)]
pub(super) mod pair;
#[cfg(test)]
mod quiet_route;
#[cfg(test)]
mod raw_volume;
pub(super) mod siblings;
#[cfg(test)]
mod stops;
#[cfg(test)]
mod warm_cycle;

#[cfg(test)]
pub(crate) use cell::owner::cpus_of;

#[cfg(all(feature = "measure", not(test)))]
pub fn measure() -> ! {
    if siblings::entered(std::env::args_os()) {
        siblings::main()
    }
    if siblings::acts_entered(std::env::args_os()) {
        siblings::acts_main()
    }
    cell::subcommands::main()
}

#[cfg(test)]
use std::ffi::OsStr;
#[cfg(test)]
use std::path::Path;
#[cfg(test)]
use std::sync::Arc;
use std::time::Duration;
#[cfg(test)]
use std::time::Instant;

#[cfg(test)]
use sha2::{Digest, Sha256};
#[cfg(test)]
use spdk_sys as sys;

#[cfg(test)]
use super::super::profile::{PersistenceProfile, UnitSource, completion_is_durable};
#[cfg(test)]
use super::super::torn_write::TornWriteFields;
use super::disk::SpdkConfig;
#[cfg(test)]
use super::disk::{SpdkAttachError, SpdkDisk, StopReport};
#[cfg(test)]
use super::disk_tests::{Call, SCRIPT, Scripted, calls, count, limits};
#[cfg(test)]
use super::native::{Native, Spdk};
#[cfg(test)]
use crate::bind::{Host, Mappings, MappingsError, OwnerLock, SerialRule, identity_row};
#[cfg(test)]
use crate::native::{
    ArenaRegistration, Disarm, DmaObserved, DmaPolicy, EnvConfig, Environment, RegistrationError,
    RegistrationStep, Reserved, Watchdog, registration_tests,
};
use crate::native::{PciAddress, Supervisor};
use crate::storage::TickConfig;
#[cfg(test)]
use crate::storage::owner_fixture::{TestPlatform, hardware_storage_on, heap_storage_on};
#[cfg(test)]
use crate::storage::record::HeaderMismatch;
#[cfg(test)]
use crate::storage::volume::{RawRead, ReadOp};
#[cfg(test)]
use crate::storage::volume_fixture::{close_and_release, open_polled};
#[cfg(test)]
use crate::storage::writable_tests::bytes;
#[cfg(test)]
use crate::storage::{
    BufferArena, Classification, CommandTable, CommandToken, Completion, CompletionSink, Decision,
    DeviceRange, DeviceStatus, Disk, EngineBudget, ExtentLease, Operation, PoolKind,
    QuiesceProgress, QuiesceStatus, Quiesced, ReadEvent, ReadStatus, Refusal, RefusalReason,
    Storage, Terminal, Volume, WorkBudget,
};

struct Unreachable;

impl Supervisor for Unreachable {
    fn contain(&self) {
        panic!("teardown stalled");
    }
}

const IO_REPORT_US: u64 = 30_000_000;

const CONFIG: SpdkConfig = SpdkConfig {
    queue_depth: 10,
    queue_pairs: 1,
    timeout_io_us: Some(IO_REPORT_US),
    timeout_admin_us: 30_000_000,
    slice: None,
};
#[cfg(test)]
const RAW: usize = 512 << 10;
const TICK: TickConfig = TickConfig {
    submit_burst: 8,
    terminal_burst: 8,
    validate_bytes: 1 << 20,
};
pub(crate) const PATIENCE: Duration = Duration::from_secs(10);

#[cfg(test)]
thread_local! {
    /// Whether standard error did not take a diagnostic of a stop on this thread: behind such a line
    /// [`diagnose`] writes none, for this stop and for every later one of the thread.
    static UNTAKEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The diagnostics of a stop that wait for its first stop call on this thread, in the order [`owe`] took
    /// them.
    static OWED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A line given up at its bound leaves the stop's wait some of its patience: the first stop call's line stands
/// ahead of the wait's first register read.
#[cfg(test)]
const _: () = assert!(fence_premise::LINE_BOUND.as_nanos() < PATIENCE.as_nanos());

/// Keeps `line`, a diagnostic of a stop that falls between the witness pick and the first stop
/// call, for the next [`diagnose`] of this thread, which writes it ahead of its own line. Between that pick
/// and the first stop call the driver holds accepted commands without staged terminals, and a write there,
/// which its stream can hold for the bound of a line, would give a device that holds them the time of the
/// write to end each of them ahead of the disable: the stop would then find
/// nothing outstanding. The first stop call's line is written behind the call that starts the disable, so the
/// kept lines stand on standard error in the order of their calls, behind that start.
#[cfg(test)]
fn owe(line: std::fmt::Arguments<'_>) {
    let line = line.to_string();
    OWED.with_borrow_mut(|owed| owed.push(line));
}

/// Writes one diagnostic of a stop to standard error, behind each line [`owe`] kept on this thread, through
/// the soak's bounded line writer. Standard error
/// takes the line within [`fence_premise::LINE_BOUND`], the bound of a side's line, or the stop gives the line
/// up, whether standard error refused it or took nothing within the bound: between the dispatch of a stop's
/// commands and its proof an unwind would end the process, and a write with no bound would hold it, with the
/// commands outstanding. Behind the first line that standard error did not take, the calling thread writes no
/// further diagnostic through this writer, of this stop or of a later one, so a standard error that takes
/// nothing costs the thread one bound for the lines of this writer. The stop routine's lines behind its
/// dispatch, the outstanding-stop witness and the stop print through it, and
/// so does a case of the fence premise that says, behind its stop, the line its record refused. With
/// a standard error that takes every line, each line ends whole on that stream ahead of the next, in the
/// order of the calls. In a libtest harness that runs a selection of cases the lines go to libtest's capture
/// of the calling case, as the cell's lines do, and not to the harness's descriptor 2, which carries libtest's
/// writes alone; a process started with `--exact` or `--nocapture`, as each hardware case and each case's
/// own child is, writes them to its standard error.
#[cfg(test)]
fn diagnose(line: std::fmt::Arguments<'_>) {
    for owed in OWED.take() {
        diagnosed(format_args!("{owed}"));
    }
    diagnosed(line);
}

/// Hands one line of [`diagnose`] to libtest's capture in a harness, and else to standard error within the
/// bound of a line, unless the thread's latch stands.
#[cfg(test)]
fn diagnosed(line: std::fmt::Arguments<'_>) {
    use std::os::fd::AsFd;
    if cell::said::kept(format_args!("{line}\n")) {
        return;
    }
    if !UNTAKEN.get() {
        let within = fence_premise::LINE_BOUND;
        let taken = crate::soak::complain_within(std::io::stderr().as_fd(), line, within);
        UNTAKEN.set(taken.is_err());
    }
}

/// The smallest FIS test timeout whose half still holds an EBS read at normal latency.
#[cfg(test)]
const MIN_FIS_TIMEOUT_US: u64 = 200_000;

#[cfg(test)]
type SpdkVolume<'s, 'a, 'l, N = Spdk> = Volume<'s, 'a, TestPlatform, SpdkDisk<'l, N>>;

#[cfg(test)]
fn pick_one(disk: &mut SpdkDisk<'_>) -> Completion {
    pick_each(disk, 1)[0]
}

#[cfg(test)]
fn pick_each<N: Native>(disk: &mut SpdkDisk<'_, N>, count: usize) -> Vec<Completion> {
    let (start, mut out) = (Instant::now(), Vec::with_capacity(count));
    while out.len() < count {
        assert!(start.elapsed() < PATIENCE, "every command completed");
        let before = out.len();
        disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
        assert!(out.len() - before <= 1);
        assert!(
            out.len() > before || !disk.lost(),
            "the driver lost its device with commands outstanding: {:?}",
            disk.controller_event()
        );
    }
    out
}

/// Quiesces `disk` until it proves the controller disabled.
#[cfg(test)]
fn stop<N: Native>(disk: &mut SpdkDisk<'_, N>) {
    let start = Instant::now();
    while disk.quiesce() != QuiesceStatus::Stopped {
        if start.elapsed() >= PATIENCE {
            super::connect::hold("the controller's stop stayed unproven");
        }
    }
}

/// Undoes `registration` after `disk` stopped, then detaches the controller.
#[cfg(test)]
fn teardown<N: Native>(mut registration: ArenaRegistration<'_>, mut disk: SpdkDisk<'_, N>) {
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
    let watchdog = Watchdog::arm(Duration::from_secs(30), Arc::new(Unreachable)).unwrap();
    let undone = registration.unregister(&watchdog).unwrap();
    assert!(disk.detach(&undone).is_ok());
}

#[cfg(test)]
fn start<'a, 'l>(
    lock: &'l OwnerLock,
    env: &'a Environment,
    arena: &'a BufferArena<TestPlatform>,
) -> (ArenaRegistration<'a>, SpdkDisk<'l>) {
    start_with(lock, env, arena, CONFIG)
}

/// Registers the arena, attaches a driver under `config`, maps and verifies, and passes the canary.
#[cfg(test)]
fn start_with<'a, 'l>(
    lock: &'l OwnerLock,
    env: &'a Environment,
    arena: &'a BufferArena<TestPlatform>,
    config: SpdkConfig,
) -> (ArenaRegistration<'a>, SpdkDisk<'l>) {
    start_under(
        lock,
        env,
        arena,
        config,
        DmaPolicy {
            allow_no_iommu: true,
        },
    )
}

/// Registers the arena, attaches a driver under `config` and `policy`, maps and verifies, and passes the canary,
/// under the stop policy within [`PATIENCE`]. A step that fails, the canary among them, hands the driver and its
/// registration to the shared proven stop before the case fails, as [`Unready::end`] fails it.
#[cfg(test)]
fn start_under<'a, 'l>(
    lock: &'l OwnerLock,
    env: &'a Environment,
    arena: &'a BufferArena<TestPlatform>,
    config: SpdkConfig,
    policy: DmaPolicy,
) -> (ArenaRegistration<'a>, SpdkDisk<'l>) {
    let own = crate::failover::evidence::Pair {
        exhid: crate::failover::identity::Exhid::new([1; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((1 << 32) | 1).unwrap(),
    };
    let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
    let refused = Refused::Stops(PATIENCE);
    let attached = attach_as(lock, env, arena, (config, policy), (own, limits), refused);
    let attached = attached.and_then(|held| canaried(held, arena, refused));
    attached.unwrap_or_else(|unready| unready.end("the case's bring-up failed"))
}

/// The canary read of a bring-up: a read of the canary's range into a buffer of `arena`, within five seconds.
/// The buffer's acquire is part of the step.
///
/// # Errors
///
/// Behind the stop of `refused`: the arena's refusal of the buffer, or the canary's own failure.
#[cfg(test)]
fn canaried<'a, 'l, N: Native>(
    (registration, mut disk): (ArenaRegistration<'a>, SpdkDisk<'l, N>),
    arena: &'a BufferArena<TestPlatform>,
    refused: Refused,
) -> Result<(ArenaRegistration<'a>, SpdkDisk<'l, N>), Unready> {
    let read = match arena.acquire(PoolKind::ReadResponse) {
        Ok(canary) => disk
            .canary(&registration, canary, Duration::from_secs(5))
            .map_err(|error| format!("the canary: {error:?}")),
        Err(refusal) => Err(format!("the canary's buffer: {refusal:?}")),
    };
    match read {
        Ok(read) => {
            drop(read);
            Ok((registration, disk))
        }
        Err(reason) => Err(refused.stopped(reason, (disk, registration))),
    }
}

/// A bring-up of a case's driver that failed, or a stop of it that failed behind its proven disable: the step
/// that failed, in words, and whether it kept native state. The type gives no formatted form of itself, so a
/// caller ends on it through [`Unready::end`] or reads both of its members.
#[cfg(test)]
struct Unready {
    /// The step that failed and why. Where a step of the shared proven stop failed in its turn, that step's
    /// failure follows behind the words `behind the proven disable`.
    words: String,
    /// Whether the failure kept native state that no later step of the case undoes: a registration that failed
    /// and kept the arena held, a refused attach whose registration's undo failed, or a shared proven stop
    /// that failed behind its proven disable. That stop's
    /// failure is of its own kind. The controller is disabled, and proven so, so no stop is unproven and
    /// nothing parks. It is no detach either: the controller can still be attached and the arena registered
    /// for the process's life. A deadline of a teardown that passed is of this kind as well: its supervisor was
    /// asked to contain the host, and no later step of a case runs behind that request. A case that ends on a
    /// failure of this kind ends by the abort of
    /// [`Unready::end`], so no later step of the case runs over what the failure kept.
    kept: bool,
}

#[cfg(test)]
impl Unready {
    /// The failure `words` of a bring-up that left no controller attached and no registration behind it.
    fn ended(words: String) -> Self {
        Self { words, kept: false }
    }

    /// The failure of a registration that was refused, in the words `register: ` and the error's own. A
    /// refusal whose rollback failed too keeps the arena held and the environment's count raised: the failure
    /// is kept by the error's own `retained`, and by nothing else.
    fn unregistered(error: RegistrationError) -> Self {
        Self {
            words: format!("register: {error:?}"),
            kept: error.retained,
        }
    }

    /// The failure `reason` of an attach that was refused and left no controller attached. `registration` is
    /// the one the attach was to lease from: it still holds the arena and counts in the environment, and a
    /// drop of it would keep both for the process's life, so it is undone here, under the teardown's own
    /// watchdog. Where the undo ran to its end inside that watchdog's deadline the failure is the attach's own
    /// and kept nothing. Where the undo failed, or its deadline passed ([`last_look`]), the words hold both
    /// failures and the failure is kept.
    fn unattached(reason: String, registration: ArenaRegistration<'_>) -> Self {
        let undone = super::connect::unregistered(registration, super::connect::teardown_watchdog);
        // The undo's proof holds nothing more: no device of this attach is left to detach against it.
        let undone = undone.and_then(|(watchdog, _)| last_look(watchdog));
        match undone {
            Ok(()) => Self::ended(reason),
            Err(undo) => Self {
                words: format!("{reason}; {undo}"),
                kept: true,
            },
        }
    }

    /// A failure, in `words`, that kept native state: the error of a shared proven stop, which follows its
    /// proven disable, as a case reads it that keeps the stop's watchdog armed for its finish.
    fn retained(words: String) -> Self {
        Self { words, kept: true }
    }

    /// Ends a case on this failure, which it names behind `what`. A failure that kept native state is said
    /// once, through [`diagnose`], and the process then aborts here: no panic stands ahead of that abort, so
    /// no panic hook writes to a standard error that takes nothing, and no unwind runs a later step of the
    /// case over what the failure kept. The line is the one place such a failure is named: libtest reports
    /// nothing of a process that aborted. A failure that kept nothing unwinds with the same words.
    ///
    /// # Panics
    ///
    /// With `what` and the failure's words, where the failure kept nothing.
    fn end(self, what: &str) -> ! {
        if self.kept {
            diagnose(format_args!("{what}: {}", self.words));
            std::process::abort();
        }
        panic!("{what}: {}", self.words)
    }
}

/// What [`attach_as`] does with a step that failed: the cases' one policy.
/// Under it, `connect::attach_or_hold` parks the failed attach if its rollback leaves the controller
/// attached.
#[derive(Clone, Copy)]
#[cfg(test)]
enum Refused {
    /// Returns the failure as a value. An attach that failed and kept its controller attached parks with the
    /// registration, the arena and the locks live. A step that failed behind the attach ends the driver and its
    /// registration through the shared proven stop within the patience, which parks with both where the disable
    /// stays unproven.
    Stops(Duration),
}

#[cfg(test)]
impl Refused {
    /// The failure `reason` of a step behind the attach, or of the table over the driver. `held` is the attached
    /// driver and the registration it leased: the shared proven stop takes both, disables the controller and
    /// proves it before it unregisters and detaches, and parks with both where the disable stays unproven within
    /// the patience. Returns `reason`, followed by the stop's own failure where a step behind the proven disable
    /// failed, so a bring-up that failed never reads as a success; that failure is of the kind
    /// [`Unready::kept`] states, so a stop that failed never reads as a detach.
    fn stopped<N: Native>(
        self,
        reason: String,
        held: (SpdkDisk<'_, N>, ArenaRegistration<'_>),
    ) -> Unready {
        let Self::Stops(patience) = self;
        match proven_stop(held, patience) {
            Ok(()) => Unready::ended(reason),
            Err(teardown) => Unready {
                words: format!("{reason}; {}", teardown.words),
                kept: true,
            },
        }
    }

    /// [`stopped`](Self::stopped) for a step that failed over the table of an attached driver: `held` is that
    /// table and the registration its driver leased. The shared proven stop of a table quiesces the table
    /// until every command of it ended, releases its driver and ends it as `stopped` ends a driver, and parks
    /// with the table, its buffers and the registration where the quiesce or the disable stays unproven within
    /// the patience.
    fn table_stopped<N: Native>(
        self,
        reason: String,
        (table, registration): (SpdkTable<'_, '_, N>, ArenaRegistration<'_>),
    ) -> Unready {
        let Self::Stops(patience) = self;
        let stopped = super::connect::stop_table(table, registration, patience);
        match stop_ended(stopped) {
            Ok(()) => Unready::ended(reason),
            Err(teardown) => Unready {
                words: format!("{reason}; {}", teardown.words),
                kept: true,
            },
        }
    }
}

/// Ends an attached driver and the registration it leased through the shared proven stop, within `patience`,
/// which parks with both where the disable stays unproven. A case ends its driver through it where no table
/// holds the driver.
///
/// # Errors
///
/// A step of the stop that failed behind its proven disable, as a failure of that kind ([`Unready::kept`]),
/// in the words `behind the proven disable` and the step's own.
#[cfg(test)]
fn proven_stop<N: Native>(
    (disk, registration): (SpdkDisk<'_, N>, ArenaRegistration<'_>),
    patience: Duration,
) -> Result<(), Unready> {
    stop_ended(super::connect::stop(disk, registration, patience))
}

/// What a shared proven stop returned, of a driver or of a table, as a case reads it. The stop's watchdog
/// bounds no later step of the case, so its work ends here, at its last look ([`last_look`]).
///
/// # Errors
///
/// As [`proven_stop`], and in the same words a stop that ran to its end behind its watchdog's deadline.
#[cfg(test)]
fn stop_ended(stopped: Result<Watchdog, String>) -> Result<(), Unready> {
    stopped.and_then(last_look).map_err(|teardown| Unready {
        words: format!("behind the proven disable, {teardown}"),
        kept: true,
    })
}

/// The last look at `watchdog`, a stop's or a teardown's, where the work its deadline bounds has ended and no
/// later step of the case runs under it: the final checkpoint, which reads the clock. A drop alone ends a
/// deadline with no reading of the clock, so a deadline that passed with no decision of the watchdog's worker
/// would read as kept. The watchdog is dropped here. Behind an expiry that drop waits for the supervisor's
/// containment, which for a stop's own watchdog is a park, so such a stop returns from here only over a
/// supervisor whose containment returns.
///
/// # Errors
///
/// In words: the deadline had passed, by this look's reading or by an earlier decision.
#[cfg(test)]
fn last_look(watchdog: Watchdog) -> Result<(), String> {
    match watchdog.disarm() {
        Disarm::Ended => Ok(()),
        Disarm::Expired => Err("the teardown outlived its watchdog's deadline".to_owned()),
    }
}

/// The table and the registration of `held` behind an injection's set-up that SPDK answered with `rc`: both
/// as they are where SPDK installed the injection. The table holds no command of its case then.
///
/// # Errors
///
/// Behind the stop of `refused`: SPDK's refusal of the injection, by its code. The table and the registration
/// end through the shared proven stop of a table, so a case fails on the refusal with nothing attached.
#[cfg(test)]
fn injection_installed<'a, 'l, N: Native>(
    rc: i32,
    (registration, table): (ArenaRegistration<'a>, SpdkTable<'a, 'l, N>),
    refused: Refused,
) -> Result<(ArenaRegistration<'a>, SpdkTable<'a, 'l, N>), Unready> {
    if rc == 0 {
        return Ok((registration, table));
    }
    let reason = format!("SPDK refused the injection: {rc}");
    Err(refused.table_stopped(reason, (table, registration)))
}

/// The table of an attached driver, `depth` deep, with the registration the driver leased.
///
/// # Errors
///
/// Behind the stop of `refused`: the table's own refusal, whose driver the table hands back.
#[cfg(test)]
fn tabled<'a, 'l, N: Native>(
    (registration, disk): (ArenaRegistration<'a>, SpdkDisk<'l, N>),
    arena: &'a BufferArena<TestPlatform>,
    depth: u16,
    refused: Refused,
) -> Result<(ArenaRegistration<'a>, SpdkTable<'a, 'l, N>), Unready> {
    match CommandTable::new(disk, arena, depth, &mut EngineBudget::new(usize::MAX)) {
        Ok(table) => Ok((registration, table)),
        Err((refusal, disk)) => {
            let reason = format!("the table: {refusal:?}");
            Err(refused.stopped(reason, (disk, registration)))
        }
    }
}

/// The medium gate of a driver behind a production attach and its bring-up, held to its two readings. `closed`
/// is the gate's bit as the attach's own return showed it, ahead of the map, the verification and the
/// enabling. The second reading is a read of the volume's first block, submitted here ahead of the volume's
/// gate: the driver refuses it as `NotVerified`, so the read never stands at the device.
///
/// # Errors
///
/// Behind the stop of `refused`, in words that name the reading: a gate that read open at the attach, a read
/// the driver refused for another reason, a read it took, and a buffer or a range the read was not given. A
/// read the driver took is outstanding at that stop, and its buffer returns to the arena only behind it.
#[cfg(test)]
fn medium_gate_closed<'a, 'l, N: Native>(
    (registration, mut disk): (ArenaRegistration<'a>, SpdkDisk<'l, N>),
    arena: &'a BufferArena<TestPlatform>,
    closed: bool,
    refused: Refused,
) -> Result<(ArenaRegistration<'a>, SpdkDisk<'l, N>), Unready> {
    let buffer = arena.acquire(PoolKind::ReadResponse);
    let ranges = buffer.as_ref().map_err(|refusal| format!("{refusal:?}"));
    let ranges = ranges.and_then(|buffer| {
        let memory = buffer.range(4096).map_err(|error| format!("{error:?}"))?;
        let first = DeviceRange::new(0, 4096).map_err(|error| format!("{error:?}"))?;
        Ok((first, memory))
    });
    let read = ranges.map(|(first, memory)| {
        // SAFETY: `buffer` is exclusive to this read. A refused read leaves it with the caller, and a read the
        // driver took keeps it alive, in this frame, until the driver's stop below has returned.
        unsafe { disk.submit_read(CommandToken::from_raw(1), first, memory) }
    });
    let open = match read {
        _ if !closed => "the attach left the medium gate open".to_owned(),
        Ok(Err(refusal)) if refusal.reason == RefusalReason::NotVerified => {
            return Ok((registration, disk));
        }
        Ok(Err(refusal)) => format!(
            "a read before the volume's gate was refused as {:?}",
            refusal.reason
        ),
        Ok(Ok(())) => "the driver took a read before the volume's gate".to_owned(),
        Err(ungiven) => format!("the read before the volume's gate was not made: {ungiven}"),
    };
    let unready = refused.stopped(format!("the medium gate: {open}"), (disk, registration));
    drop(buffer);
    Err(unready)
}

/// [`tabled`] for a standing case, under the stop policy within [`PATIENCE`]: a refused table ends the driver it
/// hands back through the shared proven stop, and the case then fails as [`Unready::end`] fails it.
#[cfg(test)]
fn table_of<'a, 'l, N: Native>(
    held: (ArenaRegistration<'a>, SpdkDisk<'l, N>),
    arena: &'a BufferArena<TestPlatform>,
    depth: u16,
) -> (ArenaRegistration<'a>, SpdkTable<'a, 'l, N>) {
    let tabled = tabled(held, arena, depth, Refused::Stops(PATIENCE));
    tabled.unwrap_or_else(|unready| unready.end("the case's bring-up failed"))
}

/// The volume `attach` gave over a driver that leased from `registration`, with that registration. A refused
/// attach hands its driver back: the driver and `registration` end through the shared proven stop within
/// [`PATIENCE`], and the case then fails as [`Unready::end`] fails it.
#[cfg(test)]
fn volume_of<'a, V, N: Native>(
    attach: Result<V, (impl std::fmt::Debug, SpdkDisk<'_, N>)>,
    registration: ArenaRegistration<'a>,
) -> (ArenaRegistration<'a>, V) {
    match attach {
        Ok(volume) => (registration, volume),
        Err((refusal, disk)) => {
            let reason = format!("the volume's attach: {refusal:?}");
            let unready = Refused::Stops(PATIENCE).stopped(reason, (disk, registration));
            unready.end("the case's bring-up failed")
        }
    }
}

/// The cases' one registration step: the registration of `arena` with `env` under `policy`, unmapped. Each case
/// that registers takes it from here, whether a bring-up of these fixtures follows or the case's own attach.
///
/// # Errors
///
/// The registration's refusal ([`Unready::unregistered`]): a refusal whose rollback failed too is kept, and a
/// case that ends on it aborts, so nothing of the case runs over the arena it left registered.
#[cfg(test)]
fn registered<'a>(
    env: &'a Environment,
    arena: &'a BufferArena<TestPlatform>,
    policy: DmaPolicy,
) -> Result<ArenaRegistration<'a>, Unready> {
    ArenaRegistration::register(env, arena, policy).map_err(Unready::unregistered)
}

/// Registers the arena, attaches a driver under `config` as the pair `own`, maps and verifies, and enables the
/// driver's reservation commands. It issues no medium command: a caller reads the canary or passes a gate value
/// before its first read or write.
///
/// # Errors
///
/// The step that failed: by then no controller of this attach is attached with its disable unproven, as
/// [`Refused::Stops`] states, and the failure says whether the stop behind the step failed in its turn. An
/// attach that was refused and left no controller attached has its registration undone
/// ([`Unready::unattached`]), and the failure says whether that undo failed.
#[cfg(test)]
fn attach_as<'a, 'l>(
    lock: &'l OwnerLock,
    env: &'a Environment,
    arena: &'a BufferArena<TestPlatform>,
    (config, policy): (SpdkConfig, DmaPolicy),
    (own, limits): (
        crate::failover::evidence::Pair,
        crate::storage::ReservationLimits,
    ),
    refused: Refused,
) -> Result<(ArenaRegistration<'a>, SpdkDisk<'l>), Unready> {
    let registration = registered(env, arena, policy)?;
    let host = crate::bind::Host::system();
    let attach = |registration: &mut ArenaRegistration<'_>| {
        SpdkDisk::attach_without_authority(&host, lock, registration, config, own, limits)
    };
    readied(attach, registration, refused)
}

/// The attach of [`attach_as`] and the steps behind it, over any native: `attach` leases its device from
/// `registration`, which is unmapped. Each of the two diagnostics is one write that standard error may refuse,
/// and a refusal is dropped: an unwind there would end the process with the controller attached. The calling
/// thread blocks the file size signal ahead of each write and keeps it blocked, so a diagnostic past the file
/// size limit is such a refusal, and the signal, whose default action would end the process the same way, is
/// not delivered. A
/// thread whose mask call fails writes neither diagnostic. The map, the verification and the enabling run
/// whatever became of a diagnostic.
///
/// # Errors
///
/// As [`attach_as`].
#[cfg(test)]
fn readied<'a, 'l, N: Native>(
    attach: impl FnOnce(&mut ArenaRegistration<'_>) -> Result<SpdkDisk<'l, N>, SpdkAttachError>,
    mut registration: ArenaRegistration<'a>,
    refused: Refused,
) -> Result<(ArenaRegistration<'a>, SpdkDisk<'l, N>), Unready> {
    let attached = super::connect::attach_or_hold(&mut registration, attach);
    let mut disk = match attached {
        Ok(disk) => disk,
        Err(error) => {
            return Err(Unready::unattached(
                format!("attach: {error}"),
                registration,
            ));
        }
    };
    if let Some(facts) = disk.attach_facts() {
        let durable = completion_is_durable(facts.identify.raw().record(), &facts.identity);
        let (decoded, transfer) = (facts.identify.decoded(), facts.identify.transfer());
        if super::connect::file_size_signal_blocked() {
            crate::soak::complain(format_args!(
                "identify: {decoded:?} {transfer:?}, completion-without-volatile-cache {durable:?}"
            ));
        }
    }
    let verified = registration.map().and_then(|()| registration.verify());
    let report = match verified {
        Ok(report) => report,
        Err(error) => {
            let reason = format!("map and verify: {error:?}");
            return Err(refused.stopped(reason, (disk, registration)));
        }
    };
    let geometry = disk.geometry();
    if super::connect::file_size_signal_blocked() {
        crate::soak::complain(format_args!("startup: {report:?} {disk:?} {geometry:?}"));
    }
    if let Err(error) = disk.enable_reservations(&registration) {
        let reason = format!("enable reservations: {error:?}");
        return Err(refused.stopped(reason, (disk, registration)));
    }
    Ok((registration, disk))
}

#[cfg(test)]
fn publish<'s>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut SpdkVolume<'s, '_, '_>,
    key: &[u8; 32],
    metadata: usize,
    payload: &[u8],
) -> ExtentLease<'s, TestPlatform> {
    let mut budget = WorkBudget::new(1 << 16);
    let body = payload.len() - metadata;
    let attempt = storage
        .begin_fill(key, crate::storage::CacheVersion(0), 4, &mut budget)
        .expect("an attempt");
    let Decision::Admit(admit) = storage.decide_admission(Some(metadata), Some(body)) else {
        panic!("an open storage admits the fill");
    };
    let mut fill = attempt
        .reserve_storage(admit, Some(metadata), Some(body), 4, &mut budget)
        .expect("a reservation");
    let (start, mut taken, mut out) = (Instant::now(), 0, Vec::with_capacity(8));
    let mut last_refusal = None;
    loop {
        let progress = fill.progress(volume);
        assert!(!progress.failed, "every write succeeds");
        if progress.is_ready() {
            break;
        }
        // A submit the volume refused leaves its segment staged; a receive of no bytes retries it.
        match fill.receive(
            volume,
            &payload[taken..],
            &mut crate::storage::WorkBudget::with_io(0, usize::MAX, usize::MAX),
        ) {
            Ok(count) => taken += count,
            Err(refusal) => last_refusal = Some(refusal),
        }
        volume.poll_storage(0, &mut out);
        assert!(
            !volume.table_mut().recorded_loss(),
            "the volume lost its device with the fill's writes outstanding"
        );
        assert!(
            start.elapsed() < PATIENCE,
            "the fill's writes finished: {taken} of {} bytes taken, {progress:?}, last receive refusal {last_refusal:?}, readiness {:?}, {:?}",
            payload.len(),
            volume.readiness(),
            volume.authority_report()
        );
    }
    fill.publish(volume, u64::MAX, 4, &mut budget)
        .expect("published")
}

#[cfg(test)]
fn finish(volume: &mut SpdkVolume<'_, '_, '_>, op: ReadOp) -> (Vec<u8>, ReadStatus) {
    finish_by(volume, op, Instant::now() + PATIENCE)
}

#[cfg(test)]
fn finish_by(
    volume: &mut SpdkVolume<'_, '_, '_>,
    op: ReadOp,
    deadline: Instant,
) -> (Vec<u8>, ReadStatus) {
    let (mut bytes, mut out) = (Vec::new(), Vec::with_capacity(8));
    loop {
        assert!(
            !volume.table_mut().recorded_loss(),
            "the volume lost its device with the read outstanding"
        );
        assert!(Instant::now() < deadline, "the read ended");
        volume.poll_storage(0, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { chunk, .. } => {
                    bytes.extend_from_slice(chunk.bytes());
                    let _ = volume.grant_read(op);
                }
                ReadEvent::Done { status, .. } => return (bytes, status),
            }
        }
    }
}

/// Publishes a record and reads it back byte for byte, returning what a cold start reads it by.
#[cfg(test)]
fn round_trip<'s>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut SpdkVolume<'s, '_, '_>,
    seed: u64,
) -> RawRead {
    let (key, metadata) = ([seed as u8; 32], 40);
    let payload = bytes(metadata + 2 * 16384 + 5, seed);
    let lease = publish(storage, volume, &key, metadata, &payload);
    let id = lease.id();
    let locator = storage.live_pool().unwrap().records()[id.slot_index()].locator();
    let op = volume.read(lease, u64::MAX).expect("a read");
    let (read, status) = finish(volume, op);
    assert_eq!(status, ReadStatus::Complete);
    assert!(read == payload, "the read back is byte-exact");
    RawRead {
        locator,
        key,
        allocation: id.record_tag(),
        session: volume.session(),
        version: 0,
    }
}

/// Closes `volume` until it quiesced, releases it for its driver, stops the driver, undoes the registration, then detaches.
#[cfg(test)]
fn shut(volume: SpdkVolume<'_, '_, '_>, registration: ArenaRegistration<'_>) {
    let (start, mut out) = (Instant::now(), Vec::with_capacity(8));
    let (_, mut disk) = close_and_release(
        volume,
        |_| start.elapsed() < PATIENCE,
        |volume| {
            let _ = volume.poll_storage(0, &mut out);
            out.clear();
        },
    );
    stop(&mut disk);
    teardown(registration, disk);
}

fn address(bdf: &str) -> PciAddress {
    let hex = |range: std::ops::Range<usize>| u32::from_str_radix(&bdf[range], 16).unwrap();
    PciAddress {
        domain: hex(0..4),
        bus: hex(5..7) as u8,
        device: hex(8..10) as u8,
        function: hex(11..12) as u8,
    }
}

/// The mappings file `KESTRIKE_MAPPINGS` names, read by its path and held to the running instance and boot. The
/// read stands ahead of the owner lock, so its case holds it to the lock's own read ([`locked_as_read`]). A path
/// whose last component is not `mappings` is refused ahead of the read, as [`locked_at`] refuses it: its case
/// acts on this record ahead of the lock, and the lock reads no other entry of its directory.
/// The instance and the boot are read as the attach reads them (`Host::shown_instance_and_boot`), which gives
/// none where a mount covers an identifier: a case on such a host ends here. The check holds this one read:
/// the attach reads the two again, and a record that is stale by then is refused there.
#[cfg(test)]
fn mapped() -> Mappings {
    let path =
        std::env::var("KESTRIKE_MAPPINGS").expect("set KESTRIKE_MAPPINGS; see the module docs");
    let path = Path::new(&path);
    assert!(
        crate::soak::names_mappings(path),
        "KESTRIKE_MAPPINGS names the state directory's `mappings` file"
    );
    let mappings = Mappings::read(path).unwrap();
    let (instance, boot) = Host::system().shown_instance_and_boot().unwrap();
    mappings.check_current(&instance, &boot).unwrap();
    mappings
}

/// The owner lock over the volume `KESTRIKE_MAPPINGS` names and an environment allowing only its controller, for a
/// case that is handed no volume: [`bound_to`] with no expectation.
#[cfg(test)]
fn bound() -> (OwnerLock, Environment) {
    bound_to(None)
}

/// The owner lock over the volume `KESTRIKE_MAPPINGS` names and an environment allowing only its controller:
/// [`locked_to`] with `expected`, the volume the case was handed, where one is given, then [`started`] over the
/// mappings it returns. A refusal panics in [`locked_to`], ahead of the environment's initialization, so the case
/// takes no device step.
#[cfg(test)]
fn bound_to(expected: Option<&OsStr>) -> (OwnerLock, Environment) {
    let (lock, mappings) = locked_to(expected);
    let env = started(&mappings);
    (lock, env)
}

/// The half of [`bound`] ahead of the environment, for a case that is handed no volume: [`locked_to`] with no
/// expectation.
#[cfg(test)]
fn locked() -> (OwnerLock, Mappings) {
    locked_to(None)
}

/// The half of [`bound_to`] ahead of the environment: the owner lock over the volume `KESTRIKE_MAPPINGS` names, and
/// the mappings read through that lock and held there to the running instance and boot ([`locked_at`]). It
/// reads the host's instance and boot as the attach does, takes the lock and reads the mappings file through it: it
/// starts no environment and opens nothing of the mapped function, so a case that checks its records under the
/// lock ahead of [`started`] ends a refused check with the function untouched. Where `expected` is given, the
/// volume the case was handed, the record read through the lock is held to it under that lock
/// ([`locked_as_read`]), and a refusal panics here, with no environment started. A case that is handed no volume
/// reads once and compares nothing.
#[cfg(test)]
fn locked_to(expected: Option<&OsStr>) -> (OwnerLock, Mappings) {
    let path =
        std::env::var("KESTRIKE_MAPPINGS").expect("set KESTRIKE_MAPPINGS; see the module docs");
    let (instance, boot) = Host::system().shown_instance_and_boot().unwrap();
    let (lock, mappings) = locked_at(Path::new(&path), (&instance, &boot), || {}).unwrap();
    if expected.is_some() {
        locked_as_read(&lock, &mappings, expected).unwrap_or_else(|why| panic!("{why}"));
    }
    (lock, mappings)
}

/// The half of [`bound`] behind the lock: an environment allowing only the controller of `mappings`, which are
/// the ones [`locked`] or [`locked_to`] returned, so the environment is given the address of the function that
/// the locked mappings file names.
#[cfg(test)]
fn started(mappings: &Mappings) -> Environment {
    started_on(&Host::system(), mappings, Environment::initialize)
}

/// [`started`] on `host`, with `initialize` as the environment's start. FRAME-HELD stands ahead of that start, by
/// the read of the host's two settings that a hosted start and a cell's start make ahead of their environment
/// ([`DmaObserved::read`]): on a host with no IOMMU whose kernel may move a huge page by itself, the fixture
/// panics with the rule's words and calls no `initialize`, so no function is given a frame.
#[cfg(test)]
fn started_on<E, F: std::fmt::Debug>(
    host: &Host,
    mappings: &Mappings,
    initialize: impl FnOnce(&EnvConfig<'_>) -> Result<E, F>,
) -> E {
    if let Some(roads) = DmaObserved::read(host).movable {
        panic!("registration: Frames: {roads}");
    }
    // SAFETY: reads this thread's CPU.
    let core = u32::try_from(unsafe { libc::sched_getcpu() }).unwrap();
    let allowed = [address(
        &mappings
            .nvme
            .as_ref()
            .expect("the mappings record a volume")
            .bdf,
    )];
    initialize(&EnvConfig {
        core,
        hugepage_dir: Path::new("/dev/hugepages"),
        allowed: &allowed,
    })
    .unwrap()
}

/// FRAME-HELD ahead of the fixture's environment, over a made host with no IOMMU. Where the kernel has
/// contiguous memory and offlines pages softly, the fixture panics with the rule's words for both settings and
/// its environment's start is not called. The same host with a guest IOMMU unit, and the host with both
/// settings closed, each reach that start once.
///
/// The case rejects a fixture that starts its environment with no read of the two settings: its start is then
/// called on the first host.
#[test]
fn the_fixture_refuses_a_host_whose_kernel_may_move_a_huge_page_ahead_of_its_environment() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    const BOTH: &str = "registration: Frames: no IOMMU pins a huge page here, and the kernel may move one that a device addresses: CmaTotal: 65536 kB: take numa_cma= off the kernel's command line, add cma=0 there and boot the host; and vm.enable_soft_offline = 1: set vm.enable_soft_offline=0";
    let root = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "spdk-frames", 0o700);
    let host = Host {
        root: root.clone(),
        sys: root.join("sys"),
        proc: root.join("proc"),
        dev: root.join("dev"),
        ..Host::system()
    };
    let put = |path: std::path::PathBuf, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let table = "/dev/root / xfs rw 0 0\nproc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\n";
    let mounts = crate::bind::fixture::mountinfo(table, "/");
    put(host.proc.join("thread-self/mountinfo"), &mounts);
    let mode = "module/vfio/parameters/enable_unsafe_noiommu_mode";
    put(host.sys.join(mode), "Y\n");
    put(host.proc.join("sys/vm/memory_failure_recovery"), "1\n");
    let set = |area: &str, switch: &str| {
        let meminfo = format!(
            "MemTotal:       259244576 kB\nCmaTotal: {area} kB\nCmaFree:               0 kB\nHugepagesize:       2048 kB\n"
        );
        put(host.proc.join("meminfo"), &meminfo);
        put(host.proc.join("sys/vm/enable_soft_offline"), switch);
    };
    let mappings = crate::bind::mappings_tests::sample(None);
    // The panic's words where the fixture refused, and the calls of its environment's start.
    let ran = || {
        let calls = std::cell::Cell::new(0);
        let start = |_: &EnvConfig<'_>| {
            calls.set(calls.get() + 1);
            Ok::<(), ()>(())
        };
        let started = catch_unwind(AssertUnwindSafe(|| started_on(&host, &mappings, start)));
        let words = |payload: Box<dyn std::any::Any + Send>| payload.downcast::<String>().ok();
        (
            started.err().and_then(words).map(|words| *words),
            calls.get(),
        )
    };
    set("65536", "1\n");
    let open = ran();
    let unit = host.sys.join("class/iommu/dmar0");
    std::fs::create_dir_all(&unit).unwrap();
    let under_an_iommu = ran();
    std::fs::remove_dir(&unit).unwrap();
    set("0", "0\n");
    let closed = ran();
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(open, (Some(BOTH.to_owned()), 0), "both roads open");
    assert_eq!(
        under_an_iommu,
        (None, 1),
        "both roads open under a guest IOMMU"
    );
    assert_eq!(closed, (None, 1), "both roads closed with no IOMMU");
}

/// The owner lock of the directory that holds `path`, and the mappings read through that lock and held there to
/// `instance` and `boot`, so the record a case gives its environment is the one its lock serializes and its attach
/// reads. `path` names that directory's `mappings` entry, the one entry the lock reads. `ahead_of_the_read` runs
/// between the lock's acquisition and the read. A refusal behind the acquisition ends the lock.
///
/// # Errors
///
/// `Io` of kind `InvalidInput` for a path whose last component is not `mappings`, then `Io` for a lock that is
/// not acquired, then the errors of [`OwnerLock::mappings`], then `Instance`, then `Boot`, for a record of
/// another instance or boot.
#[cfg(test)]
fn locked_at(
    path: &Path,
    (instance, boot): (&str, &str),
    ahead_of_the_read: impl FnOnce(),
) -> Result<(OwnerLock, Mappings), MappingsError> {
    if !crate::soak::names_mappings(path) {
        let named = "KESTRIKE_MAPPINGS names the state directory's `mappings` file";
        let refused = std::io::Error::new(std::io::ErrorKind::InvalidInput, named);
        return Err(MappingsError::Io(refused));
    }
    let lock = OwnerLock::acquire(path.parent().unwrap()).map_err(MappingsError::Io)?;
    ahead_of_the_read();
    let mappings = lock.mappings()?;
    mappings.check_current(instance, boot)?;
    Ok((lock, mappings))
}

/// The record a volume case starts from is the `mappings` entry of the directory whose owner lock the fixture
/// took, as that entry stands under the lock, and the fixture checks the instance and the boot on that read.
/// The rows, in their order:
/// - the state directory holds a record of another instance. An act between the lock and the read exchanges the
///   directory under the state path for a stand-in that holds a record of another boot, and writes a record of
///   the running instance and boot into the locked directory: the fixture returns that record and keeps the lock
///   of the directory it read, and the stand-in's lock has no holder;
/// - the path names another entry of a directory no row has locked by then, which holds that directory's own
///   record: the fixture refuses the name and makes no lock file;
/// - an act between the lock and the read writes a record of another boot, then one of another instance, over
///   the locked directory's record of the running host: the fixture refuses each by its check.
///
/// The first row rejects each fixture that reads by the path, or ahead of the act: the state path names a record
/// of another instance ahead of the lock and one of another boot behind the exchange, and the locked directory
/// holds the record the row expects only behind the act. The last row rejects a check made on a read taken
/// ahead of its act, and its two refusals take one directory's lock in turn, so the second shows that the first
/// ended its lock.
#[test]
fn the_fixture_reads_and_checks_the_mappings_of_the_directory_it_locked() {
    use crate::bind::mappings_tests::sample;
    use std::io::ErrorKind::{InvalidInput, WouldBlock};
    let _live = crate::bind::fixture::Live::enter();
    let [held, behind] = [None, Some("a-later-driver")].map(sample);
    let other_boot = Mappings {
        boot: "another-boot".into(),
        ..held.clone()
    };
    let other_instance = Mappings {
        instance: "another-instance".into(),
        ..held.clone()
    };
    let current = (held.instance.as_str(), held.boot.as_str());
    let scratch =
        crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "spdk-fixture", 0o700);
    let [state, aside, stand_in, checked] =
        ["state", "aside", "stand-in", "checked"].map(|name| scratch.join(name));
    let seeded = [
        (&state, &other_instance),
        (&stand_in, &other_boot),
        (&checked, &held),
    ];
    for (directory, record) in seeded {
        std::fs::create_dir(directory).unwrap();
        record.write(&directory.join("mappings")).unwrap();
    }
    let mut named = None;
    let exchanged = locked_at(&state.join("mappings"), current, || {
        std::fs::rename(&state, &aside).unwrap();
        std::fs::rename(&stand_in, &state).unwrap();
        behind.write(&aside.join("mappings")).unwrap();
        named = Some(Mappings::read(&state.join("mappings")));
    });
    let kept = OwnerLock::acquire(&aside).map(drop);
    let free = OwnerLock::acquire(&state).map(drop);
    let exchanged = exchanged.map(|(_, read)| read);
    held.write(&checked.join("copy")).unwrap();
    let misnamed = locked_at(&checked.join("copy"), current, || {}).map(|(_, read)| read);
    let lock_file = checked.join(crate::bind::LOCK_NAME).exists();
    let entry = checked.join("mappings");
    let [boot, instance] = [&other_boot, &other_instance].map(|foreign| {
        held.write(&entry).unwrap();
        locked_at(&entry, current, || foreign.write(&entry).unwrap()).map(|(_, read)| read)
    });
    std::fs::remove_dir_all(&scratch).unwrap();
    assert!(
        matches!(
            (&exchanged, &misnamed, &boot, &instance),
            (
                Ok(read),
                Err(MappingsError::Io(refusal)),
                Err(MappingsError::Boot),
                Err(MappingsError::Instance),
            ) if *read == behind && refusal.kind() == InvalidInput
        ),
        "the exchange: {exchanged:?}; an entry of another name: {misnamed:?}; a record of another boot: \
         {boot:?}; a record of another instance: {instance:?}"
    );
    assert!(
        matches!(&named, Some(Ok(read)) if *read == other_boot),
        "the premise of the exchange: behind it the state path names the stand-in's record: {named:?}"
    );
    let kind = |taken: std::io::Result<()>| taken.map_err(|error| error.kind());
    assert_eq!(
        (kind(kept), kind(free), lock_file),
        (Err(WouldBlock), Ok(()), false),
        "the lock of the directory read behind the exchange, the stand-in's lock, and a lock file made for the \
         refused name"
    );
}

/// Holds the mappings a case read by the path `KESTRIKE_MAPPINGS` names, ahead of its owner lock, to the ones
/// `lock` reads from its state directory. A claim and a read of the function ahead of the lock come from the
/// first; the environment's allowed address, the records, the attach and the lines come from the second. They
/// differ where the entry changed between the two reads, or the path came to name another directory ahead of the
/// lock's acquisition. For a case that was handed a volume, [`locked_to`] hands it the record that its own lock
/// read, so the two are one entry read twice under that lock.
///
/// Where the two are equal and `expected` is given, the locked mappings pass only where they record an NVMe
/// entry whose `volume` is `expected`, byte for byte, on a kind and PCI pair whose row of the binder's identity
/// table takes the volume ID as its serial ([`identity_row`]). A local device recorded under that volume's name
/// stands on a row whose serial the operator states, and is refused. The binder refuses a bind and a release
/// while the lock is held, so neither replaces the entry that passed until the case drops its lock.
///
/// # Errors
///
/// In words, the first that holds: the lock's mappings do not read; they are not the ones read ahead of the lock;
/// they do not record `expected` on a row whose serial is the volume ID.
#[cfg(test)]
fn locked_as_read(
    lock: &OwnerLock,
    read: &Mappings,
    expected: Option<&OsStr>,
) -> Result<(), String> {
    let locked = lock
        .mappings()
        .map_err(|error| format!("the owner lock's mappings file does not read: {error:?}"))?;
    if &locked == read {
        let Some(expected) = expected else {
            return Ok(());
        };
        let held = locked.nvme.as_ref().is_some_and(|entry| {
            OsStr::new(&entry.volume) == expected
                && identity_row(entry.kind, entry.pci)
                    .is_some_and(|row| row.serial == SerialRule::VolumeId)
        });
        if held {
            return Ok(());
        }
        return Err(
            "the mappings the owner lock holds do not record the volume KESTRIKE_FIS_EXPECTED_VOLUME names on a \
             kind and PCI pair whose serial is the volume ID: a fault case runs on the volume its start handed it \
             and on no other device"
                .to_owned(),
        );
    }
    Err(
        "the mappings KESTRIKE_MAPPINGS names are not the ones the owner lock holds: the variable names the \
         state directory's own mappings file, and nothing changes it between the two reads"
            .to_owned(),
    )
}

/// Aborts the process when dropped during an unwind, so a failed check never
/// returns buffers the controller may still write.
pub(crate) struct AbortOnUnwind;

impl Drop for AbortOnUnwind {
    fn drop(&mut self) {
        if std::thread::panicking() {
            std::process::abort();
        }
    }
}

/// The SPDK driver meets the contract every `Disk` implementation meets, the
/// simulated device's leg of which runs in every lane, with the drained
/// buffers observed for the `KESTRIKE_IDLE_OBSERVATION_MS` interval the
/// platform owner declares for the volume. The contract ends with the
/// controller stopped.
#[test]
#[ignore = "needs a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn the_spdk_driver_meets_the_disk_contract() {
    let observe = Duration::from_millis(
        std::env::var("KESTRIKE_IDLE_OBSERVATION_MS")
            .expect("KESTRIKE_IDLE_OBSERVATION_MS names the idle buffers' observation interval")
            .parse()
            .expect("the observation interval is a whole number of milliseconds"),
    );
    assert!(
        observe > Duration::ZERO,
        "the volume's observation interval is positive"
    );
    let (lock, env) = bound();
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let (registration, mut disk) = start(&lock, &env, &arena);
    let guard = AbortOnUnwind;
    // SAFETY: `guard` aborts the process on an unwind out of the contract, before the arena unmaps or any buffer the controller may write is reacquired.
    unsafe {
        super::super::disk_contract::meets_the_disk_contract(&mut disk, &arena, observe, || {
            std::thread::sleep(Duration::from_micros(10));
        });
    }
    drop(guard);
    stop(&mut disk);
    teardown(registration, disk);
}

/// The attached volume derives a persistence profile from the facts the SPDK
/// driver returned, and a unit-sized, unit-aligned range qualifies. Each
/// `observe:` line prints after the assertion it follows passed.
#[test]
#[ignore = "needs a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn the_attached_volume_derives_a_persistence_profile() {
    let (lock, env) = bound();
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let (registration, mut disk) = start(&lock, &env, &arena);
    let facts = disk.attach_facts().unwrap().clone();
    let profile = PersistenceProfile::derive(&facts).unwrap();
    assert_ne!(
        profile.unit_source(),
        UnitSource::OneBlock,
        "the EBS volume reports a unit above one block"
    );
    assert_eq!(
        profile.unit_source(),
        UnitSource::Both,
        "both sources report"
    );
    eprintln!("observe: profile {}", profile.kind().name());
    let sector = u64::from(profile.sector_size());
    let unit = u32::try_from(profile.unit() * sector).unwrap();
    assert_eq!(unit, 16_384, "(NAWUPF 31 + 1) blocks of 512 bytes");
    let qualifying = (0..64u64)
        .map(|k| DeviceRange::new(k * u64::from(unit), unit).unwrap())
        .filter(|range| profile.qualifies(*range))
        .count();
    assert!(qualifying > 0, "a unit-sized range qualifies");
    eprintln!(
        "observe: unit-source {:?} unit {} granularity {} standard {:?} vendor {:?} qualifying {qualifying} of 64",
        profile.unit_source(),
        unit,
        profile.granularity() * sector,
        profile.standard_boundary(),
        profile.vendor_boundary()
    );
    let raw = facts.identify.raw();
    let decoded = facts.identify.decoded().unwrap();
    eprintln!("observe: vwc 0x{:02x}", raw.controller()[525]);
    eprintln!(
        "observe: atomics {:?} awupf {} atomicity-mode {}",
        decoded.atomics,
        decoded.awupf,
        profile.atomicity_mode()
    );
    eprintln!(
        "observe: vendor-fields {:?}",
        TornWriteFields::decode(raw, decoded)
    );
    eprintln!("observe: transfer {:?}", profile.limits());
    let digest = |page: &[u8]| {
        Sha256::digest(page)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    eprintln!(
        "observe: identify-sha256 controller {} namespace {}",
        digest(raw.controller()),
        digest(raw.namespace())
    );
    stop(&mut disk);
    teardown(registration, disk);
}

#[test]
#[ignore = "needs a local NVMe disk or a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn the_attached_driver_s_grant_selects_a_shape_that_attaches_again_at_its_table_depth() {
    use crate::storage::{AttachShape, ReservationLimits};
    let (lock, env) = bound();
    let policy = DmaPolicy {
        allow_no_iommu: true,
    };
    let own = crate::failover::evidence::Pair {
        exhid: crate::failover::identity::Exhid::new([1; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((1 << 32) | 1).unwrap(),
    };
    let limits = ReservationLimits::new(2, 2, 10, 10).unwrap();
    let config = |queue_depth| {
        let config = SpdkConfig {
            queue_depth,
            ..CONFIG
        };
        (config, policy)
    };
    let refused = Refused::Stops(PATIENCE);
    let first = arena_on(TestPlatform::linux(), 16, 5);
    let (registration, disk) = attach_as(&lock, &env, &first, config(24), (own, limits), refused)
        .unwrap_or_else(|unready| unready.end("the first attach failed"));
    // The facts, the depth and the shape are read as values here and held to the case's claims behind the
    // driver's stop: an assertion that failed with the driver live would unwind over an enabled controller.
    let facts = disk.attach_facts().cloned();
    let depth = disk.geometry().queue_depth;
    let shape = AttachShape::granted(&disk, 8192);
    if let Some(facts) = &facts {
        crate::soak::complain(format_args!(
            "grant: {:?} queue_depth {depth} serial {} nsid {} shape {shape:?}",
            facts.identify.transfer(),
            facts.identity.serial,
            facts.identity.nsid
        ));
    }
    proven_stop((disk, registration), PATIENCE)
        .unwrap_or_else(|unready| unready.end("the first driver's stop failed"));
    let facts = facts.expect("the attach's facts");
    let shape = shape.expect("a shape the grant selects");
    assert!(
        u32::from(shape.table_depth) <= depth,
        "the selected table of {} fits the driver's depth of {depth}",
        shape.table_depth
    );
    assert!(matches!(
        first.release(),
        Ok(crate::storage::Released::Complete)
    ));
    let buffer = shape.buffer_bytes;
    let second = crate::storage::volume_fixture::pools_with(
        TestPlatform::linux(),
        (16, buffer),
        (8, buffer),
        16_384,
        2,
    );
    let depth = u32::from(shape.table_depth);
    let (registration, disk) =
        attach_as(&lock, &env, &second, config(depth), (own, limits), refused)
            .unwrap_or_else(|unready| unready.end("the second attach failed"));
    // As behind the first attach: the identity and the shape are values until the driver stopped.
    let again = disk.attach_facts().cloned();
    let regranted = AttachShape::granted(&disk, 8192);
    if let Some(again) = &again {
        crate::soak::complain(format_args!(
            "grant: again {:?} queue_depth {} serial {} nsid {}",
            again.identify.transfer(),
            disk.geometry().queue_depth,
            again.identity.serial,
            again.identity.nsid
        ));
    }
    proven_stop((disk, registration), PATIENCE)
        .unwrap_or_else(|unready| unready.end("the second driver's stop failed"));
    let again = again.expect("the attach's facts");
    assert_eq!(
        (again.identity.serial, again.identity.nsid),
        (facts.identity.serial, facts.identity.nsid)
    );
    assert_eq!(regranted, Ok(shape));
    assert!(matches!(
        second.release(),
        Ok(crate::storage::Released::Complete)
    ));
}

/// The persistence contract holds on the volume across a host-side
/// controller disable, a detach and a fresh attach in this process.
/// `KESTRIKE_IDLE_OBSERVATION_MS` is the window, in milliseconds, a write
/// fetched before the disable and not yet complete is given to land between
/// the contract's two readbacks. NVMe permits a late landing inside it; the
/// case fails one with `qualified-late-landing`, and a pass means none was
/// observed within the window. The contract writes six units of the derived
/// profile's size, 16 KiB on EBS: one pair near the volume's start, one near
/// half its capacity and one near its end. The case fails as inconclusive
/// when the one completion pick before the disable observed every
/// outstanding write's completion; a completion that pick missed leaves
/// its write outstanding in the contract's bookkeeping, so a pass shows the
/// landing checks ran, with the in-flight status of each write at the
/// disable known only to the device.
/// Each `observe:` line prints after the assertion it follows passed.
#[test]
#[ignore = "needs a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn the_volume_meets_the_persistence_contract_across_a_controller_disable() {
    let window = Duration::from_millis(
        std::env::var("KESTRIKE_IDLE_OBSERVATION_MS")
            .expect("KESTRIKE_IDLE_OBSERVATION_MS names the late-landing window")
            .parse()
            .expect("the window is a whole number of milliseconds"),
    );
    assert!(
        window > Duration::ZERO,
        "the late-landing window is positive"
    );
    let (lock, env) = bound();
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let (registration, mut disk) = start(&lock, &env, &arena);
    let guard = AbortOnUnwind;
    let pause = || std::thread::sleep(Duration::from_micros(10));
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64;
    // SAFETY: `guard` aborts the process on an unwind out of the contract, before the arena unmaps or any buffer the controller may write is reacquired.
    let expectation =
        unsafe { super::super::persistence_contract::before_stop(&mut disk, &arena, nonce, pause) }
            .unwrap();
    let report = disk.witness().stop.expect("the disable read the registers");
    assert!(
        report.proven && report.cc & 1 == 0 && report.csts & 1 == 0,
        "CC.EN and CSTS.RDY read zero: {report:?}"
    );
    teardown(registration, disk);
    let (registration, mut disk) = start(&lock, &env, &arena);
    // SAFETY: as for the first half.
    let landed = unsafe {
        super::super::persistence_contract::after_reattach(
            &mut disk,
            &arena,
            &expectation,
            window,
            pause,
        )
    };
    drop(guard);
    let landed = landed.unwrap_or_else(|violation| panic!("{}: {violation:?}", violation.label()));
    assert!(
        super::super::persistence_contract::sometimes_outstanding(&[expectation.outstanding()]),
        "inconclusive: every outstanding write's completion was observed before the disable"
    );
    let landings: Vec<String> = landed
        .landings
        .iter()
        .map(|landing| {
            format!(
                "{} old {} new {} other {}",
                landing.token.raw(),
                landing.old,
                landing.new,
                landing.other
            )
        })
        .collect();
    eprintln!("observe: landing {}", landings.join(", "));
    eprintln!(
        "observe: completed-before-stop exact {} outstanding {} nonce {nonce:#x}",
        landed.completed,
        landed.landings.len()
    );
    eprintln!("observe: late-landing none within {}", window.as_millis());
    stop(&mut disk);
    teardown(registration, disk);
}

#[test]
#[ignore = "needs a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn the_spdk_driver_passes_every_outcome_row_on_the_volume() {
    let (mut lock, env) = bound();
    let (first_authority, second_authority) = (
        crate::soak::tenure_authority(&mut lock),
        crate::soak::tenure_authority(&mut lock),
    );
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let (registration, mut disk) = start(&lock, &env, &arena);
    // Declared behind the attach, so a check that fails ahead of the first accepted command, or between the
    // proven stop and the detach, aborts as the checks between them do.
    let attached = AbortOnUnwind;
    let geometry = disk.geometry();

    // Refused: past the capacity, and at the admission depth.
    let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let past = DeviceRange::new(geometry.capacity, 4096).unwrap();
    // SAFETY: each buffer is exclusive to its command until its completion is picked; a refusal ends the obligation.
    let refused =
        unsafe { disk.submit_read(CommandToken::from_raw(1), past, buffer.range(4096).unwrap()) };
    assert_eq!(refused.unwrap_err().reason, RefusalReason::InvalidRange);
    let held: Vec<_> = (0..geometry.queue_depth)
        .map(|_| arena.acquire(PoolKind::ReadResponse).unwrap())
        .collect();
    let guard = AbortOnUnwind;
    let first = DeviceRange::new(0, 4096).unwrap();
    for (n, slot) in held.iter().enumerate() {
        // SAFETY: as above.
        unsafe {
            disk.submit_read(
                CommandToken::from_raw(10 + n as u64),
                first,
                slot.range(4096).unwrap(),
            )
        }
        .unwrap();
    }
    // SAFETY: as above.
    let full = unsafe {
        disk.submit_read(
            CommandToken::from_raw(99),
            first,
            buffer.range(4096).unwrap(),
        )
    };
    assert_eq!(full.unwrap_err().reason, RefusalReason::QueueFull);
    // A full sink makes no native call and takes nothing.
    let mut none = Vec::new();
    disk.pick_completions(&mut CompletionSink::new(&mut none, 0));
    assert!(none.is_empty());
    let out = pick_each(&mut disk, geometry.queue_depth as usize);
    for done in &out {
        eprintln!("read status {:?}", done.status);
        assert_eq!(done.status.classify(4096), Classification::Success);
    }

    // Accepted and succeeded: a write and the read that returns its bytes.
    let pattern: Vec<u8> = (0..4096u32).map(|n| (n % 251) as u8).collect();
    buffer.bytes_mut()[..4096].copy_from_slice(&pattern);
    let block = DeviceRange::new(4096, 4096).unwrap();
    // SAFETY: as above.
    unsafe {
        disk.submit_write(
            CommandToken::from_raw(2),
            block,
            buffer.range(4096).unwrap(),
        )
    }
    .unwrap();
    let written = pick_one(&mut disk);
    assert_eq!(
        (written.token, written.status.classify(4096)),
        (CommandToken::from_raw(2), Classification::Success)
    );
    buffer.bytes_mut().fill(0);
    // SAFETY: as above.
    unsafe {
        disk.submit_read(
            CommandToken::from_raw(3),
            block,
            buffer.range(4096).unwrap(),
        )
    }
    .unwrap();
    assert_eq!(
        pick_one(&mut disk).status.classify(4096),
        Classification::Success
    );
    assert_eq!(&buffer.bytes()[..4096], &pattern[..]);

    // Failed: the device refuses a range past the namespace, and its raw status passes through.
    disk.widen_capacity(4096);
    // SAFETY: as above.
    unsafe { disk.submit_read(CommandToken::from_raw(4), past, buffer.range(4096).unwrap()) }
        .unwrap();
    let failed = pick_one(&mut disk);
    eprintln!("past-capacity status {:?}", failed.status);
    assert_eq!(failed.status.classify(4096), Classification::Failed);

    // Quiesced: proven controller disable, then permanent refusal and silence.
    stop(&mut disk);
    drop(guard);
    // SAFETY: as above.
    let gone = unsafe {
        disk.submit_read(
            CommandToken::from_raw(5),
            block,
            buffer.range(4096).unwrap(),
        )
    };
    assert_eq!(gone.unwrap_err().reason, RefusalReason::DeviceGone);
    let mut out = Vec::with_capacity(4);
    disk.pick_completions(&mut CompletionSink::new(&mut out, 4));
    assert!(out.is_empty(), "Stopped produces no later terminal");
    teardown(registration, disk);
    drop(attached);
    drop((buffer, held));

    // A volume over a fresh driver round-trips a record.
    let storage = hardware_storage_on(RAW, 3 * 16384, 64);
    let (registration, disk) = start(&lock, &env, &arena);
    let attach = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        first_authority,
        8,
        TICK,
        &mut EngineBudget::new(1 << 24),
    );
    let (registration, mut volume) = volume_of(attach, registration);
    // Declared behind each volume's attach, so a check that fails with the volume attached aborts.
    let guard = AbortOnUnwind;
    open_polled(&mut volume, 1 << 20);
    let first = volume.session();
    let old = round_trip(&storage, &mut volume, 9);
    shut(volume, registration);
    drop(guard);

    // A cold start under the next, higher session trusts nothing the first one wrote.
    let storage = hardware_storage_on(RAW, 3 * 16384, 64);
    let (registration, disk) = start(&lock, &env, &arena);
    let attach = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        second_authority,
        8,
        TICK,
        &mut EngineBudget::new(1 << 24),
    );
    let (registration, mut volume) = volume_of(attach, registration);
    let guard = AbortOnUnwind;
    open_polled(&mut volume, 1 << 20);
    let stale = RawRead {
        session: volume.session(),
        ..old
    };
    let op = volume.read_raw(&stale, u64::MAX).expect("a raw read");
    let (exposed, status) = finish(&mut volume, op);
    assert!(exposed.is_empty(), "a stale record exposes nothing");
    let second = volume.session();
    assert!(second > first, "the second attach writes a higher session");
    assert_eq!(
        status,
        ReadStatus::HeaderMismatch(HeaderMismatch::Session {
            expected: second,
            found: first
        })
    );
    round_trip(&storage, &mut volume, 6);
    shut(volume, registration);
    drop(guard);

    let watchdog = Watchdog::arm(Duration::from_secs(30), Arc::new(Unreachable)).unwrap();
    env.finish(&watchdog).unwrap();
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
}

/// Reads, then writes, the outstanding-stop schedule hands the driver, one
/// per `SPAN`-byte block from the volume's start; the writes cover the
/// volume's second 64 KiB.
#[cfg(test)]
const READS: u64 = 4;
#[cfg(test)]
const WRITES: u64 = 4;
#[cfg(test)]
const SPAN: u32 = 16384;

#[cfg(test)]
type SpdkTable<'a, 'l, N> = CommandTable<'a, SpdkDisk<'l, N>>;

/// Why the outstanding-stop schedule earned no stop credit.
#[derive(Debug, PartialEq, Eq)]
#[cfg(test)]
enum StopFailure {
    /// The witness pick delivered a terminal, or the driver holds no accepted command without a staged
    /// terminal behind it.
    Drained {
        accepted: usize,
        staged: usize,
        delivered: usize,
    },
    /// The output had no room ahead of the witness pick, so the pick reached no native completion poll.
    NoRoom,
    /// The driver reported a loss ahead of the witness pick. A driver that is gone polls no completion, so the
    /// pick rang no doorbell for the commands the driver had accepted.
    Gone,
    /// The driver or the table records a loss behind the witness pick that the driver did not report ahead of
    /// it.
    Lost,
    /// The driver did not report the witness pick drained, with room, no loss, nothing delivered and commands
    /// waiting: the pick shows no healthy native completion poll, as on a driver that a stop call has reached.
    Unpolled,
    /// The first stop call found every command returned, or SPDK refused to
    /// start the disable with every command still held.
    NotDraining(QuiesceProgress),
    /// The stop ended neither proven nor delivered, with the last registers read and the census then.
    Unproven {
        progress: QuiesceProgress,
        report: Option<StopReport>,
        census: (u32, u32, u32),
    },
}

/// What a proven outstanding stop observed: the register words each stop
/// call after the first read, the last of them the certificate, the
/// commands the first call found outstanding, the terminals the proving
/// call left to later calls, and each command's one terminal.
#[derive(Debug)]
#[cfg(test)]
struct Stopped {
    reports: Vec<StopReport>,
    first_outstanding: u32,
    left_to_delivery: u32,
    /// Commands that completed before the proof, by their terminal's token.
    completed: Vec<CommandToken>,
    quiesced_reads: Vec<CommandToken>,
    /// Writes the stop ended; the device may or may not have written them.
    unknown_writes: Vec<CommandToken>,
}

/// The CC.EN and CSTS.RDY masks.
#[cfg(test)]
fn masks() -> (u32, u32) {
    // SAFETY: the mask accessors read native constants.
    unsafe {
        (
            sys::spdk_sys_nvme_cc_en_mask(),
            sys::spdk_sys_nvme_csts_rdy_mask(),
        )
    }
}

/// The table's pending commands and the read and write pools' buffers in storage custody.
#[cfg(test)]
fn census<N: Native>(
    table: &SpdkTable<'_, '_, N>,
    arena: &BufferArena<TestPlatform>,
) -> (u32, u32, u32) {
    (
        table.report().pending,
        arena.report(PoolKind::ReadResponse).storage,
        arena.report(PoolKind::ReceiveWrite).storage,
    )
}

/// Submits `reads` reads from block 0, then `writes` writes of a per-block
/// pattern from block [`READS`], in submission order; `reads` is at most
/// [`READS`], so the two ranges stay apart.
#[cfg(test)]
fn dispatch_of<'a, N: Native>(
    table: &mut SpdkTable<'a, '_, N>,
    arena: &'a BufferArena<TestPlatform>,
    reads: u64,
    writes: u64,
) -> Vec<CommandToken> {
    assert!(reads <= READS && writes <= WRITES);
    let range = |block: u64| DeviceRange::new(block * u64::from(SPAN), SPAN).unwrap();
    let mut tokens: Vec<CommandToken> = (0..reads)
        .map(|block| {
            table
                .submit_read(arena.acquire(PoolKind::ReadResponse).unwrap(), range(block))
                .unwrap()
        })
        .collect();
    let fill = |block: u64, bytes: &mut [u8]| bytes.fill(block as u8);
    let written = dispatch_writes(table, arena, READS..READS + writes, fill);
    tokens.extend(written.map(Result::unwrap));
    tokens
}

/// Submits one write of [`SPAN`] bytes at each block of `blocks`, in order, each after `fill` wrote its bytes from
/// the block's number, and yields each write's token or the table's refusal of it. A write is submitted as its
/// result is taken, so a caller that stops at a refusal submits no write behind it.
#[cfg(test)]
fn dispatch_writes<'a, D: Disk>(
    table: &mut CommandTable<'a, D>,
    arena: &'a BufferArena<TestPlatform>,
    blocks: impl IntoIterator<Item = u64>,
    mut fill: impl FnMut(u64, &mut [u8]),
) -> impl Iterator<Item = Result<CommandToken, Refusal>> {
    let range = |block: u64| DeviceRange::new(block * u64::from(SPAN), SPAN).unwrap();
    blocks.into_iter().map(move |block| {
        let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        fill(block, &mut buffer.bytes_mut()[..SPAN as usize]);
        let sent = table.submit_write(buffer, range(block));
        sent.map_err(|rejected| rejected.refusal)
    })
}

/// One pick, and what it shows of the commands the driver accepted. The driver delays each submit to its
/// completion poll, which rings the submission doorbell, and its pick makes that native poll only with room
/// in its output, on a running driver and with an accepted command that has no staged terminal. It reports
/// the pick drained only behind such a poll that was healthy, left it running and reaped less than its
/// budget. The witness credits the count of accepted commands without a staged terminal where the driver
/// reports the pick drained, the pick delivered nothing and neither the driver nor the table records a loss:
/// commands in the driver's custody, with no count of the commands the device holds; the one doorbell behind
/// the native poll follows from the driver's delayed submit and no case counts it. The
/// native poll is read from
/// the driver's report and not counted; the scripted cases hold that report to the scripted driver's call
/// log. A witness that fails names what it lacked, the first of these: room in `out` ahead of the pick, a
/// driver that reported no loss ahead of the pick, no loss recorded behind the pick, commands left waiting
/// with nothing delivered, and the driver's report of a drained pick. The count behind the pick stands for
/// the count ahead of it, since a pick accepts no command. Its line is kept by [`owe`] for the first stop call's
/// [`diagnose`], which follows the start of the disable: a write between
/// the pick and the first stop call would give the device the time of the
/// write to end the commands. A witness that fails writes its line at
/// once: a case on the volume ends there, with no stop of these commands behind it.
#[cfg(test)]
fn witness<'a, N: Native>(
    table: &mut SpdkTable<'a, '_, N>,
    out: &mut Vec<Terminal<'a>>,
) -> Result<usize, StopFailure> {
    let (room, gone) = (out.capacity() - out.len(), table.driver().lost());
    let pick = table.poll(out);
    let lost = table.driver().lost() || table.recorded_loss();
    let delivered = pick.delivered;
    let super::DriverWitness {
        accepted, staged, ..
    } = table.driver_witness();
    let witnessed = if room == 0 {
        Err(StopFailure::NoRoom)
    } else if gone {
        Err(StopFailure::Gone)
    } else if lost {
        Err(StopFailure::Lost)
    } else if delivered != 0 || accepted <= staged {
        Err(StopFailure::Drained {
            accepted,
            staged,
            delivered,
        })
    } else if !pick.drained {
        Err(StopFailure::Unpolled)
    } else {
        Ok(accepted - staged)
    };
    let said: fn(std::fmt::Arguments<'_>) = if witnessed.is_ok() { owe } else { diagnose };
    said(format_args!(
        "outstanding before stop: accepted {accepted}, staged {staged}, delivered {delivered}"
    ));
    witnessed
}

/// Quiesces the table until the driver proves the stop or `patient` says
/// stop waiting; `out` has room for every command. The first call must
/// report `Draining` with a command outstanding. Until the proof, every
/// call keeps the driver's lease and keeps each outstanding command's
/// buffer in storage custody; the proof then ends every outstanding command
/// as `Quiesced`. On a table that no stop call has reached, the first call
/// only starts the disable; each later call
/// reads the registers once, so each later call's report is a fresh read.
/// Each diagnostic goes through [`diagnose`]: standard error takes it
/// within two seconds or the stop gives it up, and behind the first line
/// that standard error did not take the thread writes none. The first stop
/// call's line follows the call that starts the disable, and ahead of it
/// stand the lines that [`owe`] kept between the witness's pick and that
/// call. Two of the
/// stop's four diagnostic sites stand ahead of its proof: the first stop
/// call's line, written once, and the registers' line, written in each
/// turn of the wait that reads a report. That wait runs under the caller's
/// patience, ten seconds in the restart form's stop and in the standing
/// stop cases. The two census checks
/// ahead of the proof still unwind: a census that differs is the driver's
/// defect and not an output's.
#[cfg(test)]
fn stop_outstanding<'a, N: Native>(
    table: &mut SpdkTable<'a, '_, N>,
    arena: &BufferArena<TestPlatform>,
    out: &mut Vec<Terminal<'a>>,
    mut patient: impl FnMut() -> bool,
) -> Result<Stopped, StopFailure> {
    let mut reports = Vec::new();
    let leased = table.driver_witness().leased;
    let mut progress = table.quiesce(out);
    diagnose(format_args!("first stop call: {progress:?}"));
    let first_outstanding = match progress {
        QuiesceProgress::Draining { outstanding } if outstanding > 0 => outstanding,
        _ => return Err(StopFailure::NotDraining(progress)),
    };
    loop {
        let report = table.driver_witness().stop;
        if let Some(report) = report {
            diagnose(format_args!(
                "registers: CC {:#010x} CSTS {:#010x} proven {}",
                report.cc, report.csts, report.proven
            ));
            reports.push(report);
        }
        match progress {
            QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
            | QuiesceProgress::Delivering { .. } => break,
            QuiesceProgress::Draining { .. } if patient() => {
                let (pending, reads, writes) = census(table, arena);
                assert_eq!(
                    reads + writes,
                    pending,
                    "each outstanding buffer stays held"
                );
                assert_eq!(table.driver_witness().leased, leased, "the lease stays");
            }
            _ => {
                return Err(StopFailure::Unproven {
                    progress,
                    report,
                    census: census(table, arena),
                });
            }
        }
        progress = table.quiesce(out);
    }
    let left_to_delivery = match progress {
        QuiesceProgress::Delivering { remaining } => remaining,
        _ => 0,
    };
    while let QuiesceProgress::Delivering { remaining } = progress {
        diagnose(format_args!(
            "delivering after the proof: {remaining} remaining"
        ));
        progress = table.quiesce(out);
    }
    assert_eq!(progress, QuiesceProgress::Quiesced(Quiesced::DeviceStopped));
    Ok(Stopped::sorted(
        reports,
        first_outstanding,
        left_to_delivery,
        out,
    ))
}

#[cfg(test)]
impl Stopped {
    /// Sorts the terminals in `out` by how they ended. Its one diagnostic goes through [`diagnose`]: an unwind
    /// behind the proof would lose the stop's terminals.
    fn sorted(
        reports: Vec<StopReport>,
        first_outstanding: u32,
        left_to_delivery: u32,
        out: &[Terminal<'_>],
    ) -> Self {
        let mut stopped = Self {
            reports,
            first_outstanding,
            left_to_delivery,
            completed: Vec::new(),
            quiesced_reads: Vec::new(),
            unknown_writes: Vec::new(),
        };
        for terminal in out {
            match terminal {
                Terminal::Quiesced {
                    token,
                    op: Operation::Read,
                    ..
                } => stopped.quiesced_reads.push(*token),
                Terminal::Quiesced {
                    token,
                    op: Operation::Write,
                    ..
                } => stopped.unknown_writes.push(*token),
                other => stopped.completed.push(other.token()),
            }
        }
        diagnose(format_args!(
            "returns after stop: completed {:?}, quiesced reads {:?}, writes of unknown outcome {:?}",
            stopped.completed, stopped.quiesced_reads, stopped.unknown_writes
        ));
        stopped
    }
}

/// The proven stop's checks: the last read is the certificate, with CC.EN
/// and CSTS.RDY clear in the raw words (an all-ones failed read has both
/// set), the commands the first stop call found outstanding are exactly
/// the ones the proof ended, since a stopping driver polls no completion,
/// and every submitted command returned one terminal.
#[cfg(test)]
fn check_stopped(stopped: &Stopped, tokens: &[CommandToken]) {
    let (en, rdy) = masks();
    let certificate = *stopped.reports.last().expect("a register read");
    assert!(certificate.proven, "{certificate:?}");
    assert_eq!((certificate.cc & en, certificate.csts & rdy), (0, 0));
    assert!(
        stopped.reports[..stopped.reports.len() - 1]
            .iter()
            .all(|report| !report.proven),
        "one proving read"
    );
    let mut seen = [
        &stopped.completed[..],
        &stopped.quiesced_reads,
        &stopped.unknown_writes,
    ]
    .concat();
    let mut submitted = tokens.to_vec();
    seen.sort_unstable_by_key(|token| token.raw());
    submitted.sort_unstable_by_key(|token| token.raw());
    assert_eq!(seen, submitted, "each command ends once");
    assert_eq!(
        stopped.quiesced_reads.len() + stopped.unknown_writes.len(),
        stopped.first_outstanding as usize,
        "the proof ends exactly the commands outstanding at the first stop call"
    );
}

/// The CPU this thread runs on, the first `model name` in `/proc/cpuinfo`
/// (empty on AArch64, whose kernels print none), the kernel release, and the
/// native build.
#[cfg(test)]
fn pins() -> String {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let cpuinfo = read("/proc/cpuinfo");
    let model = cpuinfo
        .lines()
        .find_map(|line| line.strip_prefix("model name"))
        .map_or("", |rest| rest.trim_start_matches([' ', '\t', ':']));
    // SAFETY: reads this thread's CPU.
    let core = unsafe { libc::sched_getcpu() };
    format!(
        "core {core} ({model}), kernel {}, native {}",
        read("/proc/sys/kernel/osrelease").trim(),
        sys::PINS
    )
}

/// The controller stops while dispatched reads and writes are outstanding,
/// which the host judges by observed completions: one pick on a running
/// driver, with room, makes a native completion poll that the driver
/// reports drained, delivers nothing and leaves no loss recorded, so the
/// driver holds the accepted commands,
/// with no count of the commands the device holds; the first
/// stop call finds the commands outstanding, register reads certify the
/// disable with every buffer and the lease held until then, and the proof
/// ends each outstanding command once, its write's outcome unknown. A
/// witness that lacks one of its conditions fails the case ahead of the
/// stop and names the condition. A failed stop keeps every buffer by
/// aborting the process.
#[test]
#[ignore = "needs a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn the_spdk_driver_stops_with_dispatched_reads_and_writes_outstanding() {
    stop_with(READS, WRITES);
}

/// Stops the controller with `reads` reads and `writes` writes outstanding,
/// recording each command's evidence before the stop and checking that the
/// proof ends exactly those commands, once each. Each line it prints behind
/// the dispatch goes through [`diagnose`], the line that opens
/// `evidence before stop: ` among them, on standard error: a
/// print that unwound between the dispatch and the proven stop would end
/// the process with the commands outstanding. The line of the witness's
/// count and conditions and the census line behind the witness are kept by
/// [`owe`] for the first stop call, as the witness's is.
#[cfg(test)]
fn stop_with(reads: u64, writes: u64) {
    let (lock, env) = bound();
    eprintln!("pins: {}", pins());
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    stop_on((&lock, &env), &arena, (reads, writes), None);
    let watchdog = Watchdog::arm(Duration::from_secs(30), Arc::new(Unreachable)).unwrap();
    env.finish(&watchdog).unwrap();
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
}

/// The standing stop requests the same queue-pair count as the bind step for the bound volume's kind.
#[cfg(test)]
fn stop_asked(lock: &OwnerLock) -> SpdkConfig {
    let depth = u16::try_from(CONFIG.queue_depth).unwrap();
    let entry = (lock.mappings().ok()).and_then(|mappings| mappings.nvme);
    let pairs = entry.map(|entry| crate::storage::AttachShape::queue_pairs(entry.kind));
    cell::device::asked_of(depth, pairs)
}

#[test]
fn the_standing_stop_asks_the_queue_pairs_of_the_bound_entry_s_kind() {
    use cell::binding::Record;
    let _live = crate::bind::fixture::Live::enter();
    let scratch =
        crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "spdk-stop-asked", 0o700);
    let sample = Record::sample();
    let other = sample.of_another_kind().expect("a record of the kind nvme");
    let asked = [("nvme", other, 2), ("ebs", sample, 1)].map(|(kind, record, pairs)| {
        let state = scratch.join(kind);
        std::fs::create_dir(&state).unwrap();
        record.write(&state);
        let lock = OwnerLock::acquire(&state).unwrap();
        (kind, stop_asked(&lock), pairs)
    });
    std::fs::remove_dir_all(&scratch).unwrap();
    for (kind, config, pairs) in asked {
        let stated = (config.queue_pairs, config.queue_depth);
        assert_eq!(stated, (pairs, CONFIG.queue_depth), "{kind}");
    }
}

/// `stop_on` runs [`stop_over`] on the bound disk, which it attaches at the configured depth.
/// When `hold` is `Some(duration)`, SPDK withholds matching reads and writes from the disk for `duration`.
/// An injection that SPDK refuses ends the table and its registration through the shared proven stop, and the
/// case fails behind it.
#[cfg(test)]
fn stop_on(
    (lock, env): (&OwnerLock, &Environment),
    arena: &BufferArena<TestPlatform>,
    (reads, writes): (u64, u64),
    hold: Option<Duration>,
) -> String {
    // The hold's injections are made up ahead of the attach: a conversion that failed with the table live
    // would unwind over an enabled controller.
    let depth = u16::try_from(CONFIG.queue_depth).unwrap();
    let mut injections = Vec::new();
    if let Some(hold) = hold {
        let micros = u64::try_from(hold.as_micros()).expect("a hold of 64 bits of microseconds");
        for (opcode, count) in [(OPC_READ, reads), (OPC_WRITE, writes)] {
            let count = u32::try_from(count).expect("a count within the schedule");
            if count > 0 {
                injections.push((opcode, micros, count));
            }
        }
    }
    let attach = || {
        let attached = start_with(lock, env, arena, stop_asked(lock));
        let (mut registration, mut table) = table_of(attached, arena, depth);
        for (opcode, micros, count) in injections {
            let rc = table
                .driver()
                .inject(opcode, true, micros, count, INTERNAL_ERROR);
            // An injection SPDK refuses ends the table and the registration through the shared proven stop,
            // and the case fails behind it.
            let installed =
                injection_installed(rc, (registration, table), Refused::Stops(PATIENCE));
            (registration, table) =
                installed.unwrap_or_else(|unready| unready.end("the held stop's injection failed"));
        }
        (registration, table)
    };
    stop_over(arena, attach, (reads, writes), hold)
}

/// The stop schedule of [`stop_with`] over the table that `attach` attaches: the bound disk's, or the scripted
/// driver's over a heap arena. It dispatches `reads` reads and `writes` writes, takes the witness, stops the
/// table through [`stop_outstanding`] and detaches the driver behind the proof. A witness that fails unwinds
/// under the guard, ahead of the first stop call. With `hold`, the attach had SPDK withhold the commands: the
/// schedule watches them held back ahead of the stop and names the hold in the row it returns.
#[cfg(test)]
fn stop_over<'a, 'l, N: Native>(
    arena: &'a BufferArena<TestPlatform>,
    attach: impl FnOnce() -> (ArenaRegistration<'a>, SpdkTable<'a, 'l, N>),
    (reads, writes): (u64, u64),
    hold: Option<Duration>,
) -> String {
    let (registration, mut table) = attach();
    // Declared after the table, so an unwind aborts before the table returns a buffer the controller may still access.
    let guard = AbortOnUnwind;
    let tokens = dispatch_of(&mut table, arena, reads, writes);
    let mut out = Vec::with_capacity(tokens.len());
    for (i, token) in tokens.iter().enumerate() {
        let evidence = table
            .evidence(*token)
            .expect("evidence for a submitted command");
        diagnose(format_args!("evidence before stop: {token:?} {evidence:?}"));
        let (operation, kind) = if (i as u64) < reads {
            (Operation::Read, PoolKind::ReadResponse)
        } else {
            (Operation::Write, PoolKind::ReceiveWrite)
        };
        assert_eq!(
            (evidence.operation, evidence.accepted, evidence.buffer.0),
            (operation, true, kind)
        );
    }
    let outstanding = witness(&mut table, &mut out).expect("an outstanding witness");
    assert!(table.driver_witness().leased, "the driver holds its lease");
    owe(format_args!(
        "outstanding before stop: {outstanding} accepted without a staged terminal; room and no loss ahead of the pick, the pick reported drained, nothing delivered and no loss behind it"
    ));
    owe(format_args!(
        "census before stop: {:?}",
        census(&table, arena)
    ));
    let held = hold.map(|hold| {
        let watched = held_back(&mut table, &mut out, tokens.len());
        let watched = watched.as_micros();
        format!(" held back {hold:?}, none ended in {watched} us of picks")
    });
    let start_at = Instant::now();
    let outcome = stop_outstanding(&mut table, arena, &mut out, || {
        start_at.elapsed() < PATIENCE
    });
    let took = start_at.elapsed();
    let (timeouts, _) = table.driver().timeouts();
    let row = |proof: &dyn std::fmt::Debug, out: &[Terminal<'_>]| {
        format!(
            "{reads} reads {writes} writes{}: stop returned after {} us, {proof:?}; ends [{}]; timeouts {timeouts}",
            held.as_deref().unwrap_or_default(),
            took.as_micros(),
            ends_of(&tokens, out, took).join(", ")
        )
    };
    let stopped = match outcome {
        Ok(stopped) => stopped,
        Err(failure) => {
            if held.is_some() {
                diagnose(format_args!(
                    "held stop: {}; attached again no, the controller stays attached",
                    row(&format_args!("unproven by {failure:?}"), &out)
                ));
            }
            diagnose(format_args!("failed stop, memory retained: {failure:?}"));
            panic!("the stop stayed unproven");
        }
    };
    check_stopped(&stopped, &tokens);
    assert!(tokens.iter().all(|token| table.evidence(*token).is_none()));
    let certificate = stopped.reports.last().expect("a register read");
    let proof = format_args!(
        "proven by CC {:#010x} CSTS {:#010x}",
        certificate.cc, certificate.csts
    );
    let row = row(&proof, &out);
    drop(out);
    diagnose(format_args!("final census: {:?}", census(&table, arena)));
    assert_eq!(census(&table, arena), (0, 0, 0));
    let Ok(disk) = table.release_idle() else {
        panic!("a quiesced table holds no pending or abandoned record");
    };
    teardown(registration, disk);
    drop(guard);
    row
}

/// The held-stop case passes [`stop_on`] a `HOLD` longer than both `IO_REPORT_US` and `PATIENCE`.
#[cfg(test)]
const HOLD: Duration = Duration::from_secs(60);
#[cfg(test)]
const _: () =
    assert!(HOLD.as_micros() > IO_REPORT_US as u128 && HOLD.as_nanos() > PATIENCE.as_nanos());
#[cfg(test)]
const WATCH: Duration = Duration::from_secs(1);

/// `held_back` polls `table` until [`WATCH`] has passed and returns the actual observation time, which can
/// exceed [`WATCH`]. `held` is the expected number of outstanding commands at each poll.
///
/// # Panics
///
/// A poll delivers a terminal, or the number of outstanding commands differs from `held`.
#[cfg(test)]
fn held_back<'a, N: Native>(
    table: &mut SpdkTable<'a, '_, N>,
    out: &mut Vec<Terminal<'a>>,
    held: usize,
) -> Duration {
    let watch = Instant::now();
    while watch.elapsed() < WATCH {
        let delivered = table.poll(out).delivered;
        let super::DriverWitness {
            accepted, staged, ..
        } = table.driver_witness();
        assert!(
            delivered == 0 && accepted.checked_sub(staged) == Some(held),
            "SPDK holds each command back: {held} held, accepted {accepted}, staged {staged}, delivered {delivered}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let watched = watch.elapsed();
    diagnose(format_args!(
        "held back: {held} outstanding, none ended in {} us of picks",
        watched.as_micros()
    ));
    watched
}

/// `ends_of` returns one entry per token in input order, including `not ended` for tokens awaiting a
/// terminal. For `Quiesced`, `took` denotes the observation time; for other terminals, `took` gives an upper
/// bound on completion time.
///
/// # Panics
///
/// `out` holds two terminals of one command or a terminal of no command of `tokens`.
#[cfg(test)]
fn ends_of(tokens: &[CommandToken], out: &[Terminal<'_>], took: Duration) -> Vec<String> {
    assert!(
        out.iter()
            .all(|terminal| tokens.contains(&terminal.token())),
        "each terminal ends a dispatched command: {out:?}"
    );
    let took = took.as_micros();
    tokens
        .iter()
        .map(|token| {
            let mut ends = out.iter().filter(|terminal| terminal.token() == *token);
            let end = ends.next();
            assert!(
                ends.next().is_none(),
                "each command ends once at the most: {out:?}"
            );
            match end {
                None => format!("{token:?} not ended"),
                Some(end @ Terminal::Quiesced { .. }) => format!("{end:?} at {took} us"),
                Some(end) => format!("{end:?} by {took} us"),
            }
        })
        .collect()
}

/// The controller stops with reads alone outstanding.
#[test]
#[ignore = "needs a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn the_spdk_driver_stops_with_a_read_outstanding() {
    stop_with(READS, 0);
}

/// The controller stops with writes alone outstanding; each write's outcome stays unknown.
#[test]
#[ignore = "needs a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn the_spdk_driver_stops_with_a_write_outstanding() {
    stop_with(0, WRITES);
}

/// SPDK holds each arm's commands back from the disk during driver shutdown.
///
/// Each `held stop:` result applies to the driver and disk used in that run.
#[test]
#[ignore = "needs a local NVMe disk or a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn a_stop_with_commands_held_back_from_the_disk_names_its_outcome_and_ends_each_once_at_the_most() {
    let (lock, env) = bound();
    // `assume_label` gives S4 of a single-reach disk its mechanism, and the attach takes such a disk.
    let volume = lock.mappings().unwrap().nvme.unwrap();
    let _label = super::super::assume_label(volume.kind);
    eprintln!("pins: {}", pins());
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let policy = DmaPolicy {
        allow_no_iommu: true,
    };
    let own = crate::failover::evidence::Pair {
        exhid: crate::failover::identity::Exhid::new([1; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((1 << 32) | 1).unwrap(),
    };
    let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
    for (reads, writes) in [(1, 0), (READS, 0), (0, 1), (0, WRITES)] {
        let row = stop_on((&lock, &env), &arena, (reads, writes), Some(HOLD));
        let refused = Refused::Stops(PATIENCE);
        let again = attach_as(
            &lock,
            &env,
            &arena,
            (CONFIG, policy),
            (own, limits),
            refused,
        );
        let (read, attached) = match again {
            Ok((registration, mut disk)) => {
                // The one read's buffer is asked as a value, and a refusal of the arena fails the case behind
                // the driver's stop.
                let buffer = arena.acquire(PoolKind::ReadResponse);
                let read = buffer.map(|buffer| {
                    let read = disk.canary(&registration, buffer, Duration::from_secs(5));
                    read.map(drop)
                });
                (read, Some((registration, disk)))
            }
            Err(failure) => {
                diagnose(format_args!(
                    "held stop: {row}; attached again no, {}",
                    failure.words
                ));
                failure.end("the next arm needs the disk attached again")
            }
        };
        // The driver is live here: the line goes through the bounded writer, which a standard error that
        // takes nothing cannot hold or unwind.
        if let Ok(read) = &read {
            diagnose(format_args!(
                "held stop: {row}; attached again yes, one read {read:?}"
            ));
        }
        // The arm above that attached gave its driver, and the other ended the case.
        let (registration, disk) = attached.expect("the next arm needs the disk attached again");
        // The driver ends through the shared proven stop, whose failure behind its proven disable is a value:
        // the case ends on it by its abort, and no unwind runs over a controller that stayed attached.
        proven_stop((disk, registration), PATIENCE)
            .unwrap_or_else(|unready| unready.end("the attached-again driver's stop failed"));
        if let Err(refusal) = read {
            panic!("the arena gives the one read its buffer: {refusal:?}");
        }
    }
    let watchdog = Watchdog::arm(Duration::from_secs(30), Arc::new(Unreachable)).unwrap();
    env.finish(&watchdog).unwrap();
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
}

/// The NVMe read opcode, and the generic internal-error status code an injection writes.
#[cfg(test)]
const OPC_READ: u8 = 0x02;
#[cfg(test)]
const INTERNAL_ERROR: (u8, u8) = (0, 0x06);
#[cfg(test)]
const OPC_WRITE: u8 = 0x01;

/// What an injected read's run observed: whether an application deadline
/// detached it first, and its terminal's variant, operation and status.
#[derive(Debug)]
#[cfg(test)]
struct InjectedEnd {
    expired: bool,
    variant: &'static str,
    op: Operation,
    status: Option<DeviceStatus>,
}

/// Arms an error injection for one read, submits the read through a table
/// over the attached driver of `held`, and polls until its terminal arrives, cancelling it once
/// `expire` passes to model an application deadline; then removes the
/// injection. The expired read must keep its slot and buffer incarnation.
/// Returns the registration of `held` with the table: a table the arena or
/// the driver refuses ends the driver through the shared proven stop, and an injection that SPDK refuses ends
/// the table and the registration through it.
#[cfg(test)]
fn injected_read<'a>(
    arena: &'a BufferArena<TestPlatform>,
    held: (ArenaRegistration<'a>, SpdkDisk<'a>),
    do_not_submit: bool,
    mut expire: Option<Duration>,
) -> (
    ArenaRegistration<'a>,
    SpdkTable<'a, 'a, super::native::Spdk>,
    InjectedEnd,
) {
    let (registration, mut table) = table_of(held, arena, 4);
    let rc = table
        .driver()
        .inject(OPC_READ, do_not_submit, 2_000_000, 1, INTERNAL_ERROR);
    // An injection SPDK refuses ends the table and the registration through the shared proven stop, and the
    // case fails behind it.
    let installed = injection_installed(rc, (registration, table), Refused::Stops(PATIENCE));
    let (registration, mut table) =
        installed.unwrap_or_else(|unready| unready.end("the read's injection failed"));
    // Held while the read is at the device, so an unwind aborts before its buffer returns.
    let guard = AbortOnUnwind;
    let token = dispatch_of(&mut table, arena, 1, 0)[0];
    let evidence = table.evidence(token).unwrap();
    eprintln!(
        "injection scope: qpair read opcode, count 1, do_not_submit {do_not_submit}; evidence {evidence:?}"
    );
    let (start, mut out, mut expired) = (Instant::now(), Vec::with_capacity(1), false);
    while out.is_empty() {
        assert!(start.elapsed() < PATIENCE, "the injected read ends");
        if expire.is_some_and(|after| start.elapsed() > after) {
            expire = None;
            expired = true;
            table.cancel(token).unwrap();
            assert_eq!(
                table.evidence(token).map(|e| (e.accepted, e.buffer)),
                Some((false, evidence.buffer)),
                "the expired read keeps its slot and buffer incarnation"
            );
            eprintln!("application expiry after {:?}", start.elapsed());
        }
        table.poll(&mut out);
        assert!(
            !out.is_empty() || !table.recorded_loss(),
            "the table lost its device with the injected read outstanding"
        );
    }
    eprintln!("terminal after {:?}: {:?}", start.elapsed(), out[0]);
    let end = match &out[0] {
        Terminal::Abandoned { op, status, .. } => ("Abandoned", *op, *status),
        Terminal::Failed { op, status, .. } => ("Failed", *op, Some(*status)),
        Terminal::Read { status, .. } => ("Read", Operation::Read, Some(*status)),
        other => panic!("an injected read ends otherwise: {other:?}"),
    };
    drop(out);
    table.driver().clear_injection(OPC_READ);
    eprintln!("injection removed");
    // The guard stands through the removal and its line: the table is still attached.
    drop(guard);
    let (variant, op, status) = end;
    (
        registration,
        table,
        InjectedEnd {
            expired,
            variant,
            op,
            status,
        },
    )
}

/// Whether `status` is exactly the status an injection of [`INTERNAL_ERROR`]
/// writes: its status code type and code, with the CRD, M and DNR bits clear;
/// a submitted command keeps its device phase bit, the one bit left out.
#[cfg(test)]
fn injected(status: Option<DeviceStatus>) -> bool {
    let code = u16::from(INTERNAL_ERROR.1) << 1 | u16::from(INTERNAL_ERROR.0) << 9;
    matches!(status, Some(DeviceStatus::Nvme(raw)) if raw & 0xFFFE == code)
}

/// SPDK holds a `do_not_submit` read off the device and synthesizes its
/// completion after the injection's timeout. An application deadline that
/// passes first leaves the read detached on its buffer until that
/// synthetic terminal, which ends it with the injected status and no read
/// view. The row is adapter evidence: no device saw the command.
#[test]
#[ignore = "needs a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn an_expired_read_held_by_a_synthetic_delay_ends_at_its_late_terminal() {
    let (lock, env) = bound();
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let attached = start(&lock, &env, &arena);
    let expire = Some(Duration::from_millis(200));
    let (registration, table, end) = injected_read(&arena, attached, true, expire);
    // The table is attached and idle: a print that standard error refuses, or a check that fails, aborts
    // ahead of the teardown.
    let guard = AbortOnUnwind;
    eprintln!("adapter-only evidence (synthetic, do_not_submit): {end:?}");
    assert!(end.expired);
    assert_eq!((end.variant, end.op), ("Abandoned", Operation::Read));
    assert!(injected(end.status), "{:?}", end.status);
    let disk = shut_table(table, &arena);
    teardown(registration, disk);
    drop(guard);
    let watchdog = Watchdog::arm(Duration::from_secs(30), Arc::new(Unreachable)).unwrap();
    env.finish(&watchdog).unwrap();
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
}

/// A submitted read whose completion SPDK rewrites to the injected status
/// reaches the table as `Failed` with that raw status.
#[test]
#[ignore = "needs a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn a_submitted_read_with_a_rewritten_status_fails_with_that_raw_status() {
    let (lock, env) = bound();
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let attached = start(&lock, &env, &arena);
    let (registration, table, end) = injected_read(&arena, attached, false, None);
    // The table is attached and idle: a print that standard error refuses, or a check that fails, aborts
    // ahead of the teardown.
    let guard = AbortOnUnwind;
    eprintln!("submitted status rewrite (do_not_submit false): {end:?}");
    assert_eq!(
        (end.expired, end.variant, end.op),
        (false, "Failed", Operation::Read)
    );
    assert!(injected(end.status), "{:?}", end.status);
    let disk = shut_table(table, &arena);
    teardown(registration, disk);
    drop(guard);
    let watchdog = Watchdog::arm(Duration::from_secs(30), Arc::new(Unreachable)).unwrap();
    env.finish(&watchdog).unwrap();
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
}

/// The window a read that no poll rang is held through, as a multiple of the time the device took for a rung
/// read of the same range, and that window's floor.
#[cfg(test)]
const UNRUNG_WINDOW: (u32, Duration) = (100, Duration::from_millis(100));

/// Makes reaping polls alone until the one command the table holds out ends as the read `token`. Returns the
/// reaping polls made and the bytes read.
#[cfg(test)]
fn reaped_to_its_end<N: Native>(
    table: &mut SpdkTable<'_, '_, N>,
    token: CommandToken,
) -> (u64, Vec<u8>) {
    let (begun, mut polls, mut out) = (Instant::now(), 0u64, Vec::with_capacity(1));
    while out.is_empty() {
        assert!(begun.elapsed() < PATIENCE, "the rung read ends");
        table.poll_arrived(&mut out);
        polls += 1;
        assert!(
            !out.is_empty() || !table.recorded_loss(),
            "the table lost its device with the read outstanding"
        );
    }
    match out.pop() {
        Some(Terminal::Read {
            token: ended, done, ..
        }) if ended == token => (polls, done.bytes().to_vec()),
        other => panic!("the read ends otherwise: {other:?}"),
    }
}

/// Through the reaping polls of a window no completion comes of a read that the driver accepted and no ordinary
/// poll followed, and behind one ordinary poll a reaping poll takes that read's completion whole.
///
/// The first read is the case's own control. On a device of kind `ebs` its submit writes it to its queue
/// pair. On a device of kind `nvme` the submit keeps it with the driver (`SpdkDisk::issue`), and the driver's
/// next pick with room, ordinary or reaping, writes it (`SpdkDisk::submit_held`). One ordinary poll follows
/// the submit and on kind `nvme` writes the read, and reaping polls alone then bring its terminal: a reaping
/// poll hands over a completion that stands at the device. The time from that ordinary poll to the terminal
/// gives the window, [`UNRUNG_WINDOW`]. The second read, of the same range, is submitted, and the case makes
/// no ordinary poll behind its submit until the window has passed: on kind `ebs` the submit wrote it, and on
/// kind `nvme` the first reaping poll of the window writes it. The case counts the reaping polls it makes
/// inside the window and fails where it made none. Each of them takes no completion from the device and hands
/// nothing over. One ordinary poll follows, which hands over nothing, and reaping polls alone then bring the
/// second read's terminal, with the bytes the first read gave.
///
/// The case observes completions and reads no doorbell, so a read that a poll of the window released and that
/// the device finished behind the window's end would pass it. That no reaping poll writes the submission
/// doorbell rests on the native case over the scripted registers, `crates/spdk-sys/src/reap_tests.rs`.
///
/// The `reaping polls:` line states the two times and the polls counted. Its result applies to the driver
/// and the disk of that run.
#[test]
#[ignore = "needs a local NVMe disk or a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn a_read_written_and_not_rung_stays_off_the_device_through_reaping_polls_until_an_ordinary_poll() {
    let (lock, env) = bound();
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let attached = start(&lock, &env, &arena);
    let (registration, mut table) = table_of(attached, &arena, 4);
    // Held while a read is at the device, so an unwind aborts before its buffer returns.
    let guard = AbortOnUnwind;
    let first = dispatch_of(&mut table, &arena, 1, 0)[0];
    let rung = Instant::now();
    assert_eq!(
        table.poll(&mut Vec::with_capacity(1)).delivered,
        0,
        "the ordinary poll reaps ahead of its ring, so it hands over nothing of a read it releases"
    );
    let (control_polls, control) = reaped_to_its_end(&mut table, first);
    let took = rung.elapsed();
    let window = (took * UNRUNG_WINDOW.0).max(UNRUNG_WINDOW.1);
    assert!(
        window < PATIENCE,
        "the window {window:?} stays inside the case's patience"
    );
    let second = dispatch_of(&mut table, &arena, 1, 0)[0];
    let (written, mut held) = (Instant::now(), 0u64);
    while written.elapsed() < window {
        let mut none = Vec::with_capacity(1);
        let (report, taken) = table.poll_arrived(&mut none);
        assert_eq!(
            (report.delivered, report.stale, taken, none.len()),
            (0, 0, 0, 0),
            "a reaping poll {:?} behind the submit of a read that no poll rang: (terminals delivered, stale \
             completions, completions taken from the device, terminals handed over)",
            written.elapsed()
        );
        assert!(!table.recorded_loss(), "the table lost its device");
        held += 1;
    }
    assert!(
        held > 0,
        "the window of {window:?} behind the second read's submit held no reaping poll, so the case observed \
         nothing of that read inside it"
    );
    assert_eq!(
        table.poll(&mut Vec::with_capacity(1)).delivered,
        0,
        "the ordinary poll that releases the read hands over nothing of it"
    );
    let released = Instant::now();
    let (polls, bytes) = reaped_to_its_end(&mut table, second);
    eprintln!(
        "reaping polls: the rung read ended {took:?} behind its ring, over {control_polls} reaping polls; the \
         read that no poll rang stood through {held} reaping polls over {window:?}, and ended {:?} behind the \
         ordinary poll, over {polls} reaping polls",
        released.elapsed()
    );
    assert_eq!(bytes.len(), SPAN as usize);
    assert!(
        bytes == control,
        "the released read gives the bytes the first read of the same range gave"
    );
    let disk = shut_table(table, &arena);
    teardown(registration, disk);
    // The guard stands through the table's shutdown and the teardown: a step of either that fails aborts.
    drop(guard);
    let watchdog = Watchdog::arm(Duration::from_secs(30), Arc::new(Unreachable)).unwrap();
    env.finish(&watchdog).unwrap();
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
    eprintln!(
        "through the counted reaping polls of the window no completion of the second read came, and behind one \
         ordinary poll a reaping poll took it whole"
    );
}

#[cfg(test)]
fn shut_table<'l, N: Native>(
    mut table: SpdkTable<'_, 'l, N>,
    arena: &BufferArena<TestPlatform>,
) -> SpdkDisk<'l, N> {
    let mut none = Vec::new();
    let start_at = Instant::now();
    while !matches!(table.quiesce(&mut none), QuiesceProgress::Quiesced(_)) {
        assert!(start_at.elapsed() < PATIENCE, "the table quiesced");
    }
    assert_eq!(census(&table, arena), (0, 0, 0));
    let Ok(mut disk) = table.release_idle() else {
        panic!("a quiesced table holds no pending or abandoned record");
    };
    stop(&mut disk);
    disk
}

/// A watchdog that expires while the stop of outstanding reads and writes
/// stalls before its proof asks the external controller, over the FIFOs
/// `KESTRIKE_CONTROLLER_REQUESTS` and `KESTRIKE_CONTROLLER_ACKS` name,
/// to fence the endpoint and contain the device and host. The registration
/// stays retained with the backing mapped, and the watchdog's drop waits
/// for the controller's acknowledgement. The case's order is
/// [`stall_escalates`], which a case without a volume runs as well.
#[test]
#[ignore = "needs a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS, and the containment controller's FIFOs"]
fn a_watchdog_expiry_during_a_pre_proof_stall_escalates_to_the_controller() {
    // The lane holds both FIFOs open read-write, so neither open waits for the other end.
    let requests = std::fs::OpenOptions::new()
        .write(true)
        .open(std::env::var("KESTRIKE_CONTROLLER_REQUESTS").unwrap())
        .unwrap();
    let acks = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(std::env::var("KESTRIKE_CONTROLLER_ACKS").unwrap())
        .unwrap();
    let supervisor = Arc::new(
        crate::native::ControllerSupervisor::new(
            std::env::var("KESTRIKE_MAPPINGS").unwrap(),
            requests,
            std::io::BufReader::new(acks),
        )
        .unwrap(),
    );
    stall_escalates(
        &supervisor,
        |supervisor| Watchdog::reserve(Duration::from_millis(100), supervisor),
        || (bound(), arena_on(TestPlatform::linux(), 16, 5)),
        |(lock, env), arena| {
            let depth = u16::try_from(CONFIG.queue_depth).unwrap();
            table_of(start(lock, env, arena), arena, depth)
        },
        Reserved::begin,
    );
}

/// The stall case over the volume that `bind` binds and `attach` attaches: the cell's, or the scripted
/// driver's over a heap arena. `reserve` starts the worker of the case's watchdog first, idle, so a worker
/// that cannot start fails the case with nothing bound and no command dispatched. The deadline starts where
/// `begin` runs, at the entry of the stall the case plants ahead of the proof and behind the lines the stop
/// wrote ahead of it: it times the planted stall alone, whatever time standard error took for those lines,
/// and no hang ahead of the stall. The stall hands the begun watchdog into a place declared behind the
/// guard, so an unwind joins it, which runs its containment to its return, ahead of the guard's abort.
#[cfg(test)]
fn stall_escalates<B, N, W, R>(
    supervisor: &Arc<crate::native::ControllerSupervisor<W, R>>,
    reserve: impl FnOnce(Arc<dyn Supervisor>) -> std::io::Result<Reserved>,
    bind: impl FnOnce() -> (B, BufferArena<TestPlatform>),
    attach: impl for<'a> FnOnce(
        &'a B,
        &'a BufferArena<TestPlatform>,
    ) -> (ArenaRegistration<'a>, SpdkTable<'a, 'a, N>),
    begin: impl FnOnce(Reserved) -> Watchdog + 'static,
) where
    N: Native,
    W: std::io::Write + Send + 'static,
    R: std::io::BufRead + Send + 'static,
{
    let reserved =
        reserve(supervisor.clone()).expect("the watchdog's worker starts ahead of the bind");
    let (bound, arena) = bind();
    let (mut registration, mut table) = attach(&bound, &arena);
    // Declared after the table, so an unwind aborts before the table returns a buffer the controller may still access.
    let guard = AbortOnUnwind;
    // Declared after the guard, so an unwind joins a begun watchdog ahead of the guard's abort.
    let begun = std::rc::Rc::new(std::cell::RefCell::new(None));
    let tokens = dispatch_of(&mut table, &arena, READS, WRITES);
    let mut out = Vec::with_capacity(tokens.len());
    witness(&mut table, &mut out).expect("an outstanding witness");
    owe(format_args!(
        "census before stall: {:?}",
        census(&table, &arena)
    ));
    let (waited, handed) = (supervisor.clone(), std::rc::Rc::clone(&begun));
    let stalled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stalling = stalled.clone();
    table.driver().stall_before_proof(move || {
        let unrequested_at_entry = !waited.requested();
        // The worker idled until this statement, so the deadline starts with the stall.
        *handed.borrow_mut() = Some(begin(reserved));
        let start = Instant::now();
        while !waited.requested() && start.elapsed() < PATIENCE {
            std::thread::sleep(Duration::from_millis(5));
        }
        stalling.store(
            unrequested_at_entry && waited.requested(),
            std::sync::atomic::Ordering::Release,
        );
    });
    let start_at = Instant::now();
    let stopped = stop_outstanding(&mut table, &arena, &mut out, || {
        start_at.elapsed() < PATIENCE
    })
    .expect("the disable proves the stop after the stall");
    check_stopped(&stopped, &tokens);
    let watchdog: Watchdog = begun.take().expect("the stall began the watchdog");
    assert!(watchdog.expired());
    // Asserted after the proof, so a stall the request did not land inside fails the case with the device stopped.
    assert!(
        stalled.load(std::sync::atomic::Ordering::Acquire),
        "the request reached the controller inside the stall, after it began and before the proof"
    );
    eprintln!("stalled until the request");
    eprintln!("containment requests {}", supervisor.calls());
    drop(out);
    let Ok(mut disk) = table.release_idle() else {
        panic!("a quiesced table holds no pending or abandoned record");
    };
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
    let retained = registration.unregister(&watchdog).unwrap_err();
    eprintln!("retained after expiry: {:?}", retained.error);
    assert_eq!(retained.error.step, RegistrationStep::Watchdog);
    drop(retained);
    drop(disk);
    let blocked = arena
        .release()
        .expect_err("the retained registration blocks the release");
    assert_eq!(blocked.registrations, 1);
    drop(watchdog);
    eprintln!("controller acknowledged {}", supervisor.acknowledged());
    assert!(supervisor.acknowledged());
    drop(guard);
}

/// A scripted table that holds no command, its driver leased from `registration`, which is handed back beside
/// the table; its polls complete every command unless the script queues poll results. A table the arena
/// refuses ends the driver it hands back through the shared proven stop.
#[cfg(test)]
fn scripted_table<'a>(
    arena: &'a BufferArena<TestPlatform>,
    mut registration: ArenaRegistration<'a>,
    address: &str,
) -> (ArenaRegistration<'a>, SpdkTable<'a, 'a, Scripted>) {
    SCRIPT.take();
    let queue = limits(CONFIG.queue_depth);
    let mut disk = SpdkDisk::<Scripted>::scripted_leased(address, queue, &mut registration);
    disk.set_reservation_limits(crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap());
    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(probe.range(SPAN).unwrap());
    drop(probe);
    let depth = u16::try_from(CONFIG.queue_depth).unwrap();
    table_of((registration, disk), arena, depth)
}

/// A scripted table holding the schedule's eight commands, submitted and
/// not yet polled, its driver leased
/// from `registration`, which is handed back beside it; its polls complete
/// every command unless the script queues poll results.
#[cfg(test)]
fn scripted<'a>(
    arena: &'a BufferArena<TestPlatform>,
    registration: ArenaRegistration<'a>,
    address: &str,
) -> (
    ArenaRegistration<'a>,
    SpdkTable<'a, 'a, Scripted>,
    Vec<CommandToken>,
) {
    let (registration, mut table) = scripted_table(arena, registration, address);
    let tokens = dispatch_of(&mut table, arena, READS, WRITES);
    (registration, table, tokens)
}

/// Two completion polls without completions, one for the witness pick and
/// one for the first stop call's pick, then a disable that reads CC.EN
/// still set `unproven` times before the proving read.
#[cfg(test)]
fn script_disable(unproven: usize) {
    let (en, _) = masks();
    SCRIPT.with_borrow_mut(|script| {
        script.poll.extend([(0, false), (0, false)]);
        script
            .registers
            .extend(std::iter::repeat_n((en, 0), unproven));
    });
}

/// The outstanding-stop schedule over the scripted driver: the witness
/// holds after a pick that made one native completion poll, the first stop
/// call drains with all eight
/// outstanding, the unproven read keeps every buffer, and the proving read
/// ends all eight as `Quiesced` with the writes' outcome unknown.
#[test]
fn the_outstanding_stop_schedule_certifies_the_disable_over_scripted_spdk() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let (_registration, mut table, tokens) =
        scripted(&arena, registration, "scripted:outstanding-stop");
    assert!(table.driver_witness().leased);
    script_disable(1);
    let mut out = Vec::with_capacity(tokens.len());
    assert_eq!(witness(&mut table, &mut out), Ok(8));
    assert_eq!(
        count(Call::Poll),
        1,
        "one native completion poll for the witness pick"
    );
    assert_eq!(census(&table, &arena), (8, 4, 4));
    let stopped = stop_outstanding(&mut table, &arena, &mut out, || true).unwrap();
    check_stopped(&stopped, &tokens);
    assert_eq!(
        (stopped.first_outstanding, stopped.left_to_delivery),
        (8, 0)
    );
    let (en, _) = masks();
    assert_eq!(
        stopped.reports,
        [
            StopReport {
                cc: en,
                csts: 0,
                proven: false
            },
            StopReport {
                cc: 0,
                csts: 0,
                proven: true
            }
        ]
    );
    assert_eq!(
        (
            stopped.completed.len(),
            stopped.quiesced_reads.len(),
            stopped.unknown_writes.len()
        ),
        (0, 4, 4)
    );
    drop(out);
    assert_eq!(census(&table, &arena), (0, 0, 0));
    // A stopped driver answers later quiesces without a read and keeps its certificate.
    let Ok(mut disk) = table.release_idle() else {
        panic!("a quiesced table holds no pending or abandoned record");
    };
    SCRIPT.with_borrow_mut(|script| script.registers.push_back((u32::MAX, u32::MAX)));
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(disk.witness().stop, stopped.reports.last().copied());
}

/// The witness's two bounds at their least: one read accepted, and an output with room for one terminal. The
/// output's capacity is the case's premise, since the witness reads its room from it. The pick makes one native
/// completion poll and the witness credits the one read; the stop behind it ends that read once, as `Quiesced`,
/// behind one unproven register read and the proving read. A witness that asked room for more than one terminal
/// would name the room here, and one that asked more than one accepted command without a staged terminal would
/// name a drain.
#[test]
fn one_read_and_room_for_one_terminal_earn_a_witness_of_one() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let (_registration, mut table) = scripted_table(&arena, registration, "scripted:least-witness");
    let tokens = dispatch_of(&mut table, &arena, 1, 0);
    script_disable(1);
    let mut out = Vec::with_capacity(1);
    assert_eq!(
        out.capacity(),
        1,
        "premise: the output has room for one terminal and no more"
    );
    assert_eq!(witness(&mut table, &mut out), Ok(1));
    assert_eq!(
        count(Call::Poll),
        1,
        "one native completion poll for the witness pick"
    );
    assert_eq!(census(&table, &arena), (1, 1, 0));
    let stopped = stop_outstanding(&mut table, &arena, &mut out, || true).unwrap();
    check_stopped(&stopped, &tokens);
    assert_eq!(
        (stopped.first_outstanding, stopped.left_to_delivery),
        (1, 0)
    );
    assert_eq!(
        (
            &stopped.completed[..],
            &stopped.quiesced_reads[..],
            &stopped.unknown_writes[..]
        ),
        (&[][..], &tokens[..], &[][..]),
        "the stop ends the one read once, as quiesced"
    );
    drop(out);
    assert_eq!(census(&table, &arena), (0, 0, 0));
}

#[test]
fn a_read_the_first_stop_call_completes_still_certifies_the_disable() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let (_registration, mut table, tokens) = scripted(
        &arena,
        registration,
        "scripted:partly-completed-outstanding-stop",
    );
    let (en, _) = masks();
    SCRIPT.with_borrow_mut(|script| {
        script.poll.push_back((0, false));
        script.finished.push_back(1);
        script.registers.push_back((en, 0));
    });
    let mut out = Vec::with_capacity(tokens.len());
    assert_eq!(witness(&mut table, &mut out), Ok(8));
    let stopped = stop_outstanding(&mut table, &arena, &mut out, || true).unwrap();
    check_stopped(&stopped, &tokens);
    assert_eq!(stopped.first_outstanding, 7);
    assert_eq!(
        stopped.left_to_delivery, 0,
        "the completed read's empty slot spends none of the proving call's room"
    );
    assert_eq!(stopped.completed, [tokens[0]]);
    assert_eq!(
        (stopped.quiesced_reads.len(), stopped.unknown_writes.len()),
        (3, 4)
    );
    assert_eq!(
        stopped.reports,
        [
            StopReport {
                cc: en,
                csts: 0,
                proven: false
            },
            StopReport {
                cc: 0,
                csts: 0,
                proven: true
            }
        ]
    );
    drop(out);
    assert_eq!(census(&table, &arena), (0, 0, 0));
}

/// A stop that stays unproven past its patience fails with every buffer
/// still held, and only a later proving read returns them.
#[test]
fn an_unproven_outstanding_stop_fails_with_every_buffer_held() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let (_registration, mut table, tokens) =
        scripted(&arena, registration, "scripted:unproven-outstanding-stop");
    assert!(table.driver_witness().leased);
    script_disable(4);
    let mut out = Vec::with_capacity(tokens.len());
    witness(&mut table, &mut out).unwrap();
    let mut calls = 0;
    let failure = stop_outstanding(&mut table, &arena, &mut out, || {
        calls += 1;
        calls <= 2
    })
    .unwrap_err();
    let StopFailure::Unproven {
        progress,
        census: held,
        report: Some(report),
        ..
    } = failure
    else {
        panic!("{failure:?}")
    };
    assert_eq!(progress, QuiesceProgress::Draining { outstanding: 8 });
    assert!(!report.proven);
    assert_eq!(held, (8, 4, 4));
    assert!(out.is_empty(), "an unproven stop returns nothing");
    SCRIPT.with_borrow_mut(|script| script.registers.clear());
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    assert_eq!(
        table.driver_witness().stop.map(|report| report.proven),
        Some(true)
    );
    assert_eq!(out.len(), tokens.len());
    drop(out);
    assert_eq!(census(&table, &arena), (0, 0, 0));
}

/// Commands the pick completes earn no witness, and a stop with nothing
/// outstanding earns no stop credit: the first stop call reports every
/// command already returned.
#[test]
fn an_early_drain_fails_the_outstanding_witness() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let (_registration, mut table, tokens) =
        scripted(&arena, registration, "scripted:drained-outstanding-stop");
    assert!(table.driver_witness().leased);
    let mut out = Vec::with_capacity(tokens.len());
    assert_eq!(
        witness(&mut table, &mut out),
        Err(StopFailure::Drained {
            accepted: 0,
            staged: 0,
            delivered: 8
        })
    );
    assert_eq!(
        stop_outstanding(&mut table, &arena, &mut out, || true).unwrap_err(),
        StopFailure::NotDraining(QuiesceProgress::Quiesced(Quiesced::AllReturned))
    );
    drop(out);
    assert_eq!(census(&table, &arena), (0, 0, 0));
}

/// A table that holds no command earns no witness, and the witness names the drain: the pick has the schedule's
/// room, no loss stands ahead of it or behind it and it delivers nothing, but the driver holds no accepted
/// command, so the pick makes no native completion poll. A witness that read the driver's report of the pick
/// ahead of the commands left waiting would name a pick that the driver does not report drained.
#[test]
fn a_table_that_holds_no_command_fails_the_outstanding_witness() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let address = "scripted:witness-over-no-command";
    let (_registration, mut table) = scripted_table(&arena, registration, address);
    let mut out = Vec::with_capacity((READS + WRITES) as usize);
    assert_eq!(
        witness(&mut table, &mut out),
        Err(StopFailure::Drained {
            accepted: 0,
            staged: 0,
            delivered: 0
        })
    );
    assert_eq!(
        count(Call::Poll),
        0,
        "no native completion poll for the witness pick"
    );
}

/// A witness pick that completes one of the eight commands delivers it, so the witness fails as drained,
/// though the driver reports the pick drained and still holds seven: the commands a stop would end are no
/// longer the schedule's eight. The stop behind it ends the seven, and the completed read ends once as its
/// completion.
#[test]
fn a_partial_drain_fails_the_outstanding_witness() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let address = "scripted:partly-drained-outstanding-stop";
    let (_registration, mut table, tokens) = scripted(&arena, registration, address);
    // The witness pick's poll completes the first read; the first stop call's pick polls without a completion.
    SCRIPT.with_borrow_mut(|script| {
        script.poll.extend([(1, true), (0, false)]);
        script.finished.push_back(1);
    });
    let mut out = Vec::with_capacity(tokens.len());
    assert_eq!(
        witness(&mut table, &mut out),
        Err(StopFailure::Drained {
            accepted: 7,
            staged: 0,
            delivered: 1
        })
    );
    let stopped = stop_outstanding(&mut table, &arena, &mut out, || true).unwrap();
    check_stopped(&stopped, &tokens);
    assert_eq!(stopped.completed, [tokens[0]]);
    drop(out);
    assert_eq!(census(&table, &arena), (0, 0, 0));
}

/// The rest of a row whose witness pick lacks a condition of a dispatch, over the scripted driver with the
/// schedule's eight commands accepted and none staged and the driver's lease held. The pick into `out` makes
/// `polls` native completion polls, and the witness fails as `missing`: a pick that lacks a condition of a
/// dispatch earns no witness. The driver holds its lease behind the pick as ahead of it, where the pick's own
/// poll failed as well. The stop of the eight commands is still held to its register reads: the first
/// reads CC.EN set and ends nothing, the second reads CC.EN and CSTS.RDY clear and proves the stop, and each
/// command ends once as `Quiesced`. That the unproven read ends nothing is read in each turn of the stop's
/// wait, the turn behind that read among them: the arena counts the four read buffers and the four write
/// buffers in storage custody, a count that the stop routine holds equal to the table's pending commands, so
/// the commands outstanding behind the unproven read are the eight of the first stop call.
#[cfg(test)]
fn undispatched<'a>(
    table: &mut SpdkTable<'a, 'a, Scripted>,
    arena: &'a BufferArena<TestPlatform>,
    tokens: &[CommandToken],
    mut out: Vec<Terminal<'a>>,
    polls: usize,
    missing: StopFailure,
) {
    let held = table.driver_witness();
    assert_eq!((tokens.len(), held.accepted, held.staged), (8, 8, 0));
    assert!(held.leased, "the driver holds its lease");
    let ahead = count(Call::Poll);
    let witnessed = witness(table, &mut out);
    assert_eq!(
        count(Call::Poll) - ahead,
        polls,
        "the native completion polls of the witness pick"
    );
    assert_eq!(
        witnessed,
        Err(missing),
        "a pick that lacks a condition of a dispatch earns no witness"
    );
    assert!(
        table.driver_witness().leased,
        "the driver holds its lease behind the witness pick"
    );
    let (en, _) = masks();
    SCRIPT.with_borrow_mut(|script| script.registers.push_back((en, 0)));
    out.reserve_exact(tokens.len());
    let stopped = stop_outstanding(table, arena, &mut out, || {
        let held = [PoolKind::ReadResponse, PoolKind::ReceiveWrite];
        assert_eq!(
            held.map(|kind| arena.report(kind).storage),
            [4, 4],
            "a stop call ahead of the proof ends no command"
        );
        true
    })
    .unwrap();
    check_stopped(&stopped, tokens);
    assert_eq!(
        (
            stopped.reports.len(),
            stopped.first_outstanding,
            stopped.completed.len(),
            stopped.quiesced_reads.len(),
            stopped.unknown_writes.len()
        ),
        (2, 8, 0, 4, 4)
    );
    drop(out);
    assert_eq!(census(table, arena), (0, 0, 0));
}

/// The eighth submit returns success with the controller's failure flag set behind it: the driver is gone,
/// the table holds all eight commands, and the witness pick makes no native completion poll, so no doorbell
/// rang for the batch and the witness fails on the loss.
#[test]
fn a_submit_lost_behind_its_return_fails_the_outstanding_witness() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let (_registration, mut table) =
        scripted_table(&arena, registration, "scripted:eighth-submit-lost");
    // Each submit reads the failure flag once behind its native call; the eighth read finds it set.
    SCRIPT.with_borrow_mut(|script| {
        script.failed.extend([false; 7]);
        script.failed.push_back(true);
    });
    let tokens = dispatch_of(&mut table, &arena, READS, WRITES);
    SCRIPT.with_borrow(|script| {
        assert!(
            script.failed.is_empty(),
            "the eighth submit read the set flag"
        );
        assert!(script.submits.iter().all(|submit| submit.rc == 0));
    });
    assert!(table.recorded_loss());
    let out = Vec::with_capacity(tokens.len());
    undispatched(&mut table, &arena, &tokens, out, 0, StopFailure::Gone);
}

/// The driver is gone ahead of the pick with eight commands accepted. The eight fill the table's share of data
/// commands, so the ninth submit is a reservation Report from the table's other share, which the native layer
/// refuses as gone. The witness pick makes no native completion poll and the witness fails on the loss.
#[test]
fn a_driver_gone_ahead_of_the_pick_fails_the_outstanding_witness() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let address = "scripted:gone-ahead-of-the-pick";
    let (_registration, mut table, tokens) = scripted(&arena, registration, address);
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
    let report = crate::storage::ReservationCommand::Report { not_before: 0 };
    let refused = crate::storage::SubmitRefusal {
        reason: RefusalReason::DeviceGone,
        code: Some(libc::ENXIO),
    };
    assert_eq!(
        table.submit_reservation(report, 0),
        Err(Refusal::Device(refused))
    );
    assert!(table.recorded_loss());
    let out = Vec::with_capacity(tokens.len());
    undispatched(&mut table, &arena, &tokens, out, 0, StopFailure::Gone);
}

/// A pick into an output without room reaches no native completion poll, so the witness fails on a running
/// driver that holds all eight commands and names the room. The stop behind it, into an output with room,
/// finds them outstanding.
#[test]
fn a_pick_without_room_fails_the_outstanding_witness() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let address = "scripted:witness-without-room";
    let (_registration, mut table, tokens) = scripted(&arena, registration, address);
    // The first stop call's pick, which has room, polls without a completion.
    SCRIPT.with_borrow_mut(|script| script.poll.push_back((0, false)));
    undispatched(
        &mut table,
        &arena,
        &tokens,
        Vec::new(),
        0,
        StopFailure::NoRoom,
    );
}

/// A witness pick whose one native completion poll fails leaves the driver gone behind it: the poll was not
/// healthy, so the witness fails on the loss recorded behind the pick, though the pick delivered nothing and
/// all eight commands are still held.
#[test]
fn a_failed_poll_in_the_pick_fails_the_outstanding_witness() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let address = "scripted:witness-poll-failed";
    let (_registration, mut table, tokens) = scripted(&arena, registration, address);
    SCRIPT.with_borrow_mut(|script| script.poll.push_back((-libc::ENXIO, false)));
    let out = Vec::with_capacity(tokens.len());
    undispatched(&mut table, &arena, &tokens, out, 1, StopFailure::Lost);
}

/// A witness pick behind a stop call finds the driver stopping: it reports no loss and polls no completion,
/// so it reports no drained pick and the witness fails, though the pick had room, delivered nothing and left
/// all eight commands held. The stop goes on to its proof.
#[test]
fn a_pick_on_a_stopping_driver_fails_the_outstanding_witness() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let address = "scripted:witness-behind-a-stop-call";
    let (_registration, mut table, tokens) = scripted(&arena, registration, address);
    // The stop call's pick polls without a completion.
    SCRIPT.with_borrow_mut(|script| script.poll.push_back((0, false)));
    let mut out = Vec::with_capacity(tokens.len());
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Draining { outstanding: 8 }
    );
    undispatched(&mut table, &arena, &tokens, out, 0, StopFailure::Unpolled);
}

/// A pick whose native completion poll unwinds leaves the loss in the table's record alone: the driver still
/// runs and reports none. The witness pick behind it makes one healthy native poll, which the driver reports
/// drained, delivers nothing and leaves all eight commands held, and the witness still fails, on the loss the
/// table records.
#[test]
fn a_loss_the_table_alone_records_fails_the_outstanding_witness() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let address = "scripted:loss-in-the-table-alone";
    let (_registration, mut table, tokens) = scripted(&arena, registration, address);
    // The first pick's poll unwinds; the witness pick and the first stop call's pick poll without a completion.
    SCRIPT.with_borrow_mut(|script| {
        script.poll_unwinds = true;
        script.poll.extend([(0, false), (0, false)]);
    });
    let mut out = Vec::with_capacity(tokens.len());
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| table.poll(&mut out)));
    assert!(
        unwound.is_err(),
        "premise: the scripted poll unwound out of the pick"
    );
    assert!(
        table.recorded_loss() && !table.driver().lost(),
        "premise: the table records the loss, and the driver reports none"
    );
    undispatched(&mut table, &arena, &tokens, out, 1, StopFailure::Lost);
}

#[test]
fn a_witness_pick_that_reads_the_set_removal_flag_polls_no_queue_and_earns_no_witness() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let (_registration, mut table, tokens) =
        scripted(&arena, registration, "scripted:lost-outstanding-stop");
    let picks = super::disk::PICKS_PER_REMOVAL_READ as usize;
    SCRIPT.with_borrow_mut(|script| {
        script
            .poll
            .extend(std::iter::repeat_n((0, false), picks - 1));
    });
    let mut out = Vec::with_capacity(tokens.len());
    for pick in 1..picks {
        assert_eq!(table.poll(&mut out).delivered, 0, "pick {pick}");
    }
    let requested = |calls: &[Call]| {
        calls
            .iter()
            .filter(|&&call| call == Call::Requested)
            .count()
    };
    assert_eq!(
        (requested(&calls()), table.recorded_loss()),
        (0, false),
        "premise: the removal read is due on the witness pick"
    );
    SCRIPT.with_borrow_mut(|script| script.requested = true);
    let before = calls().len();
    assert_eq!(witness(&mut table, &mut out), Err(StopFailure::Lost));
    assert_eq!(
        calls()[before..].to_vec(),
        [Call::Requested],
        "the witness pick read the set flag and polled no queue"
    );
    assert_eq!(
        census(&table, &arena),
        (8, 4, 4),
        "the table keeps every command's buffer"
    );
    let stopped = stop_outstanding(&mut table, &arena, &mut out, || true).unwrap();
    check_stopped(&stopped, &tokens);
    assert_eq!(
        (
            stopped.first_outstanding,
            stopped.completed.len(),
            stopped.quiesced_reads.len(),
            stopped.unknown_writes.len()
        ),
        (8, 0, 4, 4),
        "the proven stop ends each command once"
    );
    drop(out);
    assert_eq!(census(&table, &arena), (0, 0, 0));
}

#[test]
fn the_outcome_collection_takes_every_read_at_the_configured_depth() {
    SCRIPT.take();
    let arena = arena_on(TestPlatform::heap(4096), 16, 5);
    let depth = CONFIG.queue_depth;
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:outcome-depth", limits(depth));
    let held: Vec<_> = (0..depth)
        .map(|_| arena.acquire(PoolKind::ReadResponse).unwrap())
        .collect();
    disk.mark_verified(held[0].range(4096).unwrap());
    let first = DeviceRange::new(0, 4096).unwrap();
    for (n, buffer) in held.iter().enumerate() {
        // SAFETY: `held` keeps every submitted buffer alive and exclusive until `pick_each` collects all completions.
        unsafe {
            disk.submit_read(
                CommandToken::from_raw(10 + n as u64),
                first,
                buffer.range(4096).unwrap(),
            )
        }
        .unwrap();
    }
    let tokens: Vec<_> = pick_each(&mut disk, depth as usize)
        .iter()
        .map(|done| done.token.raw())
        .collect();
    assert_eq!(tokens, (10..10 + u64::from(depth)).collect::<Vec<_>>());
}

/// What a fault row does while the controller's injected fault is in effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
enum Fault {
    Read,
    Write,
    Stop,
}

/// The driver's timeout-callback count and the command ID of its last
/// report, when that report was on an I/O queue; `(0, None)` when the driver
/// reported no timeout or its last report was on the admin queue.
#[cfg(test)]
fn io_timeouts<N: Native>(volume: &mut SpdkVolume<'_, '_, '_, N>) -> (u64, Option<u16>) {
    match volume.table_mut().driver().timeouts() {
        (count, Some((qpair, cid))) if qpair != 0 => (count, Some(cid)),
        (_, _) => (0, None),
    }
}

/// A record on the volume while the controller injects a fault: the row
/// announces readiness, then issues reads, or fills, until the driver
/// reports an I/O timeout below the injected delay, and prints it. A read
/// or write row then waits for the late terminal, checks its bytes exact,
/// and, once the controller marks the fault ended, checks a read or a fill
/// exact at normal latency. A stop row closes the volume with the read
/// outstanding; a stop it cannot prove keeps every hold and parks.
///
/// The row runs on the volume its start handed it. Its first act reads `KESTRIKE_FIS_EXPECTED_VOLUME` as the
/// operating system holds the value, and panics where the variable is absent; a value that is no UTF-8 stays a
/// handed volume, one that equals no recorded volume. [`bound_to`] then ends the row, ahead of the environment
/// and of every device step, unless the mappings its owner lock holds record that volume on a row whose serial
/// is the volume ID.
#[cfg(test)]
fn under_fault(fault: Fault) {
    let handed =
        std::env::var_os("KESTRIKE_FIS_EXPECTED_VOLUME").expect("the controller's contract volume");
    let (mut lock, env) = bound_to(Some(handed.as_os_str()));
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    faulted(fault, &mut lock, &env, &arena);
    let watchdog = Watchdog::arm(Duration::from_secs(30), Arc::new(Unreachable)).unwrap();
    env.finish(&watchdog).unwrap();
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
}

#[cfg(test)]
fn faulted(
    fault: Fault,
    lock: &mut OwnerLock,
    env: &Environment,
    arena: &BufferArena<TestPlatform>,
) {
    let timeout_io_us: u64 = std::env::var("KESTRIKE_FIS_TIMEOUT_US")
        .expect("set KESTRIKE_FIS_TIMEOUT_US below the injected delay")
        .parse()
        .unwrap();
    // The rows read restoration as an I/O that ends within half the timeout, so the timeout must leave a read at
    // the volume's normal latency room under that half.
    assert!(
        timeout_io_us >= MIN_FIS_TIMEOUT_US,
        "KESTRIKE_FIS_TIMEOUT_US is at least {MIN_FIS_TIMEOUT_US} us, so a read at normal latency fits half of it"
    );
    let started = std::env::var("KESTRIKE_FIS_STARTED").expect("the controller's fault-start path");
    let ended = std::env::var("KESTRIKE_FIS_ENDED").expect("the controller's fault-end path");
    let abandoned = std::env::var("KESTRIKE_FIS_ABANDONED").expect("the controller's abandon path");
    let patience: u64 = std::env::var("KESTRIKE_FIS_DEADLINE_SECONDS")
        .expect("the controller's case deadline")
        .parse()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(patience);
    let config = SpdkConfig {
        timeout_io_us: Some(timeout_io_us),
        ..CONFIG
    };
    let authority = crate::soak::tenure_authority(lock);
    let (registration, disk) = start_with(lock, env, arena, config);
    let storage = hardware_storage_on(RAW, 3 * 16384, 64);
    let attach = Volume::attach(
        &storage,
        arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        8,
        TICK,
        &mut EngineBudget::new(1 << 24),
    );
    let (registration, mut volume) = volume_of(attach, registration);
    // Declared behind the volume's attach, so an open that fails aborts as every later check does.
    let guard = AbortOnUnwind;
    open_polled(&mut volume, 1 << 20);
    let (key, payload) = ([7u8; 32], bytes(40 + 2 * 16384 + 5, 7));
    drop(publish(&storage, &mut volume, &key, 40, &payload));
    eprintln!("fis: ready for the fault, timeout_io_us {timeout_io_us}");
    if !wait_for(&started, &abandoned, deadline) {
        return settle(volume, registration, guard);
    }
    let mut reader = storage.register().unwrap();
    let mut out = Vec::with_capacity(8);
    let pace = Duration::from_micros(timeout_io_us / 2);
    if fault == Fault::Write {
        let write = [8u8; 32];
        for generation in 8u64.. {
            assert!(
                Instant::now() < deadline,
                "the fault produced a timeout callback"
            );
            if Path::new(&abandoned).exists() {
                break;
            }
            let late = bytes(40 + 16384, generation);
            let (lease, timed, _) =
                fill_under_fault(&storage, &mut volume, &write, &late, deadline);
            // The fault may still delay this read, so it follows the case's deadline rather than PATIENCE.
            let op = volume.read(lease, u64::MAX).expect("a read");
            let (read, status) = finish_by(&mut volume, op, deadline);
            assert!(
                status == ReadStatus::Complete && read == late,
                "every write reads back exact"
            );
            if timed {
                if wait_for(&ended, &abandoned, deadline) {
                    restored_write(
                        &storage,
                        &mut volume,
                        &write,
                        timeout_io_us,
                        &abandoned,
                        deadline,
                    );
                }
                break;
            }
            std::thread::sleep(pace);
        }
        return settle(volume, registration, guard);
    }
    loop {
        assert!(
            Instant::now() < deadline,
            "the fault produced a timeout callback"
        );
        if Path::new(&abandoned).exists() {
            break;
        }
        let lease = reader
            .lookup(&key, 4, &mut WorkBudget::new(1 << 16))
            .unwrap();
        let (before, _) = io_timeouts(&mut volume);
        let op = volume.read(lease, u64::MAX).expect("a read");
        let (issued, mut read, mut timed) = (Instant::now(), Vec::new(), false);
        let status = 'read: loop {
            assert!(
                !volume.table_mut().recorded_loss(),
                "the volume lost its device with the read outstanding"
            );
            assert!(Instant::now() < deadline, "the read reached its terminal");
            volume.poll_storage(0, &mut out);
            for event in out.drain(..) {
                match event {
                    ReadEvent::Chunk { chunk, .. } => {
                        read.extend_from_slice(chunk.bytes());
                        let _ = volume.grant_read(op);
                    }
                    ReadEvent::Done { status, .. } => break 'read status,
                }
            }
            if let (count, Some(cid)) = io_timeouts(&mut volume)
                && !timed
                && count > before
            {
                timed = true;
                let report = volume.report();
                let held = arena.report(PoolKind::ReadResponse);
                eprintln!(
                    "observe: timeout of command {cid} after {} us with reads submitted {} done {}, {} read buffers held",
                    issued.elapsed().as_micros(),
                    report.reads_submitted,
                    report.reads_done,
                    held.count - held.free - held.retired
                );
                if fault == Fault::Stop {
                    stop_under_fault(volume, registration, guard);
                    return;
                }
            }
        };
        // Every read under the fault ends exact, the ones the fault delayed short of the timeout included; the
        // timed read is the one that also prints the witness.
        assert!(
            status == ReadStatus::Complete && read == payload,
            "every read under the fault ends exact"
        );
        if timed {
            eprintln!(
                "observe: late terminal exact after {} us",
                issued.elapsed().as_micros()
            );
            if wait_for(&ended, &abandoned, deadline) {
                restored_read(
                    &mut volume,
                    &mut reader,
                    &key,
                    &payload,
                    timeout_io_us,
                    &abandoned,
                    deadline,
                );
            }
            break;
        }
        std::thread::sleep(pace);
    }
    settle(volume, registration, guard);
}

/// Waits until the controller's mark file at `mark` exists, or returns
/// `false` once the abandon mark appears first.
#[cfg(test)]
fn wait_for(mark: &str, abandoned: &str, deadline: Instant) -> bool {
    while !Path::new(mark).exists() {
        if Path::new(abandoned).exists() {
            return false;
        }
        assert!(Instant::now() < deadline, "the controller wrote {mark}");
        std::thread::sleep(Duration::from_millis(200));
    }
    true
}

#[cfg(test)]
fn settle(
    volume: SpdkVolume<'_, '_, '_>,
    registration: ArenaRegistration<'_>,
    guard: AbortOnUnwind,
) {
    shut(volume, registration);
    drop(guard);
}

/// Replaces `key` with `payload`, polling until its writes finish, and
/// returns the lease, whether an I/O timeout arrived during the writes, and
/// how long they took.
#[cfg(test)]
fn fill_under_fault<'s, N: Native>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut SpdkVolume<'s, '_, '_, N>,
    key: &[u8; 32],
    payload: &[u8],
    deadline: Instant,
) -> (ExtentLease<'s, TestPlatform>, bool, Duration) {
    let mut budget = WorkBudget::new(1 << 16);
    let _ = storage.invalidate(key, 4, &mut budget);
    let _ = storage.maintain(&mut WorkBudget::new(1 << 16));
    let attempt = storage
        .begin_fill(key, crate::storage::CacheVersion(0), 4, &mut budget)
        .expect("an attempt");
    let Decision::Admit(admit) = storage.decide_admission(Some(40), Some(payload.len() - 40))
    else {
        panic!("an open storage admits the fill");
    };
    let mut fill = attempt
        .reserve_storage(admit, Some(40), Some(payload.len() - 40), 4, &mut budget)
        .expect("a reservation");
    let (begun, mut taken, mut timed) = (Instant::now(), 0, false);
    let mut out = Vec::with_capacity(8);
    let (before, _) = io_timeouts(volume);
    while !fill.progress(volume).is_ready() {
        assert!(!fill.progress(volume).failed, "every write succeeds late");
        assert!(Instant::now() < deadline, "the fill's writes finished");
        // A submit the volume refused leaves its segment staged; a receive of no bytes retries it.
        if let Ok(count) = fill.receive(
            volume,
            &payload[taken..],
            &mut WorkBudget::with_io(0, usize::MAX, usize::MAX),
        ) {
            taken += count;
        }
        volume.poll_storage(0, &mut out);
        assert!(
            !volume.table_mut().recorded_loss(),
            "the volume lost its device with the fill's writes outstanding"
        );
        if let (count, Some(cid)) = io_timeouts(volume)
            && !timed
            && count > before
        {
            timed = true;
            eprintln!(
                "observe: timeout of command {cid} after {} us with a write outstanding",
                begun.elapsed().as_micros()
            );
        }
    }
    let lease = fill
        .publish(volume, u64::MAX, 4, &mut budget)
        .expect("published");
    (lease, timed, begun.elapsed())
}

/// Reads `key` until one read completes exact within half the timeout.
#[cfg(test)]
fn restored_read<'s>(
    volume: &mut SpdkVolume<'s, '_, '_>,
    reader: &mut crate::storage::Registration<'s, TestPlatform>,
    key: &[u8; 32],
    payload: &[u8],
    timeout_io_us: u64,
    abandoned: &str,
    deadline: Instant,
) {
    loop {
        assert!(
            Instant::now() < deadline,
            "the volume's reads were restored"
        );
        if Path::new(abandoned).exists() {
            return;
        }
        let lease = reader
            .lookup(key, 4, &mut WorkBudget::new(1 << 16))
            .unwrap();
        let issued = Instant::now();
        let op = volume.read(lease, u64::MAX).expect("a read");
        let (read, status) = finish_by(volume, op, deadline);
        assert!(
            status == ReadStatus::Complete && read == payload,
            "every read is exact"
        );
        if issued.elapsed().as_micros() < u128::from(timeout_io_us / 2) {
            eprintln!("observe: restored exact bytes at normal read latency");
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Replaces `key` until one fill's writes finish within half the timeout
/// with no I/O timeout, then reads it back exact.
#[cfg(test)]
fn restored_write<'s>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut SpdkVolume<'s, '_, '_>,
    key: &[u8; 32],
    timeout_io_us: u64,
    abandoned: &str,
    deadline: Instant,
) {
    for generation in 1_000u64.. {
        assert!(
            Instant::now() < deadline,
            "the volume's writes were restored"
        );
        if Path::new(abandoned).exists() {
            return;
        }
        let payload = bytes(40 + 16384, generation);
        let (lease, timed, took) = fill_under_fault(storage, volume, key, &payload, deadline);
        let op = volume.read(lease, u64::MAX).expect("a read");
        let (read, status) = finish_by(volume, op, deadline);
        assert!(
            status == ReadStatus::Complete && read == payload,
            "every write reads back exact"
        );
        if !timed && took.as_micros() < u128::from(timeout_io_us / 2) {
            eprintln!("observe: restored exact bytes at normal write latency");
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Closes the volume while the read stays outstanding under the fault: a
/// proven stop releases the driver and tears down; an unproven one keeps
/// every hold and parks until the host is contained.
#[cfg(test)]
fn stop_under_fault(
    mut volume: SpdkVolume<'_, '_, '_>,
    registration: ArenaRegistration<'_>,
    guard: AbortOnUnwind,
) {
    // The witness needs the read outstanding when the disable began: the first call must find it pending, `Draining`
    // as `stop_outstanding` requires, or `Unproven`, which this row also accepts so a refused disable parks below.
    // The proof must be the device stopped. A quiesce whose poll returned the read first proves no stop under the
    // fault, so the row fails rather than earn the witness.
    let (begun, mut out) = (Instant::now(), Vec::with_capacity(8));
    let first = volume.close();
    assert!(
        !matches!(first, QuiesceProgress::Quiesced(_)),
        "the stop found the read outstanding: {first:?}"
    );
    let proof = loop {
        match volume.close() {
            QuiesceProgress::Quiesced(proof) => break proof,
            _ if begun.elapsed() > Duration::from_secs(600) => {
                eprintln!("observe: retained the stop stayed unproven under the fault");
                loop {
                    std::thread::park();
                }
            }
            _ => {
                volume.poll_storage(0, &mut out);
                out.clear();
            }
        }
    };
    assert_eq!(
        proof,
        Quiesced::DeviceStopped,
        "the stop ended with the device stopped, the read outstanding"
    );
    eprintln!(
        "observe: stop proven after {} us with the read outstanding",
        begun.elapsed().as_micros()
    );
    let (_proof, mut disk) = volume
        .release_driver()
        .map_err(|_| "proven")
        .expect("released");
    stop(&mut disk);
    teardown(registration, disk);
    drop(guard);
}

/// A read under injected latency or paused I/O reports its timeout and the
/// buffers it holds, ends exact at its late terminal, and reads exact at
/// normal latency once the fault ends.
#[test]
#[ignore = "needs a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS, under the FIS controller's fault"]
fn a_read_under_an_injected_fault_reports_its_timeout_and_ends_exact_at_its_late_terminal() {
    under_fault(Fault::Read);
}

/// A write under injected latency reports its timeout, reads back exact once
/// it lands, and lands at normal latency once the fault ends.
#[test]
#[ignore = "needs a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS, under the FIS controller's fault"]
fn a_write_under_an_injected_fault_reports_its_timeout_and_reads_back_exact() {
    under_fault(Fault::Write);
}

/// A stop under paused I/O with a read outstanding is proven or keeps custody.
#[test]
#[ignore = "needs a disposable EBS volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS, under the FIS controller's fault"]
fn a_stop_under_an_injected_fault_with_a_read_outstanding_is_proven_or_holds_custody() {
    under_fault(Fault::Stop);
}

/// A volume over a scripted driver that `configure` prepared, leased from `registration`, which is handed back
/// beside the volume. A refused attach ends the driver it hands back through the shared proven stop.
#[cfg(test)]
fn scripted_volume<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    mut registration: ArenaRegistration<'a>,
    address: &str,
    configure: impl FnOnce(&mut SpdkDisk<'a, Scripted>),
) -> (ArenaRegistration<'a>, SpdkVolume<'s, 'a, 'a, Scripted>) {
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted_leased(address, limits(8), &mut registration);
    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(probe.range(SPAN).unwrap());
    drop(probe);
    configure(&mut disk);
    let geometry = disk.geometry();
    disk.set_facts(crate::storage::volume_fixture::facts_for(
        geometry.capacity,
        geometry.max_transfer,
    ));
    let attach = Volume::attach(
        storage,
        arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture_limits(
            crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
        ),
        8,
        TICK,
        &mut EngineBudget::new(1 << 24),
    );
    let (registration, mut volume) = volume_of(attach, registration);
    open_polled(&mut volume, 64);
    (registration, volume)
}

#[test]
fn a_timeout_the_driver_reported_reaches_the_fault_rows_while_the_volume_serves() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let storage = heap_storage_on(RAW, 3 * 16384);
    let (_registration, mut volume) = scripted_volume(
        &storage,
        &arena,
        registration,
        "scripted:fis-timeout",
        |disk| disk.report_timeout(7),
    );
    assert_eq!(io_timeouts(&mut volume), (1, Some(7)));
}

#[test]
fn refilling_one_key_past_its_fill_records_and_raw_capacity_publishes_every_fill() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let storage = heap_storage_on(RAW, 3 * 16384);
    let (_registration, mut volume) = scripted_volume(
        &storage,
        &arena,
        registration,
        "scripted:fis-refill",
        |_| {},
    );
    let deadline = Instant::now() + PATIENCE;
    let fills = 2 * RAW / 16384;
    for generation in 0..fills as u64 {
        let payload = bytes(40 + 16384, generation);
        let (lease, timed, _) =
            fill_under_fault(&storage, &mut volume, &[8; 32], &payload, deadline);
        assert!(!timed, "the scripted driver reports no timeout");
        drop(lease);
    }
}

/// A table whose commands have ended quiesces as `AllReturned` while its
/// driver still runs; teardown requires the returned driver's stop proof.
#[test]
fn a_drained_table_shuts_to_a_driver_that_proves_its_stop_for_teardown() {
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    );
    let registration = registration_tests::ready(&env, &arena);
    let (registration, mut table, tokens) =
        scripted(&arena, registration, "scripted:drained-teardown");
    let mut out = Vec::with_capacity(tokens.len());
    assert_eq!(table.poll(&mut out).delivered, 8);
    drop(out);
    let mut none = Vec::new();
    assert_eq!(
        table.quiesce(&mut none),
        QuiesceProgress::Quiesced(Quiesced::AllReturned)
    );
    assert!(
        table.driver().stop_proof().is_none(),
        "the running driver proves no stop"
    );
    let disk = shut_table(table, &arena);
    teardown(registration, disk);
}

#[cfg(test)]
fn arena_on<P: crate::storage::Platform>(platform: P, read: u32, receive: u32) -> BufferArena<P> {
    let pools = [
        crate::storage::PoolSpec {
            kind: PoolKind::ReadResponse,
            count: read,
            buffer_len: 16384,
        },
        crate::storage::PoolSpec {
            kind: PoolKind::ReceiveWrite,
            count: receive,
            buffer_len: 16384,
        },
        crate::storage::PoolSpec {
            kind: PoolKind::Maintenance,
            count: 1,
            buffer_len: 16384,
        },
        crate::storage::PoolSpec {
            kind: PoolKind::Reservation,
            count: 2,
            buffer_len: 4096,
        },
    ];
    let config = crate::storage::BufferConfig {
        hugepage: crate::storage::HugepageSize::TwoMiB,
        nodes: crate::storage::NodeMask::from_nodes(&[0]).unwrap(),
        pools: &pools,
    }
    .validate()
    .unwrap();
    BufferArena::initialize(&config, platform, &mut EngineBudget::new(usize::MAX)).unwrap()
}

/// The owner's records a production attach admits for the volume's attach entry `entry`, written where the state
/// directory lacks them: a host key, an assignment signed under it that names this instance, the bound volume and
/// the zone `metadata` gives and carries the entry's key incarnation, and the local record the fresh path writes
/// at attempt 0. The state directory is the owner lock's: a 0700 directory of this user outside `/run`. Records
/// that stood before the call are kept as they are, another attach entry's among them, and the attach behind the
/// call then takes the pair they record. A case that attaches as `entry` and as no other holds the directory to
/// it ahead of this call and behind it ([`recorded_as`]).
#[cfg(test)]
fn recorded(lock: &mut OwnerLock, host: &Host, metadata: &dyn crate::bind::Metadata, entry: u32) {
    use crate::failover::assignment::{Assignment, Content};
    use crate::failover::identity::Incarnation;
    use std::fs;
    use std::os::unix::fs::OpenOptionsExt;
    // The instance as the attach reads it: none where a mount covers the identifier.
    let (instance, _) = host.shown_instance_and_boot().unwrap();
    let volume = lock.mappings().unwrap().nvme.unwrap().volume;
    let az = metadata
        .get("placement/availability-zone")
        .unwrap()
        .trim()
        .to_owned();
    let owner = lock
        .check_authority_directory()
        .expect("a 0700 state directory of this user outside /run");
    let state = lock.state_dir().to_path_buf();
    let private = |name: &str, bytes: &[u8]| {
        let path = state.join(name);
        if path.exists() {
            return;
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        std::io::Write::write_all(&mut file, bytes).unwrap();
        file.sync_all().unwrap();
    };
    let mut fresh = [0u8; 32];
    let (low, high) = fresh.split_at_mut(16);
    crate::entropy::os_entropy(low.try_into().unwrap()).unwrap();
    crate::entropy::os_entropy(high.try_into().unwrap()).unwrap();
    private("host.key", &fresh);
    let key: [u8; 32] = crate::bind::private_read(&state.join("host.key"), 32, owner)
        .expect("a private host key of this user")
        .try_into()
        .expect("a 32-byte host key");
    let assignment = Assignment {
        instance: instance.clone(),
        volume: volume.clone(),
        az,
        attachment: volume.clone(),
        incarnation: Incarnation::new(entry + 1).unwrap(),
        content: Content::Format,
        delete_on_termination: Some(false),
        ..crate::failover::assignment_tests::sample()
    };
    private("assignment", &assignment.sign(&key).unwrap());
    if !state.join("authority").exists() {
        lock.prepare_fresh(
            host,
            0,
            crate::failover::records::attachment_key(entry).unwrap(),
            || Ok::<(), ()>(()),
        )
        .expect("the state directory's assignment is of this attach entry");
    }
}

/// Holds the local record of `lock`'s state directory to the attach entry `entry`: the key of the record's pair
/// carries that entry's key incarnation, `entry + 1`, as the entry's assignment does. A directory that another
/// attach entry's run filled would give an attach that entry's pair.
///
/// # Errors
///
/// In words: a local record that does not read, or the incarnation its key carries where that is not the
/// entry's.
#[cfg(test)]
fn held_to_entry(lock: &OwnerLock, entry: u32) -> Result<(), String> {
    use crate::failover::restart::LocalSource;
    let record = lock
        .local()
        .map_err(|error| format!("the state directory's local record does not read: {error:?}"))?;
    let held = record.pair().key.incarnation().get();
    if entry.checked_add(1) == Some(held) {
        return Ok(());
    }
    Err(format!(
        "the state directory's records carry key incarnation {held}, and this run attaches as entry {entry}, \
         whose key incarnation is one above its number"
    ))
}

/// [`recorded`] for a case that attaches as `entry` and as no other: the case's check ahead of its
/// environment's start ([`fence_premise::start_behind`]). Its holds stand ahead of `connect`, the case's
/// connection to the metadata service, and of any write, in this order. The state directory passes the owner
/// lock's rule: a 0700 directory of this user outside `/run`. A local record that stands is the entry's
/// ([`held_to_entry`]). An `assignment` file that stands verifies under the directory's host key, carries
/// the entry's key incarnation, names the instance of `host` and then the volume of `lock`'s mappings,
/// the two [`recorded`] writes an assignment for, and owns the local record that stands beside it, by the
/// record rule of the attach admission (`failover::admission::validate_record`): the record names the
/// assignment's instance, volume and attachment. An attach entry's key incarnation is the same on every
/// volume and instance, so a directory that a run of the entry filled for another volume or instance
/// carries it, and the case's attach refuses such a directory only behind the environment's start.
/// A local record that stands with no `assignment` file beside it is refused: no assignment owns it. A
/// directory with no `assignment` file and no local record, an empty directory or one that holds a host key
/// alone, passes the assignment's holds and is written as [`recorded`] writes it. Behind the write the local
/// record is held to the entry again.
///
/// # Errors
///
/// In words: the directory the rule refuses, the refusal of [`held_to_entry`] ahead of the write or behind
/// it, an assignment that does not verify, the key incarnation it carries where that is not the entry's, the
/// instance or the volume it names where that is not the host's or the mappings', a local record it does
/// not own, and a local record that stands with no assignment.
///
/// # Panics
///
/// As [`recorded`] does. Where an assignment stands, a host whose instance ID or boot ID does not read or
/// stands under a mount, and
/// mappings that do not read or record no volume, panic here ahead of `connect` as they would in
/// [`recorded`] behind it.
#[cfg(test)]
fn recorded_as<M: crate::bind::Metadata>(
    lock: &mut OwnerLock,
    host: &Host,
    entry: u32,
    connect: impl FnOnce() -> M,
) -> Result<(), String> {
    use crate::failover::admission::validate_record;
    use crate::failover::identity::Key;
    use crate::failover::record::Binding;
    use crate::failover::restart::{Local, LocalSource};
    lock.check_authority_directory().map_err(|error| {
        format!("not a 0700 state directory of this user outside /run: {error:?}")
    })?;
    let stands = lock.local() != Err(Local::Absent);
    if stands {
        held_to_entry(lock, entry)?;
    }
    if lock.state_dir().join("assignment").exists() {
        let signed = lock.verified_assignment().map_err(|error| {
            format!("the state directory's assignment does not verify: {error:?}")
        })?;
        let held = signed.fields().incarnation.get();
        if entry.checked_add(1) != Some(held) {
            return Err(format!(
                "the state directory's assignment carries key incarnation {held}, and this run attaches as \
                 entry {entry}, whose key incarnation is one above its number"
            ));
        }
        let named = signed.fields();
        // The instance as the attach reads it: none where a mount covers the identifier.
        let (instance, _) = host.shown_instance_and_boot().unwrap();
        if named.instance != instance {
            return Err(format!(
                "the state directory's assignment names the instance {}, and this host is the instance \
                 {instance}",
                named.instance
            ));
        }
        let volume = lock.mappings().unwrap().nvme.unwrap().volume;
        if named.volume != volume {
            return Err(format!(
                "the state directory's assignment names the volume {}, and the owner lock's mappings record \
                 the volume {volume}",
                named.volume
            ));
        }
        if let Ok(record) = lock.local() {
            let binding = Binding {
                instance,
                volume,
                attachment: named.attachment.clone(),
            };
            let key = Key::attachment(named.incarnation);
            validate_record(&binding, key, Some(Ok(record))).map_err(|refused| {
                format!(
                    "the state directory's assignment does not own its local record: {refused:?}"
                )
            })?;
        }
    } else if stands {
        return Err(
            "the state directory holds a local record and no assignment that owns it".to_owned(),
        );
    }
    recorded(lock, host, &connect(), entry);
    held_to_entry(lock, entry)
}

/// A production attach reaches Live and round-trips a record on the bound volume: the state directory holds a host
/// key, a signed assignment naming this instance, volume and zone, and the local record the fresh path writes;
/// `SpdkDisk::attach` admits them and closes the medium gate; a read before the volume's gate refuses
/// `NotVerified`; the volume's gate passes on the device's own Register, Acquire and Report, opens the driver's
/// medium gate, formats and replays to Live. Serving comes from the test's fixture authority over the recorded
/// pair, the stand-in for the restart sequence's authority. The volume must be Multi-Attach io2, which carries NVMe
/// reservations and the extended host identifier, bound as a disposable test binding under a state directory
/// outside `/run`: the test writes the host key and assignment there when absent. The attach sets the recorded
/// host identifier on the controller, which keeps it across reconnects, so no qualification profile attaches the
/// same attachment in the same boot.
#[test]
#[ignore = "needs a disposable Multi-Attach io2 volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound under /var/lib, named by KESTRIKE_MAPPINGS, that no qualification profile attaches in the same boot"]
fn a_production_attach_reaches_live_and_serving_on_the_volume() {
    use crate::storage::ReservationLimits;
    let (mut lock, env) = bound();
    let host = Host::system();
    recorded(
        &mut lock,
        &host,
        &crate::bind::Imds::connect(60).unwrap(),
        0,
    );
    let authority = crate::soak::recorded_tenure_authority(&mut lock, &host);
    let limits = ReservationLimits::new(2, 2, 10, 10).unwrap();
    let storage = hardware_storage_on(RAW, 3 * 16384, 64);
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let policy = DmaPolicy {
        allow_no_iommu: true,
    };
    // The metadata service is asked ahead of the registration: a connection that fails unwinds with nothing
    // registered.
    let metadata = crate::bind::Imds::connect(60).unwrap();
    let registration = registered(&env, &arena, policy)
        .unwrap_or_else(|unready| unready.end("the production attach's registration failed"));
    // The gate's bit is read where the attach returns, ahead of the map, the verification and the enabling
    // that the bring-up runs behind it.
    let closed = std::cell::Cell::new(false);
    let attach = |registration: &mut ArenaRegistration<'_>| {
        let disk = SpdkDisk::<Spdk>::attach(&host, &lock, &metadata, registration, CONFIG, limits)?;
        closed.set(disk.medium_withheld());
        Ok(disk)
    };
    let stops = Refused::Stops(PATIENCE);
    let attached = readied(attach, registration, stops);
    let gated = attached.and_then(|held| medium_gate_closed(held, &arena, closed.get(), stops));
    let (registration, disk) =
        gated.unwrap_or_else(|unready| unready.end("the production attach failed"));
    let attach = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        8,
        TICK,
        &mut EngineBudget::new(1 << 24),
    );
    let (registration, mut volume) = volume_of(attach, registration);
    // Declared behind the volume's attach, so a check that fails with the volume attached aborts ahead of
    // the arena's release.
    let guard = AbortOnUnwind;
    open_polled(&mut volume, 1 << 20);
    let (start, mut out) = (Instant::now(), Vec::with_capacity(8));
    while volume.authority_state() != crate::failover::serving::State::Serving {
        assert!(
            !volume.table_mut().recorded_loss(),
            "the volume lost its device short of Serving: {:?}",
            volume.authority_report()
        );
        assert!(
            start.elapsed() < PATIENCE,
            "Serving after Live: {:?}",
            volume.authority_report()
        );
        volume.poll_storage(0, &mut out);
        out.clear();
    }
    drop(out);
    eprintln!(
        "production attach, serving under the fixture authority of the recorded pair: {:?}",
        volume.authority_report()
    );
    round_trip(&storage, &mut volume, 11);
    shut(volume, registration);
    drop(guard);
    let watchdog = Watchdog::arm(Duration::from_secs(30), Arc::new(Unreachable)).unwrap();
    env.finish(&watchdog).unwrap();
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
}

/// Twelve stops of an owner's volume with its writes at the device, each followed directly by the next attach
/// ([`stops::stops`]).
#[test]
#[ignore = "needs a cell: root, a bound disposable EBS volume whose head is zeroed, and KESTRIKE_MAPPINGS and the KESTRIKE_FENCE_TRIALS and KESTRIKE_FENCE_DEPTH variables of the stops module's documentation"]
fn an_owner_s_stops_with_writes_open_each_meet_a_prompt_attach_on_the_volume() {
    stops::stops();
}

/// The same-host restart reaches the fencing boundary through the host fencer and `connect_restart` on the bound
/// volume, after `a_production_attach_reaches_live_and_serving_on_the_volume` on the same binding, and its driver or
/// outstanding table ends through the shared proven stop. Under its owner lock ([`locked`]) the case takes the
/// local record through the owner lock's restart admission of it against the host's mappings and through the
/// state directory's signed assignment, which must own it
/// ([`fence_premise::recorded_pair`]), enrolls the record that check gave ([`enrolled`]), and starts its
/// environment only behind both ([`fence_premise::start_behind`], then [`started`]), so each refusal ends the
/// case with the mapped function untouched: a local record or a mappings file that does not read, a record that
/// the admission does not pair with the host's mappings, as one that names another instance or another volume
/// than the mappings file names, a state directory whose signed assignment does not read or verify, a record
/// that the assignment does not own, as one of another attachment or of another key incarnation, and an
/// admitted record that the fixture refuses to enroll.
#[test]
#[ignore = "needs a disposable Multi-Attach io2 volume that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound under /var/lib, named by KESTRIKE_MAPPINGS, whose own pair holds the reservation"]
fn the_restart_reaches_the_fencing_boundary_through_the_fencer_on_the_volume() {
    use fence_premise::{recorded_pair, start_behind};
    let (lock, mappings) = locked();
    let host = Host::system();
    let limits = crate::storage::ReservationLimits::new(2, 2, 1_000_000, 1_000_000).unwrap();
    let behind = start_behind(
        || {
            let recorded = recorded_pair(&lock, &host)?;
            enrolled(recorded, limits)
        },
        || started(&mappings),
    );
    let (enrolled, env) = behind.unwrap_or_else(|refusal| panic!("{refusal}"));
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let policy = DmaPolicy {
        allow_no_iommu: true,
    };
    let mut registration = registered(&env, &arena, policy)
        .unwrap_or_else(|unready| unready.end("the restart's registration failed"));
    let clock = crate::storage::BootClock::default();
    let (restarted, released, _) =
        restart_through_the_fencer(&lock, &host, (&arena, &clock), &mut registration, &enrolled);
    let watchdog = stop_released(released, registration, Duration::from_secs(30))
        .unwrap_or_else(|error| panic!("{error}: {restarted:?}"));
    env.finish(&watchdog).unwrap();
    let attempts = restarted
        .expect("the restart reaches the fencing boundary")
        .session()
        .target()
        .attempts;
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
    assert_eq!(attempts, 2);
}

/// Ends what a fencer released through the shared proven stop: its driver, or its table that still owns a command.
#[cfg(test)]
fn stop_released<N: Native>(
    released: crate::host::fencer::Release<'_, SpdkDisk<'_, N>>,
    registration: ArenaRegistration<'_>,
    patience: Duration,
) -> Result<Watchdog, String> {
    use crate::host::fencer::Release;
    match released {
        Release::Driver(disk) => super::connect::stop(disk, registration, patience),
        Release::Outstanding(table) => super::connect::stop_table(table, registration, patience),
        Release::Unconnected | Release::Refused => Err("the fencer never attached".to_owned()),
    }
}

/// What the restart's fixture holds for one local record, in the store's place: the record, the holder it
/// binds, and a volume record that enrolls the record's pair for the holder's live attach under the bounds of
/// `limits`. [`enrolled`] is its one constructor, and [`restart_through_the_fencer`] runs over it.
#[cfg(test)]
struct Enrolled {
    record: crate::failover::record::LocalRecord,
    holder: crate::failover::poll::Holder,
    volume: crate::failover::records::VolumeRecord,
    limits: crate::storage::ReservationLimits,
}

/// The fixture's enrollment of `record` for a same-host restart under `limits`. The fixture's volume record
/// holds one live attach of its host, at entry 0, and a volume record enrolls a pair for a live attach only
/// under that entry's own key: the fixture enrolls the pair of a record whose key is the key of attach entry
/// 0, as the records of the production attach case carry it where that case wrote them, and of no other. It
/// reads the record it is given and nothing of the device or of a state directory, so a case calls it ahead of
/// its first attach.
///
/// # Errors
///
/// In words, with nothing attached: a record whose volume or instance is no ID of its form, and a pair the
/// fixture's volume record refuses to enroll, with the refusal.
#[cfg(test)]
fn enrolled(
    record: crate::failover::record::LocalRecord,
    limits: crate::storage::ReservationLimits,
) -> Result<Enrolled, String> {
    use crate::failover::attachments::InstanceId;
    use crate::failover::poll::Holder;
    use crate::failover::records::{VolumeId, VolumeRecord};
    use crate::failover::restart::tests as restart_tests;
    let binding = record.binding();
    let volume = VolumeId::new(&binding.volume).ok_or_else(|| {
        let named = &binding.volume;
        format!("the local record's volume {named:?} is no volume ID; nothing is attached")
    })?;
    let instance = InstanceId::new(&binding.instance).ok_or_else(|| {
        let named = &binding.instance;
        format!("the local record's instance {named:?} is no instance ID; nothing is attached")
    })?;
    let holder = Holder {
        volume,
        host: restart_tests::host(),
        instance,
    };
    let bounds = crate::storage::gate_fixture::bounds_of(limits);
    let unenrolled = VolumeRecord {
        volume,
        pairs: Vec::new(),
        ..restart_tests::volume_record()
    };
    let enrolling = unenrolled.enroll(holder.host, record.pair(), &bounds);
    let volume = enrolling.map_err(|refused| {
        format!(
            "the restart's fixture does not enroll the local record's pair: {refused:?}; nothing is attached"
        )
    })?;
    // The record enrolled into holds no pair, so the enrollment is no replay of a pair it already holds.
    let volume = volume.expect("a volume record with no pair enrolls the pair it admits");
    Ok(Enrolled {
        record,
        holder,
        volume,
        limits,
    })
}

/// The same-host restart through the host fencer and `connect_restart` on the bound volume, over what
/// [`enrolled`] holds for the local record a production attach wrote, and over the unmapped `registration`: the
/// one sequence of the standing restart case and of the fence premise's restart form. The store it runs over
/// holds the enrolled volume record, and the connect takes the enrolled record. It reads no local record
/// itself: the sequence's own second step reads the record of `lock` and holds it to the pair enrolled here,
/// so a record whose pair, instance or volume changed behind the caller's enrollment is refused there, ahead
/// of the connect. Every device step passes through a
/// [`Tapped`](fence_premise::tap::Tapped) wrapper. Returns the sequence's result, what the fencer released, for
/// the caller's proven stop, and what the wrapper saw.
#[cfg(test)]
fn restart_through_the_fencer<'a, 'l>(
    lock: &'l OwnerLock,
    host: &Host,
    (arena, clock): (&'a BufferArena<TestPlatform>, &'a crate::storage::BootClock),
    registration: &mut ArenaRegistration<'_>,
    enrolled: &Enrolled,
) -> (
    Result<crate::failover::restart::Restarted, crate::failover::restart::Refused>,
    crate::host::fencer::Release<'a, SpdkDisk<'l>>,
    fence_premise::tap::Taps,
) {
    use crate::failover::records::ShardRecord;
    use crate::failover::restart::tests::{self as restart_tests, store};
    use crate::host::fencer::Fencer;
    use crate::host::inputs::{Inputs, restart};
    use crate::storage::store_tests::{client, shard};
    let (record, holder, limits) = (enrolled.record.clone(), enrolled.holder, enrolled.limits);
    let bounds = crate::storage::gate_fixture::bounds_of(limits);
    let records = store(
        ShardRecord {
            active: holder.volume,
            ..restart_tests::shard_record(1)
        },
        enrolled.volume.clone(),
    );
    let mut fencer = Fencer::new(
        &crate::host::HostGate::qualified(),
        move || {
            super::connect::connect_restart::<Spdk>(
                host,
                lock,
                registration,
                CONFIG,
                record,
                limits,
            )
        },
        limits,
        arena,
        clock,
    );
    let inputs = Inputs::new(shard(), holder, bounds, limits, 4)
        .expect("the bounds repeat the limits' registrants and Report deadline");
    let mut tapped = fence_premise::tap::Tapped::new(&mut fencer);
    let restarted = restart(&inputs, &[]).run(&mut client(&records), lock, &mut tapped);
    let taps = tapped.into_taps();
    (restarted, fencer.release(), taps)
}

#[test]
fn the_capped_driver_forwards_its_simulated_device_s_loss_and_word() {
    use crate::storage::device::loss_pairing::{Subject, reports};
    use crate::storage::device::sim::SimDisk;
    use cell::cap::Capped;
    reports::<Capped<SimDisk>>(|| {
        let (disk, control) =
            crate::storage::volume_fixture::attached(crate::storage::volume_fixture::config_for(7));
        let cap = disk.geometry().capacity;
        let disk = Capped::new(disk, cap)
            .map_err(|(refusal, _)| refusal)
            .unwrap();
        Subject::simulated(disk, control)
    });
}

#[test]
fn the_dry_driver_keeps_the_default_loss_answers() {
    use cell::shape::Dry;
    let (disk, _control) =
        crate::storage::volume_fixture::attached(crate::storage::volume_fixture::config_for(7));
    crate::storage::device::loss_pairing::unlatched::<Dry>(&Dry::of(&disk));
}
