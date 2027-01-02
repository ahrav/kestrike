use std::io::Write;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::time::{Duration, Instant};

use super::acceptance::behind;
use super::failure::{UNMARKED, unordered};
use super::inputs::{shown, whole};
use super::marked::{POOL, held_files, library_held, under_mark, unmarked};
use super::output::said;
use super::release::{Left, STEPS, left_line};
use super::run_lines::{RecordedHost, concluded_line, run_line};
use super::store::{Hold, Locked, Opened, Prepared, SoakClient, VolumeLabel};
use super::{Closed, Ended, Receipt, ReceiptError, SMOKE, Soak, SoakConfig, SoakFailure};
use crate::bind::{
    CROSSING, ESCALATE, HeldStart, Host, InstanceMark, MAPPINGS_NAME, Mappings, MappingsError,
    NOT_THE_WRITER, NodePages, NvmeBinding, OwnerLock, Trusted, VfioPosture, escaped_path,
    held_authority_directory, mappings_path, shell_word,
};
use crate::failover::bounds::{Bounds, BoundsError, Parameter};
use crate::failover::records::Reach;
use crate::host::renewal::Renewal;
use crate::index::{IndexConfig, Ratio, ShardLimits};
use crate::native::hosted::trust::{ruled_mappings, trust};
use crate::native::{
    ArenaRegistration, DmaObserved, DmaPolicy, EnvConfig, EnvError, Environment, NativeDma,
    RegistrationError, RegistrationStep, Watchdog, pci_address,
};
use crate::net::serving::Serving;
use crate::storage::device::DeviceClaim;
use crate::storage::device::ReservationLimits;
use crate::storage::device::connect::{self, Unready, file_size_signal_blocked, hold, stop};
use crate::storage::device::{ARENA, MAX_COMMAND};
use crate::storage::portable::{DEFAULT_MARKER, DEFAULT_SEGMENT, START_WAIT};
use crate::storage::{
    AttachError, AttachShape, BufferArena, BufferConfig, Cleanup, ClockContract, ClockScale,
    CpuSet, Disk, EngineBudget, FeedContract, HugepageSize, IO_UNIT, InitError, InitPhase,
    KeptBytes, LinuxPlatform, Native, NodeMask, PhysicalClock, PlacementConfig, Platform, PoolKind,
    PoolSpec, RecordConfig, Released, SegmentV2, ServingAuthority, Session, SpdkConfig, SpdkDisk,
    Storage, StorageConfig, StoreLabel, TickConfig, ValidatedBufferConfig, ValidatedConfig, Volume,
    VolumeConfig, VolumeWatermarks,
};

pub const SMOKE_BOUND: BoundConfig = BoundConfig {
    raw_bytes: 64 << 20,
    metadata_units: 40,
    slots: 64,
    run: Duration::from_secs(120),
    allow_no_iommu: false,
    clock_wait: START_WAIT,
};

#[derive(Debug, Clone, Copy)]
pub struct BoundConfig {
    /// Bytes of the volume the storage occupies, from its start.
    pub raw_bytes: usize,
    pub metadata_units: u64,
    pub slots: usize,
    /// How long the soak runs before it closes on its own.
    pub run: Duration,
    /// Whether this host is on the no-IOMMU allowlist.
    pub allow_no_iommu: bool,
    pub clock_wait: Duration,
}

/// The operator supplies every reservation-command and serving bound before
/// the owner lock.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum OperatorInputError {
    Missing(&'static str),
    /// Numeric parsing fails, or the value falls outside the range [`Input::bound`] states.
    Invalid(Input),
    /// A window must exceed `max(KESTRIKE_REPORT_PERIOD_US, KESTRIKE_T_REPORT) + KESTRIKE_T_REPORT +
    /// KESTRIKE_CLOCK_ERROR_US`. When the sum reaches `u64::MAX`, a larger window requires more than 64 bits.
    Sum,
}
impl std::fmt::Display for OperatorInputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(name) => write!(f, "missing {name}"),
            Self::Invalid(input) => write!(f, "invalid {}: {}", input.name(), input.bound()),
            Self::Sum => f.write_str(
                "invalid KESTRIKE_REPORT_PERIOD_US, KESTRIKE_T_REPORT or KESTRIKE_CLOCK_ERROR_US: max(KESTRIKE_REPORT_PERIOD_US, KESTRIKE_T_REPORT) + KESTRIKE_T_REPORT + KESTRIKE_CLOCK_ERROR_US stays below 18446744073709551615 microseconds, so that a KESTRIKE_SERVING_WINDOW_US above it exists",
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Input {
    Registrants,
    Commands,
    ReportDeadline,
    PreemptDeadline,
    Retries,
    Window,
    ReportPeriod,
    ClockError,
}

impl Input {
    pub(super) const ALL: [Self; 8] = [
        Self::Registrants,
        Self::Commands,
        Self::ReportDeadline,
        Self::PreemptDeadline,
        Self::Retries,
        Self::Window,
        Self::ReportPeriod,
        Self::ClockError,
    ];

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Registrants => "KESTRIKE_N_REG",
            Self::Commands => "KESTRIKE_N_RESV",
            Self::ReportDeadline => "KESTRIKE_T_REPORT",
            Self::PreemptDeadline => "KESTRIKE_T_PA",
            Self::Retries => "KESTRIKE_N_RETRY",
            Self::Window => "KESTRIKE_SERVING_WINDOW_US",
            Self::ReportPeriod => "KESTRIKE_REPORT_PERIOD_US",
            Self::ClockError => "KESTRIKE_CLOCK_ERROR_US",
        }
    }

    /// A Report is conclusive for a volume record's pairs under a `KESTRIKE_N_REG` of 8 or more
    /// ([`MAX_REGISTRANTS`](crate::failover::bounds::MAX_REGISTRANTS)); the run admits every count from 1 to 4094.
    pub(super) const fn bound(self) -> &'static str {
        match self {
            Self::Registrants => {
                "a count of 1 to 4094 registrants, whose Extended Report of 64 + 64 * (KESTRIKE_N_REG + 1) bytes fits the driver's largest command of 262144 bytes, and at least 8 for a conclusive Report; the attach also refuses a Report above the largest transfer the device grants"
            }
            Self::Commands => "a count of exactly 2 reservation commands",
            Self::ReportDeadline | Self::PreemptDeadline | Self::ReportPeriod => {
                "1 to 18446744073709551615 microseconds of the boot clock"
            }
            Self::Retries => "a count of 1 to 4294967295",
            Self::Window => {
                "microseconds of the boot clock above max(KESTRIKE_REPORT_PERIOD_US, KESTRIKE_T_REPORT) + KESTRIKE_T_REPORT + KESTRIKE_CLOCK_ERROR_US, up to 18446744073709551615"
            }
            Self::ClockError => "0 to 18446744073709551615 microseconds of the boot clock",
        }
    }
}

/// A reservation buffer holds one Extended Report of at most [`MAX_COMMAND`] bytes.
pub(super) const HUGEPAGE: HugepageSize = HugepageSize::TwoMiB;
const _: () = assert!(MAX_COMMAND as usize <= HUGEPAGE.bytes());

