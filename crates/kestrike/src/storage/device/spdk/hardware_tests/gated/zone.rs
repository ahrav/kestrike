use std::io::Write;
use std::num::NonZeroU64;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::binding::{Host as CellHost, OwnerLock, Resolved};
use super::super::cell::commands::{Var, pinned, roomed, stated_as, told, worded};
use super::super::cell::exercise::{
    Exercise, composed, ending, identity_serial, last_start, opening, record_name, started,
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
    Assigned, held_by, relaid, rewritten, standing_key, stated_by, unlocked, zoned,
};
use super::commands::{carried, usage};
use super::instants::{Given, given_to};
use super::owner::{BOUNDS, REPORT_PERIOD_US, WINDOW_US, limits};
use super::replace::{Root, at_rest, blank, bound, stored};
use super::sizing;
use super::status;
use crate::bind::{ASSIGNMENT_NAME, AUTHORITY_NAME};
use crate::failover::arbiter::Partition;
use crate::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use crate::failover::loss::{CreateError, ListedLayout, Provider, Receipt, SettleError};
use crate::failover::planned::{REQUEST_LEN, RequestKey};
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    ERA, Host, Layout, LayoutRefusal, Reach, ShardRecord, VolumeId, VolumeRecord, VolumeState,
    delta_blocks,
};
use crate::failover::report::tests::{unavailable_headroom, unobserved};
use crate::failover::report::{
    BuildIdentity, Ended, Gauge, Headroom, HostState, Metadata, Phase, ReportKey, SealError,
    VolumeEntry, Writer,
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
use crate::failover::zone_loop::observe::{HostView, ShardRecords};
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
pub(crate) struct Called(std::cell::RefCell<Vec<&'static str>>);

impl Called {
    fn note(&self, call: &'static str) {
        self.0.borrow_mut().push(call);
    }

    pub(crate) fn calls(self) -> Vec<&'static str> {
        self.0.into_inner()
    }
}

impl Attacher for Called {
    fn attach(&mut self, _: VolumeId, _: InstanceId) -> AttachReply {
        self.note("attach");
        AttachReply::Unknown
    }

    fn detach(&mut self, _: Witness<'_>) -> DetachReply {
        self.note("detach");
        DetachReply::Unknown
    }
}

impl ControlPlane for Called {
    fn attachments(&mut self, _: &VolumeId) -> Result<Vec<String>, Unlisted> {
        self.note("attachments");
        Err(Unlisted)
    }
}

impl Provider for Called {
    fn create(&mut self, _: &str, _: Layout) -> Result<VolumeId, CreateError> {
        self.note("create");
        Err(CreateError::Unknown)
    }

    fn admits(&self, _: &Layout) -> Result<(), LayoutRefusal> {
        self.note("admits");
        Ok(())
    }

    fn settle(&mut self, _: &str, _: Layout) -> Result<Option<VolumeId>, SettleError> {
        self.note("settle");
        Err(SettleError::Unread)
    }

    fn read_volume(&mut self, _: VolumeId) -> Result<ListedLayout, Unlisted> {
        self.note("read_volume");
        Err(Unlisted)
    }
}

impl RequestSink for Called {
    fn deliver(&mut self, _: Host, _: &[u8; REQUEST_LEN]) -> Delivery {
        self.note("deliver");
        Delivery::Unknown
    }
}

pub(crate) struct Sources {
    pub(crate) zone: Zone,
    instance: InstanceId,
    volumes: Vec<ListedVolume>,
    reports: Reports,
    writer: Writer,
    reporter: Host,
    host: HostState,
    entry: VolumeEntry,
    latest: Option<Vec<u8>>,
    epoch_us: u64,
    now_us: u64,
    pub(crate) sealed: u64,
}

pub(crate) fn sealed_entry(status: &Status) -> Option<VolumeEntry> {
    crate::host::agent::tests::own_entry(status).map(|entry| VolumeEntry {
        phase: Some(status.phase),
        ended: status.ended,
        ..entry
    })
}

pub(crate) fn lost_disk(entry: &VolumeEntry) -> bool {
    (entry.phase, entry.ended) == (Some(Phase::Parked), Some(Ended::Refused))
        && matches!(
            entry.metadata,
            Some(Metadata::BlankDevice | Metadata::OtherDevice)
        )
}

impl Sources {
    pub(crate) fn new(
        (host, instance, key): (Host, InstanceId, &[u8; 32]),
        (entry, reports): (VolumeEntry, Reports),
        attached: &[(VolumeId, u64)],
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
        let row = |&(volume, units): &(VolumeId, u64)| ListedVolume {
            volume,
            condition: VolumeCondition {
                state: ListedVolumeState::InUse,
                status: VolumeStatus::Ok,
            },
            attachments: vec![instance.as_str().to_owned()],
            units,
            layout: None,
        };
        Ok(Self {
            zone: ZONE,
            instance,
            volumes: attached.iter().map(row).collect(),
            reports,
            writer,
            reporter: host,
            host: HostState {
                instance: Some(instance),
                ..unobserved(build, headroom)
            },
            entry,
            latest: None,
            epoch_us,
            now_us: 0,
            sealed: 0,
        })
    }
}

impl ReportSource for Sources {
    fn latest(&mut self, hosts: &[Host]) -> Vec<Result<Option<Vec<u8>>, Unreachable>> {
        let mut answer = |asked: &Host| {
            if *asked != self.reporter {
                return Ok(None);
            }
            if self.reports == Reports::Period || self.latest.is_none() {
                let wall_us = self.epoch_us.saturating_add(self.now_us);
                let sealed = (self.writer).seal(&self.host, &[self.entry], wall_us, self.now_us);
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
        };
        hosts.iter().map(&mut answer).collect()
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

pub(crate) fn attached(
    reach: Reach,
    lost: (VolumeId, u64),
    second: (VolumeId, u64),
) -> Vec<(VolumeId, u64)> {
    match reach {
        Reach::Attached => vec![lost, second],
        Reach::Instance | Reach::Shared => Vec::new(),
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

const RECEIPT: usize = 3;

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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Ran {
    pub(crate) surveys: u64,
    pub(crate) whole: u64,
    pub(crate) discarded: u64,
    pub(crate) boot_us: (u64, u64),
    pub(crate) parked_us: Option<u64>,
    pub(crate) began_us: Option<u64>,
    pub(crate) moved_us: Option<u64>,
    pub(crate) read: Option<ShardRecord>,
    pub(crate) called: Vec<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Watched {
    pub(crate) before: ShardRecord,
    pub(crate) second: VolumeId,
    pub(crate) entry: VolumeEntry,
}

impl Watched {
    fn whole(&self, survey: &Survey) -> bool {
        let observation = survey.observation();
        let complete = &observation.complete;
        let listed = complete.reports && complete.instances && complete.volumes && complete.store;
        let held = |host: &HostView| {
            let report = host.report.as_ref();
            report.is_some_and(|report| report.entries == [self.entry])
        };
        let zone = observation.zone.as_ref();
        let read = zone.is_ok_and(|zone| {
            !zone.late_instances && !zone.late_volumes && zone.hosts.iter().all(held)
        });
        let counted = observation.dropped == 0 && observation.unobserved().is_none();
        listed && read && counted && records(survey).is_some()
    }

    pub(crate) fn succeeded(&self, record: &ShardRecord) -> bool {
        record.active == self.second
            && Some(record.generation.get()) == self.before.generation.get().checked_add(1)
            && (record.owner, record.attempts) == (self.before.owner, 0)
    }
}

fn records(survey: &Survey) -> Option<&ShardRecords> {
    let zone = survey.observation().zone.as_ref().ok()?;
    let [shard] = &zone.shards[..] else {
        return None;
    };
    shard.records.as_ref().ok()?.as_ref()
}

pub(crate) fn run<S: Store, L: WatermarkLog>(
    client: Client<S, L>,
    (bounds, directory): (ZoneBounds, &Directory<ReconcilerProjection>),
    sources: &mut Sources,
    watched: &Watched,
    (clock, wait): (Clock<'_>, &dyn Fn(u64)),
) -> Result<Ran, String> {
    let (tick_us, dwell_us) = (bounds.config().tick_us, bounds.config().stopped_dwell_us);
    let limit = dwell_us.div_ceil(tick_us) + 1 + SPARE;
    let mut zone_loop = ZoneLoop::new(Reconciler::new(client), bounds);
    let gate = StandbyGate::qualified();
    let mut called = Called::default();
    let read = || clock().ok_or_else(|| "the boot clock".to_owned());
    let first_us = read()?;
    let (mut now_us, mut acted_us) = (first_us, first_us);
    let mut ran = Ran::default();
    let mut settled = false;
    loop {
        sources.now_us = now_us;
        let tick = zone_loop.tick(Ok(directory.clone()), sources, now_us);
        ran.surveys += 1;
        let whole = watched.whole(&tick.survey);
        ran.whole += u64::from(whole);
        let shown = records(&tick.survey);
        let left = shown.is_some_and(|read| read.record.active != watched.before.active);
        if whole && !left && lost_disk(&watched.entry) {
            ran.parked_us.get_or_insert(now_us);
        }
        if left || shown.is_some_and(|read| read.receipt.is_some()) {
            ran.began_us.get_or_insert(acted_us);
        }
        let successor = shown.map(|read| read.record).filter(|_| whole);
        if let Some(read) = successor.filter(|read| watched.succeeded(read)) {
            ran.moved_us.get_or_insert(now_us);
            ran.read.get_or_insert(read);
        }
        if settled || ran.surveys == limit {
            break;
        }
        settled = left;
        let acted = zone_loop.actuate(&gate, &tick.survey, Boot(clock), &mut called);
        ran.discarded += u64::from(acted.is_err());
        if shown.is_some() {
            acted_us = now_us;
        }
        wait(tick_us.saturating_sub(read()?.saturating_sub(now_us)));
        now_us = read()?;
    }
    ran.boot_us = (first_us, now_us);
    ran.called = called.calls();
    Ok(ran)
}

pub(crate) const LOOP: &str = "loop";
pub(crate) const SIBLING: &str = "SIBLING";
pub(crate) const OTHER: &str = "OTHER_VOLUME";
const RESERVE: usize = 8;
const CUT: &str =
    "the loop may have changed the store, so the cycle is cut and begins again at a wipe";

const STAND_INS: [&str; 10] = [
    "the instance listing",
    "the volume listing",
    "the host part of each report",
    "the entry's age: each report carries the ended owner's last entry, which its agent would drop behind three status periods unless the owner parked",
    "the directory",
    "the gate of the loop's writes, which the test build alone makes",
    "the attacher",
    "the control plane",
    "the provider",
    "the request sink",
];

const NAMED: &str = "whose label the parked disk carries: the caller states the volume under other, and the owner's entry reads OtherDevice alone";
const ONE_REPORT: &str = "a host that read live and then fell silent: the loop takes a first report as its baseline, so under one report the host never reads live";
const LABEL: &str =
    "the refusal of an st1 volume's label, since no other volume stands under its name";
const UNSHOWN: [&str; 6] = [
    "the loop beside a live owner, since the store takes one client at a time",
    "the end of the loop's own host",
    "a volume that reads error",
    NAMED,
    ONE_REPORT,
    LABEL,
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
}

/// The bound of the tenure's log behind the last start, by what that start was given: its open is in the
/// caller's hand, so a gated start whose armed record is gone is refused and sized as no plain start.
fn log_of(exercise: &Exercise, dir: &Path, (last, open): (u64, &Opening)) -> Result<u64, String> {
    let armed = given_to(dir, &exercise.base, (last, open))?;
    let crash = armed.map_or_else(Given::default, |armed| Given {
        instant: Some(armed.instant),
        rounds: armed.rounds.unwrap_or_default(),
        ..Given::default()
    });
    let (_, sha256) = worded(exercise)?;
    let (pattern, _) = carried(exercise, &sha256, &crash, None)?;
    sizing::tenure_log(pattern, &BOUNDS)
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
        exercise,
        local,
        signed: zoned(var, reach)?,
        reports: Reports::read(&reader)?,
        sibling: reader.text(SIBLING)?,
        other,
    })
}

pub(crate) fn waited(ran: &Ran, dwell_us: u64) -> bool {
    let span =
        (ran.parked_us.zip(ran.began_us)).and_then(|(parked, began)| began.checked_sub(parked));
    span.is_some_and(|span| span >= dwell_us)
}

pub(crate) fn holds(
    ran: &Ran,
    replacing: bool,
    (moved, kept): (bool, bool),
    (tick_us, dwell_us): (u64, u64),
) -> bool {
    let shown = match replacing {
        true => moved && ran.moved_us.is_some() && waited(ran, dwell_us),
        false => kept && ran.discarded == 0 && ran.whole > dwell_us.div_ceil(tick_us),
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
    relaid(lock, &stated.local, (&stated.signed, key)).map_err(|unlaid| rewritten(&unlaid))?;
    let ordinal = (behind.last.checked_add(1)).ok_or("the cycle's starts are past u64")?;
    let change = Change {
        former: side(&behind.former, &before.record),
        successor: side(serial, &after.record),
        report: Report::Open {
            ordinal: behind.last,
            code: behind.open.reason_code.clone(),
            elapsed_us: None,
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

struct Admitted<S: Store, L: WatermarkLog> {
    client: Client<S, L>,
    bounds: ZoneBounds,
    zone: Directory<ReconcilerProjection>,
    sources: Sources,
    watched: Watched,
    before: Stood,
    shard: Shard,
    last: u64,
    open: Opening,
    ended: bool,
    slotted: String,
    former: String,
    found: Resolved,
    key: [u8; 32],
    root: Option<Value>,
    log: u64,
}

fn admitted(
    lock: &crate::bind::OwnerLock,
    base: &Base,
    stated: &Stated,
    disks: &Disks<'_>,
    seams: &Seams<'_>,
) -> Result<Admitted<impl Store + use<>, impl WatermarkLog + use<>>, String> {
    let anchored = lock.directory().anchored();
    let dir = anchored.as_path();
    let (instance, boot) = (seams.identity.as_ref())
        .ok_or_else(|| "the host's instance and boot ids are unreadable".to_owned())?;
    let replacing = stated.exercise.event == Event::Replace;
    let last = last_start(dir).map_err(|error| format!("the start history: {:?}", error.kind()))?;
    none_above(dir, last)?;
    started(dir, last, base)?;
    let name = record_name(LOOP, last);
    let generation = record_name(GENERATION, last.saturating_add(1));
    let written = [
        &name,
        IDENTITY,
        &generation,
        ASSIGNMENT_NAME,
        AUTHORITY_NAME,
    ];
    unchanged(dir).and_then(|()| unstaged(dir, &written))?;
    let row = state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
    if row.is_some() {
        return Err(format!("{name} stands: the loop runs once behind a start"));
    }
    let open = opening(dir, last, base)?
        .map(|(open, _)| open)
        .ok_or_else(|| format!("start {last} left no open record"))?;
    let words = (stated.exercise.seed, stated.exercise.keys);
    let open = composed(dir, last, open, base, words)?;
    let (published, ended) = status::last(dir, base, last)?;
    if !ended && ending(dir, last, base)?.is_some() {
        return Err(format!(
            "start {last} left an end record, and its last status was not written"
        ));
    }
    let entry = sealed_entry(&published).ok_or_else(|| {
        let name = record_name(status::STATUS, last);
        format!("{name} holds a status with no entry of the owner that its host's agent admits")
    })?;
    if replacing && !lost_disk(&entry) {
        let parked =
            "the last start parked on no blank or other disk, so the loop has nothing to move";
        return Err(parked.to_owned());
    }
    let labelled = lost_disk(&entry) && entry.metadata == Some(Metadata::OtherDevice);
    if stated.other.is_some() != labelled {
        let rule = "set where the parked entry reads OtherDevice, and there alone";
        return Err(format!("{}: {rule}", Reader::name(OTHER)));
    }
    let slotted = identity_serial(dir, base)?;
    let intent = pending(base)?;
    if replacing && disks.reach == Reach::Instance && intent.is_none() {
        return Err("no intent record names the disk that the parked one stands for".to_owned());
    }
    let former = (intent.as_ref()).map_or(&slotted, |intent| &intent.former.serial);
    if *former == disks.serial {
        return Err(
            "the stated disk is the former one: the loop takes the host's second".to_owned(),
        );
    }
    let former = former.clone();
    let root = super::root::kept(dir, base)?;
    if (root.as_ref()).is_some_and(|(serial, _)| *serial != former) {
        return Err("the root record is of another disk than the former".to_owned());
    }
    if replacing && disks.reach == Reach::Attached && root.is_none() {
        return Err("no root record of the former volume stands".to_owned());
    }
    let second = bound(&stated.local, instance).ok_or_else(|| {
        let name = Reader::name(super::authority::INSTANCE);
        format!("{name}: this host is {instance}")
    })?;
    let found = (disks.located)(second.as_str(), &disks.serial)?;
    let node = base.device.file_name().and_then(|node| node.to_str());
    if node != Some(found.namespace()) || !fits(base.bytes, found.capacity()) {
        let rule = "the second disk's block node, of KESTRIKE_CELL_BYTES and one block or more";
        return Err(format!("{}: {rule}", Reader::name("DEVICE")));
    }
    let area = (seams.root)(&base.device, &disks.serial, base.limit_s);
    blank("the second disk", area)?;
    if replacing {
        at_rest(lock, boot)?;
    }
    stored(dir)?;
    let key = standing_key(lock)?;
    let log = log_of(&stated.exercise, dir, (last, &open))?;
    let bounds = bounds(stated.signed.zone(), dir)?;
    let (mut client, (shard, host, _)) = crate::soak::gated_client(lock)?;
    let before = stood(&mut client, shard, (None, second))?;
    let lost = before.record.active;
    if before.record.reach != disks.reach || lost == second {
        let why = "the store's shard record states another reach, or names the second disk active";
        return Err(why.to_owned());
    }
    if before.versions[RECEIPT].is_some() {
        return Err(
            "a replacement receipt stands: an earlier loop began this change, and the cycle is cut"
                .to_owned(),
        );
    }
    let tenure = (&before.record, lost.as_str());
    if (intent.as_ref()).is_some_and(|intent| !intent.precedes(tenure, &slotted)) {
        return Err("the intent record is of another tenure than the store's".to_owned());
    }
    let instance = InstanceId::new(instance).ok_or_else(|| "the instance ID".to_owned())?;
    let listed = (host, instance, &key);
    let units = found.capacity() / IO_UNIT as u64;
    let disk = DiskEntry {
        host,
        volume: second,
        reach: disks.reach,
        units,
    };
    let zone = directory((shard, before.layout), listed, disk)?;
    let clocks = (seams.wall)().zip((seams.clock)());
    let epoch_us = clocks.and_then(|(wall, boot)| wall.checked_sub(boot));
    let epoch_us = epoch_us.ok_or_else(|| "the clocks".to_owned())?;
    let attached = attached(
        disks.reach,
        (lost, base.bytes / IO_UNIT as u64),
        (second, units),
    );
    let sources = Sources::new(listed, (entry, stated.reports), &attached, epoch_us)?;
    let watched = Watched {
        before: before.record,
        second,
        entry,
    };
    Ok(Admitted {
        client,
        bounds,
        zone,
        sources,
        watched,
        before,
        shard,
        last,
        open,
        ended,
        slotted,
        former,
        found,
        key,
        root: root.map(|(_, row)| row),
        log,
    })
}

fn looped(
    lock: &mut crate::bind::OwnerLock,
    base: &Base,
    stated: &Stated,
    disks: &Disks<'_>,
    seams: &Seams<'_>,
) -> Result<Value, (i32, String)> {
    let Admitted {
        client,
        bounds,
        zone,
        mut sources,
        watched,
        before,
        shard,
        last,
        open,
        ended,
        slotted,
        former,
        found,
        key,
        root,
        log,
    } = admitted(lock, base, stated, disks, seams).map_err(|why| (2, why))?;
    let failed = |why: String| (1, why);
    let anchored = lock.directory().anchored();
    let dir = anchored.as_path();
    let replacing = stated.exercise.event == Event::Replace;
    let (lost, second, entry) = (before.record.active, watched.second, watched.entry);
    let pace = (bounds.config().tick_us, bounds.config().stopped_dwell_us);
    let timed = (seams.clock, seams.wait);
    let cut = |why: String| failed(format!("{why}; {CUT}"));
    let ran = run(client, (bounds, &zone), &mut sources, &watched, timed).map_err(cut)?;
    let (mut client, _) = crate::soak::gated_client(lock).map_err(cut)?;
    let after = stood(&mut client, shard, (Some(lost), second)).map_err(cut)?;
    drop(client);
    let moved = watched.succeeded(&after.record) && after.state == VolumeState::Retired;
    let ok = holds(&ran, replacing, (moved, after == before), pace);
    let slot = |volume: &str, serial: &str| {
        let found = (disks.located)(volume, serial).ok();
        found.map(|found| found.bdf().to_owned())
    };
    let shown = UNSHOWN.iter().filter(|line| match **line {
        ONE_REPORT => stated.reports == Reports::One,
        LABEL => disks.reach == Reach::Attached,
        NAMED => stated.other.is_some(),
        _ => true,
    });
    let value = json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": last,
        "caller": "zone-loop",
        "event": if replacing { "replace" } else { "none" },
        "evidence": match entry.metadata {
            Some(read) if moved && waited(&ran, pace.1) => format!("the owner's parked entry: {read:?}"),
            _ => "none".to_owned(),
        },
        "other": stated.other,
        "entry": {
            "phase": entry.phase.map(|phase| format!("{phase:?}")),
            "ended": entry.ended.map(|ended| format!("{ended:?}")),
            "metadata": entry.metadata.map(|read| format!("{read:?}")),
            "tenure": entry.tenure.map(|(generation, epoch)| (generation.get(), epoch.get())),
        },
        "last_status": ended,
        "disk": {"serial": slotted, "slot": slot(lost.as_str(), &slotted)},
        "former": former,
        "second": {"serial": disks.serial, "slot": found.bdf(), "volume": second.as_str()},
        "tenure": {"before": tenure(&before.record), "after": tenure(&after.record)},
        "versions": {"before": before.versions, "after": after.versions},
        "reports": {"mode": stated.reports.word(), "sealed": sources.sealed},
        "surveys": {"made": ran.surveys, "whole": ran.whole, "discarded": ran.discarded},
        "boot_id": seams.identity.as_ref().map(|(_, boot)| boot),
        "boottime_us": [ran.boot_us.0, ran.boot_us.1],
        "dwell": {
            "limit_us": pace.1,
            "parked_us": ran.parked_us,
            "began_us": ran.began_us,
            "moved_us": ran.moved_us,
        },
        "survey_read": ran.read.as_ref().map(tenure),
        "log": {"bound": log, "length": delta_blocks(&before.layout)},
        "called": ran.called,
        "root": root,
        "stand_ins": STAND_INS,
        "unshown": shown.collect::<Vec<_>>(),
        "sibling": stated.sibling,
        "moved": moved,
        "ok": ok,
    });
    let name = record_name(LOOP, last);
    let ended = |why: String| match after == before {
        true => failed(why),
        false => cut(why),
    };
    state::lodged_first(dir, &name, format!("{value}\n").as_bytes())
        .map_err(|error| ended(format!("{name}: {:?}", error.kind())))?;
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
            .map_err(|why| cut(format!("{why}; {name} stands")))?;
    }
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
