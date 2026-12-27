use std::io::Write;
use std::num::NonZeroU64;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::binding::{Host as CellHost, OwnerLock, Resolved};
use super::super::cell::commands::{
    Var, admitted_workload, pinned, roomed, stated_as, told, worded,
};
use super::super::cell::exercise::{
    Exercise, identity_serial, last_start, opening, record_name, started,
};
use super::super::cell::inputs::{Base, Reader, placed};
use super::super::cell::measure::{clock_us, fits, tagged};
use super::super::cell::owner::FORM;
use super::super::cell::record::{IDENTITY, identity};
use super::super::cell::replace::{
    Change, GENERATION, Report, Side, change_record, pending, unchanged, unstaged,
};
use super::super::cell::rules::{Event, Opening};
use super::super::cell::state;
use super::super::cell::tools::window;
use super::super::cell::units::{Units, named, none_above, prefix};
use super::authority::{
    Assigned, held_by, reason, relaid, standing_key, stated_by, unlocked, zoned,
};
use super::commands::{carried, usage};
use super::instants::Given;
use super::owner::{BOUNDS, REPORT_PERIOD_US, WINDOW_US, limits};
use super::replace::{CUT, Root, at_rest, blank, stored};
use super::sizing::{self, Wide};
use super::status;
use crate::failover::arbiter::Partition;
use crate::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use crate::failover::loss::{CreateError, Provider, Receipt};
use crate::failover::planned::{REQUEST_LEN, RequestKey};
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    ERA, Host, Layout, Reach, ShardRecord, VolumeId, VolumeRecord, VolumeState, delta_blocks,
};
use crate::failover::report::tests::{unavailable_headroom, unobserved};
use crate::failover::report::{
    BuildIdentity, Gauge, Headroom, HostState, Metadata, ReportKey, SealError, VolumeEntry, Writer,
};
use crate::failover::standbys::{Census, Zone};
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::config::{
    Controller, HOST_ROLES_MAX, OwnerBounds, TICK_US, ZoneBounds, ZoneConfig,
};
use crate::failover::zone_loop::directory::{
    Color, DerivedKey, Directory, DirectoryState, DiskEntry, HostEntry, Listing, Placement,
    ReconcilerProjection, ShardEntry,
};
use crate::failover::zone_loop::evidence::{
    Instance, InstanceState, ListedVolumeState, StatusCheck, VolumeCondition, VolumeStatus,
};
use crate::failover::zone_loop::plan::Survey;
use crate::failover::zone_loop::sources::{
    AttachReply, Attacher, Delivery, DetachReply, Elapsed, InstanceSource, ListedVolume,
    ReportSource, RequestSink, Unreachable, VolumeSource, Witness,
};
use crate::host::link::Status;
use crate::net::ownership::Shard;
use crate::storage::IO_UNIT;
use crate::storage::store::{Client, Key, Store, StoreError, Tracked, WatermarkLog};

const ZONE: Zone = Zone(1);
const REGISTRANTS_MIN: u32 = 3;

pub(crate) const SPARE: u64 = 12;

pub(crate) type Clock<'c> = &'c dyn Fn() -> Option<u64>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reports {
    Period,
    One,
}

impl Reports {
    pub(crate) const WORD: &'static str = "REPORTS";

    pub(crate) fn read(reader: &Reader<'_>) -> Result<Self, String> {
        match reader.set(Self::WORD)?.as_deref() {
            None | Some("period") => Ok(Self::Period),
            Some("one") => Ok(Self::One),
            Some(other) => Err(Reader::refused(
                Self::WORD,
                other,
                "period or one, or unset",
            )),
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Period => "period",
            Self::One => "one",
        }
    }
}

struct Boot<'c>(Clock<'c>);

impl Elapsed for Boot<'_> {
    fn elapsed_us(&mut self) -> Option<u64> {
        (self.0)()
    }
}

