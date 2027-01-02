//! One zone's reconciler configuration and the bounds it validates into. Every `_us` time is in microseconds on the
//! loop's own elapsed clock; the [`OwnerBounds`] times are in the owners' unit that `Bounds::new` takes. Each timer
//! and limit of [`ZoneConfig`] with a fixed default takes it from the constant of the same name in upper case; the
//! census cap defaults to the shard count passed to [`ZoneConfig::defaults`], and `report_period_us` and `controller`
//! are always supplied.
//!
//! - ZONE-BOUNDS: a [`ZoneBounds`] exists only as the result of [`ZoneConfig::validate`]. Every timer, count and
//!   limit of its configuration is nonzero, and so is every owners' bound except the clock error. The configuration meets every relation a
//!   [`ConfigRefusal`] names, and each derived window fits `u64`.
//! - A population cap below the zone's shard count passes validation; [`ZoneBounds::cap_below_shards`] reports it.
//! - [`ZoneConfig::validate`] accepts both [`Controller`] variants for [`ZoneConfig::controller`].

use std::fmt;
use std::path::PathBuf;

use crate::failover::bounds::{Bounds, BoundsError, PAIR_CAP_MIN};
use crate::failover::identity::is_az;
use crate::failover::loss::causes_written;
use crate::failover::reconcile::OperatorRelease;
use crate::failover::single_reach::CLOCK_RATE_PPM;
use crate::failover::standbys::{MAX_SLOTS, Zone};
use crate::failover::zone_loop::directory::Directory;

/// Default: the loop's tick period, 10 s.
pub const TICK_US: u64 = 10_000_000;
/// [`ZoneConfig::validate`] enforces a 1 ms floor. Entering the 10 s default in seconds fails the floor check
/// (`tick_us = 10`); entering it in milliseconds passes (`tick_us = 10_000`).
pub const TICK_FLOOR_US: u64 = 1_000;
/// Default: the report periods within which a host's report sequence must have advanced for the host to read as
/// reporting, 3.
pub const FRESH_PERIODS: u32 = 3;
/// Default: the report periods of silence that, with instance evidence, let a host read as lost, 6.
pub const SILENT_PERIODS: u32 = 6;
/// Default: how long an instance reads stopped before its silence counts as loss, 300 s.
pub const STOPPED_DWELL_US: u64 = 300_000_000;
/// Default: how long an instance's status checks read impaired before its silence counts as loss, 180 s.
pub const IMPAIRED_DWELL_US: u64 = 180_000_000;
/// Default: the consecutive complete listings an instance is absent from before its silence counts as loss, 2.
pub const ABSENT_TICKS: u32 = 2;
/// Default: the consecutive complete observations of state `error` that make a volume lost, 2.
pub const LOSS_TICKS: u32 = 2;
/// Default: how long a recorded attach waits for its listing to show it before the loop acts on it again, 30 s.
pub const ATTACH_SETTLE_US: u64 = 30_000_000;
/// Default: how long an attach may stay unsettled before the loop treats it as stuck, 900 s.
pub const ATTACH_STUCK_US: u64 = 900_000_000;
/// Default: the settle time of a detach, 300 s: the least time between two detach requests for one entry, between
/// the return of an entry's last attach or detach request and the first listing kept for its release, and between
/// the two listings of a release. It is the `settle` of the `Settle` the loop passes to
/// `Reconciler::release_attach`, so it covers a listing call's duration, the control plane's consistency lag, the
/// landing delay of an earlier request and the time an owner's poll holds a listing.
pub const DETACH_SETTLE_US: u64 = 300_000_000;
/// The value `detach_settle_us` must exceed, 120 s. It equals the listing hold of the owner's poll
/// (`failover::reconcile::LISTING_HOLD_US`): the bound on the span from a listing's request to the volume record read
/// of the owner's poll that judges it, which every owner's periods (`host::duties::Periods`) must stay below.
/// [`ZoneConfig::validate`] checks the loop's side of that premise only. With a settle time at or below the hold, an
/// owner's poll could judge a listing taken before a detach against a record that already holds the entry gone, and
/// retire a healthy volume.
pub const DETACH_SETTLE_FLOOR_US: u64 = 120_000_000;
/// Default: the longest time one attachment debt charges its host (ATTACH-DEBT in `zone_loop::plan`), 900 s, three
/// times [`DETACH_SETTLE_US`]. A debt older than this charges nothing, whatever the loop has read of its
/// attachment. `debt_max_us` must exceed `detach_settle_us`. The two listings that end a debt take the settle time
/// and the wait for the survey that dates the first of them, one tick at the default period, and a bound that
/// leaves no room for that survey ends the debt ahead of the pair.
pub const DEBT_MAX_US: u64 = 3 * DETACH_SETTLE_US;

/// The loss flip's fence alarms once `FENCE_PERIODS × detach_settle_us` has passed since its start (FLIP-FENCE in
/// `zone_loop::replace`). [`ZoneConfig::validate`] refuses a `detach_settle_us` whose product with this count
/// does not fit `u64` ([`ConfigRefusal::FenceBound`]), so the bound [`ZoneBounds::fence_us`] holds is that product.
pub const FENCE_PERIODS: u64 = 3;

pub fn debt_max_default(detach_settle_us: u64) -> u64 {
    DEBT_MAX_US.max(detach_settle_us.saturating_mul(3))
}

