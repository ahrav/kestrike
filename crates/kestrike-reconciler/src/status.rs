//! Each tick's published status: one line on standard output, and two files the state directory holds, each
//! replaced whole by a rename so a reader sees one tick's complete file.
//!
//! - `status.json` (format [`FORMAT`]) renders the tick's `ZoneStatus`: per shard its state, blocker, closed
//!   cause, census target, exposure, overdue flag, `moved` (`null` or an object with `count` and `last_us`) and
//!   class, and per zone the census length and cap, the cap below the
//!   shard count, in-flight count, holds, verdict counts, source completeness, count of unnamed volumes, deploy gate
//!   state and reason, tick and start time. The census length, the cap below the shard count, the in-flight count,
//!   the verdict counts, the count of unnamed volumes and the gate are `null` on a tick whose `ZoneStatus` holds
//!   `None` for them, and a shard's closed
//!   cause is `null` when its `ShardStatus` holds none. Its states, blockers and closed causes are `ZoneStatus`'s
//!   own values under their variant names, and a shard's class is the one the status builder counted for it on the
//!   same tick ([`Tick::classes`]), under its variant name; this module adds no classification. Beside them it names the zone, the tick's start and end on the loop's clock
//!   and whether the tick ran longer than `tick_us`, the tick's wall-clock time, the directory version the tick
//!   admitted, and the store client: `"Admitted"`, or `"ClientWithdrawn"` with the alarm that withdrew it. The
//!   member `run` holds the facts the run read at its start ([`Run`]), `directory_read` the outcome of the
//!   tick's read of the directory file ([`DirectoryRead`]), `directory_held` the directory the run's loop
//!   uses after the tick's read ([`Held`]), and `directory_refused` the refusal by succession that the run keeps
//!   until it admits a directory ([`KeptRefusal`]).
//! - `status.sealed` holds the tick's reconciler status: the zone part the loop's builder returned for the tick,
//!   sealed by the status writer, in the encoding `failover::report::status` defines.
//!
//! The document reports status to the operator. The zone loop, each gate and each takeover decide from the store
//! and the loop's sources alone.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::path::{Path, PathBuf};

use kestrike::bind::HeldDirectory;
use kestrike::failover::loss::Phase;
use kestrike::failover::records::Host;
use kestrike::failover::report::ReportError;
use kestrike::failover::report::status::{Class, MAX_LEN, SCHEMA, StatusKey, StoreAlarm, ZonePart};
use kestrike::failover::rollout::GateReading;
use kestrike::failover::standbys::Zone;
#[cfg(doc)]
use kestrike::failover::zone_loop::Tick;
use kestrike::failover::zone_loop::config::ZoneConfig;
use kestrike::failover::zone_loop::directory::MAX_HOSTS;
use kestrike::failover::zone_loop::directory::SuccessionRefusal;
use kestrike::failover::zone_loop::observe::{Source, ZoneView};
use kestrike::failover::zone_loop::status::{ShardState, ShardStatus, ZoneStatus};
use kestrike::net::ownership::Shard;
use kestrike::storage::store::StoreError;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::check;
use crate::directory::DirectoryError;
use crate::file::{self, Access, FileError};
use crate::part;

pub const FORMAT: u32 = 14;
pub const JSON: &str = "status.json";
pub const SEALED: &str = "status.sealed";
/// The service manager sets this variable to one invocation ID for every process of a unit's invocation.
pub const INVOCATION: &str = "INVOCATION_ID";

pub fn schema_line() -> String {
    format!("status_schema={SCHEMA}")
}

/// The store client's state as the status names it: admitted while its alarm is clear, withdrawn after.
fn client(alarm: StoreAlarm) -> &'static str {
    match alarm {
        StoreAlarm::Clear => "Admitted",
        _ => "ClientWithdrawn",
    }
}