pub(super) type Read<'r> = &'r dyn Fn(&'static str) -> Result<String, OperatorInputError>;

fn environment(name: &'static str) -> Result<String, OperatorInputError> {
    match std::env::var_os(name) {
        Some(value) => Ok(value.to_string_lossy().into_owned()),
        None => Err(OperatorInputError::Missing(name)),
    }
}

pub(super) fn number(read: Read<'_>, input: Input) -> Result<u64, OperatorInputError> {
    crate::bind::canonical_number(read(input.name())?.as_bytes())
        .ok_or(OperatorInputError::Invalid(input))
}

pub(super) fn count(read: Read<'_>, input: Input) -> Result<u32, OperatorInputError> {
    u32::try_from(number(read, input)?).map_err(|_| OperatorInputError::Invalid(input))
}

pub(super) fn operator_reservations(
    read: impl Fn(&'static str) -> Result<String, OperatorInputError>,
) -> Result<ReservationLimits, OperatorInputError> {
    let read: Read<'_> = &read;
    let registrants = count(read, Input::Registrants)?;
    let commands = count(read, Input::Commands)?;
    let report = number(read, Input::ReportDeadline)?;
    let limits = ReservationLimits::new(
        registrants,
        commands,
        report,
        number(read, Input::PreemptDeadline)?,
    )
    .map_err(|error| {
        OperatorInputError::Invalid(match error {
            crate::storage::ReservationLimitsError::Registrants => Input::Registrants,
            crate::storage::ReservationLimitsError::Commands => Input::Commands,
            crate::storage::ReservationLimitsError::Deadline if report == 0 => {
                Input::ReportDeadline
            }
            crate::storage::ReservationLimitsError::Deadline => Input::PreemptDeadline,
        })
    })?;
    if limits.commands() != COMMANDS {
        return Err(OperatorInputError::Invalid(Input::Commands));
    }
    if limits.report_bytes() > MAX_COMMAND {
        return Err(OperatorInputError::Invalid(Input::Registrants));
    }
    Ok(limits)
}

pub(super) const COMMANDS: u32 = 2;

/// The serving bounds, in microseconds of the serving clock. They repeat
/// `KESTRIKE_N_REG` and `KESTRIKE_T_REPORT`, the values attach requires
/// the reservation limits and the serving bounds to share.
fn operator_serving(
    read: impl Fn(&'static str) -> Result<String, OperatorInputError>,
) -> Result<Bounds, OperatorInputError> {
    let read: Read<'_> = &read;
    let registrants = count(read, Input::Registrants)?;
    let retry = count(read, Input::Retries)?;
    Bounds::new(
        registrants,
        retry,
        number(read, Input::Window)?,
        number(read, Input::ReportDeadline)?,
        number(read, Input::ReportPeriod)?,
        number(read, Input::ClockError)?,
    )
    .map_err(|error| match error {
        BoundsError::Overflow
        | BoundsError::WindowTooShort {
            needed_above: u64::MAX,
            ..
        } => OperatorInputError::Sum,
        BoundsError::Zero(Parameter::RegistrantMax) => {
            OperatorInputError::Invalid(Input::Registrants)
        }
        BoundsError::Zero(Parameter::RetryMax) => OperatorInputError::Invalid(Input::Retries),
        BoundsError::Zero(Parameter::Window) | BoundsError::WindowTooShort { .. } => {
            OperatorInputError::Invalid(Input::Window)
        }
        BoundsError::Zero(Parameter::ReportDeadline) => {
            OperatorInputError::Invalid(Input::ReportDeadline)
        }
        BoundsError::Zero(Parameter::ReportPeriod) => {
            OperatorInputError::Invalid(Input::ReportPeriod)
        }
    })
}

pub(super) const SHAPE: AttachShape = AttachShape::expected(AttachShape::UNMAPPED, CHUNK);

pub(super) const CHUNK: u32 = 8192;

pub(super) const SPDK: SpdkConfig = spdk_for(&SHAPE);

pub(super) const fn spdk_for(shape: &AttachShape) -> SpdkConfig {
    SpdkConfig {
        queue_depth: shape.table_depth as u32,
        queue_pairs: 1,
        timeout_io_us: Some(30_000_000),
        timeout_admin_us: 30_000_000,
        slice: None,
    }
}
pub(super) fn recovery(core: u32) -> Result<crate::storage::RecoveryLimits, String> {
    let mut cpus = CpuSet::current().map_err(|error| format!("recovery CPUs: {error}"))?;
    cpus.remove(core as usize);
    if cpus.is_empty() {
        return Err(format!(
            "recovery CPUs: none apart from the owner's CPU {core}"
        ));
    }
    Ok(crate::storage::RecoveryLimits {
        cpus,
        helpers: 2,
        jobs: 8,
        input_bytes: 8 * 4096,
        output_bytes: 8 * 4096 * 24,
        adopt: 8,
        io: crate::storage::HostShare {
            bytes: 64 << 20,
            interval: 1_000_000,
            owners: 1,
        },
    })
}

const TICK: TickConfig = TickConfig {
    submit_burst: 8,
    terminal_burst: 8,
    validate_bytes: 1 << 20,
};
/// The bounded-clock contract the soak's volume records: smeared UTC, readings up to 10 ms wide and a 200 ppm writer rate-error bound.
const CLOCK: ClockContract = ClockContract {
    scale: ClockScale::UtcSmeared,
    max_uncertainty_ns: 10_000_000,
    rate_error_ppb: 200_000,
    provenance: 1,
};
/// The soak's own feed: the stand-in coverage action advances its positions.
const FEED: FeedContract = FeedContract {
    authority: *b"kestrike-soak-v1",
    contract: 1,
};
/// Attempts one bounded-clock reading makes before it re-evaluates its cached snapshot.
pub const CLOCK_READ_ATTEMPTS: u32 = 4;
/// The widest suspend bracket a bounded-clock reading admits.
pub const CLOCK_BRACKET_NS: u64 = 1_000_000;
const METADATA_CAP: usize = 64;
/// With `SMOKE.pressure` leases and `SHAPE.read_ops` live reads on one key, the next read needs one more object right.
pub(super) const OBJECT_RIGHTS: usize = 13;
const _: () = assert!(OBJECT_RIGHTS > SMOKE.pressure + SHAPE.read_ops as usize);

/// Refuses a configuration no run can carry out: a zero run closes before
/// its first step, a zero patience parks the stop at the first quiesce that
/// reports the controller still stopping, a pressure at or past the ledger
/// capacity holds leases the ledger refuses and loops that long over keys
/// it cannot acquire.
///
/// `pressure` leases, `SHAPE.read_ops` live reads, and one open fill occupy `held` ledger entries. `Soak::read` needs one spare entry to pass `room` before calling `Volume::read`.
///
/// # Errors
///
/// The refused field.
pub(super) fn admit(config: &SoakConfig, bound: &BoundConfig) -> Result<(), String> {
    if bound.run.is_zero() {
        return Err("run: zero seconds".to_owned());
    }
    if config.patience.is_zero() {
        return Err("patience: zero seconds".to_owned());
    }
    if config.pressure >= config.capacity {
        return Err(format!(
            "pressure: {} at or past the ledger capacity {}",
            config.pressure, config.capacity
        ));
    }
    let read_ops = SHAPE.read_ops as usize;
    let held = config
        .pressure
        .checked_add(read_ops + 1)
        .ok_or("pressure: past the address space")?;
    if held > OBJECT_RIGHTS {
        return Err(format!(
            "pressure: {} leases and the attach shape's {read_ops} read operations on one key leave none of its {OBJECT_RIGHTS} rights for the read the volume refuses",
            config.pressure
        ));
    }
    if config.capacity <= held {
        return Err(format!(
            "capacity: {} at or below the {held} entries that {} leases, the attach shape's {read_ops} read operations and one fill hold at once",
            config.capacity, config.pressure
        ));
    }
    let reachable = bound
        .slots
        .checked_mul(OBJECT_RIGHTS)
        .ok_or("slots: past the address space")?;
    if config.capacity > reachable {
        return Err(format!(
            "capacity: {} past the {reachable} leases and reads the volume can hold",
            config.capacity
        ));
    }
    Ok(())
}

/// The check that holds a start's DMA policy and FRAME-HELD to the host's posture, which each native start of the
/// soak makes ahead of the storage and the arena it builds and of its environment's start. `observed` reads the
/// host's posture: whether the kernel's IOMMU class
/// lists a guest IOMMU unit, whether VFIO runs in no-IOMMU mode, and, where the two show a host with no IOMMU,
/// the roads on which its kernel may move a huge page. The check calls it once and holds both rules to that one
/// reading.
///
/// FRAME-HELD is asked first ([`frames_held`]). The rule of the address modes behind it
/// ([`DmaObserved::admitted`]) refuses a host that FRAME-HELD refuses as well, so the first call is what gives
/// that refusal its own line, the registration's. Where the rule admits neither address mode for the reading
/// under `policy`, the stages behind the check would refuse it, behind what the start builds: the environment's
/// initialization where a reading that would decide the pin is missing, and the registration, whichever mode the
/// environment chose, for every other. So the start ends at the check. A posture that passes can still be
/// refused behind the check. On a host that shows no IOMMU the environment's initialization makes the ring that
/// pins device memory, ahead of the registration, and a failure of that ring or of a pin it takes ends the start
/// at that stage. At the registration the rule admits one address mode for the posture, and the environment
/// chooses the effective one.
///
/// # Errors
///
/// - The registration's own line for a host that shows no IOMMU and whose kernel may move a huge page,
///   `registration: Frames: ` and what stood, where `policy` allows a host with no IOMMU.
/// - The line of a posture for which the rule admits no address mode under `policy`. It names the policy and the
///   reading's two observations, and leaves the reading's roads out: a reading holds roads at this line only
///   under a policy that forbids its host, since FRAME-HELD refused it above under the other, and closing them
///   would not admit the host under that policy. Behind the line stand the cause and the remedy that the
///   registration's mode refusal gives under the same policy ([`cause_and_remedy`]): the registration's mode
///   step refuses by the same rule.
pub(super) fn posture_admitted(
    observed: impl FnOnce() -> DmaObserved,
    policy: DmaPolicy,
) -> Result<DmaObserved, String> {
    let observed = observed();
    frames_held(observed, policy.allow_no_iommu)?;
    if observed.admitted(policy) {
        return Ok(observed);
    }
    let refused = DmaObserved {
        movable: None,
        ..observed
    };
    Err(format!(
        "DMA policy: {policy:?} admits no address mode for {refused:?}{}",
        cause_and_remedy(policy.allow_no_iommu)
    ))
}

/// How a run ended: the failure it recorded, if any, or the error that
/// stopped it before it ran.
type Outcome = Result<Option<SoakFailure>, String>;

/// `notice` ignores write errors so the run can proceed to close. Its write ends within [`STARTUP_PATIENCE`]; a
/// park writes its own line through [`hold`].
fn notice(line: std::fmt::Arguments<'_>) {
    startup_notice(format_args!("soak: {line}"));
}

pub(super) fn announced(serving: Serving, run: Duration) -> Serving {
    startup_notice(serving.banner(run));
    serving
}

#[cfg(test)]
thread_local! {
    /// When `COMPLAINED` is `Some`, [`complain`] and [`startup_notice`] record their formatted argument in the
    /// calling thread's list before attempting the stderr write.
    pub(super) static COMPLAINED: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

pub fn complain(line: impl std::fmt::Display) {
    told(&line, SMOKE.patience);
}

fn told(line: &dyn std::fmt::Display, patience: Duration) {
    use std::os::fd::AsFd;
    #[cfg(test)]
    COMPLAINED.with_borrow_mut(|lines| {
        lines
            .iter_mut()
            .for_each(|lines| lines.push(line.to_string()))
    });
    let _ = said(std::io::stderr().as_fd(), line, patience);
}

/// `Complaint` tracks a threaded write to standard error and the deadline for waiting on its result.
pub(super) struct Complaint {
    sink: super::output::Threaded,
    until: Instant,
}

impl Complaint {
    /// `begun` queues `line` with a trailing newline and returns without waiting for the write's result. It
    /// returns `None` when the sink or the queueing fails.
    pub(super) fn begun(line: impl std::fmt::Display) -> Option<Self> {
        use std::os::fd::AsFd;
        let mut sink = super::output::sink(std::io::stderr().as_fd(), SMOKE.patience).ok()?;
        let until = sink.begin(format!("{line}\n")).ok()?;
        Some(Self { sink, until })
    }

    /// `ended` waits for the write's result until the deadline.
    pub(super) fn ended(mut self) {
        let _ = self.sink.heard(self.until);
    }
}

const STARTUP_PATIENCE: Duration = Duration::from_secs(1);

pub fn startup_notice(line: impl std::fmt::Display) {
    told(&line, STARTUP_PATIENCE);
}

/// On success or error, `started` attempts to write any nonempty native log to standard error. The write
/// attempt uses [`STARTUP_PATIENCE`] as its timeout.
pub(super) fn started(
    initialize: impl FnOnce(&mut String) -> Result<Environment, EnvError>,
) -> Result<Environment, EnvError> {
    use std::os::fd::AsFd;
    started_within(std::io::stderr().as_fd(), STARTUP_PATIENCE, initialize)
}

pub(super) fn started_within<T, E>(
    stream: std::os::fd::BorrowedFd<'_>,
    patience: Duration,
    initialize: impl FnOnce(&mut String) -> Result<T, E>,
) -> Result<T, E> {
    let mut log = String::new();
    let initialized = initialize(&mut log);
    if !log.is_empty() {
        let lines = log.strip_suffix('\n').unwrap_or(&log);
        let _ = said(stream, &lines, patience);
    }
    initialized
}

/// Writes `line` and its newline to `stream` as [`complain`] writes a line to standard error, within `patience`.
/// The hardware cases reach the soak's bounded line writer through this entry.
///
/// # Errors
///
/// The write's own error; one of kind `TimedOut` where the write did not end within `patience`; and the error
/// of a duplicate, of a writer thread or of a signal mask that could not be made. Behind any of them the line
/// is not known to stand whole on the stream, and a line that timed out can still arrive.
#[cfg(test)]
pub(crate) fn complain_within(
    stream: std::os::fd::BorrowedFd<'_>,
    line: impl std::fmt::Display,
    patience: Duration,
) -> std::io::Result<()> {
    said(stream, &line, patience)
}

const STAT_BYTES: u64 = 4096;

/// The calling thread's CPU, field 39 of `/proc/thread-self/stat`. The read takes one byte beyond [`STAT_BYTES`] to
/// tell an exact fit from an oversized file, and `current_cpu` returns `None` for an oversized file.
pub(crate) fn current_cpu() -> Option<u32> {
    cpu_in(Host::regular("/proc/thread-self/stat".as_ref()).ok()?)
}

pub(crate) fn core_below(limit: u32) -> Result<u32, String> {
    let running = current_cpu().ok_or("the current CPU")?;
    if running < limit {
        return Ok(running);
    }
    let allowed = CpuSet::current().map_err(|error| format!("environment core: {error}"))?;
    cpu_below(&allowed, limit).ok_or_else(|| {
        format!(
            "environment core: this thread runs on CPU {running} and may use no CPU below {limit}, the native \
             environment's limit on a core's number; allow the run a CPU below {limit} and one CPU more, and run \
             again"
        )
    })
}

pub(super) fn cpu_in(stat: impl std::io::Read) -> Option<u32> {
    let bytes = Host::bytes_within(stat, STAT_BYTES).ok()??;
    let close = bytes.iter().rposition(|&byte| byte == b')')?;
    let after_name = std::str::from_utf8(&bytes[close + 1..]).ok()?;
    after_name.split_whitespace().nth(36)?.parse().ok()
}

/// `cpu_below` prefers the calling thread's CPU when `allowed` contains it and it is below `limit`; otherwise it
/// returns the first CPU below `limit` in `allowed.cpus()` order, or `None`.
pub(crate) fn cpu_below(allowed: &CpuSet, limit: u32) -> Option<u32> {
    let below = |&cpu: &u32| cpu < limit && allowed.contains(cpu as usize);
    let mut named = allowed.cpus().filter_map(|cpu| u32::try_from(cpu).ok());
    current_cpu().filter(below).or_else(|| named.find(below))
}

pub(super) fn inspection_arena<P: Platform>(
    platform: P,
    reservations: ReservationLimits,
    files: Option<&HeldStart>,
) -> Result<BufferArena<P>, String> {
    pooled(platform, &[reservation_pool(reservations)], files)
}

const READ_RESPONSES: u32 = 16;
const _: () = assert!(
    READ_RESPONSES > SHAPE.read_ops,
    "a read takes its response buffer ahead of its operation record, so the read past every read operation needs a buffer of its own"
);

pub(super) fn arena_with<P: Platform>(
    platform: P,
    reservations: Option<ReservationLimits>,
    maintenance: PoolSpec,
    shape: &AttachShape,
    files: Option<&HeldStart>,
) -> Result<BufferArena<P>, String> {
    let mut pools = vec![
        PoolSpec {
            kind: PoolKind::ReadResponse,
            count: READ_RESPONSES,
            buffer_len: shape.buffer_bytes,
        },
        PoolSpec {
            kind: PoolKind::ReceiveWrite,
            count: 8,
            buffer_len: shape.buffer_bytes,
        },
        maintenance,
    ];
    pools.extend(reservations.map(reservation_pool));
    pooled(platform, &pools, files)
}

fn reservation_pool(reservations: ReservationLimits) -> PoolSpec {
    PoolSpec {
        kind: PoolKind::Reservation,
        count: reservations.commands(),
        buffer_len: reservations.report_bytes().max(4096).next_power_of_two(),
    }
}

fn pooled<P: Platform>(
    platform: P,
    pools: &[PoolSpec],
    files: Option<&HeldStart>,
) -> Result<BufferArena<P>, String> {
    let nodes = NodeMask::from_nodes(&[0]).ok_or("node 0")?;
    let validated = BufferConfig {
        hugepage: HUGEPAGE,
        nodes,
        pools,
    }
    .validate()
    .map_err(|error| format!("arena config: {error:?}"))?;
    let budget = &mut EngineBudget::new(usize::MAX);
    let made = match files {
        None => BufferArena::initialize(&validated, platform, budget),
        Some(files) => {
            files
                .retire(ARENA)
                .map_err(|error| format!("arena: the file of the first attach: {error}"))?;
            files.directory_of(HUGEPAGE.bytes() as u64)?;
            BufferArena::initialize_held(&validated, files, platform, budget)
        }
    };
    made.map_err(|failure| {
        let refused = format!("arena: {}", failure.refusal(&validated));
        match files.filter(|_| short(&failure.error)) {
            Some(files) => format!("{refused}; {}", stands(files, &validated)),
            None => refused,
        }
    })
}

fn short(error: &InitError) -> bool {
    use InitPhase::{Map, Populate};
    let InitError::Os { phase, code, .. } = error else {
        return false;
    };
    matches!(
        (phase, code.0),
        (Map, libc::ENOMEM) | (Populate, libc::EFAULT)
    )
}

fn stands(files: &HeldStart, arena: &ValidatedBufferConfig) -> String {
    let page = arena.hugepage().bytes();
    let wanted = arena.backing_len() / page;
    let free = NodePages::read(&Host::system());
    files.short_pool(wanted as u64, page as u64, free.total(), &free.each())
}

/// `recovery` is the result of [`recovery`], whose CPU set is the calling thread's affinity mask at that call
/// less the owner's core.
pub(super) fn storage(
    config: &SoakConfig,
    bound: &BoundConfig,
    recovery: crate::storage::RecoveryLimits,
    shape: &AttachShape,
) -> Result<Storage<LinuxPlatform>, String> {
    admit(config, bound)?;
    let validated = storage_config(config, bound, recovery, shape)?;
    storage_indexed(&validated, bound, LinuxPlatform)
}

pub(super) fn storage_config(
    config: &SoakConfig,
    bound: &BoundConfig,
    recovery: crate::storage::RecoveryLimits,
    shape: &AttachShape,
) -> Result<ValidatedConfig, String> {
    let units = ((bound.raw_bytes / IO_UNIT) as u64)
        .checked_sub(bound.metadata_units)
        .ok_or("metadata units: past the volume")?;
    let record_bytes = config
        .body_cap
        .checked_add(METADATA_CAP)
        .ok_or("body cap: past the address space")?;
    let record_units = (record_bytes / IO_UNIT) as u64 + 2;
    let nodes = NodeMask::from_nodes(&[0]).ok_or("node 0")?;
    let volume = VolumeConfig {
        raw_bytes: bound.raw_bytes,
        metadata_units: bound.metadata_units,
        slot_count: bound.slots,
        alloc_search_words: crate::storage::work_bound(units, bound.slots, record_units),
        read_ops: shape.read_ops,
        read_commands: shape.read_commands,
        read_ahead: shape.read_ahead,
        metadata_commands: shape.metadata_commands,
        write_join: shape.write_join,
        pages_out: 0,
        payload_parts: 1,
        best_fit: false,
        hold_full: false,
        metadata_retries: 4,
        clock: CLOCK,
        feed: FEED,
        block_roots: 0,
        kept_tails: 0,
        kept_bytes: KeptBytes::NONE,
        shared_tails: false,
        tails_short: None,
        short_removals: false,
        reserve_units: 1,
        record: RecordConfig { chunk_len: CHUNK },
        nodes,
        recovery,
        maintenance: None,
    };
    let mut storage_config = StorageConfig {
        page_size: 4096,
        engine_budget: 1 << 24,
        body_cap: config.body_cap,
        metadata_cap: Some(METADATA_CAP),
        lease_limit: config
            .capacity
            .checked_mul(2)
            .ok_or("capacity: past half the address space")?,
        object_rights: OBJECT_RIGHTS,
        reader_limit: 2,
        volume,
    };
    let validate = |config: &StorageConfig| {
        config
            .validate()
            .map_err(|error| format!("storage config: {error:?}"))
    };
    let unwatched = validate(&storage_config)?;
    let largest = unwatched.largest_geometry().total_units();
    let marks = VolumeWatermarks {
        low_units: unwatched.placeable_ceiling(),
        min_free_slots: 1,
        retired_units: 2 * largest + 1,
        apart_units: 2 * largest + 1,
        read_units: largest,
        spare_rights: 0,
    };
    storage_config.volume.maintenance = Some(marks);
    let marks = VolumeWatermarks {
        low_units: validate(&storage_config)?
            .structural_floor(1)
            .map_err(|error| format!("storage config: {error:?}"))?,
        ..marks
    };
    storage_config.volume.maintenance = Some(marks);
    validate(&storage_config)
}

pub(super) fn storage_indexed<P: Platform>(
    validated: &ValidatedConfig,
    bound: &BoundConfig,
    platform: P,
) -> Result<Storage<P>, String> {
    let fills = [4];
    let limits = [bound.slots];
    let index = IndexConfig {
        shards: ShardLimits::Explicit(&limits),
        load: Ratio {
            numerator: 1,
            denominator: 2,
        },
        overflow: Ratio {
            numerator: 1,
            denominator: 1,
        },
        depth: 1,
        batch_max: 4,
        fills: &fills,
    }
    .validate(validated)
    .map_err(|error| format!("index config: {error:?}"))?;
    Storage::initialize_indexed(
        validated,
        index,
        &PlacementConfig { control_home: 0 },
        platform,
    )
    .map_err(|failure| match failure.cleanup {
        Cleanup::Complete => format!("storage: {:?}", failure.error),
        Cleanup::Incomplete(retained) => format!(
            "storage: {:?}; storage rollback retained {:?}",
            failure.error,
            retained.iter().collect::<Vec<_>>()
        ),
    })
}

/// The operator supplies KESTRIKE_N_RESV as 2. The Extended Report for KESTRIKE_N_REG registrants must fit the driver's largest command, 256 KiB (`MAX_COMMAND`).
/// KESTRIKE_T_REPORT and KESTRIKE_T_PA are positive, in the owner's clock unit.
/// KESTRIKE_N_RETRY must be positive. The run validates every reservation and serving input, including KESTRIKE_SERVING_WINDOW_US, KESTRIKE_REPORT_PERIOD_US and KESTRIKE_CLOCK_ERROR_US, before it takes the owner lock.
///
/// `receipt` opens the receipt once this run holds the owner lock and its
/// state directory passed the state-directory rule, given the locked state
/// directory, so a run the lock refuses touches no file the running soak
/// writes. The mappings check requires the driver to attach the recorded
/// kind.
///
/// Each attach opens an instance metadata session after the arena registration
/// and before the attach, so an unreachable metadata service refuses the run
/// ahead of the attach's own local checks.
///
/// The run holds its DMA policy, `bound.allow_no_iommu`, to the host's posture behind its configuration's
/// admission and ahead of its storage. Where the registration's rule
/// ([`DmaMode::select`](crate::native::DmaMode::select)) admits neither address mode for what the host shows
/// under the policy, the run returns an error that names the policy and the reading's two observations, without
/// the roads, and gives the cause and the remedy in the words of the registration's mode refusal. The same check
/// holds FRAME-HELD to that reading: under a policy that allows a host with no IOMMU, a host that shows none, no
/// guest IOMMU unit with VFIO in no-IOMMU mode, and whose kernel may move a huge page gets the registration's own
/// line for it, which starts `registration: Frames: ` and names the roads and their acts. A run that ends at the
/// check has built no storage and no arena, and the environment
/// is not initialized with the volume's address.
///
/// A storage initialization failure reports any mapping its rollback
/// retained. Once the storage initialized, an arena-creation or
/// environment-initialization failure finalizes it through `early_exit`,
/// releasing an acquired arena first; the retained mapping of an arena
/// rollback is part of the initiating error, ahead of the storage's cleanup
/// report. Once the controller attached, `drive` drains the storage once its
/// stop succeeded. A registration that refuses behind the check of the DMA
/// policy (as at its mode step, for the address mode the environment chose,
/// or at its capacity step), an instance-metadata refusal, an attach
/// refusal that left no controller attached, and a stop that failed at
/// the device-stopped record, at the start of its teardown watchdog, or
/// at an unregistration or detach refused inside that watchdog's
/// deadline, return their error directly and drop the storage
/// unfinalized, so the storage's mappings stay mapped until the process
/// exits. An end of the run that parks a thread returns nothing; the
/// three that follow are examples of such ends, and not all of them. An
/// attach refusal that left its controller attached parks the owner
/// thread behind a notice that holds
/// the refusal, and the process keeps the controller's custody. A stop
/// whose controller disable stayed unproven past the patience, or gave no
/// stop proof, parks the owner thread as well. A teardown that outlasts
/// its watchdog's deadline parks the watchdog's thread behind its notice,
/// and the owner thread waits on it.
///
/// The run first blocks `SIGXFSZ` on the calling thread and leaves it blocked, so a write past the file size limit
/// on that thread fails with `EFBIG`. A thread the run starts afterwards inherits the block while the process's
/// default thread attributes carry no signal mask. A run whose mask call fails returns an error before it reads
/// its inputs or takes its owner lock.
///
/// The run holds its device claim ahead of its storage, its arena and its environment, and each attach connects under a share of that claim. On a reach that is not shared the claim is taken ahead of the store's open; on a shared reach, whose open takes none, behind the store (`claimed`).
///
/// Before `storage.register()`, `shape_admitted` checks the attach with `AttachShape::admit_granted`.
/// The first attach shape uses a table depth of 24 and 131,072-byte buffers for `nvme`, or a table depth of 16 and 262,144-byte buffers for `ebs` and `hdd`.
/// `arena_with` maps 2 MiB hugepages on NUMA node 0.
///
/// ```compile_fail,E0308
/// use kestrike::soak::{SMOKE, SMOKE_BOUND, soak_bound};
/// let mappings = std::path::Path::new("state/mappings");
/// let _ = soak_bound(mappings, SMOKE, SMOKE_BOUND, |_| Ok(Vec::<u8>::new()));
/// ```
pub fn soak_bound(
    mappings: &Path,
    config: SoakConfig,
    bound: BoundConfig,
    receipt: impl FnOnce(&Locked<'_>) -> Result<Receipt, String>,
) -> Result<Option<(SoakFailure, Reach, Option<Left>)>, String> {
    if !file_size_signal_blocked() {
        return Err(
            "SIGXFSZ: the soak run could not block the signal on its owner thread".to_owned(),
        );
    }
    let reservations = super::policy::reservation_inputs(environment)
        .map_err(|error| format!("reservation inputs: {error}"))?;
    let serving =
        operator_serving(environment).map_err(|error| format!("serving inputs: {error}"))?;
    let mut lock = owner_lock(mappings).map_err(|line| unordered(None, line))?;
    let observed = || DmaObserved::read(&NativeDma);
    unmarked(&Host::system(), &lock, bound.allow_no_iommu, observed)?;
    let (receipt, host, prepared) = receipted(&Host::system(), &mut lock, receipt)?;
    let reach = prepared.1;
    let receipt = Begun {
        receipt,
        begun: false,
        left: None,
    };
    let inputs = (reservations, serving);
    guarded(receipt, reach, config.patience, |guard, receipt| {
        bound_run(
            &lock,
            config,
            (&bound, || DmaObserved::read(&NativeDma)),
            (prepared, &host),
            inputs,
            receipt,
            guard,
        )
    })
    .map(|failed| failed.map(|(failure, left)| (failure, reach, left)))
}

/// `guarded` keeps any SIGTERM guard installed by `run` active until `concluded` returns. Beside a failure stands what
/// `run` left. An error orders no further run on a shared `reach`, in the receipt as on standard error.
pub(super) fn guarded<W: Concluding>(
    mut receipt: Begun<W>,
    reach: Reach,
    patience: Duration,
    run: impl FnOnce(&mut Option<Serving>, &mut Begun<W>) -> Outcome,
) -> Result<Option<(SoakFailure, Option<Left>)>, String> {
    let mut serving = None;
    let outcome = run(&mut serving, &mut receipt).map_err(|line| unordered(Some(reach), line));
    let left = receipt.left;
    let outcome = concluded(receipt, outcome, patience);
    drop(serving);
    outcome.map(|failure| failure.map(|failure| (failure, left)))
}

pub(super) fn bound_run<W: Leaving>(
    lock: &OwnerLock,
    config: SoakConfig,
    (bound, observed): (&BoundConfig, impl FnOnce() -> DmaObserved),
    ((nvme, reach, prepared, claim), host): (StorePrepared, &RecordedHost),
    (reservations, serving): (Option<ReservationLimits>, Bounds),
    receipt: W,
    guard: &mut Option<Serving>,
) -> Outcome {
    parks_behind(&Ok(None), false, PARK_ACT);
    // A host clock reading before UNIX_EPOCH yields None for wall_clock.
    let wall_clock = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|since| since.as_secs());
    let claim = claimed(&Host::system(), &nvme, host.mark, claim)?;
    let limits = reserved(reach, reservations);
    let mut client = None;
    let line = {
        let nvme = &nvme;
        move |session, shape: &AttachShape| {
            let host = (host, wall_clock);
            run_line(&config, bound, host, nvme, reach, session, shape)
        }
    };
    let allowed = [pci_address(&nvme.bdf).ok_or("the volume's PCI address")?];
    let core = core_below(spdk_sys::RTE_MAX_LCORE)?;
    admit(&config, bound)?;
    // The policy and FRAME-HELD are held to the posture ahead of the storage, the arena and the environment: a run
    // that ends here has built no storage and no arena, and the environment is not initialized with the volume's
    // address.
    let policy = DmaPolicy {
        allow_no_iommu: bound.allow_no_iommu,
    };
    let observed = posture_admitted(observed, policy)?;
    // `Environment::initialize` pins this thread to `core`. `recovery` reads the affinity mask before
    // initialization so every storage build uses the original CPU set.
    let recovery = recovery(core)?;
    let files = held_files(lock, observed)?;
    if files.is_some() {
        *guard = Some(Serving::installed());
    }
    under_mark(lock, &host.boot, files, |files| {
        // The storage and the arena come before the native environment, so a
        // configuration they refuse leaves the environment uninitialized.
        let mut steps = Shipped::<crate::storage::device::Spdk> {
            host: Host::system(),
            lock,
            metadata: Box::new(|| {
                crate::bind::Imds::connect(60)
                    .map(|session| Box::new(session) as Box<dyn crate::bind::Metadata>)
                    .map_err(|error| unconnected(&error))
            }),
            nvme: &nvme,
            limits,
            claim,
            policy,
            built: (&config, bound, recovery),
            files,
            native: std::marker::PhantomData,
        };
        let (first_shape, mut storage, arena) = first_build(&mut steps)?;
        let mut reservation = Environment::reserve();
        let initialized = started(|log| {
            let config = EnvConfig {
                core,
                hugepage_dir: Path::new(POOL),
                allowed: &allowed,
            };
            Environment::initialize_reserved(&config, files, &mut reservation, Some(log))
        });
        let env = match initialized {
            Ok(env) => env,
            Err(error) => {
                return Err(early_exit(
                    format!("environment: {error:?}"),
                    &mut storage,
                    Some(arena),
                ));
            }
        };
        // SIGTERM asks the run to close while the arena is registered or the
        // controller attached; the default disposition would end the process
        // with both live, and in no-IOMMU mode that proves nothing about DMA.
        let standing = guard.take().unwrap_or_else(Serving::installed);
        *guard = Some(announced(standing, bound.run));
        let (outcome, watchdog, arena) = attach_and_bump(
            &env,
            (first_shape, storage, arena),
            &mut steps,
            config,
            (serving, prepared, &mut client, line),
            bound,
            receipt,
        )?;
        let finished = torn_down(watchdog, |watchdog| env.finish(watchdog), || release(arena));
        closed(outcome, finished)
    })
}

pub(super) fn closed(outcome: Outcome, finished: Result<(), String>) -> Outcome {
    match outcome {
        Err(error) => Err(behind(error, finished)),
        ran => conclude(ran, finished),
    }
}

/// FRAME-HELD ahead of the storage and the arena a start builds and of the environment's start, which is given
/// the volume's address.
/// Each native start of the soak asks it through [`posture_admitted`], of that check's one reading of the
/// posture. The reading holds roads only for a host that shows no IOMMU: no guest IOMMU unit, with VFIO in
/// no-IOMMU mode. Such a host that `allow_no_iommu` does not admit passes here and is refused by the rule of the
/// address modes behind this call in that function.
///
/// # Errors
///
/// The line of the registration's own refusal of a host that shows no IOMMU and whose kernel may move a huge
/// page.
pub(super) fn frames_held(observed: DmaObserved, allow_no_iommu: bool) -> Result<(), String> {
    match observed.movable {
        Some(roads) if allow_no_iommu => Err(format!("registration: Frames: {roads}")),
        _ => Ok(()),
    }
}

pub(super) struct Begun<W> {
    pub(super) receipt: W,
    pub(super) begun: bool,
    pub(super) left: Option<Left>,
}

/// The receipt of a run, which takes what the run left for the lines of its own failure.
pub(super) trait Leaving: Write {
    fn left(&mut self, _left: Left) {}
}

impl<W: Write> Leaving for &mut Begun<W> {
    fn left(&mut self, left: Left) {
        self.left = Some(left);
    }
}

impl<W: Write> Write for Begun<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.begun = true;
        self.receipt.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.receipt.flush()
    }
}

pub(super) fn concluded<W: Concluding>(
    mut receipt: Begun<W>,
    outcome: Outcome,
    patience: Duration,
) -> Outcome {
    if !receipt.begun {
        return outcome;
    }
    let line = concluded_line(&outcome, receipt.left.and_then(Left::pair));
    match (receipt.receipt.conclude(&line, patience), outcome) {
        (Err(error), Ok(None)) => {
            complain(CLEAN_AHEAD);
            let error = ReceiptError::of(&error);
            Ok(Some(SoakFailure::Receipt {
                error,
                withdrawn: None,
            }))
        }
        (Err(error), outcome) => {
            if !matches!(outcome, Ok(Some(SoakFailure::Receipt { .. }))) {
                complain(unconfirmed_line(&error));
            }
            outcome
        }
        (Ok(()), outcome) => outcome,
    }
}

const CLEAN_AHEAD: &str = "kestrike-soak: the receipt's last line failed behind a run that recorded no failure: a run on a shared reach had removed its registration by then";

/// [`soak_status`] prints its own line for a [`SoakFailure::Receipt`].
fn unconfirmed_line(error: &std::io::Error) -> String {
    format!(
        "kestrike-soak: this run's receipt is not confirmed as its whole receipt: {error}. The lines this run wrote stand in the file of the receipt's name with .partial behind it where this run made that file, and the receipt's name then holds what stood before the run. A receipt that took its lines in place, or whose rename had begun, holds them itself"
    )
}

pub(super) trait Concluding: Write {
    fn conclude(&mut self, line: &str, patience: Duration) -> std::io::Result<()>;
}

pub(super) trait Attaching<'l, P: Platform, N: Native> {
    fn register<'a>(
        &mut self,
        env: &'a Environment,
        arena: &'a BufferArena<P>,
    ) -> Result<ArenaRegistration<'a>, String>;

    fn attach(
        &mut self,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
    ) -> Result<SpdkDisk<'l, N>, String>;

    fn build(&mut self, shape: &AttachShape) -> Result<(Storage<P>, BufferArena<P>), String>;

    /// The caller must use this shape to build the storage and arena for [`attach_and_drive`].
    fn first_shape(&self) -> AttachShape;
}