/// Default: how long an attached host may stay unenrolled before the loop treats its enrollment as stuck, 300 s.
pub const ENROLL_STUCK_US: u64 = 300_000_000;
/// Default: how long an issued create waits for its volume to list, 300 s.
pub const CREATE_SETTLE_US: u64 = 300_000_000;
/// Default: the time within which a shard without a live named standby should have one designated, 600 s. It is a
/// completion deadline and a monitor threshold.
pub const STANDBY_TARGET_US: u64 = 600_000_000;
/// The time a waiting standby process has to seal its entry again behind a restart, 63 s: the host agent's restart
/// grace of 60 s, within which a restarted process publishes its first status, and its status staleness bound of
/// 3 s, the age up to which the agent seals a status's entry. `host::agent` asserts that this value is the sum of
/// its two constants. [`ZoneBounds::standby_silent_us`] adds the fresh window to it.
pub const STANDBY_WAIT_US: u64 = 63_000_000;
/// `OWNER_REPORT_US` matches the host agent's default restart grace (`RESTART_GRACE_US`, 60 s).
pub const OWNER_REPORT_US: u64 = 60_000_000;
/// [`ZoneConfig::validate`] requires `report_period_us` to exceed 3 s.
pub const REPORT_PERIOD_FLOOR_US: u64 = 3_000_000;
/// Default: volume replacements in flight in the zone, 1.
pub const REPLACEMENTS_INFLIGHT_MAX: u32 = 1;
/// Default: create attempts of one replacement, 3.
pub const CREATE_ATTEMPTS_MAX: u32 = 3;
/// Default: the first wait after a failed create, 60 s, doubling per attempt.
pub const CREATE_BACKOFF_US: u64 = 60_000_000;
/// Default: the longest wait after a failed create, 600 s.
pub const CREATE_BACKOFF_MAX_US: u64 = 600_000_000;
/// Default: standby enrollments in flight in the zone, 4.
pub const ENROLL_INFLIGHT_MAX: u32 = 4;
/// Default: new attach starts admitted per [`ATTACH_WINDOW_US`], 16.
pub const ATTACH_STARTS_PER_WINDOW: u32 = 16;
/// Default: the window of the attach start rate, 600 s.
pub const ATTACH_WINDOW_US: u64 = 600_000_000;
/// Default: the zone host hold starts above this fraction of the zone's active hosts read lost or unknown, one
/// quarter.
pub const HOST_HOLD: Fraction = Fraction {
    numerator: 1,
    denominator: 4,
};
/// Default: census entries that may name one host, 10, so a host that owns no shard can fill each of its roles.
pub const STANDBYS_PER_HOST_MAX: u32 = HOST_ROLES_MAX;
/// The roles one host holds, owned shards and census entries together, 10: the value an operator writes into a
/// directory's `host_roles_max`.
pub const HOST_ROLES_MAX: u32 = 10;
/// Default: store writes one tick issues, 32.
pub const WRITES_PER_TICK: u32 = 32;
/// Default: mutating provider calls one tick issues, 8.
pub const CALLS_PER_TICK: u32 = 8;

/// `Fraction` is a share of a zone's hosts and keeps both terms as written. [`Fraction::exceeded_by`] tests a host
/// count against it. A [`ZoneBounds`] holds only a fraction with `0 < numerator < denominator`. Index geometry has
/// its own ratio with `usize` terms, `crate::index::Ratio`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fraction {
    pub numerator: u32,
    pub denominator: u32,
}

impl Fraction {
    /// Whether `count` exceeds this fraction of `of`: `count × denominator > of × numerator`, in `u128`. With a zero
    /// denominator it returns `false` for every `count`.
    pub fn exceeded_by(self, count: usize, of: usize) -> bool {
        let scaled = |value: usize, by: u32| (value as u128) * u128::from(by);
        scaled(count, self.denominator) > scaled(of, self.numerator)
    }
}

/// The inputs of the owners' serving bounds, [`Bounds::new`]'s arguments, which the loop's attach rule reads through
/// [`Bounds::pair_cap`]. The times are in the owners' serving-clock unit, which the soak binary's operator inputs
/// give in microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnerBounds {
    pub registrant_max: u32,
    pub retry_max: u32,
    /// Under WINDOW-BELOW-SETTLE, the operator keeps each owner's serving window below
    /// [`ZoneConfig::detach_settle_us`] by the clock-drift margin.
    pub window: u64,
    pub report_deadline: u64,
    /// The device Report period, apart from the host report period.
    pub report_period: u64,
    pub clock_error: u64,
}

/// Whether a deploy controller serves the loop. A deploy controller is the one caller of the loop's deploy phase
/// (`ZoneLoop::open_deploy`, `ZoneLoop::rebuild_deploy`, `ZoneLoop::command`): it keeps the log of the actions the
/// phase's gate admitted and the record of the hosts it moves outside that gate, and hands both to each gate it
/// opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Controller {
    /// The loop runs with its deploy phase closed and reads the hosts under a move as the known empty set.
    /// `ZoneLoop::open_deploy` refuses, and from that refusal the loop reads every host as under a move.
    Absent,
    /// One deploy controller serves the loop. From `ZoneLoop::new` until the deploy gate rebuilds from the
    /// controller's record, the loop reads every host as under a move.
    Serves,
}

