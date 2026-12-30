//! Table tests of the deploy gate over a fixture zone of four hosts in two colors.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::failover::arbiter::Partition;
use crate::failover::records::Host;
use crate::failover::records::{ERA, NamedCheckpoint, ShardRecord, VolumeId};
use crate::failover::report::tests::{bare, unavailable_headroom, unobserved};
use crate::failover::report::{
    BuildIdentity, Exit, ExitOperation, ExitStatus, Gauge, Headroom, Health, HostReport, HostState,
    Metadata, Phase, RecordedRole, Recovery, RecoveryKind, RecoveryOutcome, Resume, Retention,
    VolumeEntry, Withdrawal, WriterId,
};
use crate::failover::serving::State as Serving;
use crate::failover::sim::{host, instance_of_host};
use crate::failover::standbys::tests::shard_record;
use crate::failover::standbys::{Need, Zone};
use crate::failover::zone_loop::directory::{Color, Placement};
use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeCondition, VolumeStatus};
use crate::failover::zone_loop::sources::ListedVolume;
use crate::failover::zone_loop::status::{Blocker, EnrollPhase, ShardState};
use crate::net::ownership::{ActivatedEpoch, Shard, session_of};

#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod abandoned;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod bad_build;
mod baseline;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod changed;
mod complete;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod debt;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod detail;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod ended;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod ends;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod ends_beside;
mod gate;
mod handed;
mod handover;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod histories;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod host_move;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod landed;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod left;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod moved;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod moves;
mod names;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod operator_hold;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod order;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod outrun;
mod own_build;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod own_rolls;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod owner_ends;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod pairs;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod pairs_onset;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod parked;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod presumed;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod print;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod readings;
mod refused;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod release;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod reopen;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod rule_rows;
mod rules;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod send;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod standstill;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod stood;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod succession;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod sweep;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod unhealthy;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod unknown_build;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod unsent;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod wait;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod way_back;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod ways_on;
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod wide;

pub(crate) use self::gate::{admitted_pairs, solo, tick, with_row};
pub(crate) use self::own_build::{reads_above, writes_above};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    BothInFlight,
    TimeoutFreesSlot,
    ColdOnMismatch,
    MissingReportIsHealthy,
    /// `grade` reads every admitted action healthy with full evidence, its restart unread.
    UnrestartedIsHealthy,
    /// The admission checks accept every shard the candidate owns whatever its standby's state.
    StandbyUnchecked,
    /// A refused or held restart of an admitted action latches no halt.
    RefusalUnread,
    /// A color reads done once each shard of its hosts holds basic evidence.
    ColorOnBasic,
    /// The canary releases its release's next action on basic evidence.
    CanaryOnBasic,
    /// Every color after a release's first reads done, whatever the shards of its hosts hold.
    LaterColorDone,
    /// `grade` reads an admitted action healthy with full evidence once the record names its serving host owner
    /// above the admitted attempt count, the host's report unread.
    HealthyAtBump,
    /// A zone host with no fresh report naming its build holds no wave and no restart's delivery.
    BuildUnread,
    /// The build inputs of a finished release refuse no handoff and latch no halt.
    FinishedBuildsUnread,
    /// The admission checks pass every volume of a shard the view omits, by a report or by the volume listing.
    OmittedUnread,
    /// The admission checks pass every host the volume listing leaves attached to a volume of a shard the view
    /// omits, where the host's own report lists none.
    ListingUnread,
    DisplacedUnread,
    OwnBuildUnread,
    /// The gate skips this family's row when comparing its own build.
    OwnRowOut(Family),
    HostRowOut(Family),
    SavedUnread,
    EndsUncompared,
    NamesByCheck,
    PairsUnread,
    PairHoldUnread,
}

thread_local! {
    static PLANTED: Cell<Option<Plant>> = const { Cell::new(None) };
    static CHANGED: Cell<bool> = const { Cell::new(false) };
    static ORDERS: Cell<u32> = const { Cell::new(0) };
    static WALKS: Cell<usize> = const { Cell::new(0) };
    static LISTINGS: Cell<usize> = const { Cell::new(0) };
}