pub(super) fn registered<'a, P: Platform>(
    env: &'a Environment,
    arena: &'a BufferArena<P>,
    policy: DmaPolicy,
    files: Option<&HeldStart>,
) -> Result<ArenaRegistration<'a>, String> {
    files.map_or(Ok(()), library_held)?;
    ArenaRegistration::register(env, arena, policy)
        .map_err(|error| registration_refusal(&error, policy.allow_no_iommu))
}

pub(super) fn first_build<'l, P: Platform, N: Native>(
    steps: &mut impl Attaching<'l, P, N>,
) -> Result<(AttachShape, Storage<P>, BufferArena<P>), String> {
    let shape = steps.first_shape();
    let (storage, arena) = steps.build(&shape)?;
    Ok((shape, storage, arena))
}

/// Each call opens an instance metadata session. [`Shipped`] opens one per attach because a stop, drain, and
/// rebuild separate the two attaches.
pub(super) type Sessions<'r> =
    Box<dyn FnMut() -> Result<Box<dyn crate::bind::Metadata>, String> + 'r>;

pub(super) struct Shipped<'l, 'r, N> {
    pub(super) host: Host,
    pub(super) lock: &'l OwnerLock,
    pub(super) metadata: Sessions<'r>,
    pub(super) nvme: &'r NvmeBinding,
    pub(super) limits: Option<ReservationLimits>,
    /// Each attach uses a share of `claim`, so `claim` keeps the device locked between attaches.
    pub(super) claim: DeviceClaim,
    pub(super) policy: DmaPolicy,
    /// The inputs of [`storage`] that every build shares.
    pub(super) built: (
        &'r SoakConfig,
        &'r BoundConfig,
        crate::storage::RecoveryLimits,
    ),
    pub(super) files: Option<&'r HeldStart>,
    pub(super) native: std::marker::PhantomData<N>,
}