/// The variant name of `state`. The match names every variant, so a new state compiles only with a name.
pub fn name(state: &ShardState) -> &'static str {
    match state {
        ShardState::Protected => "Protected",
        ShardState::Initial => "Initial",
        ShardState::Enrolling { .. } => "Enrolling",
        ShardState::NoCandidate => "NoCandidate",
        ShardState::Closed => "Closed",
        ShardState::StandbyUnknown => "StandbyUnknown",
        ShardState::StandbySilent => "StandbySilent",
        ShardState::StandbyUnhealthy => "StandbyUnhealthy",
        ShardState::OwnerUnknown => "OwnerUnknown",
        ShardState::VolumeImpaired => "VolumeImpaired",
        ShardState::LossUnconfirmed => "LossUnconfirmed",
        ShardState::Replacing { .. } => "Replacing",
        ShardState::ReplacementHeld => "ReplacementHeld",
        ShardState::ReplacementExhausted => "ReplacementExhausted",
        ShardState::RetirementRequested => "RetirementRequested",
        ShardState::Unobserved(_) => "Unobserved",
    }
}

/// Writes the fields `state`'s variant carries into `row`: `need`, `phase` and `host` for `Enrolling`, `phase` and
/// `volume` for `Replacing`, `source` and `error` for `Unobserved`. The `error` of an `Unobserved` shard names the
/// store error of source `Store` or the refusal of source `Succession`, and is `null` for source `Directory`. The
/// store error `Unavailable` reads `Unavailable(<fault>)` where `fault` holds the fault that every failed store
/// read of the tick returned. [`document`] adds an `Unobserved` row's `ticks` from its context.
fn write_fields(state: &ShardState, fault: Option<&str>, row: &mut Map<String, Value>) {
    match *state {
        ShardState::Enrolling { need, phase, host } => {
            row.insert("need".into(), json!(format!("{need:?}")));
            row.insert("phase".into(), json!(format!("{phase:?}")));
            row.insert("host".into(), json!(host.get()));
        }
        ShardState::Replacing { phase } => {
            let (label, volume) = match phase {
                Phase::Open => ("Open", None),
                Phase::Issued => ("Issued", None),
                Phase::Created(volume) => ("Created", Some(volume.as_str().to_owned())),
            };
            row.insert("phase".into(), json!(label));
            row.insert("volume".into(), json!(volume));
        }
        ShardState::Unobserved(source) => {
            let (label, error) = match source {
                Source::Directory => ("Directory", None),
                Source::Succession(refusal) => ("Succession", Some(format!("{refusal:?}"))),
                Source::Store(StoreError::Unavailable) => {
                    let fault = fault.map(|fault| format!("({fault})")).unwrap_or_default();
                    ("Store", Some(format!("Unavailable{fault}")))
                }
                Source::Store(error) => ("Store", Some(format!("{error:?}"))),
            };
            row.insert("source".into(), json!(label));
            row.insert("error".into(), json!(error));
        }
        ShardState::Protected
        | ShardState::Initial
        | ShardState::NoCandidate
        | ShardState::Closed
        | ShardState::StandbyUnknown
        | ShardState::StandbySilent
        | ShardState::StandbyUnhealthy
        | ShardState::OwnerUnknown
        | ShardState::VolumeImpaired
        | ShardState::LossUnconfirmed
        | ShardState::ReplacementHeld
        | ShardState::ReplacementExhausted
        | ShardState::RetirementRequested => {}
    }
}

