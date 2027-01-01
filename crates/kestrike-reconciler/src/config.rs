//! The service configuration file: one JSON object holding the service's own fields (the state directory, the AWS
//! region, the store table, the listing page bound, the status writer and its key file) beside the fields of
//! `zone_loop::config::ZoneConfig`. Each `ZoneConfig` timer and limit is optional: an absent one takes its owner
//! default, a present one must hold a value of its type (`null` is refused), and the census cap defaults to the
//! directory's shard count at load. An absent `debt_max_us` is `debt_max_default` of the `detach_settle_us` in
//! force. [`load`] rejects unknown fields, reads the
//! directory file and the status key file the configuration names, builds the zone listings over the configured
//! region, and returns the first failed check, so a [`Service`] exists only for a configuration whose every file
//! and value passed. The service reads this file and the status key file once, at its start. The words that make
//! reads only, `verdict`, `sealed` and `report`, load the same files through [`load_unguarded`]: a [`Service`]
//! keeps the writer and the status key, which `sealed` verifies a status under, and the directory file's path,
//! which `report` reads again for a host's report key, since a `Service` keeps no key of the directory.
//!
//! NO-FILE-VALUE: three refusals of the configuration file print no value that the file gives. A parse error
//! reads as `file::shape`'s text: the kind of a fault with its line and column, or the parser's text for a
//! syntax error and for a field it names. A `format` other than [`FORMAT`] reads as one of two fixed
//! sentences: the one of format 1, which a way back goes by, or a format other than [`FORMAT`], with the
//! file's number left out. A refused zone value reads as the name of its check and the requirement of that
//! check, neither with a number of the file. The rule covers no other text of a line. A printable name of an
//! unknown member is the file's (`file::shape`), the line of an input in the state directory names the
//! `state` path ([`ConfigError::InState`]), the lines on the directory file and on the status key file name
//! the paths the configuration gives, and [`ConfigError::DirectoryZone`] prints both zone numbers. So the
//! opening words of a line do not show that the rest of it is free of the file's text.

use std::fmt;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use kestrike::failover::bounds::{BoundsError, Parameter};
use kestrike::failover::records::Host;
use kestrike::failover::report::status::StatusKey;
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::config::{
    ConfigRefusal, Controller, Field, Fraction, OwnerBounds, TICK_US, ZoneBounds, ZoneConfig,
    debt_max_default,
};
use serde::Deserialize;

use crate::change::Keyed;
use crate::directory::{self, DirectoryError, Object};
use crate::file::{self, Access, FileError};
use crate::state::{LockedState, StateError};

pub const FORMAT: u32 = 2;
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
    /// The count of shards the fleet directory listed when the service loaded it.
    pub(crate) shards: u64,
    pub(crate) capped: bool,
    pub(crate) inputs: [Input; 3],
}

pub(crate) struct Input {
    /// The configuration field that names the file; `None` for the configuration file, the first input.
    field: Option<&'static str>,
    path: PathBuf,
    /// `unread` maps a path-walk failure to the `ConfigError` for this input.
    unread: fn(&Path, FileError) -> ConfigError,
    /// The walk by which [`load`] opened `path`, its directories and its file held open so that their numbers
    /// name them until [`Service::outside`] takes it; `None` behind that call and for a service of
    /// [`load_unguarded`].
    loaded: Mutex<Option<file::Walked>>,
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

    /// `outside` rejects an input that `state`'s directory holds: one whose path passed that directory in
    /// `load` or passes it in this call, by a lookup of any name there, and one whose file is the entry at a
    /// name the service writes there, as a bind mount of that entry or a hard link to it is. It takes the walks
    /// of `load` out of the service, compares all of them ahead of its own, so an input that `load` found there
    /// is refused as such where a walk of this call fails, and closes them on every return.
    pub fn outside(&self, state: &LockedState) -> Result<(), GuardError> {
        let [config, ..] = &self.inputs;
        let unread = |input: &Input, error| {
            let refused = (input.unread)(&input.path, error);
            ConfigError::Lookup(config.path.clone(), Box::new(refused))
        };
        let outside = |input: &Input, walk: &file::Walked| {
            let written = state.writes(walk.file.place()).map_err(GuardError::State)?;
            let passed = walk.passed.iter().any(|held| state.holds(held.place()));
            let refused = ConfigError::InState(input.field, self.state.clone());
            match written || passed {
                true => Err(GuardError::Input(refused)),
                false => Ok(()),
            }
        };
        let taken = self.inputs.each_ref().map(|input| {
            let mut loaded = input.loaded.lock().unwrap_or_else(PoisonError::into_inner);
            loaded.take()
        });
        for (input, walk) in self.inputs.iter().zip(&taken) {
            outside(input, walk.as_ref().ok_or(ConfigError::Unguarded)?)?;
        }
        for input in &self.inputs {
            let walk = file::passed(&input.path).map_err(|error| unread(input, error))?;
            outside(input, &walk)?;
        }
        Ok(())
    }