pub(crate) const RUN_S: u32 = 1_000;

pub(crate) fn mint() -> Order {
    ORDERS.with(|minted| {
        minted.set(minted.get() + 1);
        Order::of(RUN_S, minted.get())
    })
}

pub(crate) fn resumption() -> Command {
    Command::Resume { order: mint() }
}

pub(crate) fn anew(command: Command) -> Command {
    at(mint(), command)
}

pub(crate) const EARLY: Order = Order::of(RUN_S - 1, 1);

pub(crate) fn at(to: Order, mut command: Command) -> Command {
    if let Command::Start { order, .. }
    | Command::Rollback { order, .. }
    | Command::Resume { order } = &mut command
    {
        *order = to;
    }
    command
}

pub(super) fn walked() {
    WALKS.with(|cell| cell.set(cell.get() + 1));
}

pub(crate) fn walks() -> usize {
    WALKS.with(|cell| cell.replace(0))
}

pub(super) fn listing_read() {
    LISTINGS.with(|cell| cell.set(cell.get() + 1));
}

pub(crate) fn listing_reads() -> usize {
    LISTINGS.with(|cell| cell.replace(0))
}

pub(super) fn planted(plant: Plant) -> bool {
    PLANTED.with(Cell::get) == Some(plant)
}

/// Whether `plant` is armed, read by a branch that then returns the planted verdict in place of its rule's.
/// `differs` tells whether the rule's own verdict is another than the planted one. It runs only for an armed plant,
/// with the plant put aside, so it may call the rule itself. An armed plant whose rule's verdict differs sets
/// [`changed`].
pub(super) fn replaces(plant: Plant, differs: impl FnOnce() -> bool) -> bool {
    if !planted(plant) {
        return false;
    }
    PLANTED.with(|cell| cell.set(None));
    let differs = differs();
    PLANTED.with(|cell| cell.set(Some(plant)));
    if differs {
        CHANGED.with(|cell| cell.set(true));
    }
    true
}

/// Whether a planted branch returned another verdict than its rule on this thread since [`with_plant`] last armed a
/// plant. The reading covers the plants whose branches call [`replaces`]: `BothInFlight`, `UnrestartedIsHealthy`,
/// `StandbyUnchecked`, `RefusalUnread`, `ColorOnBasic`, `CanaryOnBasic`, `LaterColorDone`, `HealthyAtBump`,
/// `OmittedUnread` and `ListingUnread`. It stays false under `TimeoutFreesSlot`, `ColdOnMismatch`,
/// `MissingReportIsHealthy`, `BuildUnread` and `FinishedBuildsUnread`.
pub(crate) fn changed() -> bool {
    CHANGED.with(Cell::get)
}

/// Runs `f` with `plant` armed on this thread, and clears [`changed`] first.
pub(crate) fn with_plant<T>(plant: Plant, f: impl FnOnce() -> T) -> T {
    CHANGED.with(|cell| cell.set(false));
    PLANTED.with(|cell| cell.set(Some(plant)));
    let out = f();
    PLANTED.with(|cell| cell.set(None));
    out
}

pub(crate) const ZONE: Zone = Zone(1);
pub(crate) const OLD: [u8; 32] = [0x0D; 32];
pub(crate) const NEW: [u8; 32] = [0x1E; 32];
pub(crate) const A: Color = Color(1);
pub(crate) const B: Color = Color(2);

pub(crate) fn shard(number: u32) -> Shard {
    Shard::new(number).unwrap()
}

#[derive(Debug, Clone)]
pub(crate) struct Hosted {
    pub(crate) placement: Placement,
    pub(crate) digest: Option<[u8; 32]>,
    pub(crate) boot: u8,
    pub(crate) sequence: u64,
    pub(crate) fresh: bool,
    pub(crate) reported: bool,
    pub(crate) recovery: Gauge,
    pub(crate) schema: u16,
}