impl<'l, N: Native> Attaching<'l, LinuxPlatform, N> for Shipped<'l, '_, N> {
    fn register<'a>(
        &mut self,
        env: &'a Environment,
        arena: &'a BufferArena<LinuxPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        registered(env, arena, self.policy, self.files)
    }

    fn attach(
        &mut self,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
    ) -> Result<SpdkDisk<'l, N>, String> {
        let metadata = (self.metadata)()?;
        let claim = (self.claim.share()).map_err(|error| format!("attach: {error}"))?;
        // A refusal after the connect detaches the controller; one whose
        // detach SPDK refused leaves it attached with the arena registered
        // and no handle to stop it, so the process keeps custody.
        asked(metadata.as_ref(), |metadata| {
            connect::attach_or_hold(registration, |registration| {
                SpdkDisk::attach_mapped(
                    &self.host,
                    self.lock,
                    metadata,
                    registration,
                    config,
                    (self.limits, self.nvme, Some(claim)),
                )
            })
        })
    }

    fn build(
        &mut self,
        shape: &AttachShape,
    ) -> Result<(Storage<LinuxPlatform>, BufferArena<LinuxPlatform>), String> {
        let (config, bound, recovery) = self.built;
        let mut storage = storage(config, bound, recovery, shape)?;
        match arena_with(
            LinuxPlatform,
            self.limits,
            shape.maintenance_pool(self.nvme.kind),
            shape,
            self.files,
        ) {
            Ok(arena) => Ok((storage, arena)),
            Err(error) => Err(early_exit(error, &mut storage, None)),
        }
    }

    fn first_shape(&self) -> AttachShape {
        AttachShape::expected(self.nvme.kind, CHUNK)
    }
}

/// `attach_and_bump` takes an unbumped [`Prepared`]. [`attach_and_drive`] increments the run's attempt count after the final attach and ready steps succeed.
/// If the run unwinds inside it, [`connect::or_hold`] parks the thread: the controller may stand attached and enabled.
pub(super) fn attach_and_bump<'l, 'c, P: Platform, N: Native, W: Leaving>(
    env: &Environment,
    first: (AttachShape, Storage<P>, BufferArena<P>),
    steps: &mut impl Attaching<'l, P, N>,
    config: SoakConfig,
    (serving, prepared, client, line): (
        Bounds,
        Prepared,
        &'c mut Option<SoakClient>,
        impl FnOnce(u64, &AttachShape) -> String,
    ),
    bound: &BoundConfig,
    receipt: W,
) -> Result<(Outcome, Watchdog, BufferArena<P>), String> {
    let begin =
        move |shape: &AttachShape| activated(prepared, client, |session| line(session, shape));
    connect::or_hold("run", || {
        attach_and_drive(env, first, steps, config, (serving, begin), bound, receipt)
    })
}

pub(super) fn attach_and_drive<'l, 'c, P: Platform, N: Native, W: Leaving>(
    env: &Environment,
    (first_shape, mut storage, arena): (AttachShape, Storage<P>, BufferArena<P>),
    steps: &mut impl Attaching<'l, P, N>,
    config: SoakConfig,
    under: (
        Bounds,
        impl FnOnce(&AttachShape) -> Result<Activated<'c>, String>,
    ),
    bound: &BoundConfig,
    receipt: W,
) -> Result<(Outcome, Watchdog, BufferArena<P>), String> {
    let mut registration = steps.register(env, &arena)?;
    parks_behind(&Ok(None), false, park_act(&arena));
    unasked()?;
    let disk = steps.attach(&mut registration, spdk_for(&first_shape))?;
    let selected = match AttachShape::granted(&disk, CHUNK) {
        Ok(selected) if selected != first_shape => selected,
        _ => {
            let first = (first_shape, Ok(()));
            let (outcome, watchdog) = drive_under(
                &mut storage,
                &arena,
                registration,
                disk,
                first,
                config,
                under,
                bound,
                receipt,
            )?;
            return Ok((outcome, watchdog, arena));
        }
    };
    let first = named(&disk);
    let watchdog = stop(disk, registration, config.patience)?;
    let _ = watchdog.disarm();
    drop(watchdog);
    let cleaned: Vec<String> = [release(arena), drain(&mut storage)]
        .into_iter()
        .filter_map(Result::err)
        .collect();
    if !cleaned.is_empty() {
        return Err(cleaned.join("; "));
    }
    drop(storage);
    let (mut storage, arena) = steps.build(&selected)?;
    let mut registration = steps.register(env, &arena)?;
    unasked()?;
    let disk = steps.attach(&mut registration, spdk_for(&selected))?;
    let second = named(&disk);
    let same = match (&first, &second) {
        (Some(first), Some(second)) if first == second => Ok(()),
        _ => Err(format!(
            "identity: the second attach named {second:?} where the first named {first:?}"
        )),
    };
    let (outcome, watchdog) = drive_under(
        &mut storage,
        &arena,
        registration,
        disk,
        (selected, same),
        config,
        under,
        bound,
        receipt,
    )?;
    Ok((outcome, watchdog, arena))
}

/// `unasked` refuses an attach while a close request stands, and its error names the signal that asked.
fn unasked() -> Result<(), String> {
    match Serving::requested() {
        true => Err(format!(
            "{}: the soak run stopped ahead of an attach",
            Serving::asked()
        )),
        false => Ok(()),
    }
}

fn named<N: Native>(disk: &SpdkDisk<'_, N>) -> Option<(String, u32)> {
    (disk.attach_facts()).map(|facts| (facts.identity.serial.clone(), facts.identity.nsid))
}

const METADATA_OPTIONS: &str = "the soak needs the instance metadata service on (HttpEndpoint enabled), its session tokens (IMDSv2) and a response hop limit that reaches this process (HttpPutResponseHopLimit)";

const OTHER_FUNCTION: &str = "the function at the recorded address shows another mark than the record states, or none; keep the record as it is, release nothing by address, and compare the attachment with the record by kestrike-inspect bind-record";

fn unconnected(error: &std::io::Error) -> String {
    format!("instance metadata: {error}; {METADATA_OPTIONS}")
}

pub(super) struct Asked<'m> {
    metadata: &'m dyn crate::bind::Metadata,
    failed: std::sync::OnceLock<Unanswered>,
}

pub(super) struct Unanswered {
    path: String,
    status: Option<u16>,
    unusable: bool,
    text: String,
}

impl<'m> Asked<'m> {
    pub(super) fn over(metadata: &'m dyn crate::bind::Metadata) -> Self {
        Self {
            metadata,
            failed: std::sync::OnceLock::new(),
        }
    }

    pub(super) fn failed(self) -> Option<Unanswered> {
        self.failed.into_inner()
    }
}

impl crate::bind::Metadata for Asked<'_> {
    fn get(&self, path: &str) -> std::io::Result<String> {
        let got = self.metadata.get(path);
        if let Err(error) = &got {
            use std::io::ErrorKind::{FileTooLarge, InvalidData};
            self.failed.get_or_init(|| Unanswered {
                path: path.to_owned(),
                status: crate::bind::Answered::of(error),
                unusable: matches!(error.kind(), InvalidData | FileTooLarge),
                text: error.to_string(),
            });
        }
        got
    }

    fn cover(&self, until: Instant) -> std::io::Result<()> {
        self.metadata.cover(until)
    }
}