/// One zone's reconciler configuration, as an operator writes it. [`ZoneConfig::validate`] turns it into the
/// [`ZoneBounds`] the loop is built with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneConfig {
    pub zone: Zone,
    /// The control plane's availability-zone name: 1 to 63 bytes of ASCII lowercase letters, digits or `-`.
    pub name: String,
    pub owner: OwnerBounds,
    /// Where the zone's fleet directory is read from, an absolute path.
    pub directory: PathBuf,
    /// Whether a deploy controller serves the loop (SERVED in `zone_loop::deploy`).
    pub controller: Controller,
    /// The host report producer's sealing period.
    pub report_period_us: u64,
    pub tick_us: u64,
    pub fresh_periods: u32,
    pub silent_periods: u32,
    pub stopped_dwell_us: u64,
    pub impaired_dwell_us: u64,
    pub absent_ticks: u32,
    pub loss_ticks: u32,
    pub attach_settle_us: u64,
    pub attach_stuck_us: u64,
    /// WINDOW-BELOW-SETTLE requires the operator to set `detach_settle_us` above every zone owner's serving window
    /// (`window_us` of the owner's file, repeated in [`OwnerBounds::window`]) by more than the clock-drift margin.
    /// A takeover's compare-and-swap follows two listings `detach_settle_us` apart that omit the displaced instance
    /// (TAKEOVER-FENCE in `failover::takeover`), and that owner's last Report precedes the first under the rows
    /// DETACH-RELEASE and FENCE-EXCLUSION of `docs/storage-assumptions.md`, so its window ends ahead of the second.
    /// Under a window at or above `detach_settle_us`, a displaced owner whose process outlives its detach can reply
    /// inside that window after its successor's first acknowledgement.
    pub detach_settle_us: u64,
    /// The longest time one attachment debt charges its host (ATTACH-DEBT in `zone_loop::plan`). It must exceed
    /// `detach_settle_us`; [`debt_max_default`] derives the default from that value.
    pub debt_max_us: u64,
    pub enroll_stuck_us: u64,
    pub create_settle_us: u64,
    pub standby_target_us: u64,
    pub replacements_inflight_max: u32,
    pub create_attempts_max: u32,
    pub create_backoff_us: u64,
    pub create_backoff_max_us: u64,
    pub enroll_inflight_max: u32,
    pub attach_starts_per_window: u32,
    pub attach_window_us: u64,
    pub host_hold: Fraction,
    pub standbys_per_host_max: u32,
    /// The census admission limit (POPULATION-CAP in `failover::standbys`): the census adds a shard only while it
    /// lists fewer than this many. A census that already lists more keeps its entries.
    pub population_cap: usize,
    /// The store-writing steps one actuation makes (ONE-ATTEMPT in `zone_loop::actuate`). A step counts once
    /// whatever number of store writes its `Reconciler` call issues; a replacement's flip with the retirement of the
    /// displaced volume issues several. The retry of a displaced volume's retirement spends one unit each.
    /// A correlated hold's write spends a unit when one is left and proceeds at zero. The loss fence's barrier
    /// write-backs spend none: at most four store writes on one `Replace` step, which change no field.
    pub writes_per_tick: u32,
    /// The attach requests, detach requests and replacement creates one actuation sends (ONE-ATTEMPT in
    /// `zone_loop::actuate`). Validation requires it above `enroll_inflight_max`: the attach and detach steps
    /// leave one call of a tick to a `Replace` step the survey reads able to send one (CALL-ROTATION in
    /// `zone_loop::actuate`),
    /// and the calls that remain number at least the enrollments that hold an in-flight unit. A named standby
    /// whose first attach request is `attach_stuck_us` old holds no unit and still takes one request each settle
    /// time, from those calls.
    pub calls_per_tick: u32,
    /// [`ZoneConfig::defaults`] sets `unfenced_exit` to `None`.
    pub unfenced_exit: Option<OperatorRelease>,
}

/// A configuration value [`ConfigRefusal`] names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    ReportPeriodUs,
    TickUs,
    FreshPeriods,
    SilentPeriods,
    StoppedDwellUs,
    ImpairedDwellUs,
    AbsentTicks,
    LossTicks,
    AttachSettleUs,
    AttachStuckUs,
    DetachSettleUs,
    DebtMaxUs,
    EnrollStuckUs,
    CreateSettleUs,
    StandbyTargetUs,
    ReplacementsInflightMax,
    CreateAttemptsMax,
    CreateBackoffUs,
    CreateBackoffMaxUs,
    EnrollInflightMax,
    AttachStartsPerWindow,
    AttachWindowUs,
    HostHold,
    StandbysPerHostMax,
    PopulationCap,
    WritesPerTick,
    CallsPerTick,
}