/// The keys of a row that `status` gives, with `fault` as [`Context::fault`] holds it. [`document`] adds the row's
/// `class` from its context.
fn shard(status: &ShardStatus, fault: Option<&str>) -> Value {
    let mut row = Map::new();
    row.insert("shard".into(), json!(status.shard.get()));
    row.insert("state".into(), json!(name(&status.state)));
    write_fields(&status.state, fault, &mut row);
    let blocker = status.blocker.map(|blocker| format!("{blocker:?}"));
    row.insert("blocker".into(), json!(blocker));
    let limit = status.limit.map(|limit| format!("{limit:?}"));
    row.insert("limit".into(), json!(limit));
    let closed = status.closed.map(|closed| format!("{closed:?}"));
    row.insert("closed".into(), json!(closed));
    let target = status.target.map(|target| {
        json!({
            "generation": target.generation.get(),
            "owner": target.owner.get(),
            "attempts": target.attempts,
        })
    });
    row.insert("target".into(), json!(target));
    row.insert("exposure_us".into(), json!(status.exposure_us));
    row.insert("overdue".into(), json!(status.overdue));
    let unserved = status.unserved;
    row.insert(
        "unserved_us".into(),
        json!(unserved.map(|held| held.counted_us)),
    );
    let past = unserved.is_some_and(|held| held.past);
    row.insert("unserved_past".into(), json!(past));
    let moved =
        (status.moved).map(|moved| json!({ "count": moved.count, "last_us": moved.last_us }));
    row.insert("moved".into(), json!(moved));
    Value::Object(row)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn gate(reading: &GateReading) -> Value {
    let abandoned = reading.abandoned.iter().map(|row| {
        json!({
            "id": hex(&row.id.bytes()),
            "host": row.host.get(),
            "shard": row.shard.get(),
            "generation": row.generation.get(),
            "attempts": row.attempts,
            "exiting": row.exiting,
        })
    });
    let release = reading.release.as_ref().map(|held| {
        json!({
            "id": held.release.to_string(),
            "target": hex(&held.target),
            "until_us": held.until_us,
            "on_target": held.on_target,
            "canary_released": held.canary_released,
            "color": held.color.0,
            "done": held.done.iter().map(|color| color.0).collect::<Vec<_>>(),
        })
    });
    json!({
        "state": format!("{:?}", reading.state),
        "reason": reading.reason.map(|reason| format!("{reason:?}")),
        "hold_alarm": reading.hold_alarm,
        "unreleased": reading.unreleased,
        "transfers": reading.transfers,
        "moves": reading.moves,
        "rebuilt": reading.rebuilt,
        "halt": reading.halt.map(|reason| format!("{reason:?}")),
        "abandoned": abandoned.collect::<Vec<_>>(),
        "abandoned_omitted": reading.abandoned_omitted,
        "abandoned_rows": reading.abandoned_rows,
        "rows_max": MAX_HOSTS,
        "release": release,
    })
}

/// `Run` supplies the fields of the JSON `run` member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    invocation: Option<String>,
    directory: PathBuf,
    debt_max_us: u64,
    detach_settle_us: u64,
}

impl Run {
    /// `Run::of` stores `invocation` as `Some` when it contains exactly 32 lowercase hexadecimal digits and as
    /// `None` otherwise.
    pub fn of(config: &ZoneConfig, invocation: Option<&OsStr>) -> Self {
        let id = |text: &&str| {
            text.len() == 32
                && text
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        };
        Self {
            invocation: invocation
                .and_then(OsStr::to_str)
                .filter(id)
                .map(str::to_owned),
            directory: config.directory.clone(),
            debt_max_us: config.debt_max_us,
            detach_settle_us: config.detach_settle_us,
        }
    }

    /// The `run` member represents a non-UTF-8 `directory` path as JSON `null`.
    fn member(&self) -> Value {
        json!({
            "invocation": self.invocation,
            "directory": self.directory.to_str(),
            "debt_max_us": self.debt_max_us,
            "detach_settle_us": self.detach_settle_us,
        })
    }
}

/// `DirectoryRead` represents the directory outcome reported for one tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectoryRead {
    /// The version the loop admitted.
    Admitted(u64),
    /// `Check` stores the label reported in the `check` field: `Syntax`, `Format`, `Value`, or a `Debug`
    /// representation.
    Check(String),
    Succession(SuccessionRefusal),
    /// `Left` preserves the succession rule from an earlier run's last document when that run refused the same bytes.
    Left(String),
    /// `Unread` preserves the `io::ErrorKind` from `FileError::Io`.
    Unread(io::ErrorKind),
    Unstated,
}

impl DirectoryRead {
    pub fn failed(unread: &check::Unread) -> Self {
        let error = match unread {
            check::Unread::Zone { .. } => return Self::Check("Zone".to_owned()),
            check::Unread::File(error) => error,
        };
        match error {
            DirectoryError::File(FileError::Io(error)) => Self::Unread(error.kind()),
            DirectoryError::File(
                check @ (FileError::Relative
                | FileError::NotRegular
                | FileError::Owner
                | FileError::Writable
                | FileError::Shared
                | FileError::Procfs
                | FileError::TooLarge(_)),
            ) => Self::Check(format!("{check:?}")),
            DirectoryError::Syntax(_) => Self::Check("Syntax".to_owned()),
            DirectoryError::Format(_) => Self::Check("Format".to_owned()),
            DirectoryError::Disks(_) => Self::Check("Disks".to_owned()),
            DirectoryError::Value(_) => Self::Check("Value".to_owned()),
            DirectoryError::Refused(refusal) => Self::Check(format!("{refusal:?}")),
        }
    }