/// `asked` runs `attach` over an [`Asked`] of `metadata`. When `attach` refuses, [`attach_refusal`] formats the
/// refusal with the first metadata read that failed under `attach`.
pub(super) fn asked<T>(
    metadata: &dyn crate::bind::Metadata,
    attach: impl FnOnce(&Asked<'_>) -> Result<T, crate::storage::SpdkAttachError>,
) -> Result<T, String> {
    let metadata = Asked::over(metadata);
    attach(&metadata).map_err(|error| attach_refusal(&error, metadata.failed()))
}

pub(super) fn attach_refusal(
    error: &crate::storage::SpdkAttachError,
    failed: Option<Unanswered>,
) -> String {
    use crate::failover::admission::AdmissionError;
    use crate::storage::{IdentityPart, SpdkAttachError};
    let line = format!("attach: {error}");
    let admission = match *error {
        SpdkAttachError::Authority(admission) => admission,
        SpdkAttachError::Identity(IdentityPart::Instance) => {
            return format!("{line}\nkestrike-soak: attach: {OTHER_FUNCTION}");
        }
        _ => return line,
    };
    let cause = match (admission, failed) {
        (AdmissionError::Instance | AdmissionError::Az, Some(failed)) => match failed.status {
            Some(401) => format!(
                "the instance metadata service refused this run's session token for {} ({}), as it does for an expired session; run again, and {METADATA_OPTIONS}",
                failed.path, failed.text
            ),
            Some(_) => format!(
                "the instance metadata service answered the read of {} with an error ({}); {METADATA_OPTIONS}",
                failed.path, failed.text
            ),
            None if failed.unusable => format!(
                "the instance metadata service's answer for {} is one the soak cannot read ({}); {METADATA_OPTIONS}",
                failed.path, failed.text
            ),
            None => format!(
                "no answer from the instance metadata service for {} ({}); {METADATA_OPTIONS}",
                failed.path, failed.text
            ),
        },
        (admission, _) => crate::bind::state_file_cause(admission),
    };
    format!("{line}\nkestrike-soak: attach: {cause}")
}

/// Maps a [`soak_bound`] outcome to an exit status and optional diagnostic: 0 for a pass, 1 for a failure, and 2
/// for an error. On a shared reach an act that is a further run stands behind the runbook's steps on one line, so no
/// first part of that line gives the act alone. That holds behind a clean release too: the volume is free by then, and
/// another host can have begun to serve it. A refused store that is not known to hold the refusal's mark has one act,
/// whatever its failure's own act is.
pub fn soak_status(
    outcome: Result<Option<(SoakFailure, Reach, Option<Left>)>, String>,
    receipt: &Path,
) -> (u8, Option<String>) {
    match outcome {
        Ok(None) => (0, None),
        Ok(Some((failure, reach, left))) => {
            let steps = match reach == Reach::Shared && failure.reruns() {
                true => format!("{STEPS}. A further run starts only where they allow it: "),
                false => String::new(),
            };
            let act = match left {
                Some(Left::Unmarked) => UNMARKED.to_owned(),
                _ => steps + failure.remedy(reach),
            };
            let pair = left.and_then(Left::pair);
            let lines = pair.map_or_else(String::new, |own| left_line(own) + "\n")
                + &failure_lines(&failure, &act);
            let receipt = whole(receipt.as_os_str());
            let diagnostic = match failure {
                SoakFailure::Receipt { error, .. } if error.exists() => format!(
                    "{lines}\nkestrike-soak: the receipt \"{receipt}\" holds no line of this run, and neither does the file of its name with .partial behind it: that entry appeared behind this run's open, is another writer's and keeps what it holds"
                ),
                SoakFailure::Receipt { .. } => format!(
                    "{lines}\nkestrike-soak: the receipt \"{receipt}\" is not confirmed as this run's whole receipt. The lines this run wrote stand in the file of its name with .partial behind it where that file stands. A receipt that took its lines in place, or whose rename had begun, holds them itself"
                ),
                _ => lines,
            };
            (1, Some(diagnostic))
        }
        Err(error) => (2, Some(format!("kestrike-soak: {error}"))),
    }
}

fn failure_lines(failure: &SoakFailure, act: &str) -> String {
    format!(
        "kestrike-soak: {failure:?}\nkestrike-soak: cause: {failure}\nkestrike-soak: remedy: {act}"
    )
}

pub(super) fn replaced_line(replaced: &SoakFailure) -> String {
    format!(
        "kestrike-soak: replaced: {replaced:?}: {replaced}. The run ends with the failure below, whose act is the one to follow"
    )
}

pub(super) fn renewing<'c>(
    client: &'c mut SoakClient,
    read: crate::host::recover::Enrollment,
) -> Option<Renewal<'c>> {
    let single = read.read().value().reach != Reach::Shared;
    single.then(|| {
        let mut records = Renewal::new(client);
        records.enroll(Some(read));
        records
    })
}

pub(super) fn reserved(
    reach: Reach,
    reservations: Option<ReservationLimits>,
) -> Option<ReservationLimits> {
    reservations.filter(|_| reach == Reach::Shared)
}

pub(super) struct Activated<'c> {
    pub(super) session: Session,
    pub(super) records: Option<Renewal<'c>>,
    pub(super) line: String,
    pub(super) label: Option<VolumeLabel>,
}

pub(super) fn activated<'c>(
    prepared: Prepared,
    client: &'c mut Option<SoakClient>,
    line: impl FnOnce(u64) -> String,
) -> Result<Activated<'c>, String> {
    let Opened {
        session,
        client: opened,
        read,
        label,
    } = prepared.activate()?;
    Ok(Activated {
        line: line(session.get()),
        records: renewing(client.insert(opened), read),
        session,
        label,
    })
}

pub(super) type StorePrepared = (NvmeBinding, Reach, Prepared, Option<DeviceClaim>);

/// The run's device claim, ahead of its environment: the claim the store's open took, or for a shared reach,
/// whose open takes none, the claim of `nvme` taken now. Under the claim's device lock the PCI pair the host reads
/// at the recorded address reads as the recorded pair, the environment's initialization is then given that
/// address, and the run's attach connects under the same lock. A device that took the recorded address, or a lock
/// held elsewhere, ends the run here, with no environment initialized.
///
/// # Errors
///
/// The claim's refusal, as the run's attach words it.
pub(super) fn claimed(
    host: &Host,
    nvme: &NvmeBinding,
    mark: Option<InstanceMark>,
    claim: Option<DeviceClaim>,
) -> Result<DeviceClaim, String> {
    match claim {
        Some(claim) => Ok(claim),
        None => DeviceClaim::acquire_marked(host, nvme, mark)
            .map_err(|error| attach_refusal(&error, None)),
    }
}

