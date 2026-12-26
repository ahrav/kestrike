//! Each tick's published status: one line on standard output, and two files the state directory holds, each
//! replaced whole by a rename so a reader sees one tick's complete file.
//!
//! - `status.json` (format [`FORMAT`]) renders the tick's `ZoneStatus`: per shard its state, blocker, closed
//!   cause, census target, exposure, overdue flag and class, and per zone the census length and cap, the cap below the
//!   shard count, in-flight count, holds, verdict counts, source completeness, count of unnamed volumes, deploy gate
//!   state and reason, tick and start time. The census length, the cap below the shard count, the in-flight count,
//!   the verdict counts, the count of unnamed volumes and the gate are `null` on a tick whose `ZoneStatus` holds
//!   `None` for them, and a shard's closed
//!   cause is `null` when its `ShardStatus` holds none. Its states, blockers and closed causes are `ZoneStatus`'s
//!   own values under their variant names, and a shard's class is the one the status builder counted for it on the
//!   same tick ([`Tick::classes`]), under its variant name; this module adds no classification. Beside them it names the zone, the tick's start and end on the loop's clock
//!   and whether the tick ran longer than `tick_us`, the tick's wall-clock time, the directory version the tick
//!   admitted, and the store client: `"Admitted"`, or `"ClientWithdrawn"` with the alarm that withdrew it.
//! - `status.sealed` holds the tick's reconciler status: the zone part the loop's builder returned for the tick,
//!   sealed by the status writer, in the encoding `failover::report::status` defines.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use kestrike::failover::loss::Phase;
use kestrike::failover::report::status::{Class, SCHEMA, StoreAlarm, ZonePart};
use kestrike::failover::rollout::GateReading;
use kestrike::failover::zone_loop::Tick;
use kestrike::failover::zone_loop::observe::Source;
use kestrike::failover::zone_loop::status::{ShardState, ShardStatus, ZoneStatus};
use kestrike::storage::store::StoreError;
use serde_json::{Map, Value, json};

use crate::part;
use crate::state::within;

pub const FORMAT: u32 = 8;
pub const JSON: &str = "status.json";
pub const SEALED: &str = "status.sealed";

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
    Value::Object(row)
}

fn hex(bytes: &[u8]) -> String {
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
        "release": release,
    })
}

/// What one tick's status reports beside its `ZoneStatus`.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    pub zone: u16,
    /// The store client's alarm after the tick.
    pub alarm: StoreAlarm,
    /// The version of the directory the tick admitted, `None` when it admitted none.
    pub directory: Option<u64>,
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

impl<'a> Context<'a> {
    /// The context of `tick` in `zone`, which started at `now_us` and ended at `ended_us` on the loop's clock, under
    /// the tick period `tick_us`, and started at `wall_us` on the wall clock. `unread` holds the counts
    /// [`Unread::count`] returned for the tick's status. Its `fault` is `None`; the run sets it from the tick's
    /// failed reads.
    pub fn of(
        tick: &'a Tick,
        zone: u16,
        (now_us, ended_us): (u64, u64),
        tick_us: u64,
        wall_us: u64,
        unread: &'a BTreeMap<u32, u64>,
    ) -> Self {
        let view = tick.survey.observation().zone.as_ref().ok();
        Self {
            zone,
            alarm: tick.part.store.alarm,
            directory: view.map(|view| view.directory.version()),
            now_us,
            ended_us,
            tick_us,
            wall_us,
            classes: &tick.classes,
            unread,
            fault: None,
        }
    }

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
/// If `context.classes` and `status.shards` differ in length. Rows pair with classes by place, and [`Context::of`]
/// holds one class for each row of its tick's own survey status.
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
    json!({
        "format": FORMAT,
        "zone": context.zone,
        "tick": status.tick,
        "started_us": status.started_us,
        "ended_us": context.ended_us,
        "overran": context.overran(),
        "observed_us": context.now_us,
        "observed_at_us": context.wall_us,
        "directory_version": context.directory,
        "client": client(alarm),
        "store_alarm": format!("{alarm:?}"),
        "census": status.census,
        "cap": status.cap,
        "cap_below": cap_below,
        "inflight": status.inflight,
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
    for row in &status.shards {
        *states.entry(name(&row.state)).or_insert(0) += 1;
        if let Some(blocker) = row.blocker {
            *blockers.entry(format!("{blocker:?}")).or_insert(0) += 1;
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
        "tick={} zone={zone} shards={} states={} blockers={} census={} cap={} inflight={} owed={} holds={} complete={} client={store_client}",
        status.tick,
        status.shards.len(),
        listed(states.iter().map(|(name, count)| format!("{name}:{count}"))),
        listed(
            blockers
                .iter()
                .map(|(name, count)| format!("{name}:{count}"))
        ),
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

/// `stage` writes and syncs `bytes` only to an inode it creates at the staged name of `name`, so an existing link
/// at the staged path cannot redirect the write.
fn stage(directory: &File, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let staged = within(directory, &staged(name));
    match fs::remove_file(&staged) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&staged)?;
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
/// Staging errors preserve the previously published files.
pub fn publish(directory: &File, document: &Value, sealed: Option<&[u8]>) -> io::Result<()> {
    let mut text = serde_json::to_vec_pretty(document).map_err(io::Error::other)?;
    text.push(b'\n');
    let json = stage(directory, JSON, &text).map_err(named(JSON))?;
    let seal = sealed
        .map(|bytes| stage(directory, SEALED, bytes).map_err(named(SEALED)))
        .transpose()?;
    match seal {
        Some(staged) => fs::rename(&staged, within(directory, SEALED)).map_err(named(SEALED))?,
        None => match fs::remove_file(within(directory, SEALED)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(named(SEALED)(error));
            }
            _ => {}
        },
    }
    directory.sync_all().map_err(named(SEALED))?;
    fs::rename(&json, within(directory, JSON)).map_err(named(JSON))?;
    directory.sync_all().map_err(named(JSON))
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;