#[derive(Debug, Clone)]
pub(crate) struct World {
    pub(crate) now_us: u64,
    pub(crate) hosts: BTreeMap<Host, Hosted>,
    pub(crate) records: BTreeMap<Shard, ShardRecord>,
    pub(crate) states: BTreeMap<Shard, (ShardState, Option<Blocker>)>,
    pub(crate) entries: BTreeMap<Shard, VolumeEntry>,
    pub(crate) inputs: Inputs,
    pub(crate) unenrolled: Vec<Shard>,
    pub(crate) unlisted: Vec<Shard>,
    /// Shards whose named standby reports its standby entry for another volume than the record's active one.
    pub(crate) misplaced: Vec<Shard>,
    /// Shards whose standby's entry reads this value for `named`, where the standby's wait publishes `Some(true)`.
    pub(crate) unnamed: Vec<(Shard, Option<bool>)>,
    pub(crate) detached: Vec<Shard>,
    /// Shards whose standby's entry reads the phase `Parked`, where the standby's wait publishes `Standby`.
    pub(crate) parked: Vec<Shard>,
    pub(crate) unread: Vec<Shard>,
    pub(crate) capped: Vec<Shard>,
    /// Entries a host keeps reporting for a shard it no longer owns: a transfer's outgoing owner and its exit.
    pub(crate) departed: Vec<(Host, VolumeEntry)>,
    /// Hosts still report volumes for these shards when the directory omits them from the view.
    pub(crate) omitted: Vec<Shard>,
    /// What the tick's volume listing reads of [`World::rows`]; `None` is a failed listing.
    pub(crate) relist: Relist,
    /// Hosts the directory retired: the view lists none of them, and the observation carries their reports.
    pub(crate) retired: Vec<Host>,
    /// Shards whose owner's report holds no entry of them, as the report of a restarted owner process can.
    pub(crate) unreported: Vec<Shard>,
    /// The directory revision the view carries.
    pub(crate) directory: u64,
    /// Hosts whose report states the health bit `Unhealthy`.
    pub(crate) unhealthy: Vec<Host>,
    /// The hosts the view hands the gate as lost with a terminated instance.
    pub(crate) terminated: Vec<Host>,
    reports: Vec<HostReport>,
    listed: Option<Vec<ListedVolume>>,
}

pub(crate) type Relist = fn(Vec<ListedVolume>) -> Option<Vec<ListedVolume>>;

pub(crate) fn volume(name: &str) -> VolumeId {
    VolumeId::new(name).unwrap()
}

/// The volume of [`sixth`].
pub(crate) const SIXTH: &str = "vol-06";

/// A record of shard 6 on a volume of its own; the fixture's other records share one volume.
pub(crate) fn sixth(owner: u64, standby: u64) -> ShardRecord {
    ShardRecord {
        active: volume(SIXTH),
        ..shard_record(6, owner, Some(standby))
    }
}

/// The listing with no row of [`SIXTH`].
pub(crate) fn rowless(mut rows: Vec<ListedVolume>) -> Option<Vec<ListedVolume>> {
    rows.retain(|row| row.volume != volume(SIXTH));
    Some(rows)
}

/// The listing with host 1 detached from [`SIXTH`].
pub(crate) fn owner_alone(mut rows: Vec<ListedVolume>) -> Option<Vec<ListedVolume>> {
    let detached = instance_of_host(host(1));
    for row in rows.iter_mut().filter(|row| row.volume == volume(SIXTH)) {
        row.attachments.retain(|id| id != detached.as_str());
    }
    Some(rows)
}

pub(crate) fn placed(partition: u32, color: Color) -> Placement {
    Placement {
        zone: ZONE,
        partition: Partition(partition),
        color,
    }
}

pub(crate) fn serving_entry(record: &ShardRecord) -> VolumeEntry {
    VolumeEntry {
        volume: record.active,
        shard: record.shard,
        tenure: Some((
            record.generation,
            ActivatedEpoch::new(record.attempts * 2).unwrap(),
        )),
        serving: Some(Serving::Serving),
        served: Some(10),
        read_defects: Some(0),
        metadata: Some(Metadata::Open),
        retention: kept(),
        recovery: Recovery {
            outcome: Some(RecoveryOutcome::Completed),
            ..Recovery::UNAVAILABLE
        },
        ..bare("vol-0a", RecordedRole::Owner)
    }
}