/// `receipted` takes the recorded instance, boot and NVMe binding from one read of the mappings under the lock.
/// When [`admitted`](super::policy::admitted) refuses the
/// recorded volume, `receipted` returns the refusal before calling `receipt`, for any recorded instance and boot.
/// After `receipt` returns `Ok`, `receipted` propagates any mappings read error or [`current`] error.
pub(super) fn receipted<W>(
    host: &Host,
    lock: &mut OwnerLock,
    receipt: impl FnOnce(&Locked<'_>) -> Result<W, String>,
) -> Result<(W, RecordedHost, StorePrepared), String> {
    receipted_under(host, lock, trust()?, receipt)
}

pub(super) fn receipted_under<W>(
    host: &Host,
    lock: &mut OwnerLock,
    trusted: Trusted,
    receipt: impl FnOnce(&Locked<'_>) -> Result<W, String>,
) -> Result<(W, RecordedHost, StorePrepared), String> {
    let mut reach = None;
    let taken = receipted_over(host, lock, trusted, receipt, &mut reach);
    taken.map_err(|line| unordered(reach, line))
}

/// `reach` takes the recorded volume's reach once the record is read.
fn receipted_over<W>(
    host: &Host,
    lock: &mut OwnerLock,
    trusted: Trusted,
    receipt: impl FnOnce(&Locked<'_>) -> Result<W, String>,
    reach: &mut Option<Reach>,
) -> Result<(W, RecordedHost, StorePrepared), String> {
    let locked = Locked::under(lock);
    let read = ruled(&locked, trusted)?.map_err(|error| unread_record(&locked, &error));
    if let Ok(Mappings {
        nvme: Some(nvme), ..
    }) = &read
    {
        let recorded = *reach.insert(super::store::reach(nvme));
        super::policy::admitted(nvme, recorded).map_err(|refused| refused.to_string())?;
    }
    let receipt = receipt(&locked)?;
    let held = locked.into_store();
    let Recorded {
        instance,
        boot,
        nvme,
        mark,
    } = current(host, lock.state_dir(), read?)?;
    let prepared = held_store(host, lock, held, nvme, mark)?;
    let host = RecordedHost {
        instance,
        boot,
        mark,
    };
    Ok((receipt, host, prepared))
}

#[cfg(test)]
pub(super) fn store_prepared(
    host: &Host,
    lock: &mut OwnerLock,
    nvme: NvmeBinding,
) -> Result<StorePrepared, String> {
    let held = Hold::take(lock);
    held_store(host, lock, held, nvme, None)
}

fn held_store(
    host: &Host,
    lock: &mut OwnerLock,
    held: Hold,
    nvme: NvmeBinding,
    mark: Option<InstanceMark>,
) -> Result<StorePrepared, String> {
    let reach = super::store::reach(&nvme);
    super::policy::admitted(&nvme, reach).map_err(|refused| refused.to_string())?;
    let claim = (reach != Reach::Shared)
        .then(|| DeviceClaim::acquire_marked(host, &nvme, mark))
        .transpose()
        .map_err(|error| attach_refusal(&error, None))?;
    let prepared = super::store::open_held(lock, held, &nvme)?;
    Ok((nvme, reach, prepared, claim))
}

pub(super) fn tenure(
    serving: Bounds,
    session: Session,
    own: crate::failover::evidence::Pair,
    clock: Box<dyn crate::storage::ServingClock>,
    records: Option<&Renewal<'_>>,
) -> ServingAuthority {
    let machine = crate::failover::serving::Machine::gated(serving, &session, own);
    let authority = ServingAuthority::new(serving, machine, clock, session);
    match records.and_then(Renewal::enrolled) {
        Some(read) => crate::host::recover::enrolled(authority, read),
        None => authority,
    }
}

pub(super) fn torn_down<E: std::fmt::Debug>(
    watchdog: Watchdog,
    finish: impl FnOnce(&Watchdog) -> Result<(), E>,
    release: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let finished = finish(&watchdog);
    if finished.is_err() {
        let _ = watchdog.disarm();
    }
    drop(watchdog);
    finished
        .map_err(|error| format!("environment finish: {error:?}"))
        .and_then(|()| release())
}

/// Whether the last component of `mappings`, compared byte for byte, is `mappings`. A path that ends in `mappings/`
/// or `mappings/.` fails the comparison.
pub fn names_mappings(mappings: &Path) -> bool {
    let bytes = mappings.as_os_str().as_bytes();
    bytes == b"mappings" || bytes.ends_with(b"/mappings")
}

/// The returned lock guards the parent of `mappings`: a 0700 directory of the current user, outside `/run` and
/// `/var/run`, whose ancestors only root or that user can write. The checks reject a parent whose `fstatfs` type
/// reads tmpfs or ramfs.
///
/// # Errors
///
/// `mappings` lacks a parent, `OwnerLock::acquire` fails, or the parent violates the directory requirements above.
pub(super) fn owner_lock(mappings: &Path) -> Result<OwnerLock, String> {
    owner_lock_on(&Host::system(), mappings)
}

pub(super) fn owner_lock_on(host: &Host, mappings: &Path) -> Result<OwnerLock, String> {
    if !names_mappings(mappings) {
        return Err(format!(
            "a mappings path whose last component is `mappings`: {}",
            mappings.display()
        ));
    }
    let state = match mappings.parent().ok_or("a state directory")? {
        current if current.as_os_str().is_empty() => Path::new("."),
        state => state,
    };
    let named = state;
    let refused = |error: &dyn std::fmt::Debug| match unread(named) {
        Err(unread) => format!("state directory: {}: {unread}", named.display()),
        Ok(()) => format!(
            "state directory: {}: {error:?}",
            crate::bind::STATE_DIRECTORY_RULE
        ),
    };
    let owner = std::fs::metadata("/proc/self")
        .map_err(|error| format!("state directory: /proc/self: {error}"))?
        .uid();
    let proc_mounts = host
        .proc_mounts()
        .map_err(|error| format!("state directory: the mount table: {error}"))?;
    let trusted = crate::bind::Trusted::read(owner)
        .map_err(|error| format!("state directory: {}: {error}", named.display()))?;
    let walked = trusted.canonical_outside_proc(state);
    let state = walked.map_err(|unmet| {
        let component = unmet.path;
        if component.starts_with("/proc") {
            return format!(
                "state directory: a path that reads no entry under /proc: {component:?}"
            );
        }
        if proc_mounts.iter().any(|mount| component.starts_with(mount)) {
            return format!(
                "state directory: a path that reads no entry of a proc file system: {component:?}"
            );
        }
        match unmet.cause {
            Some(error) if error.kind() == std::io::ErrorKind::NotFound => format!(
                "owner lock: {error}\nkestrike-soak: cause: no directory stands at \"{}\", the \
                 state directory that KESTRIKE_MAPPINGS names\nkestrike-soak: remedy: {BIND_FIRST}",
                shown(named.as_os_str())
            ),
            Some(error) => format!("state directory: {component:?}: {error}"),
            None => refused(&component),
        }
    })?;
    let (_, checked) = held_authority_directory(&state).map_err(|error| refused(&error))?;
    let mut lock = OwnerLock::acquire_held(&checked, &state)
        .map_err(|error| format!("owner lock: {error}"))?;
    for kept in lock.take_kept() {
        let kept = kept.located(&state, crate::bind::KEPT_ACT);
        complain(format_args!("kestrike-soak: owner lock: {kept}"));
    }
    let lock = lock
        .reached_by(named)
        .map_err(|error| format!("owner lock: {error}"))?;
    lock.check_authority_directory()
        .map_err(|error| refused(&error))?;
    Ok(lock)
}

pub(super) fn unread(state: &Path) -> std::io::Result<()> {
    crate::bind::overflow_uid()?;
    let state = std::fs::canonicalize(state)?;
    let mut below = None;
    for entry in state.ancestors() {
        let held = crate::bind::opened_path(entry, libc::O_PATH | libc::O_NOFOLLOW, 0)?;
        held.metadata()?;
        below = Some(held);
    }
    drop(below);
    Ok(())
}

/// All three fields come from a single `lock.mappings()` read, whose instance and boot [`recorded`] matched against
/// the host's.
pub(super) struct Recorded {
    pub(super) instance: String,
    pub(super) boot: String,
    pub(super) nvme: NvmeBinding,
    pub(super) mark: Option<InstanceMark>,
}

fn ruled(lock: &OwnerLock, trusted: Trusted) -> Result<Result<Mappings, MappingsError>, String> {
    let named = lock.state_dir().join(MAPPINGS_NAME);
    ruled_mappings(lock, &named, trusted)
}

/// `recorded` returns the NVMe binding only when both recorded identifiers match the host's current instance and boot.
///
/// # Errors
///
/// `lock.mappings()` fails, or [`current`] refuses the file it read.
pub(super) fn recorded(host: &Host, lock: &OwnerLock) -> Result<Recorded, String> {
    let recorded = ruled(lock, trust()?)?.map_err(|error| unread_record(lock, &error))?;
    current(host, lock.state_dir(), recorded)
}

fn unread_record(lock: &OwnerLock, error: &MappingsError) -> String {
    let first = format!("mappings: {error:?}");
    let state = lock.state_dir().display();
    match error {
        MappingsError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => format!(
            "{first}\nkestrike-soak: cause: the state directory {state} holds no record named \
             mappings\nkestrike-soak: remedy: {BIND_FIRST}"
        ),
        MappingsError::OtherVersion { record, build } => {
            let formats = MappingsError::formats(*record, *build);
            format!(
                "{first}\nkestrike-soak: remedy: the record {formats}; this line clears \
                 no release and no bind: run no reset and take no other state directory to get past \
                 it; {CROSSING} states when a host crosses and when it is withheld, a host on which a hosted client ran on this boot and a host whose record \
                 names a network interface among them; {NOT_THE_WRITER}; the record is {state}/mappings, and a kestrike-bind that writes format \
                 {record} and answers --version prints family=Mappings with writes={record}-{record}, \
                 and a build from before that answer refuses --version with a usage line and exit \
                 status 2"
            )
        }
        _ => first,
    }
}

const BIND_FIRST: &str = "give KESTRIKE_MAPPINGS the mappings path of the state directory that the bind of this volume was made with, the bind's --state-dir; where no bind was made with it, make the bind first: see RB-bind-volume step 1";

/// `current` returns a `Recorded` containing the NVMe binding only when the recorded instance and boot match the
/// host's identifiers.
///
/// # Errors
///
/// `instance and boot` when the host shows no instance and boot as the binder stamps them
/// (`Host::shown_instance_and_boot`): an ID's file cannot be read, a mount covers its lookup, or the thread's mount
/// table cannot be read or fails its check. Otherwise the instance or boot differs from the recorded value, or the
/// mappings lack an NVMe binding.
/// For a record from another boot, the error's second line names the release of `state_dir`.
fn current(host: &Host, state_dir: &Path, recorded: Mappings) -> Result<Recorded, String> {
    let (instance, boot) =
        (host.read_instance_and_boot()).map_err(|unread| format!("instance and boot: {unread}"))?;
    recorded
        .check_current(&instance, &boot)
        .map_err(|error| match error {
            MappingsError::Boot => {
                let release = match shell_word(state_dir) {
                    Some(dir) => format!("kestrike-bind --release --state-dir {dir}"),
                    None => "kestrike-bind --release with --state-dir naming the directory of \
                             KESTRIKE_MAPPINGS"
                        .to_owned(),
                };
                format!(
                    "mappings: Boot\nkestrike-soak: remedy: the record is of an earlier boot of \
                     this instance; make the release and the bind below only where no hosted \
                     client ran on this boot of the host, as the Entry conditions of \
                     RB-bind-volume ask; a release clears such a record where each device it names is \
                     on its kernel driver, and restores the devices of a record of this boot \
                     instead, so keep every other bind, release and client start off the \
                     directory until the release has returned; where a hosted client ran on \
                     this boot, as the entry conditions of RB-bind-volume state, where a bind \
                     or a release has run there since this soak run started, or where that \
                     hold cannot be kept, release \
                     nothing and escalate with this output to the owner of the host's bindings; \
                     where the release prints cleared the record of the earlier boot, run the \
                     bind again and then the soak, and where it prints anything else, run no \
                     bind and escalate with its output; the release, to which each other owner's \
                     state directory on this host is added as --other-state-dir: {release}"
                )
            }
            MappingsError::Instance => {
                let record = escaped_path(&mappings_path(state_dir)).to_string();
                let give = "give KESTRIKE_MAPPINGS the mappings path of that one";
                let (cause, remedy) = MappingsError::other_instance(&record, give);
                format!(
                    "mappings: Instance\nkestrike-soak: cause: {cause}\nkestrike-soak: remedy: {remedy}"
                )
            }
            error => format!("mappings: {error:?}"),
        })?;
    let nvme = recorded.nvme.ok_or("the mappings record no volume")?;
    Ok(Recorded {
        instance: recorded.instance,
        boot: recorded.boot,
        nvme,
        mark: recorded.marks.nvme,
    })
}

/// The cause and the remedy of a start that the host's VFIO posture ends under `allow_no_iommu`, as the two lines
/// the program prints behind the refusal's first line. The check of the posture, [`posture_admitted`], and the
/// registration's mode step refuse by one rule ([`DmaMode::select`](crate::native::DmaMode::select)), so both take
/// their words here.
fn cause_and_remedy(allow_no_iommu: bool) -> String {
    let posture = VfioPosture { allow_no_iommu };
    let (cause, remedy) = posture.refusal("kestrike-soak", "KESTRIKE_ALLOW_NO_IOMMU=1");
    format!("\nkestrike-soak: cause: {cause}\nkestrike-soak: remedy: {remedy}")
}

pub(super) fn registration_refusal(error: &RegistrationError, allow_no_iommu: bool) -> String {
    if error.step != RegistrationStep::Mode {
        return format!("registration: {}", error.refusal());
    }
    format!(
        "registration: Mode{}; where none of those causes holds, DPDK chose an address mode that the \
         host's posture does not take: {ESCALATE}",
        cause_and_remedy(allow_no_iommu)
    )
}

/// Cleans up a startup that failed with `error` after the storage
/// initialized and before arena registration, and returns the run's error
/// message.
///
/// Releases `arena` when one was acquired, then finalizes `storage` through
/// [`drain`], which unmaps every storage mapping once, in reverse order of
/// acquisition. A storage dropped without finalizing abandons its mappings,
/// so this path finalizes it explicitly. The storage drains even when the
/// arena release fails.
///
/// The message starts with `error`. Each cleanup failure follows it after
/// `"; "`, the arena's ahead of the storage's: an arena release that kept
/// the backing mapped or stayed blocked, then a storage that stopped short
/// of drained.
pub(super) fn early_exit<P: Platform>(
    error: String,
    storage: &mut Storage<P>,
    arena: Option<BufferArena<P>>,
) -> String {
    let released = arena.map_or(Ok(()), release);
    [released, drain(storage)]
        .into_iter()
        .filter_map(Result::err)
        .fold(error, |message, failure| format!("{message}; {failure}"))
}

/// A backing the kernel kept mapped is an incomplete teardown, reported
/// like a release the registrations blocked.
pub(super) fn release<P: Platform>(arena: BufferArena<P>) -> Result<(), String> {
    match arena.release() {
        Ok(Released::Complete) => Ok(()),
        Ok(Released::Retained(mapping)) => Err(format!("arena release retained {mapping:?}")),
        Err(blocked) => Err(format!(
            "the arena stayed held: registrations {}, buffers {:?}",
            blocked.registrations, blocked.held
        )),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the run takes the operator's serving bounds with its device, storage and configurations"
)]
#[cfg(test)]
pub(super) fn drive<N: Native, P: Platform, W: Leaving>(
    storage: &mut Storage<P>,
    arena: &BufferArena<P>,
    registration: ArenaRegistration<'_>,
    disk: SpdkDisk<'_, N>,
    config: SoakConfig,
    (serving, session): (Bounds, Session),
    bound: &BoundConfig,
    receipt: W,
) -> Result<(Outcome, Watchdog), String> {
    let begin = move |_: &AttachShape| {
        Ok(Activated {
            session,
            records: None,
            line: DRIVEN.to_owned(),
            label: None,
        })
    };
    drive_under(
        storage,
        arena,
        registration,
        disk,
        (SHAPE, Ok(())),
        config,
        (serving, begin),
        bound,
        receipt,
    )
}

#[cfg(test)]
pub(super) const DRIVEN: &str = "{\"driven\": true}";

/// Every failure after the controller attached, a refused sample of the controller and a
/// mapping, verification or reservation-enable failure included, ends the run only after [`stop`] proved the
/// controller disabled, because a read the volume issued and timed out may still write
/// its buffer. The storage then drains to [`Finalization::Drained`](crate::storage::Finalization::Drained), so an
/// obligation the soak left behind fails the run. The function returns the
/// run's outcome inside `Ok`, with the watchdog, once the whole stop
/// succeeded, its unregistration and its detach included, so the
/// caller finishes the environment after a failed run too; `Err` is a
/// device-stopped record or the teardown watchdog's start that failed, or
/// an unregistration or detach refused inside that watchdog's deadline.
/// The deadline also covers the environment's finish. An expiry parks the
/// watchdog's worker, and the thread that drops the watchdog waits on it.
#[expect(
    clippy::too_many_arguments,
    reason = "the run takes the operator's serving bounds with its device, storage and configurations"
)]
fn drive_under<'c, N: Native, P: Platform, W: Leaving>(
    storage: &mut Storage<P>,
    arena: &BufferArena<P>,
    mut registration: ArenaRegistration<'_>,
    mut disk: SpdkDisk<'_, N>,
    (shape, admitted): (AttachShape, Result<(), String>),
    config: SoakConfig,
    (serving, begin): (
        Bounds,
        impl FnOnce(&AttachShape) -> Result<Activated<'c>, String>,
    ),
    bound: &BoundConfig,
    receipt: W,
) -> Result<(Outcome, Watchdog), String> {
    let began = admitted
        .and_then(|()| ready(&mut registration, &mut disk))
        .and_then(|()| begin(&shape));
    let (outcome, disk) = match began {
        Ok(Activated {
            session,
            mut records,
            line,
            label,
        }) => {
            let clock = Box::new(crate::storage::BootClock::default());
            let kept = (label.as_ref()).map_or(StoreLabel::Unstated, VolumeLabel::kept);
            let authority =
                tenure(serving, session, disk.own(), clock, records.as_ref()).store_labeled(kept);
            run(
                storage,
                arena,
                disk,
                &shape,
                config,
                (authority, records.as_mut(), label),
                (bound.run, bound.clock_wait),
                (&line, receipt),
            )
        }
        Err(error) => (Err(error), disk),
    };
    let shared = disk.reservation_limits().is_some();
    parks_behind(&outcome, shared, park_act(arena));
    let watchdog = stop(disk, registration, config.patience).map_err(|error| match &outcome {
        Ok(Some(failure)) => {
            format!("{error}; ahead of this stop the run recorded the failure {failure:?}")
        }
        Err(earlier) => format!("{error}; ahead of this stop the run ended with: {earlier}"),
        Ok(None) if shared => format!("{error}; ahead of this stop {REMOVED}"),
        Ok(None) => error,
    })?;
    let drained = drain(storage);
    Ok((conclude(outcome, drained), watchdog))
}

/// A failure the soak recorded is the run's result; a later teardown
/// error then goes to standard error, since the failure that blocked the
/// teardown is the one the receipt names.
pub(super) fn conclude(outcome: Outcome, drained: Result<(), String>) -> Outcome {
    match (outcome?, drained) {
        (Some(failure), Err(error)) => {
            notice(format_args!("{error}"));
            Ok(Some(failure))
        }
        (failure, drained) => drained.map(|()| failure),
    }
}

/// Samples the controller, then maps and verifies `registration` and enables `disk`'s reservation commands. The
/// sample stands ahead of every step that leads to the run's first reservation command: a controller that does
/// not read enabled and ready, or that reports a fatal status or the library's failure flag, is refused here,
/// and the caller's stop then runs over a driver that issued no reservation command.
fn ready<N: Native>(
    registration: &mut ArenaRegistration<'_>,
    disk: &mut SpdkDisk<'_, N>,
) -> Result<(), String> {
    if !disk.reach_ready() {
        return Err("controller: not ready, or it reports a fatal status".to_owned());
    }
    connect::ready(registration, disk).map_err(|unready| match unready {
        Unready::Map(error) => format!("map: {error:?}"),
        Unready::Verify(error) => format!("verify: {error:?}"),
        Unready::Reservations(error) => format!("reservation DMA: {error:?}"),
        Unready::Install(error) => format!("install: {error}"),
    })
}

/// If `AttachShape::admit_granted` refuses, `run` returns the formatted refusal before calling `storage.register()` or [`attach`].
pub(super) fn shape_admitted<P: Platform, D: Disk>(
    storage: &Storage<P>,
    arena: &BufferArena<P>,
    disk: &D,
    shape: &AttachShape,
) -> Result<(), String> {
    AttachShape::admit_granted(storage, arena, disk, shape.table_depth)
        .map(|_| ())
        .map_err(|refusal| shape_refusal(refusal, shape))
}

const SHAPE_ACT: &str = "no input of the soak changes the shape, so stop soaking this volume, since each run spends an attempt of its soak store, keep this line and escalate";