#[derive(Default)]
struct Called(Vec<&'static str>);

impl Attacher for Called {
    fn attach(&mut self, _: VolumeId, _: InstanceId) -> AttachReply {
        self.0.push("attach");
        AttachReply::Unknown
    }

    fn detach(&mut self, _: Witness<'_>) -> DetachReply {
        self.0.push("detach");
        DetachReply::Unknown
    }
}

impl ControlPlane for Called {
    fn attachments(&mut self, _: &VolumeId) -> Result<Vec<String>, Unlisted> {
        self.0.push("attachments");
        Err(Unlisted)
    }
}

impl Provider for Called {
    fn create(&mut self, _: &str, _: Layout) -> Result<VolumeId, CreateError> {
        self.0.push("create");
        Err(CreateError::Unknown)
    }
}

impl RequestSink for Called {
    fn deliver(&mut self, _: Host, _: &[u8; REQUEST_LEN]) -> Delivery {
        self.0.push("deliver");
        Delivery::Unknown
    }
}

pub(crate) struct Sources {
    zone: Zone,
    instance: InstanceId,
    volumes: Vec<ListedVolume>,
    reports: Reports,
    writer: Writer,
    host: HostState,
    entries: Vec<VolumeEntry>,
    latest: Option<Vec<u8>>,
    epoch_us: u64,
    now_us: u64,
    pub(crate) sealed: u64,
}

pub(crate) fn sealed_entry(status: &Status) -> Option<VolumeEntry> {
    status.entry.map(|entry| VolumeEntry {
        phase: Some(status.phase),
        ended: status.ended,
        ..entry
    })
}

impl Sources {
    pub(crate) fn new(
        (host, instance, key): (Host, InstanceId, &[u8; 32]),
        (status, reports): (&Status, Reports),
        attached: &[VolumeId],
        epoch_us: u64,
    ) -> Result<Self, String> {
        let period = NonZeroU64::new(TICK_US).expect("a tick above zero");
        let writer = Writer::new(host, key, period)
            .map_err(|error| format!("the report's writer: {error:?}"))?;
        let build = BuildIdentity {
            era: ERA,
            digest: None,
        };
        let headroom = Headroom {
            recovery: Gauge::Known {
                used: 0,
                limit: NonZeroU64::MIN,
            },
            ..unavailable_headroom()
        };
        let row = |&volume: &VolumeId| ListedVolume {
            volume,
            condition: VolumeCondition {
                state: ListedVolumeState::InUse,
                status: VolumeStatus::Ok,
            },
            attachments: vec![instance.as_str().to_owned()],
            units: 0,
            layout: None,
        };
        Ok(Self {
            zone: ZONE,
            instance,
            volumes: attached.iter().map(row).collect(),
            reports,
            writer,
            host: HostState {
                instance: Some(instance),
                ..unobserved(build, headroom)
            },
            entries: sealed_entry(status).into_iter().collect(),
            latest: None,
            epoch_us,
            now_us: 0,
            sealed: 0,
        })
    }
}

impl ReportSource for Sources {
    fn latest(&mut self, _: Host) -> Result<Option<Vec<u8>>, Unreachable> {
        if self.reports == Reports::Period || self.latest.is_none() {
            let wall_us = self.epoch_us.saturating_add(self.now_us);
            let sealed = (self.writer).seal(&self.host, &self.entries, wall_us, self.now_us);
            match sealed {
                Ok(report) => {
                    self.sealed += 1;
                    self.latest = Some(report);
                }
                Err(SealError::Early) => {}
                Err(SealError::Entries | SealError::Exhausted | SealError::Field(_)) => {
                    return Err(Unreachable);
                }
            }
        }
        Ok(self.latest.clone())
    }
}

impl InstanceSource for Sources {
    fn instances(&mut self, zone: Zone) -> Result<Vec<Instance>, Unlisted> {
        let running = Instance {
            instance: self.instance,
            state: InstanceState::Running,
            system_check: StatusCheck::Ok,
            instance_check: StatusCheck::Ok,
        };
        (zone == self.zone).then(|| vec![running]).ok_or(Unlisted)
    }
}

impl VolumeSource for Sources {
    fn volumes(&mut self, zone: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        (zone == self.zone)
            .then(|| self.volumes.clone())
            .ok_or(Unlisted)
    }
}

pub(crate) fn bounds(name: &str, state: &std::path::Path) -> Result<ZoneBounds, String> {
    let limits = limits().map_err(|refused| format!("the zone's bounds: {}", refused.code))?;
    let owner = OwnerBounds {
        registrant_max: limits.registrants().max(REGISTRANTS_MIN),
        retry_max: 1,
        window: WINDOW_US,
        report_deadline: limits.report_timeout(),
        report_period: REPORT_PERIOD_US,
        clock_error: 0,
    };
    let absent = Controller::Absent;
    let state = state.to_owned();
    ZoneConfig::defaults(ZONE, name.to_owned(), 1, owner, state, TICK_US, absent)
        .validate()
        .map_err(|refused| format!("the zone's bounds: {refused}"))
}

pub(crate) fn directory(
    (shard, layout): (Shard, Layout),
    (host, instance, key): (Host, InstanceId, &[u8; 32]),
    second: DiskEntry,
) -> Result<Directory<ReconcilerProjection>, String> {
    let listing = Listing {
        version: 1,
        zone: ZONE,
        zone_hold: false,
        host_roles_max: HOST_ROLES_MAX,
        hosts: vec![HostEntry {
            host,
            instance,
            placement: Placement {
                zone: ZONE,
                partition: Partition(0),
                color: Color(0),
            },
            state: DirectoryState::Active,
        }],
        shards: vec![ShardEntry {
            shard,
            zone: ZONE,
            layout,
        }],
        disks: vec![second],
    };
    let keys = vec![
        (host, DerivedKey::Report(ReportKey::derive(key))),
        (host, DerivedKey::Request(RequestKey::value(key))),
    ];
    Directory::new(listing, keys).map_err(|refused| format!("the zone's directory: {refused:?}"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stood {
    pub(crate) record: ShardRecord,
    pub(crate) layout: Layout,
    pub(crate) state: VolumeState,
    pub(crate) versions: [Option<u64>; 5],
}

fn version<R: Tracked, S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    key: Key,
) -> Result<Option<u64>, String> {
    match client.read::<R>(key) {
        Ok(read) => Ok(Some(read.version().get())),
        Err(StoreError::Absent) => Ok(None),
        Err(error) => Err(format!("the store's {key:?}: {error:?}")),
    }
}

pub(crate) fn stood<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    shard: Shard,
    (lost, second): (Option<VolumeId>, VolumeId),
) -> Result<Stood, String> {
    let unread = |what: &str, error: StoreError| format!("the store's {what}: {error:?}");
    let read = (client.read::<ShardRecord>(Key::Shard(shard)))
        .map_err(|error| unread("shard record", error))?;
    let record = *read.value();
    let lost = lost.unwrap_or(record.active);
    let volume = (client.read::<VolumeRecord>(Key::Volume(lost)))
        .map_err(|error| unread("volume record", error))?;
    let versions = [
        Some(read.version().get()),
        Some(volume.version().get()),
        version::<VolumeRecord, _, _>(client, Key::Volume(second))?,
        version::<Receipt, _, _>(client, Key::Replacement(shard))?,
        version::<Census, _, _>(client, Key::Standbys(ZONE))?,
    ];
    Ok(Stood {
        record,
        layout: volume.value().layout,
        state: volume.value().state,
        versions,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ran {
    pub(crate) surveys: u64,
    pub(crate) whole: u64,
    pub(crate) discarded: u64,
    pub(crate) boot_us: (u64, u64),
    pub(crate) called: Vec<&'static str>,
}

fn whole(survey: &Survey) -> bool {
    let observation = survey.observation();
    let complete = &observation.complete;
    let listed = complete.reports && complete.instances && complete.volumes && complete.store;
    let zone = observation.zone.as_ref();
    let read = zone.is_ok_and(|zone| {
        !zone.late_instances
            && !zone.late_volumes
            && (zone.shards.iter()).any(|shard| matches!(shard.records, Ok(Some(_))))
    });
    listed && read && observation.unobserved().is_none()
}

fn moved(survey: &Survey, lost: VolumeId) -> bool {
    let zone = survey.observation().zone.as_ref();
    zone.is_ok_and(|zone| {
        let records = |shard: &crate::failover::zone_loop::observe::ShardView| {
            let read = shard.records.as_ref().ok()?.as_ref()?;
            Some(read.record.active)
        };
        (zone.shards.iter())
            .filter_map(records)
            .any(|active| active != lost)
    })
}

pub(crate) fn run<S: Store, L: WatermarkLog>(
    client: Client<S, L>,
    (bounds, directory): (ZoneBounds, &Directory<ReconcilerProjection>),
    sources: &mut Sources,
    lost: VolumeId,
    (clock, wait): (Clock<'_>, &dyn Fn(u64)),
) -> Result<Ran, String> {
    let (tick_us, dwell_us) = (bounds.config().tick_us, bounds.config().stopped_dwell_us);
    let limit = dwell_us.div_ceil(tick_us) + 1 + SPARE;
    let mut zone_loop = ZoneLoop::new(Reconciler::new(client), bounds);
    let gate = StandbyGate::qualified();
    let mut called = Called::default();
    let read = || clock().ok_or_else(|| "the boot clock".to_owned());
    let first_us = read()?;
    let mut now_us = first_us;
    let (mut surveys, mut seen, mut discarded, mut settled) = (0, 0, 0, false);
    loop {
        sources.now_us = now_us;
        let tick = zone_loop.tick(Ok(directory.clone()), sources, now_us);
        surveys += 1;
        seen += u64::from(whole(&tick.survey));
        if settled || surveys == limit {
            break;
        }
        settled = moved(&tick.survey, lost);
        let acted = zone_loop.actuate(&gate, &tick.survey, Boot(clock), &mut called);
        discarded += u64::from(acted.is_err());
        wait(tick_us.saturating_sub(read()?.saturating_sub(now_us)));
        now_us = read()?;
    }
    Ok(Ran {
        surveys,
        whole: seen,
        discarded,
        boot_us: (first_us, now_us),
        called: called.0,
    })
}

pub(crate) const LOOP: &str = "loop";
pub(crate) const SIBLING: &str = "SIBLING";
pub(crate) const OTHER: &str = "OTHER_VOLUME";
const RESERVE: usize = 8;

const STAND_INS: [&str; 7] = [
    "the instance listing",
    "the volume listing",
    "the host part of each report",
    "the attacher",
    "the control plane",
    "the provider",
    "the request sink",
];

const UNSHOWN: [&str; 4] = [
    "the loop beside a live owner, since the store takes one client at a time",
    "the end of the loop's own host",
    "a volume that reads error",
    "the refusal of an st1 volume's label, since no other volume stands under its name",
];

pub(crate) struct Disks<'d> {
    pub(crate) reach: Reach,
    pub(crate) serial: String,
    pub(crate) located: &'d dyn Fn(&str, &str) -> Result<Resolved, String>,
}

pub(crate) struct Seams<'s> {
    pub(crate) identity: Option<(String, String)>,
    pub(crate) root: Root<'s>,
    pub(crate) clock: Clock<'s>,
    pub(crate) wall: Clock<'s>,
    pub(crate) wait: &'s dyn Fn(u64),
}

struct Stated {
    exercise: Exercise,
    local: LocalRecord,
    signed: Assigned,
    reports: Reports,
    sibling: String,
    other: Option<String>,
    log: u64,
}

fn log_of(exercise: &Exercise) -> Result<u64, String> {
    let (_, sha256) = worded(exercise)?;
    let (pattern, width) = carried(exercise, &sha256, &Given::default(), None)?;
    let (_, shape) = exercise.shaped(&admitted_workload(exercise)?, None)?;
    let shape = sizing::kinded(shape)?;
    let wide = Wide {
        shape: &shape,
        width,
    };
    sizing::tenure_log(&wide, pattern, &BOUNDS)
}

fn stated(var: Var<'_>, caller: (u32, (u32, &CellHost)), reach: Reach) -> Result<Stated, String> {
    let exercise = stated_as(var, caller)?;
    if !matches!(exercise.event, Event::Plain | Event::Replace) {
        let name = Reader::name("EVENT");
        return Err(format!("{name}: the loop runs under replace, or unset"));
    }
    let reader = Reader(var);
    let (_, local) = stated_by(var, &placed)?;
    let other = reader.set(OTHER)?;
    if other
        .as_deref()
        .is_some_and(|other| VolumeId::new(other).is_none())
    {
        let rule = "the cache's name of the volume whose label the parked disk carries";
        return Err(format!("{}: {rule}", Reader::name(OTHER)));
    }
    Ok(Stated {
        log: log_of(&exercise)?,
        exercise,
        local,
        signed: zoned(var, reach)?,
        reports: Reports::read(&reader)?,
        sibling: reader.text(SIBLING)?,
        other,
    })
}

pub(crate) fn holds(ran: &Ran, replacing: bool, (moved, kept): (bool, bool), dwell: u64) -> bool {
    let shown = match replacing {
        true => moved && ran.whole > 0,
        false => kept && ran.whole > dwell,
    };
    ran.called.is_empty() && shown
}

struct Behind<'b> {
    dir: &'b Path,
    base: &'b Base,
    last: u64,
    open: Opening,
    former: String,
    other: Option<String>,
}

fn side(serial: &str, record: &ShardRecord) -> Side {
    Side {
        serial: serial.to_owned(),
        generation: record.generation.get(),
        owner: record.owner.get(),
        attempts: record.attempts,
    }
}

fn laid(
    lock: &mut crate::bind::OwnerLock,
    behind: &Behind<'_>,
    (stated, key): (&Stated, &[u8; 32]),
    (before, after): (&Stood, &Stood),
    (serial, namespace): (&str, &str),
) -> Result<(), String> {
    let (dir, base) = (behind.dir, behind.base);
    relaid(lock, &stated.local, (&stated.signed, key)).map_err(|unlaid| reason(&unlaid))?;
    let began = started(dir, behind.last, base)?;
    let ordinal = (behind.last.checked_add(1)).ok_or("the cycle's starts are past u64")?;
    let change = Change {
        former: side(&behind.former, &before.record),
        successor: side(serial, &after.record),
        report: Report::Open {
            ordinal: behind.last,
            code: behind.open.reason_code.clone(),
            elapsed_us: clock_us().and_then(|now| now.checked_sub(began.monotonic_us)),
            other: behind.other.clone(),
        },
    };
    let name = record_name(GENERATION, ordinal);
    state::lodged_first(dir, &name, change_record(base, ordinal, &change).as_bytes())
        .map_err(|error| format!("{name}: {:?}", error.kind()))?;
    state::publish(dir, IDENTITY, identity(base, serial, namespace).as_bytes())
        .map_err(|error| format!("{IDENTITY}: {:?}", error.kind()))
}

fn tenure(record: &ShardRecord) -> Value {
    json!({
        "volume": record.active.as_str(),
        "generation": record.generation.get(),
        "owner": record.owner.get(),
        "attempts": record.attempts,
    })
}

fn looped(
    lock: &mut crate::bind::OwnerLock,
    base: &Base,
    stated: &Stated,
    disks: &Disks<'_>,
    seams: &Seams<'_>,
) -> Result<Value, (i32, String)> {
    let refused = |why: String| (2, why);
    let failed = |why: String| (1, why);
    let anchored = lock.directory().anchored();
    let dir = anchored.as_path();
    let (instance, boot) = (seams.identity.as_ref())
        .ok_or_else(|| refused("the host's instance and boot ids are unreadable".to_owned()))?;
    let replacing = stated.exercise.event == Event::Replace;
    let last = last_start(dir)
        .map_err(|error| refused(format!("the start history: {:?}", error.kind())))?;
    none_above(dir, last).map_err(refused)?;
    let name = record_name(LOOP, last);
    let generation = record_name(GENERATION, last.saturating_add(1));
    unchanged(dir)
        .and_then(|()| unstaged(dir, &[&name, IDENTITY, &generation]))
        .map_err(refused)?;
    let row =
        state::read(dir, &name).map_err(|error| refused(format!("{name}: {:?}", error.kind())))?;
    if row.is_some() {
        let once = format!("{name} stands: the loop runs once behind a start");
        return Err(refused(once));
    }
    let (open, _) = opening(dir, last, base)
        .and_then(|open| open.ok_or_else(|| format!("start {last} left no open record")))
        .map_err(refused)?;
    let published = status::last(dir, base, last).map_err(refused)?;
    let metadata = sealed_entry(&published).and_then(|entry| entry.metadata);
    if stated.other.is_some() != (metadata == Some(Metadata::OtherDevice)) {
        let rule = "set where the parked entry reads OtherDevice, and there alone";
        return Err(refused(format!("{}: {rule}", Reader::name(OTHER))));
    }
    let slotted = identity_serial(dir, base).map_err(refused)?;
    let intent = pending(base).map_err(refused)?;
    let former = intent.map_or_else(|| slotted.clone(), |intent| intent.former.serial);
    let binding = stated.local.binding();
    let second = VolumeId::new(&binding.volume).filter(|_| binding.instance == *instance);
    let second = second.ok_or_else(|| {
        let name = Reader::name(super::authority::INSTANCE);
        refused(format!("{name}: this host is {instance}"))
    })?;
    let found = (disks.located)(&binding.volume, &disks.serial).map_err(refused)?;
    let node = base.device.file_name().and_then(|node| node.to_str());
    if node != Some(found.namespace()) || !fits(base.bytes, found.capacity()) {
        let rule = "the second disk's block node, of KESTRIKE_CELL_BYTES and one block or more";
        return Err(refused(format!("{}: {rule}", Reader::name("DEVICE"))));
    }
    blank((seams.root)(&base.device, base.limit_s)).map_err(refused)?;
    if replacing {
        at_rest(lock, boot).map_err(refused)?;
    }
    stored(dir).map_err(refused)?;
    let key = standing_key(lock).map_err(|unlaid| refused(reason(&unlaid)))?;
    let bounds = bounds(stated.signed.zone(), dir).map_err(refused)?;
    let dwell = bounds.config().stopped_dwell_us / bounds.config().tick_us;
    let (mut client, (shard, host, _)) = crate::soak::gated_client(lock).map_err(refused)?;
    let before = stood(&mut client, shard, (None, second)).map_err(refused)?;
    let lost = before.record.active;
    if before.record.reach != disks.reach || lost == second {
        let why = "the store's shard record states another reach, or names the second disk active";
        return Err(refused(why.to_owned()));
    }
    let instance =
        InstanceId::new(instance).ok_or_else(|| refused("the instance ID".to_owned()))?;
    let listed = (host, instance, &key);
    let disk = DiskEntry {
        host,
        volume: second,
        reach: disks.reach,
        units: found.capacity() / IO_UNIT as u64,
    };
    let zone = directory((shard, before.layout), listed, disk).map_err(refused)?;
    let attached: &[VolumeId] = match disks.reach {
        Reach::Attached => &[lost, second],
        Reach::Instance | Reach::Shared => &[],
    };
    let clocks = (seams.wall)().zip((seams.clock)());
    let epoch_us = clocks.and_then(|(wall, boot)| wall.checked_sub(boot));
    let epoch_us = epoch_us.ok_or_else(|| refused("the clocks".to_owned()))?;
    let mut sources =
        Sources::new(listed, (&published, stated.reports), attached, epoch_us).map_err(refused)?;
    let timed = (seams.clock, seams.wait);
    let ran = run(client, (bounds, &zone), &mut sources, lost, timed).map_err(failed)?;
    let (mut client, _) = crate::soak::gated_client(lock).map_err(failed)?;
    let after = stood(&mut client, shard, (Some(lost), second)).map_err(failed)?;
    drop(client);
    let next = before.record.generation.get().checked_add(1);
    let moved = after.record.active == second
        && Some(after.record.generation.get()) == next
        && (after.record.owner, after.record.attempts) == (before.record.owner, 0)
        && after.state == VolumeState::Retired;
    let ok = holds(&ran, replacing, (moved, after == before), dwell);
    let slot = |volume: &str, serial: &str| {
        let found = (disks.located)(volume, serial).ok();
        found.map(|found| found.bdf().to_owned())
    };
    let value = json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": last,
        "caller": "zone-loop",
        "event": if replacing { "replace" } else { "none" },
        "evidence": match (moved, metadata) {
            (true, Some(read)) => format!("the owner's parked entry: {read:?}"),
            _ => "none".to_owned(),
        },
        "other": stated.other,
        "entry": sealed_entry(&published).map(|entry| json!({
            "phase": entry.phase.map(|phase| format!("{phase:?}")),
            "ended": entry.ended.map(|ended| format!("{ended:?}")),
            "metadata": entry.metadata.map(|read| format!("{read:?}")),
            "tenure": entry.tenure.map(|(generation, epoch)| (generation.get(), epoch.get())),
        })),
        "disk": {"serial": slotted, "slot": slot(lost.as_str(), &slotted)},
        "former": former,
        "second": {"serial": disks.serial, "slot": found.bdf(), "volume": second.as_str()},
        "tenure": {"before": tenure(&before.record), "after": tenure(&after.record)},
        "versions": {"before": before.versions, "after": after.versions},
        "reports": {"mode": stated.reports.word(), "sealed": sources.sealed},
        "surveys": {"made": ran.surveys, "whole": ran.whole, "discarded": ran.discarded},
        "boottime_us": [ran.boot_us.0, ran.boot_us.1],
        "log": {"bound": stated.log, "length": delta_blocks(&before.layout)},
        "called": ran.called,
        "root": super::root::kept(dir, base).map_err(failed)?,
        "stand_ins": STAND_INS,
        "unshown": UNSHOWN[..if disks.reach == Reach::Attached { 4 } else { 3 }],
        "sibling": stated.sibling,
        "moved": moved,
        "ok": ok,
    });
    if ok && moved {
        let behind = Behind {
            dir,
            base,
            last,
            open,
            former,
            other: stated.other.clone(),
        };
        let disk = (disks.serial.as_str(), found.namespace());
        laid(lock, &behind, (stated, &key), (&before, &after), disk)
            .map_err(|why| failed(format!("{why}; {CUT}")))?;
    }
    state::lodged_first(dir, &name, format!("{value}\n").as_bytes())
        .map_err(|error| failed(format!("{name}: {:?}", error.kind())))?;
    Ok(value)
}

pub(crate) fn looped_by<U: Units>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &CellHost)),
    units: impl FnOnce(&Base) -> U,
    disks: &Disks<'_>,
    seams: &Seams<'_>,
    out: &mut impl Write,
) -> i32 {
    let failed = |why: String| {
        told(format_args!("{why}"));
        1
    };
    let read = stated(var, (owner, caller), disks.reach).and_then(|stated| {
        let held = held_by(&stated.exercise.base.state, owner, &placed)?;
        Ok((stated, held))
    });
    let (stated, held) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let base = Base {
        state: pinned(&held),
        ..stated.exercise.base.clone()
    };
    with_lock(&base, "loop", units, |lock| {
        match looped(&mut lock.0, &base, &stated, disks, seams) {
            Ok(row) => match tagged(out, "LOOP", &row.to_string()) {
                Ok(()) if row["ok"] == true => 0,
                Ok(()) => failed("the loop's row fails: its line states ok false".to_owned()),
                Err(error) => failed(format!("standard output: {:?}", error.kind())),
            },
            Err((2, why)) => usage(&why),
            Err((_, why)) => failed(why),
        }
    })
}

pub(super) fn with_lock<U: Units>(
    base: &Base,
    command: &str,
    units: impl FnOnce(&Base) -> U,
    act: impl FnOnce(&mut OwnerLock) -> i32,
) -> i32 {
    let failed = |why: String| {
        told(format_args!("{why}"));
        1
    };
    let cycle = match roomed(base, command, RESERVE) {
        Ok(cycle) => cycle,
        Err((2, why)) => return usage(&why),
        Err((_, why)) => return failed(why),
    };
    let Some(limit) = window(&mut clock_us, base.limit_s) else {
        return failed("the clock".to_owned());
    };
    match units(base).active(&prefix(base), limit) {
        Ok(live) if live.is_empty() => {}
        Ok(live) => return usage(&format!("the unit {} is still active", named(&live))),
        Err(why) => return failed(why),
    }
    let mut lock = match OwnerLock::acquire(&base.state) {
        Ok(lock) => lock,
        Err(error) => return usage(&unlocked(error.kind())),
    };
    let exit = act(&mut lock);
    drop(lock);
    drop(cycle);
    exit
}