impl fmt::Display for Field {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ReportPeriodUs => "report_period_us",
            Self::TickUs => "tick_us",
            Self::FreshPeriods => "fresh_periods",
            Self::SilentPeriods => "silent_periods",
            Self::StoppedDwellUs => "stopped_dwell_us",
            Self::ImpairedDwellUs => "impaired_dwell_us",
            Self::AbsentTicks => "absent_ticks",
            Self::LossTicks => "loss_ticks",
            Self::AttachSettleUs => "attach_settle_us",
            Self::AttachStuckUs => "attach_stuck_us",
            Self::DetachSettleUs => "detach_settle_us",
            Self::DebtMaxUs => "debt_max_us",
            Self::EnrollStuckUs => "enroll_stuck_us",
            Self::CreateSettleUs => "create_settle_us",
            Self::StandbyTargetUs => "standby_target_us",
            Self::ReplacementsInflightMax => "replacements_inflight_max",
            Self::CreateAttemptsMax => "create_attempts_max",
            Self::CreateBackoffUs => "create_backoff_us",
            Self::CreateBackoffMaxUs => "create_backoff_max_us",
            Self::EnrollInflightMax => "enroll_inflight_max",
            Self::AttachStartsPerWindow => "attach_starts_per_window",
            Self::AttachWindowUs => "attach_window_us",
            Self::HostHold => "host_hold",
            Self::StandbysPerHostMax => "standbys_per_host_max",
            Self::PopulationCap => "population_cap",
            Self::WritesPerTick => "writes_per_tick",
            Self::CallsPerTick => "calls_per_tick",
        })
    }
}

/// The first check [`ZoneConfig::validate`] failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigRefusal {
    /// The zone name is empty, longer than 63 bytes or holds a byte other than an ASCII lowercase letter, a digit or
    /// `-`.
    Name,
    /// The directory path is not absolute.
    Directory,
    /// The value is zero; for [`Field::HostHold`], either term of the fraction.
    Zero(Field),
    /// The owners' bounds refuse.
    Bounds(BoundsError),
    /// Validation requires [`Bounds::pair_cap`] of 3 or more, so the replacement can pair while the owner and a lost
    /// named standby still hold two recorded pairs.
    PairCap,
    /// `fresh_periods` is below 2, so one late report would read as not reporting.
    FreshPeriods,
    /// `silent_periods` is not above `fresh_periods`.
    SilentPeriods,
    /// `loss_ticks` is below 2, so one observation of state `error` would make a volume lost.
    LossTicks,
    /// Validation returns `TickFloor` when `tick_us` falls below its tick floor, [`TICK_FLOOR_US`] for
    /// [`ZoneConfig::validate`].
    TickFloor,
    /// `tick_us` is above `report_period_us`, so the loop would read a host's reports less often than the host
    /// seals them.
    Tick,
    /// Validation returns `ReportPeriod` when `report_period_us` is at or below its floor,
    /// [`REPORT_PERIOD_FLOOR_US`] for [`ZoneConfig::validate`].
    ReportPeriod,
    /// The named time is at or above `standby_target_us`. For [`Field::StoppedDwellUs`], [`Field::ImpairedDwellUs`],
    /// [`Field::DetachSettleUs`] and [`Field::CreateSettleUs`] it is the field's value; for [`Field::AbsentTicks`] and
    /// [`Field::LossTicks`] it spans `ticks - 1` intervals of `tick_us`.
    Dwell(Field),
    /// `attach_stuck_us` is not above `attach_settle_us`.
    AttachStuck,
    /// `detach_settle_us` is at most [`DETACH_SETTLE_FLOOR_US`] plus `tick_us`.
    DetachSettle,
    /// `enroll_stuck_us` is at or below [`STANDBY_WAIT_US`] in [`ZoneConfig::validate`].
    EnrollStuck,
    /// `detach_settle_us × FENCE_PERIODS` does not fit `u64`, so the fence's working bound has no value.
    FenceBound,
    /// WINDOW-BELOW-SETTLE: `owner.window` times `1_000_000 + CLOCK_RATE_PPM` is at or above
    /// [`DETACH_SETTLE_FLOOR_US`] times `1_000_000 - CLOCK_RATE_PPM`, both read as microseconds. A window counted
    /// on a clock that slow lasts at least as long as the floor counted on a clock that fast, and every
    /// `detach_settle_us` that [`ZoneConfig::validate`] admits is above the floor. The loader of an owner's file
    /// refuses the same window by the same comparison (`window_reaches`), so each owner whose file states it
    /// would refuse its start.
    WindowFloor,
    /// `debt_max_us <= detach_settle_us`.
    DebtMax,
    /// `create_backoff_max_us` is below `create_backoff_us`.
    Backoff,
    /// `create_attempts_max` is `u32::MAX`; incrementing a `u32` attempt counter at that limit overflows.
    CreateAttempts,
    /// The host hold fraction is at or above one.
    HostHold,
    /// `population_cap` is above [`MAX_SLOTS`], which no census can hold.
    PopulationCap,
    /// `calls_per_tick` is not above `enroll_inflight_max`, so the call a tick keeps for a replacement's create
    /// or attach request would leave the enrollments in flight fewer calls than they number.
    Calls,
    /// A window `periods × report_period_us` does not fit `u64`.
    Overflow,
    /// The silent window `silent_periods × report_period_us` is at or above `standby_target_us`. If a host's report
    /// stays unchanged from the start of its tracking, the standby target arrives at or before the end of the silent
    /// window.
    Silence,
}