pub(super) fn shape_refusal(
    refusal: crate::storage::device::ShapeRefusal,
    shape: &AttachShape,
) -> String {
    use crate::storage::device::{ShapeRefusal, TableError};
    let words = match refusal {
        ShapeRefusal::Table(TableError::DepthExceedsDevice { depth, queue_depth }) => format!(
            "the driver's effective queue takes {queue_depth} commands, fewer than the shape's {depth}; "
        ),
        ShapeRefusal::HeaderFit { granted, chunk } => format!(
            "the driver's largest usable transfer of {granted} bytes selects a buffer below the record chunk of {chunk} bytes; "
        ),
        ShapeRefusal::Kind(_)
        | ShapeRefusal::Departs { .. }
        | ShapeRefusal::Table(_)
        | ShapeRefusal::ReportBound { .. }
        | ShapeRefusal::BelowToday { .. } => String::new(),
    };
    format!("attach shape: {words}{refusal:?} of {shape:?}; {SHAPE_ACT}")
}

/// `depth` must match the `shape.table_depth` checked by [`shape_admitted`].
pub(super) fn attach<'s, 'a, P: Platform, D: Disk>(
    storage: &'s Storage<P>,
    arena: &'a BufferArena<P>,
    disk: D,
    clock: Box<dyn PhysicalClock>,
    authority: ServingAuthority,
    depth: u16,
) -> Result<Volume<'s, 'a, P, D>, (AttachError, D)> {
    Volume::attach(
        storage,
        arena,
        disk,
        clock,
        authority,
        depth,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
}

fn owner_clock(wait: Duration) -> Result<SegmentV2, String> {
    SegmentV2::open_waiting(
        Path::new(DEFAULT_SEGMENT),
        Path::new(DEFAULT_MARKER),
        CLOCK.scale,
        CLOCK_READ_ATTEMPTS,
        CLOCK_BRACKET_NS,
        wait,
        Serving::requested,
        CLOCK.max_uncertainty_ns,
    )
    .map_err(|error| format!("clock: {error:?}"))
}

pub fn owner_clock_reading() -> Result<(u8, String), String> {
    let _serving =
        Serving::try_installed().map_err(|error| format!("the stop signals: {error}"))?;
    let mut clock = owner_clock(SMOKE_BOUND.clock_wait)?;
    let sample = LinuxPlatform.now_ticks();
    let reading = clock.read();
    let digest = clock.writer_digest();
    Ok(crate::storage::portable::owner_clock::line(
        &CLOCK,
        sample,
        &reading,
        digest.as_ref(),
    ))
}

/// On a reader-registration or volume-attach failure the driver comes back,
/// so the caller can stop the controller.
///
/// If [`shape_admitted`] refuses, `run` returns `disk` so the caller can
/// stop the controller.
#[expect(
    clippy::too_many_arguments,
    reason = "the run takes the operator's serving bounds with its device, storage and configurations"
)]
fn run<'l, N: Native, P: Platform, W: Leaving>(
    storage: &Storage<P>,
    arena: &BufferArena<P>,
    disk: SpdkDisk<'l, N>,
    shape: &AttachShape,
    config: SoakConfig,
    (authority, mut records, label): (
        ServingAuthority,
        Option<&mut Renewal<'_>>,
        Option<VolumeLabel>,
    ),
    (run, clock_wait): (Duration, Duration),
    (first, receipt): (&str, W),
) -> (Outcome, SpdkDisk<'l, N>) {
    if let Err(refused) = shape_admitted(storage, arena, &disk, shape) {
        return (Err(refused), disk);
    }
    let reader = match storage.register() {
        Ok(reader) => reader,
        Err(error) => return (Err(format!("reader: {error:?}")), disk),
    };
    let clock = match owner_clock(clock_wait) {
        Ok(clock) => clock,
        Err(error) => return (Err(error), disk),
    };
    let volume = match attach(
        storage,
        arena,
        disk,
        Box::new(clock),
        authority,
        shape.table_depth,
    ) {
        Ok(volume) => volume,
        Err((error, disk)) => return (Err(format!("volume: {error:?}")), disk),
    };
    let mut soak = Soak::new(storage, volume, reader, config, receipt);
    soak.label = label;
    soak.begin(first, records.as_deref_mut());
    let ended = soaked(soak, run, records);
    let Closed::Drained(volume) = ended.closed else {
        parked(
            ended.failure,
            "the volume's stop stayed unproven",
            park_act(arena),
        )
    };
    let (proof, disk) = match volume.release_driver() {
        Ok(released) => released,
        Err(kept) => {
            let _kept = kept;
            parked(
                ended.failure,
                "the quiesced volume kept its driver",
                park_act(arena),
            )
        }
    };
    let (depth, patience) = (shape.table_depth, config.patience);
    let mut receipt = ended.receipt;
    if ended.unmarked {
        receipt.left(Left::Unmarked);
    }
    super::release::released(
        &mut receipt,
        ended.failure,
        proof,
        disk,
        arena,
        depth,
        patience,
    )
}

const NO_FAILURE: &str = "kestrike-soak: the soak recorded no failure ahead of this park";

const REMOVED: &str = "a Report showed the run's registration removed";

const PARK_ACT: &str = "this process is parked and still holds the device's commands: send it no signal, start no run, release, bind or zeroing on this host, keep the receipt as it stands, and escalate with these lines and the receipt";

const HELD_ACT: &str = "this process is parked and still holds the device's commands, and files under the mark of the boot keep its device memory once it has ended: start no run, release, bind or zeroing on this host, keep a soak's receipt as it stands, end this process with SIGKILL, then start this state directory's owner once, whose proofs lift the mark, or reboot the host where no owner is set up here or that start is refused, and escalate with these lines";

pub(super) fn park_act<P: Platform>(arena: &BufferArena<P>) -> &'static str {
    if arena.held() { HELD_ACT } else { PARK_ACT }
}

pub(super) fn step_parks_over<P: Platform>(arena: &BufferArena<P>) {
    let act = arena
        .held()
        .then(|| format!("kestrike-soak: remedy: {HELD_ACT}"));
    connect::ahead_of_a_park(act);
}

pub(super) fn park_lines(failure: Option<SoakFailure>, act: &str) -> String {
    match failure {
        Some(failure) => failure_lines(&failure, act),
        None => format!("{NO_FAILURE}\nkestrike-soak: remedy: {act}"),
    }
}

/// Leaves the lines that a later park prints ahead of its notice. `removed` says that an `outcome` with no failure
/// stands behind a release whose last Report lacked the run's registration.
pub(super) fn parks_behind(outcome: &Outcome, removed: bool, act: &str) {
    let line = match outcome {
        Ok(None) if removed => format!("{NO_FAILURE}, and {REMOVED}"),
        Ok(failure) => {
            connect::ahead_of_a_park(Some(park_lines(*failure, act)));
            return;
        }
        Err(error) => format!("kestrike-soak: {error}"),
    };
    connect::ahead_of_a_park(Some(format!("{line}\nkestrike-soak: remedy: {act}")));
}

fn parked(failure: Option<SoakFailure>, why: &str, act: &str) -> ! {
    crate::net::serving::ignore_terminal_signals();
    connect::ahead_of_a_park(None);
    complain(park_lines(failure, act));
    hold(why)
}

/// Each step takes `records` when the handle holds the tenure's shard record.
pub(super) fn soaked<'s, 'a, P: Platform, D: Disk, W: Write>(
    mut soak: Soak<'s, 'a, P, D, W>,
    run: Duration,
    mut records: Option<&mut Renewal<'_>>,
) -> Ended<'s, 'a, P, D, W> {
    // The first step runs before the deadline is read, so every accepted
    // run exercises the workload; the signal is read once per step, inside
    // the loop, so one that lands after the deadline ended the run leaves
    // the timed completion standing.
    let started = Instant::now();
    while soak.failure().is_none() {
        let _ = soak.step_with(records.as_deref_mut());
        if soak.failure().is_some() {
            break;
        }
        if Serving::requested() {
            notice(format_args!(
                "close requested by {} after {:?}",
                Serving::asked(),
                started.elapsed()
            ));
            soak.interrupt();
            break;
        }
        if started.elapsed() >= run {
            break;
        }
    }
    soak.close()
}

pub(super) fn drain<P: Platform>(storage: &mut Storage<P>) -> Result<(), String> {
    storage.close_out().map_err(|refusal| refusal.to_string())
}

#[cfg(test)]
mod operator_input_tests {
    use super::{Input, OperatorInputError, operator_reservations, operator_serving};

    fn fixture(name: &'static str) -> Result<String, OperatorInputError> {
        Ok(match name {
            "KESTRIKE_N_REG" => "3",
            "KESTRIKE_N_RESV" => "2",
            "KESTRIKE_T_REPORT" => "10",
            "KESTRIKE_T_PA" => "20",
            "KESTRIKE_N_RETRY" => "1",
            "KESTRIKE_SERVING_WINDOW_US" => "1000",
            "KESTRIKE_REPORT_PERIOD_US" => "100",
            "KESTRIKE_CLOCK_ERROR_US" => "0",
            _ => panic!("unknown fixture input"),
        }
        .to_owned())
    }

    #[test]
    fn every_serving_bound_is_an_explicit_validated_input() {
        let bounds = operator_serving(fixture).unwrap();
        assert_eq!(
            (
                bounds.registrant_max(),
                bounds.retry_max(),
                bounds.window(),
                bounds.report_deadline(),
                bounds.report_period()
            ),
            (3, 1, 1000, 10, 100)
        );
        for missing in [
            "KESTRIKE_N_REG",
            "KESTRIKE_N_RETRY",
            "KESTRIKE_SERVING_WINDOW_US",
            "KESTRIKE_T_REPORT",
            "KESTRIKE_REPORT_PERIOD_US",
            "KESTRIKE_CLOCK_ERROR_US",
        ] {
            assert_eq!(
                operator_serving(|name| if name == missing {
                    Err(OperatorInputError::Missing(name))
                } else {
                    fixture(name)
                }),
                Err(OperatorInputError::Missing(missing))
            );
        }
        // A window of 110 equals the bound `max(P_report, T_report) + T_report + tau` (100 + 10 + 0).
        for (input, value) in [
            (Input::Retries, "0"),
            (Input::Window, "0"),
            (Input::Window, "110"),
            (Input::ReportPeriod, "0"),
            (Input::ClockError, "-1"),
        ] {
            let name = input.name();
            assert_eq!(
                operator_serving(|field| if field == name {
                    Ok(value.to_owned())
                } else {
                    fixture(field)
                }),
                Err(OperatorInputError::Invalid(input)),
                "{name}={value}"
            );
        }
        let sum = operator_serving(|field| match field {
            "KESTRIKE_REPORT_PERIOD_US" | "KESTRIKE_SERVING_WINDOW_US" => Ok(u64::MAX.to_string()),
            field => fixture(field),
        });
        assert_eq!(sum, Err(OperatorInputError::Sum));
        let timed = |period: u64, clock_error: u64, window: u64| {
            operator_serving(move |field| match field {
                "KESTRIKE_REPORT_PERIOD_US" => Ok(period.to_string()),
                "KESTRIKE_CLOCK_ERROR_US" => Ok(clock_error.to_string()),
                "KESTRIKE_SERVING_WINDOW_US" => Ok(window.to_string()),
                field => fixture(field),
            })
            .map(|bounds| bounds.window())
        };
        let window = Err(OperatorInputError::Invalid(Input::Window));
        assert_eq!(timed(100, 7, 117), window);
        assert_eq!(timed(100, 7, 118), Ok(118));
        assert_eq!(timed(u64::MAX - 12, 1, u64::MAX), Ok(u64::MAX));
        assert_eq!(timed(u64::MAX - 12, 1, u64::MAX - 1), window);
        for clock_error in [2, 3] {
            let sum = timed(u64::MAX - 12, clock_error, u64::MAX);
            assert_eq!(sum, Err(OperatorInputError::Sum), "{clock_error}");
        }
        let retries = |value: &'static str| {
            operator_serving(move |field| match field {
                "KESTRIKE_N_RETRY" => Ok(value.to_owned()),
                field => fixture(field),
            })
            .map(|bounds| bounds.retry_max())
        };
        assert_eq!(retries("4294967295"), Ok(u32::MAX));
        let refused = Err(OperatorInputError::Invalid(Input::Retries));
        assert_eq!(retries("4294967296"), refused);
    }

    /// A `KESTRIKE_T_REPORT` above `KESTRIKE_REPORT_PERIOD_US` counts twice toward the bound the window must exceed.
    #[test]
    fn a_window_at_or_below_the_renewal_bound_is_refused_through_the_operator_inputs() {
        let served = |period: u64, deadline: u64, clock_error: u64, window: u64| {
            operator_serving(move |field| match field {
                "KESTRIKE_REPORT_PERIOD_US" => Ok(period.to_string()),
                "KESTRIKE_T_REPORT" => Ok(deadline.to_string()),
                "KESTRIKE_CLOCK_ERROR_US" => Ok(clock_error.to_string()),
                "KESTRIKE_SERVING_WINDOW_US" => Ok(window.to_string()),
                field => fixture(field),
            })
            .map(|bounds| bounds.window())
        };
        let refused = Err(OperatorInputError::Invalid(Input::Window));
        // The period is the larger: 300 + 200 + 7.
        assert_eq!(served(300, 200, 7, 507), refused);
        assert_eq!(served(300, 200, 7, 508), Ok(508));
        // The deadline is the larger and counts twice: 300 + 300 + 7.
        assert_eq!(served(200, 300, 7, 508), refused);
        assert_eq!(served(200, 300, 7, 607), refused);
        assert_eq!(served(200, 300, 7, 608), Ok(608));
        // A period of 1 s, a deadline of 2 s and a clock error of 1 ms: 2,000,000 + 2,000,000 + 1,000.
        assert_eq!(served(1_000_000, 2_000_000, 1_000, 4_001_000), refused);
        assert_eq!(
            served(1_000_000, 2_000_000, 1_000, 4_001_001),
            Ok(4_001_001)
        );
        // A period of 1 ms, a deadline of 2 ms and a clock error of 1 us: 2,000 + 2,000 + 1.
        assert_eq!(served(1_000, 2_000, 1, 3_002), refused);
        assert_eq!(served(1_000, 2_000, 1, 3_900), refused);
        // `2 * KESTRIKE_T_REPORT` passes `u64::MAX` while the period plus the deadline fits.
        assert_eq!(
            served(1, 1 << 63, 0, u64::MAX),
            Err(OperatorInputError::Sum)
        );
    }

    #[test]
    fn a_report_of_4094_registrants_is_the_largest_the_input_check_admits() {
        let registrants = |value: &'static str| {
            operator_reservations(move |field| match field {
                "KESTRIKE_N_REG" => Ok(value.to_owned()),
                field => fixture(field),
            })
        };
        assert_eq!(
            registrants("4094").map(|limits| limits.report_bytes()),
            Ok(crate::storage::device::MAX_COMMAND),
            "the Report of 4094 registrants fills the driver's largest command"
        );
        for past in ["4095", "32766", "32767"] {
            assert_eq!(
                registrants(past),
                Err(OperatorInputError::Invalid(Input::Registrants)),
                "KESTRIKE_N_REG={past}"
            );
        }
    }

    #[test]
    fn every_device_bound_is_an_explicit_validated_input() {
        let limits = operator_reservations(fixture).unwrap();
        assert_eq!(
            (
                limits.registrants(),
                limits.commands(),
                limits.report_timeout(),
                limits.preempt_timeout()
            ),
            (3, 2, 10, 20)
        );
        for missing in [
            "KESTRIKE_N_REG",
            "KESTRIKE_N_RESV",
            "KESTRIKE_T_REPORT",
            "KESTRIKE_T_PA",
        ] {
            assert_eq!(
                operator_reservations(|name| if name == missing {
                    Err(OperatorInputError::Missing(name))
                } else {
                    fixture(name)
                }),
                Err(OperatorInputError::Missing(missing))
            );
        }
        for (input, value) in [
            (Input::Registrants, "0"),
            (Input::Registrants, "32768"),
            (Input::Registrants, "65536"),
            (Input::Commands, "1"),
            (Input::Commands, "3"),
            (Input::Commands, "4294967295"),
            (Input::ReportDeadline, "0"),
            (Input::PreemptDeadline, "0"),
        ] {
            let name = input.name();
            assert_eq!(
                operator_reservations(|field| if field == name {
                    Ok(value.to_owned())
                } else {
                    fixture(field)
                }),
                Err(OperatorInputError::Invalid(input)),
                "{name}={value}"
            );
        }
    }
}