    pub fn observed(zone: &Result<ZoneView, Source>) -> Self {
        match zone {
            Ok(view) => Self::Admitted(view.directory.version()),
            Err(Source::Succession(refusal)) => Self::Succession(*refusal),
            Err(source @ Source::Directory) => Self::Check(format!("{source:?}")),
            Err(Source::Store(_)) => Self::Unstated,
        }
    }

    fn version(&self) -> Option<u64> {
        match self {
            Self::Admitted(version) => Some(*version),
            Self::Check(_)
            | Self::Succession(_)
            | Self::Left(_)
            | Self::Unread(_)
            | Self::Unstated => None,
        }
    }

    /// For a refused `directory_read`, `sha256` records the digest of the bytes the tick read from the directory
    /// file, and `null` for a refusal ahead of the read.
    fn member(&self, sha256: Option<&str>) -> Value {
        match self {
            Self::Admitted(version) => json!({ "outcome": "admitted", "version": version }),
            Self::Check(check) => json!({ "outcome": "refused", "check": check, "sha256": sha256 }),
            Self::Succession(refusal) => {
                json!({ "outcome": "refused", "succession": format!("{refusal:?}"), "sha256": sha256 })
            }
            Self::Left(rule) => {
                json!({ "outcome": "refused", "succession": rule, "sha256": sha256 })
            }
            Self::Unread(kind) => json!({ "outcome": "unread", "kind": format!("{kind:?}") }),
            Self::Unstated => Value::Null,
        }
    }
}

/// The directory a run's loop uses: the `version` it last admitted and the SHA-256 of the bytes of the
/// directory file that the admitting tick read. A tick that admits a file holds that file; a tick whose read is
/// refused or fails holds what the last admitting tick held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub version: u64,
    pub sha256: String,
}

impl Held {
    fn member(&self) -> Value {
        json!({ "version": self.version, "sha256": self.sha256 })
    }
}

/// The last refusal of the directory file by succession: the rule in the words of `directory_read`, and the SHA-256 of
/// the refused bytes. A later tick that fails to read the file, or that refuses it by a check, leaves it in place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptRefusal {
    pub succession: String,
    pub sha256: String,
}

/// What one tick's status reports beside its `ZoneStatus`.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    pub zone: u16,
    /// The store client's alarm after the tick.
    pub alarm: StoreAlarm,
    pub run: &'a Run,
    pub read: &'a DirectoryRead,
    /// The SHA-256 of the bytes the tick read at the directory file, `None` for a tick that read none.
    pub read_sha256: Option<&'a str>,
    /// The directory the run's loop uses after the tick's read, `None` while the run has admitted none.
    pub held: Option<&'a Held>,
    /// The refusal by succession the run keeps after the tick's read, `None` while it keeps none.
    pub refused: Option<&'a KeptRefusal>,
    /// The tick's start on the loop's clock.
    pub now_us: u64,
    /// The tick's end on the loop's clock: the reading after the tick's survey and seal.
    pub ended_us: u64,
    /// The configured tick period.
    pub tick_us: u64,
    /// The tick's wall-clock time, in microseconds since the Unix epoch.
    pub wall_us: u64,
    /// One class for each row of the tick's `ZoneStatus`, in the rows' order: the class the status builder counted
    /// for the row's shard on the tick ([`Tick::classes`]).
    pub classes: &'a [Class],
    /// `unread` maps each `Unobserved` shard number in the tick's `ZoneStatus` to the count [`Unread::count`]
    /// returns for that shard.
    pub unread: &'a BTreeMap<u32, u64>,
    /// The fault that every failed store read of the tick returned, in the word `sources::Failed::fault` holds:
    /// `None` for a tick with no failed store read and for one whose failed reads returned two faults. A row
    /// reads `Unavailable` only behind a store read that failed in its tick, so the fault is that read's.
    pub fault: Option<&'a str>,
}

/// The runs of consecutive ticks on which each shard has read `Unobserved`.
#[derive(Debug, Default)]
pub struct Unread {
    tick: u64,
    runs: BTreeMap<u32, u64>,
}