/// The requirement of the failed check: each field of it between backquotes, as a configuration file spells
/// it, each fixed bound by its value, and no value of the configuration. Two arms state no requirement:
/// `Bounds(Zero(..))` and `Bounds(Overflow)` print `` `owner` refused: `` and the nested refusal's name, as
/// `Zero(Window)`, which names the record `owner`, no field of it as the file spells it, and no bound.
/// `Bounds(WindowTooShort { .. })` carries the window it judged and prints none of its numbers.
impl fmt::Display for ConfigRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name => f.write_str(
                "`name` must be 1 to 63 bytes of ASCII lowercase letters, digits and `-`",
            ),
            Self::Directory => f.write_str("`directory` must be an absolute path"),
            Self::Zero(Field::HostHold) => f.write_str("both terms of `host_hold` must be above 0"),
            Self::Zero(field) => write!(f, "`{field}` must be above 0"),
            Self::Bounds(BoundsError::WindowTooShort { .. }) => f.write_str(
                "`owner.window` must be above the larger of `owner.report_period` and `owner.report_deadline`, \
                 plus `owner.report_deadline` plus `owner.clock_error`",
            ),
            Self::Bounds(error @ (BoundsError::Zero(_) | BoundsError::Overflow)) => {
                write!(f, "`owner` refused: {error:?}")
            }
            Self::PairCap => f.write_str("`owner.registrant_max` must be 3 or more"),
            Self::FreshPeriods => f.write_str("`fresh_periods` must be 2 or more"),
            Self::SilentPeriods => f.write_str("`silent_periods` must be above `fresh_periods`"),
            Self::LossTicks => f.write_str("`loss_ticks` must be 2 or more"),
            Self::TickFloor => write!(f, "`tick_us` must be at least {TICK_FLOOR_US}"),
            Self::Tick => f.write_str("`tick_us` must be at most `report_period_us`"),
            Self::ReportPeriod => write!(
                f,
                "`report_period_us` must be above {REPORT_PERIOD_FLOOR_US}"
            ),
            Self::Dwell(field @ (Field::AbsentTicks | Field::LossTicks)) => write!(
                f,
                "`{field}` less one, times `tick_us`, must be below `standby_target_us`"
            ),
            Self::Dwell(field) => write!(f, "`{field}` must be below `standby_target_us`"),
            Self::AttachStuck => f.write_str("`attach_stuck_us` must be above `attach_settle_us`"),
            Self::DetachSettle => write!(
                f,
                "`detach_settle_us` must be above {DETACH_SETTLE_FLOOR_US} plus `tick_us`"
            ),
            Self::EnrollStuck => write!(f, "`enroll_stuck_us` must be above {STANDBY_WAIT_US}"),
            Self::FenceBound => write!(
                f,
                "`detach_settle_us` times {FENCE_PERIODS} must fit 64 bits"
            ),
            Self::WindowFloor => write!(
                f,
                "`owner.window` times {} must be below {DETACH_SETTLE_FLOOR_US} times {}: lower each owner's \
                 window and `owner.window` with it, and keep it above the larger of `owner.report_period` and \
                 `owner.report_deadline`, plus `owner.report_deadline` plus `owner.clock_error`; where no window \
                 holds both, first lower the larger of `owner.report_deadline` and `owner.report_period`, the \
                 deadline where they are equal, and `owner.clock_error` where the sum still leaves no window, at \
                 each owner as well",
                1_000_000 + CLOCK_RATE_PPM,
                1_000_000 - CLOCK_RATE_PPM
            ),
            Self::DebtMax => f.write_str("`debt_max_us` must be above `detach_settle_us`"),
            Self::Backoff => {
                f.write_str("`create_backoff_max_us` must be at least `create_backoff_us`")
            }
            Self::CreateAttempts => {
                write!(f, "`create_attempts_max` must be below {}", u32::MAX)
            }
            Self::HostHold => f.write_str("`host_hold` must be below 1"),
            Self::PopulationCap => write!(f, "`population_cap` must be at most {MAX_SLOTS}"),
            Self::Calls => f.write_str("`calls_per_tick` must be above `enroll_inflight_max`"),
            Self::Overflow => f.write_str(
                "`fresh_periods` and `silent_periods`, each times `report_period_us`, must fit 64 bits",
            ),
            Self::Silence => f.write_str(
                "`silent_periods` times `report_period_us` must be below `standby_target_us`",
            ),
        }
    }
}

/// The warning [`ZoneBounds::cap_below_shards`] returns: the census cap and the larger shard count of the zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CapBelowShards {
    pub cap: usize,
    pub shards: usize,
}

/// A validated [`ZoneConfig`] and the owners' [`Bounds`] it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneBounds {
    config: ZoneConfig,
    bounds: Bounds,
    fresh_us: u64,
    silent_us: u64,
    fence_us: u64,
}

pub(crate) fn window_reaches(window_us: u64, settle_us: u64) -> bool {
    // Each product of two `u64` values fits `u128`.
    let rated = |us: u64, rate_ppm: u64| u128::from(us) * u128::from(rate_ppm);
    let (slowest, fastest) = (1_000_000 + CLOCK_RATE_PPM, 1_000_000 - CLOCK_RATE_PPM);
    rated(window_us, slowest) >= rated(settle_us, fastest)
}

