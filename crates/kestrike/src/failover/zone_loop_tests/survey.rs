use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::failover::loss::Health;
use crate::failover::loss::tests::receipt;
use crate::failover::reconcile::{Reconciler, StandbyGate, end_ready};
use crate::failover::records::{
    ERA, EventKind, Host, Layout, Record, RecordedPair, ShardRecord, VolumeId, VolumeRecord,
    VolumeState, attachment_key,
};
use crate::failover::report::{
    Gauge, Hold, HostReport, Phase as OwnerPhase, RecoveryCheck, RecoveryKind, VolumeEntry,
    Withdrawal,
};
use crate::failover::retire::Target;
use crate::failover::sim::{host, instance_of_host, layout};
use crate::failover::standbys::tests::{report_of, roomy};
use crate::failover::standbys::{Attach, Census, Closed, Need, Population, Zone, own_entry_closed};
use crate::failover::takeover::tests::{c_host, c_pair};
use crate::failover::zone_loop::config::{Fraction, ZoneBounds};
use crate::failover::zone_loop::directory::{
    Color, Directory, DirectoryState, HostEntry, Listing, SuccessionRefusal,
};
use crate::failover::zone_loop::evidence::{
    HostEvidence, ListedVolumeState, VolumeCondition, VolumeJudgement, VolumeStatus,
};
use crate::failover::zone_loop::observe::{
    Completeness, HostView, Observation, ObservationId, ShardRecords, ShardView, Source, ZoneView,
};
use crate::failover::zone_loop::plan::{
    Context, Debts, FRESH_FIRST, Moves, Plan, STATEMENT_VISITS, Step, Survey, UNVERIFIED_AS_DEVICE,
    Unit, plan, presized,
};
use crate::failover::zone_loop::slot::{MOVES_MAX, Slots};
use crate::failover::zone_loop::sources::{ListedVolume, Unreachable};
use crate::failover::zone_loop::status::{
    Blocker, EnrollPhase, Exposure, Holds, ShardState, ShardStatus, VerdictCounts, ZoneStatus,
};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
use crate::storage::store::sim::{Arm, AsProvisioner, AsReconciler, MemLog};
use crate::storage::store::{Client, Key, Refusal as StoreRefusal, StoreError};
use crate::storage::store_tests::{OWNER, record};

use super::config::config_of;
use super::directory::{entry, instance, report_keys, shard_entry};
use super::observe::{Fixture, S, START, ZONE, volume};
use super::world::Event;

fn shard(number: u32) -> Shard {
    Shard::new(number).unwrap()
}

fn bind(volume: &mut VolumeRecord, number: u64) {
    let seq = volume.live(host(number)).unwrap();
    let event = volume.events.iter_mut().find(|event| event.seq == seq);
    event.unwrap().instance = Some(instance(number));
}

fn placed(number: u64, partition: u32, color: u16) -> HostEntry {
    let mut placed = entry(number, partition);
    placed.placement.color = Color(color);
    placed
}

/// The owner 11 in partition 2 and color 1, and candidates 12 to 20 in partition `n % 3` and color `n % 2`.
fn hosts() -> Vec<HostEntry> {
    (OWNER..=20)
        .map(|n| placed(n, (n % 3) as u32, (n % 2) as u16))
        .collect()
}

pub(super) struct Scene {
    pub(super) listing: Listing,
    pub(super) verdicts: BTreeMap<u64, HostEvidence>,
    pub(super) reports: BTreeMap<u64, HostReport>,
    /// The loop time of a host's last report advance; a host absent from the map stamps its advance in the survey
    /// that plans.
    advanced: BTreeMap<u64, Option<u64>>,
    /// The loop time of a host's last answered report read ahead of that advance; a host absent from the map
    /// answered in the survey that plans.
    preceded: BTreeMap<u64, Option<u64>>,
    pub(super) shards: Vec<ShardRecords>,
    census: Census,
    volumes: Vec<ListedVolume>,
}

fn shard_record(number: u32, owner: u64, standby: Option<u64>) -> ShardRecord {
    ShardRecord {
        shard: shard(number),
        active: volume(number),
        owner: host(owner),
        attempts: 1,
        spare: None,
        standby: standby.map(host),
        ..record()
    }
}

/// The fixture history's first entry, under `OWNER`, passes to the requested owner when the active volume holds no
/// event of that owner.
pub(super) fn records(
    number: u32,
    owner: u64,
    standby: Option<u64>,
    active: VolumeRecord,
) -> ShardRecords {
    let mut records = unattached(number, owner, standby, active);
    let active = &mut records.active;
    if active.latest(host(owner)).is_none()
        && let Some(first) = active.events.first_mut()
    {
        let sentinel = first.host;
        first.host = host(owner);
        for recorded in active.pairs.iter_mut().filter(|pair| pair.host == sentinel) {
            recorded.host = host(owner);
        }
    }
    if let Some(standby) = standby.filter(|&standby| active.live(host(standby)).is_none()) {
        let seq = active.push(EventKind::Attach, host(standby), ERA).unwrap();
        let pair = crate::failover::evidence::Pair {
            exhid: crate::failover::evidence_tests::exhid(standby as u8),
            key: attachment_key(seq).unwrap(),
        };
        active.pairs.push(RecordedPair {
            host: host(standby),
            pair,
            attach: seq,
            limits: None,
        });
        assert!(VolumeRecord::decode(&active.encode()).is_ok());
    }
    records
}

/// Records a pair for `standby`'s live attach of `volume` under that attach's key, as the host's enrollment does.
fn enrolled(volume: &mut VolumeRecord, standby: Host) {
    let attach = volume.live(standby).unwrap();
    volume.pairs.push(RecordedPair {
        host: standby,
        pair: crate::failover::evidence::Pair {
            exhid: crate::failover::evidence_tests::exhid(standby.get() as u8),
            key: attachment_key(attach).unwrap(),
        },
        attach,
        limits: None,
    });
}

/// Shard `number`'s records under `OWNER`, the host of the fixture history's first entry and pair, naming `standby`,
/// whose live attach of the active volume holds no enrolled pair, as after its ended entry is recorded again.
fn reattached(number: u32, standby: u64) -> ShardRecords {
    let mut records = unattached(number, OWNER, Some(standby), volume_record());
    records
        .active
        .push(EventKind::Attach, host(standby), ERA)
        .unwrap();
    records
}

fn serves(record: &ShardRecord) -> VolumeEntry {
    let (shard, generation) = (record.shard.get(), record.generation.get());
    VolumeEntry {
        serving: Some(crate::failover::serving::State::Serving),
        phase: Some(crate::failover::report::Phase::Serving),
        ..super::observe::entry(record.active.as_str(), shard, generation, record.attempts)
    }
}

fn unattached(number: u32, owner: u64, standby: Option<u64>, active: VolumeRecord) -> ShardRecords {
    let active = VolumeRecord {
        volume: volume(number),
        shard: Some(shard(number)),
        ..active
    };
    let record = shard_record(number, owner, standby);
    ShardRecords {
        record,
        receipt_version: None,
        active,
        spare: None,
        receipt: None,
        replacement: None,
        page_zero: None,
        entries: vec![(record.owner, serves(&record))],
        held: false,
        unsent: false,
        unformatted: false,
        judgement: VolumeJudgement {
            health: Some(Health::Available),
            others: 0,
            complete: true,
            streak: u32::MAX,
            confirmed: true,
        },
    }
}

fn listed(volume: VolumeId, instances: &[u64]) -> ListedVolume {
    let state = match instances.is_empty() {
        true => ListedVolumeState::Available,
        false => ListedVolumeState::InUse,
    };
    ListedVolume {
        volume,
        condition: VolumeCondition {
            state,
            status: VolumeStatus::Ok,
        },
        attachments: (instances.iter())
            .map(|&n| instance(n).as_str().to_owned())
            .collect(),
        units: super::world::UNITS,
        layout: None,
    }
}

fn plenty(number: u64) -> HostReport {
    report_of(host(number), Gauge::known(0, 64), Gauge::known(0, 2))
}

impl Scene {
    pub(super) fn new(shards: Vec<ShardRecords>) -> Self {
        let hosts = hosts();
        let enrolled = |records: &ShardRecords| {
            let standby = records.record.standby;
            let pair = |host: &Host| records.active.enrolled(*host).is_some();
            let listed: Vec<u64> = standby
                .iter()
                .filter(|host| pair(host))
                .map(|host| host.get())
                .collect();
            listed
        };
        let volumes = (shards.iter())
            .map(|records| listed(records.record.active, &enrolled(records)))
            .collect();
        let listing = Listing {
            version: 1,
            zone: ZONE,
            zone_hold: false,
            host_roles_max: 10,
            shards: shards
                .iter()
                .map(|records| shard_entry(records.record.shard.get()))
                .collect(),
            hosts,
            disks: Vec::new(),
        };
        let numbers = listing.hosts.iter().map(|entry| entry.host.get());
        Self {
            verdicts: numbers.clone().map(|n| (n, HostEvidence::Live)).collect(),
            reports: numbers.map(|n| (n, plenty(n))).collect(),
            advanced: BTreeMap::new(),
            preceded: BTreeMap::new(),
            listing,
            shards,
            census: Census::empty(ZONE),
            volumes,
        }
    }

    fn list(&mut self, at: usize, number: u64) {
        let volume = self.shards[at].record.active;
        let mut rows = self.volumes.iter_mut();
        let row = rows.find(|row| row.volume == volume).unwrap();
        row.condition.state = ListedVolumeState::InUse;
        row.attachments.push(instance(number).as_str().to_owned());
    }

    fn standby_needs(count: u32) -> Self {
        Self::new(
            (1..=count)
                .map(|n| records(n, OWNER, None, volume_record()))
                .collect(),
        )
    }

    pub(super) fn observation(&self) -> Observation {
        // `plan` reads each shard's `active` as the volume record of its record's active volume.
        for ShardRecords { record, active, .. } in &self.shards {
            assert_eq!(active.volume, record.active, "shard {}", record.shard.get());
        }
        let keys = report_keys(&self.listing);
        let directory = Directory::new(self.listing.clone(), keys).unwrap();
        let hosts = (directory.hosts().iter())
            .map(|entry| HostView {
                entry: *entry,
                verdict: self.verdicts[&entry.host.get()],
                answered: true,
                read: true,
                report: self.reports.get(&entry.host.get()).cloned().map(Arc::new),
                advanced_us: (self.advanced.get(&entry.host.get()).copied())
                    .unwrap_or(Some(u64::MAX)),
                preceded_us: (self.preceded.get(&entry.host.get()).copied())
                    .unwrap_or(Some(u64::MAX)),
                unhealthy: 0,
                // A scene's lost host stands for one whose instance ended.
                down: self.verdicts[&entry.host.get()] == HostEvidence::Lost,
                held_us: 0,
                gap_us: None,
                over_us: 0,
                stated: None,
                last_stated: None,
            })
            .collect();
        let shards = (self.shards.iter())
            .map(|records| ShardView {
                shard: records.record.shard,
                owner: Some(records.record.owner),
                records: Ok(Some(records.clone())),
            })
            .collect();
        Observation {
            id: ObservationId::issue(),
            complete: Completeness {
                reports: true,
                instances: true,
                volumes: true,
                store: true,
            },
            answered: true,
            zone: Ok(ZoneView {
                directory,
                hosts,
                terminated: Vec::new(),
                late_instances: false,
                late_volumes: false,
                volumes: Ok(self.volumes.clone()),
                sighted: Vec::new(),
                census: Ok(self.census.clone()),
                shards,
                unnamed: Some(0),
                unjudged: 0,
                proved: BTreeMap::new(),
                disks: BTreeMap::new(),
                dropped: BTreeSet::new(),
                named: BTreeSet::new(),
                bound: BTreeSet::new(),
            }),
            dropped: 0,
            refused: Vec::new(),
            absent: Vec::new(),
            undecoded: Vec::new(),
        }
    }

    pub(super) fn plan_under(&self, bounds: &ZoneBounds) -> Plan {
        plan_with(&self.observation(), bounds)
    }

    fn plan(&self) -> Plan {
        self.plan_under(&bounds_with(|_| {}))
    }

    /// The plan of this scene under `bounds` on a loop whose last survey left `units` ([`Plan::units`]): the
    /// plan of the survey behind the one that counted and reserved them.
    fn plan_holding(&self, bounds: &ZoneBounds, units: &[(Shard, Host, Target)]) -> Plan {
        plan_holding(&self.observation(), bounds, units)
    }
}

/// The step by which the plan of a zone reclaims `host`'s entry of `active`: a [`Step::Detach`], a
/// [`Step::ReleaseAttach`] or none. The zone's one shard holds `record` and its active volume's record `active`, the
/// directory lists each host of `active`'s entries, live, and the volume's listing shows the instances that the
/// entries of `attached`'s hosts bind and no other.
pub(crate) fn planned_reclaim(
    record: &ShardRecord,
    active: &VolumeRecord,
    host: Host,
    attached: &BTreeSet<Host>,
) -> Option<Step> {
    let shard = record.shard;
    let mut scene = Scene::new(vec![ShardRecords {
        record: *record,
        active: active.clone(),
        entries: vec![(record.owner, serves(record))],
        ..unattached(shard.get(), record.owner.get(), None, active.clone())
    }]);
    let hosts: BTreeSet<Host> = active.events.iter().map(|event| event.host).collect();
    let row = |&host: &Host| HostEntry {
        instance: instance_of_host(host),
        ..entry(host.get(), host.get() as u32)
    };
    scene.listing.hosts = hosts.iter().map(row).collect();
    let numbers = || hosts.iter().map(|host| host.get());
    scene.verdicts = numbers().map(|n| (n, HostEvidence::Live)).collect();
    scene.reports = numbers().map(|n| (n, plenty(n))).collect();
    let shown = (active.events.iter()).filter(|event| attached.contains(&event.host));
    let bound = shown.filter_map(|event| event.instance);
    scene.volumes = vec![ListedVolume {
        attachments: bound.map(|id| id.as_str().to_owned()).collect(),
        ..listed(record.active, &[OWNER])
    }];
    let reclaims = [
        Step::Detach { shard, host },
        Step::ReleaseAttach { shard, host },
    ];
    let steps = scene.plan().steps;
    steps.into_iter().find(|step| reclaims.contains(step))
}

/// The plan of `observation` under `bounds` on a loop whose last survey left `units`.
fn plan_holding(
    observation: &Observation,
    bounds: &ZoneBounds,
    units: &[(Shard, Host, Target)],
) -> Plan {
    let exposure = Exposure::default();
    let context = Context {
        bounds,
        now_us: START,
        tick: 1,
        warming: false,
        starts: &BTreeMap::new(),
        exposure: &exposure,
        stuck: &BTreeSet::new(),
        overdue: &BTreeSet::new(),
        silent: &BTreeSet::new(),
        orphaned: &BTreeSet::new(),
        due: &BTreeSet::new(),
        slots: &Slots::default(),
        units,
        withheld: &BTreeMap::new(),
        unissued: &BTreeMap::new(),
        debts: &Debts::default(),
        moving: &Moves::NONE,
        unproven: &BTreeSet::new(),
        lapsed: &BTreeSet::new(),
        kept: &BTreeSet::new(),
        replacing: &BTreeSet::new(),
        stalled: &BTreeSet::new(),
        fenced: &BTreeSet::new(),
        taking: &BTreeSet::new(),
    };
    plan(observation, &context)
}

/// Every census slot of `observation`, as the units of a loop whose last survey counted each of them: a slot
/// whose clauses hold then keeps its unit, within `enroll_inflight_max`, as each plan of one observation here
/// reads it.
fn counted(observation: &Observation) -> Vec<(Shard, Host, Target)> {
    let census = (observation.zone.as_ref().ok()).and_then(|zone| zone.census.as_ref().ok());
    let slots = census.into_iter().flat_map(|census| census.entries());
    slots
        .map(|(shard, entry)| (shard, entry.host, entry.target))
        .collect()
}

fn plan_with(observation: &Observation, bounds: &ZoneBounds) -> Plan {
    plan_at(observation, bounds, START, &BTreeMap::new(), false)
}

fn plan_at(
    observation: &Observation,
    bounds: &ZoneBounds,
    now_us: u64,
    starts: &BTreeMap<(Shard, Host, VolumeId), u64>,
    warming: bool,
) -> Plan {
    let exposure = Exposure::default();
    let context = Context {
        bounds,
        now_us,
        tick: 1,
        warming,
        starts,
        exposure: &exposure,
        stuck: &BTreeSet::new(),
        overdue: &BTreeSet::new(),
        silent: &BTreeSet::new(),
        orphaned: &BTreeSet::new(),
        due: &BTreeSet::new(),
        slots: &Slots::default(),
        units: &counted(observation),
        withheld: &BTreeMap::new(),
        unissued: &BTreeMap::new(),
        debts: &Debts::default(),
        moving: &Moves::NONE,
        unproven: &BTreeSet::new(),
        lapsed: &BTreeSet::new(),
        kept: &BTreeSet::new(),
        replacing: &BTreeSet::new(),
        stalled: &BTreeSet::new(),
        fenced: &BTreeSet::new(),
        taking: &BTreeSet::new(),
    };
    plan(observation, &context)
}

/// The bounds of the default configuration of 64 shards after `change`. The plan reads no call budget, so the
/// helper raises `calls_per_tick` above the changed `enroll_inflight_max` where validation requires it.
pub(super) fn bounds_with(
    change: impl FnOnce(&mut crate::failover::zone_loop::config::ZoneConfig),
) -> ZoneBounds {
    let mut config = config_of(64);
    change(&mut config);
    config.calls_per_tick = config.calls_per_tick.max(config.enroll_inflight_max + 1);
    config.validate().unwrap()
}

/// The plan of `scene` at `START` with the shards `withheld` held by an unreleased transfer.
fn plan_withheld(scene: &Scene, bounds: &ZoneBounds, withheld: &[(u32, u64)]) -> Plan {
    let exposure = Exposure::default();
    let withheld: BTreeMap<Shard, Host> = (withheld.iter())
        .map(|&(number, target)| (shard(number), host(target)))
        .collect();
    let context = Context {
        bounds,
        now_us: START,
        tick: 1,
        warming: false,
        starts: &BTreeMap::new(),
        exposure: &exposure,
        stuck: &BTreeSet::new(),
        overdue: &BTreeSet::new(),
        silent: &BTreeSet::new(),
        orphaned: &BTreeSet::new(),
        due: &BTreeSet::new(),
        slots: &Slots::default(),
        units: &counted(&scene.observation()),
        withheld: &withheld,
        unissued: &BTreeMap::new(),
        debts: &Debts::default(),
        moving: &Moves::NONE,
        unproven: &BTreeSet::new(),
        lapsed: &BTreeSet::new(),
        kept: &BTreeSet::new(),
        replacing: &BTreeSet::new(),
        stalled: &BTreeSet::new(),
        fenced: &BTreeSet::new(),
        taking: &BTreeSet::new(),
    };
    plan(&scene.observation(), &context)
}

/// The plan of `scene` at `START` with the hosts `moving` under a move outside the deploy gate.
fn plan_moving(scene: &Scene, bounds: &ZoneBounds, moving: &[u64]) -> Plan {
    let moving = Moves::Known(moving.iter().map(|&number| host(number)).collect());
    plan_under_moves(scene, bounds, &moving)
}

/// The plan of `scene` at `START` under the loop's reading `moving` of the moves outside the deploy gate.
fn plan_under_moves(scene: &Scene, bounds: &ZoneBounds, moving: &Moves) -> Plan {
    plan_beside(scene, bounds, moving, &[])
}

/// [`plan_under_moves`] with a restart of each host of `unproven` in the deploy gate's flight.
fn plan_beside(scene: &Scene, bounds: &ZoneBounds, moving: &Moves, unproven: &[u64]) -> Plan {
    let exposure = Exposure::default();
    let context = Context {
        bounds,
        now_us: START,
        tick: 1,
        warming: false,
        starts: &BTreeMap::new(),
        exposure: &exposure,
        stuck: &BTreeSet::new(),
        overdue: &BTreeSet::new(),
        silent: &BTreeSet::new(),
        orphaned: &BTreeSet::new(),
        due: &BTreeSet::new(),
        slots: &Slots::default(),
        units: &counted(&scene.observation()),
        withheld: &BTreeMap::new(),
        unissued: &BTreeMap::new(),
        debts: &Debts::default(),
        moving,
        unproven: &unproven.iter().map(|&number| host(number)).collect(),
        lapsed: &BTreeSet::new(),
        kept: &BTreeSet::new(),
        replacing: &BTreeSet::new(),
        stalled: &BTreeSet::new(),
        fenced: &BTreeSet::new(),
        taking: &BTreeSet::new(),
    };
    plan(&scene.observation(), &context)
}

/// MOVE-EXCLUDED: with the host the plan would choose under a move outside the deploy gate, the plan chooses
/// another host as the shard's new standby, as a lost owner's fresh takeover host and as the host of a replacement
/// volume with no attach event. With every host under a move the shard reads `NoCandidate`.
#[test]
fn the_plan_chooses_no_host_under_a_move_as_a_new_standby_a_fresh_host_or_a_replacement_s_host() {
    let bounds = bounds_with(|_| {});
    let every = |scene: &Scene| -> Vec<u64> {
        (scene.listing.hosts.iter())
            .map(|entry| entry.host.get())
            .collect()
    };
    let lost_owner = || {
        let mut scene = Scene::standby_needs(1);
        scene.verdicts.insert(OWNER, HostEvidence::Lost);
        scene
    };
    for (need, scene) in [
        (Need::Standby, Scene::standby_needs(1)),
        (Need::Fresh, lost_owner()),
    ] {
        let [(1, first)] = reserves(&scene.plan())[..] else {
            panic!("{need:?}: one reservation");
        };
        let moved = plan_moving(&scene, &bounds, &[first]);
        let [(1, second)] = reserves(&moved)[..] else {
            panic!("{need:?}: one reservation beside the move");
        };
        assert_ne!(second, first, "{need:?}");
        let state = ShardState::Enrolling {
            need,
            phase: EnrollPhase::Unreserved,
            host: host(second),
        };
        assert_eq!(state_of(&moved, 1), (state, None), "{need:?}");
        let none = plan_moving(&scene, &bounds, &every(&scene));
        assert_eq!(reserves(&none), [], "{need:?}");
        let unplaced = (ShardState::NoCandidate, Some(Blocker::NoEligibleHost));
        assert_eq!(state_of(&none, 1), unplaced, "{need:?}");
        let mut slotted = scene;
        slotted.census = census_of(&[(slotted.shards[0].record, first)]);
        assert!(!slotted.plan().steps.is_empty(), "{need:?}");
        let held = plan_moving(&slotted, &bounds, &[first]);
        assert_eq!(held.steps, [], "{need:?}");
        let state = ShardState::Enrolling {
            need,
            phase: EnrollPhase::Reserved,
            host: host(first),
        };
        let refused = (state, Some(Blocker::NoEligibleHost));
        assert_eq!(state_of(&held, 1), refused, "{need:?}");
        let mut stale = slotted.shards[0].record;
        stale.attempts += 1;
        slotted.census = census_of(&[(stale, first)]);
        assert_eq!(reserves(&slotted.plan()), [(1, first)], "{need:?}");
        let refused = plan_moving(&slotted, &bounds, &[first]);
        assert_eq!(reserves(&refused), [], "{need:?}");
        assert_eq!(state_of(&refused, 1), unplaced, "{need:?}");
    }
    let mut scene = Scene::standby_needs(1);
    created_receipt(&mut scene.shards[0]);
    assert_eq!(replace_host(&scene.plan(), 1), Some(Some(host(OWNER))));
    let moved = replace_host(&plan_moving(&scene, &bounds, &[OWNER]), 1);
    let other = moved.flatten().expect("a replacement host beside the move");
    assert_ne!(other, host(OWNER));
    let both = plan_moving(&scene, &bounds, &[OWNER, other.get()]);
    let third = replace_host(&both, 1).flatten();
    assert!(third.is_some_and(|third| third != host(OWNER) && third != other));
    let none = plan_moving(&scene, &bounds, &every(&scene));
    assert_eq!(replace_host(&none, 1), Some(None));
}

/// UNPROVEN-LAST: the plan passes over the host it would choose while the gate's flight holds a restart of it, and
/// chooses it where every other host is under a move or has a restart in the flight too. The live owner keeps its
/// replacement.
#[test]
fn a_host_with_a_restart_in_the_gate_s_flight_takes_a_new_role_only_where_no_other_host_qualifies()
{
    let bounds = bounds_with(|_| {});
    let all = |scene: &Scene| -> Vec<u64> {
        let hosts = scene.listing.hosts.iter();
        hosts.map(|entry| entry.host.get()).collect()
    };
    let others = |scene: &Scene, left: u64| {
        let hosts = all(scene).into_iter().filter(|&number| number != left);
        Moves::Known(hosts.map(host).collect())
    };
    let mut lost = Scene::standby_needs(1);
    lost.verdicts.insert(OWNER, HostEvidence::Lost);
    for scene in [Scene::standby_needs(1), lost] {
        let chosen = |moving: &Moves, unproven: &[u64]| {
            let plan = plan_beside(&scene, &bounds, moving, unproven);
            let [(1, chosen)] = reserves(&plan)[..] else {
                panic!("one reservation");
            };
            chosen
        };
        let first = chosen(&Moves::NONE, &[]);
        assert_ne!(chosen(&Moves::NONE, &[first]), first);
        assert_eq!(chosen(&others(&scene, first), &[first]), first);
        assert_eq!(chosen(&Moves::NONE, &all(&scene)), first);
    }
    let mut scene = Scene::standby_needs(1);
    created_receipt(&mut scene.shards[0]);
    let chosen = |moving: &Moves, unproven: &[u64]| {
        let plan = plan_beside(&scene, &bounds, moving, unproven);
        let chosen = replace_host(&plan, 1).flatten();
        chosen.expect("a replacement host").get()
    };
    assert_eq!(chosen(&Moves::NONE, &[OWNER]), OWNER);
    let drained = Moves::Known([host(OWNER)].into());
    let first = chosen(&drained, &[]);
    assert_ne!(chosen(&drained, &[first]), first);
    assert_eq!(chosen(&others(&scene, first), &[first]), first);
}

pub(super) fn state_of(plan: &Plan, number: u32) -> (ShardState, Option<Blocker>) {
    let found = plan
        .shards
        .iter()
        .find(|entry| entry.shard == shard(number))
        .unwrap();
    (found.state, found.blocker)
}

pub(super) fn reserves(plan: &Plan) -> Vec<(u32, u64)> {
    let reserve = |step: &Step| match *step {
        Step::Reserve { shard, host, .. } => Some((shard.get(), host.get())),
        _ => None,
    };
    plan.steps.iter().filter_map(reserve).collect()
}

/// `volume` with each recorded pair under the key of its attach entry, as enrollment records it (KEY-PER-ATTACH).
fn keyed(mut volume: VolumeRecord) -> VolumeRecord {
    for recorded in &mut volume.pairs {
        recorded.pair.key = crate::failover::records::attachment_key(recorded.attach).unwrap();
    }
    volume
}

/// The restart fixture's active volume, the owner's pair recorded under its attach entry's key.
pub(super) fn volume_record() -> VolumeRecord {
    VolumeRecord {
        shard: None,
        ..keyed(crate::failover::restart::tests::volume_record())
    }
}

/// The takeover fixture's lineage of `successors`, each pair recorded under its attach entry's key.
fn lineage(successors: &[(Host, crate::failover::evidence::Pair)]) -> VolumeRecord {
    VolumeRecord {
        shard: None,
        ..keyed(crate::failover::takeover::tests::lineage(successors))
    }
}

/// `shard`'s census at the target of its record naming `host`, for each pair.
fn census_of(slots: &[(ShardRecord, u64)]) -> Census {
    let population = Population { cap: 64 };
    let mut census = Census::empty(ZONE);
    for (record, named) in slots {
        let admitted = population.admit(
            &census,
            record,
            &roomy(host(*named)),
            Attach::Live,
            |_| None,
            |_| false,
        );
        census = admitted.unwrap().unwrap();
    }
    census
}

#[test]
fn a_live_role_host_whose_entry_ended_reads_as_a_need() {
    let end = |records: &mut ShardRecords, number: u64| {
        let seq = records.active.live(host(number)).unwrap();
        let event = records
            .active
            .events
            .iter_mut()
            .find(|event| event.seq == seq);
        event.unwrap().kind = EventKind::Ended;
    };
    let need_of = |scene: &Scene| {
        let plan = scene.plan();
        let found = plan
            .shards
            .iter()
            .find(|entry| entry.shard == shard(1))
            .unwrap();
        let need = match found.state {
            ShardState::Enrolling { need, .. } => Some(need),
            _ => None,
        };
        (need, found.protected)
    };
    let named = || Scene::new(vec![records(1, OWNER, Some(13), volume_record())]);
    assert_eq!(need_of(&named()), (None, true));
    let mut standby_ended = named();
    end(&mut standby_ended.shards[0], 13);
    assert_eq!(need_of(&standby_ended), (Some(Need::Standby), false));
    let mut both_ended = standby_ended;
    end(&mut both_ended.shards[0], OWNER);
    assert_eq!(need_of(&both_ended), (Some(Need::Fresh), false));
}

#[test]
fn a_candidate_below_the_era_floor_is_passed_over() {
    let best = reserves(&Scene::standby_needs(1).plan());
    assert_eq!(best, [(1, 12)]);
    let mut scene = Scene::standby_needs(1);
    scene.reports.get_mut(&12).unwrap().host.build.era = crate::failover::records::MIN_ERA - 1;
    let chosen = reserves(&scene.plan());
    assert_eq!(chosen.len(), 1);
    assert_ne!(chosen[0].1, 12);
}

#[test]
fn a_standby_need_reserves_the_best_candidate_of_another_partition_and_color() {
    let plan = Scene::standby_needs(1).plan();
    assert_eq!(reserves(&plan), [(1, 12)]);
    let (state, blocker) = state_of(&plan, 1);
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(12),
    };
    assert_eq!((state, blocker), (enrolling, None));
}

fn needing(lost: &[u64]) -> Scene {
    let mut scene = Scene::standby_needs(1);
    for &number in lost {
        scene.verdicts.insert(number, HostEvidence::Lost);
    }
    scene
}

/// Hosts 15 and 18 read lost, so host 12's possible probers span one partition and host 16's span two.
#[test]
fn a_need_reserves_a_candidate_whose_probers_span_two_partitions_ahead_of_one_that_keeps_one() {
    assert_eq!(reserves(&needing(&[15, 18]).plan()), [(1, 16)]);
    assert_eq!(reserves(&needing(&[OWNER, 15, 18]).plan()), [(1, 13)]);
}

/// With hosts 13, 15, 18 and 19 lost, hosts 12 and 16 each keep one prober partition and the need reserves host 12.
/// With hosts 15 and 18 lost and host 16 at its recovery limit, the need reserves host 12, which keeps one.
#[test]
fn a_need_whose_candidates_that_keep_two_partitions_are_refused_reserves_one_that_keeps_one() {
    assert_eq!(reserves(&needing(&[13, 15, 18, 19]).plan()), [(1, 12)]);
    let mut scene = needing(&[15, 18]);
    let full = report_of(host(16), Gauge::known(0, 64), Gauge::known(2, 2));
    scene.reports.insert(16, full);
    assert_eq!(reserves(&scene.plan()), [(1, 12)]);
}

#[test]
fn a_need_reserves_a_candidate_that_suspects_itself_behind_each_that_does_not() {
    let reserved = |lost: &[u64]| {
        let mut scene = needing(lost);
        let report = scene.reports.get_mut(&12).unwrap();
        report.host.detector.self_suspect_us = Some(5 * S);
        reserves(&scene.plan())
    };
    assert_eq!(reserved(&[]), [(1, 16)]);
    assert_eq!(reserved(&[13, 18, 19]), [(1, 16)]);
    assert_eq!(reserved(&[16, 18]), [(1, 12)]);
}

/// Host 12 holds a live attach, and its probers span one partition or it suspects itself, so the ranks put host 16,
/// which needs a new attach, ahead of it. A zone hold bars every new attach, and the need then reserves host 12.
#[test]
fn a_zone_hold_reserves_the_attached_candidate_that_the_ranks_put_behind_one_to_attach() {
    let holding_over = |eighths: u32| {
        bounds_with(|zone| {
            zone.host_hold = crate::failover::zone_loop::config::Fraction {
                numerator: eighths,
                denominator: 8,
            };
        })
    };
    let (free, holding) = (holding_over(7), holding_over(1));
    // The zone-host hold stands once the lost hosts exceed its fraction of the zone and outnumber the largest
    // partition, which holds four here. Hosts 14 and 17 share the owner's partition, whose hosts count for no
    // candidate's probers.
    let rows: [(&[u64], bool, bool); 3] = [
        (&[15, 18], false, true),
        (&[13, 18, 19], true, true),
        (&[13, 14, 17, 18, 19], true, false),
    ];
    for (lost, suspects, operator) in rows {
        let mut scene = needing(lost);
        if suspects {
            let report = scene.reports.get_mut(&12).unwrap();
            report.host.detector.self_suspect_us = Some(5 * S);
        }
        live_attach(&mut scene.shards[0].active, 12, true);
        let context = format!("lost {lost:?}, suspects {suspects}, operator {operator}");
        assert_eq!(reserves(&scene.plan_under(&free)), [(1, 16)], "{context}");
        scene.listing.zone_hold = operator;
        let held = scene.plan_under(if operator { &free } else { &holding });
        let holds = (held.holds.operator, held.holds.zone_host);
        assert_eq!(holds, (operator, !operator), "{context}");
        assert_eq!(reserves(&held), [(1, 12)], "{context}");
    }
}

/// Host 12 is the one host the start may reserve, and its possible probers span one partition beside host 16's two.
#[test]
fn a_fixed_host_whose_probers_span_one_partition_keeps_its_shard_s_start() {
    let mut scene = Scene::new(vec![reattached(1, 12)]);
    for lost in [15, 18] {
        scene.verdicts.insert(lost, HostEvidence::Lost);
    }
    assert_eq!(reserves(&scene.plan()), [(1, 12)]);
}

#[test]
fn the_plan_is_identical_under_any_host_order() {
    let scene = Scene::standby_needs(3);
    let bounds = bounds_with(|_| {});
    let forward = scene.observation();
    let mut reversed = forward.clone();
    let zone = reversed.zone.as_mut().unwrap();
    zone.hosts.reverse();
    zone.shards.reverse();
    assert_eq!(plan_with(&forward, &bounds), plan_with(&reversed, &bounds));
}

/// The standby credit of HEADROOM reads a shard's record under any order of the view's shards. Host 12 holds the
/// census entry of shard 2, which its report lists in the standby role on shard 2's active volume, and has one
/// attachment slot free. The credit leaves that slot to shard 1: to its reservation, and to the attach of its created
/// replacement volume when host 12 owns the shard. Each plan is the same with the view's shards reversed.
#[test]
fn a_standby_credit_is_identical_under_any_shard_order() {
    let credited = |owner: u64| {
        let mut scene = Scene::new(vec![
            records(1, owner, None, volume_record()),
            records(2, OWNER, Some(12), volume_record()),
        ]);
        scene
            .listing
            .hosts
            .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
        scene.census = census_of(&[(scene.shards[1].record, 12)]);
        let mut report = report_of(host(12), Gauge::known(1, 2), Gauge::known(0, 2));
        let mut standby =
            super::observe::entry(volume(2).as_str(), 2, record().generation.get(), 1);
        standby.role = Some(crate::failover::report::RecordedRole::Standby);
        report.entries.push(standby);
        scene.reports.insert(12, report);
        scene
    };
    let bounds = bounds_with(|config| config.enroll_inflight_max = 64);
    let both = |scene: &Scene| {
        let forward = scene.observation();
        let mut reversed = forward.clone();
        reversed.zone.as_mut().unwrap().shards.reverse();
        (plan_with(&forward, &bounds), plan_with(&reversed, &bounds))
    };
    let (forward, reversed) = both(&credited(OWNER));
    assert_eq!(reserves(&forward), [(1, 12)], "the reservation's slot");
    assert_eq!(forward, reversed, "the reservation");
    let mut replaced = credited(12);
    created_receipt(&mut replaced.shards[0]);
    let (forward, reversed) = both(&replaced);
    assert_eq!(
        replace_host(&forward, 1),
        Some(Some(host(12))),
        "the replacement's slot"
    );
    assert_eq!(forward, reversed, "the replacement");
}

#[test]
fn a_reservation_of_a_host_s_own_census_entry_at_a_new_target_needs_one_attachment_slot() {
    let reused = |used: u64| {
        let mut scene = Scene::new(vec![records(1, OWNER, None, volume_record())]);
        scene
            .listing
            .hosts
            .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
        scene.census = census_of(&[(scene.shards[0].record, 12)]);
        scene.shards[0].record.attempts += 1;
        let report = report_of(host(12), Gauge::known(used, 2), Gauge::known(0, 2));
        scene.reports.insert(12, report);
        scene.plan()
    };
    let one_free = reused(1);
    assert_eq!(reserves(&one_free), [(1, 12)]);
    let full = reused(2);
    assert_eq!(reserves(&full), []);
    assert_eq!(
        state_of(&full, 1),
        (ShardState::NoCandidate, Some(Blocker::Headroom))
    );
}

/// The plan of `scene` at `START` on a loop whose memory holds `debts` (ATTACH-DEBT).
fn plan_owing(scene: &Scene, bounds: &ZoneBounds, debts: &Debts) -> Plan {
    let exposure = Exposure::default();
    let observation = scene.observation();
    let context = Context {
        bounds,
        now_us: START,
        tick: 1,
        warming: false,
        starts: &BTreeMap::new(),
        exposure: &exposure,
        stuck: &BTreeSet::new(),
        overdue: &BTreeSet::new(),
        silent: &BTreeSet::new(),
        orphaned: &BTreeSet::new(),
        due: &BTreeSet::new(),
        slots: &Slots::default(),
        units: &counted(&observation),
        withheld: &BTreeMap::new(),
        unissued: &BTreeMap::new(),
        debts,
        moving: &Moves::NONE,
        unproven: &BTreeSet::new(),
        lapsed: &BTreeSet::new(),
        kept: &BTreeSet::new(),
        replacing: &BTreeSet::new(),
        stalled: &BTreeSet::new(),
        fenced: &BTreeSet::new(),
        taking: &BTreeSet::new(),
    };
    plan(&observation, &context)
}

/// `count` debts that started at `START` and charge host `number`, each for a replacement volume of its own.
fn debts_on(number: u64, count: u32) -> Debts {
    let mut debts = Debts::default();
    for n in 0..count {
        debts.owe(volume(40 + n), (shard(40 + n), host(number)), START);
    }
    debts
}

/// A report entry of `shard` on `volume` in `role`.
fn role_entry(
    shard: u32,
    volume: VolumeId,
    role: crate::failover::report::RecordedRole,
) -> VolumeEntry {
    let mut listed = super::observe::entry(volume.as_str(), shard, record().generation.get(), 1);
    listed.role = Some(role);
    listed
}

fn wait_entry(shard: u32, volume: VolumeId) -> VolumeEntry {
    VolumeEntry {
        phase: Some(OwnerPhase::Standby),
        ..role_entry(
            shard,
            volume,
            crate::failover::report::RecordedRole::Standby,
        )
    }
}

/// Shards 1 to `shards` under `OWNER` name no standby and have no census entry. Host 12, the one candidate, holds
/// an enrolled live attach of each active volume and reports `attachments` with the entries `listed`.
fn live_on_12(shards: u32, attachments: Gauge, listed: Vec<VolumeEntry>) -> Scene {
    let mut scene = Scene::standby_needs(shards);
    scene
        .listing
        .hosts
        .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
    for records in &mut scene.shards {
        let active = &mut records.active;
        active.push(EventKind::Attach, host(12), ERA).unwrap();
        enrolled(active, host(12));
    }
    let mut report = report_of(host(12), attachments, Gauge::known(0, 2));
    report.entries = listed;
    scene.reports.insert(12, report);
    scene
}

/// Whether `plan` reserves shard 1 for host 12; where it does not, the shard reads `NoCandidate` with `Headroom`.
fn admits_12(plan: &Plan) -> bool {
    let reserved = reserves(plan).contains(&(1, 12));
    let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
    assert!(reserved || state_of(plan, 1) == refused, "{plan:?}");
    reserved
}

/// HEADROOM's waiver: while no debt charges its host, a candidate whose attach reads `Attach::Live` passes on its
/// recovery slot alone, with every attachment slot used or the gauge unavailable, whether or not its report lists
/// the shard in the standby role. A used recovery slot refuses it.
#[test]
fn a_live_attach_passes_on_its_recovery_slot_alone_while_no_debt_charges_its_host() {
    use crate::failover::report::RecordedRole::Standby;
    let bounds = bounds_with(|_| {});
    let none = Debts::default();
    for attachments in [Gauge::known(4, 4), Gauge::Unavailable] {
        for listed in [vec![], vec![role_entry(1, volume(1), Standby)]] {
            let scene = live_on_12(1, attachments, listed);
            assert!(
                admits_12(&plan_owing(&scene, &bounds, &none)),
                "{attachments:?}"
            );
        }
    }
    let mut busy = live_on_12(1, Gauge::known(0, 4), vec![]);
    busy.reports.get_mut(&12).unwrap().host.headroom.recovery = Gauge::known(2, 2);
    assert!(!admits_12(&plan_owing(&busy, &bounds, &none)));
    let wide = bounds_with(|config| config.enroll_inflight_max = 64);
    let mut reserved = live_on_12(1, Gauge::known(4, 4), vec![]);
    reserved
        .shards
        .push(records(2, OWNER, None, volume_record()));
    reserved.listing.shards.push(shard_entry(2));
    reserved.volumes.push(listed(volume(2), &[]));
    reserved.census = census_of(&[(reserved.shards[1].record, 12)]);
    assert!(
        admits_12(&plan_owing(&reserved, &wide, &none)),
        "beside another shard's reservation"
    );
    let two = live_on_12(2, Gauge::known(4, 4), vec![]);
    assert_eq!(
        reserves(&plan_owing(&two, &wide, &none)),
        [(1, 12), (2, 12)],
        "beside the tick's earlier reservation"
    );
}

/// ATTACH-DEBT: a debt on the host of a candidate whose attach reads `Attach::Live` holds the candidate to the
/// attachment gauge. The report lists the shard in the standby role on the active volume, so the gauge counts that
/// attach, and the candidate passes exactly where the free slots cover the debts.
#[test]
fn a_live_attach_its_report_counts_needs_room_for_its_host_s_debts_alone() {
    use crate::failover::report::RecordedRole::Standby;
    let bounds = bounds_with(|_| {});
    let admitted = |attachments: Gauge, debts: u32| {
        let scene = live_on_12(1, attachments, vec![role_entry(1, volume(1), Standby)]);
        admits_12(&plan_owing(&scene, &bounds, &debts_on(12, debts)))
    };
    for (used, debts, passes) in [(4, 1, false), (3, 1, true), (3, 2, false), (2, 2, true)] {
        let known = Gauge::known(used, 4);
        assert_eq!(admitted(known, debts), passes, "{used} of 4, {debts} debts");
    }
    assert!(
        !admitted(Gauge::Unavailable, 1),
        "an unavailable gauge holds no slot"
    );
    for listed in [vec![], vec![role_entry(1, volume(1), Standby)]] {
        let scene = live_on_12(1, Gauge::known(4, 4), listed);
        let elsewhere = plan_owing(&scene, &bounds, &debts_on(13, 2));
        assert!(admits_12(&elsewhere), "debts of another host");
    }
    let mut busy = live_on_12(
        1,
        Gauge::known(3, 4),
        vec![role_entry(1, volume(1), Standby)],
    );
    assert!(admits_12(&plan_owing(&busy, &bounds, &debts_on(12, 1))));
    busy.reports.get_mut(&12).unwrap().host.headroom.recovery = Gauge::known(2, 2);
    assert!(
        !admits_12(&plan_owing(&busy, &bounds, &debts_on(12, 1))),
        "no recovery slot"
    );
}

/// ATTACH-DEBT: a candidate whose attach reads `Attach::Live` and whose report does not list the shard in the
/// standby role on the active volume needs one slot for that attach beside the debts: the gauge does not show
/// that it counts the attach. The plan credits one entry: the shard, on the active volume, in the standby role. An
/// entry in another role, on another volume or of another shard earns the same check as an empty report.
#[test]
fn a_live_attach_its_report_does_not_count_needs_one_slot_beside_its_host_s_debts() {
    use crate::failover::report::RecordedRole::{Standby, Unrecorded};
    let bounds = bounds_with(|_| {});
    let admitted = |used: u64, listed: Vec<VolumeEntry>, debts: u32| {
        let scene = live_on_12(1, Gauge::known(used, 4), listed);
        admits_12(&plan_owing(&scene, &bounds, &debts_on(12, debts)))
    };
    for (used, debts, passes) in [(3, 1, false), (2, 1, true), (2, 2, false), (1, 2, true)] {
        assert_eq!(
            admitted(used, vec![], debts),
            passes,
            "{used} of 4, {debts} debts"
        );
    }
    let other_role = vec![role_entry(1, volume(1), Unrecorded)];
    assert!(!admitted(3, other_role, 1), "an entry in another role");
    let waiting = VolumeEntry {
        role: Some(Unrecorded),
        volume_state: Some(VolumeState::Active),
        named: Some(false),
        phase: Some(OwnerPhase::Standby),
        ..VolumeEntry::unobserved(volume(1), shard(1))
    };
    assert!(
        !admitted(3, vec![waiting], 1),
        "a waiting process's entry in the role `Unrecorded`"
    );
    let other_volume = vec![role_entry(1, volume(2), Standby)];
    assert!(
        !admitted(3, other_volume, 1),
        "a standby entry on another volume"
    );
    let other_shard = vec![role_entry(2, volume(1), Standby)];
    assert!(
        !admitted(3, other_shard, 1),
        "a standby entry of another shard"
    );
    let mut busy = live_on_12(1, Gauge::known(2, 4), vec![]);
    assert!(admits_12(&plan_owing(&busy, &bounds, &debts_on(12, 1))));
    busy.reports.get_mut(&12).unwrap().host.headroom.recovery = Gauge::known(2, 2);
    assert!(
        !admits_12(&plan_owing(&busy, &bounds, &debts_on(12, 1))),
        "no recovery slot"
    );
}

/// ATTACH-DEBT: beside a debt, a candidate whose attach reads `Attach::Live` is held to what a new attach is held
/// to: the census reservation of another shard that its report credits no standby entry, and the attachment the
/// tick's earlier reservation on the host owes, each take a slot of their own.
/// The plan charges zero slots for a reservation of the tick whose shard the host's report lists in the standby
/// role on its active volume.
#[test]
fn a_live_attach_beside_a_debt_counts_the_reservations_and_charges_a_new_attach_counts() {
    use crate::failover::report::RecordedRole::Standby;
    let bounds = bounds_with(|config| config.enroll_inflight_max = 64);
    let debt = debts_on(12, 1);
    let reserved_beside = |used: u64, entries: Vec<VolumeEntry>| {
        let mut scene = live_on_12(1, Gauge::known(used, 4), entries);
        scene.shards.push(records(2, OWNER, None, volume_record()));
        scene.listing.shards.push(shard_entry(2));
        scene.volumes.push(listed(volume(2), &[]));
        scene.census = census_of(&[(scene.shards[1].record, 12)]);
        admits_12(&plan_owing(&scene, &bounds, &debt))
    };
    let standby = || vec![role_entry(1, volume(1), Standby)];
    assert!(
        reserved_beside(2, standby()),
        "a slot each for the reservation and the debt"
    );
    assert!(
        !reserved_beside(3, standby()),
        "one slot for the reservation and the debt"
    );
    assert!(
        reserved_beside(1, vec![]),
        "a slot each for the attach, the reservation and the debt"
    );
    assert!(
        !reserved_beside(2, vec![]),
        "two slots for the attach, the reservation and the debt"
    );
    let both = |used: u64| {
        let scene = live_on_12(2, Gauge::known(used, 4), vec![]);
        reserves(&plan_owing(&scene, &bounds, &debt))
    };
    assert_eq!(
        both(1),
        [(1, 12), (2, 12)],
        "a slot each for two attaches and the debt"
    );
    assert_eq!(
        both(2),
        [(1, 12)],
        "the second attach finds the slots the first and the debt take"
    );
    let mut mixed = live_on_12(2, Gauge::known(1, 4), vec![]);
    mixed.shards.push(records(3, OWNER, None, volume_record()));
    mixed.listing.shards.push(shard_entry(3));
    mixed.volumes.push(listed(volume(3), &[]));
    mixed.census = census_of(&[(mixed.shards[2].record, 12)]);
    let summed = plan_owing(&mixed, &bounds, &debt);
    assert_eq!(
        reserves(&summed),
        [(1, 12)],
        "the reservation and the tick's charge each take a slot beside the debt"
    );
    let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
    assert_eq!(state_of(&summed, 2), refused);
    mixed.reports.get_mut(&12).unwrap().entries = standby();
    assert_eq!(
        reserves(&plan_owing(&mixed, &bounds, &debt)),
        [(1, 12), (2, 12)],
        "the tick's reservation of the shard the report lists owes no slot"
    );
}

/// SLOT-HOST beside ATTACH-DEBT: an entry host that displaces a live named standby takes each enrollment step only
/// while `choose` accepts it. Host 12 holds shard 1's census entry and a live attach of the active volume, and a
/// debt charges it. With a slot each for the attach and the debt its `Attach` request goes out. With one slot for
/// both, the plan withholds the request and the shard carries `Headroom`. With no debt the request goes out with
/// every slot used. Once host 12's pair is enrolled and its report lists the standby entry, its `Designate` goes
/// out where the free slot covers the debt and is withheld with `Headroom` where every slot is used.
#[test]
fn an_entry_host_s_attach_request_waits_for_the_slot_its_host_s_debt_owes() {
    let bounds = bounds_with(|_| {});
    let displacing = |used: u64| {
        let mut scene = Scene::new(vec![records(1, OWNER, Some(13), volume_record())]);
        let active = &mut scene.shards[0].active;
        active.push(EventKind::Attach, host(12), ERA).unwrap();
        scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
        let report = report_of(host(12), Gauge::known(used, 4), Gauge::known(0, 2));
        scene.reports.insert(12, report);
        scene
    };
    let request = Step::Attach {
        shard: shard(1),
        host: host(12),
        target: Target::of(&shard_record(1, OWNER, Some(13))),
    };
    let debt = debts_on(12, 1);
    let roomy = plan_owing(&displacing(2), &bounds, &debt);
    assert_eq!(roomy.steps, [request]);
    assert_eq!(state_of(&roomy, 1).1, None);
    let short = plan_owing(&displacing(3), &bounds, &debt);
    assert_eq!(short.steps, []);
    assert_eq!(state_of(&short, 1).1, Some(Blocker::Headroom));
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Recorded,
        host: host(12),
    };
    assert_eq!(state_of(&short, 1).0, enrolling);
    assert_eq!((short.inflight, short.shards[0].unit), (1, Unit::Held));
    let unowed = plan_owing(&displacing(4), &bounds, &Debts::default());
    assert_eq!(unowed.steps, [request]);
    let enrolled_and_listed = |used: u64| {
        let mut scene = displacing(used);
        enrolled(&mut scene.shards[0].active, host(12));
        scene.list(0, 12);
        let report = scene.reports.get_mut(&12).unwrap();
        report.entries = vec![wait_entry(1, volume(1))];
        scene
    };
    let designation = Step::Designate {
        shard: shard(1),
        host: host(12),
        target: Target::of(&shard_record(1, OWNER, Some(13))),
    };
    let covered = plan_owing(&enrolled_and_listed(3), &bounds, &debt);
    assert_eq!(covered.steps, [designation]);
    let full = plan_owing(&enrolled_and_listed(4), &bounds, &debt);
    assert_eq!(full.steps, []);
    assert_eq!(state_of(&full, 1).1, Some(Blocker::Headroom));
    let earlier = |used: u64| {
        let mut scene = displacing(used);
        scene.shards[0].record.attempts += 1;
        scene
    };
    let again = plan_owing(&earlier(2), &bounds, &debt);
    assert_eq!(reserves(&again), [(1, 12)]);
    let waits = plan_owing(&earlier(3), &bounds, &debt);
    assert_eq!(waits.steps, []);
    let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
    assert_eq!(state_of(&waits, 1), refused);
    assert_eq!((waits.inflight, waits.shards[0].unit), (0, Unit::Absent));
}

/// ATTACH-DEBT: a debt refuses its own host alone. Hosts 12 and 16 each hold an enrolled live attach of shard 1's
/// active volume and report every attachment slot used. With no debt the plan reserves host 12, the first in rank.
/// A debt on host 12 moves the reservation to host 16, which no debt charges, with or without a standby entry in
/// host 16's report.
/// The plan reads a candidate's attach credit from that candidate's own report: the credit stands for a slot of
/// that host's gauge.
#[test]
fn a_debt_on_the_first_live_candidate_moves_the_reservation_to_the_next_host() {
    use crate::failover::report::RecordedRole::Standby;
    let bounds = bounds_with(|_| {});
    let two_live = |listed: Vec<VolumeEntry>| {
        let mut scene = Scene::standby_needs(1);
        for number in [12, 16] {
            let active = &mut scene.shards[0].active;
            active.push(EventKind::Attach, host(number), ERA).unwrap();
            enrolled(active, host(number));
            let report = report_of(host(number), Gauge::known(4, 4), Gauge::known(0, 2));
            scene.reports.insert(number, report);
        }
        scene.reports.get_mut(&16).unwrap().entries = listed;
        scene
    };
    let unowed = plan_owing(&two_live(vec![]), &bounds, &Debts::default());
    assert_eq!(reserves(&unowed), [(1, 12)]);
    for listed in [vec![], vec![role_entry(1, volume(1), Standby)]] {
        let moved = plan_owing(&two_live(listed), &bounds, &debts_on(12, 1));
        assert_eq!(reserves(&moved), [(1, 16)]);
    }
    let mut one_free = two_live(vec![role_entry(1, volume(1), Standby)]);
    let headroom = &mut one_free.reports.get_mut(&12).unwrap().host.headroom;
    headroom.attachments = Gauge::known(3, 4);
    let own = plan_owing(&one_free, &bounds, &debts_on(12, 1));
    assert_eq!(
        reserves(&own),
        [(1, 16)],
        "host 16's standby entry credits host 12 nothing"
    );
}

#[test]
fn each_candidate_filter_excludes_its_host_and_names_its_blocker() {
    let blocker = |scene: &Scene| state_of(&scene.plan(), 1);
    let no_candidate = ShardState::NoCandidate;

    let mut placement = Scene::standby_needs(1);
    placement
        .listing
        .hosts
        .retain(|entry| [OWNER, 14, 20].contains(&entry.host.get()));
    assert_eq!(
        blocker(&placement),
        (no_candidate, Some(Blocker::Placement))
    );

    let mut unknown = Scene::standby_needs(1);
    for verdict in unknown.verdicts.values_mut() {
        *verdict = HostEvidence::Unknown;
    }
    unknown.verdicts.insert(OWNER, HostEvidence::Live);
    assert_eq!(
        blocker(&unknown),
        (no_candidate, Some(Blocker::NoEligibleHost))
    );

    let mut headroom = Scene::standby_needs(1);
    for (number, report) in headroom.reports.iter_mut() {
        *report = report_of(host(*number), Gauge::known(0, 64), Gauge::known(2, 2));
    }
    assert_eq!(blocker(&headroom), (no_candidate, Some(Blocker::Headroom)));

    let mut capped = Scene::standby_needs(1);
    capped
        .listing
        .hosts
        .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
    let others: Vec<_> = (2..=7)
        .map(|n| (shard_record(n, OWNER, None), 12))
        .collect();
    capped.census = census_of(&others);
    capped.listing.shards.extend((2..=7).map(shard_entry));
    let six = bounds_with(|config| config.standbys_per_host_max = 6);
    assert_eq!(
        state_of(&capped.plan_under(&six), 1),
        (no_candidate, Some(Blocker::PerHostCap))
    );

    let mut roles = Scene::standby_needs(1);
    roles
        .listing
        .hosts
        .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
    roles.listing.host_roles_max = 2;
    roles.shards.push(records(2, 12, None, volume_record()));
    roles.listing.shards.push(shard_entry(2));
    roles.census = census_of(&[(shard_record(3, OWNER, None), 12)]);
    roles.listing.shards.push(shard_entry(3));
    assert_eq!(blocker(&roles), (no_candidate, Some(Blocker::PerHostCap)));

    let mut full = Scene::standby_needs(1);
    full.census = census_of(&[(shard_record(2, OWNER, None), 16)]);
    let one = bounds_with(|config| config.population_cap = 1);
    let plan = full.plan_under(&one);
    assert_eq!(
        state_of(&plan, 1),
        (no_candidate, Some(Blocker::CensusFull))
    );
}

#[test]
fn a_host_with_a_live_attach_ranks_first() {
    let mut scene = Scene::new(vec![records(
        1,
        OWNER,
        None,
        lineage(&[(c_host(), c_pair())]),
    )]);
    scene.listing.hosts.push(placed(c_host().get(), 0, 0));
    scene.verdicts.insert(c_host().get(), HostEvidence::Live);
    scene.reports.insert(c_host().get(), plenty(c_host().get()));
    assert_eq!(reserves(&scene.plan()), [(1, c_host().get())]);
}

#[test]
fn the_fresh_need_starts_first_and_at_most_four_enrollments_hold_a_slot() {
    const H: u64 = 13;
    let mut shards = Vec::new();
    for n in 1..=4 {
        shards.push(records(n, 12 + 2 * u64::from(n), None, volume_record()));
    }
    for n in 5..=8 {
        shards.push(records(n, OWNER, Some(H), volume_record()));
    }
    shards.push(records(9, H, Some(15), volume_record()));
    let mut scene = Scene::new(shards);
    scene
        .listing
        .hosts
        .extend((21..=26).map(|n| placed(n, (n % 3) as u32, (n % 2) as u16)));
    for n in 21..=26 {
        scene.verdicts.insert(n, HostEvidence::Live);
        scene.reports.insert(n, plenty(n));
    }
    scene.verdicts.insert(H, HostEvidence::Lost);
    scene.verdicts.insert(15, HostEvidence::Lost);
    let plan = scene.plan();
    let reserved = reserves(&plan);
    let order: Vec<u32> = reserved.iter().map(|(shard, _)| *shard).collect();
    assert_eq!(order, [9, 5, 6, 7], "{reserved:?}");
    let (state, _) = state_of(&plan, 9);
    assert!(matches!(
        state,
        ShardState::Enrolling {
            need: Need::Fresh,
            ..
        }
    ));
    scene.census = census_of(&[
        (shard_record(5, OWNER, None), 12),
        (shard_record(6, OWNER, None), 16),
    ]);
    let plan = scene.plan();
    assert_eq!(plan.inflight, 2);
    assert_eq!(reserves(&plan).len(), 2);
}

fn hold_scene(unknown: usize) -> Scene {
    let mut shards = vec![records(1, OWNER, None, volume_record())];
    let enrolled = lineage(&[(c_host(), c_pair())]);
    shards.push(records(2, OWNER, None, enrolled.clone()));
    let mut recorded = enrolled;
    recorded.pairs.retain(|pair| pair.host != c_host());
    shards.push(records(3, OWNER, None, recorded));
    shards.push(records(4, OWNER, None, volume_record()));
    let mut scene = Scene::new(shards);
    scene.listing.hosts = (OWNER..OWNER + 15)
        .map(|n| placed(n, (n % 8) as u32, (n % 2) as u16))
        .collect();
    scene.listing.hosts.push(placed(c_host().get(), 0, 0));
    let numbers: Vec<u64> = scene
        .listing
        .hosts
        .iter()
        .map(|entry| entry.host.get())
        .collect();
    scene.verdicts = numbers.iter().map(|&n| (n, HostEvidence::Live)).collect();
    scene.reports = numbers.iter().map(|&n| (n, plenty(n))).collect();
    for n in (OWNER + 1..OWNER + 15).rev().take(unknown) {
        scene.verdicts.insert(n, HostEvidence::Unknown);
    }
    let mut slots: Vec<_> = [2, 3]
        .map(|n| (scene.shards[n as usize - 1].record, c_host().get()))
        .into();
    slots.push((scene.shards[3].record, 12));
    scene.census = census_of(&slots);
    scene
}

#[test]
fn the_zone_host_hold_stops_new_attaches_and_keeps_recorded_ones() {
    let held = hold_scene(5).plan();
    assert!(held.holds.zone_host);
    assert!(reserves(&held).is_empty());
    let c = c_host();
    assert!(held.steps.iter().any(|step| matches!(step, Step::Designate { shard: at, host, .. } if *at == shard(2) && *host == c)));
    assert!(held.steps.iter().any(
        |step| matches!(step, Step::Attach { shard: at, host, .. } if *at == shard(3) && *host == c)
    ));
    assert!(
        !held
            .steps
            .iter()
            .any(|step| matches!(step, Step::RecordAttach { .. }))
    );
    let recovered = hold_scene(1).plan();
    assert!(
        recovered
            .steps
            .iter()
            .any(|step| matches!(step, Step::RecordAttach { shard: at, .. } if *at == shard(4)))
    );
    assert!(!recovered.holds.zone_host);
    assert_eq!(reserves(&recovered).len(), 1);
    let disabled = bounds_with(|config| {
        config.host_hold = Fraction {
            numerator: 99,
            denominator: 100,
        }
    });
    let control = hold_scene(5).plan_under(&disabled);
    assert_eq!(
        reserves(&control).len(),
        1,
        "control: with the hold disabled a start appears"
    );
}

#[test]
fn a_served_shard_whose_standby_is_gone_names_no_eligible_host_under_the_zone_host_hold() {
    let scene = |named: bool, unknown: usize| {
        let mut scene = hold_scene(unknown);
        if named {
            let active = lineage(&[(host(16), c_pair())]);
            scene.shards[0] = records(1, OWNER, Some(16), active);
            scene.verdicts.insert(16, HostEvidence::Lost);
            let c = c_host().get();
            let slots = [(0, 16), (1, c), (2, c), (3, 12)];
            scene.census = census_of(&slots.map(|(at, host)| (scene.shards[at].record, host)));
        }
        scene
    };
    let start = |plan: &Plan| match state_of(plan, 1) {
        (
            ShardState::Enrolling {
                need: Need::Standby,
                phase: EnrollPhase::Unreserved,
                host,
            },
            blocker,
        ) => (host.get(), blocker),
        other => panic!("{other:?}"),
    };
    for named in [true, false] {
        let free = scene(named, 0).plan();
        assert!(!free.holds.zone_host && !free.holds.operator, "{named}");
        let (chosen, blocker) = start(&free);
        assert_eq!(blocker, None, "{named}");
        assert!(reserves(&free).contains(&(1, chosen)), "{named}");

        let held = scene(named, 5).plan();
        assert!(held.holds.zone_host && !held.holds.operator, "{named}");
        assert!(reserves(&held).is_empty(), "{named}");
        assert_eq!(
            start(&held),
            (chosen, Some(Blocker::NoEligibleHost)),
            "{named}"
        );

        let mut stopped = scene(named, 0);
        stopped.listing.zone_hold = true;
        let stopped = stopped.plan();
        assert!(
            stopped.holds.operator && !stopped.holds.zone_host,
            "{named}"
        );
        assert!(reserves(&stopped).is_empty(), "{named}");
        assert_eq!(start(&stopped), (chosen, None), "{named}");
    }
}

#[test]
fn a_silent_standby_s_row_reads_standby_silent_under_the_zone_host_hold() {
    let mut scene = Scene::new(vec![records(1, OWNER, Some(13), volume_record())]);
    let silent = BTreeSet::from([shard(1)]);
    let start = |plan: &Plan| match state_of(plan, 1) {
        (
            ShardState::Enrolling {
                need: Need::Standby,
                phase: EnrollPhase::Unreserved,
                host,
            },
            blocker,
        ) => (host.get(), blocker),
        other => panic!("{other:?}"),
    };
    let free = plan_silent(&scene, &silent);
    assert!(!free.holds.zone_host && !free.holds.operator);
    let (chosen, blocker) = start(&free);
    assert_eq!(blocker, Some(Blocker::StandbySilent));
    assert_eq!(reserves(&free), [(1, chosen)]);
    for n in [14, 15, 17, 19, 20] {
        scene.verdicts.insert(n, HostEvidence::Unknown);
    }
    let held = plan_silent(&scene, &silent);
    assert!(held.holds.zone_host && !held.holds.operator);
    assert!(reserves(&held).is_empty());
    assert_eq!(start(&held).1, Some(Blocker::StandbySilent));
}

#[test]
fn a_standby_start_the_full_window_stops_behind_a_cleared_zone_host_hold_reads_the_window_s_limit()
{
    use crate::failover::zone_loop::status::Limit;
    let mut scene = Scene::standby_needs(1);
    let bounds = bounds_with(|config| config.attach_starts_per_window = 1);
    let full = BTreeMap::from([((shard(2), host(16), volume(2)), START)]);
    let plan_with = |scene: &Scene, starts: &BTreeMap<(Shard, Host, VolumeId), u64>| {
        plan_at(&scene.observation(), &bounds, START, starts, false)
    };
    let doubted = [14, 15, 17, 19, 20];
    for n in doubted {
        scene.verdicts.insert(n, HostEvidence::Unknown);
    }
    let held = plan_with(&scene, &full);
    assert!(held.holds.zone_host && !held.holds.operator);
    assert!(reserves(&held).is_empty());
    assert_eq!(state_of(&held, 1).1, Some(Blocker::NoEligibleHost));
    assert_eq!(held.shards[0].limit, None);
    for n in doubted {
        scene.verdicts.insert(n, HostEvidence::Live);
    }
    let cleared = plan_with(&scene, &full);
    assert!(!cleared.holds.zone_host && !cleared.holds.operator);
    assert!(reserves(&cleared).is_empty());
    assert_eq!(state_of(&cleared, 1).1, None);
    assert_eq!(cleared.shards[0].limit, Some(Limit::AttachStartsPerWindow));
    let open = plan_with(&scene, &BTreeMap::new());
    assert_eq!(reserves(&open).len(), 1, "control: a window with room");
}

#[test]
fn at_most_sixteen_new_attach_starts_are_admitted_in_any_window() {
    let mut scene = Scene::standby_needs(20);
    scene.listing.host_roles_max = 64;
    let bounds = bounds_with(|config| {
        config.enroll_inflight_max = 64;
        config.standbys_per_host_max = 64;
    });
    let observation = scene.observation();
    let mut starts = BTreeMap::new();
    let exposure = Exposure::default();
    for tick in 0..120 {
        let now_us = START + tick * 10 * S;
        starts.retain(|_, at: &mut u64| now_us - *at < bounds.config().attach_window_us);
        let context = Context {
            bounds: &bounds,
            now_us,
            tick,
            warming: false,
            starts: &starts,
            exposure: &exposure,
            stuck: &BTreeSet::new(),
            overdue: &BTreeSet::new(),
            silent: &BTreeSet::new(),
            orphaned: &BTreeSet::new(),
            due: &BTreeSet::new(),
            slots: &Slots::default(),
            units: &counted(&observation),
            withheld: &BTreeMap::new(),
            unissued: &BTreeMap::new(),
            debts: &Debts::default(),
            moving: &Moves::NONE,
            unproven: &BTreeSet::new(),
            lapsed: &BTreeSet::new(),
            kept: &BTreeSet::new(),
            replacing: &BTreeSet::new(),
            stalled: &BTreeSet::new(),
            fenced: &BTreeSet::new(),
            taking: &BTreeSet::new(),
        };
        let plan = plan(&observation, &context);
        for start in plan.starts {
            starts.entry(start).or_insert(now_us);
        }
        let window = starts.values().filter(|&&at| now_us - at < 600 * S).count();
        assert!(window <= 16, "tick {tick}: {window}");
    }
    assert_eq!(starts.len(), 16);
}

pub(super) fn owner_entry(
    number: u32,
    change: impl FnOnce(&mut VolumeEntry),
) -> (Host, VolumeEntry) {
    let mut entry = super::observe::entry("vol-0a", number, record().generation.get(), 1);
    entry.volume = volume(number);
    change(&mut entry);
    (host(OWNER), entry)
}

#[test]
fn a_held_owner_still_gets_a_standby_enrollment() {
    let mut scene = Scene::standby_needs(1);
    scene.shards[0].entries = vec![owner_entry(1, |entry| entry.hold = Some(Hold::Held))];
    assert_eq!(reserves(&scene.plan()), [(1, 12)]);
    scene.shards[0].entries = vec![owner_entry(1, |entry| entry.phase = Some(OwnerPhase::Held))];
    let plan = scene.plan();
    assert_eq!(reserves(&plan), [(1, 12)]);
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(12),
    };
    assert_eq!(
        state_of(&plan, 1),
        (enrolling, Some(Blocker::DeviceFailureHold))
    );
}

#[test]
fn a_shard_whose_owner_holds_its_first_format_reserves_no_standby_and_names_the_hold() {
    let mut scene = Scene::standby_needs(1);
    assert_eq!(reserves(&scene.plan()), [(1, 12)], "the control");
    scene.shards[0].unformatted = true;
    let plan = scene.plan();
    assert!(guarded(&plan), "{:?}", plan.steps);
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);

    scene.shards[0].held = true;
    assert_eq!(
        state_of(&scene.plan(), 1),
        (ShardState::NoCandidate, Some(Blocker::DeviceFailureHold)),
        "beside a held restart"
    );

    let mut scene = Scene::new(vec![records(1, OWNER, Some(12), volume_record())]);
    assert_eq!(state_of(&scene.plan(), 1), (ShardState::Protected, None));
    scene.shards[0].unformatted = true;
    let named = (ShardState::Protected, Some(Blocker::DeviceFailureHold));
    assert_eq!(state_of(&scene.plan(), 1), named);
    scene.shards[0].held = true;
    let restart = (ShardState::Protected, Some(Blocker::RestartHeld));
    assert_eq!(state_of(&scene.plan(), 1), restart);
}

#[test]
fn a_slot_reserved_ahead_of_a_held_first_format_gives_its_unit_back_and_asks_again_once_the_volume_opens()
 {
    let bounds = bounds_with(|config| config.enroll_inflight_max = 1);
    let reserved = |plan: &Plan| -> Vec<u32> { reserves(plan).iter().map(|&(n, _)| n).collect() };
    for enrolls in [false, true] {
        let mut scene = Scene::standby_needs(2);
        scene.census = census_of(&[(scene.shards[0].record, 12)]);
        if enrolls {
            let active = &mut scene.shards[0].active;
            active.push(EventKind::Attach, host(12), ERA).unwrap();
            enrolled(active, host(12));
            scene.list(0, 12);
            let report = scene.reports.get_mut(&12).unwrap();
            report.entries.push(wait_entry(1, volume(1)));
        }
        let units = [(shard(1), host(12), Target::of(&scene.shards[0].record))];
        let ahead = scene.plan_holding(&bounds, &units);
        assert_eq!(ahead.shards[0].unit, Unit::Held, "enrolled {enrolls}");
        assert!(reserved(&ahead).is_empty(), "enrolled {enrolls}");

        scene.shards[0].unformatted = true;
        let held = scene.plan_holding(&bounds, &units);
        assert_eq!(held.shards[0].unit, Unit::Absent, "enrolled {enrolls}");
        assert_eq!(
            reserved(&held),
            [2],
            "enrolled {enrolls}: the zone's one unit goes to the other shard's start"
        );

        scene.shards[0].unformatted = false;
        scene.census = census_of(&[(scene.shards[0].record, 12), (scene.shards[1].record, 13)]);
        let other = [(shard(2), host(13), Target::of(&scene.shards[1].record))];
        let opened = scene.plan_holding(&bounds, &other);
        assert_eq!(
            (opened.shards[0].unit, opened.shards[1].unit),
            (Unit::Waiting, Unit::Held),
            "enrolled {enrolls}: the slot asks again"
        );
    }
}

/// HELD-RESTART: a shard whose owner's report matches a held restart's diagnostic entry, and whose owner entry holds
/// its device, still reserves a standby for its need, and its blocker is `RestartHeld` ahead of the device hold.
#[test]
fn a_held_restart_match_still_gets_a_standby_enrollment_and_names_restart_held_first() {
    let mut scene = Scene::standby_needs(1);
    scene.shards[0].entries = vec![owner_entry(1, |entry| entry.phase = Some(OwnerPhase::Held))];
    let device = scene.plan();
    assert_eq!(reserves(&device), [(1, 12)]);
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(12),
    };
    assert_eq!(
        state_of(&device, 1),
        (enrolling, Some(Blocker::DeviceFailureHold))
    );
    scene.shards[0].held = true;
    let plan = scene.plan();
    assert_eq!(reserves(&plan), [(1, 12)]);
    assert_eq!(state_of(&plan, 1), (enrolling, Some(Blocker::RestartHeld)));
}

/// The record a planned transfer leaves when the end of its target's attach committed between the transfer job's
/// volume read and its shard write: the owner's entry in the active volume's record is
/// ended with its pair recorded, the record names no standby, and the owner's host answers and reads live while its
/// parked process reports no entry. `standbys::need_of` counts a named owner with no live attach lost
/// (ENDED-GRANTS-NOTHING), so the plan reserves a fresh host for the shard, whether the owner's host reads live or
/// lost; that host's designation over the ended owner's tenure is what lets it take the shard over.
#[test]
fn a_live_owner_whose_attach_ended_gets_a_fresh_host_enrollment() {
    let mut scene = Scene::standby_needs(1);
    let active = &mut scene.shards[0].active;
    let seq = active.live(host(OWNER)).expect("the owner's live attach");
    let entry = active.events.iter_mut().find(|event| event.seq == seq);
    entry.expect("the owner's entry").kind = EventKind::Ended;
    assert!(active.live(host(OWNER)).is_none() && !active.pairs.is_empty());
    let fresh = ShardState::Enrolling {
        need: Need::Fresh,
        phase: EnrollPhase::Unreserved,
        host: host(12),
    };
    for owner in [None, Some(HostEvidence::Lost)] {
        if let Some(evidence) = owner {
            scene.verdicts.insert(OWNER, evidence);
        }
        let plan = scene.plan();
        assert_eq!(reserves(&plan), [(1, 12)], "{owner:?}");
        assert_eq!(state_of(&plan, 1), (fresh, None), "{owner:?}");
    }
}

fn guard_scene(successor: bool, predecessor: bool) -> Scene {
    let mut scene = Scene::standby_needs(1);
    scene.shards[0].active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(12), c_pair())])
    };
    scene.shards[0].entries = vec![owner_entry(1, |entry| {
        entry.recovery.kind = Some(RecoveryKind::Takeover);
        entry.phase = Some(if successor {
            OwnerPhase::Held
        } else {
            OwnerPhase::Serving
        });
    })];
    let mut former = owner_entry(1, |entry| {
        entry.tenure = Some((record().generation, ActivatedEpoch::new(0).unwrap()));
        entry.phase = Some(if predecessor {
            OwnerPhase::Held
        } else {
            OwnerPhase::Standby
        });
    })
    .1;
    former.role = None;
    scene.reports.get_mut(&12).unwrap().entries.push(former);
    scene
}

fn refusal(check: RecoveryCheck) -> crate::failover::report::Recovery {
    crate::failover::report::Recovery {
        kind: Some(RecoveryKind::Restart),
        outcome: Some(crate::failover::report::RecoveryOutcome::Refused),
        check: Some(check),
        ..crate::failover::report::Recovery::UNAVAILABLE
    }
}

fn guarded(plan: &Plan) -> bool {
    reserves(plan).is_empty()
        && state_of(plan, 1) == (ShardState::NoCandidate, Some(Blocker::DeviceFailureHold))
}

/// DEVICE-HOLD-GUARD over the restart's own refusal conversion: a successor whose restart refused at a device
/// command of its lineage arm, its Register, its preempt or its Report #2, or at the arm's full registrant table
/// before its bump, reports `check = recorded-holder`, `next = hold` with kind `lineage`, and beside a predecessor's device hold the plan reserves no standby. A plain
/// recorded-holder refusal of the same restart keeps kind `restart` and its exemption, so the standby is reserved.
#[test]
fn a_failed_lineage_device_step_beside_a_predecessor_device_hold_plans_no_standby() {
    use crate::failover::report::{RecoveryNext, RecoveryRefusal, RecoveryStatus};
    use crate::failover::restart::{Check, Failed, Lineage, Refused};
    let held = |check: Check| {
        let refused = Refused {
            check,
            flip: None,
            recovery: Some(Target::of(&record())),
        };
        let mut status = RecoveryStatus::NO_ATTEMPT;
        status.start(RecoveryKind::Restart, 0);
        status.refuse(RecoveryRefusal::from(&refused));
        let mut scene = guard_scene(true, true);
        let entry = &mut scene.shards[0].entries[0].1;
        entry.recovery = status.recovery(10);
        assert_eq!(
            (entry.recovery.check, entry.recovery.next),
            (
                Some(RecoveryCheck::RecordedHolder),
                Some(RecoveryNext::Hold)
            ),
            "{refused:?}"
        );
        (entry.recovery.kind, scene.plan())
    };
    for step in [
        Lineage::Register(Failed(None)),
        Lineage::Full,
        Lineage::Preempt(Failed(None)),
        Lineage::Confirm(Box::new(Check::SecondReport(Failed(None)))),
    ] {
        let (kind, plan) = held(Check::Lineage(step.clone()));
        assert_eq!(kind, Some(RecoveryKind::Lineage), "{step:?}");
        assert!(guarded(&plan), "{step:?}: {:?}", plan.steps);
    }
    let (kind, plan) = held(Check::RecordedHolder);
    assert_eq!(kind, Some(RecoveryKind::Restart));
    assert!(
        !reserves(&plan).is_empty(),
        "a plain recorded-holder hold keeps its exemption"
    );
}

#[test]
fn a_predecessor_s_sealed_store_refusal_gates_no_standby_reservation() {
    use crate::failover::restart::{Check, Failed};
    use crate::storage::page_coverage::FenceRefused;
    let sealed = |check: Check| {
        let run = crate::host::link::tests::run(7);
        let read = ShardRecord {
            attempts: 2,
            ..record()
        };
        let last = crate::host::agent::tests::refused_final(&read, run, check);
        last.entry.expect("the refusal's entry")
    };
    let beside = |entry: VolumeEntry| {
        let mut scene = guard_scene(true, false);
        let former = &mut scene.reports.get_mut(&12).unwrap().entries;
        let kept = former.pop().expect("the predecessor's entry");
        former.push(VolumeEntry {
            volume: kept.volume,
            shard: kept.shard,
            ..entry
        });
        scene.plan()
    };
    let absent = guard_scene(true, false).plan();
    assert_eq!(reserves(&absent), [(1, 12)]);
    let store = [
        Check::Bump(StoreError::Unavailable),
        Check::Coverage(FenceRefused::Unresolved { page: 0 }),
        Check::Confirm(StoreError::Refused(StoreRefusal::Condition)),
        Check::Confirm(StoreError::Unknown),
    ];
    for check in store {
        let plan = beside(sealed(check.clone()));
        assert_eq!(reserves(&plan), reserves(&absent), "{check:?}");
        assert_eq!(state_of(&plan, 1), state_of(&absent, 1), "{check:?}");
    }
    let device = beside(sealed(Check::FirstReport(Failed(None))));
    assert!(guarded(&device), "a device step's entry keeps the guard");
}

/// DEVICE-HOLD-GUARD applies the same rule to owner and predecessor entries: a sealed refusal at the bump or the
/// coverage check permits standby reservation; a sealed refusal at a device step keeps the guard.
#[test]
fn an_owner_s_sealed_store_refusal_beside_a_predecessor_s_device_hold_reserves_the_standby() {
    use crate::failover::restart::{Check, Failed};
    use crate::storage::page_coverage::FenceRefused;
    let beside = |check: Check| {
        let mut scene = guard_scene(true, true);
        scene.shards[0].record.attempts = 2;
        let run = crate::host::link::tests::run(7);
        let last = crate::host::agent::tests::refused_final(&scene.shards[0].record, run, check);
        let sealed = last.entry.expect("the refusal's entry");
        let tenure = crate::failover::report::held_tenure(Target::of(&scene.shards[0].record));
        assert_eq!(sealed.tenure, tenure);
        let owner = &mut scene.shards[0].entries[0].1;
        *owner = VolumeEntry {
            volume: owner.volume,
            shard: owner.shard,
            ..sealed
        };
        scene.plan()
    };
    let mut serving = guard_scene(false, true);
    serving.shards[0].record.attempts = 2;
    let serving = serving.plan();
    assert_eq!(reserves(&serving), [(1, 16)]);
    let store = [
        Check::Bump(StoreError::Unavailable),
        Check::Coverage(FenceRefused::Unresolved { page: 0 }),
        Check::Confirm(StoreError::Refused(StoreRefusal::Condition)),
        Check::Confirm(StoreError::Unknown),
    ];
    for check in store {
        let plan = beside(check.clone());
        assert_eq!(reserves(&plan), reserves(&serving), "{check:?}");
        let (_, blocker) = state_of(&plan, 1);
        assert_eq!(blocker, Some(Blocker::DeviceFailureHold), "{check:?}");
    }
    let device = beside(Check::FirstReport(Failed(None)));
    assert!(guarded(&device), "a device step's entry keeps the guard");
}

#[test]
fn a_device_hold_on_both_sides_of_a_takeover_plans_no_standby() {
    assert!(guarded(&guard_scene(true, true).plan()));
    assert_eq!(reserves(&guard_scene(true, false).plan()), [(1, 12)]);
    assert_eq!(reserves(&guard_scene(false, true).plan()), [(1, 16)]);
    // The held report of a lost predecessor keeps the guard while the successor holds, and a serving successor
    // clears it.
    let mut lost = guard_scene(true, true);
    lost.verdicts.insert(12, HostEvidence::Lost);
    assert!(guarded(&lost.plan()));
    let mut cleared = guard_scene(false, true);
    cleared.verdicts.insert(12, HostEvidence::Lost);
    assert_eq!(reserves(&cleared.plan()), [(1, 16)]);
    let mut serving = guard_scene(true, true);
    let owner = &mut serving.shards[0].entries[0].1;
    owner.phase = None;
    owner.serving = Some(crate::failover::serving::State::Serving);
    assert_eq!(reserves(&serving.plan()), [(1, 16)]);
    // An entry without a phase reads as serving when its readiness is granted; a withheld entry and an entry in
    // phase `Recovering` keep the guard.
    let mut withheld = guard_scene(true, true);
    let owner = &mut withheld.shards[0].entries[0].1;
    owner.phase = None;
    owner.serving = Some(crate::failover::serving::State::Serving);
    owner.withheld = true;
    assert!(guarded(&withheld.plan()));
    let mut early = guard_scene(true, true);
    let owner = &mut early.shards[0].entries[0].1;
    owner.phase = Some(OwnerPhase::Recovering);
    owner.serving = Some(crate::failover::serving::State::Serving);
    assert!(guarded(&early.plan()));
    let mut recorded = guard_scene(true, true);
    recorded.shards[0].entries[0].1.withdrawal = Some(Withdrawal::RecordedHolder);
    assert_eq!(reserves(&recorded.plan()), [(1, 16)]);
    let mut unattached = guard_scene(true, false);
    let held = owner_entry(1, |entry| entry.phase = Some(OwnerPhase::Held)).1;
    unattached.reports.get_mut(&16).unwrap().entries.push(held);
    assert_eq!(reserves(&unattached.plan()), [(1, 12)]);
    let mut other = guard_scene(true, true);
    other.reports.get_mut(&12).unwrap().entries[0].shard = shard(2);
    assert_eq!(reserves(&other.plan()), [(1, 12)]);
    let mut enrolling = guard_scene(true, true);
    enrolling.census = census_of(&[(enrolling.shards[0].record, 18)]);
    let plan = enrolling.plan();
    assert!(guarded(&plan) && plan.steps.is_empty());
    assert_eq!(plan.inflight, 1);
    let mut lineage_arm = guard_scene(true, true);
    lineage_arm.shards[0].entries[0].1.recovery.kind = Some(RecoveryKind::Lineage);
    assert!(guarded(&lineage_arm.plan()));
    let mut restart = guard_scene(true, true);
    restart.shards[0].entries[0].1.recovery.kind = Some(RecoveryKind::Restart);
    assert!(guarded(&restart.plan()));
    let mut absent = guard_scene(true, true);
    absent.shards[0].entries.clear();
    assert!(guarded(&absent.plan()));
    let mut recovering = guard_scene(true, true);
    recovering.shards[0].entries[0].1.phase = Some(OwnerPhase::Recovering);
    assert!(guarded(&recovering.plan()));
    for registration in [Withdrawal::RecordedHolder, Withdrawal::Unheld] {
        let mut scene = guard_scene(true, true);
        scene.reports.get_mut(&12).unwrap().entries[0].withdrawal = Some(registration);
        assert_eq!(reserves(&scene.plan()), [(1, 12)], "{registration:?}");
    }
    let mut refused = guard_scene(true, true);
    let former = &mut refused.reports.get_mut(&12).unwrap().entries[0];
    former.recovery = refusal(RecoveryCheck::Unheld);
    assert!(former.encode().is_ok());
    assert_eq!(reserves(&refused.plan()), [(1, 12)]);
    let mut elsewhere = guard_scene(true, true);
    elsewhere.reports.get_mut(&12).unwrap().entries[0].volume = volume(2);
    assert_eq!(reserves(&elsewhere.plan()), [(1, 12)]);
    let mut own = guard_scene(true, false);
    let owned = own.shards[0].entries[0].1;
    own.reports.get_mut(&OWNER).unwrap().entries.push(owned);
    assert_eq!(reserves(&own.plan()), [(1, 12)]);
}

/// The final entry of a bring-up held on a collided or metadata-failed load is no device hold, and as the owner's
/// entry it leaves the owner unresolved. Three arms, each as the same scene reads with no such entry:
///
/// - As the owner's entry it gives the survey's row no blocker beside the standby's enrollment, and the gate's view
///   no owner's hold, where an unloadable hold's final entry gives `DeviceFailureHold`.
/// - In a predecessor's report on another attached host, beside a successor that holds its device, it lets the
///   standby be reserved, as a predecessor with no hold does, where an unloadable hold's final entry guards the
///   reservation.
/// - As the owner's entry beside a predecessor's device hold it keeps the plan from reserving a standby, with
///   `NoCandidate` and `DeviceFailureHold`, as an absent owner entry does.
///
/// An entry of either label beside a recovery that reads `refused` or `running` is no final entry of such a hold:
/// it is a device hold, as a held entry with such a recovery is.
#[test]
fn a_held_load_s_entry_with_no_refusal_is_no_device_hold_and_leaves_its_owner_unresolved() {
    use crate::failover::report::tests::{held_beside, held_unloadable, held_unrefused};
    use crate::failover::report::{Metadata, RecoveryOutcome};
    use crate::failover::zone_loop::plan::owner_hold;
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(12),
    };
    let mut absent = Scene::standby_needs(1);
    absent.shards[0].entries.clear();
    assert_eq!(state_of(&absent.plan(), 1), (enrolling, None));
    assert_eq!(owner_hold(&absent.shards[0]), None);
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        let mut owner = Scene::standby_needs(1);
        owner.shards[0].entries = vec![owner_entry(1, |entry| {
            *entry = held_unrefused(entry, ending)
        })];
        let plan = owner.plan();
        assert_eq!(reserves(&plan), [(1, 12)], "{ending:?}");
        assert_eq!(state_of(&plan, 1), (enrolling, None), "{ending:?}");
        assert_eq!(owner_hold(&owner.shards[0]), None, "{ending:?}");

        let mut predecessor = guard_scene(true, true);
        let former = &mut predecessor.reports.get_mut(&12).unwrap().entries[0];
        former.tenure = Some((record().generation, ActivatedEpoch::new(2).unwrap()));
        assert!(guarded(&predecessor.plan()), "a held predecessor");
        let former = &mut predecessor.reports.get_mut(&12).unwrap().entries[0];
        *former = held_unrefused(former, ending);
        assert_eq!(
            reserves(&predecessor.plan()),
            reserves(&guard_scene(true, false).plan()),
            "{ending:?}"
        );
        assert_eq!(reserves(&predecessor.plan()), [(1, 12)], "{ending:?}");

        let mut unresolved = guard_scene(true, true);
        let owned = &mut unresolved.shards[0].entries[0].1;
        *owned = held_unrefused(owned, ending);
        assert!(guarded(&unresolved.plan()), "{ending:?}");
    }
    let mut owner = Scene::standby_needs(1);
    owner.shards[0].entries = vec![owner_entry(1, |entry| *entry = held_unloadable(entry))];
    let hold = Some(Blocker::DeviceFailureHold);
    assert_eq!(state_of(&owner.plan(), 1), (enrolling, hold));
    assert_eq!(owner_hold(&owner.shards[0]), hold);
    let mut predecessor = guard_scene(true, true);
    let former = &mut predecessor.reports.get_mut(&12).unwrap().entries[0];
    former.tenure = Some((record().generation, ActivatedEpoch::new(2).unwrap()));
    *former = held_unloadable(former);
    assert!(guarded(&predecessor.plan()), "an unloadable hold");
    let outcomes = [RecoveryOutcome::Refused, RecoveryOutcome::Running];
    for (ending, outcome) in [Metadata::Collided, Metadata::MetadataFailed]
        .into_iter()
        .flat_map(|ending| outcomes.map(|outcome| (ending, outcome)))
    {
        let mut owner = Scene::standby_needs(1);
        owner.shards[0].entries = vec![owner_entry(1, |entry| {
            *entry = held_beside(entry, ending, outcome)
        })];
        let at = format!("{ending:?} beside {outcome:?}");
        assert_eq!(state_of(&owner.plan(), 1), (enrolling, hold), "{at}");
        assert_eq!(owner_hold(&owner.shards[0]), hold, "{at}");
    }
}

/// A host whose last accepted report holds the final entry of a hold on a collided or metadata-failed load, for the
/// shard's active volume, is barred from neither a standby's place nor a replacement, as a host with no such entry
/// is not. Host 12 is the candidate the plan reserves for shard 1, and the owner takes the replacement of its own
/// shard. A device hold in that host's report bars it from each.
#[test]
fn a_host_that_reports_a_held_load_s_entry_with_no_refusal_is_barred_from_no_place() {
    use crate::failover::report::Metadata;
    use crate::failover::report::tests::held_unrefused;
    let device = owner_entry(1, |entry| entry.phase = Some(OwnerPhase::Held)).1;
    let reserved = |entry: Option<VolumeEntry>| {
        let mut scene = Scene::standby_needs(1);
        scene.reports.get_mut(&12).unwrap().entries.extend(entry);
        reserves(&scene.plan())
    };
    let replaced = |entry: Option<VolumeEntry>| {
        let mut scene = Scene::standby_needs(1);
        created_receipt(&mut scene.shards[0]);
        scene.reports.get_mut(&OWNER).unwrap().entries.extend(entry);
        replace_host(&scene.plan(), 1).unwrap()
    };
    assert_eq!(reserved(None), [(1, 12)]);
    assert_ne!(reserved(Some(device)), [(1, 12)], "a device hold");
    assert_eq!(replaced(None), Some(host(OWNER)));
    assert_ne!(replaced(Some(device)), Some(host(OWNER)), "a device hold");
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        let held = held_unrefused(&device, ending);
        assert_eq!(reserved(Some(held)), [(1, 12)], "{ending:?}");
        assert_eq!(replaced(Some(held)), Some(host(OWNER)), "{ending:?}");
    }
}

#[test]
fn a_predecessor_s_device_hold_behind_the_fence_s_mark_keeps_the_guard_while_the_successor_holds() {
    let fenced = |predecessor: bool| {
        let mut scene = guard_scene(true, predecessor);
        let active = &mut scene.shards[0].active;
        let (seq, _) = active.latest(host(12)).expect("host 12's entry");
        let entry = active.events.iter_mut().find(|event| event.seq == seq);
        let entry = entry.expect("host 12's entry");
        entry.kind = EventKind::Ended;
        entry.instance = entry
            .instance
            .or(Some(crate::failover::takeover::tests::instance_of(host(
                12,
            ))));
        let era = entry.era;
        active.push(EventKind::Detach, host(12), era).unwrap();
        let active = &scene.shards[0].active;
        assert_eq!(
            active.live(host(12)),
            None,
            "the fence ended host 12's attach"
        );
        assert!(
            active.deposed(host(12)).is_some(),
            "the fence's mark stands"
        );
        scene.plan()
    };
    let held = fenced(true);
    assert!(
        guarded(&held),
        "the deposed predecessor's device hold keeps the guard, and the plan reserves no standby for the held \
         successor: {:?}",
        held.steps
    );
    assert!(
        !reserves(&fenced(false)).is_empty(),
        "a deposed predecessor with no device hold leaves the guard off"
    );
}

/// DEVICE-HOLD-GUARD reads a predecessor's hold from an entry of its report: beside a held successor, a former
/// owner whose report lists no entry of the shard is reserved as the shard's standby, as one whose report reads
/// `Standby` is. The scene with the former owner's held entry plans no standby, and the same scene with that
/// host's entries cleared reserves it.
#[test]
fn a_former_owner_with_no_entry_is_reserved_beside_a_held_successor() {
    let mut scene = guard_scene(true, true);
    assert!(guarded(&scene.plan()));
    scene.reports.get_mut(&12).unwrap().entries.clear();
    assert_eq!(
        reserves(&scene.plan()),
        [(1, 12)],
        "a loop that holds no move of the shard reads the former owner's entry alone"
    );
    let behind = |moves: u32| {
        let owners = [host(12), host(OWNER)];
        let marked = &owners[..2 * moves as usize];
        let slots = Slots::moved_to((shard(1), volume(1)), moves, marked).shown_short(shard(1));
        let units = counted(&scene.observation());
        let bounds = bounds_with(|_| {});
        plan_over(&scene, &bounds, (&BTreeSet::new(), &slots), &units)
    };
    let held = behind(1);
    assert_eq!(
        (reserves(&held), state_of(&held, 1)),
        (vec![], (ShardState::NoCandidate, Some(Blocker::MoveBound))),
        "behind one takeover whose successor showed its own hold, the loop reserves nobody"
    );
    assert_eq!(
        reserves(&behind(0)),
        [(1, 12)],
        "a served tenure or an hour sets the count back and ends that hold"
    );
}

/// With a serving owner, a slot host that reports the device-failure hold on the shard's active volume retains its
/// slot and counts as one in-flight unit. The hold blocks `Attach` in `Recorded` and `Designate` in `Enrolled`.
#[test]
fn a_slot_host_that_reports_the_device_hold_gets_no_enrollment_step() {
    let slotted = |held: bool, enrolled: bool, listed: bool| {
        let mut scene = guard_scene(false, held);
        if !enrolled {
            let pairs = &mut scene.shards[0].active.pairs;
            pairs.retain(|pair| pair.host != host(12));
        }
        if !listed {
            scene.volumes.clear();
        }
        scene.census = census_of(&[(scene.shards[0].record, 12)]);
        (scene.plan(), Target::of(&scene.shards[0].record))
    };
    let (shard, host) = (shard(1), host(12));
    for (enrolled, phase) in [
        (true, EnrollPhase::Enrolled),
        (false, EnrollPhase::Recorded),
    ] {
        let enrolling = ShardState::Enrolling {
            need: Need::Standby,
            phase,
            host,
        };
        let (plan, _) = slotted(true, enrolled, true);
        assert!(plan.steps.is_empty(), "{phase:?}: {:?}", plan.steps);
        assert_eq!(
            state_of(&plan, 1),
            (enrolling, Some(Blocker::DeviceFailureHold))
        );
        assert_eq!(plan.inflight, 1);
        let (plan, target) = slotted(false, enrolled, true);
        let step = match enrolled {
            true => Step::Designate {
                shard,
                host,
                target,
            },
            false => Step::Attach {
                shard,
                host,
                target,
            },
        };
        assert_eq!(plan.steps, [step]);
        assert_eq!(state_of(&plan, 1), (enrolling, None));
    }
    // For a recorded attach, a missing volume listing makes `ControlPlaneUnavailable` take precedence over
    // `DeviceFailureHold`.
    let (plan, _) = slotted(true, false, false);
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    assert_eq!(state_of(&plan, 1).1, Some(Blocker::ControlPlaneUnavailable));
    let reserved = |held: bool| {
        let mut scene = guard_scene(false, held);
        scene.shards[0].active = unattached(1, OWNER, None, volume_record()).active;
        scene.reports.get_mut(&12).unwrap().host.build.era = crate::failover::records::MIN_ERA - 1;
        scene.census = census_of(&[(scene.shards[0].record, 12)]);
        scene.plan()
    };
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Reserved,
        host,
    };
    for (held, blocker) in [
        (true, Blocker::DeviceFailureHold),
        (false, Blocker::NoEligibleHost),
    ] {
        let plan = reserved(held);
        assert!(plan.steps.is_empty(), "held {held}: {:?}", plan.steps);
        assert_eq!(
            state_of(&plan, 1),
            (enrolling, Some(blocker)),
            "held {held}"
        );
    }
}

#[test]
fn host_side_labels_give_their_shard_its_blocker() {
    let protected = |change: fn(&mut VolumeEntry)| {
        let mut scene = Scene::new(vec![records(1, OWNER, Some(12), volume_record())]);
        scene.shards[0].entries = vec![owner_entry(1, change)];
        state_of(&scene.plan(), 1)
    };
    let at = |blocker| (ShardState::Protected, blocker);
    let recorded = protected(|entry| entry.withdrawal = Some(Withdrawal::RecordedHolder));
    assert_eq!(recorded, at(Some(Blocker::RecordedHolderHold)));
    let held_refused = |entry: &mut VolumeEntry| {
        entry.phase = Some(OwnerPhase::Held);
        entry.recovery = refusal(RecoveryCheck::RecordedHolder);
    };
    assert!(owner_entry(1, held_refused).1.encode().is_ok());
    assert_eq!(
        protected(held_refused),
        at(Some(Blocker::RecordedHolderHold))
    );
    let held_unfenced = |entry: &mut VolumeEntry| {
        entry.phase = Some(OwnerPhase::Held);
        entry.recovery = refusal(RecoveryCheck::Unfenced);
    };
    assert_eq!(
        protected(held_unfenced),
        at(Some(Blocker::RecordedHolderHold))
    );
    let device = protected(|entry| entry.phase = Some(OwnerPhase::Held));
    assert_eq!(device, at(Some(Blocker::DeviceFailureHold)));
    let unheld = protected(|entry| {
        entry.phase = Some(OwnerPhase::Held);
        entry.withdrawal = Some(Withdrawal::Unheld);
    });
    assert_eq!(unheld, at(None));
    // The report decoder takes the `unverified` label only beside a withdrawn or closed serving machine.
    let unverified = |entry: &mut VolumeEntry| {
        entry.phase = Some(OwnerPhase::Held);
        entry.serving = Some(crate::failover::serving::State::Withdrawn);
        entry.withdrawal = Some(Withdrawal::Unverified);
    };
    assert!(owner_entry(1, unverified).1.encode().is_ok());
    assert_eq!(protected(unverified), at(None));
    UNVERIFIED_AS_DEVICE.set(true);
    let planted = protected(unverified);
    UNVERIFIED_AS_DEVICE.set(false);
    assert_eq!(
        planted,
        at(Some(Blocker::DeviceFailureHold)),
        "control: the unverified label read as a device hold blocks the shard"
    );
    assert_eq!(protected(|_| {}), at(None));
    let suspecting = |owner: HostEvidence, standby: Option<u64>, own: Option<u64>| {
        let mut scene = Scene::new(vec![records(1, OWNER, Some(12), volume_record())]);
        scene.verdicts.insert(OWNER, owner);
        scene
            .reports
            .get_mut(&12)
            .unwrap()
            .host
            .detector
            .self_suspect_us = standby;
        scene
            .reports
            .get_mut(&OWNER)
            .unwrap()
            .host
            .detector
            .self_suspect_us = own;
        state_of(&scene.plan(), 1)
    };
    let unknown = HostEvidence::Unknown;
    let selfish = Some(Blocker::SelfSuspect);
    assert_eq!(suspecting(unknown, Some(5 * S), None), at(selfish));
    assert_eq!(suspecting(unknown, Some(0), None), at(None));
    assert_eq!(suspecting(unknown, None, None), at(None));
    assert_eq!(suspecting(unknown, None, Some(5 * S)), at(None));
    assert_eq!(suspecting(HostEvidence::Live, Some(5 * S), None), at(None));
    let mut gray = Scene::new(vec![records(1, OWNER, Some(12), volume_record())]);
    gray.reports
        .get_mut(&12)
        .unwrap()
        .host
        .detector
        .self_suspect_us = Some(5 * S);
    let health = &mut gray.reports.get_mut(&OWNER).unwrap().host.health;
    *health = Some(crate::failover::report::Health::Unhealthy);
    assert_eq!(state_of(&gray.plan(), 1), at(selfish));
    // The owner's hold label outranks its standby's self-suspicion.
    gray.shards[0].entries = vec![owner_entry(1, |entry| entry.phase = Some(OwnerPhase::Held))];
    assert_eq!(
        state_of(&gray.plan(), 1),
        at(Some(Blocker::DeviceFailureHold))
    );
    // An enrollment's own blocker outranks the owner's hold label.
    let mut short = Scene::standby_needs(1);
    for (number, report) in short.reports.iter_mut() {
        *report = report_of(host(*number), Gauge::known(0, 64), Gauge::known(2, 2));
    }
    short.shards[0].entries = vec![owner_entry(1, |entry| {
        entry.withdrawal = Some(Withdrawal::RecordedHolder)
    })];
    assert_eq!(
        state_of(&short.plan(), 1),
        (ShardState::NoCandidate, Some(Blocker::Headroom))
    );
    let mut gone = Scene::new(vec![records(1, OWNER, Some(12), volume_record())]);
    gone.verdicts.insert(OWNER, HostEvidence::Lost);
    gone.verdicts.insert(12, HostEvidence::Lost);
    gone.reports
        .get_mut(&12)
        .unwrap()
        .host
        .detector
        .self_suspect_us = Some(5 * S);
    let (state, blocker) = state_of(&gone.plan(), 1);
    assert!(matches!(
        state,
        ShardState::Enrolling {
            need: Need::Fresh,
            ..
        }
    ));
    assert_eq!(blocker, None);
}

/// QUORUM-PREMISE: hosts 11, 15 and 18 read lost, so the possible probers of standby 12 stand in partition 1 alone.
#[test]
fn a_self_suspecting_standby_outranks_quorum_unreachable() {
    let cut_off = |dwell: Option<u64>| {
        let mut scene = Scene::new(vec![records(1, OWNER, Some(12), volume_record())]);
        for lost in [OWNER, 15, 18] {
            scene.verdicts.insert(lost, HostEvidence::Lost);
        }
        scene
            .reports
            .get_mut(&12)
            .unwrap()
            .host
            .detector
            .self_suspect_us = dwell;
        state_of(&scene.plan(), 1)
    };
    let at = |blocker| (ShardState::Protected, Some(blocker));
    assert_eq!(cut_off(Some(5 * S)), at(Blocker::SelfSuspect));
    assert_eq!(cut_off(None), at(Blocker::QuorumUnreachable));
}

#[test]
fn a_lost_owner_beside_a_standby_with_an_untrusted_clock_reads_standby_stalled() {
    use crate::failover::report::ClockTrust;
    let stated = |owner: Option<HostEvidence>, clock: Option<ClockTrust>| {
        let mut scene = Scene::new(vec![records(1, OWNER, Some(12), volume_record())]);
        if let Some(evidence) = owner {
            scene.verdicts.insert(OWNER, evidence);
        }
        scene.reports.get_mut(&12).unwrap().host.detector.clock = clock;
        state_of(&scene.plan(), 1)
    };
    let at = |blocker| (ShardState::Protected, blocker);
    let lost = Some(HostEvidence::Lost);
    let untrusted = Some(ClockTrust::Untrusted);
    assert_eq!(stated(lost, untrusted), at(Some(Blocker::StandbyStalled)));
    assert_eq!(stated(lost, Some(ClockTrust::Trusted)), at(None));
    assert_eq!(stated(lost, None), at(None));
    assert_eq!(stated(None, untrusted), at(None));
}

#[test]
fn a_volume_record_that_names_another_shard_outranks_a_stalled_standby() {
    use crate::failover::report::ClockTrust;
    let stated = |named: Option<u32>| {
        let mut held = records(1, OWNER, Some(12), volume_record());
        held.active.shard = named.map(shard);
        let mut scene = Scene::new(vec![held]);
        scene.verdicts.insert(OWNER, HostEvidence::Lost);
        let detector = &mut scene.reports.get_mut(&12).unwrap().host.detector;
        detector.clock = Some(ClockTrust::Untrusted);
        state_of(&scene.plan(), 1)
    };
    let at = |blocker| (ShardState::Protected, Some(blocker));
    assert_eq!(stated(Some(9)), at(Blocker::ForeignVolume));
    assert_eq!(stated(Some(1)), at(Blocker::StandbyStalled));
    assert_eq!(stated(None), at(Blocker::StandbyStalled));
}

#[test]
fn a_flip_request_at_the_current_tenure_plans_no_step() {
    use crate::failover::records::Reach;
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut scene = Scene::standby_needs(1);
        scene.shards[0].record.reach = reach;
        scene.shards[0].entries = vec![owner_entry(1, |entry| entry.flip = true)];
        let plan = scene.plan();
        let retirement = (
            ShardState::RetirementRequested,
            Some(Blocker::RetirementRequested),
        );
        assert_eq!(state_of(&plan, 1), retirement, "{reach:?}");
        assert!(plan.steps.is_empty(), "{reach:?}: {:?}", plan.steps);
    }
}

/// The phase and the exit label under which each row of the two cases below reads its entry: as an owner's duties
/// publish it, with neither, and as a bring-up that parked on its request publishes it, in the phase `parked`
/// under the label `retire`. The planner reads the request from the serving state, the metadata outcome and the
/// flip flag, so both forms read alike.
const PUBLISHED: [Option<(OwnerPhase, crate::failover::report::Ended)>; 2] = [
    None,
    Some((OwnerPhase::Parked, crate::failover::report::Ended::Retire)),
];

#[test]
fn a_foreign_format_owner_entry_requests_the_retirement_and_plans_no_step() {
    use crate::failover::report::Metadata;
    use crate::failover::serving::State;
    let foreign = Metadata::ForeignFormat;
    for (metadata, serving, retires) in [
        (foreign, None, false),
        (foreign, Some(State::PreBoundary), true),
        (foreign, Some(State::Recovering), true),
        (foreign, Some(State::Serving), true),
        (foreign, Some(State::Withdrawn), false),
        (foreign, Some(State::Closed), false),
        (Metadata::Unsupported, Some(State::Recovering), false),
        (Metadata::OtherDevice, Some(State::Recovering), false),
        (Metadata::BlankDevice, Some(State::Recovering), false),
    ] {
        for published in PUBLISHED {
            let mut scene = Scene::standby_needs(1);
            scene.shards[0].entries = vec![owner_entry(1, |entry| {
                entry.metadata = Some(metadata);
                entry.serving = serving;
                if let Some((phase, ended)) = published {
                    (entry.phase, entry.ended) = (Some(phase), Some(ended));
                }
            })];
            let plan = scene.plan();
            let state = state_of(&plan, 1);
            let retirement = (
                ShardState::RetirementRequested,
                Some(Blocker::RetirementRequested),
            );
            assert_eq!(
                state == retirement,
                retires,
                "{metadata:?} {serving:?} {published:?}: {state:?}"
            );
            if retires {
                assert!(plan.steps.is_empty());
            }
        }
    }
}

#[test]
fn a_foreign_format_owner_entry_of_a_single_reach_shard_requests_no_retirement() {
    use crate::failover::records::Reach;
    use crate::failover::report::Metadata;
    use crate::failover::serving::State;
    let retirement = (
        ShardState::RetirementRequested,
        Some(Blocker::RetirementRequested),
    );
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        for serving in [
            State::PreBoundary,
            State::Recovering,
            State::Serving,
            State::Withdrawn,
            State::Closed,
        ] {
            let stands = !matches!(serving, State::Withdrawn | State::Closed);
            for (flip, published) in [false, true]
                .into_iter()
                .flat_map(|flip| PUBLISHED.map(|published| (flip, published)))
            {
                let mut scene = Scene::standby_needs(1);
                scene.shards[0].record.reach = reach;
                scene.shards[0].entries = vec![owner_entry(1, |entry| {
                    entry.metadata = Some(Metadata::ForeignFormat);
                    entry.serving = Some(serving);
                    entry.flip = flip;
                    if let Some((phase, ended)) = published {
                        (entry.phase, entry.ended) = (Some(phase), Some(ended));
                    }
                })];
                let plan = scene.plan();
                let state = state_of(&plan, 1);
                let requested = (reach == Reach::Shared && stands) || flip;
                let signals = (
                    state.0 == ShardState::RetirementRequested,
                    state.1 == Some(Blocker::RetirementRequested),
                );
                assert_eq!(
                    signals,
                    (requested, requested),
                    "{reach:?} {serving:?} flip {flip} {published:?}: the state and the blocker both read the request or neither does: {state:?}"
                );
                if state == retirement {
                    assert!(
                        plan.steps.is_empty(),
                        "{reach:?} {serving:?} flip {flip} {published:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn volume_and_owner_evidence_give_their_states() {
    let with = |change: fn(&mut Scene)| {
        let mut scene = Scene::standby_needs(1);
        change(&mut scene);
        state_of(&scene.plan(), 1)
    };
    let impaired = with(|scene| scene.shards[0].judgement.health = Some(Health::Impaired));
    assert_eq!(
        impaired,
        (ShardState::VolumeImpaired, Some(Blocker::VolumeImpaired))
    );
    let unconfirmed = with(|scene| {
        scene.shards[0].judgement.health = Some(Health::Lost);
        scene.shards[0].judgement.complete = false;
    });
    assert_eq!(
        unconfirmed,
        (ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed))
    );
    let correlated = with(|scene| {
        scene.shards[0].judgement.health = Some(Health::Lost);
        scene.shards[0].judgement.others = 1;
    });
    assert_eq!(
        correlated,
        (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold))
    );
    let owner = with(|scene| {
        scene.verdicts.insert(OWNER, HostEvidence::Conflict);
    });
    assert_eq!(
        owner,
        (ShardState::OwnerUnknown, Some(Blocker::OwnerNotReady))
    );
    let standby = with(|scene| {
        scene.shards[0].record.standby = Some(host(12));
        let active = &mut scene.shards[0].active;
        active.push(EventKind::Attach, host(12), ERA).unwrap();
        enrolled(active, host(12));
        scene.verdicts.insert(12, HostEvidence::Unknown);
    });
    assert_eq!(
        standby,
        (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed))
    );
    let closed = with(|scene| {
        let full = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
        scene.shards[0].active = VolumeRecord {
            volume: volume(1),
            ..full
        };
    });
    assert_eq!(closed, (ShardState::Closed, Some(Blocker::AttachClosed)));
}

/// An isolated loss provisions once its run of complete views reaches the configured `loss_ticks`; a loss beside
/// another impaired volume holds on any view once confirmed, and defers before.
#[test]
fn the_loss_run_follows_the_configured_loss_ticks() {
    let bounds = bounds_with(|config| config.loss_ticks = 3);
    let with = |streak: u32, complete: bool, others: usize, confirmed: bool| {
        let mut scene = Scene::standby_needs(1);
        let judged = &mut scene.shards[0].judgement;
        judged.health = Some(Health::Lost);
        (judged.streak, judged.complete) = (streak, complete);
        (judged.others, judged.confirmed) = (others, confirmed);
        state_of(&scene.plan_under(&bounds), 1)
    };
    let unconfirmed = (ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed));
    let open = ShardState::Replacing {
        phase: crate::failover::loss::Phase::Open,
    };
    assert_eq!(
        with(2, true, 0, true),
        unconfirmed,
        "one view short of the run"
    );
    assert_eq!(with(3, true, 0, false), (open, None), "the run");
    assert_eq!(with(3, false, 0, true), unconfirmed, "an incomplete view");
    let held = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
    assert_eq!(with(0, false, 1, true), held, "a confirmed correlated loss");
    assert_eq!(
        with(3, true, 1, false),
        unconfirmed,
        "an unconfirmed correlated loss"
    );
}

pub(super) fn warm(fixture: &mut Fixture, ticks: u64) {
    for step in 0..ticks {
        surveyed(fixture, START + step * 10 * S);
    }
}

pub(super) fn roomy_fixture(hosts: u64, shards: u32) -> Fixture {
    let mut fixture = Fixture::new(hosts, shards);
    fixture.headroom = crate::failover::report::Headroom {
        attachments: Gauge::known(0, 64),
        recovery: Gauge::known(0, 2),
        ..fixture.headroom
    };
    let mut listing = super::directory::listing(hosts, shards);
    for entry in &mut listing.hosts {
        entry.placement.color = Color((entry.host.get() % 2) as u16);
    }
    fixture.listing = Some(listing);
    fixture
}

#[test]
fn survey_changes_no_store_key_and_calls_no_attachment_over_ticks_with_unmet_needs() {
    let mut fixture = roomy_fixture(6, 3);
    let before = fixture.commits();
    warm(&mut fixture, 100);
    assert_eq!(fixture.commits(), before);
    let events = fixture.world.events();
    assert!(
        !events
            .iter()
            .any(|seen| matches!(seen, Event::Write(_) | Event::Attachments(_)))
    );
    let survey = fixture.zone.survey(
        Ok(fixture.directory()),
        &mut fixture.world,
        START + 1_000 * S,
    );
    assert!(!survey.plan().holds.warm_up);
    assert!(!reserves(survey.plan()).is_empty());
}

/// Designates `standby` for shard `number` with no pair enrolled, first recording its attach of the active volume
/// when the volume record shows it no live attach.
pub(super) fn designate_unenrolled(fixture: &Fixture, number: u32, standby: Host) {
    let mut owner = Client::open(fixture.store.clone(), MemLog::default()).unwrap();
    let read = owner
        .read::<ShardRecord>(Key::Shard(shard(number)))
        .unwrap();
    let active = owner
        .read::<VolumeRecord>(Key::Volume(read.value().active))
        .unwrap();
    if active.value().live(standby).is_none() {
        let mut attached = active.value().clone();
        let era = attached.events[0].era;
        attached.push(EventKind::Attach, standby, era).unwrap();
        owner.replace(&active, attached).unwrap();
    }
    let target = Target::of(read.value());
    owner.designate(&read, target, standby).unwrap();
}

/// [`designate_unenrolled`] with the standby's pair enrolled for its attach, as a completed enrollment leaves it.
pub(super) fn designate_attached(fixture: &mut Fixture, number: u32, standby: Host) {
    designate_unenrolled(fixture, number, standby);
    let mut owner = Client::open(fixture.store.clone(), MemLog::default()).unwrap();
    let read = owner
        .read::<ShardRecord>(Key::Shard(shard(number)))
        .unwrap();
    let held = owner
        .read::<VolumeRecord>(Key::Volume(read.value().active))
        .unwrap();
    let pair = standby_pair(held.value(), standby);
    let bounds = fixture.zone.bounds.bounds();
    let enrolled = held.value().enroll(standby, pair, bounds).unwrap().unwrap();
    owner.replace(&held, enrolled).unwrap();
    let (active, listed) = (read.value().active, instance(standby.get()));
    let mut rows = fixture.world.volumes.iter();
    let shown = |row: &ListedVolume| row.attachments.iter().any(|id| id == listed.as_str());
    if !rows.any(|row| row.volume == active && shown(row)) {
        fixture.world.attach(active, listed);
    }
}

/// The pair a fixture standby enrolls for its live attach of `volume`: the EXHID of its host number under that
/// attach's key, as `enrolled` records it. Host numbers that agree in their low byte share an EXHID.
pub(super) fn standby_pair(
    volume: &VolumeRecord,
    standby: Host,
) -> crate::failover::evidence::Pair {
    crate::failover::evidence::Pair {
        exhid: crate::failover::evidence_tests::exhid(standby.get() as u8),
        key: volume.attach_key(standby).unwrap(),
    }
}

pub(super) fn designate_all(fixture: &mut Fixture) {
    for number in 1..=fixture.shards {
        let standby = fixture_standby(fixture, number);
        designate_attached(fixture, number, standby);
    }
}

/// [`designate_all`] with each standby's pair left unenrolled.
pub(super) fn designate_all_unenrolled(fixture: &Fixture) {
    for number in 1..=fixture.shards {
        designate_unenrolled(fixture, number, fixture_standby(fixture, number));
    }
}

fn fixture_standby(fixture: &Fixture, number: u32) -> Host {
    host(1 + u64::from(number + 1) % fixture.hosts)
}

fn satisfied(plan: &Plan) -> bool {
    let shards: Vec<u32> = plan.shards.iter().map(|entry| entry.shard.get()).collect();
    plan.steps.is_empty()
        && shards == [1, 2, 3]
        && plan
            .shards
            .iter()
            .all(|entry| entry.state == ShardState::Protected)
}

#[test]
fn a_satisfied_zone_plans_nothing_for_a_thousand_ticks() {
    let mut fixture = roomy_fixture(4, 3);
    fixture.waiting = true;
    designate_all(&mut fixture);
    let before = fixture.commits();
    for step in 0..1_000 {
        let survey = surveyed(&mut fixture, START + step * 10 * S);
        assert!(
            survey.plan().steps.is_empty(),
            "tick {step}: {:?}",
            survey.plan()
        );
        if step > 10 {
            assert!(satisfied(survey.plan()), "tick {step}: {:?}", survey.plan());
        }
    }
    assert_eq!(fixture.commits(), before);
}

#[test]
fn warm_up_and_the_operator_hold_start_no_attach() {
    let mut fixture = roomy_fixture(6, 2);
    let first = surveyed(&mut fixture, START);
    assert!(first.plan().holds.warm_up && first.plan().steps.is_empty());
    assert!(first.status().holds.warm_up);
    warm(&mut fixture, 10);
    let mut held = fixture.listing.clone().unwrap();
    held.version = 2;
    held.zone_hold = true;
    fixture.listing = Some(held);
    let survey = surveyed(&mut fixture, START + 200 * S);
    assert!(survey.plan().holds.operator && !survey.plan().holds.warm_up);
    assert_eq!(survey.status().holds, survey.plan().holds);
    let attaching = |step: &Step| {
        matches!(
            step,
            Step::Reserve { .. } | Step::RecordAttach { .. } | Step::Attach { .. }
        )
    };
    assert!(!survey.plan().steps.iter().any(attaching));
}

#[test]
fn the_color_filter_and_the_attachment_gauge_exclude_their_hosts() {
    let mut color = Scene::standby_needs(1);
    color
        .listing
        .hosts
        .retain(|entry| [OWNER, 13, 19].contains(&entry.host.get()));
    assert_eq!(
        state_of(&color.plan(), 1),
        (ShardState::NoCandidate, Some(Blocker::Placement))
    );
    let mut attachments = Scene::standby_needs(1);
    for (number, report) in attachments.reports.iter_mut() {
        *report = report_of(host(*number), Gauge::known(2, 2), Gauge::known(0, 2));
    }
    assert_eq!(
        state_of(&attachments.plan(), 1),
        (ShardState::NoCandidate, Some(Blocker::Headroom))
    );
}

#[test]
fn new_reservations_order_by_need_then_exposure_then_owner_then_shard() {
    let mut shards: Vec<ShardRecords> = (1..=3)
        .map(|n| records(n, OWNER, None, volume_record()))
        .collect();
    shards.push(records(4, 13, Some(15), volume_record()));
    let mut scene = Scene::new(shards);
    scene.verdicts.insert(13, HostEvidence::Lost);
    scene.verdicts.insert(15, HostEvidence::Lost);
    let bounds = bounds_with(|config| config.enroll_inflight_max = 64);
    let starts = BTreeMap::new();
    let mut exposure = Exposure::default();
    exposure.observe(shard(3), false, START - 100 * S);
    exposure.observe(shard(1), false, START - 10 * S);
    let context = Context {
        bounds: &bounds,
        now_us: START,
        tick: 1,
        warming: false,
        starts: &starts,
        exposure: &exposure,
        stuck: &BTreeSet::new(),
        overdue: &BTreeSet::new(),
        silent: &BTreeSet::new(),
        orphaned: &BTreeSet::new(),
        due: &BTreeSet::new(),
        slots: &Slots::default(),
        units: &counted(&scene.observation()),
        withheld: &BTreeMap::new(),
        unissued: &BTreeMap::new(),
        debts: &Debts::default(),
        moving: &Moves::NONE,
        unproven: &BTreeSet::new(),
        lapsed: &BTreeSet::new(),
        kept: &BTreeSet::new(),
        replacing: &BTreeSet::new(),
        stalled: &BTreeSet::new(),
        fenced: &BTreeSet::new(),
        taking: &BTreeSet::new(),
    };
    let plan = plan(&scene.observation(), &context);
    let order: Vec<u32> = reserves(&plan).iter().map(|(shard, _)| *shard).collect();
    assert_eq!(order, [4, 3, 1, 2]);
}

#[test]
fn one_tick_reserves_a_host_up_to_its_limits_once_across_shards() {
    let mut scene = Scene::standby_needs(4);
    scene
        .listing
        .hosts
        .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
    let others: Vec<_> = (5..=9)
        .map(|n| (shard_record(n, OWNER, None), 12))
        .collect();
    scene.census = census_of(&others);
    scene.listing.shards.extend((5..=9).map(shard_entry));
    scene.listing.host_roles_max = 64;
    let bounds = bounds_with(|config| {
        config.enroll_inflight_max = 64;
        config.standbys_per_host_max = 6;
    });
    let plan = scene.plan_under(&bounds);
    assert_eq!(reserves(&plan), [(1, 12)]);
}

#[test]
fn a_slot_held_through_a_listing_outage_still_counts_in_flight() {
    let mut recorded = lineage(&[(c_host(), c_pair())]);
    recorded.pairs.retain(|pair| pair.host != c_host());
    let mut shards = vec![records(1, OWNER, None, recorded)];
    shards.extend((2..=6).map(|n| records(n, OWNER, None, volume_record())));
    let mut scene = Scene::new(shards);
    scene.listing.hosts.push(placed(c_host().get(), 0, 0));
    scene.verdicts.insert(c_host().get(), HostEvidence::Live);
    scene.reports.insert(c_host().get(), plenty(c_host().get()));
    scene.census = census_of(&[(scene.shards[0].record, c_host().get())]);
    let mut observation = scene.observation();
    let zone = observation.zone.as_mut().unwrap();
    zone.volumes = Err(crate::failover::attachments::Unlisted);
    for view in &mut zone.shards {
        view.records
            .as_mut()
            .unwrap()
            .as_mut()
            .unwrap()
            .judgement
            .health = None;
    }
    let plan = plan_with(&observation, &bounds_with(|_| {}));
    assert_eq!(plan.inflight, 1);
    assert!(plan.steps.is_empty());
    let unknown = state_of(&plan, 2);
    assert_eq!(unknown.1, Some(Blocker::ControlPlaneUnavailable));
    let recorded = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Recorded,
        host: c_host(),
    };
    let unlisted = (recorded, Some(Blocker::ControlPlaneUnavailable));
    assert_eq!(state_of(&plan, 1), unlisted);
    assert!(!plan.steps.iter().any(|step| step.shard() == shard(1)));
}

#[test]
fn a_quarter_of_hosts_within_the_largest_partition_holds_nothing() {
    let mut scene = hold_scene(5);
    for entry in &mut scene.listing.hosts {
        entry.placement.partition =
            crate::failover::arbiter::Partition((entry.host.get() % 2) as u32);
    }
    let plan = scene.plan();
    assert!(!plan.holds.zone_host);
    assert_eq!(reserves(&plan).len(), 1);
}

#[test]
fn an_unobserved_directory_leaves_every_known_shard_unobserved() {
    let mut fixture = roomy_fixture(4, 2);
    warm(&mut fixture, 2);
    let survey = fixture.zone.survey(
        Err(crate::failover::zone_loop::sources::Unreachable),
        &mut fixture.world,
        START + 100 * S,
    );
    let states: Vec<ShardState> = survey
        .plan()
        .shards
        .iter()
        .map(|entry| entry.state)
        .collect();
    let unobserved = ShardState::Unobserved(Source::Directory);
    assert_eq!(states, [unobserved; 2]);
    let blockers: Vec<Option<Blocker>> = (survey.plan().shards.iter())
        .map(|entry| entry.blocker)
        .collect();
    assert_eq!(blockers, [None; 2]);
}

#[test]
fn the_start_window_holds_across_surveys() {
    let mut fixture = roomy_fixture(8, 20);
    let mut listing = fixture.listing.clone().unwrap();
    listing.host_roles_max = 64;
    fixture.listing = Some(listing);
    fixture.zone.bounds = bounds_with(|config| {
        config.enroll_inflight_max = 64;
        config.standbys_per_host_max = 64;
    });
    let mut admitted: BTreeMap<(Shard, Host, VolumeId), u64> = BTreeMap::new();
    for step in 0..120 {
        let now = START + step * 10 * S;
        let survey = surveyed(&mut fixture, now);
        admitted.retain(|_, at| now - *at < 600 * S);
        for &start in &survey.plan().starts {
            admitted.entry(start).or_insert(now);
        }
        assert!(admitted.len() <= 16, "tick {step}: {}", admitted.len());
    }
}

#[test]
fn the_survey_remembers_admitted_starts_across_a_changed_directory() {
    let mut fixture = roomy_fixture(8, 20);
    let mut listing = fixture.listing.clone().unwrap();
    listing.host_roles_max = 64;
    fixture.listing = Some(listing.clone());
    fixture.zone.bounds = bounds_with(|config| {
        config.enroll_inflight_max = 64;
        config.standbys_per_host_max = 64;
    });
    let window = fixture.zone.bounds.config().attach_window_us;
    let (first, started) = warmed(&mut fixture);
    let batch: BTreeSet<Shard> = (first.plan().starts.iter())
        .map(|&(shard, ..)| shard)
        .collect();
    assert_eq!(batch.len(), 16);
    let mut rest = listing;
    rest.version = 2;
    rest.shards.retain(|entry| !batch.contains(&entry.shard));
    fixture.listing = Some(rest);
    for at in [started + 10 * S, started + window - 10 * S] {
        assert!(
            reserves(surveyed(&mut fixture, at).plan()).is_empty(),
            "{at}"
        );
    }
    let opened = surveyed(&mut fixture, started + window);
    assert_eq!(reserves(opened.plan()).len(), 4);
}

#[test]
fn the_roles_limit_binds_within_one_tick() {
    let mut scene = Scene::standby_needs(3);
    scene
        .listing
        .hosts
        .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
    scene.listing.host_roles_max = 3;
    scene
        .shards
        .push(records(4, 12, Some(OWNER), volume_record()));
    scene.listing.shards.push(shard_entry(4));
    let bounds = bounds_with(|config| config.enroll_inflight_max = 64);
    assert_eq!(reserves(&scene.plan_under(&bounds)), [(1, 12), (2, 12)]);
}

#[test]
fn one_free_attachment_slot_admits_one_new_attach_per_tick() {
    let mut scene = Scene::standby_needs(3);
    scene
        .listing
        .hosts
        .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
    let tight = report_of(host(12), Gauge::known(1, 2), Gauge::known(0, 2));
    scene.reports.insert(12, tight);
    let bounds = bounds_with(|config| config.enroll_inflight_max = 64);
    assert_eq!(reserves(&scene.plan_under(&bounds)), [(1, 12)]);
}

#[test]
fn an_unread_shard_keeps_its_slot_in_flight_and_counts_as_a_role_of_every_host() {
    let unread = |roles_max: u32| {
        let mut scene = Scene::standby_needs(2);
        scene
            .listing
            .hosts
            .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
        scene.listing.host_roles_max = roles_max;
        scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
        let mut observation = scene.observation();
        let unavailable = Source::Store(StoreError::Unavailable);
        observation.zone.as_mut().unwrap().shards[0].records = Err(unavailable);
        plan_with(&observation, &bounds_with(|_| {}))
    };
    let roomy = unread(10);
    assert_eq!(roomy.inflight, 1);
    let unobserved = ShardState::Unobserved(Source::Store(StoreError::Unavailable));
    assert_eq!(
        state_of(&roomy, 1),
        (unobserved, Some(Blocker::StoreUnavailable))
    );
    assert_eq!(reserves(&roomy), [(2, 12)]);
    let full = unread(2);
    assert!(reserves(&full).is_empty());
    assert_eq!(
        state_of(&full, 2),
        (ShardState::NoCandidate, Some(Blocker::PerHostCap))
    );
}

fn releases(plan: &Plan) -> Vec<u32> {
    let release = |step: &Step| match *step {
        Step::Release { shard, .. } => Some(shard.get()),
        _ => None,
    };
    plan.steps.iter().filter_map(release).collect()
}

fn only(number: u64) -> Scene {
    let mut scene = Scene::standby_needs(1);
    scene
        .listing
        .hosts
        .retain(|entry| [OWNER, number].contains(&entry.host.get()));
    scene
}

#[test]
fn census_entries_of_shards_outside_the_directory_count_against_host_limits() {
    let mut capped = only(12);
    let others: Vec<_> = (2..=7)
        .map(|n| (shard_record(n, OWNER, None), 12))
        .collect();
    capped.census = census_of(&others);
    let six = bounds_with(|config| config.standbys_per_host_max = 6);
    assert_eq!(
        state_of(&capped.plan_under(&six), 1),
        (ShardState::NoCandidate, Some(Blocker::PerHostCap))
    );
    let mut outside = Scene::standby_needs(1);
    outside.census = census_of(&[(outside.shards[0].record, 16)]);
    outside.shards[0].record.attempts = 2;
    outside.listing.shards.clear();
    assert_eq!(reserves(&outside.plan()), [(1, 16)]);
    // An entry of a shard outside the view counts as one role of the host it names.
    let roles = |entries: &[(ShardRecord, u64)]| {
        let mut scene = only(12);
        scene.listing.host_roles_max = 1;
        scene.census = census_of(entries);
        scene.plan()
    };
    assert_eq!(reserves(&roles(&[])), [(1, 12)]);
    let named = |host| roles(&[(shard_record(9, OWNER, None), host)]);
    assert_eq!(reserves(&named(16)), [(1, 12)]);
    assert_eq!(
        state_of(&named(12), 1),
        (ShardState::NoCandidate, Some(Blocker::PerHostCap))
    );
}

#[test]
fn the_volume_listing_decides_a_recorded_attach_phase() {
    let c = c_host();
    let mut recorded = lineage(&[(c, c_pair())]);
    recorded.pairs.retain(|pair| pair.host != c);
    let mut scene = Scene::new(vec![records(1, OWNER, None, recorded)]);
    scene.listing.hosts.push(placed(c.get(), 0, 0));
    scene.verdicts.insert(c.get(), HostEvidence::Live);
    scene.reports.insert(c.get(), plenty(c.get()));
    scene.census = census_of(&[(scene.shards[0].record, c.get())]);
    let phase = |scene: &Scene| {
        let plan = scene.plan();
        let attach = (plan.steps.iter()).any(|step| matches!(step, Step::Attach { .. }));
        (state_of(&plan, 1), attach)
    };
    let enrolling = |phase| ShardState::Enrolling {
        need: Need::Standby,
        phase,
        host: c,
    };
    assert_eq!(
        phase(&scene),
        ((enrolling(EnrollPhase::Recorded), None), true)
    );
    scene.volumes = vec![listed(volume(1), &[c.get()])];
    assert_eq!(
        phase(&scene),
        ((enrolling(EnrollPhase::Attached), None), false)
    );
    let unlisted = (
        (
            enrolling(EnrollPhase::Recorded),
            Some(Blocker::ControlPlaneUnavailable),
        ),
        false,
    );
    scene.volumes.clear();
    assert_eq!(phase(&scene), unlisted);
    let rows = [listed(volume(1), &[]), listed(volume(1), &[c.get()])];
    for order in [rows.clone(), [rows[1].clone(), rows[0].clone()]] {
        scene.volumes = order.into();
        assert_eq!(phase(&scene), unlisted);
    }
    let peers = [listed(volume(1), &[OWNER]), listed(volume(1), &[])];
    for order in [peers.clone(), [peers[1].clone(), peers[0].clone()]] {
        scene.volumes = order.into();
        assert_eq!(phase(&scene), unlisted);
    }
    let mut unreadable = listed(volume(1), &[OWNER]);
    unreadable.attachments.push(String::new());
    scene.volumes = vec![unreadable];
    assert_eq!(phase(&scene), unlisted);
    let mut unattached = listed(volume(1), &[]);
    unattached.condition.state = ListedVolumeState::InUse;
    scene.volumes = vec![unattached];
    assert_eq!(phase(&scene), unlisted);
    scene.volumes = vec![listed(volume(1), &[OWNER])];
    assert_eq!(
        phase(&scene),
        ((enrolling(EnrollPhase::Recorded), None), true)
    );
    // Another volume's row, listed first and attached to the host, leaves this volume's phase to its own row.
    scene.volumes = vec![listed(volume(2), &[c.get()]), listed(volume(1), &[OWNER])];
    assert_eq!(
        phase(&scene),
        ((enrolling(EnrollPhase::Recorded), None), true)
    );
}

/// If a recorded pair holds the derived key of the slot host's live attach, or that attach's number has no key,
/// [`Attach::of`] returns `Attach::Closed`. The slot then reads `Closed` with `AttachClosed`, gets no step and
/// keeps its in-flight unit, whether the listing shows the volume attached to the slot host or to no instance.
/// When the live attach has a key, every recorded pair holds a different key and the listing shows the volume
/// attached to no instance, the planner emits `Step::Attach`.
#[test]
fn a_slot_whose_live_attach_can_enroll_no_pair_reads_closed() {
    let c = c_host();
    let mut recorded = lineage(&[(c, c_pair())]);
    recorded.pairs.retain(|pair| pair.host != c);
    let mut held = recorded.clone();
    held.pairs[0].pair.key =
        crate::failover::records::attachment_key(recorded.live(c).unwrap()).unwrap();
    let mut keyless = recorded.clone();
    keyless.events.last_mut().unwrap().seq = u32::MAX - 1;
    keyless.next = u32::MAX;
    let plan_of = |active: &VolumeRecord, instances: &[u64]| {
        let mut scene = Scene::new(vec![records(1, OWNER, None, active.clone())]);
        scene.listing.hosts.push(placed(c.get(), 0, 0));
        scene.verdicts.insert(c.get(), HostEvidence::Live);
        scene.reports.insert(c.get(), plenty(c.get()));
        scene.census = census_of(&[(scene.shards[0].record, c.get())]);
        scene.volumes = vec![listed(volume(1), instances)];
        scene.plan()
    };
    let bounds = bounds_with(|_| {});
    let attaching = |step: &Step| matches!(step, Step::Attach { .. });
    assert_eq!(Attach::of(&recorded, c, bounds.bounds()), Attach::Live);
    assert!(plan_of(&recorded, &[]).steps.iter().any(attaching));
    let shut = (ShardState::Closed, Some(Blocker::AttachClosed));
    for (active, case) in [(&held, "held key"), (&keyless, "no key")] {
        assert_eq!(
            Attach::of(active, c, bounds.bounds()),
            Attach::Closed,
            "{case}"
        );
        for instances in [&[][..], &[c.get()]] {
            let plan = plan_of(active, instances);
            assert_eq!(state_of(&plan, 1), shut, "{case}, on {instances:?}");
            assert!(plan.steps.is_empty(), "{case}: {:?}", plan.steps);
            assert_eq!(
                plan.inflight, 1,
                "{case}: the slot keeps its in-flight unit"
            );
        }
    }
}

#[test]
fn only_the_owner_entry_for_the_active_volume_requests_a_flip() {
    let other = |flip| {
        owner_entry(1, |entry| {
            entry.volume = volume(9);
            entry.flip = flip;
        })
    };
    let active = |flip| owner_entry(1, |entry| entry.flip = flip);
    let retirement = (
        ShardState::RetirementRequested,
        Some(Blocker::RetirementRequested),
    );
    for entries in [
        vec![other(true), active(false)],
        vec![active(false), other(true)],
    ] {
        let mut scene = Scene::standby_needs(1);
        scene.shards[0].entries = entries;
        assert_eq!(reserves(&scene.plan()), [(1, 12)]);
    }
    for entries in [
        vec![other(false), active(true)],
        vec![active(true), other(false)],
    ] {
        for reach in [
            crate::failover::records::Reach::Shared,
            crate::failover::records::Reach::Instance,
            crate::failover::records::Reach::Attached,
        ] {
            let mut scene = Scene::standby_needs(1);
            scene.shards[0].record.reach = reach;
            scene.shards[0].entries = entries.clone();
            let plan = scene.plan();
            assert_eq!(state_of(&plan, 1), retirement, "{reach:?}");
            assert!(plan.steps.is_empty(), "{reach:?}: {:?}", plan.steps);
        }
    }
    // The owner's entry alone requests a flip: with another host's entry for the active volume at the record's
    // tenure, ahead of the owner's entry or after it, the enrollment stays planned.
    let peer = (host(12), active(true).1);
    for entries in [vec![peer, active(false)], vec![active(false), peer]] {
        let mut scene = Scene::standby_needs(1);
        scene.shards[0].entries = entries;
        assert_eq!(reserves(&scene.plan()), [(1, 12)]);
    }
}

#[test]
fn one_plan_adds_no_census_entry_past_the_cap() {
    let mut scene = Scene::standby_needs(3);
    scene.census = census_of(&[(shard_record(3, OWNER, None), 16)]);
    let plan = scene.plan_under(&bounds_with(|config| config.population_cap = 2));
    assert_eq!(reserves(&plan), [(1, 12)]);
    assert_eq!(
        state_of(&plan, 2),
        (ShardState::NoCandidate, Some(Blocker::CensusFull))
    );
    let mut full = Scene::standby_needs(1);
    full.census = census_of(&[(full.shards[0].record, 16)]);
    full.shards[0].record.attempts = 2;
    full.verdicts.insert(16, HostEvidence::Lost);
    let one = bounds_with(|config| config.population_cap = 1);
    assert_eq!(reserves(&full.plan_under(&one)), [(1, 12)]);
}

#[test]
fn the_zone_host_hold_counts_active_hosts_read_lost_or_unknown() {
    let held = |state: DirectoryState, verdict: HostEvidence| {
        let mut scene = hold_scene(0);
        for n in (OWNER + 1..OWNER + 15).rev().take(5) {
            let entry = scene.listing.hosts.iter_mut().find(|e| e.host.get() == n);
            entry.unwrap().state = state;
            scene.verdicts.insert(n, verdict);
        }
        let plan = scene.plan();
        assert_eq!(reserves(&plan).is_empty(), plan.holds.zone_host);
        plan.holds.zone_host
    };
    assert!(held(DirectoryState::Active, HostEvidence::Unknown));
    assert!(held(DirectoryState::Active, HostEvidence::Lost));
    assert!(!held(DirectoryState::Draining, HostEvidence::Unknown));
    assert!(!held(DirectoryState::Retired, HostEvidence::Lost));
}

#[test]
fn a_slot_without_its_shard_record_counts_in_flight_and_reads_unobserved() {
    let absent = |inflight_max: u32| {
        let mut scene = Scene::standby_needs(2);
        scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
        let mut observation = scene.observation();
        observation.zone.as_mut().unwrap().shards[0].records = Ok(None);
        plan_with(
            &observation,
            &bounds_with(|config| config.enroll_inflight_max = inflight_max),
        )
    };
    let plan = absent(4);
    assert_eq!(plan.inflight, 1);
    let unobserved = ShardState::Unobserved(Source::Store(StoreError::Absent));
    assert_eq!(
        state_of(&plan, 1),
        (unobserved, Some(Blocker::StoreUnavailable))
    );
    let reserved: Vec<u32> = reserves(&plan).iter().map(|(shard, _)| *shard).collect();
    assert_eq!(reserved, [2]);
    assert!(reserves(&absent(1)).is_empty());
    let mut tight = Scene::standby_needs(2);
    tight
        .listing
        .hosts
        .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
    tight.listing.host_roles_max = 2;
    tight.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    let mut observation = tight.observation();
    observation.zone.as_mut().unwrap().shards[0].records = Ok(None);
    let plan = plan_with(&observation, &bounds_with(|_| {}));
    assert_eq!(
        state_of(&plan, 2),
        (ShardState::NoCandidate, Some(Blocker::PerHostCap))
    );
    let mut fresh = Scene::standby_needs(2);
    let mut observation = fresh.observation();
    observation.zone.as_mut().unwrap().shards[0].records = Ok(None);
    let plan = plan_with(&observation, &bounds_with(|_| {}));
    assert_eq!(state_of(&plan, 1), (ShardState::Initial, None));
    assert_eq!(reserves(&plan), [(2, 12)]);
    fresh.shards[1].judgement.health = Some(Health::Lost);
    fresh.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    let mut observation = fresh.observation();
    observation.zone.as_mut().unwrap().shards[0].records = Ok(None);
    let plan = plan_with(&observation, &bounds_with(|_| {}));
    assert_eq!(
        state_of(&plan, 2),
        (ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed))
    );
    fresh.census = Census::empty(ZONE);
    let open = ShardState::Replacing {
        phase: crate::failover::loss::Phase::Open,
    };
    assert_eq!(state_of(&fresh.plan(), 2), (open, None));
}

/// SLOT-HOST: a census entry at the record's own target that names another host than the live named standby holds
/// an in-flight unit and resumes its host's enrollment, so the shard reads `Enrolling`; its `protected` flag follows
/// the named standby and stays true. When the named standby is lost, the entry holds the same unit and the flag
/// reads false.
#[test]
fn a_slot_beside_a_live_named_standby_resumes_its_hosts_enrollment() {
    let mut scene = Scene::new(vec![
        records(1, OWNER, Some(13), volume_record()),
        records(2, OWNER, None, volume_record()),
    ]);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    let recording = |host: u64| Step::RecordAttach {
        shard: shard(1),
        host: crate::failover::sim::host(host),
        target: Target::of(&scene.shards[0].record),
    };
    let plan = scene.plan_under(&one);
    assert_eq!(plan.inflight, 1);
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Reserved,
        host: host(12),
    };
    assert_eq!(state_of(&plan, 1), (enrolling, None));
    assert!(plan.shards[0].protected);
    assert_eq!(plan.steps, [recording(12)]);
    scene.verdicts.insert(13, HostEvidence::Lost);
    let plan = scene.plan_under(&one);
    assert_eq!(plan.inflight, 1);
    assert!(!plan.shards[0].protected);
    assert_eq!(plan.steps, [recording(12)]);
}

/// An ended attach leaves the shard unprotected even when the census lists the named standby and host evidence is
/// `Live`.
#[test]
fn a_named_standby_whose_attach_ended_is_replaced_by_another_candidate() {
    let named = |ended: bool, verdict: HostEvidence| {
        let active = lineage(&[(host(16), c_pair())]);
        let mut scene = Scene::new(vec![records(1, OWNER, Some(16), active)]);
        if ended {
            let active = &mut scene.shards[0].active;
            let (seq, _) = active.latest(host(16)).unwrap();
            let entry = active.events.iter_mut().find(|event| event.seq == seq);
            entry.unwrap().kind = EventKind::Ended;
        }
        scene.census = census_of(&[(scene.shards[0].record, 16)]);
        scene.verdicts.insert(16, verdict);
        scene.plan()
    };
    let plan = named(false, HostEvidence::Live);
    assert_eq!(state_of(&plan, 1), (ShardState::Protected, None));
    assert!(plan.shards[0].protected);
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    for verdict in [HostEvidence::Live, HostEvidence::Unknown] {
        let plan = named(true, verdict);
        assert!(!plan.shards[0].protected, "{verdict:?}");
        assert_eq!(reserves(&plan), [(1, 12)], "{verdict:?}");
        let enrolling = ShardState::Enrolling {
            need: Need::Standby,
            phase: EnrollPhase::Unreserved,
            host: host(12),
        };
        assert_eq!(state_of(&plan, 1), (enrolling, None), "{verdict:?}");
    }
}

/// A named standby that reads `Live` and whose entry of the active volume is gone or absent keeps its census slot,
/// and the plan records a new attach entry for it.
#[test]
fn a_named_standby_whose_entry_is_gone_or_absent_keeps_its_slot_and_records_a_new_attach() {
    for gone in [false, true] {
        let active = match gone {
            true => lineage(&[(host(16), c_pair())]),
            false => volume_record(),
        };
        let mut scene = Scene::new(vec![unattached(1, OWNER, Some(16), active)]);
        if gone {
            let active = &mut scene.shards[0].active;
            active.pairs.retain(|pair| pair.host != host(16));
            let (seq, _) = active.latest(host(16)).unwrap();
            let entry = active.events.iter_mut().find(|event| event.seq == seq);
            entry.unwrap().kind = EventKind::Gone;
            scene.volumes = vec![listed(volume(1), &[])];
        }
        assert!(scene.shards[0].active.live(host(16)).is_none());
        scene.census = census_of(&[(scene.shards[0].record, 16)]);
        let plan = scene.plan();
        let record = Step::RecordAttach {
            shard: shard(1),
            host: host(16),
            target: Target::of(&scene.shards[0].record),
        };
        assert_eq!(plan.steps, [record], "gone {gone}");
        assert!(!plan.shards[0].protected, "gone {gone}");
    }
}

#[test]
fn a_named_standby_the_listing_omits_takes_its_attach_step_only_under_a_known_health_and_no_operator_hold()
 {
    let mut scene = Scene::new(vec![records(1, OWNER, Some(16), volume_record())]);
    assert_eq!(state_of(&scene.plan(), 1), (ShardState::Protected, None));
    scene.volumes = vec![listed(volume(1), &[])];
    let requesting = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Recorded,
        host: host(16),
    };
    let attach = Step::Attach {
        shard: shard(1),
        host: host(16),
        target: Target::of(&scene.shards[0].record),
    };
    let plan = scene.plan();
    assert_eq!(plan.steps, [attach]);
    assert_eq!(state_of(&plan, 1), (requesting, None));
    assert!(!plan.shards[0].protected && plan.inflight == 0);
    scene.shards[0].judgement.health = None;
    let unknown = scene.plan();
    let waiting = (requesting, Some(Blocker::ControlPlaneUnavailable));
    assert!(unknown.steps.is_empty() && !unknown.shards[0].protected);
    assert_eq!(state_of(&unknown, 1), waiting);
    scene.shards[0].judgement.health = Some(Health::Available);
    scene.listing.zone_hold = true;
    let held = scene.plan();
    assert!(held.steps.is_empty() && held.holds.operator);
    assert_eq!(state_of(&held, 1), (requesting, None));
    scene.listing.zone_hold = false;
    scene.verdicts.insert(OWNER, HostEvidence::Lost);
    assert_eq!(scene.plan().steps, [attach], "under a lost owner");
    scene.verdicts.insert(16, HostEvidence::Unknown);
    let unjudged = scene.plan();
    let unknown = (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed));
    assert!(unjudged.steps.is_empty());
    assert_eq!(state_of(&unjudged, 1), unknown);
}

#[test]
fn an_entry_host_that_displaces_an_omitted_standby_leaves_it_its_attach_step_while_the_owner_is_not_live()
 {
    let bounds = bounds_with(|config| config.enroll_inflight_max = 1);
    let mut scene = Scene::new(vec![
        records(1, OWNER, Some(16), volume_record()),
        reattached(2, 17),
    ]);
    scene.volumes[0] = listed(volume(1), &[]);
    let slots = [
        (shard_record(1, OWNER, None), 12),
        (shard_record(2, OWNER, None), 17),
    ];
    scene.census = census_of(&slots);
    let kept = [(shard(2), host(17), Target::of(&scene.shards[1].record))];
    let attach = Step::Attach {
        shard: shard(1),
        host: host(16),
        target: Target::of(&scene.shards[0].record),
    };
    let displacing = scene.plan_holding(&bounds, &kept);
    assert!(!displacing.steps.contains(&attach), "{displacing:?}");
    let ShardState::Enrolling { host: slot, .. } = displacing.shards[0].state else {
        panic!("{:?}", displacing.shards[0]);
    };
    assert_eq!(slot, host(12), "under a live owner the entry host enrolls");
    let requesting = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Recorded,
        host: host(16),
    };
    let held = plan_withheld(&scene, &bounds, &[(1, 16)]);
    assert_eq!(
        (held.steps.contains(&attach), held.shards[0].state),
        (true, requesting),
        "under a hold whose transfer names the omitted standby its target, that standby takes its request: {held:?}"
    );
    let other = plan_withheld(&scene, &bounds, &[(1, 14)]);
    assert!(
        !other.steps.contains(&attach) && other.shards[0].state == displacing.shards[0].state,
        "a hold for another target leaves the entry host first: {other:?}"
    );
    for verdict in [HostEvidence::Lost, HostEvidence::Unknown] {
        scene.verdicts.insert(OWNER, verdict);
        let plan = scene.plan_holding(&bounds, &kept);
        assert!(plan.steps.contains(&attach), "{verdict:?}: {plan:?}");
        assert_eq!(plan.shards[0].state, requesting, "{verdict:?}");
        assert!(plan.inflight <= 1, "{verdict:?}");
    }
}

/// A named standby's current slot that records a new attach, or attaches the live unenrolled entry the record shows
/// again, holds an in-flight unit: at `enroll_inflight_max = 1` a second shard that needs a standby reserves nothing.
#[test]
fn a_named_standby_slot_that_enrolls_again_holds_an_inflight_unit() {
    let bounds = bounds_with(|config| config.enroll_inflight_max = 1);
    for attached in [false, true] {
        let named = match attached {
            true => reattached(1, 16),
            false => unattached(1, OWNER, Some(16), volume_record()),
        };
        let mut scene = Scene::new(vec![named, records(2, OWNER, None, volume_record())]);
        scene.census = census_of(&[(scene.shards[0].record, 16)]);
        let plan = scene.plan_under(&bounds);
        let target = Target::of(&scene.shards[0].record);
        let step = match attached {
            true => Step::Attach {
                shard: shard(1),
                host: host(16),
                target,
            },
            false => Step::RecordAttach {
                shard: shard(1),
                host: host(16),
                target,
            },
        };
        assert_eq!(plan.inflight, 1, "attached {attached}");
        assert_eq!(plan.steps, [step], "attached {attached}");
        assert!(reserves(&plan).is_empty(), "attached {attached}");
    }
}

/// A named standby's slot whose live unenrolled entry is in the stuck set, or in the overdue set of entries whose
/// first attach request is `attach_stuck_us` old, holds no in-flight unit: at `enroll_inflight_max = 1` the plan
/// keeps that standby's attach step and a second shard that needs a standby reserves. The overdue set reaches no
/// other rule: with its slot at an earlier target, the overdue standby is reserved again.
#[test]
fn a_stuck_or_overdue_named_standby_slot_leaves_its_inflight_unit_to_another_start() {
    let bounds = bounds_with(|config| config.enroll_inflight_max = 1);
    let mut scene = Scene::new(vec![
        reattached(1, 16),
        records(2, OWNER, None, volume_record()),
    ]);
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    let volume = &scene.shards[0].active;
    let entry = BTreeSet::from([(volume.volume, volume.live(host(16)).unwrap())]);
    let none = BTreeSet::new();
    let attach = Step::Attach {
        shard: shard(1),
        host: host(16),
        target: Target::of(&scene.shards[0].record),
    };
    type Entries = BTreeSet<(VolumeId, u32)>;
    let plan_with = |scene: &Scene, stuck: &Entries, overdue: &Entries| {
        let exposure = Exposure::default();
        let context = Context {
            bounds: &bounds,
            now_us: START,
            tick: 1,
            warming: false,
            starts: &BTreeMap::new(),
            exposure: &exposure,
            stuck,
            overdue,
            silent: &BTreeSet::new(),
            orphaned: &BTreeSet::new(),
            due: &BTreeSet::new(),
            slots: &Slots::default(),
            units: &counted(&scene.observation()),
            withheld: &BTreeMap::new(),
            unissued: &BTreeMap::new(),
            debts: &Debts::default(),
            moving: &Moves::NONE,
            unproven: &BTreeSet::new(),
            lapsed: &BTreeSet::new(),
            kept: &BTreeSet::new(),
            replacing: &BTreeSet::new(),
            stalled: &BTreeSet::new(),
            fenced: &BTreeSet::new(),
            taking: &BTreeSet::new(),
        };
        plan(&scene.observation(), &context)
    };
    let enrolling = plan_with(&scene, &none, &none);
    assert_eq!(enrolling.inflight, 1);
    assert_eq!(enrolling.steps, [attach]);
    for (stuck, overdue) in [(&entry, &none), (&none, &entry)] {
        let waited = plan_with(&scene, stuck, overdue);
        assert_eq!(waited.inflight, 0);
        assert!(waited.steps.contains(&attach), "{:?}", waited.steps);
        let reserved: Vec<u32> = reserves(&waited).iter().map(|&(at, _)| at).collect();
        assert_eq!(reserved, [2], "{:?}", waited.steps);
    }
    scene.shards[0].record.attempts = 2;
    scene.shards.truncate(1);
    let moved = plan_with(&scene, &none, &entry);
    assert_eq!(reserves(&moved), [(1, 16)], "{:?}", moved.steps);
}

/// A named standby's slot on an active volume that accepts no census reservation holds no in-flight unit: the plan
/// has no step for the shard, so at `enroll_inflight_max = 1` a second shard that needs a standby reserves.
#[test]
fn a_named_standby_slot_on_a_volume_no_reservation_accepts_holds_no_inflight_unit() {
    let bounds = bounds_with(|config| config.enroll_inflight_max = 1);
    let mut scene = Scene::new(vec![
        reattached(1, 16),
        records(2, OWNER, None, volume_record()),
    ]);
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    scene.shards[0].active.state = VolumeState::Retired;
    let plan = scene.plan_under(&bounds);
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::Closed, Some(Blocker::AttachClosed))
    );
    assert_eq!(closed_of(&plan, 1), None);
    assert_eq!(plan.inflight, 0);
    let reserved: Vec<u32> = reserves(&plan).iter().map(|&(at, _)| at).collect();
    assert_eq!(reserved, [2], "{:?}", plan.steps);
}

#[test]
fn a_start_the_window_refuses_leaves_attachment_headroom_to_a_known_start() {
    let tight = |known: VolumeId| {
        let mut scene = Scene::standby_needs(2);
        scene
            .listing
            .hosts
            .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
        let report = report_of(host(12), Gauge::known(1, 2), Gauge::known(0, 2));
        scene.reports.insert(12, report);
        let bounds = bounds_with(|config| config.enroll_inflight_max = 64);
        let mut starts: BTreeMap<_, _> = (100..115)
            .map(|n| ((shard(n), host(12), volume(n)), START))
            .collect();
        starts.insert((shard(2), host(12), known), START);
        plan_at(&scene.observation(), &bounds, START, &starts, false)
    };
    let plan = tight(volume(2));
    assert_eq!(reserves(&plan), [(2, 12)]);
    assert_eq!(plan.starts, [(shard(2), host(12), volume(2))]);
    assert!(reserves(&tight(volume(9))).is_empty());
}

#[test]
fn a_reservation_owes_the_attachment_a_later_reservation_of_the_host_needs() {
    let mut scene = Scene::new(vec![
        records(1, OWNER, None, lineage(&[(host(12), c_pair())])),
        records(2, OWNER, None, volume_record()),
    ]);
    scene
        .listing
        .hosts
        .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
    let report = report_of(host(12), Gauge::known(1, 2), Gauge::known(0, 2));
    scene.reports.insert(12, report.clone());
    let plan = scene.plan_under(&bounds_with(|config| config.enroll_inflight_max = 64));
    assert_eq!(reserves(&plan), [(1, 12)]);
    assert_eq!(
        state_of(&plan, 2),
        (ShardState::NoCandidate, Some(Blocker::Headroom))
    );
    let population = Population { cap: 64 };
    let first = (population.admit(
        &Census::empty(ZONE),
        &scene.shards[0].record,
        &report,
        Attach::Live,
        |_| None,
        |_| false,
    ))
    .unwrap()
    .unwrap();
    let second = population.admit(
        &first,
        &scene.shards[1].record,
        &report,
        Attach::Open,
        |_| None,
        |_| false,
    );
    assert_eq!(second, Err(crate::failover::standbys::Refusal::Headroom));
    // A host whose report lists shard 1 in the standby role on shard 1's active volume holds that attachment
    // already, so the free slot serves shard 2.
    let mut listed = report;
    let mut standby = super::observe::entry(volume(1).as_str(), 1, record().generation.get(), 1);
    standby.role = Some(crate::failover::report::RecordedRole::Standby);
    listed.entries.push(standby);
    scene.reports.insert(12, listed);
    let plan = scene.plan_under(&bounds_with(|config| config.enroll_inflight_max = 64));
    assert_eq!(reserves(&plan), [(1, 12), (2, 12)]);
}

/// The old-volume twin of [`a_reservation_owes_the_attachment_a_later_reservation_of_the_host_needs`]: a standby
/// entry for shard 1 on a volume other than its active one holds no attachment of that volume, so the reservation of
/// shard 1 still owes host 12's one free slot and shard 2 reads `Headroom`.
#[test]
fn a_standby_entry_on_an_old_volume_leaves_the_reservation_owing_the_attachment() {
    let mut scene = Scene::new(vec![
        records(1, OWNER, None, lineage(&[(host(12), c_pair())])),
        records(2, OWNER, None, volume_record()),
    ]);
    scene
        .listing
        .hosts
        .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
    let mut report = report_of(host(12), Gauge::known(1, 2), Gauge::known(0, 2));
    let mut standby = super::observe::entry("vol-0a", 1, record().generation.get(), 1);
    standby.role = Some(crate::failover::report::RecordedRole::Standby);
    assert_ne!(standby.volume, scene.shards[0].record.active);
    report.entries.push(standby);
    scene.reports.insert(12, report);
    let plan = scene.plan_under(&bounds_with(|config| config.enroll_inflight_max = 64));
    assert_eq!(reserves(&plan), [(1, 12)]);
    assert_eq!(
        state_of(&plan, 2),
        (ShardState::NoCandidate, Some(Blocker::Headroom))
    );
}

#[test]
fn a_retarget_on_the_same_host_adds_no_census_entry() {
    let mut scene = Scene::standby_needs(2);
    scene
        .listing
        .hosts
        .retain(|entry| [OWNER, 12].contains(&entry.host.get()));
    let slots: Vec<_> = scene.shards.iter().map(|r| (r.record, 12)).collect();
    scene.census = census_of(&slots);
    for records in &mut scene.shards {
        records.record.attempts = 2;
    }
    let bounds = bounds_with(|config| {
        config.enroll_inflight_max = 64;
        config.standbys_per_host_max = 2;
    });
    let plan = scene.plan_under(&bounds);
    assert_eq!(reserves(&plan), [(1, 12), (2, 12)]);
    assert!(releases(&plan).is_empty());
    scene.shards.push(records(3, OWNER, None, volume_record()));
    scene.listing.shards.push(shard_entry(3));
    scene.volumes.push(listed(volume(3), &[]));
    let capped = bounds_with(|config| {
        config.enroll_inflight_max = 64;
        config.population_cap = 3;
    });
    assert_eq!(
        reserves(&scene.plan_under(&capped)),
        [(1, 12), (2, 12), (3, 12)]
    );
}

#[test]
fn a_stale_slot_of_a_lost_host_is_released_by_shard() {
    let mut scene = Scene::standby_needs(2);
    let slots = [(scene.shards[0].record, 16), (scene.shards[1].record, 18)];
    scene.census = census_of(&slots);
    for records in &mut scene.shards {
        records.record.attempts = 2;
    }
    scene.verdicts.insert(16, HostEvidence::Lost);
    scene.verdicts.insert(18, HostEvidence::Lost);
    scene.listing.zone_hold = true;
    let bounds = bounds_with(|_| {});
    let plan = scene.plan();
    assert!(reserves(&plan).is_empty());
    assert_eq!(releases(&plan), [1, 2]);
    let mut reversed = scene.observation();
    reversed.zone.as_mut().unwrap().shards.reverse();
    assert_eq!(plan_with(&reversed, &bounds), plan);
    let warming = plan_at(&scene.observation(), &bounds, START, &BTreeMap::new(), true);
    assert!(warming.steps.is_empty());
    let mut retiring = scene;
    retiring.shards[0].entries = vec![owner_entry(1, |entry| {
        entry.tenure = Some((record().generation, ActivatedEpoch::new(4).unwrap()));
        entry.flip = true;
    })];
    assert_eq!(releases(&retiring.plan()), [2]);
    let mut attached = Scene::standby_needs(1);
    attached.shards[0].active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(16), c_pair())])
    };
    attached.census = census_of(&[(attached.shards[0].record, 16)]);
    attached.shards[0].record.attempts = 2;
    let plan = attached.plan();
    assert_eq!(reserves(&plan), [(1, 16)]);
    assert!(releases(&plan).is_empty());
}

#[test]
fn a_stale_slot_keeps_its_live_incumbent_and_waits_on_an_unknown_one() {
    let stale = |verdict| {
        let mut scene = Scene::standby_needs(1);
        scene.census = census_of(&[(scene.shards[0].record, 16)]);
        scene.shards[0].record.attempts = 2;
        scene.verdicts.insert(16, verdict);
        scene.plan()
    };
    assert_eq!(reserves(&stale(HostEvidence::Live)), [(1, 16)]);
    for verdict in [HostEvidence::Unknown, HostEvidence::Conflict] {
        let plan = stale(verdict);
        assert!(plan.steps.is_empty());
        assert_eq!(
            state_of(&plan, 1),
            (ShardState::NoCandidate, Some(Blocker::LossUnconfirmed))
        );
    }
    assert_eq!(reserves(&stale(HostEvidence::Lost)), [(1, 12)]);
    let mut colored = Scene::standby_needs(1);
    colored.census = census_of(&[(colored.shards[0].record, 13)]);
    colored.shards[0].record.attempts = 2;
    assert_eq!(reserves(&colored.plan()), [(1, 13)]);
    let mut current = Scene::standby_needs(1);
    current.census = census_of(&[(current.shards[0].record, 16)]);
    current.verdicts.insert(16, HostEvidence::Unknown);
    let plan = current.plan();
    assert!(plan.steps.is_empty());
    assert_eq!(plan.inflight, 1);
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::NoCandidate, Some(Blocker::LossUnconfirmed))
    );
}

/// In `OwnerUnknown` or `VolumeImpaired`, incumbent evidence of `Unknown` or `Conflict` keeps the stale slot
/// reserved for that host. `Lost` releases the slot and preserves the shard state.
#[test]
fn a_stale_slot_of_an_unconfirmed_incumbent_stays_whatever_state_the_shard_reads() {
    let stale = |incumbent: HostEvidence, change: fn(&mut Scene)| {
        let mut scene = Scene::standby_needs(1);
        scene.census = census_of(&[(scene.shards[0].record, 16)]);
        scene.shards[0].record.attempts = 2;
        scene.verdicts.insert(16, incumbent);
        change(&mut scene);
        scene.plan()
    };
    let owner_unknown: fn(&mut Scene) = |scene| {
        scene.verdicts.insert(OWNER, HostEvidence::Unknown);
    };
    let impaired: fn(&mut Scene) =
        |scene| scene.shards[0].judgement.health = Some(Health::Impaired);
    let states = [
        (
            owner_unknown,
            (ShardState::OwnerUnknown, Some(Blocker::OwnerNotReady)),
        ),
        (
            impaired,
            (ShardState::VolumeImpaired, Some(Blocker::VolumeImpaired)),
        ),
    ];
    for (change, state) in states {
        for verdict in [HostEvidence::Unknown, HostEvidence::Conflict] {
            let plan = stale(verdict, change);
            assert_eq!(state_of(&plan, 1), state);
            assert!(plan.steps.is_empty(), "{verdict:?}: {:?}", plan.steps);
        }
        let plan = stale(HostEvidence::Lost, change);
        assert_eq!(state_of(&plan, 1), state);
        assert_eq!(releases(&plan), [1]);
    }
}

/// A slot at a stale target stays out of the in-flight count, and the assessment names its live incumbent while the
/// in-flight limit withholds the reservation.
#[test]
fn a_stale_slot_holds_no_in_flight_unit_and_its_assessment_names_the_incumbent() {
    let mut scene = Scene::standby_needs(2);
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    scene.shards[0].record.attempts = 2;
    let plan = scene.plan();
    assert_eq!(plan.inflight, 0);
    assert_eq!(reserves(&plan), [(1, 16), (2, 12)]);
    scene.census = census_of(&[(scene.shards[1].record, 18)]);
    let earlier = ShardRecord {
        attempts: 1,
        ..scene.shards[0].record
    };
    let slots = [(earlier, 16), (scene.shards[1].record, 18)];
    scene.census = census_of(&slots);
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    let plan = scene.plan_under(&one);
    assert_eq!(plan.inflight, 1);
    assert!(reserves(&plan).is_empty());
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(16),
    };
    assert_eq!(state_of(&plan, 1), (enrolling, None));
}

#[test]
fn a_current_slot_of_a_lost_host_is_reserved_for_another_candidate() {
    let mut scene = Scene::standby_needs(1);
    scene.shards[0].active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(16), c_pair())])
    };
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    scene.verdicts.insert(16, HostEvidence::Lost);
    let unbound = scene.plan();
    assert_eq!(unbound.steps.len(), 1, "{:?}", unbound.steps);
    assert_eq!(reserves(&unbound), [(1, 12)]);
    bind(&mut scene.shards[0].active, 16);
    let plan = scene.plan();
    assert_eq!(plan.inflight, 0);
    assert_eq!(reserves(&plan), [(1, 12)]);
    let end = Step::End {
        shard: shard(1),
        host: host(16),
        fenced: false,
    };
    assert_eq!(plan.steps.len(), 2, "{:?}", plan.steps);
    assert_eq!(plan.steps[0], end);
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(12),
    };
    assert_eq!(state_of(&plan, 1), (enrolling, None));
}

/// A release follows the loss evidence and the recorded attach of the slot's host: a lost host's stale slot is
/// released though the volume record still shows its attach, and a live host's recorded attach keeps its stale slot
/// while its reservation is withheld.
#[test]
fn a_named_standby_that_attached_again_enrolls_at_its_slot_before_it_protects() {
    let scene = || Scene::new(vec![reattached(1, 13)]);
    let plain = scene().plan();
    assert!(!plain.shards[0].protected);
    assert_ne!(state_of(&plain, 1).0, ShardState::Protected);
    let mut slotted = scene();
    slotted.census = census_of(&[(slotted.shards[0].record, 13)]);
    let plan = slotted.plan();
    let found = plan
        .shards
        .iter()
        .find(|entry| entry.shard == shard(1))
        .unwrap();
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Recorded,
        host: host(13),
    };
    assert_eq!((found.state, found.protected), (enrolling, false));
    let attach = |step: &Step| matches!(*step, Step::Attach { host: at, .. } if at == host(13));
    assert!(plan.steps.iter().any(attach), "{:?}", plan.steps);
    assert!(reserves(&plan).is_empty());

    let mut owner_bumped = slotted;
    owner_bumped.shards[0].record.attempts += 1;
    let plan = owner_bumped.plan();
    let found = plan
        .shards
        .iter()
        .find(|entry| entry.shard == shard(1))
        .unwrap();
    let reserving = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(13),
    };
    assert_eq!((found.state, found.protected), (reserving, false));
    assert_eq!(reserves(&plan), [(1, 13)]);
}

/// A named standby whose attach the record shows again, live and unenrolled, cannot take over: when its owner reads
/// `Lost` the shard needs `Need::Fresh`, and the plan keeps the standby's slot and attaches it. Before the record step
/// the same loss leaves the slot's `RecordAttach` under `Need::Fresh`.
#[test]
fn a_lost_owner_during_reenrollment_needs_fresh_and_attaches_the_slot_host() {
    let mut recorded = Scene::new(vec![reattached(1, 13)]);
    recorded.census = census_of(&[(recorded.shards[0].record, 13)]);
    recorded.verdicts.insert(OWNER, HostEvidence::Lost);
    let target = Target::of(&recorded.shards[0].record);
    let plan = recorded.plan();
    let enrolling = |phase| ShardState::Enrolling {
        need: Need::Fresh,
        phase,
        host: host(13),
    };
    assert_eq!(state_of(&plan, 1), (enrolling(EnrollPhase::Recorded), None));
    let attach = Step::Attach {
        shard: shard(1),
        host: host(13),
        target,
    };
    assert_eq!(plan.steps, [attach]);
    let records = &recorded.shards[0];
    let lost = |at: Host| at == host(OWNER);
    assert_eq!(
        crate::failover::standbys::need_of(&records.record, &records.active, lost),
        Some(Need::Fresh)
    );
    let mut reserved = Scene::new(vec![unattached(1, OWNER, Some(13), volume_record())]);
    reserved.census = census_of(&[(reserved.shards[0].record, 13)]);
    reserved.verdicts.insert(OWNER, HostEvidence::Lost);
    let plan = reserved.plan();
    assert_eq!(state_of(&plan, 1), (enrolling(EnrollPhase::Reserved), None));
    let record = Step::RecordAttach {
        shard: shard(1),
        host: host(13),
        target,
    };
    assert_eq!(plan.steps, [record]);
}

/// A named standby whose live attach holds no enrolled pair and whose shard has no census slot stays the incumbent
/// `Population::admit` judges when the owner reads `Lost`: the shard needs `Need::Fresh`, the plan reserves that
/// standby, and when it cannot take the slot the plan reserves no other host, which the reconciler would refuse as
/// `Taken`.
#[test]
fn an_unenrolled_named_standby_with_no_slot_stays_the_incumbent() {
    let scene = || {
        let mut scene = Scene::new(vec![
            reattached(1, 13),
            records(2, 12, None, volume_record()),
        ]);
        scene.census = census_of(&[(scene.shards[1].record, 13)]);
        scene.verdicts.insert(OWNER, HostEvidence::Lost);
        scene
    };
    let open = bounds_with(|config| config.standbys_per_host_max = 2);
    let plan = scene().plan_under(&open);
    assert!(!plan.shards[0].protected);
    assert_eq!(reserves(&plan), [(1, 13)]);
    let fresh = ShardState::Enrolling {
        need: Need::Fresh,
        phase: EnrollPhase::Unreserved,
        host: host(13),
    };
    assert_eq!(state_of(&plan, 1), (fresh, None));
    let one = bounds_with(|config| config.standbys_per_host_max = 1);
    let plan = scene().plan_under(&one);
    assert!(
        reserves(&plan).iter().all(|&(at, _)| at != 1),
        "{:?}",
        plan.steps
    );
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::NoCandidate, Some(Blocker::PerHostCap))
    );
    let scene = scene();
    let records = &scene.shards[0];
    let ended = |at| crate::failover::standbys::standby_ended(&records.record, &records.active, at);
    let admitted = Population { cap: 64 }.admit(
        &scene.census,
        &records.record,
        &roomy(host(12)),
        Attach::Open,
        |_| None,
        ended,
    );
    assert_eq!(admitted, Err(crate::failover::standbys::Refusal::Taken));
}

/// A named standby whose live attach holds no enrolled pair stays the one host its shard's start reserves beside a
/// census entry whose host has failed, at the record's target or an earlier owner's, as it does with no entry.
/// While that standby reads `Unknown` or `Conflict` the shard reads `LossUnconfirmed` and the plan holds no step
/// but the end of the entry host's attach, under either need and for each way the entry's host fails: a `Lost`
/// verdict, its own entries closing its attach, a drain with no attach, and an attach the plan ends.
/// `Population::admit` would admit another host over the lost entry host, so the plan is what holds that
/// reservation back. A standby that reads `Live` reserves the entry. One that reads `Lost`, or whose attach has
/// ended, is no incumbent, and the plan reserves another host.
#[test]
fn an_unenrolled_named_standby_beside_a_failed_entry_host_stays_the_incumbent() {
    type Change<'a> = &'a dyn Fn(&mut Scene);
    let closed: Change = &|scene| {
        scene.verdicts.insert(12, HostEvidence::Live);
        let active = &mut scene.shards[0].active;
        active.push(EventKind::Attach, host(12), ERA).unwrap();
        active.push(EventKind::Detach, host(12), ERA).unwrap();
        assert!(own_entry_closed(active, host(12)));
    };
    let drained: Change = &|scene| {
        scene.verdicts.insert(12, HostEvidence::Live);
        drain(scene, 12);
    };
    let ending: Change = &|scene| {
        drained(scene);
        let active = &mut scene.shards[0].active;
        active.push(EventKind::Attach, host(12), ERA).unwrap();
        bind(active, 12);
        assert!(end_ready(active, host(12)).is_some());
    };
    let earlier: Change = &|scene| {
        let before = ShardRecord {
            owner: host(14),
            ..shard_record(1, OWNER, None)
        };
        scene.census = census_of(&[(before, 12)]);
    };
    let ended: Change = &|scene| {
        let active = &mut scene.shards[0].active;
        let seq = active.live(host(13)).unwrap();
        let event = active.events.iter_mut().find(|event| event.seq == seq);
        event.unwrap().kind = EventKind::Ended;
    };
    let plan_of = |owner, standby, change: Change| {
        let mut scene = displaced_from_a_lost_slot_host();
        scene.verdicts.insert(OWNER, owner);
        scene.verdicts.insert(13, standby);
        change(&mut scene);
        scene.plan()
    };
    let moves = |step: &Step| !matches!(step, Step::End { .. });
    let elsewhere = |plan: &Plan| matches!(reserves(plan)[..], [(1, to)] if to != 12 && to != 13);
    let unconfirmed = (ShardState::NoCandidate, Some(Blocker::LossUnconfirmed));
    let failures: [(&str, Change); 5] = [
        ("lost", &|_| {}),
        ("closed by its own entries", closed),
        ("drained", drained),
        ("ended by the plan", ending),
        ("lost, at an earlier owner's target", earlier),
    ];
    for owner in [HostEvidence::Live, HostEvidence::Lost] {
        for (failure, change) in failures {
            for standby in [HostEvidence::Unknown, HostEvidence::Conflict] {
                let plan = plan_of(owner, standby, change);
                let case = format!("owner {owner:?}, standby {standby:?}, entry host {failure}");
                assert_eq!(state_of(&plan, 1), unconfirmed, "{case}");
                assert!(!plan.steps.iter().any(moves), "{case}: {:?}", plan.steps);
            }
            let plan = plan_of(owner, HostEvidence::Live, change);
            assert_eq!(reserves(&plan), [(1, 13)], "owner {owner:?}, {failure}");
        }
        for standby in [HostEvidence::Unknown, HostEvidence::Conflict] {
            let plan = plan_of(owner, standby, ended);
            assert!(elsewhere(&plan), "{owner:?} {standby:?}: {:?}", plan.steps);
        }
        let plan = plan_of(owner, HostEvidence::Lost, &|_| {});
        assert!(elsewhere(&plan), "{owner:?}: {:?}", plan.steps);
    }
    let scene = displaced_from_a_lost_slot_host();
    let admitted = Population { cap: 64 }.admit(
        &scene.census,
        &scene.shards[0].record,
        &roomy(host(16)),
        Attach::Open,
        |_| None,
        |at| at == host(12),
    );
    let moved = admitted.unwrap().unwrap().slot(shard(1));
    assert_eq!(moved.map(|slot| slot.host), Some(host(16)));
}

/// A census entry that names the record's owner selects no host, so the named standby whose live attach holds no
/// enrolled pair is the shard's incumbent, the host `Population::admit` judges there. Under either need the plan
/// reserves that standby alone, also where it fails the owner placement filter, and holds no step while it reads
/// `Unknown` or `Conflict`; a reservation of another host would wait `Taken`.
#[test]
fn an_unenrolled_named_standby_beside_an_entry_of_the_owner_stays_the_incumbent() {
    let scene = |owner, standby| {
        let mut scene = Scene::new(vec![reattached(1, 13)]);
        let earlier = ShardRecord {
            owner: host(12),
            ..shard_record(1, OWNER, None)
        };
        scene.census = census_of(&[(earlier, OWNER)]);
        scene.verdicts.insert(OWNER, owner);
        scene.verdicts.insert(13, standby);
        scene
    };
    let live = scene(HostEvidence::Live, HostEvidence::Live);
    assert_eq!(live.census.slot(shard(1)).unwrap().host, host(OWNER));
    let unconfirmed = (ShardState::NoCandidate, Some(Blocker::LossUnconfirmed));
    for owner in [HostEvidence::Live, HostEvidence::Lost] {
        for standby in [HostEvidence::Unknown, HostEvidence::Conflict] {
            let plan = scene(owner, standby).plan();
            assert_eq!(state_of(&plan, 1), unconfirmed, "{owner:?} {standby:?}");
            assert!(plan.steps.is_empty(), "{owner:?}: {:?}", plan.steps);
        }
        // Host 13 shares the owner's color, so a free choice of candidate under a standby need passes it over.
        let plan = scene(owner, HostEvidence::Live).plan();
        assert_eq!(reserves(&plan), [(1, 13)], "{owner:?}");
    }
    let records = &live.shards[0];
    let admitted = Population { cap: 64 }.admit(
        &live.census,
        &records.record,
        &roomy(host(16)),
        Attach::Open,
        |_| None,
        |_| false,
    );
    assert_eq!(admitted, Err(crate::failover::standbys::Refusal::Taken));
}

/// A full volume ends no third attach for a shard whose incumbent is its unenrolled named standby with no census
/// slot: the plan reserves that standby alone, so while it lacks headroom an end would make room for a host the plan
/// never reserves.
#[test]
fn a_full_volume_ends_no_attach_for_a_host_the_slotless_named_standby_keeps_out() {
    let mut volume = lineage(&[(host(12), c_pair())]);
    bind(&mut volume, 12);
    let mut records = unattached(1, OWNER, Some(13), volume);
    let active = &mut records.active;
    active.push(EventKind::Attach, host(13), ERA).unwrap();
    assert!(VolumeRecord::decode(&active.encode()).is_ok());
    let mut scene = Scene::new(vec![records]);
    scene.verdicts.insert(OWNER, HostEvidence::Lost);
    let cramped = report_of(host(13), Gauge::known(0, 64), Gauge::known(2, 2));
    scene.reports.insert(13, cramped);
    let plan = scene.plan();
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::NoCandidate, Some(Blocker::Headroom))
    );
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
}

/// The same full volume behind a census entry that names the record's owner: the unenrolled named standby is still
/// the one host the plan reserves, so while it lacks headroom the plan ends no third attach and reserves no other
/// host, the enrolled host 12 included.
#[test]
fn a_full_volume_ends_no_attach_for_a_host_the_named_standby_behind_an_owner_entry_keeps_out() {
    let mut volume = lineage(&[(host(12), c_pair())]);
    bind(&mut volume, 12);
    let mut records = unattached(1, OWNER, Some(13), volume);
    let active = &mut records.active;
    active.push(EventKind::Attach, host(13), ERA).unwrap();
    assert!(VolumeRecord::decode(&active.encode()).is_ok());
    assert!(end_ready(active, host(12)).is_some());
    let mut scene = Scene::new(vec![records]);
    let earlier = ShardRecord {
        owner: host(14),
        ..shard_record(1, OWNER, None)
    };
    scene.census = census_of(&[(earlier, OWNER)]);
    scene.verdicts.insert(OWNER, HostEvidence::Lost);
    let cramped = report_of(host(13), Gauge::known(0, 64), Gauge::known(2, 2));
    scene.reports.insert(13, cramped);
    let plan = scene.plan();
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::NoCandidate, Some(Blocker::Headroom))
    );
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
}

#[test]
fn a_candidate_needing_a_new_entry_is_passed_over_when_listed_or_unlisted_volume() {
    let mut listed_first = Scene::standby_needs(1);
    listed_first.volumes = vec![listed(volume(1), &[12])];
    let chosen = reserves(&listed_first.plan());
    assert_eq!(chosen.len(), 1);
    assert_ne!(chosen[0].1, 12);
    let mut unlisted = Scene::standby_needs(1);
    unlisted.volumes.clear();
    let plan = unlisted.plan();
    assert!(reserves(&plan).is_empty());
    assert_eq!(
        state_of(&plan, 1),
        (
            ShardState::NoCandidate,
            Some(Blocker::ControlPlaneUnavailable)
        )
    );
    let mut reserved = Scene::standby_needs(1);
    reserved.census = census_of(&[(reserved.shards[0].record, 12)]);
    reserved.volumes.clear();
    let plan = reserved.plan();
    let recording = |step: &Step| matches!(step, Step::RecordAttach { .. });
    assert!(!plan.steps.iter().any(recording), "{:?}", plan.steps);
    assert_eq!(state_of(&plan, 1).1, Some(Blocker::ControlPlaneUnavailable));
}

#[test]
fn a_live_attached_candidate_below_the_era_floor_keeps_its_place() {
    let mut scene = Scene::standby_needs(1);
    scene.shards[0]
        .active
        .push(EventKind::Attach, host(12), ERA)
        .unwrap();
    scene.reports.get_mut(&12).unwrap().host.build.era = crate::failover::records::MIN_ERA - 1;
    assert_eq!(reserves(&scene.plan()), [(1, 12)]);
}

#[test]
fn a_stale_bare_slot_of_a_live_host_is_not_released() {
    let mut scene = Scene::standby_needs(1);
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    scene.shards[0].record.attempts = 2;
    scene.listing.zone_hold = true;
    let plan = scene.plan();
    assert!(reserves(&plan).is_empty());
    assert!(releases(&plan).is_empty(), "{:?}", plan.steps);
    scene.verdicts.insert(16, HostEvidence::Lost);
    assert_eq!(releases(&scene.plan()), [1]);
}

#[test]
fn a_release_weighs_the_incumbents_loss_before_its_recorded_attach() {
    let stale = |verdict: HostEvidence| {
        let mut scene = Scene::standby_needs(1);
        scene.shards[0].active = VolumeRecord {
            volume: volume(1),
            ..lineage(&[(host(16), c_pair())])
        };
        scene.census = census_of(&[(scene.shards[0].record, 16)]);
        scene.shards[0].record.attempts = 2;
        scene.verdicts.insert(16, verdict);
        scene
    };
    let mut lost = stale(HostEvidence::Lost);
    lost.listing.zone_hold = true;
    let plan = lost.plan();
    assert!(reserves(&plan).is_empty());
    assert_eq!(releases(&plan), [1]);
    let mut silent = stale(HostEvidence::Live);
    silent.reports.remove(&16);
    let plan = silent.plan();
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::NoCandidate, Some(Blocker::Headroom))
    );
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    // A shard that reads `NoCandidate` for a cause other than an unconfirmed loss releases its lost host's slot.
    let mut alone = stale(HostEvidence::Lost);
    alone
        .listing
        .hosts
        .retain(|entry| [OWNER, 16].contains(&entry.host.get()));
    let plan = alone.plan();
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::NoCandidate, Some(Blocker::NoEligibleHost))
    );
    assert_eq!(releases(&plan), [1]);
    // A takeover by the slot's host ended the slot's enrollment: host 16 owns the shard after the loss of host 11,
    // and its stale slot is released though it holds a live attach.
    let taken = lineage(&[(host(16), c_pair())]);
    let mut owned = Scene::new(vec![records(1, 16, None, taken)]);
    owned.census = census_of(&[(shard_record(1, OWNER, None), 16)]);
    owned.verdicts.insert(OWNER, HostEvidence::Lost);
    owned.listing.zone_hold = true;
    let plan = owned.plan();
    assert!(reserves(&plan).is_empty());
    assert_eq!(releases(&plan), [1]);
}

/// Shard 1's census slot at an earlier target of its record, naming host 16, which reads `incumbent`. Host 16 holds no
/// event of the active volume, or, with `ended`, an attach of it that a recorded detach ended.
fn stale_slot(incumbent: HostEvidence, ended: bool) -> Scene {
    let mut scene = Scene::standby_needs(1);
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    scene.shards[0].record.attempts = 2;
    scene.verdicts.insert(16, incumbent);
    if ended {
        let active = &mut scene.shards[0].active;
        active.push(EventKind::Attach, host(16), ERA).unwrap();
        active.push(EventKind::Detach, host(16), ERA).unwrap();
        assert!(active.latest(host(16)).is_some() && active.live(host(16)).is_none());
        assert!(VolumeRecord::decode(&active.encode()).is_ok());
    }
    scene
}

/// A hold or limit preserves the upper bound of one candidate per slot (`ONE-CANDIDATE-PER-SLOT` in
/// `zone_loop::plan`). While `withhold` is in force, the plan keeps the stale slot's live incumbent in place, and the
/// incumbent's attach reads open, so the hold or limit is what keeps it. During that hold or limit, the plan releases
/// a slot whose incumbent is lost or whose incumbent's latest event is a detach satisfying
/// `standbys::own_entry_closed`, or reserves that slot for another host.
fn assert_withheld_slot_stays(withhold: impl Fn(&mut Scene) -> Plan) {
    let mut held = stale_slot(HostEvidence::Live, false);
    let plan = withhold(&mut held);
    assert!(
        reserves(&plan).iter().all(|&(at, _)| at != 1),
        "{:?}",
        plan.steps
    );
    assert!(!releases(&plan).contains(&1), "{:?}", plan.steps);
    assert_ne!(state_of(&plan, 1).0, ShardState::Closed, "{:?}", plan.steps);
    assert_eq!(closed_of(&plan, 1), None);
    let mut lost = stale_slot(HostEvidence::Lost, false);
    let plan = withhold(&mut lost);
    let elsewhere = reserves(&plan).iter().any(|&(at, to)| at == 1 && to != 16);
    assert!(
        releases(&plan).contains(&1) || elsewhere,
        "lost: {:?}",
        plan.steps
    );
    let mut detached = stale_slot(HostEvidence::Live, true);
    let plan = withhold(&mut detached);
    let elsewhere = reserves(&plan).iter().any(|&(at, to)| at == 1 && to != 16);
    assert!(
        releases(&plan).contains(&1) || elsewhere,
        "detached: {:?}",
        plan.steps
    );
    assert_eq!(closed_of(&plan, 1), None, "detached: {:?}", plan.steps);
}

/// The release pass drops a stale slot if its host owns the shard, has verdict `Lost`, or meets the
/// `Closed::OwnEntry` condition for the active volume. The release pass honors `Closed::OwnEntry` even when
/// `zone_hold` is true. A live host with an empty attach history, and a host that reads unknown or in conflict, keep
/// the slot.
#[test]
fn a_stale_slot_moves_only_for_the_owner_a_lost_host_or_an_ended_attach() {
    let end = |scene: &mut Scene| {
        let active = &mut scene.shards[0].active;
        let seq = active.push(EventKind::Attach, host(16), ERA).unwrap();
        let event = active.events.iter_mut().find(|event| event.seq == seq);
        event.unwrap().kind = EventKind::Ended;
    };
    let owner = |scene: &mut Scene| scene.shards[0].record.owner = host(16);
    let lost = |scene: &mut Scene| {
        scene.verdicts.insert(16, HostEvidence::Lost);
    };
    let ended_held = |scene: &mut Scene| {
        end(scene);
        scene.listing.zone_hold = true;
    };
    let ended_gone_held = |scene: &mut Scene| {
        end(scene);
        let active = &mut scene.shards[0].active;
        let seq = active.push(EventKind::Attach, host(16), ERA).unwrap();
        let event = active.events.iter_mut().find(|event| event.seq == seq);
        event.unwrap().kind = EventKind::Gone;
        let bounds = bounds_with(|_| {});
        assert_eq!(
            Closed::of(active, host(16), bounds.bounds()),
            Some(Closed::OwnEntry)
        );
        scene.listing.zone_hold = true;
    };
    let unknown_ended = |scene: &mut Scene| {
        end(scene);
        scene.verdicts.insert(16, HostEvidence::Unknown);
    };
    let live = |_: &mut Scene| {};
    let unknown = |scene: &mut Scene| {
        scene.verdicts.insert(16, HostEvidence::Unknown);
    };
    let conflict = |scene: &mut Scene| {
        scene.verdicts.insert(16, HostEvidence::Conflict);
    };
    type Row<'a> = (&'a str, &'a dyn Fn(&mut Scene), bool);
    let rows: [Row<'_>; 8] = [
        ("owner", &owner, true),
        ("lost", &lost, true),
        ("ended under the operator hold", &ended_held, true),
        (
            "ended under a later gone entry, under the operator hold",
            &ended_gone_held,
            true,
        ),
        ("ended, unknown", &unknown_ended, true),
        ("live with no attach entry", &live, false),
        ("unknown", &unknown, false),
        ("conflict", &conflict, false),
    ];
    for (what, change, moves) in rows {
        let mut scene = stale_slot(HostEvidence::Live, false);
        change(&mut scene);
        let plan = scene.plan();
        let elsewhere = reserves(&plan).iter().any(|&(at, to)| at == 1 && to != 16);
        assert_eq!(
            releases(&plan).contains(&1) || elsewhere,
            moves,
            "{what}: {:?}",
            plan.steps
        );
        if !moves {
            assert!(!releases(&plan).contains(&1), "{what}: {:?}", plan.steps);
        }
    }
}

#[test]
fn the_operator_hold_keeps_a_stale_slot_of_a_live_incumbent() {
    assert_withheld_slot_stays(|scene| {
        scene.listing.zone_hold = true;
        let plan = scene.plan();
        assert!(plan.holds.operator);
        plan
    });
    let plan = stale_slot(HostEvidence::Live, false).plan();
    assert_eq!(reserves(&plan), [(1, 16)]);
    assert!(releases(&plan).is_empty());
}

#[test]
fn unknown_active_volume_health_keeps_a_stale_slot_of_a_live_incumbent() {
    assert_withheld_slot_stays(|scene| {
        scene.shards[0].judgement.health = None;
        scene.plan()
    });
    let mut paused = stale_slot(HostEvidence::Live, false);
    paused.shards[0].judgement.health = None;
    let waiting = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(16),
    };
    let unknown = Some(Blocker::ControlPlaneUnavailable);
    assert_eq!(state_of(&paused.plan(), 1), (waiting, unknown));
    paused.shards[0].judgement.health = Some(Health::Available);
    let plan = paused.plan();
    assert_eq!(reserves(&plan), [(1, 16)]);
    assert!(releases(&plan).is_empty());
}

#[test]
fn the_zone_host_hold_keeps_a_stale_slot_of_a_live_incumbent() {
    assert_withheld_slot_stays(|scene| {
        for n in [12, 13, 14, 15, 17] {
            scene.verdicts.insert(n, HostEvidence::Unknown);
        }
        let plan = scene.plan();
        assert!(plan.holds.zone_host && !plan.holds.operator);
        plan
    });
    let plan = stale_slot(HostEvidence::Live, false).plan();
    assert!(!plan.holds.zone_host);
    assert_eq!(reserves(&plan), [(1, 16)]);
}

/// Whether `scene`'s stale slot incumbent, host 16, reads live and holds no event of the active volume, so its attach
/// reads open.
fn live_open(scene: &Scene) -> bool {
    scene.verdicts[&16] == HostEvidence::Live && scene.shards[0].active.latest(host(16)).is_none()
}

/// The limits that withhold a reservation: the in-flight limit, the attach start window, the host roles limit
/// (`PerHostCap`) and the incumbent's headroom (`Headroom`). A live incumbent whose latest event is a detach yields
/// its slot (ATTACH-EVIDENCE), because `Closed::of` closes a host's attach after its detach.
#[test]
fn a_limit_keeps_a_stale_slot_of_a_live_incumbent() {
    assert_withheld_slot_stays(|scene| {
        scene.shards.push(records(2, OWNER, None, volume_record()));
        scene.listing.shards.push(shard_entry(2));
        scene.volumes.push(listed(volume(2), &[]));
        let slots = [
            (
                ShardRecord {
                    attempts: 1,
                    ..scene.shards[0].record
                },
                16,
            ),
            (scene.shards[1].record, 18),
        ];
        scene.census = census_of(&slots);
        let plan = scene.plan_under(&bounds_with(|config| config.enroll_inflight_max = 1));
        assert_eq!(plan.inflight, 1);
        if live_open(scene) {
            assert_eq!(plan.withholds.get(&shard(1)), Some(&true));
            let wide = scene.plan_under(&bounds_with(|config| config.enroll_inflight_max = 2));
            assert!(reserves(&wide).contains(&(1, 16)), "{:?}", wide.steps);
            assert_eq!(wide.withholds.get(&shard(1)), Some(&false));
        }
        plan
    });
    assert_withheld_slot_stays(|scene| {
        let bounds = bounds_with(|config| config.attach_starts_per_window = 1);
        let earlier = (shard(9), host(12), volume(9));
        let starts = BTreeMap::from([(earlier, START)]);
        if live_open(scene) {
            let quiet = plan_at(
                &scene.observation(),
                &bounds,
                START + S,
                &BTreeMap::new(),
                false,
            );
            assert_eq!(reserves(&quiet), [(1, 16)]);
        }
        plan_at(&scene.observation(), &bounds, START + S, &starts, false)
    });
    assert_withheld_slot_stays(|scene| {
        scene.shards.push(records(2, 16, None, volume_record()));
        scene.listing.shards.push(shard_entry(2));
        scene.volumes.push(listed(volume(2), &[]));
        scene.listing.host_roles_max = 1;
        let plan = scene.plan();
        let detached = scene.shards[0].active.latest(host(16)).is_some();
        if scene.verdicts[&16] == HostEvidence::Live && !detached {
            assert_eq!(
                state_of(&plan, 1),
                (ShardState::NoCandidate, Some(Blocker::PerHostCap))
            );
        }
        plan
    });
    assert_withheld_slot_stays(|scene| {
        scene.reports.remove(&16);
        let plan = scene.plan();
        let detached = scene.shards[0].active.latest(host(16)).is_some();
        if scene.verdicts[&16] == HostEvidence::Live && !detached {
            assert_eq!(
                state_of(&plan, 1),
                (ShardState::NoCandidate, Some(Blocker::Headroom))
            );
        }
        plan
    });
}

/// UNKNOWN-BLOCKS: a host outside the zone's view reads unknown in every role, so the plan waits on it.
#[test]
fn a_role_host_outside_the_zone_view_reads_unknown_and_blocks() {
    let standby = Scene::new(vec![records(1, OWNER, Some(99), volume_record())]);
    let plan = standby.plan();
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed))
    );
    assert!(plan.steps.is_empty());
    let owner = Scene::new(vec![records(1, 99, None, volume_record())]);
    let plan = owner.plan();
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::OwnerUnknown, Some(Blocker::OwnerNotReady))
    );
    assert!(plan.steps.is_empty());
    let mut incumbent = Scene::standby_needs(1);
    incumbent.census = census_of(&[(incumbent.shards[0].record, 99)]);
    let plan = incumbent.plan();
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::NoCandidate, Some(Blocker::LossUnconfirmed))
    );
    assert!(plan.steps.is_empty());
    assert_eq!(plan.inflight, 1);
}

/// A shard without a slot reads `CensusFull` at a full census from its assessment, before the in-flight limit ends
/// the plan's admissions.
#[test]
fn a_full_census_is_named_while_the_in_flight_limit_admits_nothing() {
    let mut scene = Scene::standby_needs(2);
    scene.census = census_of(&[(scene.shards[1].record, 12)]);
    let bounds = bounds_with(|config| {
        config.population_cap = 1;
        config.enroll_inflight_max = 1;
    });
    let plan = scene.plan_under(&bounds);
    assert_eq!(plan.inflight, 1);
    assert!(reserves(&plan).is_empty());
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::NoCandidate, Some(Blocker::CensusFull))
    );
}

/// A fresh-host need follows the loss of the owner, so the placement filter is off and a host of the lost owner's
/// partition and color is its candidate.
#[test]
fn a_fresh_need_takes_a_host_of_the_lost_owners_partition_and_color() {
    let mut scene = Scene::new(vec![unattached(1, 13, Some(15), volume_record())]);
    scene
        .listing
        .hosts
        .retain(|entry| [13, 15, 19].contains(&entry.host.get()));
    scene.verdicts.insert(13, HostEvidence::Lost);
    scene.verdicts.insert(15, HostEvidence::Lost);
    let placement = |scene: &Scene, number: u64| {
        let entry = scene.listing.hosts.iter().find(|e| e.host == host(number));
        entry.unwrap().placement
    };
    assert_eq!(placement(&scene, 13), placement(&scene, 19));
    let plan = scene.plan();
    assert_eq!(reserves(&plan), [(1, 19)]);
    let enrolling = ShardState::Enrolling {
        need: Need::Fresh,
        phase: EnrollPhase::Unreserved,
        host: host(19),
    };
    assert_eq!(state_of(&plan, 1), (enrolling, None));
}

/// Among steps in flight a fresh-host need comes first, then shard number.
#[test]
fn in_flight_steps_order_by_need_then_shard() {
    let mut scene = Scene::new(vec![
        records(1, OWNER, None, volume_record()),
        unattached(2, 13, Some(15), volume_record()),
        records(3, OWNER, None, volume_record()),
    ]);
    scene.verdicts.insert(13, HostEvidence::Lost);
    scene.verdicts.insert(15, HostEvidence::Lost);
    let slots = [
        (scene.shards[0].record, 12),
        (shard_record(2, 13, None), 14),
        (scene.shards[2].record, 16),
    ];
    scene.census = census_of(&slots);
    let plan = scene.plan();
    let recorded: Vec<(u32, u64)> = (plan.steps.iter())
        .map(|step| match *step {
            Step::RecordAttach { shard, host, .. } => (shard.get(), host.get()),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(recorded, [(2, 14), (1, 12), (3, 16)]);
}

#[test]
fn reservations_that_bring_a_step_stand_behind_the_fresh_needs_steps_and_ahead_of_the_standby_needs()
 {
    let mut scene = Scene::new(vec![
        records(1, OWNER, None, volume_record()),
        unattached(2, 13, Some(15), volume_record()),
        records(3, OWNER, None, volume_record()),
    ]);
    scene.verdicts.insert(13, HostEvidence::Lost);
    scene.verdicts.insert(15, HostEvidence::Lost);
    let slots = [
        (scene.shards[0].record, 12),
        (shard_record(2, 13, None), 14),
        (scene.shards[2].record, 16),
    ];
    scene.census = census_of(&slots);
    scene.shards[0].record.attempts = 2;
    scene.shards[2].record.attempts = 2;
    let plan = scene.plan();
    let steps: Vec<(&str, u32, u64, u32)> = (plan.steps.iter())
        .map(|step| match *step {
            Step::Reserve {
                shard,
                host,
                target,
            } => ("reserve", shard.get(), host.get(), target.attempts),
            Step::RecordAttach {
                shard,
                host,
                target,
            } => ("record", shard.get(), host.get(), target.attempts),
            other => panic!("{other:?}"),
        })
        .collect();
    let expected = [
        ("record", 2, 14, 1),
        ("reserve", 1, 12, 2),
        ("reserve", 3, 16, 2),
        ("record", 1, 12, 2),
        ("record", 3, 16, 2),
    ];
    assert_eq!(steps, expected);
    let kinds = |writes: u32| {
        let bounds = bounds_with(|config| config.writes_per_tick = writes);
        let plan = scene.plan_under(&bounds);
        let kind = |step: &Step| match *step {
            Step::Reserve { shard, .. } => ("reserve", shard.get()),
            Step::RecordAttach { shard, .. } => ("record", shard.get()),
            other => panic!("{other:?}"),
        };
        plan.steps.iter().map(kind).collect::<Vec<_>>()
    };
    let first = [("record", 2), ("reserve", 1), ("record", 1)];
    assert_eq!(
        kinds(3),
        first,
        "shard 3's reservation gives the third write to shard 1's step"
    );
    let one = [("record", 2), ("reserve", 1), ("record", 1), ("reserve", 3)];
    assert_eq!(kinds(4), one, "a fourth write covers shard 1's step");
    let both = expected.map(|(kind, shard, ..)| (kind, shard));
    assert_eq!(kinds(5), both, "a fifth write covers shard 3's step");
}

#[test]
fn a_replacement_behind_two_reservations_keeps_its_write_where_one_of_them_brings_a_step() {
    let mut scene = Scene::new(
        (1..=3)
            .map(|n| records(n, OWNER, None, volume_record()))
            .collect(),
    );
    scene.shards[2].judgement.health = Some(Health::Lost);
    let slots = [(scene.shards[0].record, 12), (scene.shards[1].record, 16)];
    scene.census = census_of(&slots);
    for held in &mut scene.shards[..2] {
        held.record.attempts = 2;
    }
    let bounds = bounds_with(|config| config.writes_per_tick = 3);
    let steps = scene.plan_under(&bounds).steps;
    let kinds = steps.iter().map(|step| match *step {
        Step::Reserve { shard, .. } => ("reserve", shard.get()),
        Step::RecordAttach { shard, .. } => ("record", shard.get()),
        Step::Replace { shard, .. } => ("replace", shard.get()),
        other => panic!("{other:?}"),
    });
    let kinds: Vec<_> = kinds.collect();
    assert_eq!(kinds, [("reserve", 1), ("record", 1), ("replace", 3)]);
}

/// The zone host hold needs more lost or unknown hosts than the largest partition holds, counted over the hosts
/// the directory has not retired.
#[test]
fn the_zone_host_hold_needs_more_bad_hosts_than_the_largest_partition_holds() {
    let scene = |unknown: usize, state: DirectoryState| {
        let mut scene = hold_scene(unknown);
        for n in [12, 13, 14, 15, 17] {
            let entry = scene.listing.hosts.iter_mut().find(|e| e.host.get() == n);
            entry.unwrap().state = state;
            if state == DirectoryState::Retired {
                scene.verdicts.insert(n, HostEvidence::Lost);
            }
        }
        let observation = scene.observation();
        let directory = &observation.zone.as_ref().unwrap().directory;
        assert_eq!(directory.largest_partition(), 3);
        let unknown = (scene.verdicts.values())
            .filter(|verdict| **verdict == HostEvidence::Unknown)
            .count();
        (scene.plan().holds.zone_host, unknown)
    };
    // Three unknown hosts of eleven active ones exceed a quarter and equal the largest partition: the hold stays off.
    assert_eq!(scene(3, DirectoryState::Draining), (false, 3));
    // Five retired hosts read lost and stay out of the count.
    assert_eq!(scene(3, DirectoryState::Retired), (false, 3));
    assert_eq!(scene(4, DirectoryState::Draining), (true, 4));
}

/// With hosts 12, 13, 14, 15 and 17 draining, eleven hosts active and a largest partition of three: three active
/// unknown hosts and one draining unknown host set the hold, because the partition test counts the draining host;
/// five draining unknown hosts with every active host live leave it off, because the fraction counts active hosts.
#[test]
fn the_zone_host_hold_counts_draining_hosts_in_its_partition_test_and_active_hosts_in_its_fraction()
{
    let held = |draining_bad: &[u64], active_bad: usize| {
        let mut scene = hold_scene(active_bad);
        for n in [12, 13, 14, 15, 17] {
            let entry = scene.listing.hosts.iter_mut().find(|e| e.host.get() == n);
            entry.unwrap().state = DirectoryState::Draining;
        }
        for &n in draining_bad {
            scene.verdicts.insert(n, HostEvidence::Unknown);
        }
        let observation = scene.observation();
        let zone = observation.zone.as_ref().unwrap();
        assert_eq!(zone.directory.largest_partition(), 3);
        let active = (zone.hosts.iter())
            .filter(|view| view.entry.state == DirectoryState::Active)
            .count();
        assert_eq!(active, 11);
        let counts = VerdictCounts::of(&zone.hosts);
        (scene.plan().holds.zone_host, counts.unknown)
    };
    assert_eq!(held(&[], 3), (false, 3));
    assert_eq!(held(&[12], 3), (true, 4));
    assert_eq!(held(&[12, 13, 14, 15, 17], 0), (false, 5));
}

#[test]
fn a_slot_or_volume_that_admits_no_reservation_reads_closed() {
    let full = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
    let mut closed = Scene::new(vec![records(1, OWNER, None, full)]);
    closed.census = census_of(&[(closed.shards[0].record, 12)]);
    bind(&mut closed.shards[0].active, c_host().get());
    bind(&mut closed.shards[0].active, 222);
    let plan = closed.plan();
    let shut = (ShardState::Closed, Some(Blocker::AttachClosed));
    assert_eq!(state_of(&plan, 1), shut);
    assert_eq!(closed_of(&plan, 1), Some(Closed::LiveCap));
    let end = Step::End {
        shard: shard(1),
        host: c_host(),
        fenced: false,
    };
    assert_eq!(plan.steps, [end]);
    assert_eq!(plan.inflight, 1);
    let mut open = Scene::standby_needs(1);
    open.census = census_of(&[(open.shards[0].record, 12)]);
    let recording = |step: &Step| matches!(step, Step::RecordAttach { .. });
    assert!(open.plan().steps.iter().any(recording));
    let mut retired = Scene::standby_needs(1);
    retired.shards[0].active.state = VolumeState::Retired;
    let plan = retired.plan();
    assert_eq!(state_of(&plan, 1), shut);
    assert_eq!(
        closed_of(&plan, 1),
        None,
        "a volume no census reservation accepts names no bound"
    );
    assert!(plan.steps.is_empty());
    // The slot host 16 is not the lowest candidate: 12 stays open, and the same volume reserves 12 with no slot and
    // with a slot whose host's latest detach closes its attach (ATTACH-EVIDENCE).
    let mut detached = Scene::standby_needs(1);
    let volume = &mut detached.shards[0].active;
    volume.push(EventKind::Attach, host(16), ERA).unwrap();
    volume.push(EventKind::Detach, host(16), ERA).unwrap();
    let unslotted = detached.plan();
    assert_eq!(closed_of(&unslotted, 1), None);
    assert_eq!(reserves(&unslotted), [(1, 12)]);
    detached.census = census_of(&[(detached.shards[0].record, 16)]);
    let plan = detached.plan();
    assert_eq!(closed_of(&plan, 1), None);
    assert_eq!(reserves(&plan), [(1, 12)]);
}

/// With no census slot and every candidate closed, the plan names the bound of the lowest-numbered candidate that
/// reached the attach check. The owner and two hosts outside the directory hold three live attaches, so each of
/// the candidates 12, 16 and 18 reads `LiveCap` unless its own latest detach reads `OwnEntry` first: a detach of 12
/// gives `OwnEntry` and a detach of 16 gives 12's `LiveCap`.
#[test]
fn a_closed_shard_names_the_lowest_candidate_s_bound() {
    let cause = |detached: u64| {
        let mut scene = Scene::standby_needs(1);
        let volume = &mut scene.shards[0].active;
        for outside in [50, 51] {
            volume.push(EventKind::Attach, host(outside), ERA).unwrap();
        }
        volume.push(EventKind::Attach, host(detached), ERA).unwrap();
        volume.push(EventKind::Detach, host(detached), ERA).unwrap();
        assert_eq!(volume.live_hosts().count(), 3);
        let plan = scene.plan();
        assert_eq!(
            state_of(&plan, 1),
            (ShardState::Closed, Some(Blocker::AttachClosed))
        );
        closed_of(&plan, 1)
    };
    assert_eq!(cause(12), Some(Closed::OwnEntry));
    assert_eq!(cause(16), Some(Closed::LiveCap));
}

/// Admission's second choice names the bound of the candidates its tally leaves. Shard 2's volume holds live attaches
/// of the owner, host 12 and a host outside the directory, and host 16's latest event is a detach, so 12 reads
/// `Live`, 16 `OwnEntry` and 18 `LiveCap`. Under one standby per host, shard 1's reservation of 12 removes 12 from
/// shard 2's second choice, which reads closed under 16's `OwnEntry`; under two per host both shards reserve 12.
#[test]
fn admission_names_the_bound_of_the_candidates_its_tally_leaves() {
    let mut scene = Scene::standby_needs(2);
    let volume = &mut scene.shards[1].active;
    for live in [12, 50] {
        volume.push(EventKind::Attach, host(live), ERA).unwrap();
    }
    volume.push(EventKind::Attach, host(16), ERA).unwrap();
    volume.push(EventKind::Detach, host(16), ERA).unwrap();
    let plan = |per_host: u32| {
        scene.plan_under(&bounds_with(|config| {
            config.enroll_inflight_max = 64;
            config.standbys_per_host_max = per_host;
        }))
    };
    let one = plan(1);
    assert_eq!(reserves(&one), [(1, 12)]);
    assert_eq!(
        state_of(&one, 2),
        (ShardState::Closed, Some(Blocker::AttachClosed))
    );
    assert_eq!(closed_of(&one, 2), Some(Closed::OwnEntry));
    let two = plan(2);
    assert_eq!(reserves(&two), [(1, 12), (2, 12)]);
    assert_eq!(closed_of(&two, 2), None);
}

/// At a full pair set a live unenrolled attach cannot enroll (`Enrollment::Full`), so it reads closed under `PairCap`
/// though its key is free: the plan reserves no candidate for it, and its current slot reads `Closed`.
#[test]
fn a_live_unenrolled_attach_at_a_full_pair_set_reads_closed() {
    let scene = || {
        let mut scene = Scene::standby_needs(1);
        let volume = &mut scene.shards[0].active;
        for outside in 50.. {
            if volume.pairs.len() >= 3 {
                break;
            }
            pinned_ended(volume, outside);
            let pinned = volume.pairs.last_mut().unwrap();
            pinned.pair = crate::failover::evidence::Pair {
                exhid: crate::failover::evidence_tests::exhid(outside as u8),
                key: attachment_key(pinned.attach).unwrap(),
            };
        }
        volume.push(EventKind::Attach, host(12), ERA).unwrap();
        assert!(volume.enrolled(host(12)).is_none());
        assert!(VolumeRecord::decode(&volume.encode()).is_ok());
        scene
    };
    let capped = bounds_with(|config| config.owner.registrant_max = 3);
    let wide = bounds_with(|config| config.owner.registrant_max = 4);
    let shut = (ShardState::Closed, Some(Blocker::AttachClosed));
    assert_eq!(reserves(&scene().plan_under(&wide)), [(1, 12)]);
    let plan = scene().plan_under(&capped);
    assert!(reserves(&plan).is_empty(), "{:?}", plan.steps);
    assert_eq!(state_of(&plan, 1), shut);
    assert_eq!(closed_of(&plan, 1), Some(Closed::PairCap));
    let volume = &scene().shards[0].active;
    assert_eq!(
        Closed::of(volume, host(12), capped.bounds()),
        Some(Closed::PairCap)
    );
    assert_eq!(
        Attach::of(volume, host(12), capped.bounds()),
        Attach::Closed
    );
    assert_eq!(Attach::of(volume, host(12), wide.bounds()), Attach::Live);
    let mut slotted = scene();
    slotted.census = census_of(&[(slotted.shards[0].record, 12)]);
    slotted.volumes = vec![listed(volume.volume, &[12])];
    let plan = slotted.plan_under(&capped);
    assert_eq!(state_of(&plan, 1), shut);
    assert_eq!(closed_of(&plan, 1), Some(Closed::PairCap));
}

/// A live candidate whose entry of the active volume is a retained `Ended` entry stays a candidate until reclamation
/// marks the entry gone: when every other host fails placement, it is the one candidate that reaches the attach
/// check, and the shard reads `Closed` under its `OwnEntry` bound, the bound that stops it.
#[test]
fn an_ended_candidate_that_alone_reaches_the_attach_check_names_its_own_entry() {
    let mut scene = Scene::standby_needs(1);
    let volume = &mut scene.shards[0].active;
    let seq = volume.push(EventKind::Attach, host(12), ERA).unwrap();
    let entry = volume.events.iter_mut().find(|event| event.seq == seq);
    entry.unwrap().kind = EventKind::Ended;
    scene
        .listing
        .hosts
        .retain(|entry| [OWNER, 12, 13, 14].contains(&entry.host.get()));
    let plan = scene.plan();
    assert!(reserves(&plan).is_empty(), "{:?}", plan.steps);
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::Closed, Some(Blocker::AttachClosed))
    );
    assert_eq!(closed_of(&plan, 1), Some(Closed::OwnEntry));
    scene.listing.hosts.retain(|entry| entry.host.get() != 12);
    assert_eq!(
        state_of(&scene.plan(), 1),
        (ShardState::NoCandidate, Some(Blocker::Placement))
    );
}

/// The bound the plan names for shard `number` in the closed state.
fn closed_of(plan: &Plan, number: u32) -> Option<Closed> {
    let found = plan
        .shards
        .iter()
        .find(|entry| entry.shard == shard(number));
    found.unwrap().closed
}

/// `volume` with an ended entry of host `h` bound to its instance and holding its recorded pair, as an end leaves it
/// before the owner drops the pair.
fn pinned_ended(volume: &mut VolumeRecord, h: u64) {
    let seq = volume.push(EventKind::Attach, host(h), ERA).unwrap();
    volume.pairs.push(RecordedPair {
        host: host(h),
        pair: c_pair(),
        attach: seq,
        limits: None,
    });
    let entry = volume
        .events
        .iter_mut()
        .find(|event| event.seq == seq)
        .unwrap();
    entry.kind = EventKind::Ended;
    entry.instance = Some(instance(h));
}

#[test]
fn a_full_volume_ends_a_third_attach_only_when_its_end_admits_the_candidate() {
    let full = || {
        let mut volume = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
        bind(&mut volume, c_host().get());
        bind(&mut volume, 222);
        Scene::new(vec![records(1, OWNER, None, volume)])
    };
    let end = Step::End {
        shard: shard(1),
        host: c_host(),
        fenced: false,
    };
    let shut = (ShardState::Closed, Some(Blocker::AttachClosed));
    let open = full().plan();
    assert_eq!(state_of(&open, 1), shut);
    assert_eq!(open.steps, [end]);
    let mut cramped = full();
    for n in 12..=20 {
        let report = report_of(host(n), Gauge::known(0, 64), Gauge::known(2, 2));
        cramped.reports.insert(n, report);
    }
    let plan = cramped.plan();
    assert_eq!(state_of(&plan, 1), shut);
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    let capped = full().plan_under(&bounds_with(|c| c.owner.registrant_max = 3));
    assert_eq!(capped.steps, [end]);
    let mut tight = full();
    pinned_ended(&mut tight.shards[0].active, 223);
    let tight = tight.plan_under(&bounds_with(|c| c.owner.registrant_max = 3));
    assert_eq!(state_of(&tight, 1), shut);
    assert!(tight.steps.is_empty(), "{:?}", tight.steps);
    let mut held = full();
    held.listing.zone_hold = true;
    assert!(held.plan().steps.is_empty());
    let mut unknown = full();
    unknown.shards[0].judgement.health = None;
    assert!(unknown.plan().steps.is_empty());
    let unbound = |bound: &[u64]| {
        let mut volume = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
        for &number in bound {
            bind(&mut volume, number);
        }
        Scene::new(vec![records(1, OWNER, None, volume)]).plan()
    };
    assert!(unbound(&[]).steps.is_empty());
    let unfilled = unbound(&[222]).steps;
    assert!(
        unfilled.is_empty(),
        "no row fills the first attach: {unfilled:?}"
    );
    let mut slotted = full();
    slotted.census = census_of(&[(slotted.shards[0].record, 12)]);
    assert_eq!(slotted.plan().steps, [end]);
    let mut pinned = full();
    pinned.census = census_of(&[(pinned.shards[0].record, 12)]);
    pinned_ended(&mut pinned.shards[0].active, 223);
    let shut_slot = pinned.plan_under(&bounds_with(|c| c.owner.registrant_max = 3));
    assert!(shut_slot.steps.is_empty(), "{:?}", shut_slot.steps);
    slotted.volumes = vec![listed(volume(1), &[12])];
    assert!(slotted.plan().steps.is_empty());
}

fn plan_silent(scene: &Scene, silent: &BTreeSet<Shard>) -> Plan {
    plan_silent_under(scene, &bounds_with(|_| {}), silent, &[])
}

fn plan_silent_under(
    scene: &Scene,
    bounds: &ZoneBounds,
    silent: &BTreeSet<Shard>,
    failed: &[(Shard, Host)],
) -> Plan {
    plan_silent_of(
        scene,
        &scene.observation(),
        bounds,
        silent,
        failed,
        &Moves::NONE,
        &[],
    )
}

fn plan_silent_of(
    scene: &Scene,
    observed: &Observation,
    bounds: &ZoneBounds,
    silent: &BTreeSet<Shard>,
    failed: &[(Shard, Host)],
    moving: &Moves,
    withheld: &[(u32, u64)],
) -> Plan {
    let slots = Slots::failing(scene.shards[0].record.active, failed);
    let units = counted(observed);
    let starts = BTreeMap::new();
    let holds = (moving, withheld);
    plan_seen(observed, bounds, &starts, (silent, &slots), &units, holds)
}

fn plan_over(
    scene: &Scene,
    bounds: &ZoneBounds,
    marks: (&BTreeSet<Shard>, &Slots),
    units: &[(Shard, Host, Target)],
) -> Plan {
    let starts = BTreeMap::new();
    plan_seen(
        &scene.observation(),
        bounds,
        &starts,
        marks,
        units,
        (&Moves::NONE, &[]),
    )
}

fn plan_seen(
    observed: &Observation,
    bounds: &ZoneBounds,
    starts: &BTreeMap<(Shard, Host, VolumeId), u64>,
    (silent, slots): (&BTreeSet<Shard>, &Slots),
    units: &[(Shard, Host, Target)],
    (moving, withheld): (&Moves, &[(u32, u64)]),
) -> Plan {
    let exposure = Exposure::default();
    let withheld: BTreeMap<Shard, Host> = (withheld.iter())
        .map(|&(number, target)| (shard(number), host(target)))
        .collect();
    let context = Context {
        bounds,
        now_us: START,
        tick: 1,
        warming: false,
        starts,
        exposure: &exposure,
        stuck: &BTreeSet::new(),
        overdue: &BTreeSet::new(),
        silent,
        orphaned: &BTreeSet::new(),
        due: &BTreeSet::new(),
        slots,
        units,
        withheld: &withheld,
        unissued: &BTreeMap::new(),
        debts: &Debts::default(),
        moving,
        unproven: &BTreeSet::new(),
        lapsed: &BTreeSet::new(),
        kept: &BTreeSet::new(),
        replacing: &BTreeSet::new(),
        stalled: &BTreeSet::new(),
        fenced: &BTreeSet::new(),
        taking: &BTreeSet::new(),
    };
    plan(observed, &context)
}

#[test]
fn a_full_volume_ends_a_third_attach_for_the_slot_host_that_displaces_a_silent_standby() {
    let mut active = lineage(&[(c_host(), c_pair())]);
    bind(&mut active, c_host().get());
    let mut scene = Scene::new(vec![records(1, OWNER, Some(13), active)]);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    let live = scene.shards[0].active.live_hosts().count();
    assert_eq!(live, crate::failover::records::MAX_ATTACHED);
    let end = Step::End {
        shard: shard(1),
        host: c_host(),
        fenced: false,
    };
    let waiting = plan_silent(&scene, &BTreeSet::new());
    let shut = (ShardState::Closed, Some(Blocker::AttachClosed));
    assert_eq!(state_of(&waiting, 1), shut, "control");
    assert_eq!(waiting.steps, [end], "control");
    let silent = plan_silent(&scene, &BTreeSet::from([shard(1)]));
    let named = (ShardState::StandbySilent, Some(Blocker::StandbySilent));
    assert_eq!(state_of(&silent, 1), named);
    assert_eq!(silent.steps, [end]);
}

#[test]
fn a_full_volume_ends_a_third_attach_for_the_unreserved_start_of_a_silent_standby_s_successor() {
    let third = [
        ("a host outside the listing", c_host()),
        ("a listed host", host(14)),
    ];
    let slots = [
        ("no entry", None),
        ("the silent standby's entry", Some(13)),
        ("a lost host's entry", Some(12)),
    ];
    for ((bound, third), (slot, entry)) in third
        .into_iter()
        .flat_map(|third| slots.map(|slot| (third, slot)))
    {
        let mut active = lineage(&[(third, c_pair())]);
        bind(&mut active, third.get());
        let mut scene = Scene::new(vec![records(1, OWNER, Some(13), active)]);
        let record = shard_record(1, OWNER, None);
        scene.census = entry.map_or(Census::empty(ZONE), |host| census_of(&[(record, host)]));
        scene.verdicts.insert(12, HostEvidence::Lost);
        let live = scene.shards[0].active.live_hosts().count();
        assert_eq!(
            live,
            crate::failover::records::MAX_ATTACHED,
            "{bound}, {slot}"
        );
        let end = Step::End {
            shard: shard(1),
            host: third,
            fenced: false,
        };
        let waiting = plan_silent(&scene, &BTreeSet::new());
        assert!(
            !waiting.steps.contains(&end),
            "{bound}, {slot}: {:?}",
            waiting.steps
        );
        let silent = plan_silent(&scene, &BTreeSet::from([shard(1)]));
        let named = (ShardState::StandbySilent, Some(Blocker::StandbySilent));
        assert_eq!(state_of(&silent, 1), named, "{bound}, {slot}");
        assert_eq!(silent.steps, [end], "{bound}, {slot}");
    }
}

#[test]
fn a_silent_shard_that_the_last_census_place_leaves_out_reads_standby_silent() {
    let waiting = records(1, OWNER, None, volume_record());
    let silenced = records(2, OWNER, Some(13), volume_record());
    let scene = Scene::new(vec![waiting, silenced]);
    let bounds = bounds_with(|config| config.population_cap = 1);
    let silent = BTreeSet::from([shard(2)]);
    let plan = plan_silent_under(&scene, &bounds, &silent, &[]);
    let reserved: Vec<Shard> = (plan.steps.iter())
        .filter(|step| matches!(step, Step::Reserve { .. }))
        .map(Step::shard)
        .collect();
    assert_eq!(reserved, [shard(1)]);
    assert_eq!(plan.steps.len(), 1);
    let named = (ShardState::StandbySilent, Some(Blocker::StandbySilent));
    assert_eq!(state_of(&plan, 2), named);
}

/// The record names standby 13, whose attach ended with its pair kept, and the census names host 12, whose pair
/// is enrolled: with the owner's pair three pairs stand at a pair cap of three beside two live attaches.
fn failed_successor_at_the_pair_cap() -> Scene {
    let mut active = volume_record();
    live_attach(&mut active, 12, true);
    pinned_ended(&mut active, 13);
    let mut scene = Scene::new(vec![unattached(1, OWNER, Some(13), active)]);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    listed_live(scene)
}

#[test]
fn a_successor_that_failed_its_slot_at_the_pair_cap_is_ended_for_a_host_that_can_enroll() {
    let capped = bounds_with(|config| config.owner.registrant_max = 3);
    let scene = failed_successor_at_the_pair_cap();
    let volume = &scene.shards[0].active;
    let held = (volume.pairs.len(), volume.live_hosts().count());
    assert_eq!(held, (capped.bounds().pair_cap(), 2));
    let waiting = plan_silent_under(&scene, &capped, &BTreeSet::new(), &[]);
    assert!(waiting.steps.is_empty(), "control: {:?}", waiting.steps);
    let failed = [(shard(1), host(12))];
    let plan = plan_silent_under(&scene, &capped, &BTreeSet::new(), &failed);
    assert_eq!(ends(&plan), [12], "{:?}", state_of(&plan, 1));
}

#[test]
fn a_full_volume_ends_the_unbound_attach_of_a_successor_that_failed_its_slot() {
    let mut active = volume_record();
    live_attach(&mut active, 13, true);
    active.push(EventKind::Attach, host(12), ERA).unwrap();
    enrolled(&mut active, host(12));
    let mut scene = Scene::new(vec![records(1, OWNER, Some(13), active)]);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    scene.volumes = vec![listed(volume(1), &[OWNER, 13])];
    let volume = &scene.shards[0].active;
    assert_eq!(
        volume.live_hosts().count(),
        crate::failover::records::MAX_ATTACHED
    );
    assert!(end_ready(volume, host(12)).is_none());
    let silent = BTreeSet::from([shard(1)]);
    let failed = [(shard(1), host(12))];
    let plan = plan_silent_under(&scene, &bounds_with(|_| {}), &silent, &failed);
    assert_eq!(ends(&plan), [12], "{:?}", state_of(&plan, 1));
    assert_eq!(plan.mismatched, []);

    let bounds = bounds_with(|_| {});
    let restate = |scene: &Scene| {
        let mut restated = scene.observation();
        let view = restated.zone.as_mut().ok().unwrap();
        let slot = view
            .hosts
            .iter_mut()
            .find(|view| view.entry.host == host(12));
        slot.unwrap().stated = Some(instance(99));
        restated
    };
    let held = plan_silent_of(
        &scene,
        &restate(&scene),
        &bounds,
        &silent,
        &failed,
        &Moves::NONE,
        &[],
    );
    let end = Step::End {
        shard: shard(1),
        host: host(12),
        fenced: false,
    };
    assert_eq!(ends(&held), [0u64; 0], "{:?}", held.steps);
    assert_eq!(held.mismatched, [end]);

    scene.census = census_of(&[(shard_record(1, OWNER, None), 14)]);
    let observed = scene.observation();
    let freed = plan_silent_of(&scene, &observed, &bounds, &silent, &[], &Moves::NONE, &[]);
    assert_eq!(ends(&freed), [12], "{:?}", state_of(&freed, 1));
    let moving = Moves::Known([host(14)].into_iter().collect());
    let moved = plan_silent_of(
        &scene,
        &restate(&scene),
        &bounds,
        &silent,
        &[],
        &moving,
        &[],
    );
    assert_eq!(ends(&moved), [0u64; 0], "{:?}", moved.steps);
    assert_eq!(moved.mismatched, [], "no End was due");

    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    let holds = [(1, OWNER + 14)];
    let hold = |observed: &Observation| {
        plan_silent_of(
            &scene,
            observed,
            &bounds,
            &silent,
            &failed,
            &Moves::NONE,
            &holds,
        )
    };
    let agreed = hold(&scene.observation());
    assert_eq!(ends(&agreed), [0u64; 0], "{:?}", agreed.steps);
    let withheld = hold(&restate(&scene));
    assert_eq!(ends(&withheld), [0u64; 0], "{:?}", withheld.steps);
    assert_eq!(
        withheld.mismatched,
        [],
        "a transfer to another host holds the End back"
    );
}

#[test]
fn a_gone_mark_the_fence_waits_for_is_held_out_of_the_steps_under_a_contradicting_statement() {
    let mut active = volume_record();
    live_attach(&mut active, 13, true);
    live_attach(&mut active, 12, false);
    for event in &mut active.events {
        match event.host.get() {
            13 => event.instance = None,
            12 => event.kind = EventKind::Ended,
            _ => (event.kind, event.instance) = (EventKind::Ended, Some(instance(OWNER))),
        }
    }
    active.push(EventKind::Detach, host(OWNER), ERA).unwrap();
    let mut scene = Scene::new(vec![records(1, OWNER, Some(13), active)]);
    scene.volumes = vec![listed(volume(1), &[13])];
    let volume = &scene.shards[0].active;
    assert!(volume.deposed(host(OWNER)).is_some());
    assert!(crate::failover::reconcile::fence_waits(
        volume,
        host(OWNER),
        host(12)
    ));
    let release = Step::ReleaseAttach {
        shard: shard(1),
        host: host(12),
    };
    let (bounds, none) = (bounds_with(|_| {}), BTreeSet::new());
    let plain = plan_silent_under(&scene, &bounds, &none, &[]);
    assert!(plain.steps.contains(&release), "{:?}", plain.steps);
    assert_eq!(plain.mismatched, []);

    let mut restated = scene.observation();
    let view = restated.zone.as_mut().ok().unwrap();
    let standby = view
        .hosts
        .iter_mut()
        .find(|view| view.entry.host == host(13));
    standby.unwrap().stated = Some(instance(99));
    let held = plan_silent_of(&scene, &restated, &bounds, &none, &[], &Moves::NONE, &[]);
    assert!(!held.steps.contains(&release), "{:?}", held.steps);
    assert!(held.mismatched.contains(&release), "{:?}", held.mismatched);
}

#[test]
fn a_slot_whose_host_waits_stands_through_a_withheld_designation_and_fails_a_bound_behind_its_entry()
 {
    let displaced = lineage(&[(host(12), c_pair())]);
    let mut scene = Scene::new(vec![records(1, OWNER, Some(13), displaced)]);
    scene.shards[0].active.volume = volume(1);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    scene.volumes = vec![listed(volume(1), &[12, 13])];
    let waiting = wait_entry(1, volume(1));
    scene.reports.get_mut(&12).unwrap().entries.push(waiting);
    let mut cell = super::actuate::Cell::new(6, 1);
    let bound_us = cell.bounds.config().attach_stuck_us;
    let mut failed = |scene: &Scene, at_us: u64| {
        let failed = cell.zone.slots(&scene.observation(), START + at_us);
        failed.into_iter().collect::<Vec<_>>()
    };
    let waits = [0, bound_us + 1, 3 * bound_us].map(|at_us| failed(&scene, at_us));
    assert_eq!(waits, [vec![], vec![], vec![]]);
    scene.reports.get_mut(&12).unwrap().entries.clear();
    let left = [4 * bound_us, 4 * bound_us + 1].map(|at_us| failed(&scene, at_us));
    assert_eq!(left, [vec![], vec![(shard(1), host(12))]]);
}

#[test]
fn a_waiting_slot_host_that_a_listing_omits_fails_at_the_attach_bound_and_stays_failed_until_it_is_shown()
 {
    let displaced = lineage(&[(host(12), c_pair())]);
    let mut scene = Scene::new(vec![records(1, OWNER, Some(13), displaced)]);
    scene.shards[0].active.volume = volume(1);
    bind(&mut scene.shards[0].active, 12);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    let waiting = wait_entry(1, volume(1));
    scene.reports.get_mut(&12).unwrap().entries.push(waiting);
    scene.volumes = vec![listed(volume(1), &[12, 13])];
    let mut cell = super::actuate::Cell::new(6, 1);
    let bound_us = cell.bounds.config().attach_stuck_us;
    let mut failed = |scene: &Scene, at_us: u64| {
        let failed = cell.zone.slots(&scene.observation(), START + at_us);
        failed.into_iter().collect::<Vec<_>>()
    };
    let slot = vec![(shard(1), host(12))];
    let shown = [0, bound_us + 1].map(|at_us| failed(&scene, at_us));
    assert_eq!(shown, [vec![], vec![]]);
    scene.volumes = vec![listed(volume(1), &[13])];
    let omitted = [2 * bound_us + 1, 2 * bound_us + 2, 2 * bound_us + 3];
    let omitted = omitted.map(|at_us| failed(&scene, at_us));
    assert_eq!(omitted, [vec![], slot.clone(), slot]);
    scene.volumes = vec![listed(volume(1), &[12, 13])];
    assert_eq!(failed(&scene, 2 * bound_us + 4), vec![]);
}

#[test]
fn an_enrolled_slot_host_of_a_shard_that_names_no_standby_fails_at_the_attach_bound() {
    let enrolled = lineage(&[(host(12), c_pair())]);
    let mut scene = Scene::new(vec![records(1, OWNER, None, enrolled)]);
    scene.shards[0].active.volume = volume(1);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    let mut cell = super::actuate::Cell::new(6, 1);
    let (wait_us, stuck_us) = (
        cell.bounds.standby_silent_us(),
        cell.bounds.config().attach_stuck_us,
    );
    let mut failed = |at_us: u64| cell.zone.slots(&scene.observation(), START + at_us).len();
    let read = [0, wait_us + 1, stuck_us, stuck_us + 1].map(&mut failed);
    assert_eq!(read, [0, 0, 0, 1]);
}

#[test]
fn a_slot_s_failure_leaves_with_the_shard_s_active_volume() {
    let enrolled = lineage(&[(host(12), c_pair())]);
    let mut scene = Scene::new(vec![records(1, OWNER, Some(13), enrolled)]);
    scene.shards[0].active.volume = volume(1);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    let mut cell = super::actuate::Cell::new(6, 1);
    let (wait_us, stuck_us) = (
        cell.bounds.standby_silent_us(),
        cell.bounds.config().attach_stuck_us,
    );
    let mut failed =
        |scene: &Scene, at_us| cell.zone.slots(&scene.observation(), START + at_us).len();
    let read = [0, wait_us + 1, stuck_us + 1].map(|at_us| failed(&scene, at_us));
    assert_eq!(read, [0, 0, 1], "the loop recorded no report of host 12");
    (scene.shards[0].record.active, scene.shards[0].active.volume) = (volume(2), volume(2));
    let at_us = START + stuck_us + 2;
    assert!(cell.zone.survey.slots.failed(shard(1), host(12)));
    let _ = cell.zone.silent(&scene.observation(), at_us);
    let left = !cell.zone.survey.slots.failed(shard(1), host(12));
    assert!(
        left,
        "the silent reading reads the failure that the plan reads"
    );
    assert_eq!(cell.zone.slots(&scene.observation(), at_us).len(), 0);
}

/// Host 12 failed a slot on volume 1. The shard then names it standby, its host goes silent beside a healthy
/// instance, the volume's listing omits that instance, and the census reserves host 14. While the failure stands,
/// host 14's clock runs. On volume 2 the failure is over, so the first survey that reads it holds host 14's clock
/// for host 12's return.
#[test]
fn a_named_standby_s_failure_on_the_shard_s_earlier_volume_lets_the_survey_hold_the_next_slot_s_clock()
 {
    use crate::failover::zone_loop::evidence::{Instance, InstanceState, StatusCheck};
    for moved in [false, true] {
        let enrolled = lineage(&[(host(12), c_pair())]);
        let mut scene = Scene::new(vec![records(1, OWNER, Some(13), enrolled)]);
        scene.shards[0].active.volume = volume(1);
        scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
        let mut cell = super::actuate::Cell::new(6, 1);
        let stuck_us = cell.bounds.config().attach_stuck_us;
        for at_us in [0, stuck_us + 1] {
            cell.zone.slots(&scene.observation(), START + at_us);
        }
        assert!(cell.zone.survey.slots.failed(shard(1), host(12)));

        let of = volume(if moved { 2 } else { 1 });
        let held = &mut scene.shards[0];
        (held.record.active, held.active.volume) = (of, of);
        held.record.standby = Some(host(12));
        let unnamed = ShardRecord {
            standby: None,
            ..held.record
        };
        scene.census = census_of(&[(unnamed, 14)]);
        scene.volumes = vec![listed(of, &[OWNER])];
        scene.verdicts.insert(12, HostEvidence::Unknown);
        let seen = scene.observation();
        let directory = &seen.zone.as_ref().unwrap().directory;
        let running = |entry: &HostEntry| Instance {
            instance: entry.instance,
            state: InstanceState::Running,
            system_check: StatusCheck::Ok,
            instance_check: StatusCheck::Ok,
        };
        let rows: Vec<_> = directory.hosts().iter().map(running).collect();
        let (ticks, at_us) = (cell.zone.ticks, START + stuck_us + 2);
        let read = (cell.zone.instances).observe(directory, Ok(&rows), ticks, at_us);
        assert!(read.is_ok());
        let _ = cell.zone.silent(&seen, at_us);
        let waits = cell.zone.survey.slots.doubted(shard(1));
        assert_eq!(waits, moved, "the shard moved to volume 2: {moved}");
    }
}

#[test]
fn a_slot_s_failure_leaves_with_the_host_s_instance() {
    let enrolled = lineage(&[(host(12), c_pair())]);
    let mut scene = Scene::new(vec![records(1, OWNER, None, enrolled)]);
    scene.shards[0].active.volume = volume(1);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    let mut cell = super::actuate::Cell::new(6, 1);
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let mut failed =
        |scene: &Scene, at_us| cell.zone.slots(&scene.observation(), START + at_us).len();
    assert_eq!([0, stuck_us + 1].map(|at_us| failed(&scene, at_us)), [0, 1]);
    let mut hosts = scene.listing.hosts.iter_mut();
    hosts.find(|entry| entry.host == host(12)).unwrap().instance = instance(112);
    let at_us = START + stuck_us + 2;
    assert!(cell.zone.survey.slots.failed(shard(1), host(12)));
    let _ = cell.zone.silent(&scene.observation(), at_us);
    let left = !cell.zone.survey.slots.failed(shard(1), host(12));
    assert!(
        left,
        "the silent reading reads the failure that the plan reads"
    );
    assert_eq!(cell.zone.slots(&scene.observation(), at_us).len(), 0);
}

#[test]
fn a_named_standby_s_listed_attach_fails_at_the_bound_through_an_unread_listing_and_an_omission() {
    for bound in [true, false] {
        let mut active = volume_record();
        live_attach(&mut active, 16, false);
        if !bound {
            active.events.last_mut().unwrap().instance = None;
        }
        let mut scene = Scene::new(vec![records(1, OWNER, Some(16), active)]);
        scene.census = census_of(&[(scene.shards[0].record, 16)]);
        let mut scene = listed_live(scene);
        let shown = scene.volumes.clone();
        let mut cell = super::actuate::Cell::new(6, 1);
        let stuck_us = cell.bounds.config().attach_stuck_us;
        let mut failed =
            |scene: &Scene, at_us| cell.zone.slots(&scene.observation(), START + at_us).len();
        assert_eq!(failed(&scene, 0), 0, "{bound}");
        scene.volumes = Vec::new();
        assert_eq!(failed(&scene, stuck_us / 3), 0, "{bound}");
        scene.volumes = vec![listed(scene.shards[0].active.volume, &[OWNER])];
        assert_eq!(failed(&scene, 2 * (stuck_us / 3)), 0, "{bound}");
        scene.volumes = shown;
        let read = [stuck_us, stuck_us + 1].map(|at_us| failed(&scene, at_us));
        assert_eq!(read, [0, 1], "{bound}");
    }
}

#[test]
fn a_reservation_at_a_later_attempt_keeps_the_slot_s_clock_and_a_new_tenure_or_attach_starts_it_again()
 {
    let at = |generation: u64, attempts: u32| {
        let record = ShardRecord {
            generation: ShardGeneration::new(generation).unwrap(),
            attempts,
            ..shard_record(1, OWNER, None)
        };
        census_of(&[(record, 12)])
    };
    let first_generation = record().generation.get();
    let at_attempt = |attempts: u32| at(first_generation, attempts);
    // A new live attach for host 12 restarts the slot's clock even when the census target stays the same.
    for (replaced, moved) in [(false, false), (false, true), (true, false)] {
        let enrolled = lineage(&[(host(12), c_pair())]);
        let mut scene = Scene::new(vec![records(1, OWNER, None, enrolled)]);
        scene.shards[0].active.volume = volume(1);
        scene.census = at_attempt(1);
        let mut cell = super::actuate::Cell::new(6, 1);
        let stuck_us = cell.bounds.config().attach_stuck_us;
        let mut failed =
            |scene: &Scene, at_us| cell.zone.slots(&scene.observation(), START + at_us).len();
        let first = [0, stuck_us].map(|at_us| failed(&scene, at_us));
        assert_eq!(first, [0, 0], "{replaced} {moved}");
        if replaced {
            let active = &mut scene.shards[0].active;
            let old = active.live(host(12)).unwrap();
            active.pairs.retain(|pair| pair.attach != old);
            let mut events = active.events.iter_mut();
            events.find(|event| event.seq == old).unwrap().kind = EventKind::Gone;
            live_attach(active, 12, true);
            assert_ne!(active.live(host(12)), Some(old));
        } else if moved {
            scene.census = at(first_generation + 1, 1);
        } else {
            scene.census = at_attempt(2);
        }
        let again = [stuck_us + 1, 2 * stuck_us + 1, 2 * stuck_us + 2];
        let later = again.map(|at_us| failed(&scene, at_us));
        let counted_on = !replaced && !moved;
        let expected = if counted_on { [1, 1, 1] } else { [0, 0, 1] };
        assert_eq!(later, expected, "{replaced} {moved}");
    }
}

#[test]
fn a_full_volume_ends_a_third_attach_for_a_silent_standby_only_where_a_standby_need_s_candidate_opens()
 {
    let full = |number: u64| report_of(host(number), Gauge::known(64, 64), Gauge::known(0, 2));
    let end = Step::End {
        shard: shard(1),
        host: host(14),
        fenced: false,
    };
    let rows = [
        ("a host of the owner's partition and color", 17, false),
        ("a host of another partition and color", 12, true),
    ];
    for (row, roomy, ends) in rows {
        let mut active = lineage(&[(host(14), c_pair())]);
        bind(&mut active, 14);
        let mut scene = Scene::new(vec![records(1, OWNER, Some(13), active)]);
        let active = &mut scene.shards[0].active;
        let owned = active.live(host(OWNER)).unwrap();
        let owned = active.events.iter_mut().find(|event| event.seq == owned);
        owned.unwrap().kind = EventKind::Ended;
        active.push(EventKind::Attach, host(20), ERA).unwrap();
        bind(active, 20);
        let live = active.live_hosts().count();
        assert_eq!(live, crate::failover::records::MAX_ATTACHED, "{row}");
        for number in (12..=20).filter(|&number| number != roomy) {
            scene.reports.insert(number, full(number));
        }
        let silent = plan_silent(&scene, &BTreeSet::from([shard(1)]));
        let ended = silent.steps.contains(&end);
        assert_eq!(ended, ends, "{row}: {:?}", silent.steps);
    }
}

/// MOVE-EXCLUDED, for the capacity end. Shard 1's volume is full and its current census entry names host 12, which
/// holds no attach of it. With host 12 outside a move the plan ends the third host's attach for host 12's new
/// attach, also while another host stands under a move. With host 12 under a known move, and with the moves
/// unknown, the plan ends no attach and gives no other host the entry, and the shard reads `Closed` under
/// `AttachClosed` as it does with the end planned.
#[test]
fn a_full_volume_ends_no_attach_for_a_census_entry_host_under_a_move() {
    let mut volume = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
    bind(&mut volume, c_host().get());
    bind(&mut volume, 222);
    let mut slotted = Scene::new(vec![records(1, OWNER, None, volume)]);
    slotted.census = census_of(&[(slotted.shards[0].record, 12)]);
    let bounds = bounds_with(|_| {});
    let end = Step::End {
        shard: shard(1),
        host: c_host(),
        fenced: false,
    };
    let shut = (ShardState::Closed, Some(Blocker::AttachClosed));
    for outside in [&[][..], &[13]] {
        let open = plan_moving(&slotted, &bounds, outside);
        assert_eq!(open.steps, [end], "{outside:?}");
        assert_eq!(state_of(&open, 1), shut, "{outside:?}");
    }
    let known = Moves::Known([host(12)].into());
    for moving in [known, Moves::Unknown] {
        let held = plan_under_moves(&slotted, &bounds, &moving);
        assert_eq!(held.steps, [], "{moving:?}");
        assert_eq!(state_of(&held, 1), shut, "{moving:?}");
    }
}

/// `Zone::crowded` defers the capacity end while the current census entry host reports a device-failure hold on the
/// shard. Shard 1's volume is full, and its current census entry names host 12, which needs a new attach.
/// With no hold the plan ends the third host's attach for host 12's new attach. With the device-failure hold of
/// shard 1 in host 12's report, the plan stays empty. The shard reads `Closed` under `AttachClosed` in both cases.
#[test]
fn a_full_volume_ends_no_attach_for_a_census_entry_host_under_a_device_failure_hold() {
    let mut volume = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
    bind(&mut volume, c_host().get());
    bind(&mut volume, 222);
    let mut slotted = Scene::new(vec![records(1, OWNER, None, volume)]);
    slotted.census = census_of(&[(slotted.shards[0].record, 12)]);
    let end = Step::End {
        shard: shard(1),
        host: c_host(),
        fenced: false,
    };
    let shut = (ShardState::Closed, Some(Blocker::AttachClosed));
    let open = slotted.plan();
    assert_eq!(open.steps, [end]);
    assert_eq!(state_of(&open, 1), shut);
    let hold = owner_entry(1, |entry| entry.phase = Some(OwnerPhase::Held)).1;
    let another_shard = owner_entry(1, |entry| {
        entry.phase = Some(OwnerPhase::Held);
        entry.shard = shard(2);
    });
    let another_volume = owner_entry(1, |entry| {
        entry.phase = Some(OwnerPhase::Held);
        entry.volume = super::observe::volume(2);
    });
    for (case, (_, other)) in [("shard", another_shard), ("volume", another_volume)] {
        slotted.reports.get_mut(&12).unwrap().entries.push(other);
        let unheld = slotted.plan();
        assert_eq!(unheld.steps, [end], "a hold of another {case}");
        assert_eq!(state_of(&unheld, 1), shut, "a hold of another {case}");
        slotted.reports.get_mut(&12).unwrap().entries.pop();
    }
    slotted.reports.get_mut(&12).unwrap().entries.push(hold);
    let held = slotted.plan();
    assert_eq!(held.steps, []);
    assert_eq!(state_of(&held, 1), shut);
}

/// On a full volume, the planner defers `Step::End` when the census host reports `PreBoundary`, `Recovering`, or
/// `Serving` for the matching shard and active volume.
#[test]
fn a_full_volume_ends_no_attach_for_a_census_entry_host_whose_report_shows_a_standing_machine() {
    use crate::failover::serving::State;
    let mut volume = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
    bind(&mut volume, c_host().get());
    bind(&mut volume, 222);
    let mut slotted = Scene::new(vec![records(1, OWNER, None, volume)]);
    slotted.census = census_of(&[(slotted.shards[0].record, 12)]);
    let end = Step::End {
        shard: shard(1),
        host: c_host(),
        fenced: false,
    };
    let shut = (ShardState::Closed, Some(Blocker::AttachClosed));
    let reads = |state: Option<State>| owner_entry(1, |entry| entry.serving = state).1;
    let another_shard = VolumeEntry {
        shard: shard(2),
        ..reads(Some(State::Serving))
    };
    let another_volume = VolumeEntry {
        volume: super::observe::volume(2),
        ..reads(Some(State::Serving))
    };
    let open = [
        ("no serving state", reads(None)),
        ("withdrawn", reads(Some(State::Withdrawn))),
        ("closed", reads(Some(State::Closed))),
        ("serving another shard", another_shard),
        ("serving another volume", another_volume),
    ];
    for (case, entry) in open {
        slotted.reports.get_mut(&12).unwrap().entries.push(entry);
        let plan = slotted.plan();
        assert_eq!(plan.steps, [end], "{case}");
        assert_eq!(state_of(&plan, 1), shut, "{case}");
        slotted.reports.get_mut(&12).unwrap().entries.pop();
    }
    for state in [State::PreBoundary, State::Recovering, State::Serving] {
        let stands = reads(Some(state));
        slotted.reports.get_mut(&12).unwrap().entries.push(stands);
        let plan = slotted.plan();
        assert_eq!(plan.steps, [], "{state:?}");
        assert_eq!(state_of(&plan, 1), shut, "{state:?}");
        slotted.reports.get_mut(&12).unwrap().entries.pop();
    }
}

#[test]
fn a_census_slot_whose_host_shows_a_standing_machine_leaves_its_inflight_unit_to_another_start() {
    use crate::failover::serving::State;
    let bounds = bounds_with(|config| config.enroll_inflight_max = 1);
    let mut scene = Scene::standby_needs(2);
    scene.census = census_of(&[(scene.shards[0].record, 12)]);
    let record = Step::RecordAttach {
        shard: shard(1),
        host: host(12),
        target: Target::of(&scene.shards[0].record),
    };
    let reserved = |plan: &Plan| -> Vec<u32> { reserves(plan).iter().map(|&(n, _)| n).collect() };
    let reads = |state: Option<State>| owner_entry(1, |entry| entry.serving = state).1;
    for state in [None, Some(State::Withdrawn)] {
        let entry = reads(state);
        scene.reports.get_mut(&12).unwrap().entries.push(entry);
        let plan = scene.plan_under(&bounds);
        assert_eq!(plan.shards[0].unit, Unit::Held, "{state:?}");
        assert_eq!(plan.steps, [record], "{state:?}");
        assert!(reserved(&plan).is_empty(), "{state:?}");
        scene.reports.get_mut(&12).unwrap().entries.pop();
    }
    for state in [State::PreBoundary, State::Recovering, State::Serving] {
        let stands = reads(Some(state));
        scene.reports.get_mut(&12).unwrap().entries.push(stands);
        let plan = scene.plan_under(&bounds);
        assert_eq!(plan.shards[0].unit, Unit::Absent, "{state:?}");
        assert_eq!(reserved(&plan), [2], "{state:?}");
        scene.reports.get_mut(&12).unwrap().entries.pop();
    }
    let again = scene.plan_holding(&bounds, &[]);
    assert_eq!(again.shards[0].unit, Unit::Held);
    assert_eq!(again.steps, [record]);
    assert!(reserved(&again).is_empty());
    scene.census = census_of(&[(scene.shards[0].record, 12), (scene.shards[1].record, 13)]);
    let units = [(shard(2), host(13), Target::of(&scene.shards[1].record))];
    let behind = scene.plan_holding(&bounds, &units);
    assert_eq!(
        (behind.shards[0].unit, behind.shards[1].unit),
        (Unit::Waiting, Unit::Held),
        "{:?}",
        behind.shards
    );
    let other = Step::RecordAttach {
        shard: shard(2),
        host: host(13),
        target: Target::of(&scene.shards[1].record),
    };
    assert_eq!(behind.steps, [other]);
}

/// DEPOSED-WAITS: the scene's survey opens each shard's exposure clock at `START`. A census entry whose host holds
/// a live attach takes its step and holds its unit on a report that advanced at `START`, and on one that advanced
/// ahead of it the entry takes no step and leaves its unit to the other shard's start.
#[test]
fn a_census_slot_whose_host_s_report_is_older_than_the_exposure_leaves_its_inflight_unit_to_another_start()
 {
    let bounds = bounds_with(|config| config.enroll_inflight_max = 1);
    let mut scene = Scene::standby_needs(2);
    live_attach(&mut scene.shards[0].active, 12, true);
    scene.census = census_of(&[(scene.shards[0].record, 12)]);
    let designate = Step::Designate {
        shard: shard(1),
        host: host(12),
        target: Target::of(&scene.shards[0].record),
    };
    let reserved = |plan: &Plan| -> Vec<u32> { reserves(plan).iter().map(|&(n, _)| n).collect() };
    scene.advanced.insert(12, Some(START));
    let plan = scene.plan_under(&bounds);
    assert_eq!(plan.shards[0].unit, Unit::Held);
    assert_eq!(plan.steps, [designate]);
    assert!(reserved(&plan).is_empty());
    scene.advanced.insert(12, Some(START - 1));
    let plan = scene.plan_under(&bounds);
    assert_eq!(plan.shards[0].unit, Unit::Absent);
    assert_eq!(reserved(&plan), [2]);
    assert!(
        plan.steps.iter().all(|step| step.shard() != shard(1)),
        "{:?}",
        plan.steps
    );
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Enrolled,
        host: host(12),
    };
    let held = (enrolling, Some(Blocker::NoEligibleHost));
    assert_eq!(state_of(&plan, 1), held);
    scene.advanced.insert(12, None);
    scene.verdicts.insert(12, HostEvidence::Unknown);
    let plan = scene.plan_under(&bounds);
    assert_eq!(
        plan.shards[0].unit,
        Unit::Held,
        "an entry whose host has no advance keeps its unit"
    );
    assert_eq!(plan.steps, [], "the host's verdict holds its step");
    let unconfirmed = (ShardState::NoCandidate, Some(Blocker::LossUnconfirmed));
    assert_eq!(state_of(&plan, 1), unconfirmed);
}

/// `exposure` carries the clocks of the loop's earlier surveys into this plan, and each census slot of the scene
/// counts as a unit the last survey held.
fn plan_exposed(scene: &Scene, bounds: &ZoneBounds, exposure: &Exposure) -> Plan {
    let context = Context {
        bounds,
        now_us: START + 10 * S,
        tick: 2,
        warming: false,
        starts: &BTreeMap::new(),
        exposure,
        stuck: &BTreeSet::new(),
        overdue: &BTreeSet::new(),
        silent: &BTreeSet::new(),
        orphaned: &BTreeSet::new(),
        due: &BTreeSet::new(),
        slots: &Slots::default(),
        units: &counted(&scene.observation()),
        withheld: &BTreeMap::new(),
        unissued: &BTreeMap::new(),
        debts: &Debts::default(),
        moving: &Moves::NONE,
        unproven: &BTreeSet::new(),
        lapsed: &BTreeSet::new(),
        kept: &BTreeSet::new(),
        replacing: &BTreeSet::new(),
        stalled: &BTreeSet::new(),
        fenced: &BTreeSet::new(),
        taking: &BTreeSet::new(),
    };
    plan(&scene.observation(), &context)
}

#[test]
fn a_census_slot_reads_its_host_s_report_against_the_opening_of_a_clock_that_opened_on_an_earlier_survey()
 {
    let bounds = bounds_with(|config| config.enroll_inflight_max = 1);
    let mut scene = Scene::standby_needs(2);
    live_attach(&mut scene.shards[0].active, 12, true);
    scene.census = census_of(&[(scene.shards[0].record, 12)]);
    let mut exposure = Exposure::default();
    exposure.observe(shard(1), false, START);
    exposure.observe(shard(2), false, START);
    let unowned = exposure.clone();
    exposure.own(shard(1), Target::of(&scene.shards[0].record), START);
    let reserved = |plan: &Plan| -> Vec<u32> { reserves(plan).iter().map(|&(n, _)| n).collect() };
    scene.advanced.insert(12, Some(START));
    scene.preceded.insert(12, None);
    let opening = plan_exposed(&scene, &bounds, &exposure);
    assert_eq!(opening.shards[0].unit, Unit::Held);
    assert!(reserved(&opening).is_empty(), "{:?}", opening.steps);
    let changed = plan_exposed(&scene, &bounds, &unowned);
    assert_eq!(changed.shards[0].unit, Unit::Absent);
    assert_eq!(reserved(&changed), [2]);
    scene.advanced.insert(12, Some(START - 1));
    let older = plan_exposed(&scene, &bounds, &exposure);
    assert_eq!(older.shards[0].unit, Unit::Absent);
    assert_eq!(reserved(&older), [2]);
}

#[test]
fn a_census_slot_reads_its_host_s_report_against_a_clock_that_opened_behind_the_first_read_of_the_tenure()
 {
    let bounds = bounds_with(|config| config.enroll_inflight_max = 1);
    let mut scene = Scene::standby_needs(2);
    live_attach(&mut scene.shards[0].active, 12, true);
    scene.census = census_of(&[(scene.shards[0].record, 12)]);
    let (read, opened) = (START, START + 5 * S);
    let mut exposure = Exposure::default();
    exposure.own(shard(1), Target::of(&scene.shards[0].record), read);
    exposure.observe(shard(1), false, opened);
    exposure.observe(shard(2), false, opened);
    let designate = Step::Designate {
        shard: shard(1),
        host: host(12),
        target: Target::of(&scene.shards[0].record),
    };
    // The steps of a plan that starts the other shard and takes no step of the slot's: one reservation of shard 2.
    let starts = |plan: &Plan| {
        let reserved: Vec<u32> = reserves(plan).iter().map(|&(n, _)| n).collect();
        (reserved, plan.steps.len())
    };
    scene.advanced.insert(12, Some(opened));
    scene.preceded.insert(12, None);
    let opening = plan_exposed(&scene, &bounds, &exposure);
    assert_eq!(
        (opening.shards[0].unit, &opening.steps[..]),
        (Unit::Held, &[designate][..]),
        "an advance stamped in the survey that opened the clock counts with no answered read ahead of it: the slot \
         holds its unit and takes its designation, and the other shard starts nothing"
    );
    scene.advanced.insert(12, Some(read + 2 * S));
    let between = plan_exposed(&scene, &bounds, &exposure);
    assert_eq!(
        (between.shards[0].unit, starts(&between)),
        (Unit::Absent, (vec![2], 1)),
        "an advance behind the tenure's first read and ahead of the clock's opening is older than the exposure: \
         the slot holds no unit and takes no step, and the other shard starts"
    );
    scene.advanced.insert(12, Some(opened + 2 * S));
    scene.preceded.insert(12, Some(read + 2 * S));
    let unanswered = plan_exposed(&scene, &bounds, &exposure);
    assert_eq!(
        (unanswered.shards[0].unit, starts(&unanswered)),
        (Unit::Absent, (vec![2], 1)),
        "an advance behind the opening whose last answered read lies ahead of the opening is a baseline"
    );
    scene.preceded.insert(12, Some(opened));
    let answered = plan_exposed(&scene, &bounds, &exposure);
    assert_eq!(
        (answered.shards[0].unit, &answered.steps[..]),
        (Unit::Held, &[designate][..]),
        "the same advance behind a read that answered in the survey that opened the clock counts"
    );
}

#[test]
fn a_full_volume_keeps_the_attach_of_a_live_deposed_owner_that_waits_and_ends_that_of_one_that_stopped()
 {
    use crate::failover::serving::State;
    let mut volume = volume_record();
    live_attach(&mut volume, 12, true);
    live_attach(&mut volume, 14, true);
    let mut scene = Scene::new(vec![records(1, OWNER, None, volume)]);
    let shut = (ShardState::Closed, Some(Blocker::AttachClosed));
    let end = |number: u64| Step::End {
        shard: shard(1),
        host: host(number),
        fenced: false,
    };
    let stands = owner_entry(1, |entry| entry.serving = Some(State::Serving)).1;
    scene.reports.get_mut(&12).unwrap().entries.push(stands);
    let waiting = scene.plan();
    assert_eq!(state_of(&waiting, 1), shut);
    assert_eq!(waiting.steps, [end(14)]);
    scene.verdicts.insert(12, HostEvidence::Unknown);
    let stopped = scene.plan();
    assert_eq!(state_of(&stopped, 1), shut);
    assert_eq!(stopped.steps, [end(12)]);
    scene.verdicts.insert(12, HostEvidence::Live);
    scene.reports.get_mut(&12).unwrap().entries.pop();
    scene.advanced.insert(12, Some(START - 1));
    let dated = scene.plan();
    assert_eq!(state_of(&dated, 1), shut);
    assert_eq!(dated.steps, [end(14)]);
    scene.advanced.insert(12, Some(START));
    let counted = scene.plan();
    assert_eq!(reserves(&counted), [(1, 12)]);
    assert!(
        !counted
            .steps
            .iter()
            .any(|step| matches!(step, Step::End { .. })),
        "{:?}",
        counted.steps
    );
}

#[test]
fn a_census_slot_host_that_shows_a_standing_machine_takes_no_attach_record_and_no_attach_request() {
    use crate::failover::serving::State;
    let mut recorded = volume_record();
    live_attach(&mut recorded, 12, false);
    let arms = [
        ("no attach", volume_record(), EnrollPhase::Reserved),
        ("a recorded attach", recorded, EnrollPhase::Recorded),
    ];
    for (arm, active, phase) in arms {
        let mut scene = Scene::new(vec![records(1, OWNER, None, active)]);
        scene.census = census_of(&[(scene.shards[0].record, 12)]);
        let target = Target::of(&scene.shards[0].record);
        let (shard, host) = (shard(1), host(12));
        let step = match phase {
            EnrollPhase::Reserved => Step::RecordAttach {
                shard,
                host,
                target,
            },
            _ => Step::Attach {
                shard,
                host,
                target,
            },
        };
        assert_eq!(scene.plan().steps, [step], "{arm}");
        let enrolling = ShardState::Enrolling {
            need: Need::Standby,
            phase,
            host,
        };
        for state in [State::PreBoundary, State::Recovering, State::Serving] {
            let stands = owner_entry(1, |entry| entry.serving = Some(state)).1;
            scene.reports.get_mut(&12).unwrap().entries.push(stands);
            let plan = scene.plan();
            assert_eq!(plan.steps, [], "{arm}, {state:?}");
            let held = (enrolling, Some(Blocker::NoEligibleHost));
            assert_eq!(state_of(&plan, 1), held, "{arm}, {state:?}");
            let rows = std::mem::replace(&mut scene.volumes, vec![listed(volume(2), &[])]);
            let unlisted = scene.plan();
            assert_eq!(unlisted.steps, [], "{arm}, {state:?}");
            let earlier = (enrolling, Some(Blocker::ControlPlaneUnavailable));
            assert_eq!(
                state_of(&unlisted, 1),
                earlier,
                "{arm}, {state:?}: the blocker of a listing that holds no row of the active volume stands ahead of \
                 the held-back host's"
            );
            scene.volumes = rows;
            scene.reports.get_mut(&12).unwrap().entries.pop();
        }
    }
}

#[test]
fn a_full_volume_ends_no_attach_for_a_census_entry_that_waits_for_an_in_flight_unit() {
    let mut volume = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
    bind(&mut volume, c_host().get());
    bind(&mut volume, 222);
    let mut scene = Scene::new(vec![
        records(1, OWNER, None, volume),
        records(2, OWNER, None, volume_record()),
    ]);
    scene.census = census_of(&[(scene.shards[0].record, 12), (scene.shards[1].record, 13)]);
    let units = [(shard(2), host(13), Target::of(&scene.shards[1].record))];
    let end = Step::End {
        shard: shard(1),
        host: c_host(),
        fenced: false,
    };
    let unit = |plan: &Plan| (plan.shards[0].unit, plan.shards[1].unit);
    let two = bounds_with(|config| config.enroll_inflight_max = 2);
    let roomy = scene.plan_holding(&two, &units);
    assert_eq!(unit(&roomy), (Unit::Held, Unit::Held), "{:?}", roomy.shards);
    assert!(roomy.steps.contains(&end), "{:?}", roomy.steps);
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    let waiting = scene.plan_holding(&one, &units);
    assert_eq!(
        unit(&waiting),
        (Unit::Waiting, Unit::Held),
        "{:?}",
        waiting.shards
    );
    assert!(!waiting.steps.contains(&end), "{:?}", waiting.steps);
}

#[test]
fn a_full_volume_whose_rows_cannot_fill_its_record_ends_no_attach_and_gives_its_slot_no_unit() {
    let third = c_host().get();
    let scene_of = |bound: &[u64]| {
        let mut full = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
        for &number in bound {
            bind(&mut full, number);
        }
        Scene::new(vec![
            records(1, OWNER, None, full),
            records(2, OWNER, None, volume_record()),
        ])
    };
    type Place = fn(&mut Scene);
    let current: Place = |scene| scene.census = census_of(&[(scene.shards[0].record, 12)]);
    let earlier: Place = |scene| {
        scene.census = census_of(&[(scene.shards[0].record, 12)]);
        scene.shards[0].record.attempts += 1;
        let record = scene.shards[0].record;
        scene.shards[0].entries = vec![(record.owner, serves(&record))];
    };
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    let planned = |scene: &Scene| {
        let plan = scene.plan_holding(&one, &counted(&scene.observation()));
        let started: Vec<u32> = reserves(&plan).iter().map(|(shard, _)| *shard).collect();
        (
            state_of(&plan, 1),
            ends(&plan),
            plan.shards[0].unit,
            started,
        )
    };
    let shut = (ShardState::Closed, Some(Blocker::AttachClosed));
    let arms: [(&str, Place); 3] = [
        ("a current entry", current),
        ("no entry", |_| {}),
        ("an entry at an earlier target", earlier),
    ];
    for (arm, place) in arms {
        let mut unfilled = scene_of(&[third]);
        place(&mut unfilled);
        let expected = (shut, vec![], Unit::Absent, vec![2]);
        assert_eq!(planned(&unfilled), expected, "{arm}");
    }
    let mut filled = scene_of(&[third, 222]);
    current(&mut filled);
    let expected = (shut, vec![third], Unit::Held, vec![]);
    assert_eq!(planned(&filled), expected, "control");
}

#[test]
fn a_full_volume_ends_a_live_third_host_without_headroom_for_a_candidate_with_room() {
    let mut volume = lineage(&[(host(12), c_pair()), (host(222), c_pair())]);
    bind(&mut volume, 12);
    bind(&mut volume, 222);
    let mut scene = Scene::new(vec![records(1, OWNER, None, volume)]);
    let cramped = report_of(host(12), Gauge::known(0, 64), Gauge::known(2, 2));
    scene.reports.insert(12, cramped);
    let plan = scene.plan();
    let end = Step::End {
        shard: shard(1),
        host: host(12),
        fenced: false,
    };
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::NoCandidate, Some(Blocker::Headroom))
    );
    assert_eq!(plan.steps, [end]);
    for n in 13..=20 {
        let report = report_of(host(n), Gauge::known(0, 64), Gauge::known(2, 2));
        scene.reports.insert(n, report);
    }
    assert!(scene.plan().steps.is_empty());
}

#[test]
fn a_slot_host_whose_entry_is_gone_records_a_new_attach() {
    let mut scene = Scene::standby_needs(1);
    let mut active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(16), c_pair())])
    };
    bind(&mut active, 16);
    active.pairs.retain(|pair| pair.host != host(16));
    let seq = active.live(host(16)).unwrap();
    let event = active.events.iter_mut().find(|event| event.seq == seq);
    event.unwrap().kind = EventKind::Gone;
    scene.shards[0].active = active;
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    let plan = scene.plan();
    let record = Step::RecordAttach {
        shard: shard(1),
        host: host(16),
        target: Target::of(&scene.shards[0].record),
    };
    assert_eq!(plan.steps, [record]);
    assert_eq!(plan.inflight, 1);
    let at = scene.listing.hosts.iter().position(|e| e.host == host(16));
    scene.listing.hosts[at.unwrap()].state = DirectoryState::Draining;
    let draining = scene.plan();
    assert_eq!(draining.inflight, 0);
    let moved = reserves(&draining);
    assert!(moved.len() == 1 && moved[0].1 != 16, "{:?}", draining.steps);
    for entry in &mut scene.listing.hosts {
        if entry.host != host(OWNER) && entry.host != host(16) {
            entry.state = DirectoryState::Draining;
        }
    }
    let alone = scene.plan();
    let recording = |step: &Step| matches!(step, Step::RecordAttach { .. });
    assert!(!alone.steps.iter().any(recording), "{:?}", alone.steps);
}

#[test]
fn an_ended_role_host_takes_no_detach_or_release_and_a_non_role_twin_does() {
    let scene = |standby: Option<u64>, shown: bool| {
        let mut active = VolumeRecord {
            volume: volume(1),
            ..lineage(&[(host(13), c_pair())])
        };
        bind(&mut active, 13);
        active.pairs.retain(|pair| pair.host != host(13));
        let seq = active.live(host(13)).unwrap();
        let event = active.events.iter_mut().find(|event| event.seq == seq);
        event.unwrap().kind = EventKind::Ended;
        let mut scene = Scene::new(vec![records(1, OWNER, standby, active)]);
        if shown {
            scene.volumes = vec![listed(volume(1), &[13])];
        }
        scene.plan()
    };
    let unwinds = |plan: &Plan| {
        let steps = plan.steps.iter();
        let mine = steps.filter(|step| match step {
            Step::Detach { host: h, .. } | Step::ReleaseAttach { host: h, .. } => *h == host(13),
            _ => false,
        });
        mine.copied().collect::<Vec<Step>>()
    };
    for shown in [true, false] {
        assert!(unwinds(&scene(Some(13), shown)).is_empty(), "{shown}");
    }
    let (shard, host) = (shard(1), host(13));
    assert_eq!(unwinds(&scene(None, true)), [Step::Detach { shard, host }]);
    assert_eq!(
        unwinds(&scene(None, false)),
        [Step::ReleaseAttach { shard, host }]
    );
}

#[test]
fn a_slot_host_ended_or_ending_holds_no_in_flight_unit() {
    let bounds = bounds_with(|c| c.enroll_inflight_max = 1);
    let scene = |kind: Option<EventKind>| {
        let mut scene = Scene::standby_needs(1);
        let mut active = VolumeRecord {
            volume: volume(1),
            ..lineage(&[(host(16), c_pair())])
        };
        bind(&mut active, 16);
        if let Some(kind) = kind {
            active.pairs.retain(|pair| pair.host != host(16));
            let seq = active.live(host(16)).unwrap();
            let event = active.events.iter_mut().find(|event| event.seq == seq);
            event.unwrap().kind = kind;
        } else {
            let at = scene.listing.hosts.iter().position(|e| e.host == host(16));
            scene.listing.hosts[at.unwrap()].state = DirectoryState::Draining;
        }
        scene.shards[0].active = active;
        scene.census = census_of(&[(scene.shards[0].record, 16)]);
        scene
    };
    let ended = scene(Some(EventKind::Ended)).plan_under(&bounds);
    assert_eq!(ended.inflight, 0);
    let moved = reserves(&ended);
    assert!(moved.len() == 1 && moved[0].1 != 16, "{:?}", ended.steps);
    let ending = scene(None).plan_under(&bounds);
    assert_eq!(ending.inflight, 1);
    let end = Step::End {
        shard: shard(1),
        host: host(16),
        fenced: false,
    };
    assert_eq!(ending.steps[0], end);
    let moved = reserves(&ending);
    assert!(moved.len() == 1 && moved[0].1 != 16, "{:?}", ending.steps);
}

/// Shard 1 under `standby`, its census slot naming host 16 at the record's target, where host 16 holds a live,
/// enrolled attach `end_ready` refuses: its entry binds no instance, or with `bound` it binds one and its pair is under
/// a key other than the entry's and no spent key.
fn unendable_slot_scene(standby: Option<u64>, bound: bool) -> Scene {
    let mut active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(16), c_pair())])
    };
    if bound {
        bind(&mut active, 16);
        let seq = active.live(host(16)).unwrap();
        assert_ne!(Some(c_pair().key), attachment_key(seq));
        let pinned = active.pairs.iter_mut().find(|pair| pair.attach == seq);
        pinned.unwrap().pair.key = c_pair().key;
    }
    let mut scene = Scene::new(vec![records(1, OWNER, standby, active)]);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 16)]);
    scene
}

fn drain(scene: &mut Scene, number: u64) {
    let at = (scene.listing.hosts.iter()).position(|entry| entry.host == host(number));
    scene.listing.hosts[at.unwrap()].state = DirectoryState::Draining;
}

/// A draining slot host the record names in no role takes no enrollment step. Where the plan cannot end its live
/// attach, the host has failed for its slot as a lost host has: the slot holds no in-flight unit and the plan reserves
/// it for another host, or for the live named standby alone, with no end of the attach. The same attach leaves an
/// active host its slot and its designation.
#[test]
fn a_draining_slot_host_whose_attach_takes_no_end_yields_its_slot_and_takes_no_step() {
    for bound in [false, true] {
        let mut scene = unendable_slot_scene(None, bound);
        let designate = Step::Designate {
            shard: shard(1),
            host: host(16),
            target: Target::of(&scene.shards[0].record),
        };
        let active = scene.plan();
        assert_eq!(active.steps, [designate], "an active slot host, {bound}");
        assert_eq!(active.inflight, 1);
        drain(&mut scene, 16);
        let plan = scene.plan();
        let moved = reserves(&plan);
        assert!(moved.len() == 1 && moved[0].1 != 16, "{:?}", plan.steps);
        assert_eq!(plan.steps.len(), 1, "{bound}: {:?}", plan.steps);
        assert_eq!(plan.inflight, 0);

        let mut displaced = unendable_slot_scene(Some(13), bound);
        drain(&mut displaced, 16);
        let plan = displaced.plan();
        assert_eq!(reserves(&plan), [(1, 13)], "{bound}: {:?}", plan.steps);
        assert_eq!(plan.steps.len(), 1, "{bound}: {:?}", plan.steps);
        assert!(plan.shards[0].protected);

        let mut stale = unendable_slot_scene(None, bound);
        stale.shards[0].record.attempts = 2;
        drain(&mut stale, 16);
        let plan = stale.plan();
        let moved = reserves(&plan);
        assert!(moved.len() == 1 && moved[0].1 != 16, "{:?}", plan.steps);
        assert_eq!(plan.steps.len(), 1, "{bound}: {:?}", plan.steps);
    }
}

/// A draining slot host whose live entry binds no instance and holds no enrolled pair takes no attach request, and
/// its slot moves to another host. An active host takes the request for the same entry.
#[test]
fn a_draining_slot_host_whose_unbound_entry_holds_no_pair_takes_no_attach_request() {
    let mut scene = unendable_slot_scene(None, false);
    let active = &mut scene.shards[0].active;
    active.pairs.retain(|pair| pair.host != host(16));
    assert_eq!(end_ready(active, host(16)), None);
    let attach = Step::Attach {
        shard: shard(1),
        host: host(16),
        target: Target::of(&scene.shards[0].record),
    };
    let plan = scene.plan();
    assert_eq!(plan.steps, [attach], "an active slot host");
    drain(&mut scene, 16);
    let plan = scene.plan();
    let moved = reserves(&plan);
    assert!(moved.len() == 1 && moved[0].1 != 16, "{:?}", plan.steps);
    assert_eq!(plan.steps.len(), 1, "{:?}", plan.steps);
    assert_eq!(plan.inflight, 0);
}

/// A draining host the record names standby keeps its census slot and its role whatever its attach: with a live
/// entry that binds no instance and holds no enrolled pair, the plan requests its attach and reserves no other
/// host; with no live attach, the slot moves.
#[test]
fn a_draining_named_standby_keeps_the_slot_of_an_attach_that_takes_no_end() {
    let mut scene = Scene::new(vec![reattached(1, 16)]);
    assert_eq!(end_ready(&scene.shards[0].active, host(16)), None);
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    drain(&mut scene, 16);
    let attach = Step::Attach {
        shard: shard(1),
        host: host(16),
        target: Target::of(&scene.shards[0].record),
    };
    let plan = scene.plan();
    assert_eq!(plan.steps, [attach]);
    assert_eq!(plan.inflight, 1);

    let active = &mut scene.shards[0].active;
    let seq = active.live(host(16)).unwrap();
    let event = active.events.iter_mut().find(|event| event.seq == seq);
    event.unwrap().kind = EventKind::Gone;
    let plan = scene.plan();
    let moved = reserves(&plan);
    assert!(moved.len() == 1 && moved[0].1 != 16, "{:?}", plan.steps);
    assert_eq!(plan.inflight, 0);
}

#[test]
fn the_state_precedence_takes_the_first_state_that_holds() {
    let counts = core::cell::RefCell::new(Vec::new());
    let with = |change: &dyn Fn(&mut ShardRecords)| {
        let mut scene = Scene::standby_needs(1);
        change(&mut scene.shards[0]);
        let plan = scene.plan();
        let replace = Step::Replace {
            shard: shard(1),
            target: Target::of(&scene.shards[0].record),
            host: None,
        };
        assert!(plan.steps.iter().all(|step| *step == replace), "{plan:?}");
        counts.borrow_mut().push(plan.steps.len());
        state_of(&plan, 1)
    };
    let lost = |records: &mut ShardRecords| records.judgement.health = Some(Health::Lost);
    let impaired = |records: &mut ShardRecords| records.judgement.health = Some(Health::Impaired);
    let flip = |records: &mut ShardRecords| {
        records.entries = vec![owner_entry(1, |entry| entry.flip = true)];
    };
    let open = ShardState::Replacing {
        phase: crate::failover::loss::Phase::Open,
    };
    let initial = |records: &mut ShardRecords| records.record.attempts = 0;
    assert_eq!(with(&initial), (ShardState::Initial, None));
    assert_eq!(
        with(&|records| {
            initial(records);
            lost(records);
        }),
        (open, None)
    );
    assert_eq!(
        with(&|records| {
            flip(records);
            impaired(records);
        }),
        (
            ShardState::RetirementRequested,
            Some(Blocker::RetirementRequested)
        )
    );
    let held = |records: &mut ShardRecords| {
        records.receipt = Some(crate::failover::loss::Receipt {
            held: true,
            ..receipt()
        });
    };
    let unheld = |records: &mut ShardRecords| records.receipt = Some(receipt());
    let later: [&dyn Fn(&mut ShardRecords); 2] = [&held, &unheld];
    for receipt_of in later {
        assert_eq!(
            with(&|records| {
                flip(records);
                receipt_of(records);
            }),
            (
                ShardState::RetirementRequested,
                Some(Blocker::RetirementRequested)
            )
        );
    }
    assert_eq!(
        with(&|records| {
            held(records);
            lost(records);
        }),
        (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold))
    );
    assert_eq!(
        with(&|records| {
            records.receipt = Some(receipt());
            impaired(records);
        }),
        (open, None)
    );
    assert_eq!(
        with(&|records| {
            let mut current = receipt();
            current.request.generation = records.record.generation;
            records.receipt = Some(current);
            impaired(records);
        }),
        (ShardState::VolumeImpaired, Some(Blocker::VolumeImpaired))
    );
    let exhausted = |records: &mut ShardRecords| {
        records.record.generation = ShardGeneration::new(u64::from(u32::MAX) - 1).unwrap();
        lost(records);
    };
    let correlated = |records: &mut ShardRecords, confirmed: bool| {
        exhausted(records);
        let judged = &mut records.judgement;
        (judged.streak, judged.complete) = (0, false);
        (judged.others, judged.confirmed) = (1, confirmed);
    };
    let spent = (
        ShardState::ReplacementExhausted,
        Some(Blocker::ReplacementExhausted),
    );
    assert_eq!(
        with(&|records| {
            records.record.generation = ShardGeneration::new(u64::from(u32::MAX) - 2).unwrap();
            lost(records);
        }),
        (open, None),
        "the generation below the last still takes a replacement"
    );
    assert_eq!(with(&exhausted), spent);
    assert_eq!(
        with(&|records| correlated(records, true)),
        spent,
        "a confirmed loss beside another impaired volume at the last generation"
    );
    assert_eq!(
        with(&|records| correlated(records, false)),
        (ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed)),
        "the same loss at the last generation before its confirmation"
    );
    assert_eq!(
        with(&|records| {
            exhausted(records);
            (records.judgement.others, records.judgement.confirmed) = (1, false);
        }),
        (ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed)),
        "the unconfirmed loss on a complete view of a full run"
    );
    assert_eq!(
        with(&|records| {
            records.record.standby = Some(host(12));
            impaired(records);
        }),
        (ShardState::VolumeImpaired, Some(Blocker::VolumeImpaired))
    );
    assert_eq!(
        *counts.borrow(),
        [0, 1, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0],
        "a replace step for the lost volume with no receipt and for the open receipt alone"
    );
}

#[test]
fn a_lone_candidate_whose_held_report_reads_unhealthy_takes_no_reservation() {
    let planned = |count: u32| {
        let mut scene = only(12);
        let mut sealed = plenty(12);
        sealed.host.health = Some(crate::failover::report::Health::Unhealthy);
        scene.reports.insert(12, sealed);
        let mut observation = scene.observation();
        let hosts = &mut observation.zone.as_mut().unwrap().hosts;
        let twelve = hosts.iter_mut().find(|view| view.entry.host == host(12));
        twelve.unwrap().unhealthy = count;
        plan_with(&observation, &bounds_with(|_| {}))
    };
    assert_eq!(reserves(&planned(0)), [(1, 12)]);
    let none = (ShardState::NoCandidate, Some(Blocker::NoEligibleHost));
    for count in [1, 3] {
        let held = planned(count);
        assert_eq!(reserves(&held), [], "count {count}");
        assert_eq!(state_of(&held, 1), none, "count {count}");
    }
}

#[test]
fn a_census_entry_host_at_the_unhealthy_count_fails_for_its_slot_and_gets_no_capacity_end() {
    let at_count = |scene: &Scene, count: u32, bounds: &ZoneBounds| {
        let mut observation = scene.observation();
        let hosts = &mut observation.zone.as_mut().unwrap().hosts;
        let twelve = hosts.iter_mut().find(|view| view.entry.host == host(12));
        twelve.unwrap().unhealthy = count;
        plan_with(&observation, bounds)
    };
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    let mut scene = Scene::new(vec![
        records(1, OWNER, None, volume_record()),
        records(2, OWNER, None, volume_record()),
    ]);
    scene.census = census_of(&[(scene.shards[0].record, 12)]);
    let below = at_count(&scene, 2, &one);
    assert_eq!((below.inflight, reserves(&below)), (1, vec![]));
    let held = at_count(&scene, 3, &one);
    assert_eq!(held.inflight, 0);
    let [(1, other)] = reserves(&held)[..] else {
        panic!("{:?}", held.steps);
    };
    assert_ne!(other, 12);
    let (state, blocker) = state_of(&held, 1);
    let starts = matches!(
        state,
        ShardState::Enrolling { phase: EnrollPhase::Unreserved, host: named, .. } if named == host(other)
    );
    assert!(starts && blocker.is_none(), "{state:?} {blocker:?}");

    let mut volume = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
    bind(&mut volume, c_host().get());
    bind(&mut volume, 222);
    let mut slotted = Scene::new(vec![records(1, OWNER, None, volume)]);
    slotted.census = census_of(&[(slotted.shards[0].record, 12)]);
    let listed = |entry: &HostEntry| [OWNER, 12].contains(&entry.host.get());
    slotted.listing.hosts.retain(listed);
    let bounds = bounds_with(|_| {});
    let end = Step::End {
        shard: shard(1),
        host: c_host(),
        fenced: false,
    };
    assert_eq!(at_count(&slotted, 2, &bounds).steps, [end]);
    let kept = at_count(&slotted, 3, &bounds);
    assert_eq!(kept.steps, []);
    let none = (ShardState::NoCandidate, Some(Blocker::NoEligibleHost));
    assert_eq!(state_of(&kept, 1), none);
}

#[test]
fn a_host_whose_report_states_a_refused_local_check_takes_no_reservation_and_fails_for_its_slot() {
    use crate::failover::report::{RecordedRole, Recovery};
    let stated = |shard: u32, volume: VolumeId| VolumeEntry {
        role: Some(RecordedRole::Unrecorded),
        tenure: None,
        recovery: Recovery::LOCAL_REFUSED,
        ..wait_entry(shard, volume)
    };
    assert!(stated(1, volume(1)).local_refused());
    let planned = |alone: bool, slotted: bool, entries: Vec<VolumeEntry>| {
        let mut scene = live_on_12(1, Gauge::known(0, 4), entries);
        if !alone {
            scene.listing.hosts = hosts();
        }
        if slotted {
            scene.census = census_of(&[(scene.shards[0].record, 12)]);
        }
        scene.plan()
    };
    let none = (ShardState::NoCandidate, Some(Blocker::NoEligibleHost));
    let designate = |plan: &Plan| {
        let named =
            |step: &Step| matches!(step, Step::Designate { host: named, .. } if *named == host(12));
        plan.steps.iter().any(named)
    };
    for slotted in [false, true] {
        let elsewhere = [
            vec![],
            vec![stated(1, volume(9))],
            vec![stated(2, volume(1))],
        ];
        for entries in elsewhere {
            let plan = planned(false, slotted, entries);
            let taken = match slotted {
                true => designate(&plan),
                false => reserves(&plan) == [(1, 12)],
            };
            assert!(taken, "census entry {slotted}: {:?}", plan.steps);
        }
        let beside = planned(false, slotted, vec![stated(1, volume(1))]);
        let [(1, other)] = reserves(&beside)[..] else {
            panic!("census entry {slotted}: {:?}", beside.steps);
        };
        assert!(other != 12 && !designate(&beside), "census entry {slotted}");
        let alone = planned(true, slotted, vec![stated(1, volume(1))]);
        assert_eq!((&alone.steps[..], state_of(&alone, 1)), (&[][..], none));
    }
}

#[test]
fn a_named_standby_whose_pair_is_unenrolled_keeps_its_enrollment_at_the_unhealthy_count() {
    let at_count = |scene: &Scene, count: u32| {
        let mut observation = scene.observation();
        let hosts = &mut observation.zone.as_mut().unwrap().hosts;
        let named = hosts.iter_mut().find(|view| view.entry.host == host(16));
        named.unwrap().unhealthy = count;
        plan_with(&observation, &bounds_with(|_| {}))
    };
    let mut active = volume_record();
    live_attach(&mut active, 16, false);
    let mut slotted = Scene::new(vec![records(1, OWNER, Some(16), active.clone())]);
    slotted.census = census_of(&[(slotted.shards[0].record, 16)]);
    let attached = listed_live(Scene::new(vec![records(1, OWNER, Some(16), active)]));
    let target = Target::of(&slotted.shards[0].record);
    let (shard, host) = (shard(1), host(16));
    let attach = Step::Attach {
        shard,
        host,
        target,
    };
    let reserve = Step::Reserve {
        shard,
        host,
        target,
    };
    for (scene, step, inflight) in [(&slotted, attach, 1), (&attached, reserve, 0)] {
        for count in [0, 3, 9] {
            let plan = at_count(scene, count);
            assert_eq!((&plan.steps[..], plan.inflight), (&[step][..], inflight));
            assert_eq!(state_of(&plan, 1).1, None, "{step:?} at count {count}");
        }
    }
}

#[test]
fn each_remaining_candidate_filter_excludes_its_host() {
    let blocker = |scene: &Scene| state_of(&scene.plan(), 1);
    let none = |blocker| (ShardState::NoCandidate, Some(blocker));
    assert_eq!(reserves(&only(12).plan()), [(1, 12)]);
    let mut draining = only(12);
    let twelve = draining
        .listing
        .hosts
        .iter_mut()
        .find(|e| e.host == host(12));
    twelve.unwrap().state = DirectoryState::Draining;
    assert_eq!(blocker(&draining), none(Blocker::NoEligibleHost));
    for verdict in [
        HostEvidence::Conflict,
        HostEvidence::Lost,
        HostEvidence::Unknown,
    ] {
        let mut scene = only(12);
        scene.verdicts.insert(12, verdict);
        assert_eq!(
            blocker(&scene),
            none(Blocker::NoEligibleHost),
            "{verdict:?}"
        );
    }
    let mut silent = only(12);
    silent.reports.remove(&12);
    assert_eq!(blocker(&silent), none(Blocker::Headroom));
    let mut recovery = only(12);
    let unavailable = report_of(host(12), Gauge::known(0, 64), Gauge::Unavailable);
    recovery.reports.insert(12, unavailable);
    assert_eq!(blocker(&recovery), none(Blocker::Headroom));
    let tight = report_of(host(12), Gauge::known(1, 2), Gauge::known(0, 2));
    let mut free = only(12);
    free.reports.insert(12, tight.clone());
    assert_eq!(reserves(&free.plan()), [(1, 12)]);
    let mut pending = only(12);
    pending.reports.insert(12, tight.clone());
    pending.census = census_of(&[(shard_record(2, OWNER, None), 12)]);
    assert_eq!(blocker(&pending), none(Blocker::Headroom));
    let mut live = only(12);
    live.reports.insert(
        12,
        report_of(host(12), Gauge::known(2, 2), Gauge::known(0, 2)),
    );
    live.shards[0].active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(12), c_pair())])
    };
    assert_eq!(reserves(&live.plan()), [(1, 12)]);
}

#[test]
fn candidates_rank_by_census_entries_then_free_recovery_slots() {
    let three = || {
        let mut scene = Scene::standby_needs(1);
        scene
            .listing
            .hosts
            .retain(|entry| [OWNER, 12, 18].contains(&entry.host.get()));
        scene
    };
    let mut entries = three();
    entries.census = census_of(&[(shard_record(2, OWNER, None), 12)]);
    assert_eq!(reserves(&entries.plan()), [(1, 18)]);
    let mut recovery = three();
    let roomier = report_of(host(18), Gauge::known(0, 64), Gauge::known(0, 4));
    recovery.reports.insert(18, roomier);
    assert_eq!(reserves(&recovery.plan()), [(1, 18)]);
    // Fewer census entries outrank more free recovery slots.
    let mut both = three();
    both.census = census_of(&[(shard_record(2, OWNER, None), 12)]);
    let roomier = report_of(host(12), Gauge::known(0, 64), Gauge::known(0, 4));
    both.reports.insert(12, roomier);
    assert_eq!(reserves(&both.plan()), [(1, 18)]);
    // The rank reads the free slots: the limit less the slots in use.
    let mut used = three();
    let larger = report_of(host(12), Gauge::known(0, 64), Gauge::known(3, 4));
    used.reports.insert(12, larger);
    assert_eq!(reserves(&used.plan()), [(1, 18)]);
    // A reservation this plan made counts as an entry of its host when the next start ranks its candidates.
    let mut pair = three();
    pair.shards.push(records(2, OWNER, None, volume_record()));
    pair.listing.shards.push(shard_entry(2));
    pair.volumes.push(listed(volume(2), &[]));
    assert_eq!(reserves(&pair.plan()), [(1, 12), (2, 18)]);
}

#[test]
fn new_reservations_prefer_the_owner_with_more_shards_without_a_standby() {
    let scene = Scene::new(vec![
        records(1, 14, None, volume_record()),
        records(2, OWNER, None, volume_record()),
        records(3, OWNER, None, volume_record()),
    ]);
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    let reserved: Vec<u32> = (reserves(&scene.plan_under(&one)).iter())
        .map(|(shard, _)| *shard)
        .collect();
    assert_eq!(reserved, [2]);
    // The count covers an owner's shards without a live named standby past `E = 0`: shards 4 and 5 name a live
    // standby and shards 6 and 7 are at `E = 0`, so host 14 still counts one.
    let mut shards = scene.shards.clone();
    shards.extend((4..=5).map(|n| records(n, 14, Some(12), volume_record())));
    shards.extend((6..=7).map(|n| records(n, 14, None, volume_record())));
    for records in &mut shards[5..] {
        records.record.attempts = 0;
    }
    let scene = Scene::new(shards);
    let reserved: Vec<u32> = (reserves(&scene.plan_under(&one)).iter())
        .map(|(shard, _)| *shard)
        .collect();
    assert_eq!(reserved, [2]);
}

#[test]
fn every_planned_step_carries_its_shard_record_target() {
    let mut scene = hold_scene(0);
    scene.shards[0].record.generation = ShardGeneration::new(7).unwrap();
    scene.shards[0].record.attempts = 3;
    let plan = scene.plan();
    let fresh = Target {
        generation: ShardGeneration::new(7).unwrap(),
        owner: host(OWNER),
        attempts: 3,
    };
    let enrolled = Target {
        generation: record().generation,
        owner: host(OWNER),
        attempts: 1,
    };
    assert!(plan.steps.iter().any(|step| matches!(
        *step,
        Step::Reserve { shard: at, target, .. } if at == shard(1) && target == fresh
    )));
    let designate = Step::Designate {
        shard: shard(2),
        host: c_host(),
        target: enrolled,
    };
    assert!(plan.steps.contains(&designate));
    let attach = Step::Attach {
        shard: shard(3),
        host: c_host(),
        target: enrolled,
    };
    let record_attach = Step::RecordAttach {
        shard: shard(4),
        host: host(12),
        target: enrolled,
    };
    assert!(plan.steps.contains(&attach) && plan.steps.contains(&record_attach));
    let mut stale = Scene::standby_needs(1);
    stale.shards[0].record.generation = ShardGeneration::new(7).unwrap();
    let older = stale.shards[0].record;
    stale.census = census_of(&[(older, 16)]);
    stale.shards[0].record.attempts = 3;
    let plan = stale.plan();
    let current = Target {
        generation: ShardGeneration::new(7).unwrap(),
        owner: host(OWNER),
        attempts: 3,
    };
    let reserve = Step::Reserve {
        shard: shard(1),
        host: host(16),
        target: current,
    };
    let record_attach = Step::RecordAttach {
        shard: shard(1),
        host: host(16),
        target: current,
    };
    assert_eq!(plan.steps, [reserve, record_attach]);
    assert_eq!(plan.shards[0].target, Some(Target::of(&older)));
    stale.verdicts.insert(OWNER, HostEvidence::Lost);
    let plan = stale.plan();
    let need = Need::Fresh;
    assert!(
        matches!(plan.shards[0].state, ShardState::Enrolling { need: held, .. } if held == need),
        "{:?}",
        plan.shards[0]
    );
    assert_eq!(plan.steps, [reserve]);
    stale.verdicts.insert(OWNER, HostEvidence::Live);
    stale.shards[0].record.generation = ShardGeneration::new(8).unwrap();
    let reserve = Step::Reserve {
        shard: shard(1),
        host: host(16),
        target: Target::of(&stale.shards[0].record),
    };
    assert_eq!(stale.plan().steps, [reserve]);
    let former = ShardRecord {
        owner: host(13),
        attempts: 1,
        ..stale.shards[0].record
    };
    stale.census = census_of(&[(former, 16)]);
    assert_eq!(stale.plan().steps, [reserve], "a slot of another owner");
}

#[test]
fn the_operator_hold_stops_the_attach_request_behind_a_reservation_at_a_later_attempt() {
    let mut scene = hold_scene(0);
    for held in &mut scene.shards[1..] {
        held.record.attempts = 2;
    }
    scene.listing.zone_hold = true;
    let plan = scene.plan();
    assert!(plan.holds.operator && !plan.holds.zone_host);
    let target = Target {
        generation: record().generation,
        owner: host(OWNER),
        attempts: 2,
    };
    let c = c_host();
    let reserve = |number: u32| Step::Reserve {
        shard: shard(number),
        host: c,
        target,
    };
    let designate = Step::Designate {
        shard: shard(2),
        host: c,
        target,
    };
    assert_eq!(
        plan.steps,
        [reserve(2), designate, reserve(3)],
        "{:?}",
        plan.steps
    );
}

#[test]
fn each_reservation_at_a_later_attempt_stands_ahead_of_every_step_that_follows_one() {
    let mut scene = hold_scene(0);
    for held in &mut scene.shards[1..] {
        held.record.attempts = 2;
    }
    let plan = scene.plan();
    let target = Target {
        generation: record().generation,
        owner: host(OWNER),
        attempts: 2,
    };
    let reserve = |number: u32, host: Host| Step::Reserve {
        shard: shard(number),
        host,
        target,
    };
    let c = c_host();
    let expected = [
        reserve(2, c),
        reserve(3, c),
        reserve(4, host(12)),
        Step::Designate {
            shard: shard(2),
            host: c,
            target,
        },
        Step::Attach {
            shard: shard(3),
            host: c,
            target,
        },
        Step::RecordAttach {
            shard: shard(4),
            host: host(12),
            target,
        },
    ];
    assert_eq!(plan.steps[..6], expected, "{:?}", plan.steps);
    assert_eq!(plan.steps.len(), 7, "{:?}", plan.steps);
    assert!(matches!(plan.steps[6], Step::Reserve { shard: at, .. } if at == shard(1)));
}

#[test]
fn the_operator_hold_keeps_designations_and_withholds_attaches() {
    let kinds = |plan: &Plan| {
        let kind = |step: &Step| match step {
            Step::Reserve { .. } => "reserve",
            Step::RecordAttach { .. } => "record",
            Step::Attach { .. } => "attach",
            Step::Designate { .. } => "designate",
            Step::Release { .. } => "release",
            Step::End { .. } | Step::Detach { .. } | Step::ReleaseAttach { .. } => "reclaim",
            Step::Replace { .. } => "replace",
        };
        let mut kinds: Vec<(u32, &str)> = (plan.steps.iter())
            .map(|step| (step.shard().get(), kind(step)))
            .collect();
        kinds.sort();
        kinds
    };
    let open = hold_scene(0).plan();
    assert_eq!(
        kinds(&open),
        [
            (1, "reserve"),
            (2, "designate"),
            (3, "attach"),
            (4, "record")
        ]
    );
    let order: Vec<u32> = open.steps.iter().map(|step| step.shard().get()).collect();
    assert_eq!(order, [2, 3, 4, 1]);
    let mut live = hold_scene(0);
    live.shards[0].active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(12), c_pair())])
    };
    live.listing.zone_hold = true;
    assert!(reserves(&live.plan()).contains(&(1, 12)));
    let mut held = hold_scene(0);
    held.listing.zone_hold = true;
    let plan = held.plan();
    assert!(plan.holds.operator && !plan.holds.zone_host);
    assert_eq!(kinds(&plan), [(2, "designate")]);
    let bounds = bounds_with(|_| {});
    let warming = plan_at(&held.observation(), &bounds, START, &BTreeMap::new(), true);
    assert!(warming.steps.is_empty());
}

#[test]
fn the_start_window_withholds_new_starts_until_earlier_ones_expire() {
    let mut scene = Scene::standby_needs(20);
    scene.listing.host_roles_max = 64;
    let bounds = bounds_with(|config| {
        config.enroll_inflight_max = 64;
        config.standbys_per_host_max = 64;
    });
    let window = bounds.config().attach_window_us;
    let first = scene.plan_under(&bounds);
    assert_eq!(reserves(&first).len(), 16);
    let starts: BTreeMap<_, _> = first.starts.iter().map(|&start| (start, START)).collect();
    let slots: Vec<_> = (reserves(&first).iter())
        .map(|&(n, at)| (scene.shards[n as usize - 1].record, at))
        .collect();
    scene.census = census_of(&slots);
    let shards = |now_us| {
        let plan = plan_at(&scene.observation(), &bounds, now_us, &starts, false);
        reserves(&plan)
            .iter()
            .map(|(shard, _)| *shard)
            .collect::<Vec<u32>>()
    };
    assert!(shards(START + window - 1).is_empty());
    assert_eq!(shards(START + window), [17, 18, 19, 20]);
}

#[test]
fn completed_enrollments_hold_no_in_flight_slot() {
    let enrolled = || lineage(&[(host(12), c_pair())]);
    let mut shards: Vec<ShardRecords> = (1..=4)
        .map(|n| records(n, OWNER, Some(12), enrolled()))
        .collect();
    shards.push(records(5, OWNER, None, volume_record()));
    let mut scene = Scene::new(shards);
    let slots: Vec<_> = scene.shards[..4].iter().map(|r| (r.record, 12)).collect();
    scene.census = census_of(&slots);
    let plan = scene.plan();
    assert_eq!(plan.inflight, 0);
    let reserved: Vec<u32> = reserves(&plan).iter().map(|(shard, _)| *shard).collect();
    assert_eq!(reserved, [5]);
    assert!(releases(&plan).is_empty());
    assert_eq!(state_of(&plan, 1), (ShardState::Protected, None));
    // A record that names its standby keeps its census entry at a stale target too (CENSUS-COVERS).
    for records in &mut scene.shards[..4] {
        records.record.attempts = 2;
    }
    let plan = scene.plan();
    assert_eq!(plan.inflight, 0);
    assert!(releases(&plan).is_empty());
    assert_eq!(state_of(&plan, 1), (ShardState::Protected, None));
}

/// Surveys every tick from `START` and returns the first survey outside warm-up with its time. Warm-up ends within
/// 16 ticks under the fixture's bounds.
fn warmed(fixture: &mut Fixture) -> (Survey, u64) {
    let ticks = (0..16).map(|step| START + step * 10 * S);
    let mut surveys = ticks.map(|now| (surveyed(fixture, now), now));
    let ended = surveys.find(|(survey, _)| !survey.plan().holds.warm_up);
    ended.expect("warm-up ends within 16 ticks")
}

/// Publishes a fresh report without entries from every host, then surveys once at `now_us`.
pub(super) fn surveyed(fixture: &mut Fixture, now_us: u64) -> Survey {
    for number in 1..=fixture.hosts {
        fixture.publish(number, &[]);
    }
    fixture
        .zone
        .survey(Ok(fixture.directory()), &mut fixture.world, now_us)
}

#[test]
fn the_exposure_clock_follows_the_survey_and_the_directory() {
    let mut fixture = roomy_fixture(6, 2);
    assert_eq!(fixture.zone.deadline(), None);
    surveyed(&mut fixture, START);
    let tick = fixture.zone.bounds.config().tick_us;
    assert_eq!(fixture.zone.deadline(), Some(START + tick));
    surveyed(&mut fixture, START + 50 * S);
    let exposure = |fixture: &Fixture, n, now_us| fixture.zone.survey.exposure.of(shard(n), now_us);
    assert_eq!(exposure(&fixture, 1, START + 50 * S), Some(50 * S));
    let original = fixture.listing.clone().unwrap();
    let mut dropped = original.clone();
    dropped.version = 2;
    dropped.shards.retain(|entry| entry.shard != shard(2));
    fixture.listing = Some(dropped);
    surveyed(&mut fixture, START + 60 * S);
    assert_eq!(exposure(&fixture, 2, START + 60 * S), None);
    assert_eq!(exposure(&fixture, 1, START + 60 * S), Some(60 * S));
    let mut relisted = original.clone();
    relisted.version = 3;
    fixture.listing = Some(relisted);
    surveyed(&mut fixture, START + 70 * S);
    assert_eq!(exposure(&fixture, 2, START + 70 * S), Some(0));
    let mut observed = original.clone();
    observed.version = 4;
    observed.shards.retain(|entry| entry.shard != shard(2));
    fixture.listing = Some(observed);
    let directory = fixture.directory();
    (fixture.zone).observe(Ok(directory), &mut fixture.world, START + 72 * S);
    let mut back = original;
    back.version = 5;
    fixture.listing = Some(back);
    surveyed(&mut fixture, START + 75 * S);
    assert_eq!(exposure(&fixture, 2, START + 75 * S), Some(0));
    let unreachable = crate::failover::zone_loop::sources::Unreachable;
    (fixture.zone).survey(Err(unreachable), &mut fixture.world, START + 80 * S);
    assert_eq!(exposure(&fixture, 1, START + 80 * S), Some(80 * S));
    assert_eq!(fixture.zone.deadline(), Some(START + 80 * S + tick));
    let mut owner = Client::open(fixture.store.clone(), MemLog::default()).unwrap();
    let read = owner.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    let standby = host(4);
    owner
        .designate(&read, Target::of(read.value()), standby)
        .unwrap();
    surveyed(&mut fixture, START + 90 * S);
    assert_eq!(exposure(&fixture, 1, START + 90 * S), Some(90 * S));
    let active = read.value().active;
    let held = owner.read::<VolumeRecord>(Key::Volume(active)).unwrap();
    let mut attached = held.value().clone();
    attached.push(EventKind::Attach, standby, ERA).unwrap();
    enrolled(&mut attached, standby);
    owner.replace(&held, attached).unwrap();
    fixture.world.attach(active, instance(standby.get()));
    surveyed(&mut fixture, START + 95 * S);
    assert_eq!(exposure(&fixture, 1, START + 95 * S), None);
    let mut retired = fixture.listing.clone().unwrap();
    retired.version = 6;
    let entry = retired.hosts.iter_mut().find(|entry| entry.host == standby);
    entry.unwrap().state = DirectoryState::Retired;
    fixture.listing = Some(retired);
    surveyed(&mut fixture, START + 100 * S);
    assert_eq!(exposure(&fixture, 1, START + 100 * S), Some(0));
}

/// A survey at +10 s that reads the shard `Protected` closes its clock, so the survey at +20 s after the standby
/// retires reads `Some(0)`; a call of `observe` alone at +10 s that reads the standby live leaves the clock open, and
/// the survey at +20 s reads the age from the clock's first survey.
#[test]
fn only_a_survey_closes_an_open_exposure_clock() {
    for sampled in [true, false] {
        let mut fixture = roomy_fixture(4, 1);
        warm(&mut fixture, 1);
        let standby = host(3);
        designate_attached(&mut fixture, 1, standby);
        if sampled {
            let protected = surveyed(&mut fixture, START + 10 * S).status().clone();
            assert_eq!(protected.shards[0].state, ShardState::Protected);
            assert_eq!(protected.shards[0].exposure_us, None);
        } else {
            for number in 1..=fixture.hosts {
                fixture.publish(number, &[]);
            }
            let observation = fixture.observe(START + 10 * S);
            let hosts = &observation.zone.as_ref().unwrap().hosts;
            let named = hosts.iter().find(|view| view.entry.host == standby);
            assert_eq!(named.unwrap().verdict, HostEvidence::Live);
        }
        let mut retired = fixture.listing.clone().unwrap();
        retired.version = 2;
        let entry = retired.hosts.iter_mut().find(|entry| entry.host == standby);
        entry.unwrap().state = DirectoryState::Retired;
        fixture.listing = Some(retired);
        let exposed = surveyed(&mut fixture, START + 20 * S).status().clone();
        let age = if sampled { 0 } else { 20 * S };
        assert_eq!(
            exposed.shards[0].exposure_us,
            Some(age),
            "sampled by a survey: {sampled}"
        );
    }
}

/// Warm-up needs one complete observation of each source: while any one source stays incomplete past the settle
/// time the plan stays empty, and the first tick that completes it ends warm-up.
#[test]
fn warm_up_waits_for_a_complete_observation_of_each_source() {
    let config = roomy_fixture(6, 2).zone.bounds.config().clone();
    let settle = (2 * config.report_period_us).max(config.attach_settle_us);
    let ticks = settle / (10 * S) + 3;
    for source in ["reports", "instances", "volumes", "store"] {
        let mut fixture = roomy_fixture(6, 2);
        let fault = |fixture: &mut Fixture, on: bool| match source {
            "reports" if on => drop(fixture.world.faults.reports.insert(host(1))),
            "reports" => fixture.world.faults.reports.clear(),
            "instances" => fixture.world.faults.instances = on,
            "volumes" => fixture.world.faults.volumes = on,
            _ if on => (fixture.store).schedule(crate::storage::store::sim::Arm::Unavailable),
            _ => {}
        };
        for tick in 0..ticks {
            fault(&mut fixture, true);
            let survey = surveyed(&mut fixture, START + tick * 10 * S);
            assert!(survey.plan().holds.warm_up, "{source} at tick {tick}");
            assert!(survey.plan().steps.is_empty(), "{source} at tick {tick}");
        }
        fault(&mut fixture, false);
        let survey = surveyed(&mut fixture, START + ticks * 10 * S);
        assert!(!survey.plan().holds.warm_up, "{source}");
        assert!(!reserves(survey.plan()).is_empty(), "{source}");
    }
}

/// A start the plan keeps planning holds the stamp of its first admission until its window ends, and is stamped
/// again at the tick that admits it anew, so each of its windows admits it once.
#[test]
fn a_pending_start_keeps_its_stamp_for_one_window_and_is_stamped_again_after_it() {
    let window = roomy_fixture(1, 1).zone.bounds.config().attach_window_us;
    let pending_through = |last: u64| {
        let mut fixture = roomy_fixture(8, 20);
        let mut listing = fixture.listing.clone().unwrap();
        listing.host_roles_max = 64;
        fixture.listing = Some(listing.clone());
        fixture.zone.bounds = bounds_with(|config| {
            config.enroll_inflight_max = 64;
            config.standbys_per_host_max = 64;
        });
        let (first, started) = warmed(&mut fixture);
        let batch: BTreeSet<Shard> = (first.plan().starts.iter())
            .map(|&(shard, ..)| shard)
            .collect();
        assert_eq!(batch.len(), 16);
        for now in (started + 10 * S..=started + last).step_by(10 * S as usize) {
            let planned: BTreeSet<Shard> = (surveyed(&mut fixture, now).plan().starts.iter())
                .map(|&(shard, ..)| shard)
                .collect();
            assert_eq!(planned, batch, "at {now}");
        }
        let mut rest = listing;
        rest.version = 2;
        rest.shards.retain(|entry| !batch.contains(&entry.shard));
        fixture.listing = Some(rest);
        (fixture, started)
    };
    let (mut fixture, started) = pending_through(window - 10 * S);
    let opened = surveyed(&mut fixture, started + window);
    assert_eq!(reserves(opened.plan()).len(), 4);
    let (mut fixture, started) = pending_through(window);
    let held = surveyed(&mut fixture, started + window + 10 * S);
    assert!(reserves(held.plan()).is_empty());
    let opened = surveyed(&mut fixture, started + 2 * window);
    assert_eq!(reserves(opened.plan()).len(), 4);
}

#[test]
fn warm_up_lasts_until_every_source_completes_after_the_settle_time() {
    let mut fixture = roomy_fixture(6, 2);
    let config = fixture.zone.bounds.config().clone();
    let settle = (2 * config.report_period_us).max(config.attach_settle_us);
    fixture.world.faults.volumes = true;
    let ticks = settle / (10 * S) + 3;
    for tick in 0..ticks {
        let survey = surveyed(&mut fixture, START + tick * 10 * S);
        assert!(survey.plan().holds.warm_up, "tick {tick}");
        assert!(survey.plan().steps.is_empty(), "tick {tick}");
    }
    fixture.world.faults.volumes = false;
    let survey = surveyed(&mut fixture, START + ticks * 10 * S);
    assert!(!survey.plan().holds.warm_up);
    assert!(!reserves(survey.plan()).is_empty());
    fixture.world.faults.volumes = true;
    let refaulted = surveyed(&mut fixture, START + (ticks + 1) * 10 * S);
    assert!(!refaulted.plan().holds.warm_up);
    fixture.world.faults.volumes = false;
    let mut fresh = roomy_fixture(6, 2);
    assert!(surveyed(&mut fresh, START).plan().holds.warm_up);
    assert!(
        surveyed(&mut fresh, START + settle - 1)
            .plan()
            .holds
            .warm_up
    );
    assert!(!surveyed(&mut fresh, START + settle).plan().holds.warm_up);
}

/// The store answers each read of the one shard, and the volume record of its spare is absent on the first ticks.
/// The active volume's record binds an instance of no directory host.
#[test]
fn warm_up_lasts_over_a_foreign_active_volume_whose_spare_has_no_record_on_the_first_ticks() {
    let mut fixture = roomy_fixture(6, 1);
    let mut client = Client::open(fixture.store.clone(), MemLog::default()).unwrap();
    let read = client.read::<VolumeRecord>(Key::Volume(volume(1)));
    let read = read.unwrap();
    let mut active = read.value().clone();
    active.events.last_mut().unwrap().instance = Some(instance(900));
    client.replace(&read, active).unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    let named = *read.value();
    let with = |spare| ShardRecord { spare, ..named };
    let without = with(Some((volume(77), host(3))));
    client.replace(&read, without).unwrap();
    for tick in 0..40 {
        let survey = surveyed(&mut fixture, START + tick * 10 * S);
        let seen = survey.observation();
        assert!(
            seen.answered,
            "premise at {tick}: the store answers each read"
        );
        assert_eq!(seen.complete.store, tick >= 20, "premise at {tick}");
        assert!(survey.plan().holds.warm_up, "at {tick}");
        assert!(survey.plan().steps.is_empty(), "at {tick}");
        if tick == 19 {
            let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
            client.replace(&read, with(None)).unwrap();
        }
    }
}

#[test]
fn warm_up_lasts_over_records_whose_live_attaches_bind_no_instance_of_the_directory() {
    let config = roomy_fixture(6, 2).zone.bounds.config().clone();
    let settle = (2 * config.report_period_us).max(config.attach_settle_us);
    // Each case gives the instance each shard's live attach entry binds, the directory's optional host instance from
    // another zone, and whether warm-up ends after the settle time.
    let cases = [
        ([Some(900), Some(901)], None, false),
        ([Some(900), None], None, false),
        ([Some(900), Some(901)], Some(900), false),
        ([Some(900), Some(2)], Some(900), true),
        ([Some(900), Some(2)], None, true),
        ([None, None], None, true),
    ];
    for (bound, elsewhere, ends) in cases {
        let mut fixture = roomy_fixture(6, 2);
        if let Some(of) = elsewhere {
            let mut other = HostEntry {
                instance: instance(of),
                ..entry(8, 1)
            };
            other.placement.zone = Zone(2);
            fixture.listing.as_mut().unwrap().hosts.push(other);
        }
        for (number, of) in (1..=2).zip(bound) {
            let mut client = Client::open(fixture.store.clone(), MemLog::default()).unwrap();
            let read = client.read::<VolumeRecord>(Key::Volume(volume(number)));
            let read = read.unwrap();
            let mut held = read.value().clone();
            let entry = held.events.last_mut().unwrap();
            assert_eq!(entry.kind, EventKind::Attach);
            entry.instance = of.map(instance);
            client.replace(&read, held).unwrap();
        }
        let first = surveyed(&mut fixture, START);
        assert!(first.plan().holds.warm_up, "{bound:?}");
        for tick in 0..40 {
            let survey = surveyed(&mut fixture, START + settle + tick * 10 * S);
            assert_eq!(survey.plan().holds.warm_up, !ends, "{bound:?} at {tick}");
            assert_eq!(survey.status().holds.warm_up, !ends, "{bound:?} at {tick}");
            assert!(
                ends || survey.plan().steps.is_empty(),
                "{bound:?} at {tick}"
            );
        }
        if ends {
            continue;
        }
        let warm = START + settle + 400 * S;
        let unserved = fixture.zone.bounds.unserved_us();
        let mut last = Vec::new();
        for now in (warm..=warm + unserved).step_by(10 * S as usize) {
            last = surveyed(&mut fixture, now).status().shards.clone();
        }
        let past = |row: &ShardStatus| row.unserved.is_some_and(|clock| clock.past);
        assert!(
            last.len() == 2 && last.iter().all(past),
            "{bound:?}: {last:?}"
        );
        let mut listing = fixture.listing.clone().unwrap();
        listing.version += 1;
        let gone = HostEntry {
            instance: instance(bound[1].unwrap_or(900)),
            state: DirectoryState::Retired,
            ..entry(7, 1)
        };
        listing.hosts.push(gone);
        fixture.listing = Some(listing);
        let survey = surveyed(&mut fixture, warm + unserved + 10 * S);
        assert!(
            !survey.plan().holds.warm_up,
            "{bound:?} beside a retired host"
        );
        assert!(!reserves(survey.plan()).is_empty(), "{bound:?}");
    }
}

/// The status counts the verdict of every host of the zone: unknown until a host's report sequence advances, then
/// live.
#[test]
fn the_status_counts_the_verdict_of_every_zone_host() {
    let mut fixture = roomy_fixture(10, 1);
    let first = surveyed(&mut fixture, START).status().clone();
    let unknown = VerdictCounts {
        unknown: 10,
        ..VerdictCounts::default()
    };
    assert_eq!(first.verdicts, Some(unknown));
    let second = surveyed(&mut fixture, START + 10 * S).status().clone();
    let live = VerdictCounts {
        live: 10,
        ..VerdictCounts::default()
    };
    assert_eq!(second.verdicts, Some(live));
}

#[test]
fn the_exposure_clock_runs_from_the_first_unprotected_tick_to_designation() {
    let mut fixture = roomy_fixture(4, 1);
    fixture.zone.bounds = bounds_with(|config| config.standby_target_us = 450 * S);
    warm(&mut fixture, 1);
    let row = |status: &ZoneStatus| (status.shards[0].exposure_us, status.shards[0].overdue);
    let early = surveyed(&mut fixture, START + 300 * S).status().clone();
    assert_eq!((early.tick, row(&early)), (2, (Some(300 * S), false)));
    assert_eq!((early.census, early.inflight), (Some(0), Some(0)));
    let at = surveyed(&mut fixture, START + 450 * S).status().clone();
    assert_eq!((at.tick, row(&at)), (3, (Some(450 * S), false)));
    let past = surveyed(&mut fixture, START + 450 * S + 1).status().clone();
    assert_eq!(row(&past), (Some(450 * S + 1), true));
    assert_eq!(past.started_us, START);
    designate_all(&mut fixture);
    let protected = surveyed(&mut fixture, START + 460 * S).status().clone();
    assert_eq!(row(&protected), (None, false));
    // The named standby, host 3, goes unanswered. Its fresh last report keeps it live; once that report is stale a
    // second exposure opens at that tick, not at the loop's start.
    fixture.world.faults.reports.insert(host(3));
    let fresh = surveyed(&mut fixture, START + 470 * S).status().clone();
    assert_eq!(row(&fresh), (None, false));
    let reopened = surveyed(&mut fixture, START + 510 * S).status().clone();
    assert_eq!(row(&reopened), (Some(0), false));
    let later = surveyed(&mut fixture, START + 540 * S).status().clone();
    assert_eq!(row(&later), (Some(30 * S), false));
    let mut restarted = roomy_fixture(4, 1);
    let status = surveyed(&mut restarted, START + 900 * S).status().clone();
    assert_eq!(
        (status.started_us, status.tick, row(&status)),
        (START + 900 * S, 1, (Some(0), false))
    );
}

#[test]
fn a_cap_below_the_shard_count_is_reported_and_a_slotless_shard_reads_census_full() {
    let mut fixture = roomy_fixture(4, 3);
    fixture.zone.bounds = bounds_with(|config| config.population_cap = 1);
    let client = Client::open(AsReconciler(fixture.store.clone()), MemLog::default()).unwrap();
    let slot = Reconciler::new(client)
        .reserve(
            &StandbyGate::qualified(),
            &Population { cap: 1 },
            fixture.zone.bounds.bounds(),
            ZONE,
            shard(1),
            crate::storage::store_tests::target_now(&fixture.store, shard(1)),
            &roomy(host(1)),
            |_| None,
            |_, _, _| false,
        )
        .unwrap();
    warm(&mut fixture, 2);
    let survey = surveyed(&mut fixture, START + 50 * S);
    let status = survey.status();
    let below = status.cap_below.unwrap();
    assert_eq!((below.cap, below.shards, status.cap), (1, 3, 1));
    assert_eq!((status.census, status.inflight), (Some(1), Some(1)));
    let row = |number| status.shards[number as usize - 1];
    assert_eq!(row(1).target, Some(slot.target()));
    for number in [2, 3] {
        let refused = (row(number).state, row(number).blocker, row(number).target);
        assert_eq!(
            refused,
            (ShardState::NoCandidate, Some(Blocker::CensusFull), None)
        );
    }
    assert!(reserves(survey.plan()).is_empty());
    // Designating the slot's host and enrolling its pair keep the census entry and end the enrollment in flight.
    designate_attached(&mut fixture, 1, host(1));
    let designated = surveyed(&mut fixture, START + 60 * S).status().clone();
    assert_eq!((designated.census, designated.inflight), (Some(1), Some(0)));
    // Three of four hosts unanswered exceed the largest partition and a quarter of the hosts: the zone host hold.
    fixture
        .world
        .faults
        .reports
        .extend([host(1), host(2), host(3)]);
    // Their fresh last reports keep them live; once those reports are stale they read unknown.
    let fresh = surveyed(&mut fixture, START + 70 * S).status().clone();
    assert!(!fresh.holds.zone_host);
    let held = surveyed(&mut fixture, START + 120 * S).status().clone();
    assert!(held.holds.zone_host && !held.holds.operator);
    assert_eq!(held.verdicts.unwrap().unknown, 3);
    let complete = Completeness {
        reports: false,
        instances: true,
        volumes: true,
        store: true,
    };
    assert_eq!(held.complete, complete);
}

/// A shard at `E = 0` whose active volume reads impaired reads `VolumeImpaired` and opens a clock; once the volume
/// reads available the shard reads `Initial` and its clock is removed, so the next survey that leaves it unread
/// reports no exposure.
#[test]
fn an_initial_read_removes_the_clock_its_impaired_volume_opened() {
    let mut fixture = roomy_fixture(4, 1);
    let owner = host(1);
    let created = ShardRecord {
        shard: shard(2),
        active: volume(2),
        owner,
        spare: None,
        ..record()
    };
    let provisioner = Client::open(AsProvisioner(fixture.store.clone()), MemLog::default());
    Reconciler::new(provisioner.unwrap())
        .create_shard_witnessed(created)
        .unwrap();
    let open = Client::open(AsReconciler(fixture.store.clone()), MemLog::default());
    let mut reconciler = Reconciler::new(open.unwrap());
    reconciler
        .provision(
            shard(2),
            volume(2),
            layout(),
            crate::failover::records::Reach::Shared,
        )
        .unwrap();
    reconciler.record_attach(volume(2), owner, ERA).unwrap();
    let impaired = VolumeCondition {
        state: ListedVolumeState::InUse,
        status: VolumeStatus::Impaired,
    };
    fixture.world.volume(volume(2), impaired);
    fixture.world.attach(volume(2), instance(1));
    let mut listing = fixture.listing.clone().unwrap();
    listing.shards.push(shard_entry(2));
    fixture.listing = Some(listing);
    let row = |status: &ZoneStatus| {
        let row = status.shards[1];
        (row.state, row.exposure_us, row.overdue)
    };
    let first = surveyed(&mut fixture, START).status().clone();
    assert_eq!(row(&first), (ShardState::VolumeImpaired, Some(0), false));
    let impaired = surveyed(&mut fixture, START + 10 * S).status().clone();
    assert_eq!(
        row(&impaired),
        (ShardState::VolumeImpaired, Some(10 * S), false)
    );
    fixture.world.volume(volume(2), super::observe::in_use());
    let initial = surveyed(&mut fixture, START + 20 * S).status().clone();
    assert_eq!(row(&initial), (ShardState::Initial, None, false));
    fixture.store.schedule(Arm::Unavailable);
    let failed = surveyed(&mut fixture, START + 30 * S).status().clone();
    let unread = ShardState::Unobserved(Source::Store(StoreError::Unavailable));
    assert_eq!(row(&failed), (unread, None, false));
}

/// When the store answers the census read and fails the read of a shard that holds a census slot, the shard's row
/// reads `Unobserved` with `StoreUnavailable` and no target, the status keeps the census length and an in-flight
/// count that includes the unread shard's slot, and the store flag is clear.
#[test]
fn a_shard_read_failure_beside_a_read_census_keeps_the_census_and_its_in_flight_slot() {
    let mut fixture = roomy_fixture(4, 2);
    let client = Client::open(AsReconciler(fixture.store.clone()), MemLog::default()).unwrap();
    let slot = Reconciler::new(client)
        .reserve(
            &StandbyGate::qualified(),
            &Population { cap: 2 },
            fixture.zone.bounds.bounds(),
            ZONE,
            shard(1),
            crate::storage::store_tests::target_now(&fixture.store, shard(1)),
            &roomy(host(3)),
            |_| None,
            |_, _, _| false,
        )
        .unwrap();
    warm(&mut fixture, 2);
    let read = surveyed(&mut fixture, START + 20 * S).status().clone();
    assert_eq!(read.shards[0].target, Some(slot.target()));
    assert_eq!((read.census, read.inflight), (Some(1), Some(1)));
    surveyed(&mut fixture, START + 30 * S);
    fixture.store.schedule(Arm::Pass);
    fixture.store.schedule(Arm::Unavailable);
    let survey = surveyed(&mut fixture, START + 40 * S);
    let zone = survey.observation().zone.as_ref().unwrap();
    assert!(zone.census.is_ok() && zone.shards[0].records.is_err());
    let status = survey.status();
    let row = status.shards[0];
    let unread = ShardState::Unobserved(Source::Store(StoreError::Unavailable));
    assert_eq!(
        (row.state, row.blocker, row.target),
        (unread, Some(Blocker::StoreUnavailable), None)
    );
    assert_eq!((status.census, status.inflight), (Some(1), Some(1)));
    assert!(!status.complete.store);
}

/// With four in-flight units and six shards needing standbys, the first plan after warm-up reserves four; the other
/// two read `Enrolling` in phase `Unreserved` with no blocker while every hold is false and the status's in-flight
/// count, taken before the plan, reads zero.
#[test]
fn a_start_the_tick_paces_reads_enrolling_with_no_reason_in_the_status() {
    let mut fixture = roomy_fixture(8, 6);
    let (survey, _) = warmed(&mut fixture);
    let status = survey.status();
    let reserved: BTreeSet<u32> = reserves(survey.plan()).iter().map(|&(n, _)| n).collect();
    let rows: Vec<_> = (status.shards.iter())
        .map(|row| (row.shard.get(), row.state, row.blocker))
        .collect();
    assert_eq!(reserved.len(), 4, "{rows:?}");
    assert_eq!(status.holds, Holds::default());
    assert_eq!((status.census, status.inflight), (Some(0), Some(0)));
    for (number, state, blocker) in rows {
        if reserved.contains(&number) {
            continue;
        }
        let unreserved = matches!(
            state,
            ShardState::Enrolling {
                phase: EnrollPhase::Unreserved,
                ..
            }
        );
        assert!(
            unreserved && blocker.is_none(),
            "{number}: {state:?} {blocker:?}"
        );
    }
}

#[test]
fn a_failed_census_read_keeps_each_clock_and_an_initial_shard_runs_none() {
    let mut fixture = roomy_fixture(4, 1);
    let mut listing = fixture.listing.clone().unwrap();
    listing.shards.push(shard_entry(2));
    fixture.listing = Some(listing);
    warm(&mut fixture, 1);
    let readable = surveyed(&mut fixture, START + 10 * S).status().clone();
    let rows = |status: &ZoneStatus| -> Vec<_> {
        (status.shards.iter())
            .map(|row| (row.state, row.exposure_us, row.overdue))
            .collect()
    };
    assert_eq!(readable.shards[0].exposure_us, Some(10 * S));
    assert_eq!(rows(&readable)[1], (ShardState::Initial, None, false));
    fixture.store.schedule(Arm::Unavailable);
    let failed = surveyed(&mut fixture, START + 601 * S).status().clone();
    let unread = ShardState::Unobserved(Source::Store(
        crate::storage::store::StoreError::Unavailable,
    ));
    assert_eq!(
        rows(&failed),
        [(unread, Some(601 * S), true), (unread, None, false)]
    );
    assert_eq!((failed.census, failed.inflight), (None, None));
    assert_eq!(failed.verdicts.unwrap().live, 4);
    let complete = Completeness {
        reports: true,
        instances: true,
        volumes: true,
        store: false,
    };
    assert_eq!(failed.complete, complete);
}

#[test]
fn a_shard_with_a_live_named_standby_runs_no_exposure_clock_while_its_volume_is_impaired() {
    let mut fixture = roomy_fixture(4, 1);
    fixture.waiting = true;
    designate_all(&mut fixture);
    let impaired = crate::failover::zone_loop::evidence::VolumeCondition {
        state: crate::failover::zone_loop::evidence::ListedVolumeState::InUse,
        status: crate::failover::zone_loop::evidence::VolumeStatus::Impaired,
    };
    fixture.world.volume(volume(1), impaired);
    for step in 0..80 {
        let survey = surveyed(&mut fixture, START + step * 10 * S);
        if step > 10 {
            assert_eq!(survey.status().shards[0].state, ShardState::VolumeImpaired);
            assert_eq!(survey.status().shards[0].exposure_us, None);
            assert_eq!(survey.status().verdicts.unwrap().live, 4);
        }
    }
    // The named standby, host 3, goes unanswered. Its fresh last report keeps the clock closed; once that report is
    // stale the volume stays impaired and the clock opens, then closes again once host 3 reads live.
    fixture.world.faults.reports.insert(host(3));
    let fresh = surveyed(&mut fixture, START + 800 * S).status().clone();
    assert!(!fresh.complete.reports);
    assert_eq!(fresh.shards[0].exposure_us, None);
    let silent = surveyed(&mut fixture, START + 850 * S).status().clone();
    let shard = silent.shards[0];
    assert_eq!(
        (shard.state, shard.exposure_us),
        (ShardState::VolumeImpaired, Some(0))
    );
    fixture.world.faults.reports.clear();
    let answered = surveyed(&mut fixture, START + 860 * S).status().clone();
    let shard = answered.shards[0];
    assert_eq!(
        (shard.state, shard.exposure_us),
        (ShardState::VolumeImpaired, None)
    );
}

#[test]
fn verdict_counts_count_each_verdict_of_the_zone_hosts() {
    let mut scene = Scene::standby_needs(1);
    let verdicts = [
        (12, HostEvidence::Lost),
        (13, HostEvidence::Lost),
        (14, HostEvidence::Lost),
        (15, HostEvidence::Conflict),
        (16, HostEvidence::Conflict),
        (17, HostEvidence::Unknown),
    ];
    scene.verdicts.extend(verdicts);
    let observation = scene.observation();
    let counts = VerdictCounts::of(&observation.zone.as_ref().unwrap().hosts);
    let expected = VerdictCounts {
        live: 4,
        lost: 3,
        conflict: 2,
        unknown: 1,
    };
    assert_eq!(counts, expected);
}

#[test]
fn an_unobserved_directory_keeps_each_exposure_clock_and_the_held_cap_warning() {
    let mut exposed = roomy_fixture(4, 2);
    exposed.zone.bounds = bounds_with(|config| config.population_cap = 1);
    let mut listing = exposed.listing.clone().unwrap();
    listing.zone_hold = true;
    exposed.listing = Some(listing.clone());
    warm(&mut exposed, 1);
    let survey = exposed
        .zone
        .survey(Err(Unreachable), &mut exposed.world, START + 601 * S);
    assert!(survey.plan().steps.is_empty());
    assert_eq!(survey.plan().holds, survey.status().holds);
    let outage = survey.status();
    let unobserved = ShardState::Unobserved(Source::Directory);
    assert_eq!(outage.shards.len(), 2);
    for row in &outage.shards {
        assert_eq!(
            (row.state, row.exposure_us, row.overdue),
            (unobserved, Some(601 * S), true)
        );
    }
    let below = outage.cap_below.unwrap();
    assert_eq!((below.cap, below.shards), (1, 2));
    assert_eq!((outage.census, outage.verdicts), (None, None));
    assert_eq!(outage.inflight, None);
    assert_eq!(outage.complete, Completeness::default());
    assert!(outage.holds.operator && !outage.holds.zone_host);
    // The loop refuses a changed listing at the held version, and the operator hold stays set.
    listing.zone_hold = false;
    exposed.listing = Some(listing);
    let refused = surveyed(&mut exposed, START + 611 * S);
    assert!(refused.plan().steps.is_empty());
    let state = refused.status().shards[0].state;
    let succession = ShardState::Unobserved(Source::Succession(SuccessionRefusal::Version));
    assert_eq!(state, succession);
    assert!(refused.plan().holds.operator);
    assert_eq!(refused.plan().holds, refused.status().holds);

    let mut protected = roomy_fixture(4, 1);
    designate_all(&mut protected);
    warm(&mut protected, 3);
    let outage = protected
        .zone
        .survey(Err(Unreachable), &mut protected.world, START + 700 * S)
        .status()
        .clone();
    let row = outage.shards[0];
    assert_eq!(
        (row.state, row.exposure_us, row.overdue),
        (unobserved, None, false)
    );
}

#[test]
fn a_shard_that_leaves_the_directory_drops_its_exposure_clock() {
    // A relisted shard starts a new exposure clock; a continuously listed shard keeps its accumulated exposure.
    for (removal, relisting) in [(true, true), (false, true), (false, false)] {
        let mut fixture = roomy_fixture(4, 2);
        warm(&mut fixture, 1);
        let mut listing = fixture.listing.clone().unwrap();
        listing.version = 2;
        listing.shards.retain(|entry| entry.shard == shard(1));
        fixture.listing = Some(listing.clone());
        if removal {
            let departed = surveyed(&mut fixture, START + 10 * S).status().clone();
            assert_eq!(departed.shards.len(), 1);
        } else {
            fixture.observe(START + 10 * S);
        }
        listing.version = 3;
        listing.shards.push(shard_entry(2));
        fixture.listing = Some(listing);
        if !relisting {
            fixture.observe(START + 20 * S);
        }
        let back = surveyed(&mut fixture, START + 710 * S).status().clone();
        let rows: Vec<_> = (back.shards.iter())
            .map(|row| (row.shard.get(), row.exposure_us, row.overdue))
            .collect();
        assert_eq!(
            rows,
            [(1, Some(710 * S), true), (2, Some(0), false)],
            "removal by survey: {removal}, relisting by survey: {relisting}"
        );
    }
}

#[test]
fn a_named_standby_beside_another_hosts_slot_holds_a_role() {
    let scene = |slot: u64, roles_max: u32| {
        let mut scene = Scene::new(vec![
            records(1, OWNER, Some(12), volume_record()),
            records(2, OWNER, None, volume_record()),
        ]);
        scene
            .listing
            .hosts
            .retain(|entry| [OWNER, 12, 16].contains(&entry.host.get()));
        let sixteen = scene.listing.hosts.iter_mut().find(|e| e.host == host(16));
        sixteen.unwrap().state = DirectoryState::Draining;
        scene.listing.host_roles_max = roles_max;
        scene.census = census_of(&[(shard_record(1, OWNER, None), slot)]);
        scene.plan()
    };
    assert_eq!(
        state_of(&scene(16, 1), 2),
        (ShardState::NoCandidate, Some(Blocker::PerHostCap))
    );
    assert_eq!(reserves(&scene(12, 2)), [(2, 12)]);
}

#[test]
fn a_slot_host_that_cannot_progress_gives_its_shard_the_blocker_and_keeps_the_named_standby() {
    let displaced = || {
        let mut scene = Scene::new(vec![records(1, OWNER, Some(13), volume_record())]);
        scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
        scene
    };
    let stays = |plan: &Plan| {
        let moves = |step: &Step| matches!(step, Step::Reserve { .. } | Step::Designate { .. });
        !plan.steps.iter().any(moves)
            && plan.shards[0].protected
            && plan.shards[0].state != ShardState::Protected
    };
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Reserved,
        host: host(12),
    };
    let plan = displaced().plan();
    assert_eq!(state_of(&plan, 1), (enrolling, None), "control");
    assert_eq!(plan.inflight, 1, "control");
    assert!(
        matches!(plan.steps.as_slice(), [Step::RecordAttach { .. }]),
        "control"
    );
    let mut held = displaced();
    let hold = owner_entry(1, |entry| entry.phase = Some(OwnerPhase::Held)).1;
    held.reports.get_mut(&12).unwrap().entries.push(hold);
    let plan = held.plan();
    assert_eq!(
        state_of(&plan, 1),
        (enrolling, Some(Blocker::DeviceFailureHold))
    );
    assert_eq!(plan.inflight, 0);
    assert!(plan.steps.is_empty() && stays(&plan), "{:?}", plan.steps);
    let plan = plan_silent(&held, &BTreeSet::from([shard(1)]));
    assert_eq!(
        state_of(&plan, 1),
        (enrolling, Some(Blocker::StandbySilent)),
        "the silence stands in place of the slot host's hold"
    );
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    let mut unnamed = Scene::new(vec![records(1, OWNER, None, volume_record())]);
    unnamed.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    let hold = owner_entry(1, |entry| entry.phase = Some(OwnerPhase::Held)).1;
    unnamed.reports.get_mut(&12).unwrap().entries.push(hold);
    let plan = unnamed.plan();
    assert_eq!(
        state_of(&plan, 1),
        (enrolling, Some(Blocker::DeviceFailureHold)),
        "control"
    );
    assert_eq!(plan.inflight, 1, "control");
    for (attachments, recovery) in [
        (Gauge::known(0, 64), Gauge::known(2, 2)),
        (Gauge::known(64, 64), Gauge::known(0, 2)),
    ] {
        let mut tight = displaced();
        tight
            .reports
            .insert(12, report_of(host(12), attachments, recovery));
        let plan = tight.plan();
        assert_eq!(state_of(&plan, 1), (enrolling, Some(Blocker::Headroom)));
        assert!(plan.steps.is_empty() && stays(&plan), "{:?}", plan.steps);
    }
    let mut full = displaced();
    full.shards[0]
        .active
        .push(EventKind::Attach, host(14), ERA)
        .unwrap();
    bind(&mut full.shards[0].active, 14);
    let plan = full.plan();
    let closed = (ShardState::Closed, Some(Blocker::AttachClosed));
    assert_eq!(state_of(&plan, 1), closed);
    let end = Step::End {
        shard: shard(1),
        host: host(14),
        fenced: false,
    };
    assert_eq!(plan.steps, [end]);
    // With no recovery room on host 12, `choose` refuses the freed volume, so host 14 keeps its attach.
    full.reports.insert(
        12,
        report_of(host(12), Gauge::known(0, 64), Gauge::known(2, 2)),
    );
    let plan = full.plan();
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    let mut closed = displaced();
    closed.listing.zone_hold = true;
    let plan = closed.plan();
    assert!(plan.holds.operator && plan.steps.is_empty() && stays(&plan));
    assert_eq!(state_of(&plan, 1), (enrolling, None));
}

#[test]
fn a_failed_slot_host_beside_a_live_named_standby_reserves_that_standby_alone() {
    let failed = |change: &dyn Fn(&mut Scene)| {
        let mut scene = Scene::new(vec![records(1, OWNER, Some(13), volume_record())]);
        scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
        scene.verdicts.insert(12, HostEvidence::Lost);
        change(&mut scene);
        scene.plan()
    };
    // Host 13 shares the owner's color, so a free choice of candidate passes it over.
    let plan = failed(&|_| {});
    assert_eq!(reserves(&plan), [(1, 13)]);
    assert!(plan.shards[0].protected);
    assert_ne!(state_of(&plan, 1).0, ShardState::Protected);
    let plan = failed(&|scene| scene.listing.host_roles_max = 1);
    assert_eq!(reserves(&plan), [(1, 13)]);
    let plan = failed(&|scene| {
        let full = report_of(host(13), Gauge::known(0, 64), Gauge::known(2, 2));
        scene.reports.insert(13, full);
    });
    assert!(reserves(&plan).is_empty(), "{:?}", plan.steps);
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::NoCandidate, Some(Blocker::Headroom))
    );
    assert!(plan.shards[0].protected);
}

/// A displaced shard keeps its live named standby, so the per-owner count that orders new starts counts only the
/// shard with no standby, and that shard, under another owner, takes the plan's one start. With that shard
/// protected, the plan reserves the displaced shard's named standby.
#[test]
fn a_displaced_shards_reservation_follows_the_start_of_a_shard_with_no_standby() {
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    let planned = |standby: Option<u64>| {
        let mut scene = Scene::new(vec![
            records(1, OWNER, Some(13), volume_record()),
            records(2, 20, standby, volume_record()),
        ]);
        scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
        scene.verdicts.insert(12, HostEvidence::Lost);
        scene.plan_under(&one)
    };
    let plan = planned(None);
    assert_eq!(plan.inflight, 0);
    let reserved: Vec<u32> = reserves(&plan).iter().map(|&(shard, _)| shard).collect();
    assert_eq!(reserved, [2], "{:?}", plan.steps);
    assert!(plan.shards[0].protected && !plan.shards[1].protected);
    let plan = planned(Some(15));
    assert_eq!(state_of(&plan, 2), (ShardState::Protected, None), "control");
    assert_eq!(reserves(&plan), [(1, 13)], "control");
}

#[test]
fn a_displaced_standby_reads_each_unconfirmed_or_stale_role_as_the_ordinary_plan_does() {
    let scene_of = |slot_owner: u64, change: &dyn Fn(&mut Scene)| {
        let mut scene = Scene::new(vec![records(
            1,
            OWNER,
            Some(13),
            lineage(&[(host(12), c_pair())]),
        )]);
        scene.shards[0].active.volume = volume(1);
        scene.list(0, 12);
        scene.census = census_of(&[(shard_record(1, slot_owner, None), 12)]);
        let waiting = wait_entry(1, volume(1));
        scene.reports.get_mut(&12).unwrap().entries.push(waiting);
        change(&mut scene);
        scene
    };
    let displaced =
        |slot_owner: u64, change: &dyn Fn(&mut Scene)| scene_of(slot_owner, change).plan();
    let designate = Step::Designate {
        shard: shard(1),
        host: host(12),
        target: Target::of(&shard_record(1, OWNER, Some(13))),
    };
    let plan = displaced(OWNER, &|_| {});
    assert_eq!(plan.steps, [designate], "control");
    let plan = displaced(OWNER, &|scene| {
        let mut full = report_of(host(12), Gauge::known(0, 64), Gauge::known(2, 2));
        full.entries.push(wait_entry(1, volume(1)));
        scene.reports.insert(12, full);
    });
    let enrolled = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Enrolled,
        host: host(12),
    };
    assert_eq!(state_of(&plan, 1), (enrolled, Some(Blocker::Headroom)));
    assert!(plan.steps.is_empty() && plan.shards[0].protected);
    // The survey reads the unknown standby silent (QUIET-HOST): the entry host takes the designation. With the
    // shard outside the silent set the same scene plans no step, which a plan that asks the owner's verdict alone
    // fails.
    let silent = BTreeSet::from([shard(1)]);
    let quiet = scene_of(OWNER, &|scene| {
        scene.verdicts.insert(13, HostEvidence::Unknown);
    });
    let plan = plan_silent(&quiet, &silent);
    assert_eq!(state_of(&plan, 1), (enrolled, Some(Blocker::StandbySilent)));
    assert_eq!(plan.steps, [designate], "an unknown standby read silent");
    assert!(!plan.shards[0].protected);
    let unknown = (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed));
    let plan = quiet.plan();
    assert_eq!(
        state_of(&plan, 1),
        unknown,
        "an unknown standby not read silent"
    );
    assert!(plan.steps.is_empty() && !plan.shards[0].protected);
    for (standby, owner) in [
        (HostEvidence::Conflict, HostEvidence::Live),
        (HostEvidence::Unknown, HostEvidence::Unknown),
        (HostEvidence::Unknown, HostEvidence::Lost),
    ] {
        let plan = displaced(OWNER, &|scene| {
            scene.verdicts.insert(13, standby);
            scene.verdicts.insert(OWNER, owner);
        });
        assert_eq!(state_of(&plan, 1), unknown, "{standby:?} {owner:?}");
        assert!(plan.steps.is_empty() && !plan.shards[0].protected);
    }
    let plan = displaced(OWNER, &|scene| {
        scene.verdicts.insert(OWNER, HostEvidence::Unknown);
    });
    assert_eq!(state_of(&plan, 1).0, ShardState::OwnerUnknown);
    assert!(plan.steps.is_empty() && plan.shards[0].protected);
    let plan = displaced(OWNER, &|scene| {
        scene.verdicts.insert(12, HostEvidence::Unknown);
    });
    let unconfirmed = (ShardState::NoCandidate, Some(Blocker::LossUnconfirmed));
    assert_eq!(state_of(&plan, 1), unconfirmed);
    assert!(plan.steps.is_empty() && plan.shards[0].protected);
    // An entry at another owner's target is a stale slot beside a protected shard.
    let plan = displaced(14, &|_| {});
    assert_eq!(state_of(&plan, 1).0, ShardState::Protected);
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    // A census entry at the owner's target leaves the shard Protected when its generation differs from the shard
    // record's generation or its attempt count exceeds the record's count.
    let other = ShardRecord {
        generation: ShardGeneration::new(4).unwrap(),
        ..shard_record(1, OWNER, None)
    };
    let earlier = ShardRecord {
        generation: ShardGeneration::new(2).unwrap(),
        ..shard_record(1, OWNER, None)
    };
    let newer = ShardRecord {
        attempts: 2,
        ..shard_record(1, OWNER, None)
    };
    for stale in [other, earlier, newer] {
        let plan = displaced(OWNER, &|scene| scene.census = census_of(&[(stale, 12)]));
        assert_eq!(state_of(&plan, 1).0, ShardState::Protected);
        assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    }
}

#[test]
fn a_slot_host_that_displaces_a_draining_named_standby_is_designated_once_its_wait_entry_stands() {
    let displaced = |waits: bool, named: Option<bool>| {
        let mut scene = Scene::new(vec![records(
            1,
            OWNER,
            Some(13),
            lineage(&[(host(12), c_pair())]),
        )]);
        scene.shards[0].active.volume = volume(1);
        scene.list(0, 12);
        scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
        drain(&mut scene, 13);
        if waits {
            let waiting = wait_entry(1, volume(1));
            scene.reports.get_mut(&12).unwrap().entries.push(waiting);
        }
        if named.is_some() {
            let waiting = VolumeEntry {
                named,
                ..wait_entry(1, volume(1))
            };
            scene.reports.get_mut(&13).unwrap().entries.push(waiting);
        }
        scene.plan()
    };
    let designate = Step::Designate {
        shard: shard(1),
        host: host(12),
        target: Target::of(&shard_record(1, OWNER, Some(13))),
    };
    for named in [None, Some(false), Some(true)] {
        assert_eq!(displaced(true, named).steps, [designate], "{named:?}");
    }
    let enrolled = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Enrolled,
        host: host(12),
    };
    for named in [None, Some(false), Some(true)] {
        let held = displaced(false, named);
        let row = (enrolled, Some(Blocker::NoEligibleHost));
        assert_eq!(state_of(&held, 1), row, "{named:?}");
        assert!(held.steps.is_empty(), "{named:?}: {:?}", held.steps);
    }
}

#[test]
fn an_enrolled_slot_host_beside_a_named_standby_whose_attach_ended_is_designated_once_its_wait_entry_stands()
 {
    let ended = |waits: bool| {
        let mut scene = Scene::new(vec![records(
            1,
            OWNER,
            Some(13),
            lineage(&[(host(12), c_pair())]),
        )]);
        let active = &mut scene.shards[0].active;
        active.volume = volume(1);
        let seq = active.live(host(13)).unwrap();
        let entry = active.events.iter_mut().find(|event| event.seq == seq);
        entry.unwrap().kind = EventKind::Ended;
        assert!(active.live(host(13)).is_none() && active.enrolled(host(12)).is_some());
        scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
        if waits {
            let waiting = wait_entry(1, volume(1));
            scene.reports.get_mut(&12).unwrap().entries.push(waiting);
        }
        scene.plan()
    };
    let designate = Step::Designate {
        shard: shard(1),
        host: host(12),
        target: Target::of(&shard_record(1, OWNER, Some(13))),
    };
    assert_eq!(ended(true).steps, [designate]);
    let held = ended(false);
    let enrolled = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Enrolled,
        host: host(12),
    };
    assert_eq!(state_of(&held, 1), (enrolled, None));
    assert!(held.steps.is_empty(), "{:?}", held.steps);
}

fn detached_entry(role: crate::failover::report::RecordedRole) -> VolumeEntry {
    VolumeEntry {
        phase: Some(OwnerPhase::Standby),
        readiness: Some(crate::storage::Readiness::Detached),
        ..role_entry(1, volume(1), role)
    }
}

#[test]
fn an_enrolled_slot_host_whose_report_reads_its_volume_detached_takes_no_designation() {
    use crate::failover::report::RecordedRole;
    let roads = [
        ("a shard that names no standby", None),
        ("a slot host beside a live named standby", Some(13)),
    ];
    for (road, standby) in roads {
        let plan = |stated: VolumeEntry| {
            let mut active = volume_record();
            if let Some(standby) = standby {
                live_attach(&mut active, standby, true);
            }
            live_attach(&mut active, 12, true);
            let mut scene = Scene::new(vec![records(1, OWNER, standby, active)]);
            let shown: Vec<u64> = [OWNER, 12].into_iter().chain(standby).collect();
            scene.volumes = vec![listed(volume(1), &shown)];
            scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
            scene.reports.get_mut(&12).unwrap().entries.push(stated);
            scene.plan()
        };
        let designate = Step::Designate {
            shard: shard(1),
            host: host(12),
            target: Target::of(&shard_record(1, OWNER, standby)),
        };
        assert_eq!(plan(wait_entry(1, volume(1))).steps, [designate], "{road}");
        let enrolled = ShardState::Enrolling {
            need: Need::Standby,
            phase: EnrollPhase::Enrolled,
            host: host(12),
        };
        for role in [RecordedRole::Standby, RecordedRole::Unrecorded] {
            let held = plan(detached_entry(role));
            assert!(held.steps.is_empty(), "{road}, {role:?}: {:?}", held.steps);
            let unseen = (enrolled, Some(Blocker::NoEligibleHost));
            assert_eq!(state_of(&held, 1), unseen, "{road}, {role:?}");
        }
    }
}

#[test]
fn a_bare_displaced_entry_that_choose_refuses_leaves_its_in_flight_unit_to_other_starts() {
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    let full = || report_of(host(12), Gauge::known(64, 64), Gauge::known(0, 2));
    let mut scene = Scene::new(vec![
        records(1, OWNER, Some(13), volume_record()),
        records(2, OWNER, None, volume_record()),
    ]);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    scene.reports.insert(12, full());
    let plan = scene.plan_under(&one);
    assert_eq!(plan.inflight, 0);
    assert_eq!(reserves(&plan).len(), 1, "{:?}", plan.steps);
    assert_eq!(reserves(&plan)[0].0, 2);
    assert_eq!(state_of(&plan, 1).1, Some(Blocker::Headroom));
    let hold = owner_entry(1, |entry| entry.phase = Some(OwnerPhase::Held)).1;
    scene.reports.insert(12, plenty(12));
    scene.reports.get_mut(&12).unwrap().entries.push(hold);
    let plan = scene.plan_under(&one);
    assert_eq!(plan.inflight, 0);
    assert_eq!(reserves(&plan).len(), 1, "{:?}", plan.steps);
    assert_eq!(reserves(&plan)[0].0, 2);
    assert_eq!(state_of(&plan, 1).1, Some(Blocker::DeviceFailureHold));
    let mut attaching = Scene::new(vec![
        records(1, OWNER, Some(13), volume_record()),
        records(2, OWNER, None, lineage(&[(host(16), c_pair())])),
    ]);
    attaching.shards[1].active.volume = volume(2);
    attaching.census = census_of(&[
        (shard_record(1, OWNER, None), 12),
        (shard_record(2, OWNER, None), 16),
    ]);
    let recording = |step: &&Step| matches!(step, Step::RecordAttach { .. });
    attaching.reports.insert(12, full());
    let refused = attaching.plan_under(&one);
    assert_eq!(refused.inflight, 1);
    // `choose` accepts host 12 again behind that survey: its bare slot gave its unit away and asks for one, and
    // shard 2's recorded attach holds the one unit, so the slot takes no attach record.
    let units: Vec<_> = refused.units(&attaching.census).collect();
    attaching.reports.insert(12, plenty(12));
    let plan = attaching.plan_holding(&one, &units);
    assert_eq!(plan.inflight, 1);
    assert_eq!(
        plan.steps.iter().filter(recording).count(),
        0,
        "{:?}",
        plan.steps
    );
    let mut capped = Scene::new(vec![
        records(1, OWNER, Some(13), volume_record()),
        records(2, 12, None, volume_record()),
    ]);
    capped.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    capped.listing.host_roles_max = 1;
    assert_eq!(state_of(&capped.plan(), 1).1, Some(Blocker::PerHostCap));
    capped.reports.get_mut(&12).unwrap().host.build.era = crate::failover::records::MIN_ERA - 1;
    assert_eq!(state_of(&capped.plan(), 1).1, Some(Blocker::PerHostCap));
}

#[test]
fn a_resumed_bare_reservation_records_no_attach_past_the_in_flight_limit() {
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    let mut scene = Scene::new(vec![
        records(1, OWNER, Some(13), volume_record()),
        records(2, OWNER, None, volume_record()),
    ]);
    scene.census = census_of(&[
        (shard_record(1, OWNER, None), 16),
        (shard_record(2, OWNER, None), 12),
    ]);
    let recording = |step: &&Step| matches!(step, Step::RecordAttach { .. });
    for verdict in [HostEvidence::Live, HostEvidence::Lost] {
        scene.verdicts.insert(13, verdict);
        let resumed = scene.plan_under(&one);
        assert_eq!(resumed.steps.iter().filter(recording).count(), 1);
    }
    let mut attaching = Scene::new(vec![
        records(1, OWNER, Some(13), lineage(&[(host(16), c_pair())])),
        records(2, OWNER, None, volume_record()),
    ]);
    attaching.shards[0].active.volume = volume(1);
    attaching.list(0, 16);
    attaching.census = census_of(&[(shard_record(1, OWNER, None), 16)]);
    let waiting = wait_entry(1, volume(1));
    attaching
        .reports
        .get_mut(&16)
        .unwrap()
        .entries
        .push(waiting);
    let plan = attaching.plan_under(&one);
    assert_eq!(plan.inflight, 1);
    assert!(reserves(&plan).is_empty());
    // The recorded attach of shard 1 holds the one in-flight unit, so the bare slot of shard 2, which the survey
    // behind that one finds in the census, waits while shard 1's enrolled slot host is designated over the live
    // named standby (SLOT-HOST).
    let units: Vec<_> = plan.units(&attaching.census).collect();
    attaching.census = census_of(&[
        (shard_record(1, OWNER, None), 16),
        (shard_record(2, OWNER, None), 12),
    ]);
    let plan = attaching.plan_holding(&one, &units);
    assert_eq!(plan.inflight, 1);
    let designate = Step::Designate {
        shard: shard(1),
        host: host(16),
        target: Target::of(&attaching.shards[0].record),
    };
    assert_eq!(plan.steps, [designate]);
    let two = bounds_with(|config| config.enroll_inflight_max = 2);
    let plan = attaching.plan_holding(&two, &units);
    assert_eq!(plan.inflight, 2);
    assert_eq!(plan.steps.iter().filter(recording).count(), 1);
}

/// The scene of the three tests below: under `enroll_inflight_max = 1`, shard 1 as `first` gives it, with its
/// census slot on host 12 at the record's target and no attach entry of that host, and shard 2 with a fresh need
/// (its owner, host 14, reads lost) and no slot.
fn returning_slot(first: ShardRecords) -> Scene {
    let mut scene = Scene::new(vec![first, records(2, 14, None, volume_record())]);
    scene.verdicts.insert(14, HostEvidence::Lost);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    scene
}

/// `scene` is [`returning_slot`] in a state that takes the unit of shard 1's slot, and `back` undoes that state.
/// The first survey counts no unit and reserves a host for shard 2's fresh need. The survey behind it finds that
/// reservation in the census and shard 1's slot whole again: the slot asks, shard 2's start holds the one unit,
/// and the slot gets no attach record. Under a limit of 2 the same survey finds a unit free and gives the slot
/// its attach record behind the fresh need's.
fn waits_beside_a_fresh_start(mut scene: Scene, back: impl FnOnce(&mut Scene)) {
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    let first = scene.plan_under(&one);
    assert_eq!(first.inflight, 0, "{:?}", first.shards);
    let started = reserves(&first);
    assert_eq!(started.len(), 1, "{:?}", first.steps);
    assert_eq!(started[0].0, 2, "{:?}", first.steps);
    let mut units: Vec<_> = first.units(&scene.census).collect();
    let reserved = (
        shard(2),
        host(started[0].1),
        Target::of(&scene.shards[1].record),
    );
    units.push(reserved);
    scene.census = census_of(&[
        (shard_record(1, OWNER, None), 12),
        (scene.shards[1].record, started[0].1),
    ]);
    back(&mut scene);
    let recorded = |plan: &Plan| -> Vec<u32> {
        let record = |step: &Step| match *step {
            Step::RecordAttach { shard, .. } => Some(shard.get()),
            _ => None,
        };
        plan.steps.iter().filter_map(record).collect()
    };
    let behind = scene.plan_holding(&one, &units);
    assert_eq!(behind.inflight, 1, "{:?}", behind.shards);
    let unit = |plan: &Plan| (plan.shards[0].unit, plan.shards[1].unit);
    assert_eq!(
        unit(&behind),
        (Unit::Waiting, Unit::Held),
        "{:?}",
        behind.shards
    );
    assert_eq!(recorded(&behind), [2], "{:?}", behind.steps);
    let two = bounds_with(|config| config.enroll_inflight_max = 2);
    let roomy = scene.plan_holding(&two, &units);
    assert_eq!(roomy.inflight, 2, "{:?}", roomy.shards);
    assert_eq!(unit(&roomy), (Unit::Held, Unit::Held), "{:?}", roomy.shards);
    assert_eq!(recorded(&roomy), [2, 1], "{:?}", roomy.steps);
}

/// A loop that has read no census asks every slot whose clauses hold, a fresh need first, then by shard: of two
/// slots at a limit of 1 the fresh need's takes the unit, whichever shard it is, and of two standby needs'
/// shard 1's does. The other slot counts no unit and takes no attach record.
#[test]
fn slots_a_loop_has_not_read_are_asked_a_fresh_need_first_then_by_shard() {
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    let unit = |plan: &Plan| (plan.shards[0].unit, plan.shards[1].unit);
    let recording = |step: &Step| match *step {
        Step::RecordAttach { shard, .. } => Some(shard.get()),
        _ => None,
    };
    let mut scene = returning_slot(records(1, OWNER, None, volume_record()));
    scene.census = census_of(&[
        (shard_record(1, OWNER, None), 12),
        (scene.shards[1].record, 13),
    ]);
    let fresh = scene.plan_holding(&one, &[]);
    assert_eq!(fresh.inflight, 1, "{:?}", fresh.shards);
    assert_eq!(
        unit(&fresh),
        (Unit::Waiting, Unit::Held),
        "{:?}",
        fresh.shards
    );
    let recorded: Vec<u32> = fresh.steps.iter().filter_map(recording).collect();
    assert_eq!(recorded, [2], "{:?}", fresh.steps);

    let mut scene = Scene::standby_needs(2);
    scene.census = census_of(&[
        (shard_record(1, OWNER, None), 12),
        (shard_record(2, OWNER, None), 13),
    ]);
    let standby = scene.plan_holding(&one, &[]);
    assert_eq!(standby.inflight, 1, "{:?}", standby.shards);
    assert_eq!(
        unit(&standby),
        (Unit::Held, Unit::Waiting),
        "{:?}",
        standby.shards
    );
    let recorded: Vec<u32> = standby.steps.iter().filter_map(recording).collect();
    assert_eq!(recorded, [1], "{:?}", standby.steps);
}

/// The slot of a shard the survey did not read keeps the unit the loop's last survey counted for it and asks for
/// none. Two such slots at a limit of 1 count one unit, shard 1's; a slot the last survey did not count counts
/// none, though a unit is free; and a kept slot whose host reads lost counts none.
#[test]
fn an_unread_shards_slot_keeps_its_unit_within_the_limit_and_asks_for_none() {
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    let mut scene = Scene::standby_needs(2);
    scene.census = census_of(&[
        (shard_record(1, OWNER, None), 12),
        (shard_record(2, OWNER, None), 13),
    ]);
    let unread = |scene: &Scene| {
        let mut observation = scene.observation();
        let unavailable = Source::Store(StoreError::Unavailable);
        for shard in &mut observation.zone.as_mut().unwrap().shards {
            shard.records = Err(unavailable);
        }
        observation
    };
    let both = counted(&scene.observation());
    let unit = |plan: &Plan| (plan.shards[0].unit, plan.shards[1].unit);
    let kept = plan_holding(&unread(&scene), &one, &both);
    assert_eq!(
        (kept.inflight, unit(&kept)),
        (1, (Unit::Held, Unit::Absent))
    );
    let second = plan_holding(&unread(&scene), &one, &both[1..]);
    assert_eq!(
        (second.inflight, unit(&second)),
        (1, (Unit::Absent, Unit::Held))
    );
    let none = plan_holding(&unread(&scene), &one, &[]);
    assert_eq!(
        (none.inflight, unit(&none)),
        (0, (Unit::Absent, Unit::Absent))
    );
    scene.verdicts.insert(12, HostEvidence::Lost);
    let lost = plan_holding(&unread(&scene), &one, &both[..1]);
    assert_eq!(
        (lost.inflight, unit(&lost)),
        (0, (Unit::Absent, Unit::Absent))
    );
}

/// A slot host that reads lost gives its slot's unit away, and reads live again on the unmoved slot.
#[test]
fn a_slot_host_that_reads_live_again_beside_another_start_waits_for_its_unit() {
    let mut scene = returning_slot(records(1, OWNER, None, volume_record()));
    scene.verdicts.insert(12, HostEvidence::Lost);
    waits_beside_a_fresh_start(scene, |scene| {
        scene.verdicts.insert(12, HostEvidence::Live);
    });
}

/// A slot host the directory drains, with no live attach, yields its slot and its unit (DRAIN-YIELDS), and the
/// directory lists it active again on the unmoved slot.
#[test]
fn a_slot_host_listed_active_again_beside_another_start_waits_for_its_unit() {
    let mut scene = returning_slot(records(1, OWNER, None, volume_record()));
    let at = scene.listing.hosts.iter().position(|e| e.host == host(12));
    let at = at.unwrap();
    scene.listing.hosts[at].state = DirectoryState::Draining;
    waits_beside_a_fresh_start(scene, |scene| {
        scene.listing.hosts[at].state = DirectoryState::Active;
    });
}

/// A slot host with no live attach that displaces a live named standby and that `Zone::choose` refuses holds no
/// unit (SLOT-HOST), and `choose` accepts it again on the unmoved slot.
#[test]
fn a_displacing_slot_host_that_choose_accepts_again_waits_for_its_unit() {
    let mut scene = returning_slot(records(1, OWNER, Some(13), volume_record()));
    let full = report_of(host(12), Gauge::known(64, 64), Gauge::known(0, 2));
    scene.reports.insert(12, full);
    waits_beside_a_fresh_start(scene, |scene| {
        scene.reports.insert(12, plenty(12));
    });
}

/// BIND-STATED at a slot host that displaces a live named standby (SLOT-HOST). Host 12 holds the slot with no
/// live attach while the record names host 13 standby. With no statement the plan gives the slot its attach
/// record. Where the slot host's report states another instance than its row, the plan holds that record in
/// `Plan::mismatched` and the shard's row reads `NoEligibleHost`. Where the listing refuses the record as well,
/// showing an instance that nothing accounts for beside the owner's unbound entry, the plan holds the record in
/// `Plan::parked` with no blocker, as the record's writer refuses the listing first. A plan that asks
/// `Zone::choose` of that host again drops the held record and reads the blocker with no line, and a plan that
/// asks the statement ahead of the listing names the mismatch in the last form.
#[test]
fn a_displacing_slot_host_whose_report_contradicts_its_row_keeps_its_mismatched_record() {
    let scene = returning_slot(records(1, OWNER, Some(13), volume_record()));
    let record = Step::RecordAttach {
        shard: shard(1),
        host: host(12),
        target: Target::of(&scene.shards[0].record),
    };
    let planned = |stated: Option<crate::failover::attachments::InstanceId>| {
        let mut observation = scene.observation();
        let view = observation.zone.as_mut().ok().unwrap();
        let slot = view
            .hosts
            .iter_mut()
            .find(|view| view.entry.host == host(12));
        slot.unwrap().stated = stated;
        plan_with(&observation, &bounds_with(|_| {}))
    };
    let open = planned(None);
    assert!(open.steps.contains(&record), "{:?}", open.steps);
    assert_eq!(open.mismatched, []);
    let held = planned(Some(instance(99)));
    assert!(!held.steps.contains(&record), "{:?}", held.steps);
    assert_eq!(held.mismatched, [record]);
    assert_eq!(state_of(&held, 1).1, Some(Blocker::NoEligibleHost));

    let mut scene = returning_slot(records(1, OWNER, Some(13), volume_record()));
    let owner = scene.shards[0].active.live(host(OWNER)).unwrap();
    let entry = (scene.shards[0].active.events.iter_mut()).find(|entry| entry.seq == owner);
    entry.unwrap().instance = None;
    scene.volumes[0].attachments = vec![instance(77).as_str().to_owned()];
    let mut observation = scene.observation();
    let view = observation.zone.as_mut().ok().unwrap();
    let slot = view
        .hosts
        .iter_mut()
        .find(|view| view.entry.host == host(12));
    slot.unwrap().stated = Some(instance(99));
    let both = plan_with(&observation, &bounds_with(|_| {}));
    assert_eq!(
        (&both.parked[..], &both.mismatched[..]),
        (&[record][..], &[][..])
    );
    assert_eq!(state_of(&both, 1).1, None);
}

#[test]
fn unknown_active_volume_health_plans_no_enrollment_step() {
    let mut scene = Scene::standby_needs(1);
    scene.shards[0].judgement.health = None;
    let plan = scene.plan();
    assert!(plan.steps.is_empty());
    assert_eq!(state_of(&plan, 1).1, Some(Blocker::ControlPlaneUnavailable));
    scene.shards[0].judgement.health = Some(Health::Available);
    assert_eq!(reserves(&scene.plan()), [(1, 12)]);
}

#[test]
fn a_held_slot_on_a_volume_that_admits_no_reservation_reads_closed() {
    let c = c_host();
    let enrolled = lineage(&[(c, c_pair())]);
    let mut recorded = enrolled.clone();
    recorded.pairs.retain(|pair| pair.host != c);
    for active in [volume_record(), recorded, enrolled] {
        let mut scene = Scene::new(vec![records(1, OWNER, None, active)]);
        scene.listing.hosts.push(placed(c.get(), 0, 0));
        scene.verdicts.insert(c.get(), HostEvidence::Live);
        scene.reports.insert(c.get(), plenty(c.get()));
        scene.census = census_of(&[(scene.shards[0].record, c.get())]);
        assert_eq!(scene.plan().steps.len(), 1);
        scene.shards[0].active.state = VolumeState::Retired;
        let plan = scene.plan();
        let shut = (ShardState::Closed, Some(Blocker::AttachClosed));
        assert_eq!(state_of(&plan, 1), shut);
        assert!(plan.steps.is_empty());
        assert_eq!(plan.inflight, 1);
    }
}

/// DIRECTORY-SCOPE: the in-flight count and the loss judgement cover the directory's shards. Beside four census
/// entries of shards outside the view, each naming a live host, a listed shard starts its enrollment, records its
/// attach and gets its lost-volume decision. The one step the plan adds for the four entries is the tick's release
/// of one of them.
#[test]
fn census_slots_of_shards_outside_the_view_hold_no_in_flight_unit() {
    let outside: Vec<_> = (6..=9)
        .map(|n| (shard_record(n, OWNER, None), 10 + u64::from(n)))
        .collect();
    let mut scene = Scene::standby_needs(1);
    scene.census = census_of(&outside);
    let plan = scene.plan();
    assert_eq!(plan.inflight, 0);
    assert_eq!(reserves(&plan), [(1, 12)]);
    scene.shards[0].judgement.health = Some(Health::Lost);
    let open = ShardState::Replacing {
        phase: crate::failover::loss::Phase::Open,
    };
    assert_eq!(state_of(&scene.plan(), 1), (open, None));
    let mut reserved = Scene::standby_needs(1);
    let mut slots = vec![(reserved.shards[0].record, 12)];
    slots.extend(outside);
    reserved.census = census_of(&slots);
    let plan = reserved.plan();
    assert_eq!(plan.inflight, 1);
    assert!(
        matches!(
            plan.steps[..],
            [Step::RecordAttach { .. }, Step::Release { .. }]
        ),
        "{:?}",
        plan.steps
    );
    assert_eq!(releases(&plan), [7]);
}

/// The plan of `scene` at `START` on the survey of tick number `tick`.
fn plan_on_tick(scene: &Scene, tick: u64) -> Plan {
    let (bounds, exposure) = (bounds_with(|_| {}), Exposure::default());
    let context = Context {
        bounds: &bounds,
        now_us: START,
        tick,
        warming: false,
        starts: &BTreeMap::new(),
        exposure: &exposure,
        stuck: &BTreeSet::new(),
        overdue: &BTreeSet::new(),
        silent: &BTreeSet::new(),
        orphaned: &BTreeSet::new(),
        due: &BTreeSet::new(),
        slots: &Slots::default(),
        units: &counted(&scene.observation()),
        withheld: &BTreeMap::new(),
        unissued: &BTreeMap::new(),
        debts: &Debts::default(),
        moving: &Moves::NONE,
        unproven: &BTreeSet::new(),
        lapsed: &BTreeSet::new(),
        kept: &BTreeSet::new(),
        replacing: &BTreeSet::new(),
        stalled: &BTreeSet::new(),
        fenced: &BTreeSet::new(),
        taking: &BTreeSet::new(),
    };
    plan(&scene.observation(), &context)
}

/// The census entries of shards 6, 7 and 8, which no scene lists, naming hosts 16, 17 and 18 at each record's target.
fn outside_slots() -> Vec<(ShardRecord, u64)> {
    (6..=8)
        .map(|n| (shard_record(n, OWNER, None), 10 + u64::from(n)))
        .collect()
}

/// DIRECTORY-SCOPE: the release of a census entry outside the view is the plan's last step and carries the entry as
/// the census holds it. Shard 1 reserves a standby and shard 2 replaces its lost volume; the release of shard 6's
/// entry follows both.
#[test]
fn the_release_of_a_census_entry_outside_the_view_is_the_plans_last_step() {
    let mut scene = Scene::standby_needs(2);
    scene.shards[1].judgement.health = Some(Health::Lost);
    let outside = shard_record(6, OWNER, None);
    scene.census = census_of(&[(outside, 16)]);
    let plan = plan_on_tick(&scene, 1);
    let release = Step::Release {
        shard: shard(6),
        host: host(16),
        target: Target::of(&outside),
    };
    assert!(
        matches!(
            plan.steps[..],
            [Step::Reserve { .. }, Step::Replace { .. }, last] if last == release
        ),
        "{:?}",
        plan.steps
    );
}

/// The shard, host and target of each `Release` the plan of `scene` holds on the survey of tick number `tick`.
fn asked(scene: &Scene, tick: u64) -> Vec<(u32, Host, Target)> {
    let release = |step: &Step| match *step {
        Step::Release {
            shard,
            host,
            target,
        } => Some((shard.get(), host, target)),
        _ => None,
    };
    let steps = plan_on_tick(scene, tick).steps;
    steps.iter().filter_map(release).collect()
}

/// DIRECTORY-SCOPE: a plan holds one release for the census entries outside the view, however many there are, so a
/// tick spends at most one write on them.
#[test]
fn a_plan_holds_one_release_for_the_census_entries_outside_the_view() {
    let mut scene = Scene::standby_needs(1);
    scene.census = census_of(&outside_slots());
    for tick in 1..=6 {
        assert_eq!(asked(&scene, tick).len(), 1, "tick {tick}");
    }
}

/// DIRECTORY-SCOPE: the census entries outside the view take turns by the tick number. Of three entries in shard
/// order, tick `t` asks for entry `t % 3` with its own host and target, so three ticks in a row ask for each.
#[test]
fn the_census_entries_outside_the_view_take_turns_by_the_tick_number() {
    let mut scene = Scene::standby_needs(1);
    let slots = outside_slots();
    scene.census = census_of(&slots);
    for (tick, at) in [(1, 1), (2, 2), (3, 0), (4, 1), (5, 2), (6, 0)] {
        let (record, named) = slots[at];
        let turn = (record.shard.get(), host(named), Target::of(&record));
        let asked = asked(&scene, tick);
        assert!(asked.contains(&turn), "tick {tick}: {asked:?}");
    }
}

/// DIRECTORY-SCOPE: a listed shard's census entry takes no turn. Shard 1's entry is its in-flight reservation and
/// shard 2's names its standby; the plan judges both by their records and releases neither. With shard 6's entry
/// beside them, every tick asks for shard 6's release and no other.
#[test]
fn a_listed_shards_census_entry_takes_no_turn_among_the_entries_outside_the_view() {
    let mut scene = Scene::new(vec![
        records(1, OWNER, None, volume_record()),
        records(2, OWNER, Some(13), volume_record()),
    ]);
    let listed = [(scene.shards[0].record, 12), (scene.shards[1].record, 13)];
    scene.census = census_of(&listed);
    for tick in 1..=4 {
        assert!(
            releases(&plan_on_tick(&scene, tick)).is_empty(),
            "tick {tick}"
        );
    }
    let mut slots = listed.to_vec();
    slots.push((shard_record(6, OWNER, None), 16));
    scene.census = census_of(&slots);
    for tick in 1..=4 {
        assert_eq!(releases(&plan_on_tick(&scene, tick)), [6], "tick {tick}");
    }
}

#[test]
fn a_later_start_moves_to_the_next_host_when_the_first_fills() {
    let mut scene = Scene::standby_needs(2);
    scene
        .listing
        .hosts
        .retain(|entry| [OWNER, 12, 16].contains(&entry.host.get()));
    let bounds = bounds_with(|config| config.standbys_per_host_max = 1);
    let plan = scene.plan_under(&bounds);
    assert_eq!(reserves(&plan), [(1, 12), (2, 16)]);
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(16),
    };
    assert_eq!(state_of(&plan, 2), (enrolling, None));
}

#[test]
fn an_unreadable_census_leaves_every_shard_unobserved() {
    let mut scene = Scene::standby_needs(2);
    scene.listing.zone_hold = true;
    let mut observation = scene.observation();
    let source = Source::Store(StoreError::Unavailable);
    observation.zone.as_mut().unwrap().census = Err(source);
    let plan = plan_with(&observation, &bounds_with(|_| {}));
    assert!(plan.steps.is_empty());
    assert_eq!(plan.inflight, 0);
    assert!(plan.holds.operator);
    let unobserved = (
        ShardState::Unobserved(source),
        Some(Blocker::StoreUnavailable),
    );
    assert_eq!(state_of(&plan, 1), unobserved);
    assert_eq!(state_of(&plan, 2), unobserved);
}

/// A predecessor's Held entry under the `unverified` label is a question of records, not of its device: a standby
/// enrolled in the active volume is designated for the shard, where the same entry with no withdrawal label holds the
/// step under `DeviceFailureHold`. Control: with the label read as a device hold, the designation is held too.
#[test]
fn an_unverified_held_entry_lets_the_standby_be_designated() {
    let plan = |label: Option<Withdrawal>| {
        let mut scene = guard_scene(false, true);
        let former = scene
            .reports
            .get_mut(&12)
            .unwrap()
            .entries
            .last_mut()
            .unwrap();
        // The report decoder takes the `unverified` label only beside a withdrawn or closed serving machine; the
        // entry with no label keeps no serving state.
        former.serving = label.map(|_| crate::failover::serving::State::Withdrawn);
        former.withdrawal = label;
        assert!(former.encode().is_ok(), "{label:?}");
        scene.census = census_of(&[(scene.shards[0].record, 12)]);
        (scene.plan(), Target::of(&scene.shards[0].record))
    };
    let designate = |target| Step::Designate {
        shard: shard(1),
        host: host(12),
        target,
    };
    let (unverified, target) = plan(Some(Withdrawal::Unverified));
    assert_eq!(unverified.steps, [designate(target)]);
    let (device, _) = plan(None);
    assert!(device.steps.is_empty(), "{:?}", device.steps);
    assert_eq!(state_of(&device, 1).1, Some(Blocker::DeviceFailureHold));
    UNVERIFIED_AS_DEVICE.set(true);
    let (planted, _) = plan(Some(Withdrawal::Unverified));
    UNVERIFIED_AS_DEVICE.set(false);
    assert!(
        planted.steps.is_empty(),
        "control: the unverified label read as a device hold holds the designation"
    );
}

fn ends(plan: &Plan) -> Vec<u64> {
    let end = |step: &Step| match *step {
        Step::End { host, .. } => Some(host.get()),
        _ => None,
    };
    plan.steps.iter().filter_map(end).collect()
}

/// A shard whose volume holds the owner's attach and a live, bound attach of host 13, enrolled when `enrolled`.
fn third_attached(enrolled: bool) -> Scene {
    let mut active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(13), c_pair())])
    };
    bind(&mut active, 13);
    if !enrolled {
        active.pairs.retain(|pair| pair.host != host(13));
    }
    Scene::new(vec![records(1, OWNER, None, active)])
}

#[test]
fn a_stuck_entry_is_ended_only_while_it_holds_no_enrolled_pair() {
    let plan_of = |enrolled: bool| {
        let scene = third_attached(enrolled);
        let seq = scene.shards[0].active.live(host(13)).unwrap();
        let stuck = BTreeSet::from([(volume(1), seq)]);
        let (bounds, exposure) = (bounds_with(|_| {}), Exposure::default());
        let context = Context {
            bounds: &bounds,
            now_us: START,
            tick: 1,
            warming: false,
            starts: &BTreeMap::new(),
            exposure: &exposure,
            stuck: &stuck,
            overdue: &BTreeSet::new(),
            silent: &BTreeSet::new(),
            orphaned: &BTreeSet::new(),
            due: &BTreeSet::new(),
            slots: &Slots::default(),
            units: &counted(&scene.observation()),
            withheld: &BTreeMap::new(),
            unissued: &BTreeMap::new(),
            debts: &Debts::default(),
            moving: &Moves::NONE,
            unproven: &BTreeSet::new(),
            lapsed: &BTreeSet::new(),
            kept: &BTreeSet::new(),
            replacing: &BTreeSet::new(),
            stalled: &BTreeSet::new(),
            fenced: &BTreeSet::new(),
            taking: &BTreeSet::new(),
        };
        plan(&scene.observation(), &context)
    };
    assert_eq!(ends(&plan_of(false)), [13]);
    assert_eq!(ends(&plan_of(true)), [] as [u64; 0]);
    assert_eq!(ends(&third_attached(false).plan()), [] as [u64; 0]);
}

#[test]
fn a_lost_hosts_attach_is_ended_only_after_the_shards_first_attempt() {
    let plan_at = |attempts: u32| {
        let mut scene = third_attached(true);
        scene.verdicts.insert(13, HostEvidence::Lost);
        scene.shards[0].record.attempts = attempts;
        scene.plan()
    };
    assert_eq!(ends(&plan_at(1)), [13]);
    let initial = plan_at(0);
    assert_eq!(state_of(&initial, 1), (ShardState::Initial, None));
    assert!(initial.steps.is_empty(), "{:?}", initial.steps);
}

#[test]
fn an_ended_entry_with_its_pair_recorded_or_no_usable_listing_takes_no_detach_or_release() {
    let scene = |pinned: bool, listing: Option<&[u64]>| {
        let mut scene = third_attached(pinned);
        let active = &mut scene.shards[0].active;
        let seq = active.live(host(13)).unwrap();
        let event = active.events.iter_mut().find(|event| event.seq == seq);
        event.unwrap().kind = EventKind::Ended;
        scene.volumes = match listing {
            Some(instances) => vec![listed(volume(1), instances)],
            None => Vec::new(),
        };
        scene.plan()
    };
    let unwinds = |plan: &Plan| {
        let unwinding =
            |step: &&Step| matches!(step, Step::Detach { .. } | Step::ReleaseAttach { .. });
        plan.steps
            .iter()
            .filter(unwinding)
            .copied()
            .collect::<Vec<Step>>()
    };
    let (shard, host) = (shard(1), host(13));
    assert_eq!(
        unwinds(&scene(false, Some(&[13]))),
        [Step::Detach { shard, host }]
    );
    assert_eq!(
        unwinds(&scene(false, Some(&[]))),
        [Step::ReleaseAttach { shard, host }]
    );
    for listing in [Some(&[13][..]), Some(&[][..])] {
        assert_eq!(unwinds(&scene(true, listing)), [], "{listing:?}");
    }
    assert_eq!(unwinds(&scene(false, None)), []);
}

#[test]
fn a_paired_attach_of_a_host_in_no_role_ends_only_while_the_records_owner_serves() {
    use crate::failover::report::Refusal;
    use crate::failover::serving::State;
    type Report = fn(&mut VolumeEntry);
    let served: [(&str, HostEvidence, Option<Report>, bool); 15] = [
        ("serving", HostEvidence::Live, Some(|_| {}), true),
        (
            "serving with no phase",
            HostEvidence::Live,
            Some(|entry| entry.phase = None),
            true,
        ),
        (
            "withheld with no phase",
            HostEvidence::Live,
            Some(|entry| (entry.phase, entry.withheld) = (None, true)),
            false,
        ),
        (
            "starting",
            HostEvidence::Live,
            Some(|entry| (entry.phase, entry.serving) = (Some(OwnerPhase::Starting), None)),
            false,
        ),
        (
            "recovering",
            HostEvidence::Live,
            Some(|entry| (entry.phase, entry.serving) = (Some(OwnerPhase::Recovering), None)),
            false,
        ),
        (
            "held",
            HostEvidence::Live,
            Some(|entry| (entry.phase, entry.serving) = (Some(OwnerPhase::Held), None)),
            false,
        ),
        (
            "withdrawn",
            HostEvidence::Live,
            Some(|entry| (entry.phase, entry.serving) = (None, Some(State::Withdrawn))),
            false,
        ),
        (
            "in phase serving, its reads withheld",
            HostEvidence::Live,
            Some(|entry| entry.withheld = true),
            false,
        ),
        (
            "in phase serving, its reads refused",
            HostEvidence::Live,
            Some(|entry| entry.refusal = Some(Refusal::ReportTimeout)),
            false,
        ),
        (
            "in phase serving with no state",
            HostEvidence::Live,
            Some(|entry| entry.serving = None),
            false,
        ),
        ("no entry", HostEvidence::Live, None, false),
        ("in conflict", HostEvidence::Conflict, Some(|_| {}), false),
        ("unknown", HostEvidence::Unknown, Some(|_| {}), false),
        ("lost", HostEvidence::Lost, Some(|_| {}), false),
        ("unknown with no entry", HostEvidence::Unknown, None, false),
    ];
    type Change = fn(&mut Scene);
    let leaving: [(&str, Change); 3] = [
        ("lost", |scene| {
            scene.verdicts.insert(14, HostEvidence::Lost);
        }),
        ("draining", |scene| drain(scene, 14)),
        ("retired", |scene| {
            let at = scene.listing.hosts.iter().position(|e| e.host == host(14));
            scene.listing.hosts[at.unwrap()].state = DirectoryState::Retired;
        }),
    ];
    for (why, leave) in leaving {
        for (name, verdict, report, ends_paired) in served {
            for paired in [true, false] {
                let mut volume = lineage(&[(host(14), c_pair())]);
                bind(&mut volume, 14);
                if !paired {
                    volume.pairs.retain(|recorded| recorded.host != host(14));
                }
                let mut scene = Scene::new(vec![records(1, OWNER, Some(13), volume)]);
                leave(&mut scene);
                scene.verdicts.insert(OWNER, verdict);
                let entries = &mut scene.shards[0].entries;
                match report {
                    Some(change) => entries.iter_mut().for_each(|(_, entry)| change(entry)),
                    None => entries.clear(),
                }
                let ended = ends(&scene.plan());
                let wanted: &[u64] = if ends_paired || !paired { &[14] } else { &[] };
                assert_eq!(ended, wanted, "{why}, paired {paired}, owner {name}");
            }
        }
    }
}

#[test]
fn a_draining_slot_host_whose_paired_attach_waits_for_the_owners_service_yields_its_slot() {
    let mut scene = Scene::standby_needs(1);
    let mut active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(16), c_pair())])
    };
    bind(&mut active, 16);
    scene.shards[0].active = active;
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    drain(&mut scene, 16);
    let serving = scene.plan();
    assert_eq!((ends(&serving), reserves(&serving).len()), (vec![16], 1));
    scene.shards[0].entries.clear();
    let plan = scene.plan();
    assert_eq!(ends(&plan), [] as [u64; 0], "{:?}", plan.steps);
    let moved = reserves(&plan);
    assert!(moved.len() == 1 && moved[0].1 != 16, "{:?}", plan.steps);
    assert_eq!(plan.steps.len(), 1, "{:?}", plan.steps);
}

#[test]
fn the_capacity_end_leaves_the_owners_service_out_and_counts_a_pair_place_only_where_it_serves() {
    let mut full = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
    bind(&mut full, c_host().get());
    bind(&mut full, 222);
    let at_the_pair_cap = bounds_with(|c| c.owner.registrant_max = 3);
    let below = bounds_with(|_| {});
    type Change = fn(&mut Scene);
    let silent: Change = |scene| scene.shards[0].entries.clear();
    let lost: Change = |scene| {
        scene.shards[0].entries.clear();
        scene.verdicts.insert(OWNER, HostEvidence::Lost);
    };
    let rows: [(&str, Change, &ZoneBounds, bool); 6] = [
        ("a serving owner", |_| {}, &below, true),
        ("a silent owner", silent, &below, true),
        ("a lost owner", lost, &below, true),
        (
            "a serving owner at the pair cap",
            |_| {},
            &at_the_pair_cap,
            true,
        ),
        (
            "a silent owner at the pair cap",
            silent,
            &at_the_pair_cap,
            false,
        ),
        (
            "a lost owner at the pair cap",
            lost,
            &at_the_pair_cap,
            false,
        ),
    ];
    for (name, change, bounds, ended) in rows {
        let mut scene = Scene::new(vec![records(1, OWNER, None, full.clone())]);
        change(&mut scene);
        let wanted = if ended { vec![c_host().get()] } else { vec![] };
        assert_eq!(ends(&scene.plan_under(bounds)), wanted, "{name}");
    }
}

#[test]
fn the_capacity_end_needs_a_full_volume_no_other_end_and_an_owner_to_drop_the_pair() {
    let cramped = bounds_with(|c| c.owner.registrant_max = 3);
    let shut = (ShardState::Closed, Some(Blocker::AttachClosed));
    let mut two = lineage(&[(c_host(), c_pair())]);
    bind(&mut two, c_host().get());
    pinned_ended(&mut two, 223);
    let roomy = Scene::new(vec![records(1, OWNER, None, two)]).plan_under(&cramped);
    assert_eq!(state_of(&roomy, 1), shut);
    assert!(roomy.steps.is_empty(), "{:?}", roomy.steps);

    let mut three = lineage(&[(c_host(), c_pair()), (host(13), c_pair())]);
    bind(&mut three, c_host().get());
    bind(&mut three, 13);
    let mut beside = Scene::new(vec![records(1, OWNER, None, three)]);
    beside.verdicts.insert(13, HostEvidence::Lost);
    let plan = beside.plan();
    assert_eq!(ends(&plan), [13], "{:?}", plan.steps);

    let capped = bounds_with(|c| c.owner.registrant_max = 3);
    let mut outside = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
    bind(&mut outside, c_host().get());
    bind(&mut outside, 222);
    let served = Scene::new(vec![records(1, OWNER, None, outside.clone())]);
    assert_eq!(ends(&served.plan_under(&capped)), [c_host().get()]);
    let mut orphaned = Scene::new(vec![records(1, OWNER, None, outside.clone())]);
    orphaned.verdicts.insert(OWNER, HostEvidence::Lost);
    let plan = orphaned.plan_under(&capped);
    assert_eq!(state_of(&plan, 1), shut);
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);

    let mut crowded = lineage(&[
        (c_host(), c_pair()),
        (host(222), c_pair()),
        (host(223), c_pair()),
    ]);
    bind(&mut crowded, c_host().get());
    let mut ended = Scene::new(vec![records(1, OWNER, None, crowded)]);
    let active = &mut ended.shards[0].active;
    let seq = active.live(host(OWNER)).unwrap();
    let event = active.events.iter_mut().find(|event| event.seq == seq);
    event.unwrap().kind = EventKind::Ended;
    let plan = ended.plan_under(&bounds_with(|c| c.owner.registrant_max = 4));
    assert_eq!(state_of(&plan, 1), shut);
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);

    let cramped = |number: u64| report_of(host(number), Gauge::known(0, 64), Gauge::known(2, 2));
    let mut current = Scene::new(vec![records(1, OWNER, None, outside.clone())]);
    current.census = census_of(&[(current.shards[0].record, 12)]);
    current.reports.insert(12, cramped(12));
    assert_eq!(ends(&current.plan()), [c_host().get()]);
    let mut stale = Scene::new(vec![records(1, OWNER, None, outside)]);
    stale.census = census_of(&[(stale.shards[0].record, 12)]);
    stale.shards[0].record.attempts += 1;
    stale.reports.insert(12, cramped(12));
    let plan = stale.plan();
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
}

#[test]
fn a_replacement_of_a_slot_host_ended_in_the_tick_takes_no_second_in_flight_unit() {
    let bounds = bounds_with(|c| c.enroll_inflight_max = 2);
    let mut scene = Scene::standby_needs(2);
    let mut active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(16), c_pair())])
    };
    bind(&mut active, 16);
    let at = scene.listing.hosts.iter().position(|e| e.host == host(16));
    scene.listing.hosts[at.unwrap()].state = DirectoryState::Draining;
    scene.shards[0].active = active;
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    // The slot keeps its unit on a loop that counted it, and asks for one and takes it on a loop that has read
    // no slot. Either way the replacement takes the unit of the attach the tick ends.
    let kept = ("kept", scene.plan_under(&bounds));
    let asked = ("asked", scene.plan_holding(&bounds, &[]));
    for (slot, plan) in [kept, asked] {
        assert_eq!(plan.inflight, 1, "{slot}");
        assert_eq!(ends(&plan), [16], "{slot}");
        let moved = reserves(&plan);
        let shards: Vec<u32> = moved.iter().map(|(shard, _)| *shard).collect();
        assert_eq!(shards, [1, 2], "{slot}: {:?}", plan.steps);
        assert!(
            moved.iter().all(|(_, named)| *named != 16),
            "{slot}: {moved:?}"
        );
    }
}

#[test]
fn the_capacity_end_waits_under_the_zone_host_hold() {
    let mut volume = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
    bind(&mut volume, c_host().get());
    bind(&mut volume, 222);
    let mut scene = Scene::new(vec![records(1, OWNER, None, volume)]);
    assert_eq!(ends(&scene.plan()), [c_host().get()]);
    for n in 16..=20 {
        scene.verdicts.insert(n, HostEvidence::Unknown);
    }
    let plan = scene.plan();
    assert!(plan.holds.zone_host && !plan.holds.operator);
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
}

#[test]
fn a_replacement_of_an_ended_slot_host_is_admitted_behind_a_start_the_in_flight_limit_refuses() {
    let bounds = bounds_with(|c| c.enroll_inflight_max = 1);
    let mut scene = Scene::standby_needs(2);
    let mut active = VolumeRecord {
        volume: volume(2),
        ..lineage(&[(host(16), c_pair())])
    };
    bind(&mut active, 16);
    let at = scene.listing.hosts.iter().position(|e| e.host == host(16));
    scene.listing.hosts[at.unwrap()].state = DirectoryState::Draining;
    scene.shards[1].active = active;
    scene.census = census_of(&[(scene.shards[1].record, 16)]);
    // On a loop that counted the slot and on one that has read no slot, where the slot asks for its unit.
    let kept = ("kept", scene.plan_under(&bounds));
    let asked = ("asked", scene.plan_holding(&bounds, &[]));
    for (slot, plan) in [kept, asked] {
        assert_eq!(plan.inflight, 1, "{slot}");
        let moved = reserves(&plan);
        assert!(
            moved.len() == 1 && moved[0].0 == 2 && moved[0].1 != 16,
            "{slot}: {:?}",
            plan.steps
        );
    }
}

#[test]
fn the_reclaim_steps_follow_the_in_flight_steps_and_precede_the_reservations() {
    let mut scene = Scene::standby_needs(2);
    let mut enrolled = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(16), c_pair())])
    };
    bind(&mut enrolled, 16);
    scene.shards[0].active = enrolled;
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    let mut lost = VolumeRecord {
        volume: volume(2),
        ..lineage(&[(host(13), c_pair())])
    };
    bind(&mut lost, 13);
    scene.shards[1].active = lost;
    scene.verdicts.insert(13, HostEvidence::Lost);
    let plan = scene.plan();
    let designate = Step::Designate {
        shard: shard(1),
        host: host(16),
        target: Target::of(&scene.shards[0].record),
    };
    let end = Step::End {
        shard: shard(2),
        host: host(13),
        fenced: false,
    };
    assert_eq!(plan.steps[..2], [designate, end], "{:?}", plan.steps);
    assert!(
        matches!(plan.steps[2..], [Step::Reserve { shard: at, .. }] if at == shard(2)),
        "{:?}",
        plan.steps
    );
}

/// Every `ReleaseAttach` follows every `Attach` and `Detach` of the plan, whatever their shards, so a
/// release runs after each listing those steps read in the call.
#[test]
fn the_gone_marks_follow_every_attach_and_detach_of_the_plan() {
    let ended = |number: u32, of: u64| {
        let mut active = VolumeRecord {
            volume: volume(number),
            ..lineage(&[(host(of), c_pair())])
        };
        bind(&mut active, of);
        active.pairs.retain(|pair| pair.host != host(of));
        let seq = active.live(host(of)).unwrap();
        let event = active.events.iter_mut().find(|event| event.seq == seq);
        event.unwrap().kind = EventKind::Ended;
        records(number, OWNER, None, active)
    };
    let mut scene = Scene::new(vec![ended(1, 13), ended(2, 14)]);
    scene.volumes = vec![listed(volume(1), &[]), listed(volume(2), &[14])];
    let plan = scene.plan();
    let at = |wanted: Step| plan.steps.iter().position(|step| *step == wanted);
    let release = at(Step::ReleaseAttach {
        shard: shard(1),
        host: host(13),
    });
    let detach = at(Step::Detach {
        shard: shard(2),
        host: host(14),
    });
    assert!(release.is_some() && detach.is_some(), "{:?}", plan.steps);
    assert!(detach < release, "{:?}", plan.steps);
}

#[test]
fn the_capacity_end_takes_the_first_bound_attach_and_an_end_of_another_host_exempts_no_start() {
    let mut both = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
    bind(&mut both, c_host().get());
    let seq = both.live(host(222)).unwrap();
    let event = both.events.iter_mut().find(|event| event.seq == seq);
    event.unwrap().instance = Some(instance(222));
    let plan = Scene::new(vec![records(1, OWNER, None, both)]).plan();
    assert_eq!(ends(&plan), [c_host().get()], "{:?}", plan.steps);

    let bounds = bounds_with(|c| c.enroll_inflight_max = 1);
    let mut scene = Scene::standby_needs(2);
    let mut lost = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(13), c_pair())])
    };
    bind(&mut lost, 13);
    scene.shards[0].active = lost;
    scene.verdicts.insert(13, HostEvidence::Lost);
    scene.census = census_of(&[(scene.shards[1].record, 16)]);
    let plan = scene.plan_under(&bounds);
    assert_eq!(plan.inflight, 1);
    assert_eq!(ends(&plan), [13]);
    assert!(reserves(&plan).is_empty(), "{:?}", plan.steps);
}

#[test]
fn a_census_slot_host_whose_entry_is_gone_plans_a_new_attach_entry() {
    let mut scene = Scene::standby_needs(1);
    let mut active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(16), c_pair())])
    };
    active.pairs.retain(|pair| pair.host != host(16));
    let seq = active.live(host(16)).unwrap();
    let event = active.events.iter_mut().find(|event| event.seq == seq);
    let event = event.unwrap();
    event.instance = Some(instance(16));
    event.kind = EventKind::Gone;
    scene.shards[0].active = active;
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    let plan = scene.plan();
    let record = Step::RecordAttach {
        shard: shard(1),
        host: host(16),
        target: Target::of(&scene.shards[0].record),
    };
    assert_eq!(plan.steps, [record]);
    assert_eq!(plan.inflight, 1);
}

/// The replacement's attaching host is counted by its roles against `host_roles_max`, a role the shard record names
/// standby included when no census entry names it. In the false-suspicion order the census slot of shard 2 moved from
/// host 12 to host 13 while shard 2's record still names 12 standby: at a limit of one role, 12 holds that role and
/// no host takes shard 1's replacement. With shard 2's record naming no standby, 12 takes it.
#[test]
fn a_replacement_host_counts_a_standby_role_its_census_entry_left() {
    let plan_of = |named: Option<u64>| {
        let mut scene = Scene::new(vec![
            records(1, OWNER, None, volume_record()),
            records(2, OWNER, None, volume_record()),
        ]);
        scene.census = census_of(&[(scene.shards[1].record, 13)]);
        scene.shards[1] = records(2, OWNER, named, volume_record());
        scene.listing.host_roles_max = 1;
        for entry in &mut scene.listing.hosts {
            if ![12, 13].contains(&entry.host.get()) {
                entry.state = DirectoryState::Draining;
            }
        }
        scene.shards[0].judgement.health = Some(Health::Lost);
        created_receipt(&mut scene.shards[0]);
        scene.plan()
    };
    let host_of = |plan: &Plan| {
        plan.steps.iter().find_map(|step| match *step {
            Step::Replace { host, .. } => Some(host),
            _ => None,
        })
    };
    assert_eq!(host_of(&plan_of(Some(12))), Some(None));
    assert_eq!(host_of(&plan_of(None)), Some(Some(host(12))));
}

/// Gives `records` an unheld receipt of the next generation that records `vol-0e` as created, with no replacement
/// record read, so the plan chooses the replacement's attaching host.
fn created_receipt(records: &mut ShardRecords) {
    let record = &records.record;
    let crate::failover::loss::Decision::Provision(request) =
        crate::failover::loss::decide(record, (record.active, Health::Lost), 0)
    else {
        panic!("no replacement request for {record:?}");
    };
    let made = crate::failover::records::VolumeId::new("vol-0e").unwrap();
    records.receipt = Some(crate::failover::loss::Receipt {
        request,
        phase: crate::failover::loss::Phase::Created(made),
        ..receipt()
    });
    records.judgement.health = Some(Health::Lost);
}

#[test]
fn a_shard_s_own_reservation_of_an_unattached_host_leaves_its_replacement_the_host_s_one_slot() {
    let one_slot = |number: u64| report_of(host(number), Gauge::known(63, 64), Gauge::known(0, 2));
    let full = |number: u64| report_of(host(number), Gauge::known(64, 64), Gauge::known(0, 2));
    for (reserved, attached, chosen) in [
        (1, false, Some(host(12))),
        (1, true, None),
        (2, false, None),
    ] {
        let mut scene = Scene::standby_needs(2);
        created_receipt(&mut scene.shards[0]);
        let numbers: Vec<u64> = scene.reports.keys().copied().collect();
        for n in numbers {
            let report = if n == 12 { one_slot(n) } else { full(n) };
            scene.reports.insert(n, report);
        }
        let slot = scene.shards[reserved - 1].record;
        scene.census = census_of(&[(slot, 12)]);
        if attached {
            let held = &mut scene.shards[0].active;
            held.push(EventKind::Attach, host(12), ERA).unwrap();
        }
        let placed = replace_host(&scene.plan(), 1);
        assert_eq!(placed, Some(chosen), "shard {reserved} {attached}");
    }
}

#[test]
fn a_recovered_shard_s_census_host_that_holds_its_replacement_attaches_only_with_a_slot_of_its_own()
{
    let report = |number: u64, held: u64| {
        report_of(host(number), Gauge::known(held, 64), Gauge::known(0, 2))
    };
    for (held, recorded, reserved, waits) in [
        (62, Some(12), vec![], None),
        (64, None, vec![(1, 16)], None),
        (62, None, vec![], Some(Blocker::Headroom)),
    ] {
        let owes = waits.is_some();
        let mut scene = Scene::standby_needs(1);
        created_receipt(&mut scene.shards[0]);
        let own = &mut scene.shards[0];
        own.judgement.health = Some(Health::Available);
        let made = own.receipt.as_ref().unwrap().phase.volume().unwrap();
        let mut replacement = volume_record();
        replacement.volume = made;
        replacement.events.clear();
        replacement.push(EventKind::Attach, host(12), ERA).unwrap();
        own.replacement = Some(replacement);
        scene.reports.insert(12, report(12, held));
        scene.census = census_of(&[(scene.shards[0].record, 12)]);
        let debts = debts_on(12, 2 * u32::from(owes));
        let plan = plan_owing(&scene, &bounds_with(|_| {}), &debts);
        let attaches = plan.steps.iter().find_map(|step| match *step {
            Step::RecordAttach { host, .. } => Some(host.get()),
            _ => None,
        });
        let case = format!("{held} attached, {owes}: {:?}", plan.steps);
        assert_eq!(attaches, recorded, "{case}");
        assert_eq!(reserves(&plan), reserved, "{case}");
        assert_eq!(plan.shards[0].blocker, waits, "{case}");
    }
}

/// A report with no attachment count shows no full host, so the reservation stays and the attach waits for the count.
#[test]
fn a_census_host_that_holds_its_replacement_keeps_its_slot_while_its_report_counts_no_attachments()
{
    let mut scene = Scene::standby_needs(1);
    created_receipt(&mut scene.shards[0]);
    let own = &mut scene.shards[0];
    own.judgement.health = Some(Health::Available);
    let made = own.receipt.as_ref().unwrap().phase.volume().unwrap();
    let mut replacement = volume_record();
    replacement.volume = made;
    replacement.events.clear();
    replacement.push(EventKind::Attach, host(12), ERA).unwrap();
    own.replacement = Some(replacement);
    let uncounted = report_of(host(12), Gauge::Unavailable, Gauge::known(0, 2));
    scene.reports.insert(12, uncounted);
    scene.census = census_of(&[(scene.shards[0].record, 12)]);
    let plan = plan_owing(&scene, &bounds_with(|_| {}), &debts_on(12, 0));
    let case = format!("{:?}", plan.steps);
    let attaches = |step: &Step| matches!(step, Step::RecordAttach { .. });
    assert!(!plan.steps.iter().any(attaches), "{case}");
    assert_eq!(reserves(&plan), [], "{case}");
    assert_eq!(plan.shards[0].blocker, Some(Blocker::Headroom), "{case}");
}

/// A census host that holds its shard's replacement needs an attachment slot of its own for the active volume. While
/// its last slots are owed, the plan ends no attach to open that volume to it.
#[test]
fn a_full_volume_ends_no_attach_for_a_census_host_whose_replacement_leaves_it_no_slot() {
    let third = c_host().get();
    for (owed, ended) in [(0, vec![third]), (2, vec![])] {
        let mut full = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
        bind(&mut full, third);
        bind(&mut full, 222);
        let mut scene = crowded_slot(full, &[OWNER, third, 222]);
        owner_binds(&mut scene, Some(OWNER));
        created_receipt(&mut scene.shards[0]);
        let own = &mut scene.shards[0];
        own.judgement.health = Some(Health::Available);
        let mut replacement = volume_record();
        replacement.volume = own.receipt.as_ref().unwrap().phase.volume().unwrap();
        replacement.events.clear();
        replacement.push(EventKind::Attach, host(12), ERA).unwrap();
        own.replacement = Some(replacement);
        let report = report_of(host(12), Gauge::known(62, 64), Gauge::known(0, 2));
        scene.reports.insert(12, report);
        let plan = plan_owing(&scene, &bounds_with(|_| {}), &debts_on(12, owed));
        assert_eq!(ends(&plan), ended, "62 of 64 attached and {owed} owed");
    }
}

/// HOST-LOSS-KEEPS-VOLUME: a lost active volume whose owner raised a retirement request reads the
/// request and plans no replacement step; the same loss without the request plans one.
#[test]
fn a_retirement_request_beside_a_lost_volume_plans_no_replacement() {
    let plan_of = |requested: bool| {
        let mut scene = Scene::standby_needs(1);
        scene.shards[0].judgement.health = Some(Health::Lost);
        if requested {
            scene.shards[0].entries = vec![owner_entry(1, |entry| entry.flip = true)];
        }
        scene.plan()
    };
    let replaces = |plan: &Plan| {
        plan.steps
            .iter()
            .any(|step| matches!(step, Step::Replace { .. }))
    };
    let requested = plan_of(true);
    assert_eq!(
        state_of(&requested, 1),
        (
            ShardState::RetirementRequested,
            Some(Blocker::RetirementRequested)
        )
    );
    assert!(!replaces(&requested));
    assert!(replaces(&plan_of(false)));
}

/// The `Replace` steps of `plan`, as shard numbers.
fn replaced_shards(plan: &Plan) -> Vec<u32> {
    let replace = |step: &Step| match *step {
        Step::Replace { shard, .. } => Some(shard.get()),
        _ => None,
    };
    plan.steps.iter().filter_map(replace).collect()
}

/// HOLDS and CORRELATED-HOLD in the plan: an isolated confirmed loss plans a replace step, and neither the operator
/// hold nor the zone host hold plans one; under either hold an open receipt beside another impaired volume still
/// plans the step whose one write is the latch, and the same receipt with no impaired volume plans nothing. An
/// issued or created receipt reads the same way: no step under either hold with no impaired volume, the latch's
/// step beside one, and its step with no hold. A released receipt beside an impaired volume has no latch to write
/// and plans nothing under either hold.
#[test]
fn the_zone_holds_withhold_replacement_work_and_keep_the_latch() {
    let scene_of = |hold: Option<bool>, receipt_open: bool, others: usize| {
        let mut scene = Scene::standby_needs(1);
        scene.shards[0].judgement.health = Some(Health::Lost);
        scene.shards[0].judgement.others = others;
        if receipt_open {
            scene.shards[0].receipt = Some(receipt());
        }
        match hold {
            Some(true) => scene.listing.zone_hold = true,
            Some(false) => {
                for n in (OWNER + 1..=20).take(8) {
                    scene.verdicts.insert(n, HostEvidence::Unknown);
                }
            }
            None => {}
        }
        scene.plan()
    };
    assert_eq!(replaced_shards(&scene_of(None, false, 0)), [1]);
    for operator in [true, false] {
        let held = scene_of(Some(operator), false, 0);
        assert!(held.holds.operator == operator && held.holds.zone_host != operator);
        assert!(replaced_shards(&held).is_empty(), "operator {operator}");
        let open = scene_of(Some(operator), true, 0);
        assert!(replaced_shards(&open).is_empty(), "operator {operator}");
        let latch = scene_of(Some(operator), true, 1);
        assert_eq!(replaced_shards(&latch), [1], "operator {operator}");
        let start = scene_of(Some(operator), false, 1);
        assert_eq!(replaced_shards(&start), [1], "operator {operator}");
    }
    let made = crate::failover::records::VolumeId::new("vol-0e").unwrap();
    let phases = [
        crate::failover::loss::Phase::Issued,
        crate::failover::loss::Phase::Created(made),
    ];
    let with = |hold: Option<bool>,
                others: usize,
                change: &dyn Fn(&mut crate::failover::loss::Receipt)| {
        let mut scene = Scene::standby_needs(1);
        scene.shards[0].judgement.health = Some(Health::Lost);
        scene.shards[0].judgement.others = others;
        let mut held = receipt();
        change(&mut held);
        scene.shards[0].receipt = Some(held);
        match hold {
            Some(true) => scene.listing.zone_hold = true,
            Some(false) => {
                for n in (OWNER + 1..=20).take(8) {
                    scene.verdicts.insert(n, HostEvidence::Unknown);
                }
            }
            None => {}
        }
        replaced_shards(&scene.plan())
    };
    for phase in phases {
        let at_phase = move |held: &mut crate::failover::loss::Receipt| held.phase = phase;
        assert_eq!(with(None, 0, &at_phase), [1], "{phase:?} with no hold");
        for operator in [true, false] {
            assert!(
                with(Some(operator), 0, &at_phase).is_empty(),
                "{phase:?} in flight under a zone hold, operator {operator}"
            );
            assert_eq!(
                with(Some(operator), 1, &at_phase),
                [1],
                "{phase:?} beside an impaired volume still latches, operator {operator}"
            );
        }
    }
    let released = |held: &mut crate::failover::loss::Receipt| held.released = true;
    assert_eq!(with(None, 1, &released), [1]);
    for operator in [true, false] {
        assert!(
            with(Some(operator), 1, &released).is_empty(),
            "a released receipt has no latch to write, operator {operator}"
        );
    }
}

/// REPLACE's unit count: at `replacements_inflight_max = 1` two isolated losses with no receipt plan one start, in
/// shard order, and two plan at a limit of two. An open receipt over a volume that no longer reads lost holds no
/// unit, so the other shard's start still plans; an issued receipt holds its unit. An open receipt over a confirmed
/// loss takes the free unit when its attempt is within `create_attempts_max` and `Layout::check_created` admits
/// its layout. An attempt above the limit or a refused layout leaves the unit to shard 2.
#[test]
fn replacements_take_inflight_units_for_provider_work_alone() {
    let scene_of = |first: Option<crate::failover::loss::Phase>, first_lost: bool| {
        let mut scene = Scene::standby_needs(2);
        for records in &mut scene.shards {
            records.judgement.health = Some(Health::Lost);
        }
        if !first_lost {
            scene.shards[0].judgement.health = Some(Health::Available);
        }
        if let Some(phase) = first {
            scene.shards[0].receipt = Some(crate::failover::loss::Receipt { phase, ..receipt() });
        }
        scene
    };
    let at = |max: u32| bounds_with(move |config| config.replacements_inflight_max = max);
    let both = scene_of(None, true);
    assert_eq!(replaced_shards(&both.plan_under(&at(1))), [1]);
    assert_eq!(replaced_shards(&both.plan_under(&at(2))), [1, 2]);
    let dormant = scene_of(Some(crate::failover::loss::Phase::Open), false);
    assert_eq!(replaced_shards(&dormant.plan_under(&at(1))), [1, 2]);
    let issued = scene_of(Some(crate::failover::loss::Phase::Issued), false);
    assert_eq!(replaced_shards(&issued.plan_under(&at(1))), [1]);
    let made = crate::failover::records::VolumeId::new("vol-0e").unwrap();
    let created = scene_of(Some(crate::failover::loss::Phase::Created(made)), false);
    assert_eq!(
        replaced_shards(&created.plan_under(&at(1))),
        [1],
        "a created receipt keeps its unit over a volume that reads available again"
    );
    assert_eq!(replaced_shards(&created.plan_under(&at(2))), [1, 2]);
    let open = scene_of(Some(crate::failover::loss::Phase::Open), true);
    assert_eq!(replaced_shards(&open.plan_under(&at(1))), [1]);
    assert_eq!(replaced_shards(&open.plan_under(&at(2))), [1, 2]);
    let mut exhausted = scene_of(Some(crate::failover::loss::Phase::Open), true);
    let spent = exhausted.shards[0].receipt.as_mut().unwrap();
    spent.attempt = at(1).config().create_attempts_max + 1;
    assert_eq!(
        replaced_shards(&exhausted.plan_under(&at(1))),
        [1, 2],
        "an open receipt past its attempts keeps its alarm step and leaves the unit to shard 2"
    );
    exhausted.shards[0].receipt.as_mut().unwrap().attempt -= 1;
    assert_eq!(replaced_shards(&exhausted.plan_under(&at(1))), [1]);
    let mut refused = scene_of(Some(crate::failover::loss::Phase::Open), true);
    let stored = &mut refused.shards[0].receipt.as_mut().unwrap().layout;
    let (slots, entries) = (u64::from(stored.slots), u64::from(stored.entries));
    stored.units = crate::failover::records::prefix_floor(slots, entries).unwrap();
    assert!(stored.check_created().is_err());
    assert_eq!(
        replaced_shards(&refused.plan_under(&at(1))),
        [1, 2],
        "an open receipt of a layout the created rule refuses keeps its alarm step and leaves the unit to shard 2"
    );
}

fn exit_scene(
    owner: HostEvidence,
    page: crate::failover::reconcile::PageZero,
    phase: crate::failover::loss::Phase,
) -> Scene {
    use crate::failover::loss::{Cause, Receipt};
    let mut scene = Scene::standby_needs(2);
    scene.verdicts.insert(OWNER, owner);
    let cause = Cause::OwnerLostUnfenced {
        owner: host(OWNER),
        attempts: scene.shards[0].record.attempts,
        run: 1,
    };
    scene.shards[0].receipt = Some(Receipt {
        phase,
        cause,
        ..receipt()
    });
    scene.shards[0].page_zero = Some(Ok(page));
    scene
}

fn exit_bounds() -> (ZoneBounds, crate::failover::loss::WriterHeld) {
    use crate::failover::loss::WriterHeld;
    let raised = WriterHeld::caused();
    let bounds = bounds_with(|config| {
        config.replacements_inflight_max = 1;
        config.unfenced_exit = Some(crate::failover::reconcile::OperatorRelease::diagnosed());
    });
    (bounds, raised)
}

#[test]
fn an_exit_the_survey_does_not_admit_keeps_its_step_and_leaves_the_zone_s_unit() {
    use crate::failover::loss::Phase;
    use crate::failover::reconcile::PageZero;
    let (bounds, _raised) = exit_bounds();
    let made = crate::failover::records::VolumeId::new("vol-0e").unwrap();
    let lost = |scene: &mut Scene| scene.shards[1].judgement.health = Some(Health::Lost);
    for phase in [Phase::Issued, Phase::Created(made)] {
        let mut parked = exit_scene(HostEvidence::Live, PageZero::Unfenced, phase);
        lost(&mut parked);
        assert_eq!(
            replaced_shards(&parked.plan_under(&bounds)),
            [1, 2],
            "{phase:?}"
        );
        let mut going = exit_scene(HostEvidence::Lost, PageZero::Unfenced, phase);
        lost(&mut going);
        assert_eq!(
            replaced_shards(&going.plan_under(&bounds)),
            [1],
            "{phase:?}"
        );
        let mut sealed = exit_scene(HostEvidence::Live, PageZero::Sealed, phase);
        lost(&mut sealed);
        assert_eq!(
            replaced_shards(&sealed.plan_under(&bounds)),
            [1],
            "{phase:?}"
        );
        let mut unread = exit_scene(HostEvidence::Lost, PageZero::Unfenced, phase);
        unread.shards[0].page_zero = Some(Err(StoreError::Unavailable));
        let mut renamed = exit_scene(HostEvidence::Lost, PageZero::Unfenced, phase);
        let cause = &mut renamed.shards[0].receipt.as_mut().unwrap().cause;
        *cause = crate::failover::loss::Cause::OwnerLostUnfenced {
            owner: host(OWNER + 1),
            attempts: 0,
            run: 1,
        };
        let stopped = [
            (unread, &[1][..], "unread"),
            (renamed, &[1, 2], "another owner"),
        ];
        for (mut stopped, steps, why) in stopped {
            lost(&mut stopped);
            let planned = replaced_shards(&stopped.plan_under(&bounds));
            assert_eq!(planned, steps, "{phase:?}, {why}");
        }
    }
    let holds = |scene: &mut Scene| {
        lost(scene);
        scene.shards[1].receipt = Some(crate::failover::loss::Receipt {
            phase: Phase::Created(VolumeId::new("vol-0d").unwrap()),
            ..receipt()
        });
    };
    let host_of = |plan: &Plan| {
        let found = plan.steps.iter().find_map(|step| match *step {
            Step::Replace { shard, host, .. } if shard.get() == 1 => Some(host),
            _ => None,
        });
        found.expect("a replace step of shard 1")
    };
    let mut returning = exit_scene(HostEvidence::Lost, PageZero::Unfenced, Phase::Created(made));
    holds(&mut returning);
    let planned = replaced_shards(&returning.plan_under(&bounds));
    assert_eq!(
        planned,
        [2],
        "an admitted exit waits for the unit another holds"
    );
    let mut retired = volume_record();
    (retired.volume, retired.state) = (made, VolumeState::Retired);
    for owner in [HostEvidence::Live, HostEvidence::Lost] {
        let mut parked = exit_scene(owner, PageZero::Unfenced, Phase::Created(made));
        parked.shards[0].replacement = Some(retired.clone());
        lost(&mut parked);
        let plan = parked.plan_under(&bounds);
        assert_eq!(replaced_shards(&plan), [1, 2], "{owner:?}");
        assert_eq!(host_of(&plan), None, "{owner:?}");
    }
    let mut waiting = exit_scene(HostEvidence::Live, PageZero::Unfenced, Phase::Created(made));
    lost(&mut waiting);
    assert_eq!(host_of(&waiting.plan_under(&bounds)), None);
    let going = exit_scene(HostEvidence::Lost, PageZero::Unfenced, Phase::Created(made));
    assert!(host_of(&going.plan_under(&bounds)).is_some());
}

#[test]
fn a_second_exit_in_a_row_plans_its_held_start_with_no_unit() {
    use crate::failover::loss::{Cause, Phase, Receipt};
    use crate::failover::reconcile::PageZero;
    let (bounds, _raised) = exit_bounds();
    let made = crate::failover::records::VolumeId::new("vol-0e").unwrap();
    let scene_of = |run: u32| {
        let mut scene = Scene::standby_needs(2);
        scene.verdicts.insert(OWNER, HostEvidence::Lost);
        let first = &mut scene.shards[0];
        first.active.shard = Some(first.record.shard);
        let cause = match run {
            0 => Cause::Loss,
            run => Cause::OwnerLostUnfenced {
                owner: host(OWNER + 1),
                attempts: 0,
                run,
            },
        };
        let mut completed = receipt();
        completed.request.generation = first.record.generation;
        completed.phase = Phase::Created(first.record.active);
        completed.cause = cause;
        first.receipt = Some(completed);
        first.page_zero = Some(Ok(PageZero::Unfenced));
        scene.shards[1].judgement.health = Some(Health::Lost);
        scene.shards[1].receipt = Some(Receipt {
            phase: Phase::Created(made),
            ..receipt()
        });
        scene
    };
    let repeat = scene_of(1).plan_under(&bounds);
    let held = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
    assert_eq!(state_of(&repeat, 1), held);
    assert_eq!(replaced_shards(&repeat), [1, 2]);
    let first = scene_of(0).plan_under(&bounds);
    let open = crate::failover::loss::Phase::Open;
    assert_eq!(state_of(&first, 1).0, ShardState::Replacing { phase: open });
    assert_eq!(replaced_shards(&first), [2]);
}

#[test]
fn an_open_exit_s_hold_latch_keeps_its_step_while_another_receipt_holds_the_zone_s_unit() {
    use crate::failover::loss::{Phase, Receipt};
    use crate::failover::reconcile::PageZero;
    let (bounds, _raised) = exit_bounds();
    let made = crate::failover::records::VolumeId::new("vol-0e").unwrap();
    let scene_of = |others: usize| {
        let mut scene = exit_scene(HostEvidence::Lost, PageZero::Unfenced, Phase::Open);
        let judged = &mut scene.shards[0].judgement;
        (judged.health, judged.complete, judged.others) = (Some(Health::Lost), true, others);
        scene.shards[1].judgement.health = Some(Health::Lost);
        scene.shards[1].receipt = Some(Receipt {
            phase: Phase::Created(made),
            ..receipt()
        });
        scene
    };
    assert_eq!(replaced_shards(&scene_of(1).plan_under(&bounds)), [1, 2]);
    assert_eq!(replaced_shards(&scene_of(0).plan_under(&bounds)), [2]);
}

#[test]
fn a_wide_shard_s_issued_receipt_keeps_its_replacement_unit_and_takes_no_step() {
    let _narrow = crate::storage::store_tests::narrow_writer();
    use crate::failover::loss::{Phase, Receipt};
    use crate::storage::store_tests::ending_at;
    const NARROW_END: u64 = 0xFFFF_FFFF;
    let at_one = bounds_with(|config| config.replacements_inflight_max = 1);
    let (stepped, waits): (&[u32], &[u32]) = (&[1], &[]);
    for (end, replaced) in [(NARROW_END, stepped), (NARROW_END + 1, waits)] {
        let mut scene = Scene::standby_needs(2);
        scene.shards[1].judgement.health = Some(Health::Lost);
        scene.shards[0].receipt = Some(Receipt {
            phase: Phase::Issued,
            ..receipt()
        });
        scene.shards[0].record = ending_at(scene.shards[0].record, end);
        assert_eq!(
            replaced_shards(&scene.plan_under(&at_one)),
            replaced,
            "end {end:#x}"
        );
    }
}

/// REPLACE and LAYOUT-LISTED in the plan, at `replacements_inflight_max = 1`: a created receipt whose volume's row
/// of the listing refuses its layout, by a capacity that leaves the layout fewer than two payload units or by a
/// layout tag that states another layout or none, keeps its step, holds no in-flight unit and gets no host, so
/// the next shard's start takes the unit. The same receipt over a row that holds its layout, and over a listing
/// with no row of the volume, holds the unit and gets its host.
#[test]
fn a_created_receipt_its_listing_refuses_takes_no_unit_and_no_host() {
    let made = crate::failover::records::VolumeId::new("vol-0e").unwrap();
    let scene_of = |row: Option<(u64, Option<Layout>)>| {
        let mut scene = Scene::standby_needs(2);
        for records in &mut scene.shards {
            records.judgement.health = Some(Health::Lost);
        }
        created_receipt(&mut scene.shards[0]);
        if let Some((units, layout)) = row {
            let mut row = listed(made, &[]);
            (row.units, row.layout) = (units, layout);
            scene.volumes.push(row);
        }
        scene
    };
    let host_of = |plan: &Plan| {
        plan.steps.iter().find_map(|step| match *step {
            Step::Replace {
                shard: at, host, ..
            } if at == shard(1) => Some(host),
            _ => None,
        })
    };
    let at = bounds_with(|config| config.replacements_inflight_max = 1);
    let stored = receipt().layout;
    let other = Layout {
        entries: stored.entries + 1,
        ..stored
    };
    let floor = stored.units + crate::storage::PAYLOAD_UNIT_MIN;
    for (units, tag) in [(floor, Some(stored)), (super::world::UNITS, Some(stored))] {
        let plan = scene_of(Some((units, tag))).plan_under(&at);
        assert_eq!(replaced_shards(&plan), [1], "{units} units");
        assert_eq!(host_of(&plan), Some(Some(host(OWNER))), "{units} units");
    }
    let unlisted = scene_of(None).plan_under(&at);
    assert_eq!(replaced_shards(&unlisted), [1]);
    assert_eq!(host_of(&unlisted), Some(Some(host(OWNER))));
    let refused = [
        (floor - 1, Some(stored)),
        (super::world::UNITS, None),
        (super::world::UNITS, Some(other)),
    ];
    for (units, tag) in refused {
        let plan = scene_of(Some((units, tag))).plan_under(&at);
        assert_eq!(replaced_shards(&plan), [1, 2], "{units} units, tag {tag:?}");
        assert_eq!(host_of(&plan), Some(None), "{units} units, tag {tag:?}");
    }
    let mut failed = scene_of(Some((floor - 1, Some(stored)))).observation();
    failed.zone.as_mut().unwrap().volumes = Err(crate::failover::attachments::Unlisted);
    let plan = plan_with(&failed, &at);
    assert_eq!(
        replaced_shards(&plan),
        [1],
        "a failed listing refuses no layout"
    );
}

/// The replacement's host needs attachment headroom, the owner included, and one plan charges each host it picks:
/// an owner whose report shows no free attachment slot gives the replacement to another host, and two shards whose
/// owners drain do not both pick a host with one free slot.
#[test]
fn a_replacement_host_needs_attachment_room_and_one_plan_charges_each_pick() {
    let host_of = |plan: &Plan, number: u32| {
        plan.steps.iter().find_map(|step| match *step {
            Step::Replace {
                shard: at, host, ..
            } if at == shard(number) => host,
            _ => None,
        })
    };
    let mut scene = Scene::standby_needs(1);
    created_receipt(&mut scene.shards[0]);
    assert_eq!(host_of(&scene.plan(), 1), Some(host(OWNER)));
    let full = report_of(host(OWNER), Gauge::known(64, 64), Gauge::known(0, 2));
    scene.reports.insert(OWNER, full);
    let other = host_of(&scene.plan(), 1);
    assert!(other.is_some_and(|other| other != host(OWNER)), "{other:?}");

    let mut scene = Scene::standby_needs(2);
    for records in &mut scene.shards {
        created_receipt(records);
    }
    for entry in &mut scene.listing.hosts {
        if entry.host == host(OWNER) {
            entry.state = DirectoryState::Draining;
        }
    }
    let numbers: Vec<u64> = scene.reports.keys().copied().collect();
    for n in numbers {
        scene.reports.insert(
            n,
            report_of(host(n), Gauge::known(63, 64), Gauge::known(0, 2)),
        );
    }
    let plan = scene.plan();
    let (first, second) = (host_of(&plan, 1), host_of(&plan, 2));
    assert!(
        first.is_some() && second.is_some() && first != second,
        "{first:?} {second:?}"
    );
}

/// A created replacement and its own debt together consume one slot on the host that debt charges. Each other
/// debt reserves one slot on the host it charges.
#[test]
fn a_replacement_s_own_debt_is_left_out_on_the_host_it_charges_alone() {
    let made = VolumeId::new("vol-0e").unwrap();
    let mut scene = Scene::standby_needs(1);
    created_receipt(&mut scene.shards[0]);
    let bounds = bounds_with(|_| {});
    let owner_free = |scene: &mut Scene, free: u64| {
        let used = Gauge::known(64 - free, 64);
        let report = report_of(host(OWNER), used, Gauge::known(0, 2));
        scene.reports.insert(OWNER, report);
    };
    let placed = |scene: &Scene, debts: &Debts| replace_host(&plan_owing(scene, &bounds, debts), 1);
    let mut both = debts_on(OWNER, 1);
    both.owe(made, (shard(1), host(OWNER)), START);
    owner_free(&mut scene, 2);
    assert_eq!(placed(&scene, &both), Some(Some(host(OWNER))));
    owner_free(&mut scene, 1);
    assert_eq!(
        placed(&scene, &both),
        Some(Some(host(12))),
        "another volume's debt"
    );
    let mut elsewhere = debts_on(OWNER, 1);
    elsewhere.owe(made, (shard(1), host(12)), START);
    assert_eq!(
        placed(&scene, &elsewhere),
        Some(Some(host(12))),
        "its own debt on another host"
    );
}

/// The `host` of shard `number`'s `Replace` step in `plan`: `None` when the plan holds no such step, `Some(None)`
/// when the step names no host.
fn replace_host(plan: &Plan, number: u32) -> Option<Option<Host>> {
    plan.steps.iter().find_map(|step| match *step {
        Step::Replace {
            shard: at, host, ..
        } if at == shard(number) => Some(host),
        _ => None,
    })
}

/// The replacement's host, one rule at a time. The owner takes it unless its report shows an era below `MIN_ERA` or
/// a device-failure hold of the shard. With the owner draining, the host of fewest roles takes it, also when a
/// lower-numbered host holds more. One free attachment slot serves one replacement of a plan, with role room to
/// spare, and a slot the plan's reservation takes serves no replacement. A pick counts as a role for the plan's
/// later picks, in the ranking and against `host_roles_max`, and so does the host a replacement's attach event
/// names.
#[test]
fn a_replacement_host_is_chosen_by_era_device_hold_roles_and_attachment_slots() {
    let drain_owner = |scene: &mut Scene| {
        for entry in &mut scene.listing.hosts {
            if entry.host == host(OWNER) {
                entry.state = DirectoryState::Draining;
            }
        }
    };
    let mut scene = Scene::standby_needs(1);
    created_receipt(&mut scene.shards[0]);
    assert_eq!(replace_host(&scene.plan(), 1), Some(Some(host(OWNER))));
    let report = scene.reports.get_mut(&OWNER).unwrap();
    report.host.build.era = crate::failover::records::MIN_ERA - 1;
    let chosen = replace_host(&scene.plan(), 1).unwrap();
    assert!(
        chosen.is_some_and(|chosen| chosen != host(OWNER)),
        "era: {chosen:?}"
    );

    let mut scene = Scene::standby_needs(1);
    created_receipt(&mut scene.shards[0]);
    let held = owner_entry(1, |entry| entry.phase = Some(OwnerPhase::Held)).1;
    scene.reports.get_mut(&OWNER).unwrap().entries.push(held);
    let chosen = replace_host(&scene.plan(), 1).unwrap();
    assert!(
        chosen.is_some_and(|chosen| chosen != host(OWNER)),
        "device hold: {chosen:?}"
    );

    let mut scene = Scene::new(vec![
        records(1, OWNER, None, volume_record()),
        records(2, 12, Some(13), volume_record()),
    ]);
    created_receipt(&mut scene.shards[0]);
    drain_owner(&mut scene);
    assert_eq!(
        replace_host(&scene.plan(), 1),
        Some(Some(host(14))),
        "hosts 12 and 13 hold a role each, so host 14 has the fewest"
    );

    let full = |number: u64| report_of(host(number), Gauge::known(64, 64), Gauge::known(0, 2));
    let one_slot = |number: u64| report_of(host(number), Gauge::known(63, 64), Gauge::known(0, 2));
    let mut scene = Scene::standby_needs(2);
    for records in &mut scene.shards {
        created_receipt(records);
    }
    let numbers: Vec<u64> = scene.reports.keys().copied().collect();
    for n in numbers {
        scene.reports.insert(n, full(n));
    }
    scene.reports.insert(12, one_slot(12));
    let plan = scene.plan();
    assert_eq!(
        (replace_host(&plan, 1), replace_host(&plan, 2)),
        (Some(Some(host(12))), Some(None)),
        "host 12's one slot serves one replacement"
    );

    scene.shards[0].receipt = None;
    scene.shards[0].judgement.health = Some(Health::Available);
    let plan = scene.plan();
    assert_eq!(reserves(&plan), [(1, 12)]);
    assert_eq!(
        replace_host(&plan, 2),
        Some(None),
        "the reservation takes host 12's slot"
    );
    scene.shards[0].record.standby = Some(host(13));
    scene.shards[0]
        .active
        .push(EventKind::Attach, host(13), ERA)
        .unwrap();
    enrolled(&mut scene.shards[0].active, host(13));
    let plan = scene.plan();
    assert!(reserves(&plan).is_empty(), "{:?}", plan.steps);
    assert_eq!(replace_host(&plan, 2), Some(Some(host(12))));

    let two_created = || {
        let mut scene = Scene::standby_needs(2);
        for records in &mut scene.shards {
            created_receipt(records);
        }
        drain_owner(&mut scene);
        scene
    };
    let plan = two_created().plan();
    assert_eq!(
        (replace_host(&plan, 1), replace_host(&plan, 2)),
        (Some(Some(host(12))), Some(Some(host(13)))),
        "with slots to spare, the first pick's role sends the second to the next host"
    );

    let mut scene = two_created();
    scene.listing.host_roles_max = 1;
    let numbers: Vec<u64> = scene.reports.keys().copied().collect();
    for n in numbers.into_iter().filter(|&n| n != 12) {
        scene.reports.insert(n, full(n));
    }
    let plan = scene.plan();
    assert_eq!(
        (replace_host(&plan, 1), replace_host(&plan, 2)),
        (Some(Some(host(12))), Some(None)),
        "host 12 has slots to spare and room for one role"
    );

    let made = scene.shards[0].receipt.as_ref().unwrap().phase.volume();
    let mut replacement = volume_record();
    replacement.volume = made.unwrap();
    replacement.events.clear();
    replacement.push(EventKind::Attach, host(12), ERA).unwrap();
    scene.shards[0].replacement = Some(replacement);
    scene.shards[1].receipt.as_mut().unwrap().phase =
        crate::failover::loss::Phase::Created(VolumeId::new("vol-0d").unwrap());
    let plan = scene.plan();
    assert_eq!(
        (replace_host(&plan, 1), replace_host(&plan, 2)),
        (Some(Some(host(12))), Some(None)),
        "the host a replacement's attach event names holds that role"
    );
    scene.listing.host_roles_max = 2;
    assert_eq!(replace_host(&scene.plan(), 2), Some(Some(host(12))));
}

/// REPLACE: a replacement whose record reads `Retired` or `Deleted` keeps its step's host and frees that host's
/// role and attachment for the next shard's replacement.
#[test]
fn a_retired_replacement_charges_its_host_no_role_and_no_attachment() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Held {
        Eventless,
        Recorded,
        Named,
        Superseded,
    }
    let scene_of = |state: Option<VolumeState>, held: Held| {
        let mut scene = Scene::standby_needs(2);
        for records in &mut scene.shards {
            created_receipt(records);
        }
        for entry in &mut scene.listing.hosts {
            if entry.host == host(OWNER) {
                entry.state = DirectoryState::Draining;
            }
        }
        scene.listing.host_roles_max = 1;
        let numbers: Vec<u64> = scene.reports.keys().copied().collect();
        for n in numbers.into_iter().filter(|&n| n != 12) {
            let full = report_of(host(n), Gauge::known(64, 64), Gauge::known(0, 2));
            scene.reports.insert(n, full);
        }
        let made = scene.shards[0].receipt.as_ref().unwrap().phase.volume();
        let mut replacement = volume_record();
        replacement.volume = made.unwrap();
        replacement.events.clear();
        if held != Held::Eventless {
            replacement.push(EventKind::Attach, host(12), ERA).unwrap();
        }
        if let Some(state) = state {
            replacement.state = state;
        }
        let first = &mut scene.shards[0];
        match held {
            Held::Eventless | Held::Recorded => first.replacement = Some(replacement),
            Held::Named => {
                first.record.spare = Some((replacement.volume, host(12)));
                first.spare = Some(replacement);
            }
            Held::Superseded => {
                let mut other = volume_record();
                other.volume = VolumeId::new("vol-0f").unwrap();
                first.record.spare = Some((other.volume, host(12)));
                first.spare = Some(other);
                first.replacement = Some(replacement);
            }
        }
        scene.shards[1].receipt.as_mut().unwrap().phase =
            crate::failover::loss::Phase::Created(VolumeId::new("vol-0d").unwrap());
        scene
    };
    let rows = [
        (None, None),
        (Some(VolumeState::Retired), Some(host(12))),
        (Some(VolumeState::Deleted), Some(host(12))),
    ];
    for held in [Held::Recorded, Held::Eventless, Held::Named] {
        for (state, second) in rows {
            let plan = scene_of(state, held).plan();
            assert_eq!(
                (replace_host(&plan, 1), replace_host(&plan, 2)),
                (Some(Some(host(12))), Some(second)),
                "{held:?}, state {state:?}"
            );
        }
    }
    let plan = scene_of(None, Held::Superseded).plan();
    assert_eq!(
        (replace_host(&plan, 1), replace_host(&plan, 2)),
        (Some(Some(host(12))), Some(None)),
        "a superseded replacement short of retired keeps its host's role"
    );
}

/// A lost slot host and a slot at a stale target hold no in-flight unit, so the end of the slot host's attach
/// exchanges none: under an in-flight limit of one, the plan reserves one shard's replacement.
#[test]
fn a_replacement_of_a_lost_slot_host_takes_an_in_flight_unit() {
    let bounds = bounds_with(|c| c.enroll_inflight_max = 1);
    let mut scene = Scene::standby_needs(2);
    let mut active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(16), c_pair())])
    };
    bind(&mut active, 16);
    scene.shards[0].active = active;
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    scene.verdicts.insert(16, HostEvidence::Lost);
    let plan = scene.plan_under(&bounds);
    assert_eq!(plan.inflight, 0);
    assert_eq!(ends(&plan), [16]);
    let moved = reserves(&plan);
    assert_eq!(moved.len(), 1, "{:?}", plan.steps);
    assert_ne!(moved[0].1, 16);

    let stale = ShardRecord {
        attempts: 1,
        ..scene.shards[0].record
    };
    scene.shards[0].record.attempts = 2;
    scene.census = census_of(&[(stale, 16)]);
    let plan = scene.plan_under(&bounds);
    assert_eq!(plan.inflight, 0);
    assert_eq!(ends(&plan), [16]);
    assert_eq!(reserves(&plan).len(), 1, "{:?}", plan.steps);
}

#[test]
fn an_attach_whose_pair_key_refuses_its_end_takes_no_end() {
    let unkeyed = crate::failover::takeover::tests::lineage;
    let scene = |own_key: bool| {
        let mut active = VolumeRecord {
            volume: volume(1),
            ..unkeyed(&[(host(13), c_pair())])
        };
        bind(&mut active, 13);
        let seq = active.live(host(13)).unwrap();
        assert_ne!(Some(c_pair().key), attachment_key(seq));
        if own_key {
            let pinned = active.pairs.iter_mut().find(|pair| pair.host == host(13));
            pinned.unwrap().pair.key = attachment_key(seq).unwrap();
        }
        let mut scene = Scene::new(vec![records(1, OWNER, None, active)]);
        scene.verdicts.insert(13, HostEvidence::Lost);
        scene.plan()
    };
    let refused = scene(false);
    assert_eq!(ends(&refused), [] as [u64; 0], "{:?}", refused.steps);
    assert_eq!(reserves(&refused).len(), 1, "{:?}", refused.steps);
    let admitted = scene(true);
    assert_eq!(ends(&admitted), [13], "{:?}", admitted.steps);
    assert_eq!(reserves(&admitted).len(), 1, "{:?}", admitted.steps);

    let mut full = unkeyed(&[(c_host(), c_pair()), (host(222), c_pair())]);
    bind(&mut full, c_host().get());
    let seq = full.live(host(222)).unwrap();
    let event = full.events.iter_mut().find(|event| event.seq == seq);
    event.unwrap().instance = Some(instance(222));
    let pinned = full.pairs.iter_mut().find(|pair| pair.host == host(222));
    pinned.unwrap().pair.key = attachment_key(seq).unwrap();
    let plan = Scene::new(vec![records(1, OWNER, None, full)]).plan();
    assert_eq!(ends(&plan), [222], "{:?}", plan.steps);
}

/// Ends host 11's attach of shard `at`'s volume when the volume holds one, so a new candidate of that shard needs a
/// new attach.
fn end_owner_attach(scene: &mut Scene, at: usize) {
    let volume = &mut scene.shards[at].active;
    let Some(seq) = volume.live(host(OWNER)) else {
        return;
    };
    let event = volume.events.iter_mut().find(|event| event.seq == seq);
    event.unwrap().kind = EventKind::Ended;
}

/// A full-census scene for FRESH-FIRST. Shard 1 was taken over by host 11, its owner now, and its census entry names
/// host 11 at an earlier target, so `Census::releases` drops it. Shard 2's owner, host 13, is lost with no standby
/// and no entry, so it needs a fresh host. The cap is the census's length.
fn fresh_scene() -> Scene {
    let mut scene = Scene::new(vec![
        records(1, OWNER, None, volume_record()),
        records(2, 13, None, volume_record()),
    ]);
    scene.verdicts.insert(13, HostEvidence::Lost);
    scene.census = census_of(&[(shard_record(1, 15, None), OWNER)]);
    scene
}

fn capped(cap: usize) -> ZoneBounds {
    bounds_with(|config| config.population_cap = cap)
}

fn plans_release(plan: &Plan, number: u32) -> bool {
    (plan.steps.iter())
        .any(|step| matches!(step, Step::Release { shard: at, .. } if *at == shard(number)))
}

fn plans_reserve(plan: &Plan, number: u32) -> bool {
    reserves(plan).iter().any(|&(at, _)| at == number)
}

/// Whether the plan leaves shard `number`'s re-reservation out: its release in place of its reservation, its state
/// an unreserved standby enrollment, and no attach start for it.
fn leaves_out(plan: &Plan, number: u32) -> bool {
    let unreserved = matches!(
        state_of(plan, number).0,
        ShardState::Enrolling {
            need: Need::Standby,
            phase: EnrollPhase::Unreserved,
            ..
        }
    );
    let started = plan.starts.iter().any(|&(at, ..)| at == shard(number));
    unreserved && plans_release(plan, number) && !plans_reserve(plan, number) && !started
}

/// Whether the plan withholds shard `number`'s re-reservation: it leaves the re-reservation out and the shard reads
/// `CensusFull`.
fn withholds(plan: &Plan, number: u32) -> bool {
    leaves_out(plan, number) && state_of(plan, number).1 == Some(Blocker::CensusFull)
}

/// FRESH-FIRST's count and choice on the plan. A refused fresh need withholds the re-reservation of a shard whose
/// entry `Census::releases` drops, and no other: a re-reservation on an entry that stays listed (a lost named
/// standby's at the current target) keeps its reservation, a `Standby` start the cap refuses withholds nothing, a
/// fresh need with unknown volume health or whose attach the operator hold stops withholds nothing, and a release
/// the tick already plans for another shard covers the need. With two refused fresh needs and one planned release
/// the plan withholds one re-reservation, the lowest shard's, while shard 3 comes ahead of shard 1 in the start queue:
/// its owner, host 17, also owns shard 6, so two of its shards need a standby. An entry above a lowered cap adds one.
#[test]
fn a_refused_fresh_need_withholds_only_a_releasable_re_reservation_by_shard() {
    let base = fresh_scene();
    let plan = base.plan_under(&capped(1));
    assert!(withholds(&plan, 1), "{:?}", plan.steps);
    let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    assert_eq!(state_of(&plan, 2), refused);

    let mut retained = fresh_scene();
    retained.shards[0] = records(1, OWNER, Some(14), volume_record());
    retained.verdicts.insert(14, HostEvidence::Lost);
    retained.census = census_of(&[(shard_record(1, OWNER, Some(14)), 14)]);
    let plan = retained.plan_under(&capped(1));
    assert!(
        plans_reserve(&plan, 1) && !plans_release(&plan, 1),
        "{:?}",
        plan.steps
    );
    assert_eq!(state_of(&plan, 2), refused);

    let mut standby = fresh_scene();
    standby.verdicts.insert(13, HostEvidence::Live);
    standby.shards.push(records(3, 12, None, volume_record()));
    standby.listing.shards.push(shard_entry(3));
    standby.volumes.push(listed(volume(3), &[]));
    let plan = standby.plan_under(&capped(2));
    assert!(
        plans_reserve(&plan, 1) && !plans_release(&plan, 1),
        "{:?}",
        plan.steps
    );
    assert_eq!(reserves(&plan).len(), 2, "{:?}", plan.steps);

    let mut unknown = fresh_scene();
    unknown.shards[1].judgement.health = None;
    let plan = unknown.plan_under(&capped(1));
    assert!(
        plans_reserve(&plan, 1) && !plans_release(&plan, 1),
        "{:?}",
        plan.steps
    );

    let mut held = fresh_scene();
    end_owner_attach(&mut held, 1);
    let live = (held.shards[0].active).push(EventKind::Attach, host(12), ERA);
    live.unwrap();
    bind(&mut held.shards[0].active, 12);
    held.listing.zone_hold = true;
    let plan = held.plan_under(&capped(1));
    assert_eq!(reserves(&plan), [(1, 12)], "{:?}", plan.steps);
    assert!(!plans_release(&plan, 1));
    held.listing.zone_hold = false;
    assert!(withholds(&held.plan_under(&capped(1)), 1));

    let mut two = fresh_scene();
    two.shards.push(records(3, 17, None, volume_record()));
    two.shards.push(records(4, 19, None, volume_record()));
    two.shards.push(records(5, 16, None, volume_record()));
    two.shards.push(records(6, 17, None, volume_record()));
    for n in 3..=6 {
        two.listing.shards.push(shard_entry(n));
        two.volumes.push(listed(volume(n), &[]));
    }
    two.verdicts.insert(19, HostEvidence::Lost);
    two.verdicts.insert(16, HostEvidence::Unknown);
    two.census = census_of(&[
        (shard_record(1, 15, None), OWNER),
        (shard_record(3, 15, None), 17),
        (shard_record(5, 15, None), 16),
    ]);
    let plan = two.plan_under(&capped(3));
    assert!(withholds(&plan, 1), "{:?}", plan.steps);
    assert!(
        plans_reserve(&plan, 3) && !plans_release(&plan, 3),
        "{:?}",
        plan.steps
    );
    assert!(plans_release(&plan, 5));
    assert_eq!((state_of(&plan, 2), state_of(&plan, 4)), (refused, refused));

    let mut covered = two;
    covered
        .shards
        .retain(|records| records.record.shard != shard(4));
    covered
        .listing
        .shards
        .retain(|entry| entry.shard != shard(4));
    let plan = covered.plan_under(&capped(3));
    assert!(
        plans_reserve(&plan, 1) && plans_reserve(&plan, 3),
        "{:?}",
        plan.steps
    );
    assert!(plans_release(&plan, 5) && !plans_release(&plan, 1));

    let mut lowered = fresh_scene();
    lowered.shards.push(records(3, 17, None, volume_record()));
    lowered.listing.shards.push(shard_entry(3));
    lowered.volumes.push(listed(volume(3), &[]));
    lowered.census = census_of(&[
        (shard_record(1, 15, None), OWNER),
        (shard_record(3, 15, None), 17),
    ]);
    let plan = lowered.plan_under(&capped(1));
    assert!(
        withholds(&plan, 1) && withholds(&plan, 3),
        "{:?}",
        plan.steps
    );
}

/// FRESH-FIRST at a full census counts the start that ordinary admission would make in the freed place. Shards 1 and 2
/// each hold a live attach of their own, and shard 2's host failed for the slot once, so the time of that failure alone
/// ranks it behind a host with no attach. The operator's hold, or a start window that another shard's start fills, stops
/// that other host's new attach. With a place in the census shard 2 takes its live attach. At the full census the plan
/// leaves shard 1's re-reservation out for it. A pass that reads the first host in the order alone counts no start, and
/// shard 1 takes the one entry that the tick can release. Each of the two bars stands alone in its row; with neither,
/// shard 2 takes the host with no attach.
#[test]
fn a_refused_fresh_need_counts_a_live_attach_that_only_its_failure_s_time_ranks_behind() {
    for hold in [true, false] {
        let mut scene = fresh_scene();
        end_owner_attach(&mut scene, 1);
        for (at, number) in [(0, 12), (1, 14)] {
            let active = &mut scene.shards[at].active;
            active.push(EventKind::Attach, host(number), ERA).unwrap();
            bind(active, number);
        }
        let open = scene.observation();
        scene.listing.zone_hold = hold;
        let observed = scene.observation();
        let failed = Slots::default().failed_at((shard(2), host(14)), volume(2), 0, false);
        let filled = ((shard(3), host(18), volume(3)), START);
        let starts: BTreeMap<_, _> = (!hold).then_some(filled).into_iter().collect();
        let planned = |observed: &_, starts: &_, cap: usize, slots: &Slots| {
            let bounds = bounds_with(|config| {
                config.population_cap = cap;
                config.attach_starts_per_window = 1;
            });
            plan_marked(observed, &bounds, starts, slots)
        };
        let plan = |cap, slots: &Slots| planned(&observed, &starts, cap, slots);
        let free = reserves(&planned(&open, &BTreeMap::new(), 2, &failed));
        let second = free.iter().find(|row| row.0 == 2);
        assert!(
            second.is_some_and(|row| row.1 != 14),
            "hold {hold}: {free:?}"
        );
        let room = plan(2, &failed);
        let taken = BTreeSet::from_iter(reserves(&room));
        assert_eq!(taken, BTreeSet::from([(1, 12), (2, 14)]), "hold {hold}");
        let full = plan(1, &failed);
        assert!(withholds(&full, 1), "hold {hold}: {:?}", full.steps);
    }
}

/// ATTACH-EVIDENCE under FRESH-FIRST: a live incumbent whose earlier attach of the active volume is gone keeps its
/// stale census slot, as one with no attach entry does, so a refused fresh need withholds no re-reservation of it.
/// Shard 1's entry names host 12 at an earlier target, and the active volume retains host 12's `Gone` entry and no
/// live attach; the plan re-reserves host 12 and releases nothing. Control: with no entry of host 12 retained, the
/// plan does the same.
#[test]
fn a_refused_fresh_need_keeps_a_gone_incumbents_re_reservation() {
    let incumbent = || {
        let mut scene = fresh_scene();
        scene.census = census_of(&[(shard_record(1, 15, None), 12)]);
        scene
    };
    let mut gone = incumbent();
    let volume = &mut gone.shards[0].active;
    let seq = volume.push(EventKind::Attach, host(12), ERA).unwrap();
    let event = volume.events.iter_mut().find(|event| event.seq == seq);
    event.unwrap().kind = EventKind::Gone;
    for scene in [gone, incumbent()] {
        let plan = scene.plan_under(&capped(1));
        assert_eq!(reserves(&plan), [(1, 12)], "{:?}", plan.steps);
        assert!(!plans_release(&plan, 1), "{:?}", plan.steps);
        let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
        assert_eq!(state_of(&plan, 2), refused);
    }
}

/// FRESH-FIRST and ONE-STATE: a standby start that a counted fresh need's in-flight unit or start credit leaves
/// unadmitted, and whose entry the tick releases for that need, reads `CensusFull` as a withheld re-reservation does.
/// With one in-flight unit, or one start in the window, the fresh need of shard 2 takes it, and shard 1's
/// re-reservation is left out and its entry released; shard 1 reads an unreserved standby enrollment
/// refused `CensusFull`.
#[test]
fn a_standby_start_a_charged_fresh_need_leaves_out_reads_census_full() {
    let unit = bounds_with(|config| {
        config.population_cap = 1;
        config.enroll_inflight_max = 1;
    });
    let credit = bounds_with(|config| {
        config.population_cap = 1;
        config.attach_starts_per_window = 1;
    });
    for (what, bounds) in [("one unit", unit), ("one start", credit)] {
        let plan = fresh_scene().plan_under(&bounds);
        assert!(withholds(&plan, 1), "{what}: {:?}", plan.steps);
        let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
        assert_eq!(state_of(&plan, 2), refused, "{what}");
    }
}

fn charged_scene(free_on_12: u64) -> Scene {
    let mut scene = fresh_scene();
    scene
        .shards
        .push(records(3, OWNER, Some(14), volume_record()));
    scene.listing.shards.push(shard_entry(3));
    scene.volumes.push(listed(volume(3), &[]));
    scene.verdicts.insert(14, HostEvidence::Lost);
    scene.census = census_of(&[
        (shard_record(1, 15, None), OWNER),
        (shard_record(3, OWNER, Some(14)), 14),
    ]);
    for (&number, report) in scene.reports.iter_mut() {
        let used = if number == 12 { 64 - free_on_12 } else { 64 };
        report.host.headroom.attachments = Gauge::known(used, 64);
    }
    scene
}

/// The planner accounts for a charged fresh need's host attachment slot separately from its census entry: it
/// charges host 12's sole free attachment slot to shard 2 while shard 2 reads `CensusFull`.
#[test]
fn a_charged_fresh_need_holds_its_host_s_one_attachment_slot_from_the_tick_s_standby_starts() {
    let scene = charged_scene(1);
    let bounds = capped(2);
    let plan = scene.plan_under(&bounds);
    let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    assert_eq!(state_of(&plan, 2), refused);
    assert_eq!(reserves(&plan), [], "{:?}", plan.steps);
    let headroom = (ShardState::NoCandidate, Some(Blocker::Headroom));
    assert_eq!(state_of(&plan, 1), headroom);
    assert_eq!(state_of(&plan, 3), headroom);
    FRESH_FIRST.set(false);
    let control = scene.plan_under(&bounds);
    FRESH_FIRST.set(true);
    assert_eq!(reserves(&control), [(1, 12)], "{:?}", control.steps);
    assert_eq!(state_of(&control, 2), refused);
}

#[test]
fn a_withheld_re_reservation_keeps_its_host_s_attachment_slot_from_a_later_standby_start() {
    let plan = charged_scene(2).plan_under(&capped(2));
    let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    assert_eq!(state_of(&plan, 2), refused);
    assert!(withholds(&plan, 1), "{:?}", plan.steps);
    let donor = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(12),
    };
    assert_eq!(state_of(&plan, 1), (donor, Some(Blocker::CensusFull)));
    assert_eq!(reserves(&plan), [], "{:?}", plan.steps);
    let headroom = (ShardState::NoCandidate, Some(Blocker::Headroom));
    assert_eq!(state_of(&plan, 3), headroom);
}

/// FRESH-FIRST: a standby start the start window leaves out reads `CensusFull` only for a start credit a charged
/// fresh start took. The window already holds the start of the attach shard 2's fresh need opens, so its charge takes
/// no credit. With that start filling the window, shard 1's re-reservation waits for the window as it does with no
/// fresh need: its entry is released and it carries no blocker. Control: with one start left in the window, shard
/// 1's start takes it and the plan withholds its reservation for the fresh need.
#[test]
fn a_standby_start_the_window_alone_leaves_out_carries_no_blocker() {
    let scene = fresh_scene();
    let roomy = reserves(&scene.plan_under(&capped(2)));
    let &(_, candidate) = roomy.iter().find(|&&(at, _)| at == 2).unwrap();
    let starts = BTreeMap::from([((shard(2), host(candidate), volume(2)), START)]);
    let plan_under = |starts_per_window| {
        let bounds = bounds_with(|config| {
            config.population_cap = 1;
            config.attach_starts_per_window = starts_per_window;
        });
        plan_at(&scene.observation(), &bounds, START, &starts, false)
    };
    let plan = plan_under(1);
    assert!(plans_release(&plan, 1), "{:?}", plan.steps);
    assert_eq!(reserves(&plan), [], "{:?}", plan.steps);
    let (state, blocker) = state_of(&plan, 1);
    let waiting = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(16),
    };
    assert_eq!((state, blocker), (waiting, None));
    let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    assert_eq!(state_of(&plan, 2), refused);
    let plan = plan_under(2);
    assert!(withholds(&plan, 1), "{:?}", plan.steps);
    assert_eq!(state_of(&plan, 2), refused);
}

/// FRESH-FIRST: a fresh start charged on a live attach takes no start credit. Host 12 holds a live attach of shard
/// 2's volume, so the charge of shard 2's fresh need opens no attach, and the window's one start belongs to another
/// shard's attach. Shard 1's re-reservation needs a new attach and waits for the full window as it does with no
/// fresh need: its entry is released and it carries no blocker. Control: with one start left in the window, shard
/// 1's start takes it and the plan withholds its reservation for the fresh need.
#[test]
fn a_fresh_need_charged_on_a_live_attach_takes_no_start_credit() {
    let mut scene = fresh_scene();
    let live = (scene.shards[1].active).push(EventKind::Attach, host(12), ERA);
    live.unwrap();
    bind(&mut scene.shards[1].active, 12);
    let earlier = (shard(9), host(14), volume(9));
    let starts = BTreeMap::from([(earlier, START)]);
    let plan_under = |starts_per_window| {
        let bounds = bounds_with(|config| {
            config.population_cap = 1;
            config.attach_starts_per_window = starts_per_window;
        });
        plan_at(&scene.observation(), &bounds, START, &starts, false)
    };
    let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    let plan = plan_under(1);
    assert_eq!(state_of(&plan, 2), refused);
    assert!(leaves_out(&plan, 1), "{:?}", plan.steps);
    assert_eq!(state_of(&plan, 1).1, None);
    let plan = plan_under(2);
    assert!(withholds(&plan, 1), "{:?}", state_of(&plan, 1));
    assert_eq!(state_of(&plan, 2), refused);
}

/// FRESH-FIRST: a standby start the in-flight limit leaves out after a charge is judged by a hold that would stop it
/// with a unit free. Host 12 holds a live attach of shard 2's volume, so no hold stops shard 2's fresh need and its
/// charge takes the tick's one in-flight unit. Shard 1's candidate needs a new attach, which the operator hold and
/// the zone host hold each withhold: shard 1's entry is released, the plan's steps are those of the same scene with a
/// unit free, and shard 1 reads the blocker it has there: `NoEligibleHost` under the zone host hold and none under
/// the operator hold, or `RestartHeld` under each once its owner's report matches a held restart. Control: with host
/// 12 attached to shard 1's volume too, neither hold stops shard 1's start, the charged unit alone leaves it out, and
/// shard 1 reads `CensusFull` ahead of `RestartHeld`.
#[test]
fn a_standby_start_a_hold_stops_at_the_in_flight_limit_reads_no_census_full() {
    let attach = |scene: &mut Scene, at: usize| {
        let live = (scene.shards[at].active).push(EventKind::Attach, host(12), ERA);
        live.unwrap();
        bind(&mut scene.shards[at].active, 12);
    };
    let units = |units| {
        bounds_with(|config| {
            config.population_cap = 1;
            config.enroll_inflight_max = units;
        })
    };
    let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    for operator in [true, false] {
        let mut scene = fresh_scene();
        attach(&mut scene, 1);
        if operator {
            scene.listing.zone_hold = true;
        } else {
            for n in [14, 15, 17, 19, 20] {
                scene.verdicts.insert(n, HostEvidence::Unknown);
            }
        }
        let plan = scene.plan_under(&units(1));
        let holds = plan.holds;
        assert!(
            holds.operator == operator && holds.zone_host != operator,
            "{holds:?}"
        );
        assert_eq!(state_of(&plan, 2), refused, "operator {operator}");
        assert!(
            leaves_out(&plan, 1),
            "operator {operator}: {:?}",
            plan.steps
        );
        let unplaced = (!operator).then_some(Blocker::NoEligibleHost);
        assert_eq!(state_of(&plan, 1).1, unplaced, "operator {operator}");
        let free = scene.plan_under(&units(2));
        assert_eq!(state_of(&free, 1).1, unplaced, "operator {operator}");
        assert_eq!(plan.steps, free.steps, "operator {operator}");
        scene.shards[0].held = true;
        let plan = scene.plan_under(&units(1));
        let held = Some(Blocker::RestartHeld);
        assert_eq!(state_of(&plan, 1).1, held, "operator {operator}");
        assert_eq!(plan.steps, free.steps, "operator {operator}");
        attach(&mut scene, 0);
        let plan = scene.plan_under(&units(1));
        assert!(
            withholds(&plan, 1),
            "operator {operator}: {:?}",
            state_of(&plan, 1)
        );
    }
}

#[test]
fn a_start_the_tick_s_census_refuses_reads_census_full_at_each_in_flight_limit() {
    let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    for (held, operator) in [(true, false), (false, true), (false, false)] {
        let mut scene = Scene::new(vec![
            records(1, OWNER, None, volume_record()),
            records(2, 13, None, volume_record()),
            records(3, 13, None, volume_record()),
        ]);
        scene.verdicts.insert(13, HostEvidence::Lost);
        let live = (scene.shards[1].active).push(EventKind::Attach, host(12), ERA);
        live.unwrap();
        bind(&mut scene.shards[1].active, 12);
        for n in [14, 15, 17, 19, 20].into_iter().filter(|_| held) {
            scene.verdicts.insert(n, HostEvidence::Unknown);
        }
        scene.listing.zone_hold = operator;
        for units in [1, 2] {
            let plan = scene.plan_under(&bounds_with(|config| {
                config.population_cap = 1;
                config.enroll_inflight_max = units;
            }));
            let holds = plan.holds;
            assert_eq!((holds.zone_host, holds.operator), (held, operator));
            assert_eq!(reserves(&plan), [(2, 12)], "{holds:?}, units {units}");
            for number in [1, 3] {
                let at = format!("shard {number}, {holds:?}, units {units}");
                assert_eq!(state_of(&plan, number), refused, "{at}");
                let row = plan.shards.iter().find(|row| row.shard == shard(number));
                assert_eq!(row.unwrap().limit, None, "{at}");
            }
        }
    }
}

#[test]
fn a_silent_standby_s_row_reads_standby_silent_beside_a_census_the_tick_filled() {
    let mut scene = Scene::new(vec![
        records(1, 14, None, volume_record()),
        records(2, OWNER, Some(13), volume_record()),
    ]);
    scene.verdicts.insert(14, HostEvidence::Lost);
    let silent = BTreeSet::from([shard(2)]);
    let under = |cap: usize, units: u32| {
        let bounds = bounds_with(|config| {
            config.population_cap = cap;
            config.enroll_inflight_max = units;
        });
        plan_silent_under(&scene, &bounds, &silent, &[])
    };
    let room = under(2, 2);
    let reserved: Vec<u32> = reserves(&room).iter().map(|&(at, _)| at).collect();
    assert_eq!(reserved, [1, 2], "control: a census with room");
    let (state, blocker) = state_of(&room, 2);
    assert!(
        matches!(state, ShardState::Enrolling { .. }),
        "control: {state:?}"
    );
    assert_eq!(blocker, Some(Blocker::StandbySilent), "control");
    for units in [1, 2] {
        let plan = under(1, units);
        let reserved: Vec<u32> = reserves(&plan).iter().map(|&(at, _)| at).collect();
        assert_eq!(reserved, [1], "units {units}");
        let named = (ShardState::StandbySilent, Some(Blocker::StandbySilent));
        assert_eq!(state_of(&plan, 2), named, "units {units}");
        let row = plan.shards.iter().find(|row| row.shard == shard(2));
        assert_eq!(row.unwrap().limit, None, "units {units}");
        let mut observed = scene.observation();
        let hosts = &mut observed.zone.as_mut().unwrap().hosts;
        let named = hosts.iter_mut().find(|view| view.entry.host == host(13));
        named.unwrap().unhealthy = 3;
        let bounds = bounds_with(|config| {
            config.population_cap = 1;
            config.enroll_inflight_max = units;
        });
        let plan = plan_silent_of(&scene, &observed, &bounds, &silent, &[], &Moves::NONE, &[]);
        let unhealthy = (ShardState::StandbyUnhealthy, Some(Blocker::StandbySilent));
        assert_eq!(state_of(&plan, 2), unhealthy, "units {units}");
    }
}

#[test]
fn a_remembered_first_format_hold_reads_from_the_records_under_a_row_the_full_census_names() {
    use crate::failover::zone_loop::plan::owner_hold;
    let mut scene = Scene::new(vec![
        records(1, 13, None, volume_record()),
        records(2, OWNER, Some(14), volume_record()),
    ]);
    for lost in [13, 14] {
        scene.verdicts.insert(lost, HostEvidence::Lost);
    }
    let active = &mut scene.shards[1].active;
    let seq = active.live(host(OWNER)).expect("the owner's live attach");
    let entry = active.events.iter_mut().find(|event| event.seq == seq);
    entry.expect("the owner's entry").kind = EventKind::Ended;
    scene.shards[1].entries.clear();
    scene.shards[1].unformatted = true;
    let hold = Some(Blocker::DeviceFailureHold);
    let under = |cap: usize, units: u32| {
        scene.plan_under(&bounds_with(|config| {
            config.population_cap = cap;
            config.enroll_inflight_max = units;
        }))
    };
    let room = under(2, 2);
    let (state, blocker) = state_of(&room, 2);
    let fresh = matches!(
        state,
        ShardState::Enrolling {
            need: Need::Fresh,
            phase: EnrollPhase::Unreserved,
            ..
        }
    );
    assert!(fresh, "control: {state:?}");
    assert_eq!(blocker, hold, "control: the row names the hold");
    for units in [1, 2] {
        let plan = under(1, units);
        let reserved: Vec<u32> = reserves(&plan).iter().map(|&(at, _)| at).collect();
        assert_eq!(reserved, [1], "units {units}");
        let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
        assert_eq!(state_of(&plan, 2), refused, "units {units}");
    }
    assert_eq!(owner_hold(&scene.shards[1]), hold);
    let holder = |entry: &mut VolumeEntry| entry.withdrawal = Some(Withdrawal::RecordedHolder);
    scene.shards[1].entries = vec![owner_entry(2, holder)];
    let recorded = Some(Blocker::RecordedHolderHold);
    assert_eq!(owner_hold(&scene.shards[1]), recorded, "the owner's entry");
    scene.shards[1].held = true;
    let restart = Some(Blocker::RestartHeld);
    assert_eq!(owner_hold(&scene.shards[1]), restart, "a held restart");
}

/// FRESH-FIRST: a standby start the in-flight limit leaves out after a charge is judged by the start window that
/// would stop it with a unit free. The window already holds the start of the attach shard 2's fresh need opens, on
/// host 12, so its charge takes the tick's one in-flight unit and no credit. With that start filling the window,
/// shard 1's start, which needs a new attach, waits for the window: its entry is released, it carries no blocker,
/// and the plan's steps are those of the same scene with a unit free. Controls: with one start left in the window,
/// or with the full window already holding shard 1's own start, on host 16 beside shard 2's charge, the charged unit
/// alone leaves shard 1's start out and it reads `CensusFull`; with no start in the window, shard 2's charge takes
/// the window's one credit and shard 1 reads `CensusFull` for that credit.
#[test]
fn a_standby_start_the_window_alone_stops_at_the_in_flight_limit_reads_no_census_full() {
    let scene = fresh_scene();
    let start_of = |number: u32, on: u64| ((shard(number), host(on), volume(number)), START);
    let (fresh, own) = (start_of(2, 12), start_of(1, 16));
    let plan_under = |starts: &[((Shard, Host, VolumeId), u64)], starts_per_window, units| {
        let bounds = bounds_with(|config| {
            config.population_cap = 1;
            config.attach_starts_per_window = starts_per_window;
            config.enroll_inflight_max = units;
        });
        let starts = starts.iter().copied().collect();
        plan_at(&scene.observation(), &bounds, START, &starts, false)
    };
    let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    let plan = plan_under(&[fresh], 1, 1);
    assert_eq!(state_of(&plan, 2), refused);
    assert!(leaves_out(&plan, 1), "{:?}", plan.steps);
    assert_eq!(state_of(&plan, 1).1, None);
    assert_eq!(plan.steps, plan_under(&[fresh], 1, 2).steps);
    for (what, starts, starts_per_window) in [
        ("one start left", &[fresh][..], 2),
        ("its own start known", &[fresh, own][..], 2),
        ("the credit taken", &[][..], 1),
    ] {
        let plan = plan_under(starts, starts_per_window, 1);
        assert!(withholds(&plan, 1), "{what}: {:?}", state_of(&plan, 1));
        assert_eq!(state_of(&plan, 2), refused, "{what}");
    }
}

/// FRESH-FIRST: one charged fresh start marks one left-out standby start, though it took both a start credit and an
/// in-flight unit. Shards 1, 3 and 4 hold releasable entries, and shard 2's fresh need is charged with one start in
/// the window and two in-flight units. Shard 1's start needs a new attach, waits for the window and reads
/// `CensusFull`. Shard 3's start, on a live attach, takes the second unit. Shard 4's start waits for the in-flight
/// limit, as it does with no fresh need, and carries no blocker.
#[test]
fn one_charged_fresh_need_marks_one_left_out_standby_start() {
    let mut scene = fresh_scene();
    for n in 3..=4 {
        scene.shards.push(records(n, OWNER, None, volume_record()));
        scene.listing.shards.push(shard_entry(n));
        scene.volumes.push(listed(volume(n), &[]));
    }
    scene.census = census_of(&[
        (shard_record(1, 15, None), OWNER),
        (shard_record(3, 15, None), OWNER),
        (shard_record(4, 15, None), OWNER),
    ]);
    let live = (scene.shards[2].active).push(EventKind::Attach, host(12), ERA);
    live.unwrap();
    bind(&mut scene.shards[2].active, 12);
    let bounds = bounds_with(|config| {
        config.population_cap = 3;
        config.attach_starts_per_window = 1;
        config.enroll_inflight_max = 2;
    });
    let plan = scene.plan_under(&bounds);
    assert!(withholds(&plan, 1), "{:?}", plan.steps);
    assert_eq!(reserves(&plan), [(3, 12)], "{:?}", plan.steps);
    assert!(plans_release(&plan, 4), "{:?}", plan.steps);
    let (state, blocker) = state_of(&plan, 4);
    let waiting = matches!(
        state,
        ShardState::Enrolling {
            need: Need::Standby,
            phase: EnrollPhase::Unreserved,
            ..
        }
    );
    assert!(waiting && blocker.is_none(), "{state:?} {blocker:?}");
    let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    assert_eq!(state_of(&plan, 2), refused);
}

/// ONE-STATE: a standby start a charged fresh need leaves out reads `CensusFull` ahead of its host-side blocker, as a
/// withheld re-reservation does. Shard 1's owner report matches a held restart, whose `RestartHeld` inhibits no
/// enrollment. With room under the in-flight limit the plan withholds shard 1's reservation; with one in-flight
/// unit, which shard 2's fresh need takes, it leaves shard 1's start out. Shard 1 reads `CensusFull` both times.
/// Control: at a cap of 2 the census refuses nothing, and shard 1 reserves and reads `RestartHeld`.
#[test]
fn a_left_out_standby_start_reads_census_full_ahead_of_its_host_side_blocker() {
    let mut scene = fresh_scene();
    scene.shards[0].held = true;
    let one_unit = bounds_with(|config| {
        config.population_cap = 1;
        config.enroll_inflight_max = 1;
    });
    for (what, bounds) in [("withheld", capped(1)), ("one unit", one_unit)] {
        let plan = scene.plan_under(&bounds);
        assert!(withholds(&plan, 1), "{what}: {:?}", state_of(&plan, 1));
    }
    let plan = scene.plan_under(&capped(2));
    assert!(plans_reserve(&plan, 1), "{:?}", plan.steps);
    assert_eq!(state_of(&plan, 1).1, Some(Blocker::RestartHeld));
}

/// A refused fresh need keeps the start credit it needs from a later start of the tick: with one start left in the
/// window, the fresh need's new attach takes the credit, a lost named standby's replacement on shard 3, which needs a
/// new attach, waits, and shard 1's re-reservation on a live attach is withheld. Control: with three starts left,
/// shard 3 reserves.
#[test]
fn a_refused_fresh_need_keeps_its_start_credit_from_a_later_standby_start() {
    let mut scene = fresh_scene();
    scene.shards.push(records(3, 12, Some(14), volume_record()));
    scene.listing.shards.push(shard_entry(3));
    scene.volumes.push(listed(volume(3), &[]));
    scene.verdicts.insert(14, HostEvidence::Lost);
    scene.census = census_of(&[
        (shard_record(1, 15, None), OWNER),
        (shard_record(3, 12, Some(14)), 14),
    ]);
    for at in 1..3 {
        end_owner_attach(&mut scene, at);
    }
    let live = (scene.shards[0].active).push(EventKind::Attach, host(12), ERA);
    live.unwrap();
    bind(&mut scene.shards[0].active, 12);
    let bounds = bounds_with(|config| {
        config.population_cap = 2;
        config.attach_starts_per_window = 1;
    });
    let plan = scene.plan_under(&bounds);
    assert!(withholds(&plan, 1), "{:?}", plan.steps);
    assert!(!plans_reserve(&plan, 3), "{:?}", plan.steps);
    let roomy = bounds_with(|config| {
        config.population_cap = 2;
        config.attach_starts_per_window = 3;
    });
    let plan = scene.plan_under(&roomy);
    assert!(
        withholds(&plan, 1) && plans_reserve(&plan, 3),
        "{:?}",
        plan.steps
    );
}

/// A fresh need the census refuses charges the tick's later starts only for a place the tick frees. In the first
/// three rows shard 1's entry names its lost standby at the record's target, so `Census::releases` keeps it and no
/// place frees for shard 2's fresh need; shard 1's replacement then takes the tick's one in-flight unit, its one
/// start credit, and the one role its candidate has left. With two refused fresh needs and one releasable entry, the
/// plan charges one fresh need, withholds that entry's re-reservation, and leaves the third in-flight unit to a lost
/// named standby's replacement. At a census above a lowered cap whose one releasable entry frees no place, the fresh
/// need charges nothing and still withholds that entry's re-reservation, and a lost named standby's replacement
/// takes the second in-flight unit.
#[test]
fn a_refused_fresh_need_no_place_frees_for_charges_no_later_start() {
    let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    let mut retained = fresh_scene();
    retained.shards[0] = records(1, OWNER, Some(14), volume_record());
    retained.verdicts.insert(14, HostEvidence::Lost);
    retained.census = census_of(&[(shard_record(1, OWNER, Some(14)), 14)]);
    let replaces = |scene: &Scene, bounds: &ZoneBounds| {
        let plan = scene.plan_under(bounds);
        assert_eq!(state_of(&plan, 2), refused);
        assert!(!plans_release(&plan, 1), "{:?}", plan.steps);
        plans_reserve(&plan, 1)
    };

    let one_unit = bounds_with(|config| {
        config.population_cap = 1;
        config.enroll_inflight_max = 1;
    });
    assert!(replaces(&retained, &one_unit));

    let mut opening = fresh_scene();
    opening.shards[0] = unattached(1, OWNER, Some(14), volume_record());
    opening.verdicts.insert(14, HostEvidence::Lost);
    opening.census = retained.census.clone();
    end_owner_attach(&mut opening, 1);
    let one_credit = bounds_with(|config| {
        config.population_cap = 1;
        config.attach_starts_per_window = 1;
    });
    let plan = opening.plan_under(&one_credit);
    assert_eq!(plan.starts.len(), 1, "{:?}", plan.steps);
    assert!(replaces(&opening, &one_credit));

    let mut one_role = fresh_scene();
    one_role.shards[0] = retained.shards[0].clone();
    one_role.verdicts.insert(14, HostEvidence::Lost);
    one_role.census = retained.census.clone();
    one_role
        .listing
        .hosts
        .retain(|entry| [OWNER, 12, 13, 14].contains(&entry.host.get()));
    one_role.listing.host_roles_max = 1;
    assert!(replaces(&one_role, &capped(1)));

    let mut two = fresh_scene();
    two.shards.push(records(3, 12, Some(14), volume_record()));
    two.shards.push(records(4, 19, None, volume_record()));
    for n in 3..=4 {
        two.listing.shards.push(shard_entry(n));
        two.volumes.push(listed(volume(n), &[]));
    }
    two.verdicts.insert(14, HostEvidence::Lost);
    two.verdicts.insert(19, HostEvidence::Lost);
    two.census = census_of(&[
        (shard_record(1, 15, None), OWNER),
        (shard_record(3, 12, Some(14)), 14),
    ]);
    let three_units = bounds_with(|config| {
        config.population_cap = 2;
        config.enroll_inflight_max = 3;
    });
    let plan = two.plan_under(&three_units);
    assert!(withholds(&plan, 1), "{:?}", plan.steps);
    assert!(plans_reserve(&plan, 3), "{:?}", plan.steps);
    assert_eq!((state_of(&plan, 2), state_of(&plan, 4)), (refused, refused));

    let mut lowered = two;
    lowered
        .shards
        .retain(|records| records.record.shard != shard(4));
    lowered
        .listing
        .shards
        .retain(|entry| entry.shard != shard(4));
    let two_units = bounds_with(|config| {
        config.population_cap = 1;
        config.enroll_inflight_max = 2;
    });
    let plan = lowered.plan_under(&two_units);
    assert!(withholds(&plan, 1), "{:?}", plan.steps);
    assert!(plans_reserve(&plan, 3), "{:?}", plan.steps);
    assert_eq!(state_of(&plan, 2), refused);
}

/// A census of shard 1's releasable entry, which names its owner at an earlier target, and shard 5's, which names
/// its lost owner 16 at an earlier target, so shard 5 queues a fresh start on its own entry. Shards 2 and 4 have
/// lost owners and no entry; host 12 holds a live attach of shard 1's volume and host 14 of shard 4's, and every
/// other candidate needs a new attach.
fn kept_entry_scene() -> Scene {
    let mut scene = fresh_scene();
    scene.shards.push(records(4, 19, None, volume_record()));
    scene.shards.push(records(5, 16, None, volume_record()));
    for n in 4..=5 {
        scene.listing.shards.push(shard_entry(n));
        scene.volumes.push(listed(volume(n), &[]));
    }
    scene.verdicts.insert(19, HostEvidence::Lost);
    scene.verdicts.insert(16, HostEvidence::Lost);
    scene.census = census_of(&[
        (shard_record(1, 15, None), OWNER),
        (shard_record(5, 15, None), 16),
    ]);
    for (at, live) in [(0, 12), (2, 14)] {
        let active = &mut scene.shards[at].active;
        active.push(EventKind::Attach, host(live), ERA).unwrap();
        bind(active, live);
    }
    scene
}

/// `admit` judges the fresh starts the census refuses after the fresh starts that hold a census entry, so the places
/// it charges for are the places the plan frees. Shard 5's fresh start on its own releasable entry takes the
/// window's one start credit and keeps the entry; one place is left to free, shard 1's. Shard 4's fresh need, whose
/// candidate holds a live attach, is counted and charged, and shard 1's re-reservation is withheld; shard 2's, which
/// needs a new attach, waits for a credit. With one role left on shard 4's candidate, which the entry of a shard
/// outside the directory names, a lost named standby's replacement on shard 3 leaves that host to shard 4. With two in-flight units and no credit limit, shard 5's start
/// and a lost named standby's replacement take the units, and the fresh needs without an entry charge nothing.
#[test]
fn a_refused_fresh_need_is_charged_after_the_fresh_starts_that_keep_an_entry() {
    let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    let scene = kept_entry_scene();
    let one_credit = bounds_with(|config| {
        config.population_cap = 2;
        config.attach_starts_per_window = 1;
    });
    let plan = scene.plan_under(&one_credit);
    assert!(withholds(&plan, 1), "{:?}", plan.steps);
    assert!(
        plans_reserve(&plan, 5) && !plans_release(&plan, 5),
        "{:?}",
        plan.steps
    );
    assert_eq!((state_of(&plan, 2), state_of(&plan, 4)), (refused, refused));

    let mut contended = kept_entry_scene();
    contended
        .shards
        .push(records(3, 15, Some(18), volume_record()));
    contended.listing.shards.push(shard_entry(3));
    contended.volumes.push(listed(volume(3), &[]));
    contended.verdicts.insert(18, HostEvidence::Lost);
    contended.census = census_of(&[
        (shard_record(1, 15, None), OWNER),
        (shard_record(3, 15, Some(18)), 18),
        (shard_record(5, 15, None), 16),
        (shard_record(9, 15, None), 14),
    ]);
    let active = &mut contended.shards[4].active;
    active.push(EventKind::Attach, host(14), ERA).unwrap();
    bind(active, 14);
    let one_role = bounds_with(|config| {
        config.population_cap = 4;
        config.attach_starts_per_window = 1;
        config.standbys_per_host_max = 2;
    });
    let plan = contended.plan_under(&one_role);
    assert!(withholds(&plan, 1), "{:?}", plan.steps);
    assert!(!plans_reserve(&plan, 3), "{:?}", plan.steps);
    assert_eq!(state_of(&plan, 4), refused);

    let mut units = kept_entry_scene();
    units.shards[0] = records(1, OWNER, Some(18), volume_record());
    units.verdicts.insert(18, HostEvidence::Lost);
    units.census = census_of(&[
        (shard_record(1, OWNER, Some(18)), 18),
        (shard_record(5, 15, None), 16),
    ]);
    let two_units = bounds_with(|config| {
        config.population_cap = 2;
        config.enroll_inflight_max = 2;
    });
    let plan = units.plan_under(&two_units);
    assert!(
        plans_reserve(&plan, 1) && plans_reserve(&plan, 5),
        "{:?}",
        plan.steps
    );
    assert!(releases(&plan).is_empty(), "{:?}", plan.steps);
    assert_eq!((state_of(&plan, 2), state_of(&plan, 4)), (refused, refused));
}

#[test]
fn a_withheld_shard_plans_no_reservation_designation_or_release_and_no_attach_record_or_end_but_its_target_s()
 {
    let kinds = |plan: &Plan| -> Vec<(u32, &str)> {
        let kind = |step: &Step| match step {
            Step::Reserve { .. } => "reserve",
            Step::RecordAttach { .. } => "record",
            Step::Attach { .. } => "attach",
            Step::Designate { .. } => "designate",
            other => panic!("{other:?}"),
        };
        let mut kinds: Vec<(u32, &str)> = (plan.steps.iter())
            .map(|step| (step.shard().get(), kind(step)))
            .collect();
        kinds.sort();
        kinds
    };
    let bounds = bounds_with(|_| {});
    let scene = hold_scene(0);
    let open = plan_withheld(&scene, &bounds, &[]);
    assert_eq!(open, scene.plan());
    assert_eq!(
        kinds(&open),
        [
            (1, "reserve"),
            (2, "designate"),
            (3, "attach"),
            (4, "record")
        ]
    );
    let other = OWNER + 14;
    let held = plan_withheld(
        &scene,
        &bounds,
        &[(1, other), (2, other), (3, other), (4, other)],
    );
    assert_eq!(
        kinds(&held),
        [(3, "attach")],
        "an attach record ends in a write-back of the shard record, which the outgoing owner's transfer write \
         replaces at the version it read, so under a hold the record waits and the attach request runs"
    );
    let own = plan_withheld(&scene, &bounds, &[(3, other), (4, 12)]);
    assert_eq!(
        kinds(&own),
        [
            (1, "reserve"),
            (2, "designate"),
            (3, "attach"),
            (4, "record")
        ],
        "the attach record of the transfer's own target runs under its hold"
    );
    assert!(held.starts.is_empty());
    let mut kept = open.shards.clone();
    kept[3].unit = Unit::Absent;
    assert_eq!(
        held.shards, kept,
        "a withheld shard keeps the state its assessment gave it, and the reserved host whose record waits \
         holds no unit"
    );
    assert_eq!((held.inflight, open.inflight), (2, 3));
    let mut stale = Scene::standby_needs(2);
    let slots = [(stale.shards[0].record, 16), (stale.shards[1].record, 18)];
    stale.census = census_of(&slots);
    for records in &mut stale.shards {
        records.record.attempts = 2;
    }
    stale.verdicts.insert(16, HostEvidence::Lost);
    stale.verdicts.insert(18, HostEvidence::Lost);
    stale.listing.zone_hold = true;
    assert_eq!(releases(&plan_withheld(&stale, &bounds, &[])), [1, 2]);
    assert_eq!(
        releases(&plan_withheld(&stale, &bounds, &[(1, other)])),
        [2]
    );
    let ended = |scene: &Scene, host: Host| {
        let end = Step::End {
            shard: shard(1),
            host,
            fenced: false,
        };
        let planned = |plan: &Plan| plan.steps.contains(&end);
        [
            planned(&plan_withheld(scene, &bounds, &[])),
            planned(&plan_withheld(scene, &bounds, &[(1, other)])),
            planned(&plan_withheld(scene, &bounds, &[(1, host.get())])),
        ]
    };
    let mut lost = Scene::standby_needs(1);
    lost.shards[0].active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(16), c_pair())])
    };
    lost.census = census_of(&[(lost.shards[0].record, 16)]);
    lost.verdicts.insert(16, HostEvidence::Lost);
    bind(&mut lost.shards[0].active, 16);
    assert_eq!(
        ended(&lost, host(16)),
        [true, false, true],
        "the end of a lost host's attach waits unless that host is the transfer's target"
    );
    let mut full = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
    bind(&mut full, c_host().get());
    bind(&mut full, 222);
    let full = Scene::new(vec![records(1, OWNER, None, full)]);
    assert_eq!(
        ended(&full, c_host()),
        [true, false, true],
        "the capacity end waits unless its host is the transfer's target"
    );
    let mut unwound = third_attached(false);
    let active = &mut unwound.shards[0].active;
    let seq = active.live(host(13)).unwrap();
    let event = active.events.iter_mut().find(|event| event.seq == seq);
    event.unwrap().kind = EventKind::Ended;
    unwound.volumes = vec![listed(volume(1), &[13])];
    let detach = Step::Detach {
        shard: shard(1),
        host: host(13),
    };
    let detaches = |withheld: &[(u32, u64)]| {
        let plan = plan_withheld(&unwound, &bounds, withheld);
        plan.steps.contains(&detach)
    };
    assert_eq!(
        [detaches(&[]), detaches(&[(1, other)]), detaches(&[(1, 13)])],
        [true, false, true],
        "a detach whose loop did not commit the end writes the shard record back, so it waits as the end does"
    );
}

/// Shard 1's start leads the queue. Withheld, it is left out before admission, so the one in-flight unit, or the
/// window's one start credit, goes to shard 2.
#[test]
fn a_withheld_start_takes_no_in_flight_unit_and_no_start_credit_from_the_next_start() {
    let scene = Scene::standby_needs(2);
    let shards = |plan: &Plan| -> (Vec<u32>, Vec<u32>) {
        let reserved = reserves(plan).iter().map(|(shard, _)| *shard).collect();
        let started = (plan.starts.iter())
            .map(|(shard, ..)| shard.get())
            .collect();
        (reserved, started)
    };
    let unit = bounds_with(|config| config.enroll_inflight_max = 1);
    assert_eq!(
        shards(&plan_withheld(&scene, &unit, &[])),
        (vec![1], vec![1])
    );
    assert_eq!(
        shards(&plan_withheld(&scene, &unit, &[(1, 20)])),
        (vec![2], vec![2])
    );
    let credit = bounds_with(|config| config.attach_starts_per_window = 1);
    assert_eq!(
        shards(&plan_withheld(&scene, &credit, &[])),
        (vec![1], vec![1])
    );
    assert_eq!(
        shards(&plan_withheld(&scene, &credit, &[(1, 20)])),
        (vec![2], vec![2])
    );
}

/// The census holds its two entries at a cap of two. Shard 1 is withheld and its stale entry names a lost host, an
/// entry the plan would release. Shard 2's entry at its record's target names a lost host, so its replacement
/// reserves on that entry. Shard 3 needs a fresh host and has no entry. The withheld entry frees no place, so shard
/// 3's start is charged nothing and shard 2's replacement takes the one in-flight unit.
#[test]
fn a_withheld_shard_s_entry_is_no_place_a_fresh_start_can_count_on() {
    let mut scene = Scene::new(vec![
        records(1, OWNER, None, volume_record()),
        records(2, OWNER, None, volume_record()),
        records(3, 13, None, volume_record()),
    ]);
    scene.census = census_of(&[(scene.shards[0].record, 16), (scene.shards[1].record, 18)]);
    scene.shards[0].record.attempts = 2;
    for lost in [13, 16, 18] {
        scene.verdicts.insert(lost, HostEvidence::Lost);
    }
    let bounds = bounds_with(|config| {
        config.population_cap = 2;
        config.enroll_inflight_max = 1;
    });
    let plan = plan_withheld(&scene, &bounds, &[(1, 20)]);
    assert_eq!(
        state_of(&plan, 3),
        (ShardState::NoCandidate, Some(Blocker::CensusFull))
    );
    assert!(releases(&plan).is_empty());
    let reserved: Vec<u32> = reserves(&plan).iter().map(|(shard, _)| *shard).collect();
    assert_eq!(reserved, [2], "{:?}", plan.steps);
}

#[test]
fn a_reserved_host_a_transfer_s_hold_keeps_back_claims_no_unit_and_asks_for_one_behind_the_hold() {
    use crate::failover::zone_loop::status::Limit;
    let mut scene = returning_slot(records(1, OWNER, None, volume_record()));
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    let reserved = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Reserved,
        host: host(12),
    };
    let record = Step::RecordAttach {
        shard: shard(1),
        host: host(12),
        target: Target::of(&scene.shards[0].record),
    };
    let slot = |plan: &Plan| {
        let row = plan.shards[0];
        let records = plan.steps.contains(&record);
        (row.state, row.blocker, row.unit, row.limit, records)
    };
    let started = |plan: &Plan| -> Vec<u32> {
        let reserved = reserves(plan);
        reserved.iter().map(|(shard, _)| *shard).collect()
    };
    let open = plan_withheld(&scene, &one, &[]);
    assert_eq!(
        slot(&open),
        (reserved, None, Unit::Held, None, true),
        "{:?}",
        open.shards
    );
    assert_eq!((open.inflight, started(&open)), (1, vec![]));
    let held = plan_withheld(&scene, &one, &[(1, 13)]);
    assert_eq!(
        started(&held),
        [2],
        "shard 2's start takes the one unit under the hold of shard 1: {:?}",
        held.shards
    );
    assert_eq!(
        slot(&held),
        (reserved, None, Unit::Absent, None, false),
        "{:?}",
        held.shards
    );
    let taking = host(reserves(&held)[0].1);
    assert_eq!(held.inflight, 0);
    assert_eq!(held.taken, [(shard(2), taking)]);
    assert_eq!(held.shards[1].limit, None);
    let own = plan_withheld(&scene, &one, &[(1, 12)]);
    assert_eq!(
        slot(&own),
        (reserved, None, Unit::Held, None, true),
        "the hold's own target keeps its unit and its attach record: {:?}",
        own.shards
    );
    let mut units: Vec<_> = held.units(&scene.census).collect();
    assert_eq!(units, []);
    let free = scene.plan_holding(&one, &units);
    assert_eq!(
        slot(&free),
        (reserved, None, Unit::Held, None, true),
        "behind the hold the slot asks and takes the unit that is free: {:?}",
        free.shards
    );
    assert_eq!(free.inflight, 1);
    units.push((shard(2), taking, Target::of(&scene.shards[1].record)));
    scene.census = census_of(&[
        (shard_record(1, OWNER, None), 12),
        (scene.shards[1].record, taking.get()),
    ]);
    let behind = scene.plan_holding(&one, &units);
    assert_eq!(
        slot(&behind),
        (
            reserved,
            None,
            Unit::Waiting,
            Some(Limit::EnrollInflightMax),
            false
        ),
        "behind the hold the slot asks and waits while shard 2 holds the one unit: {:?}",
        behind.shards
    );
    assert_eq!((behind.shards[1].unit, behind.inflight), (Unit::Held, 1));
    let standing = plan_withheld(&scene, &one, &[(1, 13)]);
    assert_eq!(
        slot(&standing),
        (reserved, None, Unit::Absent, None, false),
        "{:?}",
        standing.shards
    );
    assert_eq!(
        (standing.shards[1].unit, standing.inflight),
        (Unit::Held, 1)
    );
}

/// Shard 1 of a live owner with its census entry naming host 16 at the record's target, or an earlier one with
/// `stale`, and the record naming 16 its standby with `named`. Host 16 reads live and holds an attach of the active
/// volume that `history` closes.
fn closed_history(named: bool, stale: bool, history: impl Fn(&mut VolumeRecord, Host)) -> Scene {
    let standby = named.then_some(16);
    let mut scene = Scene::new(vec![records(1, OWNER, standby, volume_record())]);
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    if stale {
        scene.shards[0].record.attempts = 2;
    }
    let active = &mut scene.shards[0].active;
    if active.live(host(16)).is_none() {
        active.push(EventKind::Attach, host(16), ERA).unwrap();
    }
    history(active, host(16));
    assert!(active.live(host(16)).is_none());
    assert_eq!(
        Closed::of(active, host(16), bounds_with(|_| {}).bounds()),
        Some(Closed::OwnEntry)
    );
    scene
}

/// ATTACH-EVIDENCE, ONE-CANDIDATE-PER-SLOT: a census entry whose host's own entries close any new attach of the
/// active volume (`Closed::OwnEntry`: a latest detach or force-detach, or a retained ended attach) yields its slot.
/// Named or not, at the record's target or an earlier one, the plan reserves the shard for another host or releases
/// the entry, and never leaves the shard closed on host 16.
#[test]
fn an_entry_host_whose_own_history_closes_its_attach_yields_the_slot() {
    let detach = |volume: &mut VolumeRecord, at: Host| {
        volume.push(EventKind::Detach, at, ERA).unwrap();
    };
    let force = |volume: &mut VolumeRecord, at: Host| {
        volume.push(EventKind::Force, at, ERA).unwrap();
    };
    let ended_then_detached = |volume: &mut VolumeRecord, at: Host| {
        let seq = volume.live(at).unwrap();
        let event = volume.events.iter_mut().find(|event| event.seq == seq);
        event.unwrap().kind = EventKind::Ended;
        volume.push(EventKind::Detach, at, ERA).unwrap();
    };
    type History<'a> = &'a dyn Fn(&mut VolumeRecord, Host);
    let histories: [(&str, History); 3] = [
        ("detach", &detach),
        ("force", &force),
        ("ended then detached", &ended_then_detached),
    ];
    for (name, history) in histories {
        for named in [true, false] {
            for stale in [false, true] {
                let plan = closed_history(named, stale, history).plan();
                let elsewhere = reserves(&plan).iter().any(|&(at, to)| at == 1 && to != 16);
                let case = format!("{name}, named {named}, stale {stale}");
                assert!(
                    elsewhere || releases(&plan).contains(&1),
                    "{case}: {:?} {:?}",
                    state_of(&plan, 1),
                    plan.steps
                );
                assert_ne!(
                    state_of(&plan, 1),
                    (ShardState::Closed, Some(Blocker::AttachClosed)),
                    "{case}"
                );
            }
        }
    }
}

/// A census entry at the record's target names host 16, which holds no event of the active volume. Host 16's report
/// shows a build era below `MIN_ERA`, or the active volume's listing already shows its instance: the attach record
/// the actuator would refuse (`Alarm(Era)`, `Wait(Binding)`) is no step of the plan, as `Zone::choose` passes over such
/// a host for a new attach, and the shard reads `NoEligibleHost`. Host 12, which neither check stops, gets its
/// `RecordAttach`.
#[test]
fn a_bare_slot_whose_host_cannot_take_a_new_attach_plans_no_attach_record() {
    let scene = |slot: u64, change: &dyn Fn(&mut Scene)| {
        let mut scene = Scene::new(vec![records(1, OWNER, None, volume_record())]);
        scene.census = census_of(&[(scene.shards[0].record, slot)]);
        change(&mut scene);
        scene
    };
    let below = |scene: &mut Scene| {
        scene.reports.get_mut(&16).unwrap().host.build.era = crate::failover::records::MIN_ERA - 1;
    };
    let shown = |scene: &mut Scene| {
        scene.volumes = vec![listed(volume(1), &[OWNER, 16])];
    };
    let records_attach = |plan: &Plan, at: u64| {
        (plan.steps.iter())
            .any(|step| matches!(step, Step::RecordAttach { host: h, .. } if *h == host(at)))
    };
    let open = scene(12, &|scene| {
        below(scene);
        shown(scene);
        let active = &mut scene.shards[0].active;
        let seq = active.live(host(OWNER)).unwrap();
        let entry = active.events.iter_mut().find(|event| event.seq == seq);
        entry.unwrap().instance = Some(instance(OWNER));
    })
    .plan();
    assert!(records_attach(&open, 12), "{:?}", open.steps);
    assert_eq!(open.shards[0].unit, Unit::Held);
    for (name, change) in [("era", &below as &dyn Fn(&mut Scene)), ("listed", &shown)] {
        let plan = scene(16, change).plan();
        assert!(!records_attach(&plan, 16), "{name}: {:?}", plan.steps);
        assert_eq!(plan.shards[0].unit, Unit::Absent, "{name}");
        let reserved = ShardState::Enrolling {
            need: Need::Standby,
            phase: EnrollPhase::Reserved,
            host: host(16),
        };
        assert_eq!(
            state_of(&plan, 1),
            (reserved, Some(Blocker::NoEligibleHost)),
            "{name}"
        );
    }
}

#[test]
fn a_plan_copies_the_record_for_a_first_record_s_check_only_where_it_holds_an_entry_to_bind() {
    let scene = |bound: bool| {
        let mut scene = Scene::new(vec![records(1, OWNER, None, volume_record())]);
        scene.census = census_of(&[(scene.shards[0].record, 12)]);
        scene.volumes = vec![listed(volume(1), &[OWNER])];
        let active = &mut scene.shards[0].active;
        let seq = active.live(host(OWNER)).unwrap();
        let entry = active.events.iter_mut().find(|event| event.seq == seq);
        entry.unwrap().instance = bound.then(|| instance(OWNER));
        scene
    };
    let allocations = |scene: &Scene| {
        let observation = scene.observation();
        let bounds = bounds_with(|_| {});
        let starts = BTreeMap::new();
        let before = crate::instrument::allocations();
        let plan = plan_at(&observation, &bounds, START, &starts, false);
        let made = crate::instrument::allocations() - before;
        let recording =
            |step: &Step| matches!(step, Step::RecordAttach { host: h, .. } if *h == host(12));
        assert!(plan.steps.iter().any(recording), "{:?}", plan.steps);
        made
    };
    let (bound, unbound) = (allocations(&scene(true)), allocations(&scene(false)));
    assert!(bound < unbound, "{bound} {unbound}");
}

fn owner_binds(scene: &mut Scene, named: Option<u64>) {
    let active = &mut scene.shards[0].active;
    let seq = active.live(host(OWNER)).unwrap();
    let entry = active.events.iter_mut().find(|event| event.seq == seq);
    entry.unwrap().instance = named.map(instance);
}

fn records_attach(plan: &Plan) -> bool {
    let recording = |step: &Step| matches!(step, Step::RecordAttach { .. });
    plan.steps.iter().any(recording)
}

#[test]
fn a_start_passes_over_a_candidate_whose_directory_instance_an_entry_binds() {
    let scene = |named: u64| {
        let mut scene = Scene::new(vec![records(1, OWNER, None, volume_record())]);
        owner_binds(&mut scene, Some(named));
        scene
    };
    assert_eq!(reserves(&scene(OWNER).plan()), [(1, 12)], "control");
    assert_eq!(reserves(&scene(12).plan()), [(1, 16)]);
    let ended = |bound: u64| {
        let mut scene = scene(OWNER);
        let active = &mut scene.shards[0].active;
        pinned_ended(active, 223);
        active.events.last_mut().unwrap().instance = Some(instance(bound));
        reserves(&scene.plan())
    };
    assert_eq!(ended(223), [(1, 12)], "control");
    assert_eq!(ended(12), [(1, 16)], "an ended entry binds the instance");
}

#[test]
fn a_full_volume_ends_no_attach_for_an_entry_host_whose_directory_instance_an_entry_binds() {
    let end = Step::End {
        shard: shard(1),
        host: c_host(),
        fenced: false,
    };
    let shut = (ShardState::Closed, Some(Blocker::AttachClosed));
    let slotted = |named: u64| {
        let mut volume = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
        bind(&mut volume, c_host().get());
        bind(&mut volume, 222);
        let mut scene = Scene::new(vec![records(1, OWNER, None, volume)]);
        scene.census = census_of(&[(scene.shards[0].record, 12)]);
        owner_binds(&mut scene, Some(named));
        scene
    };
    let displacing = |named: u64| {
        let mut volume = lineage(&[(c_host(), c_pair())]);
        bind(&mut volume, c_host().get());
        let mut scene = Scene::new(vec![records(1, OWNER, Some(13), volume)]);
        scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
        owner_binds(&mut scene, Some(named));
        scene
    };
    let scenes: [(&str, &dyn Fn(u64) -> Scene); 2] = [
        ("an entry host", &slotted),
        (
            "an entry host that displaces the named standby",
            &displacing,
        ),
    ];
    for (name, scene) in scenes {
        let open = scene(OWNER).plan();
        assert_eq!(open.steps, [end], "{name}: control");
        assert_eq!(state_of(&open, 1), shut, "{name}: control");
        let barred = scene(12).plan();
        assert_eq!(barred.steps, [], "{name}");
        assert_eq!(state_of(&barred, 1), shut, "{name}");
    }
}

#[test]
fn a_bare_slot_that_takes_no_attach_record_holds_no_in_flight_unit() {
    let scene = |slot: u64| {
        let mut scene = Scene::new(vec![records(1, OWNER, None, volume_record())]);
        scene.census = census_of(&[(scene.shards[0].record, slot)]);
        scene
    };
    let bounds = bounds_with(|_| {});
    let reads = |plan: &Plan| (plan.shards[0].unit, records_attach(plan));
    assert_eq!(reads(&scene(12).plan()), (Unit::Held, true), "control");
    let elsewhere = plan_moving(&scene(12), &bounds, &[13]);
    assert_eq!(reads(&elsewhere), (Unit::Held, true), "another host's move");
    for moving in [Moves::Known([host(12)].into()), Moves::Unknown] {
        let held = plan_under_moves(&scene(12), &bounds, &moving);
        assert_eq!(reads(&held), (Unit::Absent, false), "{moving:?}");
        let reserved = ShardState::Enrolling {
            need: Need::Standby,
            phase: EnrollPhase::Reserved,
            host: host(12),
        };
        let expected = (reserved, Some(Blocker::NoEligibleHost));
        assert_eq!(state_of(&held, 1), expected, "{moving:?}");
    }
}

#[test]
fn a_parked_slot_stays_parked_while_its_host_holds_no_report() {
    let mut scene = Scene::new(vec![records(1, OWNER, None, volume_record())]);
    scene.census = census_of(&[(scene.shards[0].record, 12)]);
    owner_binds(&mut scene, None);
    scene.volumes = vec![listed(volume(1), &[OWNER, 99])];
    let reserved = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Reserved,
        host: host(12),
    };
    let reads = |plan: &Plan| (state_of(plan, 1), plan.shards[0].unit, records_attach(plan));
    let parked = ((reserved, None), Unit::Absent, false);
    assert_eq!(reads(&scene.plan()), parked, "control");
    scene.reports.remove(&12);
    assert_eq!(reads(&scene.plan()), parked);
    scene.volumes = vec![listed(volume(1), &[OWNER])];
    assert_eq!(reads(&scene.plan()), ((reserved, None), Unit::Held, true));
}

/// A named standby whose live attach of the active volume holds no enrolled pair cannot take over, since the takeover
/// refuses `Local::Unenrolled` before its write. Whether the census entry names that standby, names another host or
/// is absent, the shard reads unprotected and enrolls a standby on the census entry's host, or on the named standby
/// where no entry stands; with its owner lost or its owner's attach ended, the shard needs a fresh host, and the
/// enrollment continues on the same host in the same phase as that need.
#[test]
fn a_named_standby_without_an_enrolled_pair_protects_nothing_and_leaves_a_lost_owner_a_fresh_need()
{
    let ended_owner = |scene: &mut Scene| {
        let active = &mut scene.shards[0].active;
        let (seq, _) = active.latest(host(OWNER)).unwrap();
        let entry = active.events.iter_mut().find(|event| event.seq == seq);
        entry.unwrap().kind = EventKind::Ended;
    };
    for (slot, owner_gone) in [
        (Some(13), false),
        (Some(13), true),
        (Some(12), false),
        (None, false),
    ] {
        let mut scene = Scene::new(vec![reattached(1, 13)]);
        assert!(scene.shards[0].active.live(host(13)).is_some());
        assert!(scene.shards[0].active.enrolled(host(13)).is_none());
        if let Some(named) = slot {
            scene.census = census_of(&[(shard_record(1, OWNER, None), named)]);
        }
        let target = Target::of(&scene.shards[0].record);
        let (phase, step) = match slot {
            Some(13) => (
                EnrollPhase::Recorded,
                Some(Step::Attach {
                    shard: shard(1),
                    host: host(13),
                    target,
                }),
            ),
            Some(named) => (
                EnrollPhase::Reserved,
                Some(Step::RecordAttach {
                    shard: shard(1),
                    host: host(named),
                    target,
                }),
            ),
            None => (EnrollPhase::Unreserved, None),
        };
        let enrolling = |need| ShardState::Enrolling {
            need,
            phase,
            host: host(slot.unwrap_or(13)),
        };
        let live = scene.plan();
        assert!(!live.shards[0].protected, "slot {slot:?}: {live:?}");
        let standby = enrolling(Need::Standby);
        assert_eq!(state_of(&live, 1).0, standby, "slot {slot:?}");
        if owner_gone {
            ended_owner(&mut scene);
        } else {
            scene.verdicts.insert(OWNER, HostEvidence::Lost);
        }
        let plan = scene.plan();
        assert!(!plan.shards[0].protected, "slot {slot:?}");
        let fresh = (enrolling(Need::Fresh), None);
        assert_eq!(state_of(&plan, 1), fresh, "slot {slot:?}");
        match step {
            Some(step) => assert!(plan.steps.contains(&step), "{:?}", plan.steps),
            None => assert_eq!(reserves(&plan).len(), 1, "{:?}", plan.steps),
        }
    }
}

/// A current census entry that names the record's standby before its pair enrolls holds an in-flight unit in both
/// the recorded and the bare phase: at a limit of one, it leaves no unit to a new reservation or to another entry
/// at its record's target, which counts no unit beside it and takes no attach entry.
#[test]
fn a_current_slot_naming_an_unfinished_standby_holds_an_in_flight_unit() {
    let one = bounds_with(|config| config.enroll_inflight_max = 1);
    for (recorded, beside) in [(true, false), (false, false), (true, true)] {
        let named = match recorded {
            true => reattached(1, 13),
            false => unattached(1, OWNER, Some(13), volume_record()),
        };
        let mut scene = Scene::new(vec![named, records(2, OWNER, None, volume_record())]);
        let mut slots = vec![(scene.shards[0].record, 13)];
        if beside {
            slots.push((scene.shards[1].record, 12));
        }
        scene.census = census_of(&slots);
        let plan = scene.plan_under(&one);
        let case = format!("recorded {recorded} beside {beside}: {:?}", plan.steps);
        assert_eq!(plan.inflight, 1, "{case}");
        assert!(reserves(&plan).is_empty(), "{case}");
        let target = Target::of(&scene.shards[0].record);
        let first = match recorded {
            true => Step::Attach {
                shard: shard(1),
                host: host(13),
                target,
            },
            false => Step::RecordAttach {
                shard: shard(1),
                host: host(13),
                target,
            },
        };
        assert!(plan.steps.contains(&first), "{case}");
        let second =
            |step: &Step| matches!(step, Step::RecordAttach { shard: at, .. } if *at == shard(2));
        assert!(!plan.steps.iter().any(second), "{case}");
    }
}

/// With no census entry, a named standby whose live attach holds no enrolled pair stays the one host the shard's
/// start may reserve, the incumbent `Population::admit` judges: the standby start under a live owner reserves it, and
/// so does the fresh start under a lost owner. The plan reserves it with its attach in the stuck set as well: nothing
/// ends a named standby's attach and no other host may take the entry, so a bar on it would leave the shard without
/// a reservation. While `Zone::choose` refuses it for its recovery headroom the plan reserves no other host, whose
/// reservation the reconciler would refuse `Taken` on every tick.
#[test]
fn an_unenrolled_named_standby_without_a_census_entry_is_the_only_host_its_shard_reserves() {
    let mut scene = Scene::new(vec![reattached(1, 13)]);
    let live = scene.plan();
    assert_eq!(reserves(&live), [(1, 13)]);
    let reserving = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(13),
    };
    assert_eq!(state_of(&live, 1), (reserving, None));
    scene.verdicts.insert(OWNER, HostEvidence::Lost);
    assert_eq!(reserves(&scene.plan()), [(1, 13)]);
    let active = &scene.shards[0].active;
    let stuck = BTreeSet::from([(active.volume, active.live(host(13)).unwrap())]);
    let bounds = bounds_with(|_| {});
    let exposure = Exposure::default();
    let context = Context {
        bounds: &bounds,
        now_us: START,
        tick: 1,
        warming: false,
        starts: &BTreeMap::new(),
        exposure: &exposure,
        stuck: &stuck,
        overdue: &BTreeSet::new(),
        silent: &BTreeSet::new(),
        orphaned: &BTreeSet::new(),
        due: &BTreeSet::new(),
        slots: &Slots::default(),
        units: &counted(&scene.observation()),
        withheld: &BTreeMap::new(),
        unissued: &BTreeMap::new(),
        debts: &Debts::default(),
        moving: &Moves::NONE,
        unproven: &BTreeSet::new(),
        lapsed: &BTreeSet::new(),
        kept: &BTreeSet::new(),
        replacing: &BTreeSet::new(),
        stalled: &BTreeSet::new(),
        fenced: &BTreeSet::new(),
        taking: &BTreeSet::new(),
    };
    let plan = plan(&scene.observation(), &context);
    assert_eq!(reserves(&plan), [(1, 13)], "{:?}", plan.shards);
    let fresh = ShardState::Enrolling {
        need: Need::Fresh,
        phase: EnrollPhase::Unreserved,
        host: host(13),
    };
    assert_eq!(state_of(&plan, 1), (fresh, None));
    assert!(!plan.shards[0].protected);
    let cramped = report_of(host(13), Gauge::known(0, 64), Gauge::known(2, 2));
    scene.reports.insert(13, cramped);
    let plan = scene.plan();
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
    assert_eq!(state_of(&plan, 1), refused);
    assert!(!plan.shards[0].protected);
    let records = &scene.shards[0];
    let ended = |at| crate::failover::standbys::standby_ended(&records.record, &records.active, at);
    let admitted = Population { cap: 64 }.admit(
        &scene.census,
        &records.record,
        &roomy(host(12)),
        Attach::Open,
        |_| None,
        ended,
    );
    assert_eq!(admitted, Err(crate::failover::standbys::Refusal::Taken));
}

/// SLOT-HOST with an unfinished named standby. Shard 1's census entry names host 12, which reads `Lost`, and the
/// record names standby 13, whose live attach holds no enrolled pair. Under a live and under a lost owner the plan
/// reserves host 13 and no other host; with host 13's recovery gauge full it plans no step and the shard reads
/// `NoCandidate` under `Headroom`. `Population::admit` admits host 16 to the same entry under the same loss evidence.
#[test]
fn a_failed_entry_hosts_entry_goes_to_the_unfinished_named_standby_alone() {
    for owner in [HostEvidence::Live, HostEvidence::Lost] {
        let need = match owner {
            HostEvidence::Live => Need::Standby,
            _ => Need::Fresh,
        };
        let mut scene = displaced_from_a_lost_slot_host();
        scene.verdicts.insert(OWNER, owner);
        let target = Target::of(&scene.shards[0].record);
        let plan = scene.plan();
        let reserve = Step::Reserve {
            shard: shard(1),
            host: host(13),
            target,
        };
        assert_eq!(plan.steps, [reserve], "{need:?}");
        let reserving = ShardState::Enrolling {
            need,
            phase: EnrollPhase::Unreserved,
            host: host(13),
        };
        assert_eq!(state_of(&plan, 1), (reserving, None));
        assert!(!plan.shards[0].protected, "{need:?}");
        let full = report_of(host(13), Gauge::known(0, 64), Gauge::known(2, 2));
        scene.reports.insert(13, full);
        let plan = scene.plan();
        assert!(plan.steps.is_empty(), "{need:?}: {:?}", plan.steps);
        let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
        assert_eq!(state_of(&plan, 1), refused, "{need:?}");
        assert!(!plan.shards[0].protected, "{need:?}");
        let record = &scene.shards[0].record;
        let lost = |at: Host| scene.verdicts[&at.get()] == HostEvidence::Lost;
        let census = Population { cap: 64 }.admit(
            &scene.census,
            record,
            &roomy(host(16)),
            Attach::Open,
            |_| None,
            lost,
        );
        let entry = census.unwrap().unwrap().slot(shard(1)).unwrap();
        assert_eq!((entry.host, entry.target), (host(16), target), "{need:?}");
    }
}

/// SLOT-HOST while the named standby cannot take over. Shard 1's record names standby 13, whose live attach holds no
/// enrolled pair, and its census entry names the live host 12 at the record's target. Host 12 takes its attach
/// record only while `Zone::choose` accepts it: with its recovery gauge full the shard carries `Headroom`, and with
/// shard 2 unread under a role limit of one it carries `PerHostCap`. Either refusal plans no step for shard 1, under
/// a live and under a lost owner, and the entry then holds no in-flight unit.
#[test]
fn an_entry_host_that_choose_refuses_takes_no_step_while_the_named_standby_holds_no_enrolled_pair()
{
    let displaced = |owner: HostEvidence| {
        let mut scene = Scene::new(vec![
            reattached(1, 13),
            records(2, 20, Some(15), volume_record()),
        ]);
        scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
        scene.verdicts.insert(OWNER, owner);
        scene.listing.host_roles_max = 1;
        scene
    };
    let unread = |scene: &Scene| {
        let mut observation = scene.observation();
        let unavailable = Source::Store(StoreError::Unavailable);
        observation.zone.as_mut().unwrap().shards[1].records = Err(unavailable);
        plan_with(&observation, &bounds_with(|_| {}))
    };
    for owner in [HostEvidence::Live, HostEvidence::Lost] {
        let need = match owner {
            HostEvidence::Live => Need::Standby,
            _ => Need::Fresh,
        };
        let scene = displaced(owner);
        assert!(scene.shards[0].active.live(host(13)).is_some());
        assert!(scene.shards[0].active.enrolled(host(13)).is_none());
        let record = Step::RecordAttach {
            shard: shard(1),
            host: host(12),
            target: Target::of(&scene.shards[0].record),
        };
        let reserved = ShardState::Enrolling {
            need,
            phase: EnrollPhase::Reserved,
            host: host(12),
        };
        let plan = scene.plan();
        assert_eq!(plan.steps, [record], "{need:?}");
        assert_eq!(state_of(&plan, 1), (reserved, None), "{need:?}");
        assert_eq!((plan.inflight, plan.shards[0].protected), (1, false));
        let mut tight = displaced(owner);
        let full = report_of(host(12), Gauge::known(0, 64), Gauge::known(2, 2));
        tight.reports.insert(12, full);
        let refusals = [
            (tight.plan(), Blocker::Headroom),
            (unread(&scene), Blocker::PerHostCap),
        ];
        for (plan, blocker) in refusals {
            assert!(plan.steps.is_empty(), "{need:?}: {:?}", plan.steps);
            assert_eq!(state_of(&plan, 1), (reserved, Some(blocker)), "{need:?}");
            assert_eq!((plan.inflight, plan.shards[0].protected), (0, false));
        }
    }
}

/// A named standby with no census entry whose live unenrolled attach the loop's sighting clock reads stuck. While the
/// record names host 13 standby, `Zone::ends` leaves its attach out and `Zone::stuck` exempts its entry, so
/// `Zone::choose` takes it as the shard's one host: under a live and under a lost owner the plan's one step reserves
/// host 13. Once host 13 reads `Lost` the plan reserves another host and still ends no attach. The attach ends
/// through `Zone::ends` when the record names another standby.
#[test]
fn a_slotless_named_standbys_stuck_attach_ends_only_once_the_record_names_another_standby() {
    let mut scene = Scene::new(vec![reattached(1, 13)]);
    bind(&mut scene.shards[0].active, 13);
    let seq = scene.shards[0].active.live(host(13)).unwrap();
    assert_eq!(end_ready(&scene.shards[0].active, host(13)), Some(seq));
    let mut cell = super::actuate::Cell::new(6, 1);
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let observation = scene.observation();
    assert!(cell.zone.stuck(&observation, START).is_empty());
    let stuck = cell.zone.stuck(&observation, START + stuck_us);
    assert_eq!(stuck, BTreeSet::from([(volume(1), seq)]));
    let target = Target::of(&scene.shards[0].record);
    for owner in [HostEvidence::Live, HostEvidence::Lost] {
        let need = match owner {
            HostEvidence::Live => Need::Standby,
            _ => Need::Fresh,
        };
        let reserve = |at: u64| Step::Reserve {
            shard: shard(1),
            host: host(at),
            target,
        };
        let reserving = |at: u64| ShardState::Enrolling {
            need,
            phase: EnrollPhase::Unreserved,
            host: host(at),
        };
        scene.verdicts.insert(OWNER, owner);
        scene.verdicts.insert(13, HostEvidence::Live);
        let plan = plan_stuck(&scene, &stuck);
        assert_eq!(plan.steps, [reserve(13)], "{owner:?}");
        assert_eq!(state_of(&plan, 1), (reserving(13), None), "{owner:?}");
        assert!(!plan.shards[0].protected, "{owner:?}");
        scene.verdicts.insert(13, HostEvidence::Lost);
        let plan = plan_stuck(&scene, &stuck);
        assert_eq!(plan.steps, [reserve(12)], "{owner:?}");
        assert_eq!(state_of(&plan, 1), (reserving(12), None), "{owner:?}");
        assert!(!plan.shards[0].protected, "{owner:?}");
    }
    let mut renamed = scene;
    renamed.verdicts.insert(OWNER, HostEvidence::Live);
    let active = &mut renamed.shards[0].active;
    active.push(EventKind::Attach, host(12), ERA).unwrap();
    enrolled(active, host(12));
    renamed.shards[0].record.standby = Some(host(12));
    renamed.volumes = vec![listed(volume(1), &[12])];
    for verdict in [HostEvidence::Live, HostEvidence::Lost] {
        renamed.verdicts.insert(13, verdict);
        let plan = plan_stuck(&renamed, &stuck);
        let end = Step::End {
            shard: shard(1),
            host: host(13),
            fenced: false,
        };
        assert_eq!(plan.steps, [end], "{verdict:?}");
        assert_eq!(state_of(&plan, 1), (ShardState::Protected, None));
        assert!(plan.shards[0].protected, "{verdict:?}");
    }
}

/// A named standby's current slot whose live unenrolled attach stands at a full pair set reads `Closed` under
/// `PairCap` and holds no in-flight unit: at `enroll_inflight_max = 1` a second shard that needs a standby reserves.
/// With room for one more pair the same slot still enrolls, holds the unit, and the second shard reserves nothing.
#[test]
fn a_named_standby_slot_at_a_full_pair_set_holds_no_inflight_unit() {
    let scene = || {
        let mut scene = Scene::new(vec![
            reattached(1, 16),
            records(2, OWNER, None, volume_record()),
        ]);
        let volume = &mut scene.shards[0].active;
        for outside in 50.. {
            if volume.pairs.len() >= 3 {
                break;
            }
            pinned_ended(volume, outside);
            let pinned = volume.pairs.last_mut().unwrap();
            pinned.pair = crate::failover::evidence::Pair {
                exhid: crate::failover::evidence_tests::exhid(outside as u8),
                key: attachment_key(pinned.attach).unwrap(),
            };
        }
        assert_eq!(volume.pairs.len(), 3);
        assert!(volume.live(host(16)).is_some() && volume.enrolled(host(16)).is_none());
        assert!(VolumeRecord::decode(&volume.encode()).is_ok());
        scene.census = census_of(&[(scene.shards[0].record, 16)]);
        scene
    };
    let bounds = |registrant_max| {
        bounds_with(|config| {
            config.enroll_inflight_max = 1;
            config.owner.registrant_max = registrant_max;
        })
    };
    let plan = scene().plan_under(&bounds(3));
    assert_eq!(closed_of(&plan, 1), Some(Closed::PairCap));
    assert_eq!(plan.inflight, 0, "{:?}", plan.steps);
    let reserved: Vec<u32> = reserves(&plan).iter().map(|&(at, _)| at).collect();
    assert_eq!(reserved, [2], "{:?}", plan.steps);
    let plan = scene().plan_under(&bounds(4));
    assert_eq!(closed_of(&plan, 1), None);
    assert_eq!(plan.inflight, 1, "{:?}", plan.steps);
    assert!(reserves(&plan).is_empty(), "{:?}", plan.steps);
}

/// `volume` with a live attach of host `n` bound to its instance, its pair enrolled under the entry's key when
/// `paired`.
fn live_attach(volume: &mut VolumeRecord, n: u64, paired: bool) {
    volume.push(EventKind::Attach, host(n), ERA).unwrap();
    bind(volume, n);
    if paired {
        enrolled(volume, host(n));
    }
}

/// `volume` with an ended entry of host 223 whose pair stays recorded under the entry's key, as an end leaves it
/// until the owner drops the pair.
fn ended_with_its_pair(volume: &mut VolumeRecord) {
    pinned_ended(volume, 223);
    let pinned = volume.pairs.last_mut().unwrap();
    pinned.pair = crate::failover::evidence::Pair {
        exhid: crate::failover::evidence_tests::exhid(223),
        key: attachment_key(pinned.attach).unwrap(),
    };
}

/// `scene` with its one volume listed as attached to each host that holds a live attach of it.
fn listed_live(mut scene: Scene) -> Scene {
    let active = &scene.shards[0].active;
    assert!(VolumeRecord::decode(&active.encode()).is_ok());
    let live: Vec<u64> = active.live_hosts().map(|host| host.get()).collect();
    scene.volumes = vec![listed(active.volume, &live)];
    scene
}

/// Shard 1 on a full volume under live owner 11: the record names standby 16, whose live attach holds no enrolled
/// pair, host `third` holds a live, bound, enrolled attach in no role, and an ended entry of host 223 keeps its pair,
/// so three pairs stand recorded. The census names the standby at the record's target.
fn standby_at_a_full_pair_set(third: u64) -> Scene {
    let mut active = volume_record();
    live_attach(&mut active, third, true);
    ended_with_its_pair(&mut active);
    live_attach(&mut active, 16, false);
    let mut scene = Scene::new(vec![records(1, OWNER, Some(16), active)]);
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    listed_live(scene)
}

/// The capacity end serves a new attach alone. On a full volume whose pairs stand at the pair cap, a host whose live
/// attach holds no enrolled pair reads `Closed` under `PairCap`, and the plan ends no other host's attach for it:
/// as the named standby with its census entry or with none, as an entry host the record does not name, before or
/// after the enrolled host in entry order, and as an entry host that displaces a live named standby, beside no other
/// attach the plan could end and beside a third host's enrolled attach it could. One more pair
/// place, or the owner's drop of the ended entry's pair, enrolls the standby with no end. Once the standby reads
/// lost, the entry goes to the third host's live, enrolled attach where `choose` accepts that host, and the shard
/// stays `Closed` where placement refuses it. The twin whose entry host holds no attach entry takes the end of the
/// third host.
#[test]
fn a_full_volume_ends_no_attach_for_a_live_unenrolled_attach_at_the_pair_cap() {
    let capped = bounds_with(|config| config.owner.registrant_max = 3);
    let wide = bounds_with(|config| config.owner.registrant_max = 4);
    let read = |plan: &Plan| {
        let (state, blocker) = state_of(plan, 1);
        (state, blocker, closed_of(plan, 1))
    };
    let shut = |bound| (ShardState::Closed, Some(Blocker::AttachClosed), Some(bound));
    let enrolls = |plan: &Plan, at: u64| {
        let (state, blocker, closed) = read(plan);
        let named = matches!(state, ShardState::Enrolling { host: named, .. } if named == host(at));
        named && (blocker, closed) == (None, None)
    };

    let scene = standby_at_a_full_pair_set(13);
    let volume = &scene.shards[0].active;
    assert_eq!(volume.live_hosts().count(), 3);
    assert_eq!(volume.pairs.len(), capped.bounds().pair_cap());
    assert!(volume.live(host(16)).is_some() && volume.enrolled(host(16)).is_none());
    assert!(volume.enrolled(host(13)).is_some());
    assert_eq!(end_ready(volume, host(13)), volume.live(host(13)));
    let plan = scene.plan_under(&capped);
    assert_eq!(read(&plan), shut(Closed::PairCap));
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    let plan = scene.plan_under(&wide);
    assert!(enrolls(&plan, 16), "{:?}", read(&plan));
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    let mut dropped = standby_at_a_full_pair_set(13);
    let pairs = &mut dropped.shards[0].active.pairs;
    pairs.retain(|held| held.host != host(223));
    let plan = dropped.plan_under(&capped);
    assert!(enrolls(&plan, 16), "{:?}", read(&plan));
    let release = Step::ReleaseAttach {
        shard: shard(1),
        host: host(223),
    };
    assert_eq!(plan.steps, [release]);

    let mut slotless = standby_at_a_full_pair_set(13);
    slotless.census = Census::empty(ZONE);
    let plan = slotless.plan_under(&capped);
    assert_eq!(read(&plan), shut(Closed::PairCap));
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    for entry_first in [true, false] {
        let mut active = volume_record();
        if entry_first {
            live_attach(&mut active, 12, false);
        }
        live_attach(&mut active, 13, true);
        if !entry_first {
            live_attach(&mut active, 12, false);
        }
        ended_with_its_pair(&mut active);
        let mut unnamed = Scene::new(vec![records(1, OWNER, None, active)]);
        unnamed.census = census_of(&[(unnamed.shards[0].record, 12)]);
        let plan = listed_live(unnamed).plan_under(&capped);
        assert_eq!(read(&plan), shut(Closed::PairCap), "{entry_first}");
        assert!(plan.steps.is_empty(), "{entry_first}: {:?}", plan.steps);
    }
    let mut active = volume_record();
    live_attach(&mut active, 16, true);
    live_attach(&mut active, 12, false);
    ended_with_its_pair(&mut active);
    let mut displacing = Scene::new(vec![records(1, OWNER, Some(16), active)]);
    displacing.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    let slot = displacing.census.slot(shard(1)).unwrap();
    assert_eq!(slot.target, Target::of(&displacing.shards[0].record));
    let plan = listed_live(displacing).plan_under(&capped);
    assert_eq!(read(&plan), shut(Closed::PairCap));
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);
    // The scene above holds one attach `crowded` can end, the entry host's own. Here the owner's attach has ended
    // with its pair kept, so enrolled host 13 stands beside the named standby and before the entry host: the three
    // live attaches are those of hosts 16, 13 and 12, and `crowded` judges the end of host 13's.
    let mut active = volume_record();
    live_attach(&mut active, 16, true);
    live_attach(&mut active, 13, true);
    live_attach(&mut active, 12, false);
    let mut beside = Scene::new(vec![records(1, OWNER, Some(16), active)]);
    end_owner_attach(&mut beside, 0);
    beside.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    let slot = beside.census.slot(shard(1)).unwrap();
    assert_eq!(slot.target, Target::of(&beside.shards[0].record));
    let volume = &beside.shards[0].active;
    assert!(volume.live(host(OWNER)).is_none());
    assert_eq!(volume.live_hosts().count(), 3);
    assert_eq!(volume.pairs.len(), capped.bounds().pair_cap());
    assert_eq!(end_ready(volume, host(13)), volume.live(host(13)));
    let plan = listed_live(beside).plan_under(&capped);
    assert_eq!(read(&plan), shut(Closed::PairCap));
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);

    let mut lost = standby_at_a_full_pair_set(18);
    lost.verdicts.insert(16, HostEvidence::Lost);
    let waits = wait_entry(1, lost.shards[0].record.active);
    lost.reports.get_mut(&18).unwrap().entries.push(waits);
    let plan = lost.plan_under(&capped);
    assert!(enrolls(&plan, 18), "{:?}", read(&plan));
    assert_eq!(reserves(&plan), [(1, 18)]);
    assert!(ends(&plan).is_empty(), "{:?}", plan.steps);
    let mut lost = standby_at_a_full_pair_set(13);
    lost.verdicts.insert(16, HostEvidence::Lost);
    let plan = lost.plan_under(&capped);
    assert_eq!(read(&plan), shut(Closed::LiveCap));
    assert!(plan.steps.is_empty(), "{:?}", plan.steps);

    let mut twin = volume_record();
    live_attach(&mut twin, 13, true);
    live_attach(&mut twin, 15, true);
    let mut twin = Scene::new(vec![unattached(1, OWNER, Some(16), twin)]);
    twin.census = census_of(&[(twin.shards[0].record, 16)]);
    let twin = listed_live(twin);
    assert_eq!(
        twin.shards[0].active.pairs.len(),
        capped.bounds().pair_cap()
    );
    let plan = twin.plan_under(&capped);
    assert_eq!(read(&plan), shut(Closed::LiveCap));
    let end = Step::End {
        shard: shard(1),
        host: host(13),
        fenced: false,
    };
    assert_eq!(plan.steps, [end]);
}

/// The plan of `scene` at `START` with the entries `stuck` aged past their stuck bounds.
fn plan_stuck(scene: &Scene, stuck: &BTreeSet<(VolumeId, u32)>) -> Plan {
    plan_stuck_under(scene, &bounds_with(|_| {}), stuck)
}

/// The plan of `scene` at `START` under `bounds` with the entries `stuck` aged past their stuck bounds.
fn plan_stuck_under(scene: &Scene, bounds: &ZoneBounds, stuck: &BTreeSet<(VolumeId, u32)>) -> Plan {
    plan_stuck_of(&scene.observation(), bounds, stuck, &[])
}

/// The plan of `observation` at `START` under `bounds` with the entries `stuck` aged past their stuck bounds.
fn plan_stuck_of(
    observation: &Observation,
    bounds: &ZoneBounds,
    stuck: &BTreeSet<(VolumeId, u32)>,
    withheld: &[(u32, u64)],
) -> Plan {
    let exposure = Exposure::default();
    let withheld: BTreeMap<Shard, Host> = (withheld.iter())
        .map(|&(number, target)| (shard(number), host(target)))
        .collect();
    let context = Context {
        bounds,
        now_us: START,
        tick: 1,
        warming: false,
        starts: &BTreeMap::new(),
        exposure: &exposure,
        stuck,
        overdue: &BTreeSet::new(),
        silent: &BTreeSet::new(),
        orphaned: &BTreeSet::new(),
        due: &BTreeSet::new(),
        slots: &Slots::default(),
        units: &counted(observation),
        withheld: &withheld,
        unissued: &BTreeMap::new(),
        debts: &Debts::default(),
        moving: &Moves::NONE,
        unproven: &BTreeSet::new(),
        lapsed: &BTreeSet::new(),
        kept: &BTreeSet::new(),
        replacing: &BTreeSet::new(),
        stalled: &BTreeSet::new(),
        fenced: &BTreeSet::new(),
        taking: &BTreeSet::new(),
    };
    plan(observation, &context)
}

/// Adds a live attach of host `third` that binds no instance to the active volume of `records` and returns the
/// entry as a stuck set names it.
fn plant_unbound(records: &mut ShardRecords, third: u64) -> (VolumeId, u32) {
    let active = &mut records.active;
    let seq = active.push(EventKind::Attach, host(third), ERA).unwrap();
    (active.volume, seq)
}

/// `Plan::refused` names the stuck entries whose end has no instance to bind by rising shard number, whatever the
/// order of the view's shards, across a shard whose records the plan does not hold, and names no entry of that
/// shard. Each of three shards holds a live entry of a host outside its record's roles that binds no instance, and
/// the hosts' numbers fall as the shards' rise. The directory lists none of the three hosts, so no end has an
/// instance to bind, and the context names the three entries stuck. The view lists its shards in falling order, so
/// a list in the view's order, and one in host order, would name the third shard's entry first. With every shard's
/// records read the list names the three entries by rising shard. The second shard, which keeps its place in the
/// reversed view, then reads in each way that leaves the plan without its records: a failed read, an absent record
/// under a census slot of the shard, and an absent record with no slot. In each the list names the first shard's
/// entry and then the third's, each under its own shard, and the plan holds no `End` step.
#[test]
fn the_plans_refused_ends_keep_their_order_across_a_shard_whose_records_it_does_not_hold() {
    const THIRDS: [u64; 3] = [15, 14, 13];
    let mut scene = Scene::standby_needs(3);
    let mut stuck = BTreeSet::new();
    for (records, third) in scene.shards.iter_mut().zip(THIRDS) {
        stuck.insert(plant_unbound(records, third));
    }
    let listed = |entry: &HostEntry| !THIRDS.contains(&entry.host.get());
    scene.listing.hosts.retain(listed);
    let end = |number: u32, third: u64| Step::End {
        shard: shard(number),
        host: host(third),
        fenced: false,
    };
    let failed = Source::Store(StoreError::Unavailable);
    let absent = Source::Store(StoreError::Absent);
    let unobserved = |source| {
        let blocker = Some(Blocker::StoreUnavailable);
        (ShardState::Unobserved(source), blocker)
    };
    let slot = census_of(&[(scene.shards[1].record, 12)]);
    let ways = [
        (Err(failed), Census::empty(ZONE), unobserved(failed)),
        (Ok(None), slot, unobserved(absent)),
        (Ok(None), Census::empty(ZONE), (ShardState::Initial, None)),
    ];
    let bounds = bounds_with(|_| {});
    for (records, census, state) in ways {
        scene.census = census;
        let mut observation = scene.observation();
        observation.zone.as_mut().unwrap().shards.reverse();
        let read = plan_stuck_of(&observation, &bounds, &stuck, &[]);
        let every = [end(1, 15), end(2, 14), end(3, 13)];
        assert_eq!(read.refused, every, "{state:?}");
        observation.zone.as_mut().unwrap().shards[1].records = records;
        let plan = plan_stuck_of(&observation, &bounds, &stuck, &[]);
        assert_eq!(state_of(&plan, 2), state);
        assert_eq!(plan.refused, [end(1, 15), end(3, 13)], "{state:?}");
        assert_eq!(ends(&plan), [] as [u64; 0], "{state:?}");
    }
}

/// `Plan::refused` names a stuck entry only where its end has no instance to bind. One shard's volume holds two
/// live entries of hosts outside the record's roles that bind no instance, and the context names both stuck. The
/// directory lists the first entry's host, and no entry of the record binds the instance it lists, so that
/// entry's end has an instance to bind: the plan holds its `End` step and the list leaves the entry out. The
/// directory does not list the second entry's host: the list names that entry alone, and the plan holds no `End`
/// step for it.
#[test]
fn the_plans_refused_ends_leave_out_a_stuck_entry_whose_end_has_an_instance_to_bind() {
    let mut scene = Scene::standby_needs(1);
    let records = &mut scene.shards[0];
    let stuck = BTreeSet::from([plant_unbound(records, 13), plant_unbound(records, 14)]);
    scene.listing.hosts.retain(|entry| entry.host != host(14));
    let plan = plan_stuck(&scene, &stuck);
    assert_eq!(ends(&plan), [13]);
    let refused = Step::End {
        shard: shard(1),
        host: host(14),
        fenced: false,
    };
    assert_eq!(plan.refused, [refused]);
}

/// Shard 1 names standby 13, whose unenrolled attach of the active volume is live, while its census entry names host
/// 12 at the record's target and host 12 reads `Lost`.
fn displaced_from_a_lost_slot_host() -> Scene {
    let mut scene = Scene::new(vec![reattached(1, 13)]);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    scene.verdicts.insert(12, HostEvidence::Lost);
    scene
}

/// The loop's sighting clock starts on the named standby's unenrolled entry while the census entry names another host,
/// so `attach_stuck_us` later that entry is stuck; the named standby still takes back the entry of the failed slot host.
#[test]
fn a_named_standby_whose_unenrolled_entry_is_stuck_reserves_the_failed_slot_hosts_entry() {
    let scene = displaced_from_a_lost_slot_host();
    let observation = scene.observation();
    let mut cell = super::actuate::Cell::new(6, 1);
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let entry = (volume(1), scene.shards[0].active.live(host(13)).unwrap());
    assert!(!cell.zone.stuck(&observation, START).contains(&entry));
    let stuck = cell.zone.stuck(&observation, START + stuck_us);
    assert!(stuck.contains(&entry), "{stuck:?}");
    let plan = plan_stuck(&scene, &stuck);
    assert_eq!(reserves(&plan), [(1, 13)], "{:?}", plan.shards);
    assert!(!plan.shards[0].protected);
}

/// With no census entry the loop's sighting clock starts on the named standby's unenrolled entry at the first survey,
/// so `attach_stuck_us` later that entry is stuck. Nothing ends a named standby's attach and its shard reserves no
/// other host, so the plan still reserves the named standby.
#[test]
fn a_named_standby_without_a_census_entry_whose_unenrolled_entry_is_stuck_reserves_its_shard() {
    let mut scene = Scene::new(vec![reattached(1, 13)]);
    scene.verdicts.insert(OWNER, HostEvidence::Lost);
    let observation = scene.observation();
    let mut cell = super::actuate::Cell::new(6, 1);
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let entry = (volume(1), scene.shards[0].active.live(host(13)).unwrap());
    assert!(!cell.zone.stuck(&observation, START).contains(&entry));
    let short = cell.zone.stuck(&observation, START + stuck_us - 1);
    assert!(!short.contains(&entry), "{short:?}");
    let stuck = cell.zone.stuck(&observation, START + stuck_us);
    assert!(stuck.contains(&entry), "{stuck:?}");
    let plan = plan_stuck(&scene, &stuck);
    assert_eq!(reserves(&plan), [(1, 13)], "{:?}", plan.shards);
    assert!(!plan.shards[0].protected);
}

/// FRESH-FIRST beside a named standby's stuck entry. The module text of `plan` states the order: "Each withheld shard
/// keeps its state, takes `Blocker::CensusFull`, and takes its release in place of its reservation; ordinary
/// admission admits the fresh need on a later tick." Shard 2's owner, host 13, reads lost and its record names
/// standby 14, whose live attach holds no enrolled pair and whose entry is in the stuck set; the shard has no census
/// entry, so it needs a fresh host and its start may reserve host 14 alone. Shard 1 needs a standby under its live
/// owner, and its census entry, which names that owner at an earlier target, fills the census. The plan serves the
/// fresh need first: it counts shard 2's start as one the census alone stops, withholds shard 1's re-reservation
/// and plans shard 1's release. On the census that release leaves, the plan reserves host 14 for shard 2 and the cap
/// refuses shard 1. With the stuck set empty both plans are the same.
#[test]
fn a_stuck_named_standbys_fresh_need_comes_before_a_standby_re_reservation_at_a_full_census() {
    use crate::failover::zone_loop::plan::need_of;

    let mut active = volume_record();
    active.push(EventKind::Attach, host(14), ERA).unwrap();
    let mut scene = Scene::new(vec![
        records(1, OWNER, None, volume_record()),
        records(2, 13, Some(14), active),
    ]);
    scene.verdicts.insert(13, HostEvidence::Lost);
    scene.census = census_of(&[(shard_record(1, 15, None), OWNER)]);
    let lost = |named: Host| named == host(13);
    assert_eq!(need_of(&scene.shards[0], lost), Some(Need::Standby));
    assert_eq!(need_of(&scene.shards[1], lost), Some(Need::Fresh));
    let active = &scene.shards[1].active;
    assert!(active.enrolled(host(14)).is_none());
    let entry = (volume(2), active.live(host(14)).unwrap());
    let stuck: BTreeSet<(VolumeId, u32)> = [entry].into_iter().collect();
    let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    let release = Step::Release {
        shard: shard(1),
        host: host(OWNER),
        target: Target::of(&shard_record(1, 15, None)),
    };
    let reserve = Step::Reserve {
        shard: shard(2),
        host: host(14),
        target: Target::of(&scene.shards[1].record),
    };
    let mut released = Scene::new(scene.shards.clone());
    released.verdicts.insert(13, HostEvidence::Lost);
    for aged in [&stuck, &BTreeSet::new()] {
        let plan = plan_stuck_under(&scene, &capped(1), aged);
        assert!(withholds(&plan, 1), "{:?}", plan.shards);
        assert_eq!(state_of(&plan, 2), refused);
        assert_eq!(plan.steps, [release], "{:?}", plan.steps);

        let plan = plan_stuck_under(&released, &capped(1), aged);
        let fresh = ShardState::Enrolling {
            need: Need::Fresh,
            phase: EnrollPhase::Unreserved,
            host: host(14),
        };
        assert_eq!(state_of(&plan, 2), (fresh, None));
        assert_eq!(state_of(&plan, 1), refused);
        assert_eq!(plan.steps, [reserve], "{:?}", plan.steps);
    }
}

/// A draining named standby keeps the role it holds, so it takes back the entry of a failed slot host.
#[test]
fn a_draining_named_standby_reserves_the_failed_slot_hosts_entry() {
    let mut scene = displaced_from_a_lost_slot_host();
    drain(&mut scene, 13);
    let plan = scene.plan();
    assert_eq!(reserves(&plan), [(1, 13)], "{:?}", plan.shards);
    // Control: host 13 holds the shard's census entry at a stale target and the record names no standby. Its live
    // entry binds no instance, so the plan ends no attach of it: the record's naming alone kept its entry, and
    // without it the draining host yields the entry to another host.
    let mut other = scene;
    other.shards[0].record.standby = None;
    other.shards[0].record.attempts = 2;
    other.census = census_of(&[(shard_record(1, OWNER, None), 13)]);
    assert_eq!(end_ready(&other.shards[0].active, host(13)), None);
    let plan = other.plan();
    let moved = reserves(&plan);
    assert!(moved.len() == 1 && moved[0].1 != 13, "{:?}", plan.steps);
    assert_eq!(plan.steps.len(), 1, "{:?}", plan.steps);
}

/// Standby 13 is named by shards 1 and 2 and reclaims both entries in one plan: each reclaim turns a role it holds
/// into a census entry, so under a two-role limit, and under a limit of two census entries, the second reclaim fits.
#[test]
fn a_named_standby_reclaims_two_failed_slot_hosts_entries_in_one_plan_under_a_two_role_limit() {
    let mut scene = Scene::new(vec![
        records(1, OWNER, Some(13), volume_record()),
        records(2, OWNER, Some(13), volume_record()),
    ]);
    scene.census = census_of(&[
        (shard_record(1, OWNER, None), 12),
        (shard_record(2, OWNER, None), 14),
    ]);
    scene.verdicts.insert(12, HostEvidence::Lost);
    scene.verdicts.insert(14, HostEvidence::Lost);
    scene.listing.host_roles_max = 2;
    let plan = scene.plan();
    assert_eq!(reserves(&plan), [(1, 13), (2, 13)], "{:?}", plan.shards);
    scene.listing.host_roles_max = 10;
    let two = bounds_with(|config| config.standbys_per_host_max = 2);
    let plan = scene.plan_under(&two);
    assert_eq!(reserves(&plan), [(1, 13), (2, 13)], "{:?}", plan.shards);
}

/// A host whose census entries and off-entry standby designations reach `standbys_per_host_max` takes no new census
/// entry, so the shard whose slot host it was displaced by can reserve it when that host reads `Lost`. Host 16
/// ranks first for the new entry through its live attach.
#[test]
fn a_new_entry_leaves_a_displaced_standby_the_place_to_reclaim_its_entry() {
    let cap = bounds_with(|_| {}).config().standbys_per_host_max;
    let held = 2..=cap;
    let mut shards = vec![records(1, OWNER, Some(16), volume_record())];
    shards.extend(
        held.clone()
            .map(|n| records(n, OWNER, Some(16), volume_record())),
    );
    let fresh = cap + 1;
    let mut open = records(fresh, OWNER, None, volume_record());
    open.active.push(EventKind::Attach, host(16), ERA).unwrap();
    bind(&mut open.active, 16);
    shards.push(open);
    let mut scene = Scene::new(shards);
    scene.listing.host_roles_max = 4 * cap;
    let mut slots = vec![(shard_record(1, OWNER, None), 12)];
    slots.extend(held.map(|n| (shard_record(n, OWNER, Some(16)), 16)));
    scene.census = census_of(&slots);
    let plan = scene.plan();
    let fresh_reserves: Vec<u64> = (reserves(&plan).into_iter())
        .filter(|&(shard, _)| shard == fresh)
        .map(|(_, named)| named)
        .collect();
    assert_eq!(fresh_reserves.len(), 1, "{:?}", plan.shards);
    let mut reserved = scene;
    let mut slots = vec![(shard_record(1, OWNER, None), 12)];
    slots.extend((2..=cap).map(|n| (shard_record(n, OWNER, Some(16)), 16)));
    slots.push((shard_record(fresh, OWNER, None), fresh_reserves[0]));
    reserved.census = census_of(&slots);
    reserved.verdicts.insert(12, HostEvidence::Lost);
    let plan = reserved.plan();
    assert!(reserves(&plan).contains(&(1, 16)), "{:?}", plan.shards);
    assert_ne!(fresh_reserves, [16]);
}

/// On a tick that leaves a shard's records unread, the planner cannot tell whether that shard's record names a host
/// standby off its census entry, so each unread shard counts as one such designation of every host. Host 16 holds
/// one entry fewer than `standbys_per_host_max` and shard 1's unread record names it standby while the census entry
/// names host 12: the fresh shard, whose best candidate is 16 through its live attach, reserves another host.
#[test]
fn an_unread_shard_counts_as_a_displaced_designation_of_every_host() {
    let cap = bounds_with(|_| {}).config().standbys_per_host_max;
    let held = 2..=cap;
    let mut shards = vec![records(1, OWNER, Some(16), volume_record())];
    shards.extend(
        held.clone()
            .map(|n| records(n, OWNER, Some(16), volume_record())),
    );
    let fresh = cap + 1;
    let mut open = records(fresh, OWNER, None, volume_record());
    open.active.push(EventKind::Attach, host(16), ERA).unwrap();
    bind(&mut open.active, 16);
    shards.push(open);
    let mut scene = Scene::new(shards);
    scene.listing.host_roles_max = 4 * cap;
    let mut slots = vec![(shard_record(1, OWNER, None), 12)];
    slots.extend(held.map(|n| (shard_record(n, OWNER, Some(16)), 16)));
    scene.census = census_of(&slots);
    let mut observation = scene.observation();
    let unavailable = Source::Store(StoreError::Unavailable);
    observation.zone.as_mut().unwrap().shards[0].records = Err(unavailable);
    let plan = plan_with(&observation, &bounds_with(|_| {}));
    let fresh_reserves: Vec<u64> = (reserves(&plan).into_iter())
        .filter(|&(shard, _)| shard == fresh)
        .map(|(_, named)| named)
        .collect();
    assert_eq!(fresh_reserves.len(), 1, "{:?}", plan.shards);
    assert_ne!(fresh_reserves, [16], "{:?}", plan.shards);
}

/// A reclaim turns a designation into a census entry and leaves the host's count of both unchanged, so it is held to
/// the host's census entries alone. Host 16 holds one entry fewer than `standbys_per_host_max` and two designations
/// whose census entries name the lost host 12, one more than the limit leaves room for: the first shard takes its
/// entry back and the second reads `PerHostCap`.
#[test]
fn a_host_past_the_standby_limit_by_its_displaced_designations_reclaims_up_to_the_limit() {
    let cap = bounds_with(|_| {}).config().standbys_per_host_max;
    let held = 3..=cap + 1;
    let mut shards = vec![
        records(1, OWNER, Some(16), volume_record()),
        records(2, OWNER, Some(16), volume_record()),
    ];
    shards.extend(
        held.clone()
            .map(|n| records(n, OWNER, Some(16), volume_record())),
    );
    let mut scene = Scene::new(shards);
    scene.listing.host_roles_max = 4 * cap;
    let mut slots = vec![
        (shard_record(1, OWNER, None), 12),
        (shard_record(2, OWNER, None), 12),
    ];
    slots.extend(held.map(|n| (shard_record(n, OWNER, Some(16)), 16)));
    scene.census = census_of(&slots);
    scene.verdicts.insert(12, HostEvidence::Lost);
    let plan = scene.plan();
    assert_eq!(reserves(&plan), [(1, 16)], "{:?}", plan.shards);
    assert_eq!(
        state_of(&plan, 2),
        (ShardState::NoCandidate, Some(Blocker::PerHostCap))
    );
}

/// A re-reservation of the host's own census entry at a bumped target adds no entry, so the host's displaced
/// designations do not count against it. Host 16 holds one entry fewer than the limit, shard 1's at a stale target,
/// and two designations whose census entries name host 12.
#[test]
fn a_host_past_the_standby_limit_by_its_displaced_designations_re_reserves_its_own_entry() {
    let cap = bounds_with(|_| {}).config().standbys_per_host_max;
    let held = 4..=cap + 1;
    let mut shards = vec![
        reattached(1, 16),
        records(2, OWNER, Some(16), volume_record()),
        records(3, OWNER, Some(16), volume_record()),
    ];
    shards.extend(
        held.clone()
            .map(|n| records(n, OWNER, Some(16), volume_record())),
    );
    let mut scene = Scene::new(shards);
    scene.listing.host_roles_max = 4 * cap;
    let mut slots = vec![
        (shard_record(1, OWNER, Some(16)), 16),
        (shard_record(2, OWNER, None), 12),
        (shard_record(3, OWNER, None), 12),
    ];
    slots.extend(held.map(|n| (shard_record(n, OWNER, Some(16)), 16)));
    scene.census = census_of(&slots);
    scene.shards[0].record.attempts = 2;
    let plan = scene.plan();
    assert_eq!(reserves(&plan), [(1, 16)], "{:?}", plan.shards);
}

/// One plan holds a reclaim and a new entry for host 16 in either queue order. With two entries fewer than the limit
/// both fit. With one fewer the reclaim takes the last place and the new shard, whose best candidate is 16 through its
/// live attach, reserves another host.
#[test]
fn a_reclaim_and_a_new_entry_of_one_host_share_the_standby_limit_in_either_order() {
    let cap = bounds_with(|_| {}).config().standbys_per_host_max;
    let plan_of = |reclaim: u32, fresh: u32, entries: u32| {
        let held = 10..10 + entries;
        let mut open = records(fresh, OWNER, None, volume_record());
        open.active.push(EventKind::Attach, host(16), ERA).unwrap();
        bind(&mut open.active, 16);
        let mut shards = vec![records(reclaim, OWNER, Some(16), volume_record()), open];
        shards.sort_by_key(|records| records.record.shard);
        shards.extend(
            held.clone()
                .map(|n| records(n, OWNER, Some(16), volume_record())),
        );
        let mut scene = Scene::new(shards);
        scene.listing.host_roles_max = 4 * cap;
        let mut slots = vec![(shard_record(reclaim, OWNER, None), 12)];
        slots.extend(held.map(|n| (shard_record(n, OWNER, Some(16)), 16)));
        scene.census = census_of(&slots);
        scene.verdicts.insert(12, HostEvidence::Lost);
        scene.plan()
    };
    for (reclaim, fresh) in [(1, 2), (2, 1)] {
        let plan = plan_of(reclaim, fresh, cap - 2);
        let mut both = reserves(&plan);
        both.sort_unstable();
        assert_eq!(both, [(1, 16), (2, 16)], "{:?}", plan.shards);
        let plan = plan_of(reclaim, fresh, cap - 1);
        let reserved = reserves(&plan);
        assert!(reserved.contains(&(reclaim, 16)), "{:?}", plan.shards);
        let other = reserved.iter().find(|&&(shard, _)| shard == fresh);
        assert!(other.is_some_and(|&(_, named)| named != 16), "{reserved:?}");
    }
}

/// Shard `number`'s records under `OWNER` naming `standby`, whose one attach of the active volume has turned into an
/// entry of `kind`: `Ended`, retained with its recorded pair, or `Gone`, whose pair the owner dropped.
fn past_standby(number: u32, standby: u64, kind: EventKind) -> ShardRecords {
    let mut records = records(number, OWNER, Some(standby), volume_record());
    let active = &mut records.active;
    let seq = active.live(host(standby)).unwrap();
    let entry = active.events.iter_mut().find(|event| event.seq == seq);
    entry.unwrap().kind = kind;
    if kind == EventKind::Gone {
        active.pairs.retain(|pair| pair.host != host(standby));
    }
    records
}

/// Hosts 16 and 18 each hold one census entry fewer than `standbys_per_host_max`, on shards past 2 whose records
/// name them. `first` and `second` are the records of shards 1 and 2, each naming 16 or 18, while both census
/// entries name host 12, which reads `Lost`. Placement leaves 16 and 18 as the candidates of a standby need.
fn two_designations_behind_a_lost_slot_host(first: ShardRecords, second: ShardRecords) -> Scene {
    let cap = bounds_with(|_| {}).config().standbys_per_host_max;
    let mut held: Vec<(u32, u64)> = (3..=cap + 1).map(|n| (n, 16)).collect();
    held.extend((cap + 2..=2 * cap).map(|n| (n, 18)));
    let mut shards = vec![first, second];
    shards.extend(
        (held.iter()).map(|&(n, standby)| records(n, OWNER, Some(standby), volume_record())),
    );
    let mut scene = Scene::new(shards);
    scene.listing.host_roles_max = 4 * cap;
    let mut slots = vec![
        (shard_record(1, OWNER, None), 12),
        (shard_record(2, OWNER, None), 12),
    ];
    slots.extend(
        (held.iter()).map(|&(n, standby)| (shard_record(n, OWNER, Some(standby)), standby)),
    );
    scene.census = census_of(&slots);
    scene.verdicts.insert(12, HostEvidence::Lost);
    scene
}

/// A named standby whose attach of the active volume ended takes no reclaim: its own entry closes a new attach of
/// it, and its shard's start is open to every candidate. Its designation therefore holds no place under its host's
/// `standbys_per_host_max`. Shards 1 and 2 name the ended standbys 16 and 18 behind the lost host 12, and each
/// reserves the other shard's standby, the one candidate whose own entry leaves its attach open. Both hosts then
/// stand at the limit.
#[test]
fn an_ended_named_standby_holds_no_place_under_its_hosts_standby_limit() {
    let ended = |number, standby| past_standby(number, standby, EventKind::Ended);
    let scene = two_designations_behind_a_lost_slot_host(ended(1, 16), ended(2, 18));
    for (at, standby) in [(0, 16), (1, 18)] {
        let active = &scene.shards[at].active;
        assert!(own_entry_closed(active, host(standby)), "{standby}");
    }
    let plan = scene.plan();
    assert_eq!(reserves(&plan), [(1, 18), (2, 16)], "{:?}", plan.shards);
}

/// Control of the count beside an ended standby: shard 2's standby 18 holds a live attach, so it alone takes back
/// the lost host's entry and its designation keeps the place for that reclaim. Shard 1's ended standby 16 is then
/// the one candidate left under the limit, and the shard reads `Closed` under its `OwnEntry` bound: host 18 takes
/// its own entry back and no new one.
#[test]
fn a_displaced_standby_with_a_live_attach_keeps_its_place_beside_an_ended_one() {
    let first = past_standby(1, 16, EventKind::Ended);
    let second = records(2, OWNER, Some(18), volume_record());
    assert!(second.active.live(host(18)).is_some());
    let scene = two_designations_behind_a_lost_slot_host(first, second);
    let plan = scene.plan();
    assert_eq!(reserves(&plan), [(2, 18)], "{:?}", plan.shards);
    assert_eq!(
        state_of(&plan, 1),
        (ShardState::Closed, Some(Blocker::AttachClosed))
    );
    assert_eq!(closed_of(&plan, 1), Some(Closed::OwnEntry));
}

/// A named standby whose entry of the active volume is gone or absent can take a new attach, and its shard's start
/// behind a lost slot host is open to every candidate, so a reservation of that entry for it is a new entry of its
/// host and no reclaim. Host 16, one entry below the limit, is named by shard 1 without a live attach and by shard
/// 2 with one: shard 1 reserves host 18, and host 16 keeps the place to take shard 2's entry back.
#[test]
fn a_named_standby_without_a_live_attach_takes_its_shards_entry_as_a_new_entry() {
    let wide = bounds_with(|_| {});
    for gone in [false, true] {
        let first = match gone {
            true => past_standby(1, 16, EventKind::Gone),
            false => unattached(1, OWNER, Some(16), volume_record()),
        };
        let open = Attach::of(&first.active, host(16), wide.bounds());
        assert_eq!(open, Attach::Open, "gone {gone}");
        let second = records(2, OWNER, Some(16), volume_record());
        let scene = two_designations_behind_a_lost_slot_host(first, second);
        let plan = scene.plan();
        assert_eq!(reserves(&plan), [(1, 18), (2, 16)], "gone {gone}");
    }
}

/// A designation whose shard holds no census entry is not displaced: no entry stands for its standby to take back,
/// so it holds no place under `standbys_per_host_max`. Host 16 holds one entry fewer than the limit, and shard 1,
/// which has no census entry, names it standby with a live, enrolled attach and reads `Protected`. The fresh shard,
/// whose best candidate is 16 through its live attach, reserves 16.
#[test]
fn a_designation_without_a_census_entry_holds_no_place_under_the_standby_limit() {
    let cap = bounds_with(|_| {}).config().standbys_per_host_max;
    let held = 2..=cap;
    let mut shards = vec![records(1, OWNER, Some(16), volume_record())];
    shards.extend(
        held.clone()
            .map(|n| records(n, OWNER, Some(16), volume_record())),
    );
    let fresh = cap + 1;
    let mut open = records(fresh, OWNER, None, volume_record());
    open.active.push(EventKind::Attach, host(16), ERA).unwrap();
    bind(&mut open.active, 16);
    shards.push(open);
    let mut scene = Scene::new(shards);
    scene.listing.host_roles_max = 4 * cap;
    let slots: Vec<(ShardRecord, u64)> = held
        .map(|n| (shard_record(n, OWNER, Some(16)), 16))
        .collect();
    scene.census = census_of(&slots);
    assert!(scene.census.slot(shard(1)).is_none());
    let plan = scene.plan();
    assert_eq!(state_of(&plan, 1), (ShardState::Protected, None));
    assert_eq!(reserves(&plan), [(fresh, 16)], "{:?}", plan.shards);
}

/// A candidate list holds its items in the order they came, takes its one allocation, of `bound` entries, at the
/// first item, and takes none for no item. A run longer than `bound` is held whole.
#[test]
fn a_candidate_list_takes_one_allocation_at_its_first_item_and_none_for_no_item() {
    let odd = |count: u32| (0..2 * count).filter(|n| n % 2 == 1);
    let allocations = crate::instrument::allocations();
    let list = presized(33, odd(17));
    assert_eq!(crate::instrument::allocations() - allocations, 1);
    assert!(list.capacity() >= 33, "{}", list.capacity());
    assert_eq!(list, odd(17).collect::<Vec<_>>());
    let allocations = crate::instrument::allocations();
    let none = presized(33, odd(0));
    assert_eq!(crate::instrument::allocations(), allocations);
    assert_eq!(none.capacity(), 0);
    assert_eq!(presized(1, odd(5)), [1, 3, 5, 7, 9]);
}

fn gone_entry(held: &mut VolumeRecord, number: u64, bound: Option<u64>) {
    held.push(EventKind::Attach, host(number), ERA).unwrap();
    let entry = held.events.last_mut().unwrap();
    (entry.kind, entry.instance) = (EventKind::Gone, bound.map(instance));
}

fn start_over(len: usize, filler: Option<u64>, shown: &[u64], lost: Option<u64>) -> Plan {
    start_scene(len, filler, shown, lost).plan()
}

fn start_scene(len: usize, filler: Option<u64>, shown: &[u64], lost: Option<u64>) -> Scene {
    let mut held = volume_record();
    held.push(EventKind::Detach, host(16), ERA).unwrap();
    gone_entry(&mut held, 16, Some(16));
    while held.events.len() < len {
        gone_entry(&mut held, 300, filler);
    }
    let mut scene = Scene::new(vec![records(1, OWNER, None, held)]);
    owner_binds(&mut scene, Some(OWNER));
    scene.volumes = vec![listed(volume(1), shown)];
    if let Some(lost) = lost {
        scene.verdicts.insert(lost, HostEvidence::Lost);
    }
    scene
}

#[test]
fn a_marked_host_ranks_behind_a_host_whose_first_record_parks_until_a_gone_instance_detaches() {
    use crate::failover::records::MAX_EVENTS;
    let mut scene = start_scene(MAX_EVENTS, Some(300), &[OWNER, 300], None);
    assert_eq!(reserves(&plan_moved(&scene, 1, &[])), [(1, 16)]);
    assert_eq!(reserves(&plan_moved(&scene, 1, &[16])), [(1, 12)]);
    let record = |on: u64| Step::RecordAttach {
        shard: shard(1),
        host: host(on),
        target: Target::of(&scene.shards[0].record),
    };
    let detach = Step::Detach {
        shard: shard(1),
        host: host(300),
    };
    let (marked, unmarked) = (record(16), record(12));
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    let served = plan_moved(&scene, 1, &[16]);
    assert_eq!(
        (&served.steps[..], &served.parked[..]),
        (&[marked, detach][..], &[][..])
    );
    scene.census = census_of(&[(scene.shards[0].record, 12)]);
    let parked = plan_moved(&scene, 1, &[16]);
    assert_eq!(
        (&parked.steps[..], &parked.parked[..]),
        (&[detach][..], &[unmarked][..])
    );
    scene.volumes = vec![listed(volume(1), &[OWNER])];
    let detached = plan_moved(&scene, 1, &[16]);
    assert_eq!(
        (&detached.steps[..], &detached.parked[..]),
        (&[unmarked][..], &[][..])
    );
}

#[test]
fn a_start_reserves_the_host_whose_first_record_leaves_the_owner_s_mark_its_row() {
    use crate::failover::records::MAX_EVENTS;
    let plan = |lost| start_over(MAX_EVENTS - 1, None, &[OWNER], lost);
    assert_eq!(reserves(&plan(None)), [(1, 16)]);
    assert_eq!(
        reserves(&plan(Some(16))),
        [(1, 12)],
        "the hosts left rank alike"
    );
}

#[test]
fn a_start_reserves_the_host_whose_full_record_has_a_gone_entry_to_remove() {
    use crate::failover::records::MAX_EVENTS;
    let plan = |lost| start_over(MAX_EVENTS, Some(300), &[OWNER, 300], lost);
    assert_eq!(reserves(&plan(None)), [(1, 16)]);
    assert_eq!(
        reserves(&plan(Some(16))),
        [(1, 12)],
        "the hosts left rank alike"
    );
}

fn crowded_slot(held: VolumeRecord, shown: &[u64]) -> Scene {
    let mut scene = Scene::new(vec![records(1, OWNER, None, held)]);
    scene.census = census_of(&[(scene.shards[0].record, 12)]);
    scene.volumes = vec![listed(volume(1), shown)];
    scene
}

#[test]
fn a_full_volume_ends_no_attach_for_a_slot_whose_first_record_the_freed_record_parks() {
    use crate::failover::records::MAX_EVENTS;
    let third = c_host().get();
    let three = || {
        let mut held = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
        bind(&mut held, third);
        bind(&mut held, 222);
        held
    };
    let full = |shown: &[u64]| {
        let mut held = three();
        while held.events.len() < MAX_EVENTS {
            gone_entry(&mut held, 300, Some(300));
        }
        let mut scene = crowded_slot(held, shown);
        owner_binds(&mut scene, Some(OWNER));
        ends(&scene.plan())
    };
    assert_eq!(full(&[OWNER, third, 222]), [third], "control");
    assert_eq!(
        full(&[OWNER, third, 222, 300]),
        [third],
        "the release leaves the entry to remove"
    );
    let stray = |shown: &[u64]| ends(&crowded_slot(three(), shown).plan());
    assert_eq!(stray(&[OWNER, third, 222]), [third], "control");
    assert_eq!(
        stray(&[OWNER, third, 222, 300]),
        [0; 0],
        "a listed stranger"
    );
}

#[test]
fn a_full_volume_ends_the_attach_whose_entry_alone_binds_the_slot_host_s_instance() {
    let third = c_host().get();
    let plan = |shown: &[u64], serves: bool| {
        let mut held = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
        let seq = held.live(c_host()).unwrap();
        let entry = held.events.iter_mut().find(|event| event.seq == seq);
        entry.unwrap().instance = Some(instance(12));
        bind(&mut held, 222);
        let mut scene = crowded_slot(held, shown);
        owner_binds(&mut scene, Some(OWNER));
        if !serves {
            scene.shards[0].entries.clear();
        }
        ends(&scene.plan())
    };
    assert_eq!(plan(&[OWNER, 222], true), [third]);
    assert_eq!(
        plan(&[OWNER, 222, 12], true),
        [third],
        "listed until its detach"
    );
    assert_eq!(
        plan(&[OWNER, 222], false),
        [0; 0],
        "its pair keeps the binding"
    );
}

#[test]
fn a_full_volume_ends_the_attach_whose_gone_entry_the_slot_host_s_first_record_removes() {
    use crate::failover::records::MAX_EVENTS;
    let third = c_host().get();
    let plan = |shown: &[u64], serves: bool| {
        let mut held = lineage(&[(c_host(), c_pair()), (host(222), c_pair())]);
        bind(&mut held, third);
        bind(&mut held, 222);
        while held.events.len() < MAX_EVENTS {
            gone_entry(&mut held, 300, Some(300));
        }
        let mut scene = crowded_slot(held, shown);
        owner_binds(&mut scene, Some(OWNER));
        if !serves {
            scene.shards[0].entries.clear();
        }
        ends(&scene.plan())
    };
    let (hidden, shown) = ([OWNER, third, 222], [OWNER, third, 222, 300]);
    assert_eq!(plan(&shown, true), [third], "the released entry is removed");
    assert_eq!(
        plan(&hidden, false),
        [third],
        "an entry of host 300 is removed"
    );
    assert_eq!(
        plan(&shown, false),
        [0; 0],
        "the pair keeps the entry ended"
    );
}

#[test]
fn a_bare_slot_on_a_full_record_takes_its_record_where_the_filled_record_has_an_entry_to_remove() {
    use crate::failover::records::{MAX_EVENTS, attachment_key};
    let mut held = volume_record();
    (held.events[0].kind, held.events[0].instance) = (EventKind::Gone, Some(instance(OWNER)));
    while held.events.len() < MAX_EVENTS - 1 {
        gone_entry(&mut held, OWNER, Some(OWNER));
    }
    let seq = held.push(EventKind::Attach, host(OWNER), ERA).unwrap();
    for recorded in &mut held.pairs {
        recorded.attach = seq;
        recorded.pair.key = attachment_key(seq).unwrap();
    }
    let mut scene = Scene::new(vec![records(1, OWNER, None, held)]);
    scene.census = census_of(&[(scene.shards[0].record, 12)]);
    scene.volumes = vec![listed(volume(1), &[OWNER])];
    let plan = scene.plan();
    assert!(records_attach(&plan), "{:?}", plan.steps);
    assert_eq!(plan.shards[0].unit, Unit::Held);
}

#[test]
fn a_slot_s_first_record_is_parked_while_a_listed_gone_entry_holds_the_row_of_the_ended_owner_s_mark()
 {
    use crate::failover::records::MAX_EVENTS;
    let scene = |shown: &[u64]| {
        let mut held = volume_record();
        (held.events[0].kind, held.events[0].instance) = (EventKind::Ended, Some(instance(OWNER)));
        gone_entry(&mut held, 300, Some(300));
        while held.events.len() < MAX_EVENTS - 1 {
            held.push(EventKind::Detach, host(301), ERA).unwrap();
        }
        assert!(held.pinned(host(OWNER), held.events[0].seq).is_some());
        crowded_slot(held, shown)
    };
    let record = |scene: &Scene| Step::RecordAttach {
        shard: shard(1),
        host: host(12),
        target: Target::of(&scene.shards[0].record),
    };
    let reserved = ShardState::Enrolling {
        need: Need::Fresh,
        phase: EnrollPhase::Reserved,
        host: host(12),
    };
    let omitted = scene(&[]);
    let plan = omitted.plan();
    assert!(plan.steps.contains(&record(&omitted)), "{:?}", plan.steps);
    assert_eq!(plan.parked, []);
    assert_eq!(state_of(&plan, 1), (reserved, None));
    let showing = scene(&[300]);
    let plan = showing.plan();
    assert!(!plan.steps.contains(&record(&showing)), "{:?}", plan.steps);
    assert_eq!(plan.parked, [record(&showing)]);
    assert_eq!(state_of(&plan, 1), (reserved, None));
}

/// A replacement receipt of a later generation owes the owner's mark a row while the owner still holds its attach, so
/// the plan parks the first record that the write refuses. With no such receipt the owner's attach keeps the write open.
#[test]
fn a_slot_s_first_record_beside_a_pending_receipt_is_parked_while_a_listed_gone_entry_holds_the_mark_s_row()
 {
    use crate::failover::records::MAX_EVENTS;
    let plan_of = |pends: bool, shown: &[u64]| {
        let mut held = volume_record();
        gone_entry(&mut held, 300, Some(300));
        while held.events.len() < MAX_EVENTS - 1 {
            held.push(EventKind::Detach, host(301), ERA).unwrap();
        }
        let mut scene = crowded_slot(held, shown);
        owner_binds(&mut scene, Some(OWNER));
        scene.shards[0].judgement.health = Some(Health::Available);
        scene.shards[0].receipt = pends.then(receipt);
        let record = Step::RecordAttach {
            shard: shard(1),
            host: host(12),
            target: Target::of(&scene.shards[0].record),
        };
        let plan = scene.plan();
        (plan.steps.contains(&record), plan.parked == [record])
    };
    assert_eq!(plan_of(true, &[OWNER]), (true, false), "the entry leaves");
    assert_eq!(plan_of(true, &[OWNER, 300]), (false, true), "it stays");
    assert_eq!(plan_of(false, &[OWNER, 300]), (true, false), "no receipt");
}

#[test]
fn a_slot_s_first_record_removes_the_gone_entry_on_its_instance_where_a_listed_one_holds_the_row_of_the_ended_owner_s_mark()
 {
    use crate::failover::records::MAX_EVENTS;
    let mut held = volume_record();
    (held.events[0].kind, held.events[0].instance) = (EventKind::Ended, Some(instance(OWNER)));
    gone_entry(&mut held, 300, Some(12));
    gone_entry(&mut held, 302, Some(302));
    while held.events.len() < MAX_EVENTS - 1 {
        held.push(EventKind::Detach, host(301), ERA).unwrap();
    }
    assert!(held.pinned(host(OWNER), held.events[0].seq).is_some());
    let scene = crowded_slot(held, &[302]);
    let record = Step::RecordAttach {
        shard: shard(1),
        host: host(12),
        target: Target::of(&scene.shards[0].record),
    };
    let plan = scene.plan();
    assert!(plan.steps.contains(&record), "{:?}", plan.steps);
    assert_eq!(plan.parked, []);
}

#[test]
fn a_first_record_parked_for_the_row_of_the_ended_owner_s_mark_names_the_entry_cap_on_its_shard_s_row()
 {
    use crate::failover::records::MAX_EVENTS;
    let scene = |shown: &[u64]| {
        let mut held = volume_record();
        (held.events[0].kind, held.events[0].instance) = (EventKind::Ended, Some(instance(OWNER)));
        gone_entry(&mut held, 300, Some(300));
        while held.events.len() < MAX_EVENTS - 1 {
            held.push(EventKind::Detach, host(301), ERA).unwrap();
        }
        crowded_slot(held, shown)
    };
    let recorded = scene(&[]).plan();
    assert!(records_attach(&recorded), "{:?}", recorded.steps);
    assert_eq!(closed_of(&recorded, 1), None);
    let parked = scene(&[300]).plan();
    assert_eq!(parked.parked.len(), 1, "{:?}", parked.steps);
    assert_eq!(closed_of(&parked, 1), Some(Closed::EntryCap));
}

#[test]
fn a_plan_copies_no_record_to_learn_that_a_full_record_has_an_entry_to_remove() {
    use crate::failover::records::MAX_EVENTS;
    let allocations = |len: usize| {
        let mut held = volume_record();
        while held.events.len() < len {
            gone_entry(&mut held, 300, Some(300));
        }
        let mut scene = Scene::new(vec![records(1, OWNER, None, held)]);
        scene.census = census_of(&[(scene.shards[0].record, 12)]);
        owner_binds(&mut scene, Some(OWNER));
        scene.volumes = vec![listed(volume(1), &[OWNER])];
        let observation = scene.observation();
        let bounds = bounds_with(|_| {});
        let starts = BTreeMap::new();
        let before = crate::instrument::allocations();
        let plan = plan_at(&observation, &bounds, START, &starts, false);
        let made = crate::instrument::allocations() - before;
        assert!(records_attach(&plan), "{:?}", plan.steps);
        made
    };
    assert_eq!(allocations(MAX_EVENTS), allocations(2));
}

fn plan_moved(scene: &Scene, count: u32, owners: &[u64]) -> Plan {
    let owners: Vec<Host> = owners.iter().map(|&number| host(number)).collect();
    let slots = Slots::moved_to((shard(1), volume(1)), count, &owners);
    let units = counted(&scene.observation());
    plan_over(
        scene,
        &bounds_with(|_| {}),
        (&BTreeSet::new(), &slots),
        &units,
    )
}

#[test]
fn a_standby_read_silent_deposes_its_owner_only_where_no_successor_comes() {
    use super::takeover_fence::{FRESH_US, nominating};
    let mut scene = Scene::new(vec![records(1, OWNER, Some(12), volume_record())]);
    let nomination = nominating(&scene.shards[0].record, FRESH_US);
    scene.reports.get_mut(&12).unwrap().entries.push(nomination);
    scene.advanced.insert(OWNER, Some(START));
    let units = counted(&scene.observation());
    let bounds = bounds_with(|_| {});
    let mut observed = scene.observation();
    let views = &mut observed.zone.as_mut().unwrap().hosts;
    let standby = views.iter_mut().find(|view| view.entry.host == host(12));
    standby.unwrap().gap_us = Some(0);
    let starts = BTreeMap::new();
    let ends = |silent: &BTreeSet<Shard>, slots: &Slots| {
        let marks = (silent, slots);
        let plan = plan_seen(
            &observed,
            &bounds,
            &starts,
            marks,
            &units,
            (&Moves::NONE, &[]),
        );
        let end =
            |step: &Step| matches!(step, Step::End { host: ended, .. } if *ended == host(OWNER));
        plan.steps.iter().any(end)
    };
    let heard = BTreeSet::new();
    let silent: BTreeSet<Shard> = [shard(1)].into();
    let free = Slots::default();
    let bound = Slots::moved_to((shard(1), volume(1)), MOVES_MAX, &[host(14), host(OWNER)]);
    let moved = || Slots::moved_to((shard(1), volume(1)), 1, &[host(14), host(OWNER)]);
    let short = moved().shown_short(shard(1));
    assert!(ends(&heard, &free), "a standby that nominates");
    assert!(!ends(&silent, &free), "read silent, a successor comes");
    assert!(ends(&silent, &bound), "read silent at the move bound");
    assert!(ends(&heard, &bound), "at the move bound");
    assert!(
        !ends(&silent, &moved()),
        "read silent behind one move, a successor comes"
    );
    assert!(
        ends(&silent, &short),
        "read silent behind one move whose new owner shows a hold"
    );
    assert!(ends(&heard, &short), "behind such a move");
}

#[test]
fn the_plan_ranks_a_host_that_owned_the_shard_last_and_names_it_where_no_other_has_room() {
    let scene = Scene::standby_needs(1);
    assert_eq!(reserves(&plan_moved(&scene, 1, &[])), [(1, 12)]);
    assert_eq!(reserves(&plan_moved(&scene, 1, &[12])), [(1, 16)]);
    assert_eq!(reserves(&plan_moved(&scene, 1, &[12, 16])), [(1, 18)]);
    assert_eq!(reserves(&plan_moved(&scene, 1, &[12, 16, 18])), [(1, 12)]);
    let mut spent = Scene::standby_needs(1);
    for number in [16, 18] {
        let report = report_of(host(number), Gauge::known(0, 64), Gauge::known(2, 2));
        spent.reports.insert(number, report);
    }
    assert_eq!(reserves(&plan_moved(&spent, 1, &[12])), [(1, 12)]);
}

#[test]
fn a_marked_host_with_a_live_attach_is_named_where_the_tick_bars_the_new_attach_of_the_others() {
    let mut active = volume_record();
    live_attach(&mut active, 16, true);
    let mut scene = listed_live(Scene::new(vec![records(1, OWNER, None, active)]));
    assert_eq!(reserves(&plan_moved(&scene, 1, &[])), [(1, 16)]);
    assert_eq!(reserves(&plan_moved(&scene, 1, &[16])), [(1, 12)]);
    scene.listing.zone_hold = true;
    assert_eq!(reserves(&plan_moved(&scene, 1, &[16])), [(1, 16)]);
    let mut second = volume_record();
    live_attach(&mut second, 16, true);
    let shards = vec![
        records(1, OWNER, None, volume_record()),
        records(2, OWNER, None, second),
    ];
    let mut pair = Scene::new(shards);
    pair.volumes[1] = listed(volume(2), &[OWNER, 16]);
    let slots = Slots::moved_to((shard(2), volume(2)), 1, &[host(16)]);
    let plan = |starts: u32| {
        let bounds = bounds_with(|config| config.attach_starts_per_window = starts);
        plan_over(&pair, &bounds, (&BTreeSet::new(), &slots), &[])
    };
    let first = (shard(1), host(12), volume(1));
    let roomy = plan(2);
    assert_eq!(reserves(&roomy), [(1, 12), (2, 18)]);
    assert_eq!(roomy.starts, [first, (shard(2), host(18), volume(2))]);
    let full = plan(1);
    assert_eq!(reserves(&full), [(1, 12), (2, 16)]);
    assert_eq!(full.starts, [first]);
}

#[test]
fn a_marked_host_is_named_under_the_silent_share_and_judges_a_start_past_the_in_flight_limit() {
    let named = Scene::new(vec![records(1, OWNER, Some(13), volume_record())]);
    let silent = BTreeSet::from([shard(1)]);
    let slots = Slots::moved_to((shard(1), volume(1)), 1, &[host(12)]);
    let two = bounds_with(|config| config.attach_starts_per_window = 2);
    let observed = named.observation();
    let plan = |starts: &[(Shard, Host, VolumeId)]| {
        let starts = starts.iter().map(|&start| (start, START)).collect();
        let marks = (&silent, &slots);
        plan_seen(&observed, &two, &starts, marks, &[], (&Moves::NONE, &[]))
    };
    assert_eq!(reserves(&plan(&[])), [(1, 16)]);
    let paid = (shard(1), host(12), volume(1));
    let shared = plan(&[paid]);
    assert_eq!(reserves(&shared), [(1, 12)]);
    assert_eq!(shared.starts, [paid]);

    let fresh = BTreeMap::from([((shard(2), host(12), volume(2)), START)]);
    let one = bounds_with(|config| {
        config.population_cap = 1;
        config.attach_starts_per_window = 1;
        config.enroll_inflight_max = 1;
    });
    let slots = Slots::moved_to((shard(1), volume(1)), 1, &[host(16)]);
    let past = |scene: &Scene| {
        let observed = scene.observation();
        let units = counted(&observed);
        let marks = (&BTreeSet::new(), &slots);
        plan_seen(&observed, &one, &fresh, marks, &units, (&Moves::NONE, &[]))
    };
    let mut scene = fresh_scene();
    let window = past(&scene);
    assert!(leaves_out(&window, 1), "{:?}", window.steps);
    assert_eq!(state_of(&window, 1).1, None);
    live_attach(&mut scene.shards[0].active, 16, true);
    scene.volumes[0] = listed(volume(1), &[OWNER, 16]);
    let unit = past(&scene);
    assert!(withholds(&unit, 1), "{:?}", state_of(&unit, 1));
}

#[test]
fn a_slot_held_at_the_move_bound_leaves_the_one_unit_to_the_start_of_a_lost_owner_s_shard() {
    let shards = vec![
        records(1, OWNER, None, volume_record()),
        records(2, 14, None, volume_record()),
    ];
    let mut scene = Scene::new(shards);
    scene.verdicts.insert(14, HostEvidence::Lost);
    scene.census = census_of(&[(scene.shards[0].record, 16)]);
    let bounds = bounds_with(|config| config.enroll_inflight_max = 1);
    let kept = counted(&scene.observation());
    for units in [&kept[..], &[]] {
        let plan = |count: u32| {
            let slots = Slots::moved_to((shard(1), volume(1)), count, &[host(12)]);
            plan_over(&scene, &bounds, (&BTreeSet::new(), &slots), units)
        };
        let started =
            |plan: &Plan| -> Vec<u32> { reserves(plan).iter().map(|&(n, _)| n).collect() };
        let below = plan(MOVES_MAX - 1);
        assert_eq!(
            (below.shards[0].unit, started(&below)),
            (Unit::Held, vec![])
        );
        let held = plan(MOVES_MAX);
        assert_eq!(
            (held.shards[0].unit, started(&held)),
            (Unit::Absent, vec![2])
        );
    }
}

#[test]
fn at_the_move_bound_a_standby_need_plans_no_enrollment_step_and_a_fresh_need_passes() {
    let bound = (ShardState::NoCandidate, Some(Blocker::MoveBound));
    let start = Scene::standby_needs(1);
    let mut slotted = Scene::standby_needs(1);
    slotted.census = census_of(&[(slotted.shards[0].record, 16)]);
    for scene in [&start, &slotted] {
        let below = plan_moved(scene, MOVES_MAX - 1, &[12]);
        assert_eq!(below.steps.len(), 1, "{:?}", below.steps);
        for count in [MOVES_MAX, MOVES_MAX + 1] {
            let held = plan_moved(scene, count, &[12]);
            assert_eq!(state_of(&held, 1), bound);
            assert_eq!((held.steps.len(), held.inflight), (0, 0));
        }
    }
    assert_eq!(plan_moved(&slotted, MOVES_MAX - 1, &[12]).inflight, 1);
    let named = Scene::new(vec![records(1, OWNER, Some(13), volume_record())]);
    let kept = plan_moved(&named, MOVES_MAX, &[12]);
    assert_eq!(state_of(&kept, 1), (ShardState::Protected, None));
    assert_eq!(kept.steps, []);
    let silent = BTreeSet::from([shard(1)]);
    let succeed = |count: u32| {
        let slots = Slots::moved_to((shard(1), volume(1)), count, &[host(12)]);
        plan_over(&named, &bounds_with(|_| {}), (&silent, &slots), &[])
    };
    assert_eq!(
        state_of(&succeed(MOVES_MAX - 1), 1).1,
        Some(Blocker::StandbySilent)
    );
    assert_eq!(state_of(&succeed(MOVES_MAX), 1), bound);
    assert_eq!(succeed(MOVES_MAX).steps, []);
    let mut lost = Scene::standby_needs(1);
    lost.verdicts.insert(OWNER, HostEvidence::Lost);
    let fresh = plan_moved(&lost, MOVES_MAX, &[12]);
    assert_eq!(reserves(&fresh), reserves(&plan_moved(&lost, 0, &[])));
    assert_eq!(reserves(&fresh).len(), 1);
    let need = Need::Fresh;
    let state = state_of(&fresh, 1).0;
    assert!(
        matches!(state, ShardState::Enrolling { need: held, .. } if held == need),
        "{state:?}"
    );
}

/// The statements one plan reads (`STATEMENT_VISITS`) over `hosts` hosts that each state their row's instance and
/// `shards` shards of one owner that each need a standby, every other host a candidate of every shard's placement
/// rule or outside it.
fn statement_visits(hosts: u64, shards: u32) -> u64 {
    let mut scene = Scene::standby_needs(shards);
    scene.listing.hosts = (OWNER..OWNER + hosts)
        .map(|n| placed(n, (n % 3) as u32, (n % 2) as u16))
        .collect();
    let numbers = scene.listing.hosts.iter().map(|entry| entry.host.get());
    scene.verdicts = numbers.clone().map(|n| (n, HostEvidence::Live)).collect();
    scene.reports = numbers.map(|n| (n, plenty(n))).collect();
    let mut observation = scene.observation();
    let view = observation.zone.as_mut().ok().unwrap();
    for host in &mut view.hosts {
        host.stated = Some(host.entry.instance);
        host.last_stated = host.stated;
    }
    STATEMENT_VISITS.set(0);
    let plan = plan_with(&observation, &bounds_with(|_| {}));
    let visits = STATEMENT_VISITS.get();
    assert!(!reserves(&plan).is_empty(), "{:?}", plan.shards);
    visits
}

#[test]
fn a_plan_reads_each_statement_once_a_survey_and_a_search_for_each_candidate_of_each_shard() {
    let (hosts, shards) = (96, 8);
    let visits = statement_visits(hosts, shards);
    let search = 2 * (u64::from(hosts.ilog2()) + 3);
    let bound = hosts + u64::from(shards) * hosts * search;
    assert!(visits <= bound, "{visits} visits above {bound}");
    let wide = statement_visits(2 * hosts, shards);
    assert!(
        wide < 3 * visits,
        "{wide} visits for twice the hosts of {visits}"
    );
}

fn alarms_on(plan: &Plan, step: Step) -> Vec<Option<crate::failover::zone_loop::actuate::Reason>> {
    let lines = plan.unrun().filter(|(line, _)| *line == step);
    lines.map(|(_, reason)| reason).collect()
}

#[test]
fn a_stuck_entry_s_end_that_a_transfer_s_hold_keeps_back_stands_in_no_list_and_reads_no_alarm() {
    use crate::failover::zone_loop::actuate::Reason;
    let mut scene = Scene::standby_needs(1);
    let records = &mut scene.shards[0];
    let stuck = BTreeSet::from([plant_unbound(records, 13), plant_unbound(records, 14)]);
    scene.listing.hosts.retain(|entry| entry.host != host(14));
    let mut observation = scene.observation();
    let view = observation.zone.as_mut().ok().unwrap();
    let third = view
        .hosts
        .iter_mut()
        .find(|view| view.entry.host == host(13));
    third.unwrap().stated = Some(instance(99));
    let end = |third: u64| Step::End {
        shard: shard(1),
        host: host(third),
        fenced: false,
    };
    let bounds = bounds_with(|_| {});
    let lines = |withheld: &[(u32, u64)]| {
        let plan = plan_stuck_of(&observation, &bounds, &stuck, withheld);
        assert_eq!(ends(&plan), [0u64; 0], "{withheld:?}");
        let alarms = [alarms_on(&plan, end(14)), alarms_on(&plan, end(13))];
        (plan.refused, plan.mismatched, alarms)
    };
    let (binding, mismatch) = (vec![Some(Reason::Binding)], vec![Some(Reason::RowMismatch)]);
    let open = (
        vec![end(14)],
        vec![end(13)],
        [binding.clone(), mismatch.clone()],
    );
    assert_eq!(
        lines(&[]),
        open,
        "with no hold each end is due and reads its alarm"
    );
    let none = (vec![], vec![], [vec![], vec![]]);
    assert_eq!(
        lines(&[(1, 20)]),
        none,
        "a transfer to another host keeps both ends back"
    );
    let unbound = (vec![end(14)], vec![], [binding, vec![]]);
    assert_eq!(
        lines(&[(1, 14)]),
        unbound,
        "the end of the transfer's target stays due"
    );
    let contradicted = (vec![], vec![end(13)], [vec![], mismatch]);
    assert_eq!(
        lines(&[(1, 13)]),
        contradicted,
        "the end of the transfer's target stays due"
    );
}

#[test]
fn a_detach_that_a_transfer_s_hold_keeps_back_stands_in_no_list_and_reads_no_alarm() {
    use crate::failover::zone_loop::actuate::Reason;
    let mut scene = third_attached(false);
    let active = &mut scene.shards[0].active;
    let seq = active.live(host(13)).unwrap();
    let event = active.events.iter_mut().find(|event| event.seq == seq);
    event.unwrap().kind = EventKind::Ended;
    scene.volumes = vec![listed(volume(1), &[13])];
    let mut observation = scene.observation();
    let view = observation.zone.as_mut().ok().unwrap();
    let owner = view
        .hosts
        .iter_mut()
        .find(|view| view.entry.host == host(OWNER));
    owner.unwrap().last_stated = Some(instance(13));
    let detach = Step::Detach {
        shard: shard(1),
        host: host(13),
    };
    let (bounds, silent) = (bounds_with(|_| {}), BTreeSet::new());
    let lines = |withheld: &[(u32, u64)]| {
        let none = &Moves::NONE;
        let plan = plan_silent_of(&scene, &observation, &bounds, &silent, &[], none, withheld);
        assert!(
            !plan.steps.contains(&detach),
            "{withheld:?}: {:?}",
            plan.steps
        );
        let alarms = alarms_on(&plan, detach);
        (plan.refused, alarms)
    };
    let held = (vec![detach], vec![Some(Reason::Binding)]);
    assert_eq!(
        lines(&[]),
        held,
        "the owner's last statement of the instance holds the detach"
    );
    let none = (vec![], vec![]);
    assert_eq!(
        lines(&[(1, 20)]),
        none,
        "a transfer to another host keeps the detach back"
    );
    assert_eq!(
        lines(&[(1, 13)]),
        held,
        "the detach of the transfer's target stays due"
    );
}

#[test]
fn a_first_record_that_a_transfer_s_hold_keeps_back_stands_in_no_list_and_reads_no_alarm() {
    use crate::failover::zone_loop::actuate::Reason;
    let contradicted = returning_slot(records(1, OWNER, Some(13), volume_record()));
    let mut unaccounted = returning_slot(records(1, OWNER, Some(13), volume_record()));
    let owner = unaccounted.shards[0].active.live(host(OWNER)).unwrap();
    let entry = (unaccounted.shards[0].active.events.iter_mut()).find(|entry| entry.seq == owner);
    entry.unwrap().instance = None;
    unaccounted.volumes[0].attachments = vec![instance(77).as_str().to_owned()];
    let target = Target::of(&contradicted.shards[0].record);
    let record = Step::RecordAttach {
        shard: shard(1),
        host: host(12),
        target,
    };
    let (bounds, silent) = (bounds_with(|_| {}), BTreeSet::new());
    let lines = |scene: &Scene, withheld: &[(u32, u64)]| {
        let mut observation = scene.observation();
        let view = observation.zone.as_mut().ok().unwrap();
        let slot = view
            .hosts
            .iter_mut()
            .find(|view| view.entry.host == host(12));
        slot.unwrap().stated = Some(instance(99));
        let none = &Moves::NONE;
        let plan = plan_silent_of(scene, &observation, &bounds, &silent, &[], none, withheld);
        assert!(
            !plan.steps.contains(&record),
            "{withheld:?}: {:?}",
            plan.steps
        );
        let alarms = alarms_on(&plan, record);
        (plan.parked, plan.mismatched, alarms)
    };
    let mismatch = (vec![], vec![record], vec![Some(Reason::RowMismatch)]);
    let binding = (vec![record], vec![], vec![Some(Reason::Binding)]);
    for (scene, due) in [(&contradicted, mismatch), (&unaccounted, binding)] {
        assert_eq!(
            lines(scene, &[]),
            due,
            "with no hold the parked record reads its alarm"
        );
        let none = (vec![], vec![], vec![]);
        assert_eq!(
            lines(scene, &[(1, 20)]),
            none,
            "a transfer to another host keeps the record back"
        );
        assert_eq!(
            lines(scene, &[(1, 12)]),
            due,
            "the record of the transfer's target stays due"
        );
    }
}

/// Shard 1 under an owner whose attach has ended and binds its instance, with standby 13 enrolled and named.
fn ended_owner() -> VolumeRecord {
    let mut active = VolumeRecord {
        volume: volume(1),
        ..lineage(&[(host(13), c_pair())])
    };
    bind(&mut active, 13);
    let seq = active.live(host(OWNER)).unwrap();
    let entry = active.events.iter_mut().find(|event| event.seq == seq);
    let entry = entry.unwrap();
    (entry.kind, entry.instance) = (EventKind::Ended, Some(instance(OWNER)));
    active
}

fn refused_under(scene: &Scene, stated: u64, step: Step, withheld: &[(u32, u64)]) -> (bool, usize) {
    let mut observation = scene.observation();
    let view = observation.zone.as_mut().ok().unwrap();
    let standby = view
        .hosts
        .iter_mut()
        .find(|view| view.entry.host == host(13));
    standby.unwrap().last_stated = Some(instance(stated));
    let (bounds, silent) = (bounds_with(|_| {}), BTreeSet::new());
    let none = &Moves::NONE;
    let plan = plan_silent_of(scene, &observation, &bounds, &silent, &[], none, withheld);
    let named = plan.refused.iter().filter(|line| **line == step).count();
    (plan.steps.contains(&step), named)
}

#[test]
fn a_held_detach_that_an_ended_owner_s_takeover_waits_for_keeps_its_line_under_a_transfer_s_hold() {
    let mut active = ended_owner();
    let seq = active.push(EventKind::Attach, host(14), ERA).unwrap();
    let entry = active.events.iter_mut().find(|event| event.seq == seq);
    let entry = entry.unwrap();
    (entry.kind, entry.instance) = (EventKind::Ended, Some(instance(14)));
    assert!(crate::failover::reconcile::fence_waits(
        &active,
        host(OWNER),
        host(14)
    ));
    let mut scene = Scene::new(vec![records(1, OWNER, Some(13), active)]);
    scene.volumes = vec![listed(volume(1), &[13, 14])];
    scene.verdicts.insert(OWNER, HostEvidence::Lost);
    let detach = Step::Detach {
        shard: shard(1),
        host: host(14),
    };
    let held = (false, 1);
    assert_eq!(
        refused_under(&scene, 14, detach, &[]),
        held,
        "the standby's last statement of the instance holds the detach"
    );
    assert_eq!(
        refused_under(&scene, 14, detach, &[(1, 20)]),
        held,
        "the takeover waits for this detach, so its line stands under the hold"
    );
    assert_eq!(refused_under(&scene, 14, detach, &[(1, 14)]), held);
}

#[test]
fn the_takeover_fence_s_held_detach_of_an_ended_owner_keeps_its_line_under_a_transfer_s_hold() {
    let mut scene = Scene::new(vec![records(1, OWNER, Some(13), ended_owner())]);
    scene.volumes = vec![listed(volume(1), &[OWNER, 13])];
    scene.verdicts.insert(OWNER, HostEvidence::Lost);
    let detach = Step::Detach {
        shard: shard(1),
        host: host(OWNER),
    };
    let held = (false, 1);
    assert_eq!(
        refused_under(&scene, OWNER, detach, &[]),
        held,
        "the standby's last statement of the owner's instance holds the fence's detach"
    );
    assert_eq!(
        refused_under(&scene, OWNER, detach, &[(1, 20)]),
        held,
        "the hold keeps no step of the fence back, so the fence's line stands"
    );
    assert_eq!(refused_under(&scene, OWNER, detach, &[(1, 13)]), held);
}

/// The plan of `observed` at `START` with no silent shard, no unit and no start credit but `starts`, under the
/// slot memory `slots`.
fn plan_marked(
    observed: &Observation,
    bounds: &ZoneBounds,
    starts: &BTreeMap<(Shard, Host, VolumeId), u64>,
    slots: &Slots,
) -> Plan {
    let marks = (&BTreeSet::new(), slots);
    plan_seen(observed, bounds, starts, marks, &[], (&Moves::NONE, &[]))
}

/// LISTED-STANDBY over a volume whose record names another shard. The named, enrolled standby 13 has failed by
/// its slot's clock, a whole listing omits its instance and the directory lists no third host, so the
/// enrollment reserves nobody and the standby keeps its `Attach` request. HOLD-UNDER-NAMED-SHARD holds that
/// step back, and `Plan::refused` names it once. A plan that lists the standing request beside the step it
/// already held back names it twice, and the tick counts two refusals of one step.
#[test]
fn a_timed_out_standby_s_attach_over_a_volume_of_another_shard_is_refused_once() {
    let mut scene = Scene::new(vec![records(1, OWNER, Some(13), volume_record())]);
    scene.shards[0].active.shard = Some(shard(2));
    scene.volumes = vec![listed(volume(1), &[OWNER])];
    let kept = |entry: &HostEntry| [OWNER, 13].contains(&entry.host.get());
    scene.listing.hosts.retain(kept);
    let attach = Step::Attach {
        shard: shard(1),
        host: host(13),
        target: Target::of(&scene.shards[0].record),
    };
    let bounds = bounds_with(|_| {});
    let inside = plan_silent_under(&scene, &bounds, &BTreeSet::new(), &[]);
    assert_eq!(
        (&inside.steps[..], &inside.refused[..]),
        (&[][..], &[attach][..]),
        "control"
    );
    let failed = [(shard(1), host(13))];
    let past = plan_silent_under(&scene, &bounds, &BTreeSet::new(), &failed);
    assert_eq!(
        (&past.steps[..], &past.refused[..]),
        (&[][..], &[attach][..])
    );
}

/// LISTED-STANDBY behind a failed successor. The named, enrolled standby 13 has failed by its slot's clock and a
/// whole listing omits its instance. Host 12, reserved in its place, holds the census entry and an enrolled
/// attach, and has failed for the slot in its turn; the directory lists no further host. The enrollment then
/// reserves nobody, so the standby's `Attach` request stands on the survey. A plan that counts the census
/// entry of a failed host as a displacement gives the shard no step until the standby's failure expires.
#[test]
fn a_timed_out_standby_keeps_its_attach_request_behind_a_successor_that_failed_in_its_turn() {
    let mut active = volume_record();
    live_attach(&mut active, 12, true);
    let mut scene = Scene::new(vec![records(1, OWNER, Some(13), active)]);
    scene.census = census_of(&[(shard_record(1, OWNER, None), 12)]);
    scene.volumes = vec![listed(volume(1), &[OWNER, 12])];
    let kept = |entry: &HostEntry| [OWNER, 12, 13].contains(&entry.host.get());
    scene.listing.hosts.retain(kept);
    let attach = Step::Attach {
        shard: shard(1),
        host: host(13),
        target: Target::of(&scene.shards[0].record),
    };
    let attaches = |plan: &Plan| -> Vec<Step> {
        let attach = |step: &&Step| matches!(step, Step::Attach { .. });
        plan.steps.iter().filter(attach).copied().collect()
    };
    let bounds = bounds_with(|_| {});
    let standby = [(shard(1), host(13))];
    let resumed = plan_silent_under(&scene, &bounds, &BTreeSet::new(), &standby);
    assert_eq!(
        attaches(&resumed),
        [],
        "control: the successor's enrollment goes on"
    );
    let both = [(shard(1), host(13)), (shard(1), host(12))];
    let plan = plan_silent_under(&scene, &bounds, &BTreeSet::new(), &both);
    assert_eq!(attaches(&plan), [attach], "{:?}", state_of(&plan, 1));
}

/// The scene of `a_start_reserves_the_host_whose_first_record_leaves_the_owner_s_mark_its_row`: fifteen of sixteen
/// event rows, where the first record of host 16 alone leaves the owner's mark a row. Host 16 failed for the
/// slot and its failure has stood out its two bounds, so the failure's time alone still ranks it. The start
/// reserves host 16: a record that fits ranks ahead of the failure's time. An order that reads the failure
/// first reserves host 12, whose record leaves the fence no row for the owner's mark.
#[test]
fn a_start_ranks_a_first_record_that_fits_ahead_of_a_failure_that_stood_out_its_bounds() {
    use crate::failover::records::MAX_EVENTS;
    let scene = start_scene(MAX_EVENTS - 1, None, &[OWNER], None);
    let observed = scene.observation();
    let bounds = bounds_with(|_| {});
    let untried = plan_marked(&observed, &bounds, &BTreeMap::new(), &Slots::default());
    assert_eq!(reserves(&untried), [(1, 16)], "control");
    let ranked = Slots::default().failed_at((shard(1), host(16)), volume(1), 0, false);
    let plan = plan_marked(&observed, &bounds, &BTreeMap::new(), &ranked);
    assert_eq!(reserves(&plan), [(1, 16)]);
    let out = Slots::default().failed_at((shard(1), host(16)), volume(1), 0, true);
    let plan = plan_marked(&observed, &bounds, &BTreeMap::new(), &out);
    assert_eq!(
        reserves(&plan),
        [(1, 12)],
        "a failure inside its bounds is no candidate"
    );
}

/// Three hosts can take shard 1's new attach and rank alike but for their marks: host 12 carries the move mark,
/// host 16 the time of a failure that stood out its bounds, host 18 neither. The start window of one start is
/// full with host 16's own start, which the window still holds. The admission tries the order with both marks,
/// which names host 18 and which the window stops, then the order without the failure's time, which names
/// host 16, whose start is paid: the plan reserves host 16 and admits no start beyond the one the window
/// held. An admission that falls back to the order without both marks alone names host 12, which the window
/// stops as well, and reserves nobody.
#[test]
fn a_full_window_admits_the_paid_start_of_a_host_that_only_its_failure_s_time_ranks_behind() {
    let scene = Scene::standby_needs(1);
    let observed = scene.observation();
    let bounds = bounds_with(|config| config.attach_starts_per_window = 1);
    let none = BTreeMap::new();
    let marked = Slots::moved_to((shard(1), volume(1)), 1, &[host(12)]).failed_at(
        (shard(1), host(16)),
        volume(1),
        0,
        false,
    );
    let open = plan_marked(&observed, &bounds, &none, &marked);
    assert_eq!(reserves(&open), [(1, 18)], "control: an open window");
    let unmarked = plan_marked(&observed, &bounds, &none, &Slots::default());
    assert_eq!(reserves(&unmarked), [(1, 12)], "control: no mark");
    let paid = (shard(1), host(16), volume(1));
    let starts = BTreeMap::from([(paid, START)]);
    let plan = plan_marked(&observed, &bounds, &starts, &marked);
    assert_eq!(reserves(&plan), [(1, 16)], "{:?}", plan.shards[0].limit);
    assert_eq!(plan.starts, [paid]);
}

/// LISTED-STANDBY beside a live owner: the named, enrolled standby 13 has failed by its slot's clock, a whole
/// listing omits its instance, and its held report states a takeover refused `Unfenced`. A statement with a
/// `Report age`, in a report read within one period and one tick, keeps the standby its place and its `Attach`
/// request for the takeover's bound (`fence_us + silent_us`) from the survey that failed it. A statement with
/// no age, and one that stands past that bound, keep nothing: the standby reads timed out and the start reserves
/// another host. A plan that reads the refusal's shape alone keeps a standby that can not attach in its place
/// for as long as its process restates the refusal.
#[test]
fn a_refused_takeover_keeps_a_timed_out_standby_its_place_for_the_takeover_s_bound_alone() {
    use super::takeover_fence::{FRESH_US, nominating};
    let mut scene = Scene::new(vec![records(1, OWNER, Some(13), volume_record())]);
    scene.volumes = vec![listed(volume(1), &[OWNER])];
    let record = scene.shards[0].record;
    let bounds = bounds_with(|_| {});
    let takeover_us = bounds.fence_us() + bounds.silent_us();
    assert!(takeover_us < START);
    let attach = Step::Attach {
        shard: shard(1),
        host: host(13),
        target: Target::of(&record),
    };
    let mut plan = |age_us: Option<u64>, failed_us: u64| {
        let report = scene.reports.get_mut(&13).unwrap();
        report.entries = vec![nominating(&record, age_us)];
        let mut observed = scene.observation();
        let views = &mut observed.zone.as_mut().unwrap().hosts;
        let standby = views.iter_mut().find(|view| view.entry.host == host(13));
        standby.unwrap().gap_us = Some(0);
        let slots = Slots::default().failed_at((shard(1), host(13)), volume(1), failed_us, true);
        plan_marked(&observed, &bounds, &BTreeMap::new(), &slots)
    };
    let waits = plan(FRESH_US, START - takeover_us);
    assert_eq!(waits.steps, [attach], "control: inside the bound");
    let unaged = plan(None, START - takeover_us);
    assert_eq!(reserves(&unaged).len(), 1, "no age: {:?}", unaged.steps);
    let late = plan(FRESH_US, START - takeover_us - 1);
    assert_eq!(reserves(&late).len(), 1, "past the bound: {:?}", late.steps);
}
