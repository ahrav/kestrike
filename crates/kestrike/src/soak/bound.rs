use std::io::Write;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::time::{Duration, Instant};

use super::output::said;
use super::store::{Hold, Locked, Opened};
use super::{Closed, Ended, SMOKE, Soak, SoakConfig, SoakFailure};
use crate::bind::{
    Host, Mappings, NvmeBinding, OwnerLock, authority_directory, private_canonical_outside_proc,
};
use crate::failover::bounds::{Bounds, BoundsError, Parameter};
use crate::failover::records::Reach;
use crate::host::renewal::Renewal;
use crate::index::{IndexConfig, Ratio, ShardLimits};
use crate::native::{ArenaRegistration, DmaPolicy, EnvConfig, Environment, Watchdog, pci_address};
use crate::net::serving::Serving;
use crate::storage::device::DeviceClaim;
use crate::storage::device::ReservationLimits;
use crate::storage::device::connect::{self, Unready, file_size_signal_blocked, hold, stop};
use crate::storage::portable::{DEFAULT_MARKER, DEFAULT_SEGMENT};
use crate::storage::{
    AttachError, AttachShape, BufferArena, BufferConfig, Cleanup, ClockContract, ClockScale,
    CpuSet, Disk, EngineBudget, FeedContract, Finalization, HugepageSize, IO_UNIT, LinuxPlatform,
    Native, NodeMask, PhysicalClock, PlacementConfig, Platform, PoolKind, PoolSpec, RecordConfig,
    Released, SegmentV2, ServingAuthority, Session, SpdkConfig, SpdkDisk, Storage, StorageConfig,
    TickConfig, ValidatedConfig, Volume, VolumeConfig, VolumeWatermarks, WorkBudget,
};

pub const SMOKE_BOUND: BoundConfig = BoundConfig {
    raw_bytes: 64 << 20,
    metadata_units: 40,
    slots: 64,
    run: Duration::from_secs(120),
    allow_no_iommu: false,
};

pub fn allows_no_iommu(value: Result<String, std::env::VarError>) -> bool {
    value.is_ok_and(|value| value == "1")
}

/// `kestrike-soak` reads these environment variables.
const INPUT_NAMES: [&str; 14] = [
    "KESTRIKE_MAPPINGS",
    "KESTRIKE_SOAK_RECEIPT",
    "KESTRIKE_N_REG",
    "KESTRIKE_N_RESV",
    "KESTRIKE_T_REPORT",
    "KESTRIKE_T_PA",
    "KESTRIKE_N_RETRY",
    "KESTRIKE_SERVING_WINDOW_US",
    "KESTRIKE_REPORT_PERIOD_US",
    "KESTRIKE_CLOCK_ERROR_US",
    "KESTRIKE_SOAK_SECONDS",
    "KESTRIKE_SOAK_SEED",
    "KESTRIKE_ALLOW_NO_IOMMU",
    "KESTRIKE_DEVICE_ACCEPTANCE",
];

/// [`misspelled`] reports a name at an edit distance up to `NEAR`, inclusive.
const NEAR: usize = 2;

/// `given` holds the reported environment name. `inputs` contains all entries nearest to `given`, in
/// [`INPUT_NAMES`] order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Misspelled {
    pub given: String,
    pub inputs: Vec<&'static str>,
}

impl std::fmt::Display for Misspelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} is set and is no input of this command; the nearest input by spelling is {}",
            self.given,
            self.inputs.join(" or ")
        )
    }
}

/// [`misspelled`] reports the first unrecognized ASCII name of `names` within [`NEAR`] edits of an entry in
/// [`INPUT_NAMES`], with every entry at the least distance. Letters compare without case, so
/// `kestrike_soak_seconds` stands at zero edits from `KESTRIKE_SOAK_SECONDS` and is reported.
pub fn misspelled<I, N>(names: I) -> Option<Misspelled>
where
    I: IntoIterator<Item = N>,
    N: AsRef<std::ffi::OsStr>,
{
    names.into_iter().find_map(|name| {
        let given = name.as_ref().to_str().filter(|name| name.is_ascii())?;
        if INPUT_NAMES.contains(&given) {
            return None;
        }
        let folded = given.to_ascii_uppercase();
        let near: Vec<(usize, &'static str)> = INPUT_NAMES
            .iter()
            .filter_map(|input| Some((edits(folded.as_bytes(), input.as_bytes())?, *input)))
            .collect();
        let least = near.iter().map(|&(edits, _)| edits).min()?;
        Some(Misspelled {
            given: given.to_owned(),
            inputs: near
                .into_iter()
                .filter(|&(edits, _)| edits == least)
                .map(|(_, input)| input)
                .collect(),
        })
    })
}

/// `edits` returns the optimal string alignment distance from `given` to `input` when the distance is at most
/// [`NEAR`]. One edit inserts, removes or replaces a byte, or exchanges two neighbouring bytes.
fn edits(given: &[u8], input: &[u8]) -> Option<usize> {
    if given.len().abs_diff(input.len()) > NEAR {
        return None;
    }
    let width = input.len() + 1;
    let mut before: Vec<usize> = Vec::new();
    let mut previous: Vec<usize> = (0..width).collect();
    for (row, &byte) in given.iter().enumerate() {
        let mut current = Vec::with_capacity(width);
        current.push(row + 1);
        for (column, &other) in input.iter().enumerate() {
            let replaced = previous[column] + usize::from(byte != other);
            let mut best = replaced
                .min(previous[column + 1] + 1)
                .min(current[column] + 1);
            if row > 0 && column > 0 && byte == input[column - 1] && given[row - 1] == other {
                best = best.min(before[column - 1] + 1);
            }
            current.push(best);
        }
        before = std::mem::replace(&mut previous, current);
    }
    Some(previous[width - 1]).filter(|&edits| edits <= NEAR)
}

const SELECTOR: &str = "KESTRIKE_DEVICE_ACCEPTANCE";

/// Any name in `SOAK_ONLY` alongside `SELECTOR` triggers an environment refusal.
const SOAK_ONLY: [&str; 11] = [
    "KESTRIKE_SOAK_RECEIPT",
    "KESTRIKE_N_REG",
    "KESTRIKE_N_RESV",
    "KESTRIKE_T_REPORT",
    "KESTRIKE_T_PA",
    "KESTRIKE_N_RETRY",
    "KESTRIKE_SERVING_WINDOW_US",
    "KESTRIKE_REPORT_PERIOD_US",
    "KESTRIKE_CLOCK_ERROR_US",
    "KESTRIKE_SOAK_SECONDS",
    "KESTRIKE_SOAK_SEED",
];

/// `environment_refusal` returns the usage line if [`misspelled`] reports a name or if `SELECTOR` appears alongside
/// any name in [`SOAK_ONLY`].
pub fn environment_refusal<I, N>(names: I) -> Option<String>
where
    I: IntoIterator<Item = N>,
    N: AsRef<std::ffi::OsStr>,
{
    let names: Vec<std::ffi::OsString> = names
        .into_iter()
        .map(|name| name.as_ref().to_owned())
        .collect();
    if let Some(misspelled) = misspelled(&names) {
        return Some(misspelled.to_string());
    }
    if !names.iter().any(|name| name == SELECTOR) {
        return None;
    }
    let beside = SOAK_ONLY
        .into_iter()
        .find(|input| names.iter().any(|name| name == input))?;
    Some(format!(
        "{SELECTOR} is set beside {beside}, an input of the soak run; the device acceptance mode takes KESTRIKE_MAPPINGS and KESTRIKE_ALLOW_NO_IOMMU alone, so unset {SELECTOR} for a soak run or the soak run's inputs for the device acceptance mode"
    ))
}

/// `InForce` records each startup input's value and source (environment or default).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InForce {
    mode: &'static str,
    inputs: Vec<(&'static str, Taken)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taken {
    Number { value: u64, given: bool },
    Switch { on: bool, given: bool },
}

impl InForce {
    pub fn soak(read: impl Fn(&'static str) -> Option<String>) -> Self {
        let defaulted = |name: &'static str, default: u64| {
            let text = read(name);
            let given = text.is_some();
            let value = text.map_or(Some(default), |text| text.parse().ok());
            (
                name,
                Taken::Number {
                    value: value.unwrap_or(default),
                    given,
                },
            )
        };
        let mut inputs = vec![
            defaulted("KESTRIKE_SOAK_SECONDS", 60),
            defaulted("KESTRIKE_SOAK_SEED", 1),
            switch(&read),
        ];
        inputs.extend(SOAK_ONLY[1..9].iter().filter_map(|&name| {
            let value = read(name)?.parse().ok()?;
            Some((name, Taken::Number { value, given: true }))
        }));
        Self {
            mode: "soak",
            inputs,
        }
    }

    pub fn acceptance(read: impl Fn(&'static str) -> Option<String>) -> Self {
        Self {
            mode: "acceptance",
            inputs: vec![switch(&read)],
        }
    }

    pub fn receipt_line(&self) -> String {
        let inputs: Vec<String> = self
            .inputs
            .iter()
            .map(|(name, taken)| match taken {
                Taken::Number { value, given } => {
                    format!("\"{name}\": {{\"value\": {value}, \"given\": {given}}}")
                }
                Taken::Switch { on, given } => {
                    format!("\"{name}\": {{\"value\": {on}, \"given\": {given}}}")
                }
            })
            .collect();
        format!(
            "{{\"envelope\": {{\"version\": 1, \"section\": \"inputs\"}}, \"inputs\": {{\"mode\": \"{}\", {}}}}}",
            self.mode,
            inputs.join(", ")
        )
    }
}

impl std::fmt::Display for InForce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "inputs in force: mode {}", self.mode)?;
        for (name, taken) in &self.inputs {
            let (value, given) = match *taken {
                Taken::Number { value, given } => (value.to_string(), given),
                Taken::Switch { on, given } => (if on { "on" } else { "off" }.to_owned(), given),
            };
            let source = if given { "given" } else { "default" };
            write!(f, "; {name}={value} ({source})")?;
        }
        Ok(())
    }
}