    pub fn opening(&self) -> String {
        let ZoneConfig { zone, name, .. } = self.bounds.config();
        let (zone, writer) = (zone.0, self.writer.get());
        format!("zone={zone} name={name} writer={writer}; {}", self.times())
    }

    pub fn times(&self) -> String {
        let ZoneConfig {
            owner,
            report_period_us,
            tick_us,
            stopped_dwell_us,
            impaired_dwell_us,
            attach_settle_us,
            attach_stuck_us,
            detach_settle_us,
            debt_max_us,
            enroll_stuck_us,
            create_settle_us,
            standby_target_us,
            create_backoff_us,
            create_backoff_max_us,
            attach_window_us,
            zone: _,
            name: _,
            directory: _,
            controller: _,
            fresh_periods: _,
            silent_periods: _,
            absent_ticks: _,
            loss_ticks: _,
            replacements_inflight_max: _,
            create_attempts_max: _,
            enroll_inflight_max,
            attach_starts_per_window,
            host_hold: _,
            standbys_per_host_max: _,
            population_cap: _,
            writes_per_tick: _,
            calls_per_tick: _,
            unfenced_exit: _,
        } = self.bounds.config();
        let listed = |times: &[(&str, u64)]| {
            let each = times
                .iter()
                .map(|(name, us)| format!("{name}={us} ({})", seconds(*us)));
            Vec::from_iter(each).join(", ")
        };
        let fields = listed(&[
            ("report_period_us", *report_period_us),
            ("tick_us", *tick_us),
            ("stopped_dwell_us", *stopped_dwell_us),
            ("impaired_dwell_us", *impaired_dwell_us),
            ("attach_settle_us", *attach_settle_us),
            ("attach_stuck_us", *attach_stuck_us),
            ("detach_settle_us", *detach_settle_us),
            ("debt_max_us", *debt_max_us),
            ("enroll_stuck_us", *enroll_stuck_us),
            ("create_settle_us", *create_settle_us),
            ("standby_target_us", *standby_target_us),
            ("create_backoff_us", *create_backoff_us),
            ("create_backoff_max_us", *create_backoff_max_us),
            ("attach_window_us", *attach_window_us),
        ]);
        let windows = listed(&[
            ("fresh", self.bounds.fresh_us()),
            ("silent", self.bounds.silent_us()),
            ("fence", self.bounds.fence_us()),
        ]);
        // The start window admits its starts at once and again each time it has passed, so the starts it
        // admits inside the target are its count times the windows that begin inside the target.
        let windows_inside = standby_target_us.div_ceil(*attach_window_us);
        let admitted = u64::from(*attach_starts_per_window).saturating_mul(windows_inside);
        let serves = format!("{} of {}", admitted.min(self.shards), self.shards);
        format!(
            "times in force, in microseconds and in seconds: {fields}; windows: {windows}; limits: \
             enroll_inflight_max={enroll_inflight_max}, attach_starts_per_window={attach_starts_per_window}, \
             serves={serves} shards inside standby_target_us; \
             owner, in the owners' \
             unit: window={}, report_deadline={}, report_period={}, clock_error={}",
            owner.window, owner.report_deadline, owner.report_period, owner.clock_error
        )
    }
}

fn seconds(us: u64) -> String {
    let (whole, fraction) = (us / 1_000_000, us % 1_000_000);
    if fraction == 0 {
        return format!("{whole} s");
    }
    let digits = format!("{fraction:06}");
    format!("{whole}.{} s", digits.trim_end_matches('0'))
}