/// The entry a waiting standby publishes for `record`: phase `Standby` and the standby role on the record's active
/// volume, named by the record.
pub(crate) fn standby_entry(record: &ShardRecord) -> VolumeEntry {
    VolumeEntry {
        volume: record.active,
        shard: record.shard,
        named: Some(true),
        phase: Some(Phase::Standby),
        ..bare("vol-0a", RecordedRole::Standby)
    }
}

impl World {
    pub(crate) fn new() -> Self {
        let hosts = [(1, A), (2, A), (3, B), (4, B)]
            .into_iter()
            .map(|(number, color)| {
                let hosted = Hosted {
                    placement: placed(number as u32, color),
                    digest: Some(OLD),
                    boot: 1,
                    sequence: 1,
                    fresh: true,
                    reported: true,
                    recovery: Gauge::known(0, 1),
                    schema: crate::failover::report::READS.0,
                };
                (host(number), hosted)
            })
            .collect();
        let mut world = Self {
            now_us: 1_000,
            hosts,
            records: BTreeMap::new(),
            states: BTreeMap::new(),
            entries: BTreeMap::new(),
            inputs: Inputs {
                store: true,
                control_plane: true,
                inventory: true,
                ..Inputs::default()
            },
            unenrolled: Vec::new(),
            unlisted: Vec::new(),
            misplaced: Vec::new(),
            unnamed: Vec::new(),
            detached: Vec::new(),
            parked: Vec::new(),
            unread: Vec::new(),
            capped: Vec::new(),
            departed: Vec::new(),
            omitted: Vec::new(),
            relist: Some,
            retired: Vec::new(),
            unreported: Vec::new(),
            directory: 1,
            unhealthy: Vec::new(),
            terminated: Vec::new(),
            reports: Vec::new(),
            listed: None,
        };
        for (number, owner, standby) in [(1, 1, 3), (2, 2, 4), (3, 3, 1), (4, 4, 2), (5, 1, 4)] {
            world.put(shard_record(number, owner, Some(standby)));
        }
        world
    }

    pub(crate) fn put(&mut self, record: ShardRecord) {
        let at = record.shard;
        self.entries.insert(at, serving_entry(&record));
        self.states.insert(at, (ShardState::Protected, None));
        self.records.insert(at, record);
    }

    pub(crate) fn report(&self, number: Host) -> HostReport {
        let hosted = &self.hosts[&number];
        let headroom = Headroom {
            recovery: hosted.recovery,
            ..unavailable_headroom()
        };
        let build = BuildIdentity {
            era: ERA,
            digest: hosted.digest,
        };
        let owned = (self.records.values())
            .filter(|record| record.owner == number)
            .filter(|record| !self.unreported.contains(&record.shard))
            .map(|record| self.entries[&record.shard]);
        let standing = (self.records.values())
            .filter(|record| record.standby == Some(number))
            .filter(|record| !self.unlisted.contains(&record.shard))
            .map(|record| {
                let mut entry = standby_entry(record);
                if self.misplaced.contains(&record.shard) {
                    entry.volume = crate::failover::records::VolumeId::new("vol-0f").unwrap();
                }
                if let Some((_, named)) = self.unnamed.iter().find(|(of, _)| *of == record.shard) {
                    entry.named = *named;
                }
                if self.parked.contains(&record.shard) {
                    entry.phase = Some(Phase::Parked);
                }
                if self.detached.contains(&record.shard) {
                    entry.readiness = Some(crate::storage::Readiness::Detached);
                }
                entry
            });
        let departed = (self.departed.iter())
            .filter(|(at, _)| *at == number)
            .map(|(_, entry)| *entry);
        let entries = owned.chain(standing).chain(departed).collect();
        HostReport {
            schema: hosted.schema,
            writer: WriterId {
                host: number,
                boot: [hosted.boot; 16],
            },
            sequence: hosted.sequence,
            sealed_at_us: self.now_us,
            host: HostState {
                health: (self.unhealthy.contains(&number)).then_some(Health::Unhealthy),
                ..unobserved(build, headroom)
            },
            entries,
        }
    }