fn switch(read: &impl Fn(&'static str) -> Option<String>) -> (&'static str, Taken) {
    let text = read("KESTRIKE_ALLOW_NO_IOMMU");
    let taken = Taken::Switch {
        on: text.as_deref() == Some("1"),
        given: text.is_some(),
    };
    ("KESTRIKE_ALLOW_NO_IOMMU", taken)
}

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
}

/// The operator supplies every reservation-command and serving bound before
/// the owner lock.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum OperatorInputError {
    Missing(&'static str),
    /// Numeric parsing fails, or the value falls outside the range [`Input::bound`] states.
    Invalid(Input),
    /// `KESTRIKE_REPORT_PERIOD_US + KESTRIKE_T_REPORT + KESTRIKE_CLOCK_ERROR_US` passes `u64::MAX`.
    Sum,
}
impl std::fmt::Display for OperatorInputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(name) => write!(f, "missing {name}"),
            Self::Invalid(input) => write!(f, "invalid {}: {}", input.name(), input.bound()),
            Self::Sum => f.write_str(
                "invalid KESTRIKE_REPORT_PERIOD_US, KESTRIKE_T_REPORT or KESTRIKE_CLOCK_ERROR_US: their sum stays at or below 18446744073709551615",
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
    #[cfg(test)]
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
    /// ([`MAX_REGISTRANTS`](crate::failover::bounds::MAX_REGISTRANTS)); the run admits every count from 1 to 32766.
    pub(super) const fn bound(self) -> &'static str {
        match self {
            Self::Registrants => {
                "a count of 1 to 32766 registrants, whose Extended Report of 64 + 64 * (KESTRIKE_N_REG + 1) bytes fits one 2 MiB page, and at least 8 for a conclusive Report"
            }
            Self::Commands => "a count of exactly 2 reservation commands",
            Self::ReportDeadline | Self::PreemptDeadline | Self::ReportPeriod => {
                "at least 1 microsecond of the boot clock"
            }
            Self::Retries => "a count of at least 1",
            Self::Window => {
                "microseconds of the boot clock above KESTRIKE_REPORT_PERIOD_US + KESTRIKE_T_REPORT + KESTRIKE_CLOCK_ERROR_US"
            }
            Self::ClockError => "0 or more microseconds of the boot clock",
        }
    }
}

/// The Extended Report must fit one arena hugepage, which bounds
/// `KESTRIKE_N_REG`.
pub(super) const HUGEPAGE: HugepageSize = HugepageSize::TwoMiB;

pub(super) type Read<'r> = &'r dyn Fn(&'static str) -> Result<String, OperatorInputError>;

pub(super) fn number(read: Read<'_>, input: Input) -> Result<u64, OperatorInputError> {
    read(input.name())?
        .parse::<u64>()
        .map_err(|_| OperatorInputError::Invalid(input))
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
    if limits.report_bytes() as usize > HUGEPAGE.bytes() {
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
        BoundsError::Overflow => OperatorInputError::Sum,
    })
}

/// The soak's storage, arena, SPDK queue depth and volume attach share the members of `AttachShape::EBS`.
pub(super) const SHAPE: AttachShape = AttachShape::EBS;

pub(super) const SPDK: SpdkConfig = SpdkConfig {
    queue_depth: SHAPE.table_depth as u32,
    timeout_io_us: 30_000_000,
    timeout_admin_us: 30_000_000,
};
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
const CLOCK_READ_ATTEMPTS: u32 = 4;
/// The widest suspend bracket a bounded-clock reading admits.
const CLOCK_BRACKET_NS: u64 = 1_000_000;
const METADATA_CAP: usize = 64;
const DRAIN_PASSES: usize = 64;
/// With `SMOKE.pressure` leases and `SHAPE.read_ops` live reads on one key, the next read needs one more object right.
pub(super) const OBJECT_RIGHTS: usize = 13;
const _: () = assert!(OBJECT_RIGHTS > SMOKE.pressure + SHAPE.read_ops as usize);

/// Refuses a configuration no run can carry out: a zero run closes before
/// its first step, a zero patience parks the stop at the first quiesce that
/// reports the controller still stopping, a pressure at or past the ledger
/// capacity holds leases the ledger refuses and loops that long over keys
/// it cannot acquire, and a ledger capacity above the leases every slot's
/// rights and every read operation can hold at once is never reached and
/// would size the ledger past what the address space allocates.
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
    if config.capacity <= held {
        return Err(format!(
            "capacity: {} at or below the {held} entries that {} leases, the attach shape's {read_ops} read operations and one fill hold at once",
            config.capacity, config.pressure
        ));
    }
    let reachable = bound
        .slots
        .checked_mul(OBJECT_RIGHTS)
        .and_then(|leases| leases.checked_add(read_ops))
        .ok_or("slots: past the address space")?;
    if config.capacity > reachable {
        return Err(format!(
            "capacity: {} past the {reachable} leases and reads the volume can hold",
            config.capacity
        ));
    }
    Ok(())
}