impl ZoneConfig {
    /// The configuration of `zone` named `name` serving `shards` shards, with the owners' bounds `owner`, the
    /// directory at `directory`, the host report period `report_period_us`
    /// and `controller`, which states whether a deploy controller serves the loop. The census cap defaults to
    /// `shards`.
    ///
    /// With the timer defaults, [`ZoneConfig::validate`] accepts only `shards` from 1 to [`MAX_SLOTS`] and a report
    /// period from [`TICK_US`] to below [`STANDBY_TARGET_US`] / [`SILENT_PERIODS`], 10 s to under 100 s. These are
    /// necessary conditions: the name, directory and owner bounds must also pass.
    pub fn defaults(
        zone: Zone,
        name: String,
        shards: usize,
        owner: OwnerBounds,
        directory: PathBuf,
        report_period_us: u64,
        controller: Controller,
    ) -> Self {
        Self {
            zone,
            name,
            owner,
            directory,
            controller,
            report_period_us,
            tick_us: TICK_US,
            fresh_periods: FRESH_PERIODS,
            silent_periods: SILENT_PERIODS,
            stopped_dwell_us: STOPPED_DWELL_US,
            impaired_dwell_us: IMPAIRED_DWELL_US,
            absent_ticks: ABSENT_TICKS,
            loss_ticks: LOSS_TICKS,
            attach_settle_us: ATTACH_SETTLE_US,
            attach_stuck_us: ATTACH_STUCK_US,
            detach_settle_us: DETACH_SETTLE_US,
            debt_max_us: DEBT_MAX_US,
            enroll_stuck_us: ENROLL_STUCK_US,
            create_settle_us: CREATE_SETTLE_US,
            standby_target_us: STANDBY_TARGET_US,
            replacements_inflight_max: REPLACEMENTS_INFLIGHT_MAX,
            create_attempts_max: CREATE_ATTEMPTS_MAX,
            create_backoff_us: CREATE_BACKOFF_US,
            create_backoff_max_us: CREATE_BACKOFF_MAX_US,
            enroll_inflight_max: ENROLL_INFLIGHT_MAX,
            attach_starts_per_window: ATTACH_STARTS_PER_WINDOW,
            attach_window_us: ATTACH_WINDOW_US,
            host_hold: HOST_HOLD,
            standbys_per_host_max: STANDBYS_PER_HOST_MAX,
            population_cap: shards,
            writes_per_tick: WRITES_PER_TICK,
            calls_per_tick: CALLS_PER_TICK,
            unfenced_exit: None,
        }
    }

    /// `first_zero` returns the first [`Field`] in declaration order whose value is zero; [`Field::HostHold`]
    /// qualifies when either term is zero. The pattern names every `ZoneConfig` field, the unchecked ones as `_`, so
    /// a new `ZoneConfig` field requires a matching entry in the pattern.
    fn first_zero(&self) -> Option<Field> {
        let Self {
            zone: _,
            name: _,
            owner: _,
            directory: _,
            controller: _,
            report_period_us,
            tick_us,
            fresh_periods,
            silent_periods,
            stopped_dwell_us,
            impaired_dwell_us,
            absent_ticks,
            loss_ticks,
            attach_settle_us,
            attach_stuck_us,
            detach_settle_us,
            debt_max_us,
            enroll_stuck_us,
            create_settle_us,
            standby_target_us,
            replacements_inflight_max,
            create_attempts_max,
            create_backoff_us,
            create_backoff_max_us,
            enroll_inflight_max,
            attach_starts_per_window,
            attach_window_us,
            host_hold,
            standbys_per_host_max,
            population_cap,
            writes_per_tick,
            calls_per_tick,
            unfenced_exit: _,
        } = *self;
        [
            (report_period_us == 0, Field::ReportPeriodUs),
            (tick_us == 0, Field::TickUs),
            (fresh_periods == 0, Field::FreshPeriods),
            (silent_periods == 0, Field::SilentPeriods),
            (stopped_dwell_us == 0, Field::StoppedDwellUs),
            (impaired_dwell_us == 0, Field::ImpairedDwellUs),
            (absent_ticks == 0, Field::AbsentTicks),
            (loss_ticks == 0, Field::LossTicks),
            (attach_settle_us == 0, Field::AttachSettleUs),
            (attach_stuck_us == 0, Field::AttachStuckUs),
            (detach_settle_us == 0, Field::DetachSettleUs),
            (debt_max_us == 0, Field::DebtMaxUs),
            (enroll_stuck_us == 0, Field::EnrollStuckUs),
            (create_settle_us == 0, Field::CreateSettleUs),
            (standby_target_us == 0, Field::StandbyTargetUs),
            (
                replacements_inflight_max == 0,
                Field::ReplacementsInflightMax,
            ),
            (create_attempts_max == 0, Field::CreateAttemptsMax),
            (create_backoff_us == 0, Field::CreateBackoffUs),
            (create_backoff_max_us == 0, Field::CreateBackoffMaxUs),
            (enroll_inflight_max == 0, Field::EnrollInflightMax),
            (attach_starts_per_window == 0, Field::AttachStartsPerWindow),
            (attach_window_us == 0, Field::AttachWindowUs),
            (
                host_hold.numerator == 0 || host_hold.denominator == 0,
                Field::HostHold,
            ),
            (standbys_per_host_max == 0, Field::StandbysPerHostMax),
            (population_cap == 0, Field::PopulationCap),
            (writes_per_tick == 0, Field::WritesPerTick),
            (calls_per_tick == 0, Field::CallsPerTick),
        ]
        .into_iter()
        .find_map(|(zero, field)| zero.then_some(field))
    }