#[derive(Debug)]
pub enum ConfigError {
    File(FileError),
    /// A JSON parse or shape error in `file::shape`'s text: the line, the column and, for an unknown, missing or
    /// repeated field, its name, and no value of the file.
    Syntax(String),
    /// The file's `format`, another number than [`FORMAT`]. The refusal's text names the format this build
    /// reads and leaves the file's number out, but for a file of format 1, whose fixed sentence a way back
    /// goes by.
    Format(u32),
    /// The named field's value fails the rule that stands behind it, a text of the schema.
    Value(&'static str, &'static str),
    Directory(PathBuf, DirectoryError),
    /// The directory at this path lists no shard under a configuration that states no `population_cap`, whose
    /// census cap is then the directory's shard count.
    Shardless(PathBuf),
    /// The directory lists another zone than the configuration.
    DirectoryZone {
        path: PathBuf,
        config: Zone,
        directory: Zone,
    },
    /// The first check of the zone's values that failed. The refusal's text is the name of the check and its
    /// requirement, and leaves out the numbers a variant carries.
    Zone(ConfigRefusal),
    StatusKey(PathBuf, FileError),
    /// The status key file holds something other than 64 lowercase hexadecimal digits and an optional newline.
    StatusKeyDigits(PathBuf),
    InState(Option<&'static str>, PathBuf),
    /// [`Service::outside`] was given a service that holds no walk of its load.
    Unguarded,
    /// The walk of an input's path failed behind the state directory's lock. It displays as the binary prints
    /// a refusal of the load: the configuration file's path, then the error the load gives for that input.
    Lookup(PathBuf, Box<ConfigError>),
}

#[derive(Debug)]
pub enum GuardError {
    Input(ConfigError),
    State(StateError),
}

impl From<ConfigError> for GuardError {
    fn from(refused: ConfigError) -> Self {
        Self::Input(refused)
    }
}

impl fmt::Display for GuardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(refused) => write!(f, "{refused}"),
            Self::State(error) => write!(f, "{error}"),
        }
    }
}

fn named(
    f: &mut fmt::Formatter<'_>,
    label: &str,
    path: &Path,
    error: &dyn fmt::Display,
) -> fmt::Result {
    match path.is_absolute() {
        true => write!(f, "{label}: {}: {error}", path.display()),
        false => write!(f, "{label}: {error}"),
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(error) => write!(f, "configuration file: {error}"),
            Self::Syntax(error) => write!(f, "configuration file: {error}"),
            Self::Format(format) => match format {
                // Format 1 includes the `replacement` field.
                1 => write!(
                    f,
                    "configuration file: format 1, expected {FORMAT}, which states no `replacement`"
                ),
                _ => write!(f, "configuration file: a format other than {FORMAT}"),
            },
            Self::Value(field, rule) => write!(f, "configuration field {field:?}: {rule}"),
            Self::Directory(path, error) => named(f, "directory file", path, error),
            Self::Shardless(path) => named(f, "directory file", path, &SHARDLESS),
            Self::DirectoryZone {
                path,
                config,
                directory,
            } => write!(
                f,
                "directory file: {}: zone {}, the configuration's zone is {}",
                path.display(),
                directory.0,
                config.0
            ),
            Self::Zone(refusal) => {
                f.write_str("zone configuration refused: ")?;
                kind(refusal, f)?;
                f.write_str(": ")?;
                match refusal {
                    ConfigRefusal::Bounds(error) => owner(f, refusal, error),
                    _ => write!(f, "{refusal}"),
                }
            }
            Self::StatusKey(path, error) => named(f, "status key file", path, error),
            Self::StatusKeyDigits(path) => write!(
                f,
                "status key file: {}: expected 64 lowercase hexadecimal digits",
                path.display()
            ),
            Self::InState(field, state) => {
                match field {
                    Some(field) => write!(f, "configuration field {field:?}: its file")?,
                    None => f.write_str("configuration file: it")?,
                }
                let state = state.display();
                write!(
                    f,
                    " stands in the state directory {state} or is reached through it, which the service \
                     writes"
                )
            }
            Self::Unguarded => f.write_str(
                "the service holds no walk of its inputs from its load: load the configuration again",
            ),
            Self::Lookup(config, error) => write!(f, "{}: {error}", config.display()),
        }
    }
}

/// The rule of a path that the configuration names: the lines that print it stand whole on one line.
const UNBROKEN: &str = "expected a path with no control character";

/// The cause of [`ConfigError::Shardless`], which names the list and the rule and no field that the configuration
/// does not hold.
const SHARDLESS: &str = "`shards` lists no shard, and a configuration with no `population_cap` takes the count \
                         of `shards` as its census cap, which must be above 0";