impl Unread {
    /// `count` maps each `Unobserved` shard number in `status` to its run length in ticks, including
    /// `status.tick`. Successive statuses with the same `tick` preserve the count for each shard that remains
    /// `Unobserved`.
    pub fn count(&mut self, status: &ZoneStatus) -> &BTreeMap<u32, u64> {
        let step = u64::from(status.tick != self.tick);
        let unobserved = (status.shards.iter())
            .filter(|row| matches!(row.state, ShardState::Unobserved(_)))
            .map(|row| row.shard.get());
        let runs = unobserved
            .map(|shard| {
                let held = self.runs.get(&shard).copied();
                (shard, held.map_or(1, |run| run.saturating_add(step)))
            })
            .collect();
        (self.tick, self.runs) = (status.tick, runs);
        &self.runs
    }
}

impl Context<'_> {
    /// The tick's duration on the loop's clock.
    pub fn duration_us(&self) -> u64 {
        self.ended_us.saturating_sub(self.now_us)
    }

    /// Whether the tick ran longer than `tick_us`.
    pub fn overran(&self) -> bool {
        self.duration_us() > self.tick_us
    }
}

/// The `status.json` document of `status` in `context`. Each shard's row carries as `class` the class
/// `context.classes` holds at the row's place, under its variant name. The caller passes the status of the tick
/// the context was made of: a row's class is its own shard's only then, and of that pairing this function checks
/// the count alone.
///
/// # Panics
///
/// The function panics if `context.classes` and `status.shards` differ in length.
///
/// `document` also panics if `part` names another zone than `context` or another tick than `status`, or if
/// `context.unread` holds no count for an `Unobserved` row.
pub fn document(status: &ZoneStatus, part: &ZonePart, context: &Context) -> Value {
    let alarm = context.alarm;
    let complete = status.complete;
    assert_eq!(
        status.shards.len(),
        context.classes.len(),
        "the context holds one class for each row of the status"
    );
    assert_eq!(
        (part.zone.0, part.tick),
        (context.zone, status.tick),
        "the part is the zone part of the status's tick"
    );
    let rows = (status.shards.iter().zip(context.classes)).map(|(status, class)| {
        let mut row = shard(status, context.fault);
        if matches!(status.state, ShardState::Unobserved(_)) {
            let ticks = context.unread.get(&status.shard.get());
            row["ticks"] = json!(ticks.expect("the context holds a count for each Unobserved row"));
        }
        row["class"] = json!(format!("{class:?}"));
        row
    });
    let verdicts = status.verdicts.map(|verdicts| {
        json!({
            "live": verdicts.live,
            "lost": verdicts.lost,
            "conflict": verdicts.conflict,
            "unknown": verdicts.unknown,
        })
    });
    let cap_below = status
        .cap_below
        .map(|below| json!({ "cap": below.cap, "shards": below.shards }));
    let holder =
        |(shard, host): &(Shard, Host)| json!({ "shard": shard.get(), "host": host.get() });
    let holders = (status.holders.as_ref()).map(|held| held.iter().map(holder).collect::<Vec<_>>());
    json!({
        "format": FORMAT,
        "status_schema": SCHEMA,
        "zone": context.zone,
        "tick": status.tick,
        "started_us": status.started_us,
        "ended_us": context.ended_us,
        "overran": context.overran(),
        "observed_us": context.now_us,
        "observed_at_us": context.wall_us,
        "run": context.run.member(),
        "directory_version": context.read.version(),
        "directory_read": context.read.member(context.read_sha256),
        "directory_held": context.held.map(Held::member),
        "directory_refused": context.refused,
        "client": client(alarm),
        "store_alarm": format!("{alarm:?}"),
        "census": status.census,
        "cap": status.cap,
        "cap_below": cap_below,
        "inflight": status.inflight,
        "unit_holders": holders,
        "owed": status.owed,
        "holds": {
            "warm_up": status.holds.warm_up,
            "zone_host": status.holds.zone_host,
            "operator": status.holds.operator,
        },
        "verdicts": verdicts,
        "complete": {
            "reports": complete.reports,
            "instances": complete.instances,
            "volumes": complete.volumes,
            "store": complete.store,
        },
        "unnamed_volumes": status.unnamed,
        "gate": status.gate.as_ref().map(gate),
        "shards": rows.collect::<Vec<_>>(),
        "part": part::view(part),
    })
}

/// `items` joined by commas, or `-` for none.
fn listed(items: impl Iterator<Item = String>) -> String {
    let items: Vec<String> = items.collect();
    if items.is_empty() {
        "-".to_owned()
    } else {
        items.join(",")
    }
}