    /// One listing row per active volume of the records, a shard the view omits included, attached to the
    /// instance of each owner and each named standby of a record on that volume.
    pub(crate) fn rows(&self) -> Vec<ListedVolume> {
        let mut holders: BTreeMap<VolumeId, BTreeSet<Host>> = BTreeMap::new();
        for record in self.records.values() {
            let hosts = holders.entry(record.active).or_default();
            hosts.insert(record.owner);
            hosts.extend(record.standby);
        }
        let row = |(volume, hosts): (VolumeId, BTreeSet<Host>)| ListedVolume {
            volume,
            condition: VolumeCondition {
                state: ListedVolumeState::InUse,
                status: VolumeStatus::Ok,
            },
            attachments: (hosts.into_iter())
                .map(|host| instance_of_host(host).as_str().to_owned())
                .collect(),
            units: 1,
            layout: None,
        };
        holders.into_iter().map(row).collect()
    }

    pub(crate) fn observation(&mut self) -> Observation<'_> {
        let reported: Vec<Host> = (self.hosts.iter())
            .filter(|(_, hosted)| hosted.reported)
            .map(|(&number, _)| number)
            .collect();
        self.reports = reported.iter().map(|&number| self.report(number)).collect();
        self.listed = (self.relist)(self.rows());
        let hosts = (self.hosts.iter())
            .filter(|(number, _)| !self.retired.contains(number))
            .map(|(&number, hosted)| HostFact {
                host: number,
                instance: instance_of_host(number),
                placement: hosted.placement,
                report: (self.reports.iter()).find(|report| report.writer.host == number),
                fresh: hosted.fresh,
            })
            .collect();
        let shards = (self.records.values())
            .filter(|record| !self.omitted.contains(&record.shard))
            .map(|record| {
                let (state, blocker) = self.states[&record.shard];
                ShardFact {
                    shard: record.shard,
                    record: (!self.unread.contains(&record.shard)).then_some(record),
                    state,
                    blocker,
                    enrolled: !self.unenrolled.contains(&record.shard),
                    capped: self.capped.contains(&record.shard),
                }
            })
            .collect();
        Observation {
            now_us: self.now_us,
            zone: ZONE,
            directory: self.directory,
            hosts,
            shards,
            volumes: self.listed.as_deref(),
            retired: (self.reports.iter())
                .filter(|report| self.retired.contains(&report.writer.host))
                .collect(),
            retirees: self.retired.clone(),
            terminated: self.terminated.clone(),
            inputs: self.inputs,
        }
    }

    /// Completes `action`: a restart bumps the record once on its host; a transfer has its outgoing owner report
    /// the exit exited behind its planned withdrawal, writes the transfer's tenure, and its target's own bump one
    /// above it, where the target's entry reports the completed lineage recovery of that bump.
    pub(crate) fn complete(&mut self, action: &Action) {
        let (at, ..) = action.shard;
        let (serving, bumps, kind) = match action.kind {
            ActionKind::Restart { .. } => (action.host, 1, None),
            ActionKind::Transfer { target } => {
                let left = departed(self.entries[&at], action.id);
                self.departed.push((action.host, left));
                (target, 2, Some(RecoveryKind::Lineage))
            }
        };
        let record = self.records.get_mut(&at).unwrap();
        record.attempts += bumps;
        record.owner = serving;
        let session = session_of(record.generation.get() as u32, record.attempts * 2);
        record.checkpoint = Some(NamedCheckpoint {
            session,
            ..NamedCheckpoint::default()
        });
        let record = *record;
        let mut entry = serving_entry(&record);
        entry.recovery.kind = kind;
        self.entries.insert(at, entry);
        let reported = self.hosts[&serving].digest;
        self.renew(serving);
        if matches!(action.kind, ActionKind::Transfer { .. }) {
            self.hosts.get_mut(&serving).unwrap().digest = reported;
        }
    }

    pub(crate) fn renew(&mut self, number: Host) {
        let hosted = self.hosts.get_mut(&number).unwrap();
        hosted.digest = Some(NEW);
        hosted.boot += 1;
        hosted.sequence += 1;
    }

    pub(crate) fn entry(&mut self, at: u32) -> &mut VolumeEntry {
        self.entries.get_mut(&shard(at)).unwrap()
    }

    pub(crate) fn later(&mut self, by_us: u64) {
        self.now_us += by_us;
        for hosted in self.hosts.values_mut() {
            hosted.sequence += 1;
        }
    }
}