    /// The bounds this configuration names.
    ///
    /// # Errors
    ///
    /// The first failed check, in order: [`ConfigRefusal::Name`], [`ConfigRefusal::Directory`], a zero value in
    /// [`Field`] order, the owners' [`ConfigRefusal::Bounds`], [`ConfigRefusal::PairCap`], then [`ConfigRefusal::FreshPeriods`],
    /// [`ConfigRefusal::SilentPeriods`], [`ConfigRefusal::LossTicks`], [`ConfigRefusal::TickFloor`],
    /// [`ConfigRefusal::ReportPeriod`], [`ConfigRefusal::Tick`],
    /// [`ConfigRefusal::Dwell`] when any dwell (checked in stopped, impaired, absence, loss order) is at or above
    /// `standby_target_us`, [`ConfigRefusal::AttachStuck`], [`ConfigRefusal::DetachSettle`],
    /// [`ConfigRefusal::FenceBound`], [`ConfigRefusal::WindowFloor`], [`ConfigRefusal::DebtMax`],
    /// [`ConfigRefusal::Backoff`],
    /// [`ConfigRefusal::CreateAttempts`], [`ConfigRefusal::HostHold`],
    /// [`ConfigRefusal::PopulationCap`], [`ConfigRefusal::Calls`], [`ConfigRefusal::Overflow`],
    /// [`ConfigRefusal::Silence`], [`ConfigRefusal::Dwell`] when either `detach_settle_us` or `create_settle_us` is
    /// at or above `standby_target_us`, and [`ConfigRefusal::EnrollStuck`]. The relations with
    /// `standby_target_us` are necessary conditions on the timers at one listing per tick; the target also has to
    /// cover attach, enrollment and designation time, which `validate` leaves to the operator.
    pub fn validate(self) -> Result<ZoneBounds, ConfigRefusal> {
        let floor_us = DETACH_SETTLE_FLOOR_US.saturating_add(self.tick_us);
        self.validated(
            floor_us,
            TICK_FLOOR_US,
            REPORT_PERIOD_FLOOR_US,
            STANDBY_WAIT_US,
        )
    }

    /// [`ZoneConfig::validate`] with `floor_us` in place of [`DETACH_SETTLE_FLOOR_US`], for a harness whose owners'
    /// duty periods (`host::duties::Periods::new`) hold a listing for less than `floor_us`. WINDOW-BELOW-SETTLE: a
    /// settle time that this floor admits can be shorter than a window that the production floor admits, so the
    /// window is held to the settle time itself, with [`ConfigRefusal::WindowFloor`].
    #[cfg(test)]
    pub(crate) fn validate_under_settle_floor(
        self,
        floor_us: u64,
    ) -> Result<ZoneBounds, ConfigRefusal> {
        let reaches = window_reaches(self.owner.window, self.detach_settle_us);
        let bounds = self.validated(floor_us, 1, 0, 0)?;
        (!reaches)
            .then_some(bounds)
            .ok_or(ConfigRefusal::WindowFloor)
    }

    /// The checks of [`ZoneConfig::validate`], with `floor_us` the value `detach_settle_us` must exceed.
    /// `validated` returns [`ConfigRefusal::TickFloor`] when `tick_us < tick_floor_us`.
    fn validated(
        self,
        floor_us: u64,
        tick_floor_us: u64,
        period_floor_us: u64,
        enroll_floor_us: u64,
    ) -> Result<ZoneBounds, ConfigRefusal> {
        if !is_az(&self.name) {
            return Err(ConfigRefusal::Name);
        }
        if !self.directory.is_absolute() {
            return Err(ConfigRefusal::Directory);
        }
        if let Some(field) = self.first_zero() {
            return Err(ConfigRefusal::Zero(field));
        }
        let o = self.owner;
        let bounds = Bounds::new(
            o.registrant_max,
            o.retry_max,
            o.window,
            o.report_deadline,
            o.report_period,
            o.clock_error,
        )
        .map_err(ConfigRefusal::Bounds)?;
        if bounds.pair_cap() < PAIR_CAP_MIN {
            return Err(ConfigRefusal::PairCap);
        }
        if self.fresh_periods < 2 {
            return Err(ConfigRefusal::FreshPeriods);
        }
        if self.silent_periods <= self.fresh_periods {
            return Err(ConfigRefusal::SilentPeriods);
        }
        if self.loss_ticks < 2 {
            return Err(ConfigRefusal::LossTicks);
        }
        if self.tick_us < tick_floor_us {
            return Err(ConfigRefusal::TickFloor);
        }
        if self.report_period_us <= period_floor_us {
            return Err(ConfigRefusal::ReportPeriod);
        }
        if self.tick_us > self.report_period_us {
            return Err(ConfigRefusal::Tick);
        }
        let span = |ticks: u32| u64::from(ticks - 1).saturating_mul(self.tick_us);
        let dwells = [
            (self.stopped_dwell_us, Field::StoppedDwellUs),
            (self.impaired_dwell_us, Field::ImpairedDwellUs),
            (span(self.absent_ticks), Field::AbsentTicks),
            (span(self.loss_ticks), Field::LossTicks),
        ];
        if let Some((_, field)) = dwells
            .into_iter()
            .find(|(dwell, _)| *dwell >= self.standby_target_us)
        {
            return Err(ConfigRefusal::Dwell(field));
        }
        if self.attach_stuck_us <= self.attach_settle_us {
            return Err(ConfigRefusal::AttachStuck);
        }
        if self.detach_settle_us <= floor_us {
            return Err(ConfigRefusal::DetachSettle);
        }
        let fence_us = (self.detach_settle_us)
            .checked_mul(FENCE_PERIODS)
            .ok_or(ConfigRefusal::FenceBound)?;
        if window_reaches(o.window, DETACH_SETTLE_FLOOR_US) {
            return Err(ConfigRefusal::WindowFloor);
        }
        if self.debt_max_us <= self.detach_settle_us {
            return Err(ConfigRefusal::DebtMax);
        }
        if self.create_backoff_max_us < self.create_backoff_us {
            return Err(ConfigRefusal::Backoff);
        }
        if self.create_attempts_max == u32::MAX {
            return Err(ConfigRefusal::CreateAttempts);
        }
        if self.host_hold.numerator >= self.host_hold.denominator {
            return Err(ConfigRefusal::HostHold);
        }
        if self.population_cap > MAX_SLOTS {
            return Err(ConfigRefusal::PopulationCap);
        }
        if self.calls_per_tick <= self.enroll_inflight_max {
            return Err(ConfigRefusal::Calls);
        }
        let window = |periods: u32| {
            self.report_period_us
                .checked_mul(periods.into())
                .ok_or(ConfigRefusal::Overflow)
        };
        let (fresh_us, silent_us) = (window(self.fresh_periods)?, window(self.silent_periods)?);
        if silent_us >= self.standby_target_us {
            return Err(ConfigRefusal::Silence);
        }
        let settles = [
            (self.detach_settle_us, Field::DetachSettleUs),
            (self.create_settle_us, Field::CreateSettleUs),
        ];
        if let Some((_, field)) = settles
            .into_iter()
            .find(|(settle, _)| *settle >= self.standby_target_us)
        {
            return Err(ConfigRefusal::Dwell(field));
        }
        if self.enroll_stuck_us <= enroll_floor_us {
            return Err(ConfigRefusal::EnrollStuck);
        }
        Ok(ZoneBounds {
            config: self,
            bounds,
            fresh_us,
            silent_us,
            fence_us,
        })
    }
}