/// The names of the flags that are set, as [`listed`] joins them.
fn set(flags: &[(&str, bool)]) -> String {
    listed(
        flags
            .iter()
            .filter(|(_, on)| *on)
            .map(|(name, _)| (*name).to_owned()),
    )
}

/// The status line of `status` in `context`: the tick, the zone, each state and blocker with its shard count, the
/// census, the cap, the in-flight count, the holds that apply, the complete sources and the store client, as
/// `key=value` fields. An unread census prints `-`, and an absent in-flight count prints `unread`, since the loop
/// counts in-flight slots only over a census it read.
pub fn line(status: &ZoneStatus, context: &Context) -> String {
    let zone = context.zone;
    let mut states: BTreeMap<&str, usize> = BTreeMap::new();
    let mut blockers: BTreeMap<String, usize> = BTreeMap::new();
    let mut limits: BTreeMap<String, usize> = BTreeMap::new();
    for row in &status.shards {
        *states.entry(name(&row.state)).or_insert(0) += 1;
        if let Some(blocker) = row.blocker {
            *blockers.entry(format!("{blocker:?}")).or_insert(0) += 1;
        }
        if let Some(limit) = row.limit {
            *limits.entry(format!("{limit:?}")).or_insert(0) += 1;
        }
    }
    let holds = status.holds;
    let complete = status.complete;
    let alarm = context.alarm;
    let store_client = match alarm {
        StoreAlarm::Clear => client(alarm).to_owned(),
        _ => format!("{}({alarm:?})", client(alarm)),
    };
    format!(
        "tick={} zone={zone} shards={} states={} blockers={} limits={} census={} cap={} inflight={} owed={} holds={} complete={} client={store_client}",
        status.tick,
        status.shards.len(),
        listed(states.iter().map(|(name, count)| format!("{name}:{count}"))),
        listed(
            blockers
                .iter()
                .map(|(name, count)| format!("{name}:{count}"))
        ),
        listed(limits.iter().map(|(name, count)| format!("{name}:{count}"))),
        status
            .census
            .map_or("-".to_owned(), |census| census.to_string()),
        status.cap,
        status
            .inflight
            .map_or("unread".to_owned(), |inflight| inflight.to_string()),
        status.owed,
        set(&[
            ("warm_up", holds.warm_up),
            ("zone_host", holds.zone_host),
            ("operator", holds.operator),
        ]),
        set(&[
            ("reports", complete.reports),
            ("instances", complete.instances),
            ("volumes", complete.volumes),
            ("store", complete.store),
        ]),
    )
}

/// The name in the state directory at which [`publish`] stages the status file `name`.
pub(crate) fn staged(name: &str) -> String {
    format!(".{name}.staged")
}

/// The first condition that a read of a state directory's `status.sealed`, [`sealed_stamp`]'s or [`zone_part`]'s,
/// failed.
#[derive(Debug)]
pub enum Unstamped {
    Absent,
    /// The entry failed [`file::read`]'s checks of a private regular file of at most [`MAX_LEN`] bytes, or its open
    /// or its read failed.
    Unread(FileError),
    /// `StatusReader::accept` refused the file's bytes under the run's writer and key.
    Refused(ReportError),
}

impl fmt::Display for Unstamped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Absent => write!(f, "the state directory holds no {SEALED}"),
            Self::Unread(error) => {
                write!(
                    f,
                    "the state directory's {SEALED} could not be read ({error})"
                )
            }
            Self::Refused(error) => write!(
                f,
                "the state directory's {SEALED} does not verify as a status of this run's writer ({error:?})"
            ),
        }
    }
}

/// The bytes of the `status.sealed` at `path`, a private regular file of at most [`MAX_LEN`] bytes: the one read
/// that [`sealed_stamp`] and [`zone_part`] share.
fn sealed_bytes(path: &Path) -> Result<Vec<u8>, Unstamped> {
    match file::read(path, MAX_LEN as u64, Access::Private) {
        Ok(bytes) => Ok(bytes),
        Err(FileError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
            Err(Unstamped::Absent)
        }
        Err(error) => Err(Unstamped::Unread(error)),
    }
}

