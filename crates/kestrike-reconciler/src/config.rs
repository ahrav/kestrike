//! The service configuration file: one JSON object holding the service's own fields (the state directory, the AWS
//! region, the store table, the listing page bound, the status writer and its key file) beside the fields of
//! `zone_loop::config::ZoneConfig`. Each `ZoneConfig` timer and limit is optional: an absent one takes its owner
//! default, a present one must hold a value of its type (`null` is refused), and the census cap defaults to the
//! directory's shard count at load. An absent `debt_max_us` is `debt_max_default` of the `detach_settle_us` in
//! force. [`load`] rejects unknown fields, reads the
//! directory file and the status key file the configuration names, builds the zone listings over the configured
//! region, and returns the first failed check, so a [`Service`] exists only for a configuration whose every file
//! and value passed. The service reads this file and the status key file once, at its start.

use std::fmt;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};

use kestrike::failover::bounds::{BoundsError, Parameter};
use kestrike::failover::records::{Host, LayoutRefusal};
use kestrike::failover::report::status::StatusKey;
use kestrike::failover::standbys::{MAX_SLOTS, Zone};
use kestrike::failover::zone_loop::config::{
    ConfigRefusal, Controller, DETACH_SETTLE_FLOOR_US, FENCE_PERIODS, Field, Fraction, OwnerBounds,
    ZoneBounds, ZoneConfig, debt_max_default,
};
use serde::Deserialize;

use crate::directory::{self, DirectoryError, LayoutFile, Object};
use crate::file::{self, Access, FileError};

pub const FORMAT: u32 = 1;
pub const LIMIT: u64 = 64 << 10;

/// A validated configuration with the status key it names.
pub struct Service {
    /// The state directory, an absolute path.
    pub(crate) state: PathBuf,
    /// The store client's endpoint and limits in the configured region.
    pub(crate) dynamodb: kestrike_aws::Config,
    /// The EC2 clients' endpoint and limits in the configured region.
    pub(crate) ec2: kestrike_aws::Config,
    /// The store's DynamoDB table name: 3 to 255 ASCII letters, digits, `_`, `-` or `.`.
    pub(crate) table: String,
    /// The page bound of each describe action of a zone listing, `kestrike_aws::ec2::ZoneListing::new`'s
    /// `pages`.
    pub(crate) pages: NonZeroU16,
    /// The host number the reconciler status names as its writer.
    pub(crate) writer: Host,
    /// The key derived from the reconciler key the status key file holds.
    pub(crate) status_key: StatusKey,
    /// The validated zone configuration; its `directory` is the fleet directory file's path.
    pub(crate) bounds: ZoneBounds,
}

impl Service {
    /// The state directory, an absolute path.
    pub fn state(&self) -> &Path {
        &self.state
    }

    /// The validated zone configuration.
    pub fn bounds(&self) -> &ZoneBounds {
        &self.bounds
    }
}