/// How a run ended: the failure it recorded, if any, or the error that
/// stopped it before it ran.
type Outcome = Result<Option<SoakFailure>, String>;

/// Writes one `soak: ` line to standard error and ignores a failed write. A
/// run may close after its notice, so a standard error that refuses the line
/// must not unwind past the close, as `eprintln!` would; a park writes its own
/// line through [`hold`].
fn notice(line: std::fmt::Arguments<'_>) {
    let _ = writeln!(std::io::stderr().lock(), "soak: {line}");
}

pub fn complain(line: impl std::fmt::Display) {
    use std::os::fd::AsFd;
    let _ = said(std::io::stderr().as_fd(), &line, SMOKE.patience);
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

pub(super) fn cpu_in(stat: impl std::io::Read) -> Option<u32> {
    let bytes = Host::bytes_within(stat, STAT_BYTES).ok()??;
    let close = bytes.iter().rposition(|&byte| byte == b')')?;
    let after_name = std::str::from_utf8(&bytes[close + 1..]).ok()?;
    after_name.split_whitespace().nth(36)?.parse().ok()
}

pub(super) fn inspection_arena<P: Platform>(
    platform: P,
    budget: &mut EngineBudget,
    reservations: ReservationLimits,
) -> Result<BufferArena<P>, String> {
    pooled(platform, budget, &[reservation_pool(reservations)])
}

pub(super) fn arena_with<P: Platform>(
    platform: P,
    budget: &mut EngineBudget,
    reservations: Option<ReservationLimits>,
) -> Result<BufferArena<P>, String> {
    let mut pools = vec![
        PoolSpec {
            kind: PoolKind::ReadResponse,
            count: 16,
            buffer_len: SHAPE.buffer_bytes,
        },
        PoolSpec {
            kind: PoolKind::ReceiveWrite,
            count: 8,
            buffer_len: SHAPE.buffer_bytes,
        },
        PoolSpec {
            kind: PoolKind::Maintenance,
            count: 1,
            buffer_len: 16384,
        },
    ];
    pools.extend(reservations.map(reservation_pool));
    pooled(platform, budget, &pools)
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
    budget: &mut EngineBudget,
    pools: &[PoolSpec],
) -> Result<BufferArena<P>, String> {
    let nodes = NodeMask::from_nodes(&[0]).ok_or("node 0")?;
    let validated = BufferConfig {
        hugepage: HUGEPAGE,
        nodes,
        pools,
    }
    .validate()
    .map_err(|error| format!("arena config: {error:?}"))?;
    BufferArena::initialize(&validated, platform, budget)
        .map_err(|failure| format!("arena: {}", failure.refusal(&validated)))
}

pub(super) fn storage(
    config: &SoakConfig,
    bound: &BoundConfig,
    core: u32,
) -> Result<Storage<LinuxPlatform>, String> {
    admit(config, bound)?;
    let validated = storage_config(config, bound, recovery(core)?)?;
    storage_indexed(&validated, bound, LinuxPlatform)
}

pub(super) fn storage_config(
    config: &SoakConfig,
    bound: &BoundConfig,
    recovery: crate::storage::RecoveryLimits,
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
        read_ops: SHAPE.read_ops,
        read_commands: SHAPE.read_commands,
        read_ahead: SHAPE.read_ahead,
        metadata_commands: SHAPE.metadata_commands,
        write_join: SHAPE.write_join,
        metadata_retries: 4,
        clock: CLOCK,
        feed: FEED,
        block_roots: 0,
        reserve_units: 1,
        record: RecordConfig { chunk_len: 8192 },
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
    // The soak holds one fill open at a time, so its watermark is the
    // structural floor of one promise under an allowance of the largest
    // object's charge.
    let unwatched = validate(&storage_config)?;
    let marks = VolumeWatermarks {
        low_units: unwatched.placeable_ceiling(),
        min_free_slots: 1,
        retired_units: unwatched.largest_geometry().total_units(),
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

/// The operator supplies KESTRIKE_N_RESV as 2. The Extended Report for KESTRIKE_N_REG registrants must fit one arena hugepage.
/// KESTRIKE_T_REPORT and KESTRIKE_T_PA are positive, in the owner's clock unit.
/// KESTRIKE_N_RETRY must be positive. The run validates every reservation and serving input, including KESTRIKE_SERVING_WINDOW_US, KESTRIKE_REPORT_PERIOD_US and KESTRIKE_CLOCK_ERROR_US, before it takes the owner lock.
///
/// `receipt` opens the receipt once this run holds the owner lock and its
/// state directory passed the state-directory rule, given the locked state
/// directory, so a run the lock refuses touches no file the running soak
/// writes. The mappings check requires the driver to attach the recorded
/// kind.
///
/// The run opens its instance metadata session after the arena registration
/// and before the attach, so an unreachable metadata service refuses the run
/// ahead of the attach's own local checks.
///
/// A storage initialization failure reports any mapping its rollback
/// retained. Once the storage initialized, an arena-creation or
/// environment-initialization failure finalizes it through `early_exit`,
/// releasing an acquired arena first; the retained mapping of an arena
/// rollback is part of the initiating error, ahead of the storage's cleanup
/// report. Once the controller attached, `drive` drains the storage once its
/// stop succeeded. A registration, instance-metadata or attach refusal, and a
/// stop that failed at the device-stopped record, the watchdog, unregistration
/// or detach, return their error directly and drop the storage unfinalized, so
/// the storage's mappings stay mapped until the process exits.
///
/// The run first blocks `SIGXFSZ` on the calling thread and leaves it blocked, so a write past the file size limit
/// on that thread fails with `EFBIG`. A thread the run starts afterwards inherits the block while the process's
/// default thread attributes carry no signal mask. A run whose mask call fails returns an error before it reads
/// its inputs or takes its owner lock.
///
/// The run takes its device claim behind its store and ahead of its storage, its arena and its environment ([`claimed`]), and its attach connects under that claim.
///
/// Before `storage.register()`, `shape_admitted` checks the attach against `SHAPE` ([`AttachShape::EBS`]). On refusal, the run returns an error prefixed with `attach shape: `.
/// After `receipted` succeeds, `storage` calls `admit`, which requires `config.capacity > config.pressure + SHAPE.read_ops + 1`.
/// `arena_with` maps 2 MiB hugepages on NUMA node 0. Its pools take 6,316,032 bytes with a reservation pool of two 4 KiB buffers, which rounds up to four hugepages.
pub fn soak_bound<W: Write>(
    mappings: &Path,
    config: SoakConfig,
    bound: BoundConfig,
    receipt: impl FnOnce(&Locked<'_>) -> Result<W, String>,
) -> Result<Option<(SoakFailure, Reach)>, String> {
    if !file_size_signal_blocked() {
        return Err(
            "SIGXFSZ: the soak run could not block the signal on its owner thread".to_owned(),
        );
    }
    let reservations = super::policy::reservation_inputs(|name| {
        std::env::var(name).map_err(|_| OperatorInputError::Missing(name))
    })
    .map_err(|error| format!("reservation inputs: {error}"))?;
    let serving =
        operator_serving(|name| std::env::var(name).map_err(|_| OperatorInputError::Missing(name)))
            .map_err(|error| format!("serving inputs: {error}"))?;
    let mut lock = owner_lock(mappings)?;
    let (receipt, (nvme, reach, opened, claim)) = receipted(&Host::system(), &mut lock, receipt)?;
    let claim = claimed(&Host::system(), &nvme, claim)?;
    let Opened {
        session,
        mut client,
        read,
    } = opened;
    let (mut records, limits) = composed(reach, &mut client, read, reservations);
    let allowed = [pci_address(&nvme.bdf).ok_or("the volume's PCI address")?];
    let core = current_cpu().ok_or("the current CPU")?;
    // The storage and the arena come before the native environment, so a
    // configuration they refuse leaves the environment uninitialized.
    let mut storage = storage(&config, &bound, core)?;
    let arena = match arena_with(LinuxPlatform, &mut EngineBudget::new(usize::MAX), limits) {
        Ok(arena) => arena,
        Err(error) => return Err(early_exit(error, &mut storage, None)),
    };
    let env = match Environment::initialize(&EnvConfig {
        core,
        hugepage_dir: Path::new("/dev/hugepages"),
        allowed: &allowed,
    }) {
        Ok(env) => env,
        Err(error) => {
            return Err(early_exit(
                format!("environment: {error:?}"),
                &mut storage,
                Some(arena),
            ));
        }
    };
    let policy = DmaPolicy {
        allow_no_iommu: bound.allow_no_iommu,
    };
    // SIGTERM asks the run to close while the arena is registered or the
    // controller attached; the default disposition would end the process
    // with both live, and in no-IOMMU mode that proves nothing about DMA.
    let _serving = Serving::start(bound.run);
    let mut registration = ArenaRegistration::register(&env, &arena, policy)
        .map_err(|error| format!("registration: {}", error.refusal()))?;
    let metadata = crate::bind::Imds::connect(60)
        .map_err(|error| format!("instance metadata: {error}; {METADATA_OPTIONS}"))?;
    // A refusal after the connect detaches the controller; one whose
    // detach SPDK refused leaves it attached with the arena registered
    // and no handle to stop it, so the process keeps custody.
    let disk = asked(&metadata, |metadata| {
        connect::attach_or_hold(&mut registration, |registration| {
            SpdkDisk::<crate::storage::device::Spdk>::attach_mapped(
                &Host::system(),
                &lock,
                metadata,
                registration,
                SPDK,
                (limits, &nvme, Some(claim)),
            )
        })
    })?;
    let (outcome, watchdog) = drive_under(
        &mut storage,
        &arena,
        registration,
        disk,
        config,
        (serving, session, records.as_mut()),
        &bound,
        receipt,
    )?;
    let finished = torn_down(watchdog, |watchdog| env.finish(watchdog), || release(arena));
    conclude(outcome, finished).map(|failure| failure.map(|failure| (failure, reach)))
}

const METADATA_OPTIONS: &str = "the soak needs the instance metadata service on (HttpEndpoint enabled), its session tokens (IMDSv2) and a response hop limit that reaches this process (HttpPutResponseHopLimit)";

pub(super) struct Asked<'m> {
    metadata: &'m dyn crate::bind::Metadata,
    failed: std::sync::Mutex<Option<Unanswered>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Unanswered {
    path: String,
    status: Option<u16>,
    text: String,
}

impl<'m> Asked<'m> {
    pub(super) fn over(metadata: &'m dyn crate::bind::Metadata) -> Self {
        Self {
            metadata,
            failed: std::sync::Mutex::new(None),
        }
    }

    pub(super) fn failed(&self) -> Option<Unanswered> {
        let failed = self.failed.lock();
        failed
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl crate::bind::Metadata for Asked<'_> {
    fn get(&self, path: &str) -> std::io::Result<String> {
        let got = self.metadata.get(path);
        if let Err(error) = &got {
            let mut failed = self
                .failed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            failed.get_or_insert_with(|| Unanswered {
                path: path.to_owned(),
                status: crate::bind::Answered::of(error),
                text: error.to_string(),
            });
        }
        got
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
    let line = format!("attach: {error}");
    let crate::storage::SpdkAttachError::Authority(admission) = *error else {
        return line;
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
            None => format!(
                "no answer from the instance metadata service for {} ({}); {METADATA_OPTIONS}",
                failed.path, failed.text
            ),
        },
        (admission, _) => crate::bind::state_file_cause(admission).to_owned(),
    };
    format!("{line}\nkestrike-soak: attach: {cause}")
}

pub(super) fn composed<'c>(
    reach: Reach,
    client: &'c mut super::store::SoakClient,
    read: crate::host::recover::Enrollment,
    reservations: Option<ReservationLimits>,
) -> (Option<Renewal<'c>>, Option<ReservationLimits>) {
    let records = (reach != Reach::Shared).then(|| {
        let mut records = Renewal::new(client);
        records.enroll(Some(read));
        records
    });
    (records, reservations.filter(|_| reach == Reach::Shared))
}

pub(super) type StoreOpened = (NvmeBinding, Reach, Opened, Option<DeviceClaim>);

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
    claim: Option<DeviceClaim>,
) -> Result<DeviceClaim, String> {
    match claim {
        Some(claim) => Ok(claim),
        None => DeviceClaim::acquire(host, nvme).map_err(|error| format!("attach: {error}")),
    }
}

/// `receipted` reads the mappings under the lock once. When [`admitted`](super::policy::admitted) refuses the
/// recorded volume, `receipted` returns the refusal before calling `receipt`, for any recorded instance and boot.
/// After `receipt` returns `Ok`, `receipted` propagates any mappings read error or [`current`] error.
pub(super) fn receipted<W>(
    host: &Host,
    lock: &mut OwnerLock,
    receipt: impl FnOnce(&Locked<'_>) -> Result<W, String>,
) -> Result<(W, StoreOpened), String> {
    let locked = Locked::under(lock);
    let read = locked
        .mappings()
        .map_err(|error| format!("mappings: {error:?}"));
    if let Ok(Mappings {
        nvme: Some(nvme), ..
    }) = &read
    {
        super::policy::admitted(nvme, super::store::reach(nvme))
            .map_err(|refused| refused.to_string())?;
    }
    let receipt = receipt(&locked)?;
    let held = locked.into_store();
    let Recorded { nvme, .. } = current(host, read?)?;
    Ok((receipt, held_store(host, lock, held, nvme)?))
}

#[cfg(test)]
pub(super) fn store_opened(
    host: &Host,
    lock: &mut OwnerLock,
    nvme: NvmeBinding,
) -> Result<StoreOpened, String> {
    let held = Hold::take(lock);
    held_store(host, lock, held, nvme)
}

fn held_store(
    host: &Host,
    lock: &mut OwnerLock,
    held: Hold,
    nvme: NvmeBinding,
) -> Result<StoreOpened, String> {
    let reach = super::store::reach(&nvme);
    super::policy::admitted(&nvme, reach).map_err(|refused| refused.to_string())?;
    let claim = (reach != Reach::Shared)
        .then(|| DeviceClaim::acquire(host, &nvme))
        .transpose()
        .map_err(|error| format!("attach: {error}"))?;
    let opened = super::store::open_held(lock, held, &nvme)?;
    Ok((nvme, reach, opened, claim))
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
    let refused = |error: &dyn std::fmt::Debug| {
        format!(
            "state directory: a 0700 directory of this user under ancestors only root or this user can write, outside /run and /var/run, on ext2, ext3, ext4, XFS, Btrfs, F2FS, bcachefs or overlayfs: {error:?}"
        )
    };
    let owner = std::fs::metadata("/proc/self")
        .map_err(|error| refused(&error.kind()))?
        .uid();
    let proc_mounts = host
        .proc_mounts()
        .map_err(|error| format!("state directory: the mount table: {error}"))?;
    let state = private_canonical_outside_proc(state, owner, &proc_mounts).map_err(|component| {
        if component.starts_with("/proc") {
            return format!(
                "state directory: a path that reads no entry under /proc: {component:?}"
            );
        }
        if proc_mounts
            .iter()
            .any(|mount| component.starts_with(mount))
        {
            return format!(
                "state directory: a path that reads no entry of a proc file system: {component:?}"
            );
        }
        match std::fs::canonicalize(state) {
            Err(error) => format!("owner lock: {error}"),
            Ok(_) => refused(&component),
        }
    })?;
    authority_directory(&state).map_err(|error| refused(&error))?;
    let mut lock = OwnerLock::acquire(&state).map_err(|error| format!("owner lock: {error}"))?;
    for kept in lock.take_kept() {
        complain(format_args!("kestrike-soak: owner lock: {kept}"));
    }
    let lock = lock
        .reached_by(named)
        .map_err(|error| format!("owner lock: {error}"))?;
    lock.check_authority_directory()
        .map_err(|error| refused(&error))?;
    Ok(lock)
}

/// All three fields come from a single `lock.mappings()` read, whose instance and boot [`recorded`] matched against
/// the host's.
pub(super) struct Recorded {
    pub(super) instance: String,
    pub(super) boot: String,
    pub(super) nvme: NvmeBinding,
}

/// `recorded` returns the NVMe binding only when both recorded identifiers match the host's current instance and boot.
///
/// # Errors
///
/// `lock.mappings()` fails, or [`current`] refuses the file it read.
pub(super) fn recorded(host: &Host, lock: &OwnerLock) -> Result<Recorded, String> {
    let recorded = lock
        .mappings()
        .map_err(|error| format!("mappings: {error:?}"))?;
    current(host, recorded)
}

/// `current` returns a `Recorded` containing the NVMe binding only when the recorded instance and boot match the
/// host's identifiers.
///
/// # Errors
///
/// `instance and boot` when the host shows no instance and boot as the binder stamps them
/// (`Host::shown_instance_and_boot`): an ID's file cannot be read, a mount covers its lookup, or the thread's mount
/// table cannot be read or checked. Otherwise the instance or boot differs from the recorded value, or the
/// mappings lack an NVMe binding.
fn current(host: &Host, recorded: Mappings) -> Result<Recorded, String> {
    let (instance, boot) = host.shown_instance_and_boot().ok_or("instance and boot")?;
    recorded
        .check_current(&instance, &boot)
        .map_err(|error| format!("mappings: {error:?}"))?;
    let nvme = recorded.nvme.ok_or("the mappings record no volume")?;
    Ok(Recorded {
        instance: recorded.instance,
        boot: recorded.boot,
        nvme,
    })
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
pub(super) fn drive<N: Native, P: Platform, W: Write>(
    storage: &mut Storage<P>,
    arena: &BufferArena<P>,
    registration: ArenaRegistration<'_>,
    disk: SpdkDisk<'_, N>,
    config: SoakConfig,
    (serving, session): (Bounds, Session),
    bound: &BoundConfig,
    receipt: W,
) -> Result<(Outcome, Watchdog), String> {
    let under = (serving, session, None);
    drive_under(
        storage,
        arena,
        registration,
        disk,
        config,
        under,
        bound,
        receipt,
    )
}

/// Every failure after the controller attached, a refused sample of the controller and a
/// mapping, verification or reservation-enable failure included, ends the run only after [`stop`] proved the
/// controller disabled, because a read the volume issued and timed out may still write
/// its buffer. The storage then drains to [`Finalization::Drained`], so an
/// obligation the soak left behind fails the run. The run's outcome comes
/// back inside `Ok` with the watchdog whenever the stop was proved, so the
/// caller finishes the environment after a failed run too; `Err` is a stop,
/// unregistration or detach that failed. The watchdog's deadline also covers
/// the environment's finish.
#[expect(
    clippy::too_many_arguments,
    reason = "the run takes the operator's serving bounds with its device, storage and configurations"
)]
fn drive_under<N: Native, P: Platform, W: Write>(
    storage: &mut Storage<P>,
    arena: &BufferArena<P>,
    mut registration: ArenaRegistration<'_>,
    mut disk: SpdkDisk<'_, N>,
    config: SoakConfig,
    (serving, session, records): (Bounds, Session, Option<&mut Renewal<'_>>),
    bound: &BoundConfig,
    receipt: W,
) -> Result<(Outcome, Watchdog), String> {
    let clock = Box::new(crate::storage::BootClock::default());
    let authority = tenure(serving, session, disk.own(), clock, records.as_deref());
    let (outcome, disk) = match ready(&mut registration, &mut disk) {
        Ok(()) => run(
            storage,
            arena,
            disk,
            config,
            (authority, records),
            bound.run,
            receipt,
        ),
        Err(error) => (Err(error), disk),
    };
    let watchdog = stop(disk, registration, config.patience)?;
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

/// If `SHAPE.admit` refuses the shape, `run` returns the formatted refusal before calling `storage.register()` or [`attach`].
pub(super) fn shape_admitted<P: Platform, D: Disk>(
    storage: &Storage<P>,
    arena: &BufferArena<P>,
    disk: &D,
) -> Result<(), String> {
    SHAPE
        .admit(storage, arena, disk, SHAPE.table_depth)
        .map_err(shape_refusal)
}

const SHAPE_ACT: &str = "no input of the soak changes the shape, so stop soaking this volume, since each run spends an attempt of its soak store, keep this line and escalate";

pub(super) fn shape_refusal(refusal: crate::storage::device::ShapeRefusal) -> String {
    use crate::storage::device::{ShapeRefusal, TableError};
    let words = match refusal {
        ShapeRefusal::Table(TableError::DepthExceedsDevice { depth, queue_depth }) => format!(
            "the device's queue takes {queue_depth} commands, fewer than the shape's {depth}; "
        ),
        ShapeRefusal::Transfer { granted, buffer } => format!(
            "the device's largest transfer of {granted} bytes is below the shape's buffer of {buffer} bytes; "
        ),
        ShapeRefusal::Departs { .. } | ShapeRefusal::Table(_) => String::new(),
    };
    format!("attach shape: {words}{refusal:?} of {SHAPE:?}; {SHAPE_ACT}")
}

/// `Volume::attach` receives the same `SHAPE.table_depth` that [`shape_admitted`] checks.
pub(super) fn attach<'s, 'a, P: Platform, D: Disk>(
    storage: &'s Storage<P>,
    arena: &'a BufferArena<P>,
    disk: D,
    clock: Box<dyn PhysicalClock>,
    authority: ServingAuthority,
) -> Result<Volume<'s, 'a, P, D>, (AttachError, D)> {
    Volume::attach(
        storage,
        arena,
        disk,
        clock,
        authority,
        SHAPE.table_depth,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
}

/// On a reader-registration or volume-attach failure the driver comes back,
/// so the caller can stop the controller.
///
/// If `SHAPE.admit` refuses the shape, `run` returns `disk` so the caller can
/// stop the controller.
fn run<'l, N: Native, P: Platform, W: Write>(
    storage: &Storage<P>,
    arena: &BufferArena<P>,
    disk: SpdkDisk<'l, N>,
    config: SoakConfig,
    (authority, records): (ServingAuthority, Option<&mut Renewal<'_>>),
    run: Duration,
    receipt: W,
) -> (Outcome, SpdkDisk<'l, N>) {
    if let Err(refused) = shape_admitted(storage, arena, &disk) {
        return (Err(refused), disk);
    }
    let reader = match storage.register() {
        Ok(reader) => reader,
        Err(error) => return (Err(format!("reader: {error:?}")), disk),
    };
    let clock = match SegmentV2::open(
        Path::new(DEFAULT_SEGMENT),
        Path::new(DEFAULT_MARKER),
        CLOCK.scale,
        CLOCK_READ_ATTEMPTS,
        CLOCK_BRACKET_NS,
    ) {
        Ok(clock) => clock,
        Err(error) => return (Err(format!("clock: {error:?}")), disk),
    };
    let volume = match attach(storage, arena, disk, Box::new(clock), authority) {
        Ok(volume) => volume,
        Err((error, disk)) => return (Err(format!("volume: {error:?}")), disk),
    };
    let soak = Soak::new(storage, volume, reader, config, receipt);
    let ended = soaked(soak, run, records);
    let Closed::Drained(volume) = ended.closed else {
        hold("the volume's stop stayed unproven")
    };
    let disk = match volume.release_driver() {
        Ok((_proof, disk)) => disk,
        Err(kept) => {
            let _kept = kept;
            hold("the quiesced volume kept its driver")
        }
    };
    (Ok(ended.failure), disk)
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
    loop {
        let _ = soak.step_with(records.as_deref_mut());
        if soak.failure().is_some() {
            break;
        }
        if Serving::requested() {
            notice(format_args!(
                "close requested by SIGTERM after {:?}",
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
    storage.close();
    let mut last = None;
    for _ in 0..DRAIN_PASSES {
        let report = storage
            .close_service(&mut WorkBudget::new(1 << 20))
            .map_err(|error| format!("close service: {error:?}"))?;
        if report.complete && report.blockers == Default::default() {
            last = None;
            break;
        }
        last = Some(report.blockers);
    }
    if let Some(blockers) = last {
        return Err(format!("close service: {blockers:?}"));
    }
    loop {
        match storage.finalize(&mut WorkBudget::new(1 << 20)) {
            Ok(Finalization::Drained) => return Ok(()),
            Ok(Finalization::Closing(progress)) if progress.retained == 0 => {}
            Ok(outcome) => return Err(format!("finalize: {outcome:?}")),
            Err(error) => return Err(format!("finalize: {error:?}")),
        }
    }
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
        // A window at `P_report + T_report + tau` (100 + 10 + 0) leaves no
        // belief past the next Report's deadline.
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
    }

    /// Each error names the rejected input and the bound it violated.
    #[test]
    fn each_invalid_input_names_its_bound() {
        let bounds = [
            (
                Input::Registrants,
                "invalid KESTRIKE_N_REG: a count of 1 to 32766 registrants, whose Extended Report of 64 + 64 * (KESTRIKE_N_REG + 1) bytes fits one 2 MiB page, and at least 8 for a conclusive Report",
            ),
            (
                Input::Commands,
                "invalid KESTRIKE_N_RESV: a count of exactly 2 reservation commands",
            ),
            (
                Input::ReportDeadline,
                "invalid KESTRIKE_T_REPORT: at least 1 microsecond of the boot clock",
            ),
            (
                Input::PreemptDeadline,
                "invalid KESTRIKE_T_PA: at least 1 microsecond of the boot clock",
            ),
            (
                Input::Retries,
                "invalid KESTRIKE_N_RETRY: a count of at least 1",
            ),
            (
                Input::Window,
                "invalid KESTRIKE_SERVING_WINDOW_US: microseconds of the boot clock above KESTRIKE_REPORT_PERIOD_US + KESTRIKE_T_REPORT + KESTRIKE_CLOCK_ERROR_US",
            ),
            (
                Input::ReportPeriod,
                "invalid KESTRIKE_REPORT_PERIOD_US: at least 1 microsecond of the boot clock",
            ),
            (
                Input::ClockError,
                "invalid KESTRIKE_CLOCK_ERROR_US: 0 or more microseconds of the boot clock",
            ),
        ];
        assert_eq!(bounds.map(|(input, _)| input), Input::ALL);
        for (input, line) in bounds {
            assert_eq!(OperatorInputError::Invalid(input).to_string(), line);
        }
        let registrants = |value: &'static str| {
            operator_reservations(move |field| match field {
                "KESTRIKE_N_REG" => Ok(value.to_owned()),
                field => fixture(field),
            })
        };
        assert_eq!(
            registrants("32766").map(|limits| limits.report_bytes()),
            Ok(2 << 20)
        );
        assert_eq!(
            registrants("32767"),
            Err(OperatorInputError::Invalid(Input::Registrants))
        );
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
mod environment_name_tests {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    use super::{
        INPUT_NAMES, InForce, Misspelled, NEAR, SOAK_ONLY, edits, environment_refusal, misspelled,
    };

    fn changed(name: &str) -> [String; 6] {
        let (head, last) = name.split_at(name.len() - 1);
        let (body, before) = head.split_at(head.len() - 1);
        [
            head.to_owned(),
            format!("{name}{last}"),
            format!("{body}{last}{before}"),
            name.to_ascii_lowercase(),
            name.replacen("KESTRIKE_", "KESTRIK_", 1),
            body.to_owned(),
        ]
    }

    #[test]
    fn every_input_name_passes_and_so_does_a_name_far_from_all_of_them() {
        assert_eq!(misspelled(INPUT_NAMES), None);
        let far = [
            "PATH",
            "HOME",
            "SOAK_SECONDS",
            "KESTRIKE_SERVE_SECONDS",
            "KESTRIKE_SOAK_STORE_HELD",
            "KESTRIKE_CELL_SHAPE",
            "KESTRIKE_SOAK_S",
            "KESTRIKE_",
            "",
        ];
        assert_eq!(misspelled(far), None);
        assert_eq!(misspelled(INPUT_NAMES.iter().chain(&far)), None);
    }

    #[test]
    fn a_name_within_two_edits_of_an_input_is_reported_with_the_nearest_input() {
        for input in INPUT_NAMES {
            for given in changed(input) {
                // `KESTRIKE_N_RES` stands one edit from `KESTRIKE_N_REG` and from `KESTRIKE_N_RESV`.
                // `KESTRIKE_N_RE` and `KESTRIKE_N_RET` each stand one edit from `KESTRIKE_N_REG` and two
                // from `KESTRIKE_N_RESV` and `KESTRIKE_N_RETRY`, respectively.
                let nearest = match given.as_str() {
                    "KESTRIKE_N_RES" => vec!["KESTRIKE_N_REG", "KESTRIKE_N_RESV"],
                    "KESTRIKE_N_RE" | "KESTRIKE_N_RET" => vec!["KESTRIKE_N_REG"],
                    _ => vec![input],
                };
                assert_eq!(
                    misspelled([given.as_str()]),
                    Some(Misspelled {
                        given: given.clone(),
                        inputs: nearest
                    }),
                    "{given}"
                );
            }
        }
    }

    #[test]
    fn the_first_reported_name_in_the_given_order_is_returned() {
        let names = [
            "PATH",
            "KESTRIKE_MAPPINGS",
            "KESTRIKE_SOAK_SEEDS",
            "KESTRIKE_T_AP",
        ];
        assert_eq!(
            misspelled(names).map(|found| found.given),
            Some("KESTRIKE_SOAK_SEEDS".to_owned())
        );
        let reversed = names.iter().rev();
        assert_eq!(
            misspelled(reversed).map(|found| found.given),
            Some("KESTRIKE_T_AP".to_owned())
        );
    }

    #[test]
    fn a_name_that_is_not_ascii_passes() {
        assert_eq!(misspelled(["KESTRIKE_SOAK_SECÖNDS"]), None);
        assert_eq!(
            misspelled([OsStr::from_bytes(b"KESTRIKE_SOAK_SECOND\xff")]),
            None
        );
    }

    #[test]
    fn the_line_holds_the_name_found_and_each_nearest_input_s_name() {
        let line = misspelled(["KESTRIKE_SOAK_SECOND"]).unwrap().to_string();
        assert_eq!(
            line,
            "KESTRIKE_SOAK_SECOND is set and is no input of this command; the nearest input by spelling is KESTRIKE_SOAK_SECONDS"
        );
        let line = misspelled(["KESTRIKE_N_RES"]).unwrap().to_string();
        assert_eq!(
            line,
            "KESTRIKE_N_RES is set and is no input of this command; the nearest input by spelling is KESTRIKE_N_REG or KESTRIKE_N_RESV"
        );
    }

    #[test]
    fn edits_counts_an_insertion_a_removal_a_replacement_and_an_exchange_as_one_each() {
        for (given, input, count) in [
            ("abc", "abc", Some(0)),
            ("abc", "abxc", Some(1)),
            ("abxc", "abc", Some(1)),
            ("abc", "axc", Some(1)),
            ("abc", "acb", Some(1)),
            ("abcd", "badc", Some(2)),
            ("abcd", "ab", Some(2)),
            ("abcd", "wxyz", None),
            ("abcde", "ab", None),
            ("", "abc", None),
            ("", "ab", Some(2)),
        ] {
            assert_eq!(
                edits(given.as_bytes(), input.as_bytes()),
                count,
                "{given} {input}"
            );
        }
        assert_eq!(NEAR, 2);
    }

    #[test]
    fn the_binary_s_source_names_the_inputs_of_the_list_and_no_other() {
        let source = include_str!("../bin/kestrike-soak.rs");
        let mut named: Vec<&str> = source
            .match_indices("KESTRIKE_")
            .map(|(start, _)| {
                let rest = &source[start..];
                let end = rest
                    .find(|byte: char| {
                        !(byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == '_')
                    })
                    .unwrap_or(rest.len());
                &rest[..end]
            })
            .collect();
        named.sort_unstable();
        named.dedup();
        let mut inputs = INPUT_NAMES.to_vec();
        inputs.sort_unstable();
        assert_eq!(named, inputs);
    }

    #[test]
    fn the_binary_s_head_comment_states_each_input_s_bound_the_defaults_and_the_starting_values() {
        let source = include_str!("../bin/kestrike-soak.rs");
        let head: Vec<&str> = source
            .lines()
            .take_while(|line| line.starts_with("//!"))
            .collect();
        for phrase in [
            "KESTRIKE_N_REG=<registrants, 1 to 32766> KESTRIKE_N_RESV=2",
            "[KESTRIKE_SOAK_SECONDS=<seconds, 1 or more; 60>] [KESTRIKE_SOAK_SEED=<n; 1>] [KESTRIKE_ALLOW_NO_IOMMU=1]",
            "`KESTRIKE_N_REG`: a count of registrants from 1 to 32,766, so the Extended Report of `64 + 64 * (N_REG + 1)`",
            "bytes fits one 2 MiB page. A Report is conclusive for a volume record's pairs when `N_REG >= 8`.",
            "`KESTRIKE_N_RESV`: a count of reservation commands, exactly 2.",
            "`KESTRIKE_T_REPORT`: the Report's deadline, 1 or more microseconds.",
            "`KESTRIKE_T_PA`: the deadline of a Register or an Acquire, 1 or more microseconds,",
            "`KESTRIKE_N_RETRY`: the serving retry bound, at least 1.",
            "`KESTRIKE_REPORT_PERIOD_US`: the period between Report submissions, 1 or more microseconds.",
            "`KESTRIKE_CLOCK_ERROR_US`: the serving clock's error bound, 0 or more microseconds.",
            "`KESTRIKE_SERVING_WINDOW_US`: the serving window after a Report's submission, in microseconds above the period",
            "plus `T_REPORT` plus the clock error.",
            "`N_REG` 2, `N_RESV` 2, `T_REPORT` and `T_PA` 1,000,000,",
            "`N_RETRY` 1, a window of 10,000,000, a period of 100,000 and a clock error of 0.",
        ] {
            let lines = head.iter().filter(|line| line.contains(phrase)).count();
            assert_eq!(lines, 1, "{phrase}");
        }
    }

    #[test]
    fn the_selector_beside_an_input_of_the_soak_run_is_refused_and_beside_its_own_inputs_passes() {
        let selector = "KESTRIKE_DEVICE_ACCEPTANCE";
        let own = [
            selector,
            "KESTRIKE_MAPPINGS",
            "KESTRIKE_ALLOW_NO_IOMMU",
            "PATH",
        ];
        assert_eq!(environment_refusal(own), None);
        let soak = INPUT_NAMES.iter().filter(|name| **name != selector);
        assert_eq!(environment_refusal(soak), None);
        let soak_only = [
            "KESTRIKE_SOAK_RECEIPT",
            "KESTRIKE_N_REG",
            "KESTRIKE_N_RESV",
            "KESTRIKE_T_REPORT",
            "KESTRIKE_T_PA",
            "KESTRIKE_N_RETRY",
            "KESTRIKE_SERVING_WINDOW_US",
            "KESTRIKE_REPORT_PERIOD_US",
            "KESTRIKE_CLOCK_ERROR_US",
            "KESTRIKE_SOAK_SECONDS",
            "KESTRIKE_SOAK_SEED",
        ];
        assert_eq!(
            SOAK_ONLY[..],
            soak_only[..],
            "the soak run's own inputs: the receipt, the eight bounds, the seconds and the seed"
        );
        for input in soak_only {
            assert_eq!(
                environment_refusal(own.iter().chain(&[input])),
                Some(format!(
                    "KESTRIKE_DEVICE_ACCEPTANCE is set beside {input}, an input of the soak run; the device acceptance mode takes KESTRIKE_MAPPINGS and KESTRIKE_ALLOW_NO_IOMMU alone, so unset KESTRIKE_DEVICE_ACCEPTANCE for a soak run or the soak run's inputs for the device acceptance mode"
                )),
                "{input}"
            );
        }
        assert_eq!(
            environment_refusal([selector, "KESTRIKE_SOAK_SEDE", "KESTRIKE_SOAK_SEED"]),
            misspelled(["KESTRIKE_SOAK_SEDE"]).map(|found| found.to_string()),
            "a misspelled name is named first"
        );
    }

    #[test]
    fn the_inputs_in_force_name_each_value_and_whether_the_environment_gave_it() {
        let given = |name: &'static str| {
            let value = match name {
                "KESTRIKE_SOAK_SEED" => "9",
                "KESTRIKE_N_REG" => "3",
                "KESTRIKE_N_RESV" => "2",
                "KESTRIKE_T_REPORT" => "10",
                "KESTRIKE_T_PA" => "20",
                "KESTRIKE_N_RETRY" => "1",
                "KESTRIKE_SERVING_WINDOW_US" => "1000",
                "KESTRIKE_REPORT_PERIOD_US" => "100",
                "KESTRIKE_CLOCK_ERROR_US" => "0",
                _ => return None,
            };
            Some(value.to_owned())
        };
        let taken = InForce::soak(given);
        assert_eq!(
            taken.to_string(),
            "inputs in force: mode soak; KESTRIKE_SOAK_SECONDS=60 (default); KESTRIKE_SOAK_SEED=9 (given); \
             KESTRIKE_ALLOW_NO_IOMMU=off (default); KESTRIKE_N_REG=3 (given); KESTRIKE_N_RESV=2 (given); \
             KESTRIKE_T_REPORT=10 (given); KESTRIKE_T_PA=20 (given); KESTRIKE_N_RETRY=1 (given); \
             KESTRIKE_SERVING_WINDOW_US=1000 (given); KESTRIKE_REPORT_PERIOD_US=100 (given); \
             KESTRIKE_CLOCK_ERROR_US=0 (given)"
        );
        assert_eq!(
            taken.receipt_line(),
            "{\"envelope\": {\"version\": 1, \"section\": \"inputs\"}, \"inputs\": {\"mode\": \"soak\", \
             \"KESTRIKE_SOAK_SECONDS\": {\"value\": 60, \"given\": false}, \
             \"KESTRIKE_SOAK_SEED\": {\"value\": 9, \"given\": true}, \
             \"KESTRIKE_ALLOW_NO_IOMMU\": {\"value\": false, \"given\": false}, \
             \"KESTRIKE_N_REG\": {\"value\": 3, \"given\": true}, \
             \"KESTRIKE_N_RESV\": {\"value\": 2, \"given\": true}, \
             \"KESTRIKE_T_REPORT\": {\"value\": 10, \"given\": true}, \
             \"KESTRIKE_T_PA\": {\"value\": 20, \"given\": true}, \
             \"KESTRIKE_N_RETRY\": {\"value\": 1, \"given\": true}, \
             \"KESTRIKE_SERVING_WINDOW_US\": {\"value\": 1000, \"given\": true}, \
             \"KESTRIKE_REPORT_PERIOD_US\": {\"value\": 100, \"given\": true}, \
             \"KESTRIKE_CLOCK_ERROR_US\": {\"value\": 0, \"given\": true}}}"
        );
        let switched = |name: &'static str| {
            matches!(name, "KESTRIKE_ALLOW_NO_IOMMU" | "KESTRIKE_SOAK_SECONDS").then(
                || match name {
                    "KESTRIKE_SOAK_SECONDS" => "7".to_owned(),
                    _ => "1".to_owned(),
                },
            )
        };
        assert_eq!(
            InForce::acceptance(switched).to_string(),
            "inputs in force: mode acceptance; KESTRIKE_ALLOW_NO_IOMMU=on (given)"
        );
        assert!(
            InForce::soak(switched)
                .to_string()
                .starts_with("inputs in force: mode soak; KESTRIKE_SOAK_SECONDS=7 (given); KESTRIKE_SOAK_SEED=1 (default); KESTRIKE_ALLOW_NO_IOMMU=on (given)")
        );
        for (value, shown) in [("1", "on"), ("0", "off"), ("", "off"), ("true", "off")] {
            let read =
                |name: &'static str| (name == "KESTRIKE_ALLOW_NO_IOMMU").then(|| value.to_owned());
            assert_eq!(
                InForce::acceptance(read).to_string(),
                format!(
                    "inputs in force: mode acceptance; KESTRIKE_ALLOW_NO_IOMMU={shown} (given)"
                ),
                "{value:?}"
            );
            assert_eq!(
                super::allows_no_iommu(Ok(value.to_owned())),
                shown == "on",
                "the line prints the switch as the run takes it: {value:?}"
            );
        }
    }
}

#[cfg(test)]
mod attach_refusal_tests {
    use std::io;

    use super::{Asked, METADATA_OPTIONS, asked, attach_refusal};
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
    }

    #[test]
    fn the_attach_line_stands_and_a_cause_line_names_the_state_file_at_fault() {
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
                "assignment, signed by host.key for this instance, volume and attachment, is absent, short, or no private file of this user",
            ),
            (
                AdmissionError::Assignment(AssignmentError::Version),
                "assignment holds a version this binary does not read",
            ),
            (
                AdmissionError::Assignment(AssignmentError::Tag),
                "assignment's tag does not verify under host.key: the two files come from different signings",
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
                "authority, this attachment's local record, does not decode",
            ),
            (
                AdmissionError::Binding,
                "authority or mappings names another instance, volume, attachment or boot than the assignment and this host",
            ),
            (
                AdmissionError::Volume,
                "mappings cannot be read, holds no NVMe mapping, or names another volume than the assignment",
            ),
            (
                AdmissionError::Unattached,
                "mappings records a device kind the driver does not attach",
            ),
            (
                AdmissionError::Retained,
                "an authority-refused record of this attachment and key incarnation stands in the state directory",
            ),
            (
                AdmissionError::AttemptConsumed,
                "the volume record counts an attempt of this attachment (E above 0), so the fresh path writes no authority",
            ),
            (
                AdmissionError::DurableWrite,
                "authority could not be written and synced in the state directory",
            ),
            (
                AdmissionError::StateDirectory,
                "the state directory fails its rule: a 0700 directory of this user outside /run and /var/run, on a file system other than tmpfs and ramfs",
            ),
            (
                AdmissionError::OverflowUser,
                "the state directory's owner reads as the kernel's overflow user",
            ),
            (
                AdmissionError::Instance,
                "the host, the instance metadata service and the assignment name no one instance",
            ),
            (
                AdmissionError::Az,
                "the instance metadata service's availability zone could not be read or is no zone name",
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
                "attach: {error}\nkestrike-soak: attach: the host, the instance metadata service and the assignment name no one instance"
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
        let first = Asked::over(&ByPath);
        let reads = [
            first.get("instance-id").is_ok(),
            first.get("placement/availability-zone").is_ok(),
            first.get("mac").is_ok(),
        ];
        assert_eq!(
            reads,
            [false, false, true],
            "premise: two reads fail, then one answers"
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