impl ZoneBounds {
    pub fn config(&self) -> &ZoneConfig {
        &self.config
    }

    pub(crate) fn unfenced_exit(&self) -> Option<&OperatorRelease> {
        (self.config.unfenced_exit.as_ref()).filter(|_| causes_written())
    }

    /// These bounds with `calls_per_tick` set to `calls`, any value above zero: the budget tests run a tick's calls
    /// at or below the enrollments in flight, which [`ZoneConfig::validate`] refuses.
    #[cfg(test)]
    pub(crate) fn with_calls(mut self, calls: u32) -> Self {
        assert!(calls > 0);
        self.config.calls_per_tick = calls;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_writes(mut self, writes: u32) -> Self {
        self.config.writes_per_tick = writes;
        self
    }

    #[cfg(test)]
    pub(crate) fn spent(mut self) -> Self {
        self.config.writes_per_tick = 0;
        self.config.calls_per_tick = 0;
        self
    }

    #[cfg(test)]
    pub(crate) fn uncalled(mut self) -> Self {
        self.config.calls_per_tick = 0;
        self
    }

    #[cfg(test)]
    pub(crate) fn served(mut self) -> Self {
        self.config.controller = Controller::Serves;
        self
    }

    /// The owners' serving bounds.
    pub fn bounds(&self) -> &Bounds {
        &self.bounds
    }

    pub fn fresh_us(&self) -> u64 {
        self.fresh_us
    }

    pub fn silent_us(&self) -> u64 {
        self.silent_us
    }

    pub fn standby_silent_us(&self) -> u64 {
        STANDBY_WAIT_US.saturating_add(self.fresh_us)
    }

    pub fn nomination_due_us(&self) -> u64 {
        (self.silent_us.saturating_mul(2)).saturating_add(self.fresh_us)
    }

    /// The fence's working bound, `FENCE_PERIODS × detach_settle_us`, which fits `u64` by
    /// [`ConfigRefusal::FenceBound`].
    pub fn fence_us(&self) -> u64 {
        self.fence_us
    }

    /// The takeover's bound, `fence_us + silent_us`. A nomination holds its standby's place for this span, counted
    /// from the slot's failure (`unlisted_standby` in `zone_loop::plan`) or from the first survey that read the
    /// standby's takeover waiting (`ZoneLoop::silent`).
    pub fn takeover_us(&self) -> u64 {
        self.fence_us.saturating_add(self.silent_us)
    }

    pub fn unserved_us(&self) -> u64 {
        let silences = self.silent_us.saturating_mul(2);
        STANDBY_WAIT_US
            .saturating_add(self.fence_us)
            .saturating_add(silences)
    }

    /// For a directory of the configuration's zone, `cap_below_shards` returns the census cap and the shard count
    /// when the cap is below the shard count. For a directory of another zone it returns `None`.
    pub fn cap_below_shards<P>(&self, directory: &Directory<P>) -> Option<CapBelowShards> {
        if directory.zone() != self.config.zone {
            return None;
        }
        let (cap, shards) = (self.config.population_cap, directory.shards().len());
        (cap < shards).then_some(CapBelowShards { cap, shards })
    }
}