#[derive(Debug)]
pub enum ConfigError {
    File(FileError),
    /// A JSON parse or shape error; the message names the line, the column and, for an unknown or missing field,
    /// its name.
    Syntax(String),
    Format(u32),
    /// The named field's value is outside its type.
    Value(&'static str),
    Directory(DirectoryError),
    /// The directory lists another zone than the configuration.
    DirectoryZone {
        config: Zone,
        directory: Zone,
    },
    /// The diagnostic lists the fields the failed zone check read, using their configuration file names and
    /// effective values.
    Zone(ConfigRefusal, String),
    StatusKey(FileError),
    /// The status key file holds something other than 64 lowercase hexadecimal digits and an optional newline.
    StatusKeyDigits,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(error) => write!(f, "configuration file: {error}"),
            Self::Syntax(error) => write!(f, "configuration file: {error}"),
            Self::Format(format) => {
                write!(f, "configuration file: format {format}, expected {FORMAT}")
            }
            Self::Value(field) => write!(f, "configuration field {field:?}: invalid value"),
            Self::Directory(error) => write!(f, "directory file: {error}"),
            Self::DirectoryZone { config, directory } => write!(
                f,
                "directory file: zone {}, the configuration's zone is {}",
                directory.0, config.0
            ),
            Self::Zone(refusal, read) => {
                write!(f, "zone configuration refused: {refusal:?}: {read}")
            }
            Self::StatusKey(error) => write!(f, "status key file: {error}"),
            Self::StatusKeyDigits => {
                f.write_str("status key file: expected 64 lowercase hexadecimal digits")
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerFile {
    registrant_max: u32,
    retry_max: u32,
    window: u64,
    report_deadline: u64,
    report_period: u64,
    clock_error: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FractionFile {
    numerator: u32,
    denominator: u32,
}

/// A present optional field: its value decoded as `T`, so an explicit `null` is refused like any other value outside
/// `T`. An absent field takes `#[serde(default)]`'s `None`.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// Declares the file's shape: the required fields, then each optional `ZoneConfig` timer and limit, with the
/// function that writes every optional field present over its default. `limits` destructures `ZoneConfig` whole, so
/// a field added to it compiles only once this list names it or the pattern skips it.
macro_rules! config_file {
    ($($field:ident: $ty:ty),+ $(,)?) => {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ConfigFile {
            #[serde(rename = "format")]
            _format: u32,
            state: PathBuf,
            region: String,
            table: String,
            pages: NonZeroU16,
            writer: u64,
            status_key: PathBuf,
            zone: u16,
            name: String,
            directory: PathBuf,
            report_period_us: u64,
            owner: Object<OwnerFile>,
            replacement: Object<LayoutFile>,
            $(#[serde(default, deserialize_with = "present")] $field: Option<$ty>,)+
            #[serde(default, deserialize_with = "present")]
            host_hold: Option<Object<FractionFile>>,
        }

        impl ConfigFile {
            fn limits(&self, config: &mut ZoneConfig) {
                let ZoneConfig {
                    zone: _,
                    name: _,
                    owner: _,
                    replacement: _,
                    directory: _,
                    controller: _,
                    report_period_us: _,
                    $($field,)+
                    host_hold,
                } = config;
                $(if let Some(value) = self.$field {
                    *$field = value;
                })+
                if let Some(Object(hold)) = &self.host_hold {
                    *host_hold = Fraction {
                        numerator: hold.numerator,
                        denominator: hold.denominator,
                    };
                }
            }
        }
    };
}

config_file! {
    tick_us: u64,
    fresh_periods: u32,
    silent_periods: u32,
    stopped_dwell_us: u64,
    impaired_dwell_us: u64,
    absent_ticks: u32,
    loss_ticks: u32,
    attach_settle_us: u64,
    attach_stuck_us: u64,
    detach_settle_us: u64,
    debt_max_us: u64,
    enroll_stuck_us: u64,
    create_settle_us: u64,
    standby_target_us: u64,
    replacements_inflight_max: u32,
    create_attempts_max: u32,
    create_backoff_us: u64,
    create_backoff_max_us: u64,
    enroll_inflight_max: u32,
    attach_starts_per_window: u32,
    attach_window_us: u64,
    standbys_per_host_max: u32,
    population_cap: usize,
    writes_per_tick: u32,
    calls_per_tick: u32,
}

/// A DynamoDB table name: 3 to 255 bytes of ASCII letters, digits, `_`, `-` and `.`.
fn file_name(field: Field) -> &'static str {
    match field {
        Field::ReportPeriodUs => "report_period_us",
        Field::TickUs => "tick_us",
        Field::FreshPeriods => "fresh_periods",
        Field::SilentPeriods => "silent_periods",
        Field::StoppedDwellUs => "stopped_dwell_us",
        Field::ImpairedDwellUs => "impaired_dwell_us",
        Field::AbsentTicks => "absent_ticks",
        Field::LossTicks => "loss_ticks",
        Field::AttachSettleUs => "attach_settle_us",
        Field::AttachStuckUs => "attach_stuck_us",
        Field::DetachSettleUs => "detach_settle_us",
        Field::DebtMaxUs => "debt_max_us",
        Field::EnrollStuckUs => "enroll_stuck_us",
        Field::CreateSettleUs => "create_settle_us",
        Field::StandbyTargetUs => "standby_target_us",
        Field::ReplacementsInflightMax => "replacements_inflight_max",
        Field::CreateAttemptsMax => "create_attempts_max",
        Field::CreateBackoffUs => "create_backoff_us",
        Field::CreateBackoffMaxUs => "create_backoff_max_us",
        Field::EnrollInflightMax => "enroll_inflight_max",
        Field::AttachStartsPerWindow => "attach_starts_per_window",
        Field::AttachWindowUs => "attach_window_us",
        Field::HostHold => "host_hold",
        Field::StandbysPerHostMax => "standbys_per_host_max",
        Field::PopulationCap => "population_cap",
        Field::WritesPerTick => "writes_per_tick",
        Field::CallsPerTick => "calls_per_tick",
    }
}

fn owner_name(parameter: Parameter) -> &'static str {
    match parameter {
        Parameter::RegistrantMax => "registrant_max",
        Parameter::RetryMax => "retry_max",
        Parameter::Window => "window",
        Parameter::ReportDeadline => "report_deadline",
        Parameter::ReportPeriod => "report_period",
    }
}

/// Lists the failed check's inputs by configuration key and effective value; an absent key shows its default.
fn read_by(refusal: ConfigRefusal, config: &ZoneConfig) -> String {
    let c = config;
    let o = c.owner;
    let target = c.standby_target_us;
    let span = |ticks: u32| u64::from(ticks.saturating_sub(1)).saturating_mul(c.tick_us);
    match refusal {
        ConfigRefusal::Name => format!(
            "name {:?} is not 1 to 63 bytes of lowercase letters, digits and hyphens",
            c.name
        ),
        ConfigRefusal::Directory => format!("directory {:?} is not an absolute path", c.directory),
        ConfigRefusal::Zero(Field::HostHold) => format!(
            "host_hold {}/{} has a zero term",
            c.host_hold.numerator, c.host_hold.denominator
        ),
        ConfigRefusal::Zero(Field::PopulationCap) => {
            "population_cap is 0; an absent population_cap is the directory file's shard count"
                .to_owned()
        }
        ConfigRefusal::Zero(field) => format!("{} is 0", file_name(field)),
        ConfigRefusal::Bounds(BoundsError::Zero(parameter)) => {
            format!("owner.{} is 0", owner_name(parameter))
        }
        ConfigRefusal::Bounds(BoundsError::Overflow) => format!(
            "owner.report_period {} plus owner.report_deadline {} plus owner.clock_error {} does not fit 64 bits",
            o.report_period, o.report_deadline, o.clock_error
        ),
        ConfigRefusal::Bounds(BoundsError::WindowTooShort {
            window,
            needed_above,
        }) => format!(
            "owner.window {window} is not above {needed_above}, the sum of owner.report_period {}, \
             owner.report_deadline {} and owner.clock_error {}",
            o.report_period, o.report_deadline, o.clock_error
        ),
        ConfigRefusal::PairCap => {
            format!("owner.registrant_max {} is below 3", o.registrant_max)
        }
        ConfigRefusal::Layout(LayoutRefusal::TooFewSlots { slots }) => {
            format!("replacement.slots {slots} is below 3")
        }
        ConfigRefusal::Layout(LayoutRefusal::SlotUnits { recorded, required }) => format!(
            "replacement.slot_units {recorded} is not {required}, which replacement.entries {} requires",
            { c.replacement.entries }
        ),
        ConfigRefusal::Layout(LayoutRefusal::BelowFloor { units, floor }) => format!(
            "replacement.units {units} is below {floor}, 9 plus replacement.slots {} times replacement.slot_units {}",
            { c.replacement.slots },
            { c.replacement.slot_units }
        ),
        ConfigRefusal::Layout(LayoutRefusal::NoDeltaBlock { units }) => format!(
            "replacement.units {units} equals 9 plus replacement.slots {} times replacement.slot_units {}, which \
             leaves no delta block",
            { c.replacement.slots },
            { c.replacement.slot_units }
        ),
        ConfigRefusal::Layout(LayoutRefusal::TooWide { units, max }) => {
            format!("replacement.units {units} is above {max}")
        }
        ConfigRefusal::Layout(tag @ LayoutRefusal::Tag { .. }) => format!("replacement: {tag:?}"),
        ConfigRefusal::FreshPeriods => format!("fresh_periods {} is below 2", c.fresh_periods),
        ConfigRefusal::SilentPeriods => format!(
            "silent_periods {} is not above fresh_periods {}",
            c.silent_periods, c.fresh_periods
        ),
        ConfigRefusal::LossTicks => format!("loss_ticks {} is below 2", c.loss_ticks),
        ConfigRefusal::Tick => format!(
            "tick_us {} is above report_period_us {}",
            c.tick_us, c.report_period_us
        ),
        ConfigRefusal::Dwell(Field::StoppedDwellUs) => format!(
            "stopped_dwell_us {} is not below standby_target_us {target}",
            c.stopped_dwell_us
        ),
        ConfigRefusal::Dwell(Field::ImpairedDwellUs) => format!(
            "impaired_dwell_us {} is not below standby_target_us {target}",
            c.impaired_dwell_us
        ),
        ConfigRefusal::Dwell(Field::AbsentTicks) => format!(
            "absent_ticks {} spans {} us at tick_us {}, which is not below standby_target_us {target}",
            c.absent_ticks,
            span(c.absent_ticks),
            c.tick_us
        ),
        ConfigRefusal::Dwell(Field::LossTicks) => format!(
            "loss_ticks {} spans {} us at tick_us {}, which is not below standby_target_us {target}",
            c.loss_ticks,
            span(c.loss_ticks),
            c.tick_us
        ),
        ConfigRefusal::Dwell(field) => format!(
            "{} is not below standby_target_us {target}",
            file_name(field)
        ),
        ConfigRefusal::AttachStuck => format!(
            "attach_stuck_us {} is not above attach_settle_us {}",
            c.attach_stuck_us, c.attach_settle_us
        ),
        ConfigRefusal::DetachSettle => format!(
            "detach_settle_us {} is not above {DETACH_SETTLE_FLOOR_US}",
            c.detach_settle_us
        ),
        ConfigRefusal::FenceBound => format!(
            "detach_settle_us {} times {FENCE_PERIODS} does not fit 64 bits",
            c.detach_settle_us
        ),
        ConfigRefusal::DebtMax => format!(
            "debt_max_us {} is not above detach_settle_us {}",
            c.debt_max_us, c.detach_settle_us
        ),
        ConfigRefusal::Backoff => format!(
            "create_backoff_max_us {} is below create_backoff_us {}",
            c.create_backoff_max_us, c.create_backoff_us
        ),
        ConfigRefusal::CreateAttempts => format!(
            "create_attempts_max {} is not below {}",
            c.create_attempts_max,
            u32::MAX
        ),
        ConfigRefusal::HostHold => format!(
            "host_hold {}/{} is not below one",
            c.host_hold.numerator, c.host_hold.denominator
        ),
        ConfigRefusal::PopulationCap => {
            format!("population_cap {} is above {MAX_SLOTS}", c.population_cap)
        }
        ConfigRefusal::Calls => format!(
            "calls_per_tick {} is not above enroll_inflight_max {}",
            c.calls_per_tick, c.enroll_inflight_max
        ),
        ConfigRefusal::Overflow => format!(
            "report_period_us {} times fresh_periods {} or times silent_periods {} does not fit 64 bits",
            c.report_period_us, c.fresh_periods, c.silent_periods
        ),
        ConfigRefusal::Silence => format!(
            "silent_periods {} times report_period_us {} is not below standby_target_us {target}",
            c.silent_periods, c.report_period_us
        ),
    }
}

fn table_name(name: &str) -> bool {
    (3..=255).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

/// The status key in the file at `path`: the key derived from the reconciler key the file spells.
fn status_key(path: &Path) -> Result<StatusKey, ConfigError> {
    let bytes = file::read(path, 65, Access::Private).map_err(ConfigError::StatusKey)?;
    let digits = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
    let key = std::str::from_utf8(digits)
        .ok()
        .and_then(file::key)
        .ok_or(ConfigError::StatusKeyDigits)?;
    Ok(StatusKey::derive(&key))
}

/// The service the configuration file at `path` describes.
///
/// # Errors
///
/// The first failed check, in order: the file read ([`ConfigError::File`]), the `format` field, read alone
/// ([`ConfigError::Format`], or [`ConfigError::Syntax`] without one), the JSON shape ([`ConfigError::Syntax`]), the
/// `region`, `table`, `state` and `writer` values ([`ConfigError::Value`]), the directory file
/// ([`ConfigError::Directory`]), its zone ([`ConfigError::DirectoryZone`]), `ZoneConfig::validate`
/// ([`ConfigError::Zone`]), the status key file ([`ConfigError::StatusKey`], [`ConfigError::StatusKeyDigits`]),
/// then the zone listings, which refuse a zone `name` that does not extend the region's name in the shape of an AWS
/// zone name ([`ConfigError::Value`] for `name`).
pub fn load(path: &Path) -> Result<Service, ConfigError> {
    let bytes = file::read(path, LIMIT, Access::Readable).map_err(ConfigError::File)?;
    let format = file::format(&bytes).map_err(|error| ConfigError::Syntax(error.to_string()))?;
    if format != FORMAT {
        return Err(ConfigError::Format(format));
    }
    let parsed: ConfigFile =
        serde_json::from_slice(&bytes).map_err(|error| ConfigError::Syntax(error.to_string()))?;
    let config = |service| kestrike_aws::Config::new(service, &parsed.region);
    let (Some(dynamodb), Some(ec2)) = (config(kestrike_aws::DYNAMODB), config(kestrike_aws::EC2))
    else {
        return Err(ConfigError::Value("region"));
    };
    if !table_name(&parsed.table) {
        return Err(ConfigError::Value("table"));
    }
    if !parsed.state.is_absolute() {
        return Err(ConfigError::Value("state"));
    }
    let writer = Host::new(parsed.writer).ok_or(ConfigError::Value("writer"))?;
    let directory = directory::read(&parsed.directory).map_err(ConfigError::Directory)?;
    let zone = Zone(parsed.zone);
    if directory.zone() != zone {
        return Err(ConfigError::DirectoryZone {
            config: zone,
            directory: directory.zone(),
        });
    }
    let Object(o) = &parsed.owner;
    let owner = OwnerBounds {
        registrant_max: o.registrant_max,
        retry_max: o.retry_max,
        window: o.window,
        report_deadline: o.report_deadline,
        report_period: o.report_period,
        clock_error: o.clock_error,
    };
    let replacement = parsed.replacement.0.layout();
    let mut config = ZoneConfig::defaults(
        zone,
        parsed.name.clone(),
        directory.shards().len(),
        owner,
        replacement,
        parsed.directory.clone(),
        parsed.report_period_us,
        // The service opens no deploy phase and no deploy controller calls its loop.
        Controller::Absent,
    );
    parsed.limits(&mut config);
    if parsed.debt_max_us.is_none() {
        config.debt_max_us = debt_max_default(config.detach_settle_us);
    }
    let judged = config.clone();
    let bounds = config
        .validate()
        .map_err(|refusal| ConfigError::Zone(refusal, read_by(refusal, &judged)))?;
    let status_key = status_key(&parsed.status_key)?;
    let service = Service {
        state: parsed.state,
        dynamodb,
        ec2,
        table: parsed.table,
        pages: parsed.pages,
        writer,
        status_key,
        bounds,
    };
    crate::aws::listings(&service).ok_or(ConfigError::Value("name"))?;
    Ok(service)
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