/// Returns the seal stamp of `status.sealed` in the open state directory `directory`, the last status a run
/// published there. The file must be a private regular file of at most [`MAX_LEN`] bytes whose bytes
/// `StatusReader::accept` verifies under `key` as a status of `writer`.
///
/// # Errors
///
/// [`Unstamped`] with the first condition that failed.
pub fn sealed_stamp(
    directory: &HeldDirectory,
    writer: Host,
    key: StatusKey,
) -> Result<u64, Unstamped> {
    let held = directory.as_fd().as_raw_fd();
    let path = PathBuf::from(format!("/proc/thread-self/fd/{held}")).join(SEALED);
    let bytes = sealed_bytes(&path)?;
    key.sealed_at(writer, &bytes).map_err(Unstamped::Refused)
}

/// Returns the part of `zone` in `status.sealed` of the state directory at `state`, or `None` where the status
/// the file holds has no part of that zone. The read takes no lock of the directory and opens the file by its
/// path, so it runs beside a service that publishes there: a publish replaces the file whole by a rename, and
/// the read gives one tick's status. The file passes the checks of [`sealed_stamp`]'s read, and its bytes verify
/// under `key` as a status of `writer` through a reader that keeps nothing.
///
/// # Errors
///
/// [`Unstamped`] with the first condition that failed.
pub fn zone_part(
    state: &Path,
    writer: Host,
    key: StatusKey,
    zone: Zone,
) -> Result<Option<ZonePart>, Unstamped> {
    let bytes = sealed_bytes(&state.join(SEALED))?;
    key.sealed_part(writer, zone, &bytes)
        .map_err(Unstamped::Refused)
}

/// `stage` writes and syncs `bytes` only to an inode it creates at the staged name of `name`, so an existing link
/// at the staged path cannot redirect the write.
fn stage(directory: &HeldDirectory, name: &str, bytes: &[u8]) -> io::Result<String> {
    let staged = staged(name);
    match directory.unlink(OsStr::new(&staged)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let mut file = directory.entry(OsStr::new(&staged), flags, 0o600)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(staged)
}

fn named(name: &str) -> impl Fn(io::Error) -> io::Error + '_ {
    move |error| io::Error::new(error.kind(), format!("{name}: {error}"))
}

/// Publishes one tick's status into the open state directory `directory`. A sealed status there is the same tick
/// as `status.json` or a newer one: the new seal replaces the old before the new document does, and a tick without
/// a seal removes the old one first. `publish` returns `Ok(())` only after both directory syncs succeed.
///
/// # Errors
///
/// `publish` prefixes staging, rename, removal and directory sync errors with the affected status file's name.
/// Staging errors preserve the previously published files. A failed publish removes what it staged, so those bytes
/// take no room that the next write of the `watermark` needs.
pub fn publish(
    directory: &HeldDirectory,
    document: &Value,
    sealed: Option<&[u8]>,
) -> io::Result<()> {
    let replaced = replace(directory, document, sealed);
    if replaced.is_err() {
        for name in [JSON, SEALED] {
            let _ = directory.unlink(OsStr::new(&staged(name)));
        }
    }
    replaced
}

/// Whether `error` of [`publish`] reads that the file system had no room: it is full, a quota on it is used up, or
/// the file passes the process's file size limit. Such a tick leaves one of three pairs, by the step of [`replace`]
/// that failed: both files as they were; its new seal, or no seal where it has none, beside the document of an
/// earlier tick; or both new files in a directory whose last sync failed. A later tick can find room.
pub(crate) fn roomless(error: &io::Error) -> bool {
    use io::ErrorKind::{FileTooLarge, QuotaExceeded, StorageFull};
    matches!(error.kind(), StorageFull | QuotaExceeded | FileTooLarge)
}

fn replace(directory: &HeldDirectory, document: &Value, sealed: Option<&[u8]>) -> io::Result<()> {
    let mut text = serde_json::to_vec_pretty(document).map_err(io::Error::other)?;
    text.push(b'\n');
    let json = stage(directory, JSON, &text).map_err(named(JSON))?;
    let seal = sealed
        .map(|bytes| stage(directory, SEALED, bytes).map_err(named(SEALED)))
        .transpose()?;
    match seal {
        Some(staged) => directory
            .rename(OsStr::new(&staged), OsStr::new(SEALED))
            .map_err(named(SEALED))?,
        None => match directory.unlink(OsStr::new(SEALED)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(named(SEALED)(error));
            }
            _ => {}
        },
    }
    directory.sync().map_err(named(SEALED))?;
    directory
        .rename(OsStr::new(&json), OsStr::new(JSON))
        .map_err(named(JSON))?;
    directory.sync().map_err(named(JSON))
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;