#[cfg(test)]
mod attach_refusal_tests {
    use std::io;

    use super::{Asked, METADATA_OPTIONS, asked, attach_refusal, unconnected};
    use crate::bind::{Answered, Metadata};
    use crate::failover::admission::AdmissionError;
    use crate::failover::assignment::AssignmentError;
    use crate::storage::SpdkAttachError;

    struct Service(fn() -> io::Result<String>);

    impl Metadata for Service {
        fn get(&self, _: &str) -> io::Result<String> {
            (self.0)()
        }
    }

    fn refused(admission: AdmissionError, service: &Service) -> String {
        asked(service, |metadata| {
            let _ = metadata.get("instance-id");
            Err::<(), _>(SpdkAttachError::Authority(admission))
        })
        .unwrap_err()
    }

    struct By<'e>(&'e (dyn Fn() -> io::Error + Sync));

    impl Metadata for By<'_> {
        fn get(&self, _: &str) -> io::Result<String> {
            Err((self.0)())
        }
    }

    struct ByPath;

    impl Metadata for ByPath {
        fn get(&self, path: &str) -> io::Result<String> {
            match path {
                "instance-id" => Err(io::ErrorKind::TimedOut.into()),
                "placement/availability-zone" => {
                    Err(io::Error::new(io::ErrorKind::InvalidData, Answered(401)))
                }
                _ => Ok("answered".to_owned()),
            }
        }

        fn cover(&self, _: std::time::Instant) -> io::Result<()> {
            Err(io::ErrorKind::InvalidInput.into())
        }
    }

    #[test]
    fn the_attach_line_stands_and_a_cause_line_names_the_state_file_at_fault() {
        use crate::failover::admission::{
            IoCause, LocalEntry, LocalStep, MetadataFault, Unwritten,
        };
        use crate::failover::record::RecordError;
        let answered = Service(|| Ok("i-0123456789abcdef0".to_owned()));
        let silent = Service(|| Err(io::ErrorKind::TimedOut.into()));
        for (admission, cause) in [
            (
                AdmissionError::HostKey,
                "host.key, the key that verifies the assignment, is absent or is no private 32-byte file of this user",
            ),
            (
                AdmissionError::Assignment(AssignmentError::Length),
                "assignment, signed by host.key for this instance, volume and attachment, is absent, unreadable, of another length than an assignment's, or no private file of this user",
            ),
            (
                AdmissionError::Assignment(AssignmentError::Version),
                "assignment holds a version this binary does not read",
            ),
            (
                AdmissionError::Assignment(AssignmentError::Tag),
                "assignment's tag does not verify under host.key: the two files are not of one signing, or one of them changed",
            ),
            (
                AdmissionError::Assignment(AssignmentError::Field),
                "assignment holds a field this binary refuses",
            ),
            (
                AdmissionError::Record,
                "authority, this attachment's local record, is absent from the state directory",
            ),
            (
                AdmissionError::Key,
                "authority holds another key incarnation than the assignment names for this attachment",
            ),
            (
                AdmissionError::RecordCodec(RecordError::Torn),
                "authority, this attachment's local record, or an authority-refused record beside it, is no private file of this user, cannot be read or does not decode",
            ),
            (
                AdmissionError::Binding,
                "authority, an authority-refused record beside it, or mappings names another instance, volume, attachment, boot or device entry than the assignment, this host and the connect's own read",
            ),
            (
                AdmissionError::Volume,
                "mappings cannot be read, holds no NVMe mapping, or names another volume than the assignment",
            ),
            (
                AdmissionError::Unattached,
                "mappings records a device whose kind, identity, namespace or geometry the driver does not attach, or a device of single reach, for which this build writes no authority",
            ),
            (
                AdmissionError::Retained,
                "an authority-refused record of this attachment and key incarnation stands in the state directory",
            ),
            (
                AdmissionError::AttemptConsumed,
                "the shard record counts an attempt of this attachment (E above 0), so the fresh path writes no authority",
            ),
            (
                AdmissionError::DurableWrite(Unwritten {
                    entry: LocalEntry::Authority,
                    step: LocalStep::Write,
                    cause: IoCause::Os(28),
                }),
                "authority in the state directory: its write failed: No space left on device (os error 28)",
            ),
            (
                AdmissionError::Metadata(MetadataFault::NoAnswer(IoCause::Kind(
                    io::ErrorKind::TimedOut,
                ))),
                "the instance metadata service gave no answer for instance-id: timed out",
            ),
            (
                AdmissionError::Metadata(MetadataFault::Status(503)),
                "the instance metadata service answered the read of instance-id with status 503",
            ),
            (
                AdmissionError::Metadata(MetadataFault::NotUnderstood(IoCause::Kind(
                    io::ErrorKind::InvalidData,
                ))),
                "the instance metadata service's answer for instance-id does not parse: invalid data",
            ),
            (
                AdmissionError::StateDirectory,
                "the state directory was not shown to meet its rule: a 0700 directory of this user under ancestors only root or this user can write, outside /run and /var/run, on ext2, ext3, ext4, XFS, Btrfs, F2FS, bcachefs or overlayfs",
            ),
            (
                AdmissionError::OverflowUser,
                "the kernel's overflow user ID (/proc/sys/kernel/overflowuid) could not be read, so no owner of the state directory can be judged",
            ),
            (
                AdmissionError::Instance,
                "the host's own instance and boot IDs could not be read, or the host, the instance metadata service and the assignment name different instances",
            ),
            (
                AdmissionError::Az,
                "the instance metadata service's availability zone is no zone name, or is another zone than the assignment names",
            ),
            (
                AdmissionError::DeleteOnTermination,
                "assignment's delete-on-termination setting disagrees with the attachment's reach",
            ),
            (
                AdmissionError::Entropy,
                "no host ID could be drawn for authority",
            ),
        ] {
            let error = SpdkAttachError::Authority(admission);
            let line = format!("attach: {error}\nkestrike-soak: attach: {cause}");
            assert_eq!(refused(admission, &answered), line, "{admission:?}");
            if !matches!(admission, AdmissionError::Instance | AdmissionError::Az) {
                assert_eq!(
                    refused(admission, &silent),
                    line,
                    "{admission:?} behind a metadata read with no answer"
                );
            }
        }
        let other = SpdkAttachError::Mappings;
        assert_eq!(attach_refusal(&other, None), format!("attach: {other}"));
    }

    #[test]
    fn an_unanswered_metadata_read_an_expired_session_and_another_instance_each_name_their_cause() {
        assert_eq!(
            METADATA_OPTIONS,
            "the soak needs the instance metadata service on (HttpEndpoint enabled), its session tokens (IMDSv2) \
             and a response hop limit that reaches this process (HttpPutResponseHopLimit)"
        );
        let error = SpdkAttachError::Authority(AdmissionError::Instance);
        let silent = Service(|| Err(io::ErrorKind::TimedOut.into()));
        assert_eq!(
            refused(AdmissionError::Instance, &silent),
            format!(
                "attach: {error}\nkestrike-soak: attach: no answer from the instance metadata service for instance-id ({}); {METADATA_OPTIONS}",
                io::Error::from(io::ErrorKind::TimedOut)
            )
        );
        let expired = Service(|| Err(io::Error::new(io::ErrorKind::InvalidData, Answered(401))));
        assert_eq!(
            refused(AdmissionError::Instance, &expired),
            format!(
                "attach: {error}\nkestrike-soak: attach: the instance metadata service refused this run's session token for instance-id (the instance metadata service answered status 401), as it does for an expired session; run again, and {METADATA_OPTIONS}"
            )
        );
        let another = Service(|| Ok("i-0fedcba9876543210".to_owned()));
        assert_eq!(
            refused(AdmissionError::Instance, &another),
            format!(
                "attach: {error}\nkestrike-soak: attach: the host's own instance and boot IDs could not be read, or the host, the instance metadata service and the assignment name different instances"
            )
        );
        let az = SpdkAttachError::Authority(AdmissionError::Az);
        assert_eq!(
            refused(AdmissionError::Az, &silent),
            format!(
                "attach: {az}\nkestrike-soak: attach: no answer from the instance metadata service for instance-id ({}); {METADATA_OPTIONS}",
                io::Error::from(io::ErrorKind::TimedOut)
            )
        );
        let failing = Service(|| Err(io::Error::new(io::ErrorKind::InvalidData, Answered(500))));
        assert_eq!(
            refused(AdmissionError::Instance, &failing),
            format!(
                "attach: {error}\nkestrike-soak: attach: the instance metadata service answered the read of instance-id with an error (the instance metadata service answered status 500); {METADATA_OPTIONS}"
            )
        );
        for (kind, answered, words) in [
            (
                io::ErrorKind::NotFound,
                Some(404),
                "the instance metadata service answered the read of instance-id with an error",
            ),
            (
                io::ErrorKind::InvalidData,
                None,
                "the instance metadata service's answer for instance-id is one the soak cannot read",
            ),
            (
                io::ErrorKind::FileTooLarge,
                None,
                "the instance metadata service's answer for instance-id is one the soak cannot read",
            ),
            (
                io::ErrorKind::ConnectionRefused,
                None,
                "no answer from the instance metadata service for instance-id",
            ),
        ] {
            let error = || match answered {
                Some(status) => io::Error::new(kind, Answered(status)),
                None => io::Error::from(kind),
            };
            let refused = asked(&By(&error), |metadata| {
                let _ = metadata.get("instance-id");
                Err::<(), _>(SpdkAttachError::Authority(AdmissionError::Instance))
            });
            let line = format!("{words} ({}); {METADATA_OPTIONS}", error());
            assert!(refused.unwrap_err().ends_with(&line), "{line}");
            assert_eq!(
                unconnected(&error()),
                format!("instance metadata: {}; {METADATA_OPTIONS}", error())
            );
        }
        let first = Asked::over(&ByPath);
        let replies = ["instance-id", "placement/availability-zone", "mac"]
            .map(|path| first.get(path).map_err(|error| error.kind()));
        assert_eq!(
            replies,
            [
                Err(io::ErrorKind::TimedOut),
                Err(io::ErrorKind::InvalidData),
                Ok("answered".to_owned())
            ],
            "two reads fail, then one answers, each reply as the service gave it"
        );
        let covered = first.cover(std::time::Instant::now());
        assert_eq!(
            covered.map_err(|error| error.kind()),
            Err(io::ErrorKind::InvalidInput),
            "the service's own answer on its session"
        );
        assert_eq!(
            attach_refusal(&az, first.failed()),
            format!(
                "attach: {az}\nkestrike-soak: attach: no answer from the instance metadata service for instance-id ({}); {METADATA_OPTIONS}",
                io::Error::from(io::ErrorKind::TimedOut)
            ),
            "the cause names the first read that failed"
        );
    }
}