pub(crate) fn bounds() -> Bounds {
    Bounds::new(1, 1, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap()
}

pub(crate) fn release(id: u64, target: [u8; 32]) -> Release {
    let current = FormatSet::current();
    Release {
        id,
        target,
        configuration: [0x22; 32],
        policy: 1,
        colors: vec![A, B],
        formats: vec![(OLD, current), (NEW, current)],
    }
}

pub(crate) fn start(color: Color, release: Release) -> Command {
    Command::Start {
        order: mint(),
        authorization: Authorization {
            wave: Wave { zone: ZONE, color },
            target: release.target,
            until_us: 1_000_000_000,
        },
        release,
    }
}

pub(crate) fn renewal(color: Color, release: Release, by: u64) -> Command {
    Command::Start {
        order: mint(),
        authorization: Authorization {
            wave: Wave { zone: ZONE, color },
            target: release.target,
            until_us: 1_000_000_000 + by,
        },
        release,
    }
}

pub(crate) fn gate() -> Gate {
    let mut gate = Gate::new(bounds());
    gate.rebuild([], [], None, 0).unwrap();
    gate
}

pub(crate) fn operation(byte: u8) -> ExitOperation {
    ExitOperation::new([byte; 16]).unwrap()
}

pub(crate) fn exit(operation: ExitOperation, status: ExitStatus) -> Option<Exit> {
    Some(Exit { operation, status })
}

/// The fixture's entry for the outgoing owner of a completed transfer: `owned`, the fixture's serving entry, with
/// no role, no serving state and no recovery part, the exit of `id` exited and the planned cause. It is the
/// fixture's shape and no entry an owner reports: an owner's entry holds its authority's state beside the cause.
/// The gate's first kept reading takes the exit's label and the cause and reads no state.
pub(crate) fn departed(owned: VolumeEntry, id: ExitOperation) -> VolumeEntry {
    VolumeEntry {
        role: None,
        serving: None,
        exit: exit(id, ExitStatus::Exited),
        withdrawal: Some(Withdrawal::Planned),
        recovery: Recovery::UNAVAILABLE,
        ..owned
    }
}

pub(crate) fn resumed_in_place(world: &mut World, action: &Action, operation: ExitOperation) {
    let (at, generation, attempts) = action.shard;
    let mark = exit(operation, resumed());
    let owned = world.records.contains_key(&at);
    match world.entries.get_mut(&at).filter(|_| owned) {
        Some(entry) => entry.exit = mark,
        None => {
            let entry = VolumeEntry {
                volume: action.volume,
                shard: at,
                tenure: Some((generation, ActivatedEpoch::new(attempts * 2).unwrap())),
                exit: mark,
                ..bare("vol-0a", RecordedRole::Owner)
            };
            world.departed.push((action.host, entry));
        }
    }
}

pub(crate) fn damaged() -> Option<Retention> {
    Some(Retention {
        first_damage: Some(crate::failover::report::Damage::Chunk),
        installed: Some(1),
        omitted: Some(0),
        expired: Some(0),
        held_units: 0,
        failed_units: 0,
        unread_units: 0,
        disputed_units: Some(0),
        disputed_blocks: Some(0),
        suffix_damage: 0,
        suffix_tails: 0,
        suffix_dropped: 0,
        suffix_unread: 0,
        suffix_wide: None,
        slot_superseded: 0,
        slot_withheld: 0,
    })
}

pub(crate) fn kept() -> Option<Retention> {
    damaged().map(|account| Retention {
        first_damage: None,
        ..account
    })
}

pub(crate) fn enrolling(number: u64) -> ShardState {
    ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Reserved,
        host: host(number),
    }
}

pub(crate) fn resumed() -> ExitStatus {
    ExitStatus::Resumed(Resume::Cut)
}