/// The requirement of the owners' bounds that `error` names, each member as the file spells it under `owner`
/// and with no number of the file: a member that is 0 and a sum past 64 bits read this function's words, and
/// the window that is too short reads the relation that the `Display` of `refusal` states.
fn owner(f: &mut fmt::Formatter<'_>, refusal: &ConfigRefusal, error: &BoundsError) -> fmt::Result {
    const SUM: &str = "the larger of `owner.report_period` and `owner.report_deadline`, plus \
                       `owner.report_deadline` and `owner.clock_error`";
    match *error {
        BoundsError::Zero(parameter) => {
            let member = match parameter {
                Parameter::RegistrantMax => "registrant_max",
                Parameter::RetryMax => "retry_max",
                Parameter::Window => "window",
                Parameter::ReportDeadline => "report_deadline",
                Parameter::ReportPeriod => "report_period",
            };
            write!(f, "`owner.{member}` must be above 0")
        }
        BoundsError::Overflow => write!(f, "{SUM}, must fit 64 bits"),
        BoundsError::WindowTooShort { .. } => write!(f, "{refusal}"),
    }
}

/// Writes the name of `refusal`'s check: the names of its variants and none of the numbers a variant carries.
/// The `Debug` text of the two window refusals prints the window the file gave and the bound or the settle
/// time beside it; every other variant holds names alone and prints as its `Debug` text. The match names
/// every variant, so a new one does not compile until it is placed.
fn kind(refusal: &ConfigRefusal, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match refusal {
        ConfigRefusal::Bounds(BoundsError::WindowTooShort { .. }) => {
            f.write_str("Bounds(WindowTooShort)")
        }
        ConfigRefusal::WindowSettle { .. } => f.write_str("WindowSettle"),
        ConfigRefusal::Bounds(BoundsError::Zero(_) | BoundsError::Overflow)
        | ConfigRefusal::Name
        | ConfigRefusal::Directory
        | ConfigRefusal::Zero(_)
        | ConfigRefusal::PairCap
        | ConfigRefusal::FreshPeriods
        | ConfigRefusal::SilentPeriods
        | ConfigRefusal::LossTicks
        | ConfigRefusal::TickFloor
        | ConfigRefusal::Tick
        | ConfigRefusal::ReportPeriod
        | ConfigRefusal::Dwell(_)
        | ConfigRefusal::AttachStuck
        | ConfigRefusal::DetachSettle
        | ConfigRefusal::EnrollStuck
        | ConfigRefusal::FenceBound
        | ConfigRefusal::DebtMax
        | ConfigRefusal::Backoff
        | ConfigRefusal::CreateAttempts
        | ConfigRefusal::HostHold
        | ConfigRefusal::PopulationCap
        | ConfigRefusal::Calls
        | ConfigRefusal::Overflow
        | ConfigRefusal::Silence => write!(f, "{refusal:?}"),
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
pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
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
            pages: u64,
            writer: u64,
            status_key: PathBuf,
            zone: u16,
            name: String,
            directory: PathBuf,
            report_period_us: u64,
            owner: Object<OwnerFile>,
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
                    directory: _,
                    controller: _,
                    report_period_us: _,
                    $($field,)+
                    host_hold,
                    unfenced_exit: _,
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
fn table_name(name: &str) -> bool {
    (3..=255).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

/// How a loader reads an input file: the bytes, and the read's walk where it made one.
type Reader = fn(&Path, u64, Access) -> Result<(Vec<u8>, Option<file::Walked>), FileError>;

/// `status_key` returns the key derived from the reconciler key the file at `path` spells, with the walk
/// `read` returned for that read.
fn status_key(path: &Path, read: Reader) -> Result<(StatusKey, Option<file::Walked>), ConfigError> {
    let (bytes, passed) = read(path, 65, Access::Private)
        .map_err(|error| ConfigError::StatusKey(path.to_owned(), error))?;
    let digits = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
    let key = std::str::from_utf8(digits)
        .ok()
        .and_then(file::key)
        .ok_or_else(|| ConfigError::StatusKeyDigits(path.to_owned()))?;
    Ok((StatusKey::derive(&key), passed))
}

/// The configuration that `bytes` hold, with the page bound its `pages` states: the parse that [`load`] and
/// [`target`] share, so each refuses what this parse refuses. The checks of [`load`] behind the parse are its
/// own: a `writer` of 0 passes [`target`] and fails [`load`].
fn parse(bytes: &[u8]) -> Result<(ConfigFile, NonZeroU16), ConfigError> {
    let syntax = |error| ConfigError::Syntax(file::shape(&error, true));
    let format = file::format(bytes).map_err(syntax)?;
    if format != FORMAT {
        return Err(ConfigError::Format(format));
    }
    let parsed: ConfigFile = serde_json::from_slice(bytes).map_err(syntax)?;
    let pages = u16::try_from(parsed.pages).ok().and_then(NonZeroU16::new);
    let rule = "expected a whole number from 1 to 65535";
    let pages = pages.ok_or(ConfigError::Value("pages", rule))?;
    Ok((parsed, pages))
}

#[derive(Debug)]
pub struct Target {
    pub zone: Zone,
    pub directory: PathBuf,
    pub state: PathBuf,
    pub capped: bool,
    pub tick_us: u64,
}

/// `target` can return the configured `directory` path even when that path is unreadable.
///
/// # Errors
///
/// Like [`load`], `target` propagates errors from parsing the entire `ConfigFile`, including fields other than
/// `zone` and `directory`.
pub fn target(path: &Path) -> Result<Target, ConfigError> {
    let bytes = file::read(path, LIMIT, Access::Readable).map_err(ConfigError::File)?;
    let (parsed, _) = parse(&bytes)?;
    printable("state", &parsed.state)?;
    printable("directory", &parsed.directory)?;
    Ok(Target {
        zone: Zone(parsed.zone),
        directory: parsed.directory,
        state: parsed.state,
        capped: parsed.population_cap.is_some(),
        tick_us: parsed.tick_us.unwrap_or(TICK_US),
    })
}

fn printable(field: &'static str, path: &Path) -> Result<(), ConfigError> {
    match path.to_string_lossy().chars().any(char::is_control) {
        true => Err(ConfigError::Value(field, UNBROKEN)),
        false => Ok(()),
    }
}

/// The directory that `bytes` hold, the bytes of the directory file at `path`, with its keys, for a
/// configuration of `zone`. The loaders make this check of the directory file they read, and the word `report`
/// makes it of the file it reads again for a report key, so the listing a key is taken from is one of the
/// configuration's zone, whichever read gave its bytes.
///
/// # Errors
///
/// [`ConfigError::Directory`] for bytes that fail a check of a directory file, then
/// [`ConfigError::DirectoryZone`] for a listing of another zone than `zone`.
pub(crate) fn listed(path: &Path, bytes: &[u8], zone: Zone) -> Result<Keyed, ConfigError> {
    let keyed = directory::checked(bytes)
        .map_err(|error| ConfigError::Directory(path.to_owned(), error))?;
    if keyed.0.zone() != zone {
        return Err(ConfigError::DirectoryZone {
            path: path.to_owned(),
            config: zone,
            directory: keyed.0.zone(),
        });
    }
    Ok(keyed)
}

/// The service the configuration file at `path` describes, for `init` and `run`: each input is opened by one
/// walk of its path (`file::read_passed`), which the service holds for [`Service::outside`].
///
/// # Errors
///
/// The first failed check, in order: the file read ([`ConfigError::File`]), the `format` field, read alone
/// ([`ConfigError::Format`], or [`ConfigError::Syntax`] without one), the JSON shape ([`ConfigError::Syntax`]), the
/// `pages`, `region`, `table`, `state`, `writer`, `directory` and `status_key` values ([`ConfigError::Value`]), the
/// directory file ([`ConfigError::Directory`]), its zone ([`ConfigError::DirectoryZone`]), `ZoneConfig::validate`
/// ([`ConfigError::Zone`], or [`ConfigError::Shardless`] where the check that fails is the census cap that a
/// configuration with no `population_cap` takes from a directory of no shard), the status key file
/// ([`ConfigError::StatusKey`], [`ConfigError::StatusKeyDigits`]),
/// then the zone listings, which refuse a zone `name` that does not extend the region's name in the shape of an AWS
/// zone name ([`ConfigError::Value`] for `name`).
pub fn load(path: &Path) -> Result<Service, ConfigError> {
    loaded(path, |path, limit, access| {
        file::read_passed(path, limit, access).map(|(bytes, walk)| (bytes, Some(walk)))
    })
}

/// [`load`] for a command that locks no state directory and compares no input with one: each input is opened
/// as the kernel resolves its path (`file::read`), and the service holds no walk, so [`Service::outside`]
/// refuses it. `verdict` and `report` open no state directory, and `sealed` reads one file of it,
/// `status.sealed`, by its path.
///
/// # Errors
///
/// [`load`]'s errors.
pub fn load_unguarded(path: &Path) -> Result<Service, ConfigError> {
    loaded(path, |path, limit, access| {
        file::read(path, limit, access).map(|bytes| (bytes, None))
    })
}

fn loaded(path: &Path, read: Reader) -> Result<Service, ConfigError> {
    let (bytes, config_passed) = read(path, LIMIT, Access::Readable).map_err(ConfigError::File)?;
    let (parsed, pages) = parse(&bytes)?;
    let config = |service| kestrike_aws::Config::new(service, &parsed.region);
    let (Some(dynamodb), Some(ec2)) = (config(kestrike_aws::DYNAMODB), config(kestrike_aws::EC2))
    else {
        let rule = "expected 1 to 32 lowercase ASCII letters, digits and hyphens";
        return Err(ConfigError::Value("region", rule));
    };
    if !table_name(&parsed.table) {
        let rule = "expected 3 to 255 ASCII letters, digits, `_`, `-` and `.`";
        return Err(ConfigError::Value("table", rule));
    }
    if !parsed.state.is_absolute() {
        return Err(ConfigError::Value("state", "expected an absolute path"));
    }
    printable("state", &parsed.state)?;
    let writer = "expected a host number above 0";
    let writer = Host::new(parsed.writer).ok_or(ConfigError::Value("writer", writer))?;
    printable("directory", &parsed.directory)?;
    printable("status_key", &parsed.status_key)?;
    let directory_file: fn(&Path, FileError) -> ConfigError =
        |path, error| ConfigError::Directory(path.to_owned(), DirectoryError::File(error));
    let (bytes, directory_passed) = read(&parsed.directory, directory::LIMIT, Access::Private)
        .map_err(|error| directory_file(&parsed.directory, error))?;
    let zone = Zone(parsed.zone);
    let (directory, _) = listed(&parsed.directory, &bytes, zone)?;
    let Object(o) = &parsed.owner;
    let owner = OwnerBounds {
        registrant_max: o.registrant_max,
        retry_max: o.retry_max,
        window: o.window,
        report_deadline: o.report_deadline,
        report_period: o.report_period,
        clock_error: o.clock_error,
    };
    let mut config = ZoneConfig::defaults(
        zone,
        parsed.name.clone(),
        directory.shards().len(),
        owner,
        parsed.directory.clone(),
        parsed.report_period_us,
        // The service opens no deploy phase and no deploy controller calls its loop.
        Controller::Absent,
    );
    parsed.limits(&mut config);
    if parsed.debt_max_us.is_none() {
        config.debt_max_us = debt_max_default(config.detach_settle_us);
    }
    // The census cap of a configuration with no `population_cap` is the directory's shard count, so the cap's
    // refusal over such a configuration names the list that gave it.
    let bounds = config.validate().map_err(|refusal| match refusal {
        ConfigRefusal::Zero(Field::PopulationCap) if parsed.population_cap.is_none() => {
            ConfigError::Shardless(parsed.directory.clone())
        }
        refusal => ConfigError::Zone(refusal),
    })?;
    let (status_key, key_passed) = status_key(&parsed.status_key, read)?;
    let input = |field, path: &Path, unread: fn(&Path, FileError) -> ConfigError, loaded| Input {
        field,
        path: path.to_owned(),
        unread,
        loaded: Mutex::new(loaded),
    };
    let inputs = [
        input(
            None,
            path,
            |_, error| ConfigError::File(error),
            config_passed,
        ),
        input(
            Some("directory"),
            &parsed.directory,
            directory_file,
            directory_passed,
        ),
        input(
            Some("status_key"),
            &parsed.status_key,
            |path, error| ConfigError::StatusKey(path.to_owned(), error),
            key_passed,
        ),
    ];
    let shards = directory.shards().len() as u64;
    let service = Service {
        state: parsed.state,
        dynamodb,
        ec2,
        table: parsed.table,
        pages,
        writer,
        status_key,
        bounds,
        shards,
        capped: parsed.population_cap.is_some(),
        inputs,
    };
    let name = "expected `region`, which ends in a digit, and behind it a zone's suffix, as the `a` of \
                `us-east-1a`; the slip can stand in `region` or in `name`";
    crate::aws::listings(&service).ok_or(ConfigError::Value("name", name))?;
    Ok(service)
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
