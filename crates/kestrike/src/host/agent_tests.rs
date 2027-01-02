use std::cell::Cell;
use std::num::NonZeroU64;

use super::{
    Agent, HostSample, Inputs, Keys, Outputs, RESTART_GRACE_US, ReportSink, STALE_US, Synced,
    Unbuilt,
};
use crate::failover::arbiter::{Clock, Partition};
use crate::failover::attachments::InstanceId;
use crate::failover::detect::beat::{self, BeatError, Header};
use crate::failover::detect::host::{
    MAX_PROBERS, ProbeRequest, Reading, WatchBounds, WatchRefusal,
};
use crate::failover::detect::probe::{self, Message, ProbeError, ProbeKey};
use crate::failover::detect::tests::{DECLARED, SILENT, bounds, clock, header, key, sealed};
use crate::failover::detect::{Failure, Liveness};
use crate::failover::records::{Host, ShardRecord, VolumeId, VolumeState as Recorded};
use crate::failover::report::tests::bare;
use crate::failover::report::{
    BuildIdentity, ClockTrust, Detector, Gauge, Headroom, Health, HostReport, MAX_ENTRIES, Members,
    Reader, RecordedRole, Recovery, RecoveryKind, RecoveryOutcome, ReportKey, VolumeEntry, Writer,
    held_tenure,
};
use crate::failover::report::{Ended, Phase};
use crate::failover::retire::Target;
use crate::failover::rollout::tests::{self as gate_tests, World};
use crate::failover::rollout::{Command, Decision, MoveId, Reason};
use crate::failover::serving::State;
use crate::failover::sim::{host, instance_of_host};
use crate::failover::standbys::Zone;
use crate::failover::zone_loop::directory::{
    Color, DerivedKey, Directory, DirectoryState, HostEntry, HostProjection, Listing, Placement,
};
use crate::host::link::tests::{incarnation, run};
use crate::host::link::{Inbound, Incarnation, Run, Status};
use crate::host::time_namespace::{PROC_TIME_INIT_INO, Refused, Source};
use crate::host::{Exit, HostGate};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration, VolumeState};
use crate::storage::store_tests::record as base_record;

pub(crate) const OWN: u64 = 1;
const BOOT: [u8; 16] = [0xA1; 16];

/// The boot nonce of the test agent of host `h`; [`BOOT`] is the observer's.
pub(crate) fn own_entry(status: &Status) -> Option<VolumeEntry> {
    Agent::own_entry(status)
}

pub(crate) fn boot_of(h: Host) -> [u8; 16] {
    [h.get() as u8 | 0xA0; 16]
}
const H: u64 = 10;

thread_local! {
    static UNREVALIDATED: Cell<bool> = const { Cell::new(false) };
    static PUBLISHED_ONLY: Cell<bool> = const { Cell::new(false) };
    static UNBOUND: Cell<bool> = const { Cell::new(false) };
    static ANY_HOLD: Cell<bool> = const { Cell::new(false) };
    static FIRED: Cell<bool> = const { Cell::new(false) };
    static FRESH_LATCH: Cell<bool> = const { Cell::new(false) };
    static UNORDERED: Cell<bool> = const { Cell::new(false) };
    static KEPT_ORDER: Cell<bool> = const { Cell::new(false) };
    static EARLY_CREDIT: Cell<bool> = const { Cell::new(false) };
    static HELD_CREDIT: Cell<bool> = const { Cell::new(false) };
    static UNBOUNDED: Cell<bool> = const { Cell::new(false) };
    static UNMARKED: Cell<bool> = const { Cell::new(false) };
    static FIRST_KEYS: Cell<bool> = const { Cell::new(false) };
    static REFUSED_ALONE: Cell<bool> = const { Cell::new(false) };
    static SHORT_GAP: Cell<bool> = const { Cell::new(false) };
    static BOUND_FROM_GAP: Cell<bool> = const { Cell::new(false) };
    static UNSTARTED: Cell<bool> = const { Cell::new(false) };
    static REARMED: Cell<bool> = const { Cell::new(false) };
    static SPENT_KEPT: Cell<bool> = const { Cell::new(false) };
    static UNHELD: Cell<bool> = const { Cell::new(false) };
    static RUN_ENDS_WITH_ITS_HOLD: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn run_ends_with_its_hold() -> bool {
    RUN_ENDS_WITH_ITS_HOLD.with(Cell::get)
}

pub(super) fn unheld() -> bool {
    UNHELD.with(Cell::get)
}

pub(super) fn short_gap() -> bool {
    SHORT_GAP.with(Cell::get)
}

pub(super) fn bound_from_gap() -> bool {
    BOUND_FROM_GAP.with(Cell::get)
}

pub(super) fn unstarted() -> bool {
    UNSTARTED.with(Cell::get)
}

pub(super) fn rearmed(ends: bool) -> bool {
    ends && REARMED.with(Cell::get)
}

pub(super) fn spent_kept() -> bool {
    SPENT_KEPT.with(Cell::get)
}

/// The health rule's mutant: a held or silent process makes the host unhealthy whether or not its shard names a
/// standby elsewhere. `quiet` is true when the health rule read the host healthy and one of its processes is held or
/// silent. An armed mutant returns `quiet`, which turns that reading unhealthy, and then sets [`fired`].
pub(super) fn any_hold(quiet: bool) -> bool {
    fire(&ANY_HOLD, quiet)
}

/// The incarnation-order mutant: the agent takes a status of an incarnation below its volume's newest. `older` is
/// true for such a status. An armed mutant returns `older`, on which the agent takes the status, and then sets
/// [`fired`].
pub(super) fn unordered(older: bool) -> bool {
    fire(&UNORDERED, older)
}

pub(super) fn unbounded(bounded: bool) -> bool {
    fire(&UNBOUNDED, bounded)
}

pub(super) fn unmarked(marked: bool) -> bool {
    fire(&UNMARKED, marked)
}

pub(super) fn first_keys(later: bool) -> bool {
    fire(&FIRST_KEYS, later)
}

/// The plant under which a latch gives its candidate only while a row of its volume is fresh, whichever status that
/// row holds.
pub(super) fn fresh_latch() -> bool {
    FRESH_LATCH.with(Cell::get)
}

/// The plant under which a heartbeat takes the fresh statuses in the agent's kept order, a listed role's and an
/// unlisted role's alike.
pub(super) fn kept_order() -> bool {
    KEPT_ORDER.with(Cell::get)
}

/// The plant under which the final entry of an incarnation that ended ahead of serving credits its owned role in
/// the producer-missing gauge.
pub(super) fn early_credit() -> bool {
    EARLY_CREDIT.with(Cell::get)
}

/// The plant under which the final held entry of a restart whose bump was not sent, or of a bring-up held on a
/// refused warm load, credits its owned role in the producer-missing gauge. The entry of a restart held after a bump
/// whose reply is unknown, the shape `VolumeEntry::held_restart` names, stays uncredited under it.
pub(super) fn held_credit() -> bool {
    HELD_CREDIT.with(Cell::get)
}

pub(super) fn refused_alone(counts: [u64; 4]) -> [u64; 4] {
    match REFUSED_ALONE.with(Cell::get) {
        true => [counts[0], 0, 0, 0],
        false => counts,
    }
}

pub(super) fn unbound() -> bool {
    UNBOUND.with(Cell::get)
}

pub(super) fn unrevalidated() -> bool {
    UNREVALIDATED.with(Cell::get)
}

/// The nomination mutant: the agent keeps only the nominations the last tick published. `drops` is true when
/// clearing the kept nominations ahead of that tick's publications changes them. An armed mutant returns `drops`,
/// on which the agent clears them, and then sets [`fired`].
pub(super) fn published_only(drops: bool) -> bool {
    fire(&PUBLISHED_ONLY, drops)
}

/// Whether `plant` is armed and `changes` the agent's decision at its hook, which sets [`fired`].
fn fire(plant: &'static std::thread::LocalKey<Cell<bool>>, changes: bool) -> bool {
    let fires = changes && plant.with(Cell::get);
    if fires {
        FIRED.with(|fired| fired.set(true));
    }
    fires
}

/// Whether the `any-hold`, the `published-only` or the `unordered` plant changed an agent's decision on this thread
/// since the last [`arm`].
pub(crate) fn fired() -> bool {
    FIRED.with(Cell::get)
}

/// Whether any plant of [`planted`] is set on this thread.
pub(crate) fn armed() -> bool {
    [
        &UNBOUND,
        &UNREVALIDATED,
        &PUBLISHED_ONLY,
        &ANY_HOLD,
        &FRESH_LATCH,
        &UNORDERED,
        &KEPT_ORDER,
        &EARLY_CREDIT,
        &HELD_CREDIT,
        &UNBOUNDED,
        &UNMARKED,
        &FIRST_KEYS,
        &REFUSED_ALONE,
        &SHORT_GAP,
        &BOUND_FROM_GAP,
        &UNSTARTED,
        &REARMED,
        &SPENT_KEPT,
        &UNHELD,
        &RUN_ENDS_WITH_ITS_HOLD,
    ]
    .into_iter()
    .any(|plant| plant.with(Cell::get))
}

/// Arms `plant` on this thread until [`disarm`] and clears [`fired`].
pub(crate) fn arm(plant: &'static str) {
    FIRED.with(|fired| fired.set(false));
    cell_of(plant).with(|plant| plant.set(true));
}

/// Clears `plant` on this thread.
pub(crate) fn disarm(plant: &'static str) {
    cell_of(plant).with(|plant| plant.set(false));
}

fn cell_of(plant: &'static str) -> &'static std::thread::LocalKey<Cell<bool>> {
    match plant {
        "unrevalidated" => &UNREVALIDATED,
        "published-only" => &PUBLISHED_ONLY,
        "unbound" => &UNBOUND,
        "any-hold" => &ANY_HOLD,
        "fresh-latch" => &FRESH_LATCH,
        "unordered" => &UNORDERED,
        "kept-order" => &KEPT_ORDER,
        "early-credit" => &EARLY_CREDIT,
        "held-credit" => &HELD_CREDIT,
        "unbounded" => &UNBOUNDED,
        "unmarked" => &UNMARKED,
        "first-keys" => &FIRST_KEYS,
        "refused-alone" => &REFUSED_ALONE,
        "short-gap" => &SHORT_GAP,
        "bound-from-gap" => &BOUND_FROM_GAP,
        "unstarted" => &UNSTARTED,
        "rearmed" => &REARMED,
        "spent-kept" => &SPENT_KEPT,
        "unheld" => &UNHELD,
        "run-ends-with-its-hold" => &RUN_ENDS_WITH_ITS_HOLD,
        _ => panic!("no plant {plant}"),
    }
}

/// Runs `body` with `plant` armed on this thread, and disarms the plant when `body` returns or unwinds.
pub(crate) fn planted<R>(plant: &'static str, body: impl FnOnce() -> R) -> R {
    struct Armed(&'static str);
    impl Drop for Armed {
        fn drop(&mut self) {
            disarm(self.0);
        }
    }
    arm(plant);
    let _armed = Armed(plant);
    body()
}

/// The record of `shard` with active volume `vol-<shard>`, the volume of [`status`]'s process for that shard.
pub(crate) fn record(shard: u32, owner: u64, standby: Option<u64>) -> ShardRecord {
    ShardRecord {
        shard: Shard::new(shard).unwrap(),
        active: volume(shard),
        owner: host(owner),
        attempts: 2,
        standby: standby.map(host),
        ..base_record()
    }
}

pub(crate) fn placement() -> Vec<(Host, Partition)> {
    [
        (OWN, 9),
        (11, 1),
        (12, 1),
        (13, 1),
        (14, 4),
        (21, 2),
        (22, 3),
        (31, 5),
    ]
    .into_iter()
    .map(|(h, p)| (host(h), Partition(p)))
    .collect()
}

/// The host key of `h`, from which `detect::tests::key` derives its heartbeat key.
pub(crate) fn host_key(h: Host) -> [u8; 32] {
    [h.get() as u8; 32]
}

pub(crate) fn probe_key(h: Host) -> ProbeKey {
    ProbeKey::derive(&host_key(h))
}

pub(crate) fn keys(own: Host) -> Keys {
    Keys::of(&host_key(own))
}

pub(crate) fn directory_keyed(
    version: u64,
    listed: (&[(Host, Partition)], &[Host]),
    beat_key: impl Fn(Host) -> [u8; 32],
    probe_key: impl Fn(Host) -> [u8; 32],
) -> Directory<HostProjection> {
    directory_stated(version, listed, &[], beat_key, probe_key)
}

/// `retired` selects which hosts from `placement` and `elsewhere` receive `DirectoryState::Retired`.
pub(crate) fn directory_stated(
    version: u64,
    (placement, elsewhere): (&[(Host, Partition)], &[Host]),
    retired: &[u64],
    beat_key: impl Fn(Host) -> [u8; 32],
    probe_key: impl Fn(Host) -> [u8; 32],
) -> Directory<HostProjection> {
    let entry = |host: Host, zone: u16, partition: Partition| HostEntry {
        host,
        instance: instance_of_host(host),
        placement: Placement {
            zone: Zone(zone),
            partition,
            color: Color(0),
        },
        state: match retired.contains(&host.get()) {
            true => DirectoryState::Retired,
            false => DirectoryState::Active,
        },
    };
    let placed = placement
        .iter()
        .map(|&(host, partition)| entry(host, 1, partition));
    let others = elsewhere.iter().map(|&host| entry(host, 2, Partition(0)));
    let listing = Listing {
        version,
        zone: Zone(1),
        zone_hold: false,
        host_roles_max: 1,
        hosts: placed.chain(others).collect(),
        shards: Vec::new(),
        disks: Vec::new(),
    };
    let derived = |entry: &HostEntry| {
        let beat = beat::BeatKey::derive(&beat_key(entry.host));
        let probe = ProbeKey::derive(&probe_key(entry.host));
        [
            (entry.host, DerivedKey::Heartbeat(beat)),
            (entry.host, DerivedKey::Probe(probe)),
        ]
    };
    let keys = listing.hosts.iter().flat_map(derived).collect();
    Directory::new(listing, keys).unwrap()
}

pub(crate) fn directory(
    version: u64,
    placement: &[(Host, Partition)],
) -> Directory<HostProjection> {
    directory_keyed(version, (placement, &[]), host_key, host_key)
}

pub(crate) const BUILD: BuildIdentity = BuildIdentity {
    era: crate::failover::records::ERA,
    digest: Some([0xB1; 32]),
};

/// A report writer of `own` sealing at most once per `period_us`, with the fixture build.
pub(crate) fn reporting(own: Host, period_us: u64) -> (Writer, BuildIdentity, Option<InstanceId>) {
    let period = NonZeroU64::new(period_us).unwrap();
    let writer = Writer::new(own, &host_key(own), period).unwrap();
    (writer, BUILD, InstanceId::new(STATED))
}

const STATED: &str = "i-0123456789abcdef0";

pub(crate) const REPORT_US: u64 = 3 * H;

pub(crate) fn agent() -> Agent {
    agent_reporting_each(REPORT_US)
}

pub(crate) fn agent_reporting_each(period_us: u64) -> Agent {
    Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (host(OWN), BOOT, 500),
        bounds(),
        keys(host(OWN)),
        reporting(host(OWN), period_us),
    )
    .unwrap()
}

/// `prober`'s reply of `reading` to `request`, sealed for `to` under the prober's probe key.
pub(crate) fn answer(request: ProbeRequest, prober: u64, to: Host, reading: Reading) -> Vec<u8> {
    let reply = Message::Reply { request, reading };
    probe::encode(
        &reply,
        boot_of(to),
        host(prober),
        to,
        &probe_key(host(prober)),
    )
    .to_vec()
}

pub(crate) fn slices(messages: &[Vec<u8>]) -> Vec<&[u8]> {
    messages.iter().map(Vec::as_slice).collect()
}

fn volume(n: u32) -> VolumeId {
    VolumeId::new(&format!("vol-{n:02x}")).unwrap()
}

pub(crate) fn status(shard: u32, phase: Phase) -> Status {
    Status {
        tenure: (phase == Phase::Serving).then(|| {
            (
                ShardGeneration::new(3).unwrap(),
                ActivatedEpoch::new(4).unwrap(),
            )
        }),
        report_age_us: Some(7),
        read_age_us: Some(5),
        io: 100 * u64::from(shard),
        completions: 10 * u64::from(shard),
        pending: u64::from(shard),
        ..Status::idle(Shard::new(shard).unwrap(), volume(shard), run(shard), phase)
    }
}

pub(super) fn synced(records: &[ShardRecord], statuses: &[Status]) -> Agent {
    let mut agent = agent();
    let placement = placement();
    let out = agent.turn(
        0,
        Inputs {
            statuses,
            sync: Some(Synced {
                records,
                directory: &directory(1, &placement),
            }),
            clock: clock(0),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    agent
}

pub(crate) fn healthy_behind(status: &Status) -> bool {
    let named = ShardRecord {
        shard: status.shard,
        active: status.volume,
        ..record(1, OWN, Some(11))
    };
    let first = Status::idle(status.shard, status.volume, status.run(), Phase::Starting);
    let mut agent = synced(&[named], &[first]);
    assert!(agent.healthy(0), "premise: the first start");
    let inputs = Inputs {
        statuses: &[*status],
        clock: clock(REPORT_US),
        ..Inputs::NONE
    };
    agent.turn(REPORT_US, inputs);
    agent.healthy(REPORT_US)
}

pub(super) fn at(agent: &mut Agent, now: u64, probes: &[Vec<u8>]) -> Outputs {
    let mut out = asking_at(agent, now, probes);
    out.probes.retain(|(_, bytes)| bytes[2] != ASK);
    out
}

pub(super) const ASK: u8 = 3;

pub(super) fn asking_at(agent: &mut Agent, now: u64, probes: &[Vec<u8>]) -> Outputs {
    agent.turn(
        now,
        Inputs {
            probes: &slices(probes),
            clock: clock(now),
            ..Inputs::NONE
        },
    )
}

pub(super) fn beat_to(out: &Outputs, peer: u64) -> (Header, Vec<beat::Entry>) {
    let (_, bytes) = (out.heartbeats.iter())
        .find(|(to, _)| *to == host(peer))
        .unwrap_or_else(|| panic!("no heartbeat to {peer}: {:?}", out.heartbeats));
    let (header, entries) = beat::decode(bytes, host(peer), key).unwrap();
    (header, entries.collect())
}

pub(super) fn nominations(out: &Outputs) -> Vec<(VolumeId, Target, u64)> {
    (out.messages.iter())
        .filter_map(|(to, message)| match message {
            Inbound::Nominate(witness) => Some((*to, witness.target, witness.until_us)),
            _ => None,
        })
        .collect()
}

/// The DEAD replies of probers 21 and 22 to every open probe round of `agent` whose request `keep` selects.
pub(super) fn votes_on(agent: &Agent, keep: impl Fn(&ProbeRequest) -> bool) -> Vec<Vec<u8>> {
    let requests: Vec<_> = agent.watch().probes().filter(keep).collect();
    (requests.into_iter())
        .flat_map(|r| [21, 22].map(|prober| answer(r, prober, host(OWN), SILENT)))
        .collect()
}

pub(super) fn dead_votes(agent: &Agent) -> Vec<Vec<u8>> {
    votes_on(agent, |_| true)
}

pub(super) fn nominated(records: &[ShardRecord], statuses: &[Status]) -> (Agent, Outputs) {
    let mut agent = synced(records, statuses);
    for t in [10, 20, 30] {
        at(&mut agent, t, &[]);
    }
    let votes = dead_votes(&agent);
    at(&mut agent, 30, &votes);
    let votes = dead_votes(&agent);
    let out = at(&mut agent, 40, &votes);
    (agent, out)
}

#[test]
fn a_heartbeat_carries_one_entry_per_tenure_with_summed_counters_to_each_tracked_peer() {
    let records = [
        record(1, OWN, Some(11)),
        record(2, OWN, Some(12)),
        record(3, OWN, Some(11)),
        record(4, OWN, Some(14)),
        record(5, 13, Some(OWN)),
    ];
    let statuses: Vec<_> = (1..=4).map(|s| status(s, Phase::Serving)).collect();
    let mut agent = synced(&records, &statuses);
    let out = agent.turn(
        0,
        Inputs {
            clock: clock(0),
            ..Inputs::NONE
        },
    );
    assert!(
        out.heartbeats.is_empty(),
        "the sync turn sent the window's heartbeats"
    );
    let out = at(&mut agent, H, &[]);
    let mut to: Vec<_> = out.heartbeats.iter().map(|(peer, _)| peer.get()).collect();
    to.sort_unstable();
    assert_eq!(
        to,
        [11, 12, 13, 14, 21, 22, 31],
        "one heartbeat per tracked peer and per placed host a probe may ask"
    );
    for peer in [11, 12, 13, 14] {
        let (header, entries) = beat_to(&out, peer);
        assert_eq!(entries.len(), 4);
        assert_eq!(
            (header.io, header.completions, header.pending),
            (1_000, 100, 10)
        );
        assert!(header.healthy);
        assert_eq!((header.host, header.sequence), (host(OWN), 2));
        let shards: Vec<_> = entries.iter().map(|e| e.shard.get()).collect();
        assert_eq!(shards, [1, 2, 3, 4]);
        assert!(
            (entries.iter()).all(|e| e.read_age_us == Some(5 + H) && e.report_age_us == 7 + H),
            "the status's ages, received at 0, grow by its time in the agent's table: {entries:?}"
        );
    }
    let later = at(&mut agent, H + 5, &[]);
    assert!(later.heartbeats.is_empty(), "one heartbeat per window");
    let fresh = at(&mut agent, STALE_US, &[]);
    assert_eq!(
        beat_to(&fresh, 11).1.len(),
        4,
        "a status at the bound is fresh"
    );
    let stale = at(&mut agent, STALE_US + H, &[]);
    assert!(
        beat_to(&stale, 11).1.is_empty(),
        "a stale status adds no entry"
    );
}

#[test]
fn a_heartbeat_entry_reads_retired_only_for_a_volume_record_past_active() {
    let records = [record(1, OWN, Some(11)), record(2, 11, None)];
    let serving = status(1, Phase::Serving);
    let reported = |state| Status {
        entry: Some(VolumeEntry {
            volume: serving.volume,
            shard: serving.shard,
            tenure: serving.tenure,
            volume_state: state,
            ..bare("vol-01", RecordedRole::Owner)
        }),
        ..serving
    };
    let elsewhere = |state| Status {
        entry: reported(state).entry.map(|entry| VolumeEntry {
            volume: records[1].active,
            shard: records[1].shard,
            ..entry
        }),
        ..serving
    };
    let (_, left) = leaving(1, crate::failover::report::ExitStatus::Exited);
    let supplying = |state| Status {
        entry: reported(state).entry.map(|entry| VolumeEntry {
            ended_exit: Some(left),
            ..entry
        }),
        ..serving
    };
    for (sent, wire) in [
        (serving, VolumeState::Active),
        (reported(None), VolumeState::Active),
        (reported(Some(Recorded::Provisioning)), VolumeState::Active),
        (reported(Some(Recorded::Fresh)), VolumeState::Active),
        (reported(Some(Recorded::Active)), VolumeState::Active),
        (reported(Some(Recorded::Retired)), VolumeState::Retired),
        (reported(Some(Recorded::Deleted)), VolumeState::Retired),
        (supplying(Some(Recorded::Active)), VolumeState::Active),
        (supplying(Some(Recorded::Retired)), VolumeState::Retired),
        (elsewhere(Some(Recorded::Retired)), VolumeState::Active),
        (elsewhere(Some(Recorded::Deleted)), VolumeState::Active),
    ] {
        let mut agent = synced(&records, &[sent]);
        let (_, entries) = beat_to(&at(&mut agent, H, &[]), 11);
        let volumes: Vec<_> = entries.iter().map(|e| e.volume).collect();
        let state = sent
            .entry
            .map(|entry| (entry.shard.get(), entry.volume_state));
        assert_eq!(volumes, [wire], "shard and volume record state {state:?}");
    }
}

/// The heartbeat uses the turn before receipt as the sample time to bound read and report ages from above. The
/// staleness bound starts at receipt.
#[test]
fn a_heartbeat_dates_a_status_from_the_turn_before_the_one_that_received_it() {
    let records = [record(1, OWN, Some(11))];
    let mut agent = synced(&records, &[]);
    at(&mut agent, H, &[]);
    let received_at = 2 * H - 3;
    let out = agent.turn(
        received_at,
        Inputs {
            statuses: &[status(1, Phase::Serving)],
            clock: clock(received_at),
            ..Inputs::NONE
        },
    );
    assert!(out.heartbeats.is_empty(), "the window's heartbeat is sent");
    let (_, entries) = beat_to(&at(&mut agent, 2 * H, &[]), 11);
    let ages: Vec<_> = (entries.iter())
        .map(|e| (e.read_age_us, e.report_age_us))
        .collect();
    assert_eq!(
        ages,
        [(Some(5 + H), 7 + H)],
        "the status's ages, sampled after the turn at {H}, grow by the time since that turn"
    );
    let fresh = at(&mut agent, received_at + STALE_US, &[]);
    assert_eq!(
        beat_to(&fresh, 11).1.len(),
        1,
        "a status is fresh for the bound after its receipt"
    );
    let stale = at(&mut agent, received_at + STALE_US + H, &[]);
    assert!(beat_to(&stale, 11).1.is_empty());
}

#[test]
fn an_unhealthy_heartbeat_lists_a_tenure_until_its_last_report_is_one_restart_grace_old() {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let listed = |first: Phase, later: Option<Phase>, now: u64| {
        let served = status(2, Phase::Serving);
        let mut agent = synced(&records, &[status(1, first), served]);
        if let Some(phase) = later {
            let next = Status::idle(served.shard, served.volume, run(12), phase);
            let out = agent.turn(
                H,
                Inputs {
                    statuses: &[next],
                    clock: clock(H),
                    ..Inputs::NONE
                },
            );
            assert!(out.refused.is_empty(), "{:?}", out.refused);
        }
        let (header, entries) = beat_to(&at(&mut agent, now, &[]), 11);
        assert_eq!(header.healthy, first == Phase::Serving);
        let of = |e: &beat::Entry| (e.shard.get(), e.epoch.get(), e.report_age_us);
        entries.iter().map(of).collect::<Vec<_>>()
    };
    let grace = RESTART_GRACE_US;
    assert_eq!(
        listed(Phase::Held, None, grace - 7),
        [(2, 4, grace)],
        "a status far past the staleness bound whose Report, 7 old at time 0, is one grace old"
    );
    assert_eq!(listed(Phase::Held, None, grace - 6), []);
    assert_eq!(
        listed(Phase::Held, Some(Phase::Starting), 2 * H),
        [(2, 4, 7 + 2 * H)],
        "the next incarnation names no tenure, and the entry keeps the served one at its Report's age"
    );
    assert_eq!(listed(Phase::Held, Some(Phase::Held), 2 * H), []);
    assert_eq!(listed(Phase::Held, Some(Phase::Parked), 2 * H), []);
    assert_eq!(
        listed(Phase::Serving, Some(Phase::Starting), 2 * H),
        [(1, 4, 7 + 2 * H)],
        "a healthy heartbeat lists the fresh statuses' own tenures"
    );
}

#[test]
fn a_process_that_holds_or_parks_ends_its_volume_s_last_report_for_the_statuses_behind_it() {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let served = status(2, Phase::Serving);
    let next = |n: u32, phase: Phase, ended: Option<Ended>| Status {
        ended,
        ..Status::idle(served.shard, served.volume, run(n), phase)
    };
    let listed = |later: &[Status]| {
        let mut agent = synced(&records, &[status(1, Phase::Held), served]);
        let mut now = 0;
        for status in later {
            now += H;
            let out = agent.turn(
                now - 1,
                Inputs {
                    statuses: &[*status],
                    clock: clock(now - 1),
                    ..Inputs::NONE
                },
            );
            assert!(out.refused.is_empty(), "{:?}", out.refused);
            at(&mut agent, now, &[]);
        }
        let (header, entries) = beat_to(&at(&mut agent, now + H, &[]), 11);
        assert!(!header.healthy);
        let of = |e: &beat::Entry| (e.shard.get(), e.epoch.get());
        entries.iter().map(of).collect::<Vec<_>>()
    };
    let starting = next(12, Phase::Starting, None);
    assert_eq!(
        listed(&[starting]),
        [(2, 4)],
        "premise: a start behind the served tenure keeps it listed"
    );
    let held = held_final(&records[1], run(12));
    assert_eq!(
        listed(&[starting, held]),
        [],
        "a restart that holds behind its own starting status changes no row and ends the Report"
    );
    let back = [
        next(12, Phase::Held, None),
        next(13, Phase::Starting, Some(Ended::Held)),
        next(14, Phase::Starting, Some(Ended::Rerun)),
    ];
    assert_eq!(
        listed(&back),
        [],
        "a start behind a rerun, two starts behind a hold, names no tenure"
    );
    let parked = [
        next(12, Phase::Parked, None),
        next(13, Phase::Starting, Some(Ended::Rerun)),
    ];
    assert_eq!(listed(&parked), [], "a start behind a park names no tenure");
    let other = Status::idle(
        Shard::new(3).unwrap(),
        served.volume,
        run(12),
        Phase::Starting,
    );
    assert_eq!(
        listed(&[other]),
        [],
        "a status of another shard on the volume takes no Report of the first"
    );
}

fn health(records: &[ShardRecord], statuses: &[Status], silent_for: u64) -> bool {
    let mut agent = synced(records, statuses);
    let out = at(&mut agent, silent_for.max(H), &[]);
    beat_to(&out, 11).0.healthy
}

#[test]
fn the_host_is_unhealthy_only_for_a_held_or_silent_process_whose_shard_has_a_standby_elsewhere() {
    let grace = RESTART_GRACE_US;
    let named = [record(1, OWN, Some(11))];
    let tracked = record(2, 12, Some(11));
    let unnamed = [record(1, OWN, None), tracked];
    let held = [status(1, Phase::Held)];
    let serving = [status(1, Phase::Serving)];
    assert!(!health(&named, &held, H), "held with a standby elsewhere");
    assert!(
        !health(&named, &serving, grace + H),
        "silent past the restart grace"
    );
    assert!(health(&named, &serving, grace), "silent inside the grace");
    assert!(health(&named, &serving, H));
    assert!(health(&unnamed, &held, H), "no standby: held");
    assert!(health(&unnamed, &serving, grace + H), "no standby: silent");
    let own_standby = [record(1, OWN, Some(OWN)), tracked];
    assert!(health(&own_standby, &held, H), "the standby is this host");
    let stopped = Status {
        ended: Some(Ended::Stopped),
        ..status(1, Phase::Closing)
    };
    assert!(
        !health(&named, &[stopped], grace + H),
        "a process that stopped behind a Closing status"
    );
    let restarted = Status {
        ended: Some(Ended::Stopped),
        ..status(1, Phase::Starting)
    };
    assert!(
        !health(&named, &[restarted], grace + H),
        "a later incarnation silent past the grace"
    );
    let rerun = Status {
        ended: Some(Ended::Held),
        ..status(1, Phase::Starting)
    };
    assert!(!health(&named, &[rerun], H), "the last incarnation held");
    let served = Status {
        ended: Some(Ended::Held),
        ..status(1, Phase::Serving)
    };
    assert!(health(&named, &[served], H), "the rerun serves");
    let misbound = Status {
        tenure: None,
        ..served
    };
    assert!(
        health(&named, &[misbound], H),
        "a Serving status that names no tenure ends the hold too"
    );
    for phase in [
        Phase::Starting,
        Phase::Recovering,
        Phase::Standby,
        Phase::Serving,
        Phase::Withdrawn,
        Phase::Closing,
        Phase::Parked,
    ] {
        assert!(
            !health(&named, &[status(1, phase)], grace + H),
            "{phase:?} silent"
        );
        assert!(
            health(&named, &[status(1, phase)], grace),
            "{phase:?} in the grace"
        );
    }
}

#[test]
fn an_armed_agent_mutant_fires_only_on_a_decision_it_changes() {
    let named = [record(1, OWN, Some(11))];
    let unnamed = [record(1, OWN, None), record(2, 12, Some(11))];
    let held = [status(1, Phase::Held)];
    let serving = [status(1, Phase::Serving)];
    let read = |plant, records: &[ShardRecord], statuses: &[Status]| {
        planted(plant, || (health(records, statuses, H), fired()))
    };
    let (healthy, unhealthy) = (true, false);
    assert_eq!(
        read("any-hold", &unnamed, &serving),
        (healthy, false),
        "a serving process"
    );
    assert_eq!(
        read("any-hold", &named, &held),
        (unhealthy, false),
        "the health rule's own reading"
    );
    assert_eq!(
        read("any-hold", &unnamed, &held),
        (unhealthy, true),
        "a held process the mutant turns unhealthy"
    );
    let mixed = [
        record(1, OWN, None),
        record(2, 12, Some(11)),
        record(3, OWN, Some(11)),
    ];
    let both = [status(1, Phase::Held), status(3, Phase::Held)];
    assert_eq!(
        read("any-hold", &mixed, &both),
        (unhealthy, false),
        "an unnamed hold ahead of a named one, which the health rule already reads unhealthy"
    );
    assert_eq!(
        read("published-only", &named, &serving),
        (healthy, false),
        "a turn with an empty kept set"
    );
}

/// [`planted`] arms its plant for its body, where [`armed`] reads it, and disarms it when the body unwinds: a caller
/// that catches the body's panic reads no plant armed on the thread.
#[test]
fn a_planted_body_that_unwinds_leaves_no_plant_armed_on_the_thread() {
    for plant in [
        "unrevalidated",
        "published-only",
        "unbound",
        "any-hold",
        "fresh-latch",
        "unordered",
        "kept-order",
        "early-credit",
        "held-credit",
        "unbounded",
    ] {
        let seen = Cell::new(false);
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            planted(plant, || {
                seen.set(armed());
                panic!("a body that unwinds")
            })
        }));
        assert!(seen.get(), "{plant} is armed for the body");
        assert!(
            unwound.is_err(),
            "{plant}: the body's panic reaches the caller"
        );
        assert!(!armed(), "{plant} is disarmed once its body unwound");
    }
}

/// The `published-only` mutant fires where its clear changes the kept nominations. A kept nomination that no
/// standby process took, and that the detector publishes again under a new observation generation, is kept unsent
/// with the mutant as without it: the mutant's clear meets the first generation's entry and does not fire. It fires
/// on a sent nomination the last tick published again, which its clear returns to unsent, and once the last tick
/// published nothing and its clear drops the kept nomination.
#[test]
fn the_published_only_mutant_fires_only_when_its_clear_changes_the_kept_nominations() {
    let records = [record(1, 11, Some(OWN))];
    // No process of this host shows `Standby`, so the kept nomination stays unsent.
    let (mut agent, first) = nominated(&records, &[]);
    assert!(nominations(&first).is_empty());
    let moved: Vec<_> = (placement().into_iter())
        .map(|(h, p)| (h, if h == host(11) { Partition(4) } else { p }))
        .collect();
    let sync = Some(Synced {
        records: &records,
        directory: &directory(2, &moved),
    });
    let out = agent.turn(
        50,
        Inputs {
            sync,
            clock: clock(50),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    let first = agent.kept.clone();
    let mut t = 60;
    while agent.watch().census().nominations < 2 {
        assert!(t <= 200, "the detector publishes the target again");
        let votes = dead_votes(&agent);
        at(&mut agent, t, &votes);
        t += 10;
    }
    let kept = |agent: &Agent| -> Vec<_> {
        (agent.kept.iter())
            .map(|kept| (kept.nominated, kept.sent_at))
            .collect()
    };
    let republished = kept(&agent);
    assert_eq!(republished, [(agent.watch().published()[0], None)]);
    // The loop's turns kept the second publication with no plant armed. The armed clear meets the entry the sync turn
    // left: the same shard and target, unsent, under the generation before the placement moved.
    assert_eq!(first.len(), 1, "the sync turn kept the first publication");
    let (earlier, later) = (first[0].nominated, republished[0].0);
    assert_eq!(
        (first[0].sent_at, earlier.shard, earlier.nomination),
        (None, later.shard, later.nomination)
    );
    assert!(earlier.generation < later.generation, "{earlier:?}");
    agent.kept = first;
    let changed = planted("published-only", || {
        agent.keep();
        fired()
    });
    assert_eq!(
        (changed, kept(&agent)),
        (false, republished.clone()),
        "the clear and the last tick's publication rebuild the same unsent nomination"
    );
    agent.kept[0].sent_at = Some(t);
    let changed = planted("published-only", || {
        agent.keep();
        fired()
    });
    assert_eq!(
        (changed, kept(&agent)),
        (true, republished),
        "the clear returns a sent nomination the last tick published again to unsent"
    );
    at(&mut agent, t, &[]);
    assert!(agent.watch().published().is_empty());
    assert_eq!(agent.kept.len(), 1);
    let changed = planted("published-only", || {
        agent.keep();
        fired()
    });
    assert_eq!(
        (changed, agent.kept.len()),
        (true, 0),
        "the clear drops a nomination the last tick did not publish"
    );
}

#[test]
fn a_held_process_counts_only_while_its_shard_names_this_host_owner() {
    let held = [status(1, Phase::Held)];
    let mut agent = synced(&[record(1, OWN, Some(11))], &held);
    assert!(!beat_to(&at(&mut agent, H, &[]), 11).0.healthy);
    let placement = placement();
    let moved = [record(1, 11, Some(14))];
    let out = agent.turn(
        2 * H,
        Inputs {
            sync: Some(Synced {
                records: &moved,
                directory: &directory(1, &placement),
            }),
            clock: clock(2 * H),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert!(beat_to(&out, 11).0.healthy, "the shard moved to 11");
    let standby = [record(1, 14, Some(11)), record(2, OWN, Some(11))];
    let mut agent = synced(&standby, &[status(1, Phase::Held)]);
    assert!(
        beat_to(&at(&mut agent, H, &[]), 11).0.healthy,
        "a shard this host does not own"
    );
}

/// For a role this host owns with a standby on another host, the first sync naming the role starts
/// [`RESTART_GRACE_US`]. The host becomes unhealthy when that grace has passed and the table holds no status of
/// the role's volume. Repeated syncs naming the role keep the start, and a status of the role's volume ends the
/// check. After a sync that does not name the role, the next sync naming it starts a new grace when the table
/// holds no such status.
#[test]
fn an_owned_role_with_no_status_past_the_restart_grace_makes_the_host_unhealthy() {
    let grace = RESTART_GRACE_US;
    let named = [record(1, OWN, Some(11))];
    let tracked = record(2, 12, Some(11));
    assert!(health(&named, &[], grace), "no status inside the grace");
    assert!(!health(&named, &[], grace + H), "no status past the grace");
    for (records, why) in [
        ([record(1, OWN, None), tracked], "no standby"),
        ([record(1, OWN, Some(OWN)), tracked], "this host stands by"),
        (
            [record(1, 11, Some(OWN)), tracked],
            "this host is the standby",
        ),
    ] {
        assert!(health(&records, &[], grace + H), "{why}");
    }
    let other = [Status {
        volume: volume(0xee),
        ..status(1, Phase::Serving)
    }];
    assert!(
        !health(&named, &other, grace + H),
        "a status of another volume of the shard is no status of the role"
    );

    let placement = placement();
    let sync = |agent: &mut Agent, now: u64, records: &[ShardRecord]| {
        let out = agent.turn(
            now,
            Inputs {
                sync: Some(Synced {
                    records,
                    directory: &directory(1, &placement),
                }),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        beat_to(&out, 11).0.healthy
    };
    let mut agent = synced(&named, &[]);
    assert!(sync(&mut agent, grace, &named), "inside the grace");
    assert!(
        !beat_to(&at(&mut agent, grace + H, &[]), 11).0.healthy,
        "a sync that names the role again keeps its start"
    );
    let starting = [status(1, Phase::Starting)];
    let out = agent.turn(
        grace + 2 * H,
        Inputs {
            statuses: &starting,
            clock: clock(grace + 2 * H),
            ..Inputs::NONE
        },
    );
    assert!(
        beat_to(&out, 11).0.healthy,
        "a status of the role's process ends the rule"
    );

    let mut agent = synced(&named, &[]);
    assert!(sync(&mut agent, H, &[record(1, 11, Some(14))]));
    assert!(sync(&mut agent, grace, &named));
    assert!(
        beat_to(&at(&mut agent, grace + H, &[]), 11).0.healthy,
        "the role's grace starts over at the sync that names it again"
    );
    assert!(
        !beat_to(&at(&mut agent, 2 * grace + H, &[]), 11).0.healthy,
        "and ends one grace after that sync"
    );
}

#[test]
fn the_heartbeat_progress_counters_never_fall_when_a_tenure_resets_its_counts() {
    let records = [record(1, OWN, Some(11))];
    let mut agent = synced(&records, &[status(1, Phase::Serving)]);
    let first = beat_to(&at(&mut agent, H, &[]), 11).0;
    assert_eq!((first.io, first.completions), (100, 10));
    let rolled = Status {
        tenure: Some((
            ShardGeneration::new(3).unwrap(),
            ActivatedEpoch::new(6).unwrap(),
        )),
        io: 5,
        completions: 1,
        ..status(1, Phase::Serving)
    };
    let out = agent.turn(
        2 * H,
        Inputs {
            statuses: &[rolled],
            clock: clock(2 * H),
            ..Inputs::NONE
        },
    );
    let second = beat_to(&out, 11).0;
    assert_eq!(
        (second.io, second.completions),
        (105, 11),
        "the new tenure adds on"
    );
    let later = Status { io: 9, ..rolled };
    let out = agent.turn(
        3 * H,
        Inputs {
            statuses: &[later],
            clock: clock(3 * H),
            ..Inputs::NONE
        },
    );
    assert_eq!(
        beat_to(&out, 11).0.io,
        109,
        "the same tenure adds its increase"
    );
    let lower = Status { io: 7, ..rolled };
    let again = Status { io: 10, ..rolled };
    for (t, sample, total) in [(4 * H, lower, 109), (5 * H, again, 110)] {
        let out = agent.turn(
            t,
            Inputs {
                statuses: &[sample],
                clock: clock(t),
                ..Inputs::NONE
            },
        );
        assert_eq!(
            beat_to(&out, 11).0.io,
            total,
            "a lower sample of one tenure adds nothing and keeps the high water as the baseline"
        );
    }
    let stale = at(&mut agent, 5 * H + STALE_US + 1, &[]);
    assert_eq!(
        beat_to(&stale, 11).0.io,
        110,
        "a stale status keeps the total"
    );
}

#[test]
fn the_report_sums_each_process_s_frames_of_another_version_and_the_heartbeat_counts_none() {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let placement = placement();
    let counted = |shard, frames| Status {
        other_version_frames: frames,
        ..status(shard, Phase::Serving)
    };
    let rolled = |frames| Status {
        tenure: Some((
            ShardGeneration::new(3).unwrap(),
            ActivatedEpoch::new(6).unwrap(),
        )),
        io: 5,
        completions: 1,
        ..counted(1, frames)
    };
    let turns = |frames: [[u64; 2]; 3]| {
        let mut agent = agent();
        let statuses = [
            [counted(1, frames[0][0]), counted(2, frames[0][1])],
            [counted(1, frames[1][0]), counted(2, frames[1][1])],
            [rolled(frames[2][0]), counted(2, frames[2][1])],
        ];
        let mut sealed = Vec::new();
        let mut beats = Vec::new();
        for (at, statuses) in statuses.iter().enumerate() {
            let now = at as u64 * REPORT_US;
            let out = agent.turn(
                now,
                Inputs {
                    statuses,
                    sync: (at == 0).then_some(Synced {
                        records: &records,
                        directory: &directory(1, &placement),
                    }),
                    clock: clock(now),
                    ..Inputs::NONE
                },
            );
            let report = out.report.as_ref().expect("a report each period");
            let report = Reader::default().accept(report, reader_key).unwrap();
            let beat = beat_to(&out, 11).0;
            sealed.push(report.host.other_version_frames);
            beats.push((beat.io, beat.completions, beat.pending));
        }
        (sealed, beats)
    };
    let (sealed, beats) = turns([[3, 4], [5, 4], [1, 4]]);
    assert_eq!(
        sealed,
        [Some(7), Some(9), Some(10)],
        "3 and 4, then a rise of 2, then a new tenure's 1"
    );
    let (quiet, quiet_beats) = turns([[0, 0]; 3]);
    assert_eq!(quiet, [Some(0); 3]);
    assert_eq!(beats, quiet_beats);
}

#[test]
fn the_report_sums_the_statuses_refused_for_their_link_version_beside_no_entry_of_their_process() {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let placement = placement();
    let mut agent = agent();
    let mut sealed = Vec::new();
    for (at, refused) in [3, 2, 0].into_iter().enumerate() {
        let now = at as u64 * REPORT_US;
        let out = agent.turn(
            now,
            Inputs {
                statuses: &[reporting_status(1)],
                other_version_statuses: refused,
                sync: (at == 0).then_some(Synced {
                    records: &records,
                    directory: &directory(1, &placement),
                }),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        let report = out.report.as_ref().expect("a report each period");
        let report = Reader::default().accept(report, reader_key).unwrap();
        let shards: Vec<u32> = (report.entries.iter().map(|e| e.shard.get())).collect();
        let host = report.host;
        sealed.push((
            host.other_version_statuses,
            host.other_version_frames,
            shards,
            host.producer_missing,
        ));
    }
    let one_of_two = Members::Known { used: 1, limit: 2 };
    assert_eq!(
        sealed,
        [
            (Some(3), Some(0), vec![1], one_of_two),
            (Some(5), Some(0), vec![1], one_of_two),
            (Some(5), Some(0), vec![1], one_of_two),
        ]
    );
}

#[test]
fn a_report_names_the_unstarted_owner_of_a_host_whose_shard_another_host_owns() {
    let placement = placement();
    let (ours, theirs) = ([record(1, OWN, Some(11))], [record(1, 11, None)]);
    let mut agent = agent();
    let first = [reporting_status(1)];
    let mut sealed = Vec::new();
    for (at, (records, counted)) in [
        (&ours, Some(0)),
        (&theirs, Some(0)),
        (&theirs, Some(1)),
        (&theirs, Some(1)),
        (&theirs, None),
    ]
    .into_iter()
    .enumerate()
    {
        let now = at as u64 * RESTART_GRACE_US;
        let out = agent.turn(
            now,
            Inputs {
                statuses: if at == 0 { &first } else { &[] },
                unstarted_owners: counted,
                sync: Some(Synced {
                    records,
                    directory: &directory(1, &placement),
                }),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        let report = out.report.as_ref().expect("a report each period");
        let HostReport { host, entries, .. } =
            Reader::default().accept(report, reader_key).unwrap();
        let missing = host.producer_missing;
        sealed.push((host.unstarted_owners, entries.len(), missing, host.health));
    }
    let healthy = Some(Health::Healthy);
    let of = |limit: u64| Members::Known { used: 0, limit };
    assert_eq!(
        sealed,
        [
            (Some(0), 1, of(1), healthy),
            (Some(0), 0, of(0), healthy),
            (Some(1), 0, of(0), healthy),
            (Some(1), 0, of(0), healthy),
            (None, 0, of(0), healthy),
        ]
    );
}

/// A sync that stops listing shard 2 keeps its fresh status: the next heartbeat still carries the process's entry,
/// and the same process's statuses after the sync add only their increase.
#[test]
fn a_sync_keeps_a_fresh_status_of_an_unlisted_role_and_its_progress_baseline() {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let statuses = [status(1, Phase::Serving), status(2, Phase::Serving)];
    let mut agent = synced(&records, &statuses);
    let first = beat_to(&at(&mut agent, H, &[]), 11).0;
    assert_eq!((first.io, first.completions), (300, 30));
    let placement = placement();
    let moved = [record(1, OWN, Some(11)), record(2, 12, Some(11))];
    let out = agent.turn(
        H + 1,
        Inputs {
            sync: Some(Synced {
                records: &moved,
                directory: &directory(1, &placement),
            }),
            clock: clock(H + 1),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(
        beat_to(&at(&mut agent, 2 * H, &[]), 11).1.len(),
        2,
        "the unlisted process's fresh status keeps its heartbeat entry"
    );
    let grown = Status {
        io: 250,
        completions: 25,
        ..statuses[1]
    };
    for (t, sent, totals) in [
        (3 * H, statuses, (300, 30)),
        (4 * H, [statuses[0], grown], (350, 35)),
    ] {
        let out = agent.turn(
            t,
            Inputs {
                statuses: &sent,
                clock: clock(t),
                ..Inputs::NONE
            },
        );
        let header = beat_to(&out, 11).0;
        assert_eq!(
            (header.io, header.completions),
            totals,
            "{t}: the unlisted process's statuses after the sync add only their increase"
        );
    }
}

#[test]
fn a_status_of_another_volume_of_a_shard_counts_for_neither_health_nor_nomination() {
    let old = volume(0xee);
    let held = Status {
        volume: old,
        ..status(1, Phase::Held)
    };
    let records = [record(1, OWN, Some(11))];
    let mut agent = synced(&records, &[held]);
    assert!(
        beat_to(&at(&mut agent, H, &[]), 11).0.healthy,
        "a held process of a volume the record does not name active leaves the host healthy"
    );
    let standing = Status {
        volume: old,
        ..status(1, Phase::Standby)
    };
    let (_, out) = nominated(&[record(1, 11, Some(OWN))], &[standing]);
    assert!(
        nominations(&out).is_empty(),
        "no nomination goes to a process of another volume"
    );
}

/// A sync that still lists a kept nomination's shard and target keeps it, a refused sync keeps it, and a sync
/// whose record of the shard names another target drops it.
#[test]
fn a_kept_nomination_stays_until_a_sync_stops_listing_its_target() {
    let records = [record(1, 11, Some(OWN))];
    let (mut agent, _) = nominated(&records, &[status(1, Phase::Standby)]);
    assert_eq!(agent.kept.len(), 1);
    let placement = placement();
    let retargeted = [ShardRecord {
        attempts: records[0].attempts + 1,
        ..record(1, 11, Some(OWN))
    }];
    for (t, records, placement, accepted, kept) in [
        (41, &records, &placement[..], true, 1),
        (42, &records, &[][..], false, 1),
        (43, &retargeted, &placement[..], true, 0),
    ] {
        let out = agent.turn(
            t,
            Inputs {
                sync: Some(Synced {
                    records,
                    directory: &directory(1, placement),
                }),
                clock: clock(t),
                ..Inputs::NONE
            },
        );
        assert_eq!(out.refused.is_empty(), accepted, "{t}: {:?}", out.refused);
        assert_eq!(agent.kept.len(), kept, "{t}");
    }
}

#[test]
fn a_kept_nomination_is_sent_once_per_window_while_it_revalidates() {
    let records = [record(1, 11, Some(OWN))];
    let statuses = [status(1, Phase::Standby)];
    let (mut agent, first) = nominated(&records, &statuses);
    let target = Target::of(&records[0]);
    assert_eq!(nominations(&first), [(statuses[0].volume, target, 40 + H)]);
    assert!(
        first.deadline.is_some_and(|at| at > 40 && at <= 40 + H),
        "the resend is due within a window: {:?}",
        first.deadline
    );
    assert_eq!(agent.watch().census().nominations, 1);
    let between = at(&mut agent, 45, &[]);
    assert!(nominations(&between).is_empty(), "one per window");
    for t in [50, 60] {
        let votes = dead_votes(&agent);
        let out = at(&mut agent, t, &votes);
        assert_eq!(
            nominations(&out),
            [(statuses[0].volume, target, t + H)],
            "{t}"
        );
        assert!(agent.watch().published().is_empty(), "{t}: published once");
    }
    assert_eq!(agent.watch().census().nominations, 1);
    let placement = placement();
    let unlisted = [record(2, 12, Some(OWN))];
    let votes = dead_votes(&agent);
    let out = agent.turn(
        70,
        Inputs {
            probes: &slices(&votes),
            sync: Some(Synced {
                records: &unlisted,
                directory: &directory(1, &placement),
            }),
            clock: clock(70),
            ..Inputs::NONE
        },
    );
    assert!(nominations(&out).is_empty(), "the sync stopped listing it");
}

#[test]
fn a_caller_that_turns_at_each_deadline_sends_the_nomination_at_the_end_of_its_wait() {
    let mut one_round = bounds();
    one_round.arbiter.rounds = 1;
    one_round.detect.jitter = 3;
    let records = [record(1, 11, Some(OWN)), record(2, 12, Some(OWN))];
    let statuses = [status(1, Phase::Standby)];
    let placement = placement();
    let listed = directory(1, &placement);
    let mut agent = probing_agent_bounded(OWN, &placement, &records[..1], &statuses, one_round);
    let unhealthy = |sequence: u64| {
        let header = Header {
            healthy: false,
            io: 0,
            completions: 0,
            pending: 0,
            ..header(11, 7, sequence)
        };
        sealed(&header, &[], OWN)
    };
    let second = |sequence: u64| sealed(&header(12, 7, sequence), &[], OWN);
    let beats = [
        (5, unhealthy(1)),
        (8, second(1)),
        (15, unhealthy(2)),
        (18, second(2)),
        (25, unhealthy(3)),
        (28, second(3)),
        (31, unhealthy(4)),
        (45, unhealthy(5)),
    ];
    let syncs = [(3, &records[..]), (34, &records[..1])];
    let replies = [33, 50];
    let inputs = (beats.iter().map(|(at, _)| *at))
        .chain(syncs.iter().map(|(at, _)| *at))
        .chain(replies);
    let mut due = at(&mut agent, 0, &[]).deadline;
    let mut sent = Vec::new();
    let mut now = 0;
    loop {
        let input = inputs.clone().filter(|&at| at > now).min();
        let next = [due, input].into_iter().flatten().min();
        let Some(next) = next.filter(|&next| next <= 60) else {
            break;
        };
        now = next;
        let received: Vec<_> = (beats.iter())
            .filter(|(at, _)| *at == now)
            .map(|(_, bytes)| bytes.clone())
            .collect();
        let votes: Vec<_> = (agent.watch().probes())
            .filter(|_| replies.contains(&now))
            .flat_map(|r| [21, 22].map(|prober| answer(r, prober, host(OWN), DECLARED)))
            .collect();
        let sync = syncs.iter().find(|(at, _)| *at == now);
        let out = agent.turn(
            now,
            Inputs {
                heartbeats: &slices(&received),
                probes: &slices(&votes),
                sync: sync.map(|&(_, records)| Synced {
                    records,
                    directory: &listed,
                }),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        assert!(out.refused.is_empty(), "{now}: {:?}", out.refused);
        sent.extend(nominations(&out).into_iter().map(|sent| (now, sent)));
        due = out.deadline;
    }
    let target = Target::of(&records[0]);
    assert_eq!(
        sent,
        [(53, (statuses[0].volume, target, 53 + H))],
        "published at 33 by the second owner's close, the votes of 40 count through 53"
    );
}

#[test]
fn a_new_observation_generation_ends_the_kept_nominations_messages() {
    let records = [record(1, 11, Some(OWN))];
    let statuses = [status(1, Phase::Standby)];
    let (mut agent, first) = nominated(&records, &statuses);
    assert_eq!(nominations(&first).len(), 1);
    let moved: Vec<_> = (placement().into_iter())
        .map(|(h, p)| (h, if h == host(11) { Partition(4) } else { p }))
        .collect();
    let out = agent.turn(
        50,
        Inputs {
            sync: Some(Synced {
                records: &records,
                directory: &directory(2, &moved),
            }),
            clock: clock(50),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert!(nominations(&out).is_empty(), "the owner's generation moved");
    assert!(out.deadline.is_some_and(|at| at > 50), "{:?}", out.deadline);
    for t in [60, 70] {
        let votes = dead_votes(&agent);
        let out = at(&mut agent, t, &votes);
        assert!(nominations(&out).is_empty());
        assert!(
            out.deadline.is_some_and(|at| at > t),
            "{t}: {:?}",
            out.deadline
        );
    }
}

/// After the owner's observation generation moves, the detector publishes the target again under the new
/// generation once a new quorum forms; the agent keeps one nomination per target, replaced by the new one, and its
/// witness reaches the standby again.
#[test]
fn a_nomination_of_a_new_observation_generation_replaces_the_kept_one() {
    let records = [record(1, 11, Some(OWN))];
    let statuses = [status(1, Phase::Standby)];
    let (mut agent, first) = nominated(&records, &statuses);
    assert_eq!(nominations(&first).len(), 1);
    let old = agent.kept[0].nominated;
    let moved: Vec<_> = (placement().into_iter())
        .map(|(h, p)| (h, if h == host(11) { Partition(4) } else { p }))
        .collect();
    let out = agent.turn(
        50,
        Inputs {
            statuses: &statuses,
            sync: Some(Synced {
                records: &records,
                directory: &directory(2, &moved),
            }),
            clock: clock(50),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    let mut sent = Vec::new();
    for t in (60..=200).step_by(10) {
        let votes = dead_votes(&agent);
        let out = agent.turn(
            t,
            Inputs {
                statuses: &statuses,
                probes: &slices(&votes),
                clock: clock(t),
                ..Inputs::NONE
            },
        );
        sent = nominations(&out);
        if !sent.is_empty() {
            break;
        }
    }
    let target = Target::of(&records[0]);
    assert_eq!(
        sent.iter()
            .map(|(to, at, _)| (*to, *at))
            .collect::<Vec<_>>(),
        [(statuses[0].volume, target)],
        "the new generation's nomination reaches the standby"
    );
    assert_eq!(agent.watch().census().nominations, 2, "published twice");
    assert_eq!(agent.kept.len(), 1, "one kept nomination per target");
    let new = agent.kept[0].nominated;
    assert_eq!((new.shard, new.nomination.target), (old.shard, target));
    assert_ne!(new.generation, old.generation, "the kept one is replaced");
}

#[test]
fn a_nomination_goes_only_to_the_process_whose_status_shows_standby_for_its_shard() {
    let records = [record(1, 11, Some(OWN))];
    let statuses = [status(1, Phase::Parked), status(2, Phase::Standby)];
    let (mut agent, first) = nominated(&records, &statuses);
    assert!(nominations(&first).is_empty());
    let standing = [status(1, Phase::Standby)];
    let votes = dead_votes(&agent);
    let out = agent.turn(
        50,
        Inputs {
            statuses: &standing,
            probes: &slices(&votes),
            clock: clock(50),
            ..Inputs::NONE
        },
    );
    assert_eq!(nominations(&out).len(), 1, "the standby status arrived");
}

/// Each window from 40 to 140: the detector's suspects, whether the turn returned the repair demand, and the
/// nominations it sent. Owner 11 falls silent first and is nominated, 12 falls silent at 30 and 13 at 60, so one
/// window holds two suspects before the third reaches the threshold of 3.
fn self_suspected() -> Vec<(usize, bool, usize)> {
    let records = [
        record(1, 11, Some(OWN)),
        record(2, 12, Some(OWN)),
        record(3, 13, Some(OWN)),
    ];
    let statuses = [status(1, Phase::Standby)];
    let mut agent = synced(&records, &statuses);
    let mut windows = Vec::new();
    for (sequence, t) in (10..=140).step_by(10).enumerate() {
        let senders: Vec<u64> = [(12, 30), (13, 60)]
            .into_iter()
            .filter(|(_, until)| t <= *until)
            .map(|(h, _)| h)
            .collect();
        let beats: Vec<_> = (senders.into_iter())
            .map(|h| sealed(&header(h, 1, sequence as u64 + 1), &[], OWN))
            .collect();
        let beats: Vec<&[u8]> = beats.iter().map(Vec::as_slice).collect();
        let votes = votes_on(&agent, |request| request.suspect == host(11));
        let out = agent.turn(
            t,
            Inputs {
                heartbeats: &beats,
                probes: &slices(&votes),
                clock: clock(t),
                ..Inputs::NONE
            },
        );
        if t >= 40 {
            let suspects = agent.watch().census().suspected;
            windows.push((suspects, out.repair.is_some(), nominations(&out).len()));
        }
    }
    windows
}

#[test]
fn an_observer_that_suspects_itself_sends_no_nomination_and_reports_the_repair_demand() {
    let windows = self_suspected();
    assert!(
        windows
            .iter()
            .any(|&(suspects, _, sent)| suspects == 2 && sent > 0),
        "two suspects stay below the threshold of 3 and the nomination is sent: {windows:?}"
    );
    assert!(
        windows.iter().any(|&(_, repair, _)| repair),
        "the agent reports the repair demand: {windows:?}"
    );
    assert!(
        (windows.iter()).all(|&(_, repair, sent)| !repair || sent == 0),
        "no nomination once the observer suspects itself: {windows:?}"
    );
}

#[test]
fn the_control_that_skips_revalidation_fails_the_self_suspicion_scenario() {
    let windows = planted("unrevalidated", self_suspected);
    assert!(
        (windows.iter()).any(|&(_, repair, sent)| repair && sent > 0),
        "the control nominates while the observer suspects itself: {windows:?}"
    );
}

#[test]
fn an_admitted_heartbeat_that_advances_the_peer_read_time_sends_one_peer_to_each_serving_status() {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let statuses = [
        status(1, Phase::Serving),
        status(2, Phase::Serving),
        status(3, Phase::Standby),
    ];
    let mut agent = synced(&records, &statuses);
    let entry = beat::Entry {
        shard: Shard::new(9).unwrap(),
        generation: ShardGeneration::new(3).unwrap(),
        epoch: ActivatedEpoch::new(2).unwrap(),
        volume: VolumeState::Active,
        report_age_us: 0,
        read_age_us: Some(0),
    };
    let acking = sealed(
        &Header {
            ack: 1,
            ack_boot: BOOT,
            ..header(11, 1, 1)
        },
        &[entry],
        OWN,
    );
    let out = agent.turn(
        5,
        Inputs {
            heartbeats: &[&acking],
            clock: clock(5),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    let peers: Vec<_> = (out.messages.iter())
        .filter(|(_, message)| matches!(message, Inbound::Peer { .. }))
        .copied()
        .collect();
    let read = Inbound::Peer { read_at: Some(0) };
    assert_eq!(
        peers,
        [(statuses[0].volume, read), (statuses[1].volume, read)],
        "the acknowledged heartbeat, sent at 0, dates the read"
    );
    let again = at(&mut agent, 6, &[]);
    assert!(
        again.messages.is_empty(),
        "an unchanged read time sends nothing"
    );
}

fn peers(out: &Outputs) -> Vec<(VolumeId, Inbound)> {
    (out.messages.iter())
        .filter(|(_, message)| matches!(message, Inbound::Peer { .. }))
        .copied()
        .collect()
}

#[test]
fn a_peer_read_time_that_advances_is_sent_again_to_each_serving_status() {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let statuses = [status(1, Phase::Serving), status(2, Phase::Serving)];
    let mut agent = synced(&records, &statuses);
    let entry = beat::Entry {
        shard: Shard::new(9).unwrap(),
        generation: ShardGeneration::new(3).unwrap(),
        epoch: ActivatedEpoch::new(2).unwrap(),
        volume: VolumeState::Active,
        report_age_us: 0,
        read_age_us: Some(0),
    };
    let admitted = |agent: &mut Agent, now: u64, sequence: u64| {
        let header = Header {
            ack: sequence,
            ack_boot: BOOT,
            ..header(11, 1, sequence)
        };
        let acking = sealed(&header, &[entry], OWN);
        let out = agent.turn(
            now,
            Inputs {
                heartbeats: &[&acking],
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        (agent.watch().peer_read_at(), peers(&out))
    };
    let sent = |read_at: u64| {
        let read = Inbound::Peer {
            read_at: Some(read_at),
        };
        vec![(statuses[0].volume, read), (statuses[1].volume, read)]
    };
    assert_eq!(admitted(&mut agent, 5, 1), (Some(0), sent(0)));
    let second = at(&mut agent, H, &[]);
    assert_eq!(peers(&second), [], "an unchanged read time sends nothing");
    assert_eq!(
        admitted(&mut agent, H + 5, 2),
        (Some(H), sent(H)),
        "the observer's second heartbeat, sent at H, dates the read"
    );
}

/// A process that restarts on the same volume, and a process that opens another tenure, are sent the unchanged peer
/// read time again on the turn their serving status arrives; an unchanged status is sent nothing. The restarted
/// process has its predecessor's process id and tenure, so its incarnation alone names it another process.
#[test]
fn a_process_restarted_on_the_same_volume_is_sent_the_peer_read_time_again() {
    let records = [record(1, OWN, Some(11))];
    let serving = status(1, Phase::Serving);
    let mut agent = synced(&records, &[serving]);
    let entry = beat::Entry {
        shard: Shard::new(9).unwrap(),
        generation: ShardGeneration::new(3).unwrap(),
        epoch: ActivatedEpoch::new(2).unwrap(),
        volume: VolumeState::Active,
        report_age_us: 0,
        read_age_us: Some(0),
    };
    let acking = sealed(
        &Header {
            ack: 1,
            ack_boot: BOOT,
            ..header(11, 1, 1)
        },
        &[entry],
        OWN,
    );
    let out = agent.turn(
        5,
        Inputs {
            heartbeats: &[&acking],
            clock: clock(5),
            ..Inputs::NONE
        },
    );
    let read = Inbound::Peer { read_at: Some(0) };
    assert_eq!(peers(&out), [(serving.volume, read)]);
    let restarted = Status {
        incarnation: incarnation(serving.pid + 1),
        ..serving
    };
    let reopened = Status {
        tenure: Some((
            ShardGeneration::new(3).unwrap(),
            ActivatedEpoch::new(6).unwrap(),
        )),
        ..restarted
    };
    for (t, sent, expected) in [
        (6, serving, vec![]),
        (7, restarted, vec![(serving.volume, read)]),
        (8, restarted, vec![]),
        (9, reopened, vec![(serving.volume, read)]),
    ] {
        let out = agent.turn(
            t,
            Inputs {
                statuses: &[sent],
                clock: clock(t),
                ..Inputs::NONE
            },
        );
        assert_eq!(agent.watch().peer_read_at(), Some(0), "{t}");
        assert_eq!(peers(&out), expected, "{t}: {sent:?}");
    }
    // Past the staleness bound the process leaves the list of processes sent the read time, so the renewal of
    // its status, with the same incarnation and tenure, is sent the unchanged read time once.
    let stale = 9 + STALE_US + 1;
    let out = at(&mut agent, stale, &[]);
    assert_eq!(peers(&out), []);
    for (t, expected) in [
        (stale + 1, vec![(serving.volume, read)]),
        (stale + 2, vec![]),
    ] {
        let out = agent.turn(
            t,
            Inputs {
                statuses: &[reopened],
                clock: clock(t),
                ..Inputs::NONE
            },
        );
        assert_eq!(agent.watch().peer_read_at(), Some(0), "{t}");
        assert_eq!(peers(&out), expected, "{t}");
    }
}

#[test]
fn a_heartbeat_with_a_wrong_tag_is_refused() {
    let records = [record(1, OWN, Some(11))];
    let mut agent = synced(&records, &[]);
    let mut forged = sealed(&header(11, 1, 1), &[], OWN);
    let last = forged.len() - 1;
    forged[last] ^= 1;
    let out = agent.turn(
        5,
        Inputs {
            heartbeats: &[&forged],
            clock: clock(5),
            ..Inputs::NONE
        },
    );
    assert_eq!(out.refused, [WatchRefusal::Beat(BeatError::Tag)]);
}

/// The records name host 11 only, so the detector tracks no host 12, whose key the agent holds. A forged heartbeat
/// of host 12 is refused by its tag and a sealed one as an untracked sender, and a host with no key as a sender.
#[test]
fn an_untracked_senders_heartbeat_is_refused_by_its_tag_before_its_tracking() {
    let records = [record(1, OWN, Some(11))];
    let mut agent = synced(&records, &[]);
    let untracked = sealed(&header(12, 1, 1), &[], OWN);
    let mut forged = untracked.clone();
    let last = forged.len() - 1;
    forged[last] ^= 1;
    let unkeyed = sealed(&header(99, 1, 1), &[], OWN);
    let out = agent.turn(
        5,
        Inputs {
            heartbeats: &[&forged, &untracked, &unkeyed],
            clock: clock(5),
            ..Inputs::NONE
        },
    );
    assert_eq!(
        out.refused,
        [
            WatchRefusal::Beat(BeatError::Tag),
            WatchRefusal::Beat(BeatError::Sender),
            WatchRefusal::Beat(BeatError::Sender),
        ]
    );
}

/// The window's heartbeat to a peer acknowledges the whole boot nonce and sequence of the last heartbeat admitted
/// from it: a refused replay leaves the acknowledgment, a later boot of the peer with a lower sequence replaces
/// it, and a peer the agent admitted none from reads no acknowledgment. The nonces differ at every byte and the
/// sequences fill both halves of their field, apart from the progress counts, so a narrowed, shifted or
/// misplaced read changes the acknowledged value.
#[test]
fn a_heartbeat_acknowledges_the_boot_and_sequence_of_the_last_one_admitted() {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(12))];
    let mut agent = synced(&records, &[]);
    let nonce: [u8; 16] = std::array::from_fn(|at| 0x11 + at as u8);
    let sequence = 0x0102_0304_0506_0708_u64;
    let from_11 = |boot: [u8; 16], stamp: u8, sequence: u64| {
        let header = Header {
            boot,
            io: 5,
            completions: 6,
            ..header(11, stamp, sequence)
        };
        sealed(&header, &[], OWN)
    };
    let beats = [
        from_11(nonce, 3, sequence),
        from_11(nonce, 3, sequence + 2),
        from_11(nonce, 3, sequence + 1),
    ];
    let out = agent.turn(
        5,
        Inputs {
            heartbeats: &slices(&beats),
            clock: clock(5),
            ..Inputs::NONE
        },
    );
    assert_eq!(out.refused, [WatchRefusal::Replay]);
    let out = at(&mut agent, H, &[]);
    let (to_11, _) = beat_to(&out, 11);
    assert_eq!((to_11.ack, to_11.ack_boot), (sequence + 2, nonce));
    let (to_12, _) = beat_to(&out, 12);
    assert_eq!((to_12.ack, to_12.ack_boot), (0, [0; 16]));
    let rebooted: [u8; 16] = std::array::from_fn(|at| 0xF1 - at as u8);
    let reboot = from_11(rebooted, 9, 3);
    let out = agent.turn(
        H + 1,
        Inputs {
            heartbeats: &[&reboot],
            clock: clock(H + 1),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    let out = at(&mut agent, 2 * H, &[]);
    let (to_11, _) = beat_to(&out, 11);
    assert_eq!((to_11.ack, to_11.ack_boot), (3, rebooted));
}

#[test]
fn each_peer_is_acknowledged_its_own_last_heartbeat_until_the_placement_drops_it() {
    let named = [
        record(1, OWN, Some(12)),
        record(2, OWN, Some(11)),
        record(3, OWN, Some(13)),
    ];
    let mut agent = synced(&named, &[]);
    let beats = [
        sealed(&header(13, 2, 5), &[], OWN),
        sealed(&header(11, 3, 7), &[], OWN),
        sealed(&header(12, 4, 9), &[], OWN),
        sealed(&header(11, 3, 8), &[], OWN),
    ];
    let out = agent.turn(
        5,
        Inputs {
            heartbeats: &slices(&beats),
            clock: clock(5),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    let acks = |out: &Outputs| {
        [11, 12, 13, 14].map(|peer| {
            let (header, _) = beat_to(out, peer);
            (header.ack, header.ack_boot)
        })
    };
    let out = at(&mut agent, H, &[]);
    let none = (0, [0; 16]);
    let all = [(8, [3; 16]), (9, [4; 16]), (5, [2; 16]), none];
    assert_eq!(acks(&out), all);
    let mut descending = placement();
    descending.reverse();
    let without: Vec<_> = (descending.iter().copied())
        .filter(|(listed, _)| *listed != host(13))
        .collect();
    let sync = |agent: &mut Agent, t: u64, version: u64, placement: &[(Host, Partition)]| {
        let out = agent.turn(
            t,
            Inputs {
                sync: Some(Synced {
                    records: &named[..2],
                    directory: &directory(version, placement),
                }),
                clock: clock(t),
                ..Inputs::NONE
            },
        );
        assert!(out.refused.is_empty(), "{:?}", out.refused);
    };
    sync(&mut agent, H + 1, 2, &descending);
    let out = at(&mut agent, 2 * H, &[]);
    assert_eq!(acks(&out), all, "the placement lists host 13");
    sync(&mut agent, 2 * H + 1, 3, &without);
    sync(&mut agent, 2 * H + 2, 4, &descending);
    let out = at(&mut agent, 3 * H, &[]);
    assert_eq!(acks(&out), [(8, [3; 16]), (9, [4; 16]), none, none]);
}

#[test]
fn a_placed_host_reads_its_greatest_verified_sequence_whether_or_not_a_record_names_it() {
    let named = [record(1, OWN, Some(11)), record(2, OWN, Some(14))];
    let mut agent = synced(&named[..1], &[]);
    let from =
        |sender: u64, boot: u8, sequence: u64| sealed(&header(sender, boot, sequence), &[], OWN);
    let forged = |sender: u64| {
        let mut bytes = from(sender, 5, 8);
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        bytes
    };
    let turn = |agent: &mut Agent, t: u64, beats: &[Vec<u8>]| {
        let inputs = Inputs {
            heartbeats: &slices(beats),
            clock: clock(t),
            ..Inputs::NONE
        };
        agent.turn(t, inputs).refused
    };
    let acks = |out: &Outputs| {
        [11, 14].map(|peer| {
            let (header, _) = beat_to(out, peer);
            (header.ack, header.ack_boot)
        })
    };
    let sender = WatchRefusal::Beat(BeatError::Sender);
    let tag = WatchRefusal::Beat(BeatError::Tag);
    let first = [from(11, 5, 7), from(14, 5, 7)];
    assert_eq!(turn(&mut agent, 5, &first), [sender]);
    let out = at(&mut agent, H, &[]);
    assert_eq!(acks(&out), [(7, [5; 16]); 2]);
    let stale = |sender: u64| {
        [
            from(sender, 5, 7),
            from(sender, 5, 6),
            from(sender, 4, 9),
            forged(sender),
        ]
    };
    let replay = WatchRefusal::Replay;
    assert_eq!(
        turn(&mut agent, H + 1, &stale(11)),
        [replay, replay, replay, tag]
    );
    assert_eq!(
        turn(&mut agent, H + 2, &stale(14)),
        [sender, sender, sender, tag]
    );
    let out = at(&mut agent, 2 * H, &[]);
    assert_eq!(acks(&out), [(7, [5; 16]); 2]);
    let mut listed = placement();
    let sync = |agent: &mut Agent,
                t: u64,
                records: &[ShardRecord],
                (version, placement): (u64, &[(Host, Partition)])| {
        let directory = directory(version, placement);
        let sync = Some(Synced {
            records,
            directory: &directory,
        });
        let inputs = Inputs {
            sync,
            clock: clock(t),
            ..Inputs::NONE
        };
        assert_eq!(agent.turn(t, inputs).refused, []);
    };
    sync(&mut agent, 2 * H + 1, &named, (1, &listed));
    assert_eq!(turn(&mut agent, 2 * H + 2, &[from(14, 5, 6)]), []);
    let out = at(&mut agent, 3 * H, &[]);
    assert_eq!(
        acks(&out),
        [(7, [5; 16]); 2],
        "an earlier heartbeat of the boot"
    );
    sync(&mut agent, 3 * H + 1, &named[..1], (1, &listed));
    let later = [from(11, 6, 2), from(14, 6, 2)];
    assert_eq!(turn(&mut agent, 3 * H + 2, &later), [sender]);
    let out = at(&mut agent, 4 * H, &[]);
    assert_eq!(acks(&out), [(2, [6; 16]); 2]);
    let last = listed.pop().unwrap();
    assert_eq!(last.0, host(31));
    sync(&mut agent, 4 * H + 1, &named[..1], (2, &listed));
    assert_eq!(turn(&mut agent, 4 * H + 2, &[from(31, 5, 7)]), [sender]);
    listed.push(last);
    sync(&mut agent, 4 * H + 3, &named[..1], (3, &listed));
    let out = at(&mut agent, 5 * H, &[]);
    let (to_31, _) = beat_to(&out, 31);
    assert_eq!((to_31.ack, to_31.ack_boot), (0, [0; 16]));
}

#[test]
fn a_placed_sender_outside_the_table_dates_a_peer_read_and_an_unplaced_one_dates_none() {
    let records = [record(1, OWN, Some(11))];
    let statuses = [status(1, Phase::Serving)];
    let entry = beat::Entry {
        shard: Shard::new(9).unwrap(),
        generation: ShardGeneration::new(3).unwrap(),
        epoch: ActivatedEpoch::new(2).unwrap(),
        volume: VolumeState::Active,
        report_age_us: 0,
        read_age_us: Some(3),
    };
    let header = Header {
        ack: 2,
        ack_boot: BOOT,
        ..header(14, 1, 1)
    };
    let acking = sealed(&header, &[entry], OWN);
    let dated = |agent: &mut Agent| {
        let second = at(agent, H, &[]);
        assert_eq!(beat_to(&second, 11).0.sequence, 2);
        let out = agent.turn(
            H + 2,
            Inputs {
                heartbeats: &[&acking],
                clock: clock(H + 2),
                ..Inputs::NONE
            },
        );
        assert_eq!(out.refused, [WatchRefusal::Beat(BeatError::Sender)]);
        assert_eq!(agent.watch().peer_read_at(), None);
        peers(&out)
    };
    let mut placed = synced(&records, &statuses);
    let read = Inbound::Peer {
        read_at: Some(H - 3),
    };
    assert_eq!(dated(&mut placed), [(statuses[0].volume, read)]);
    let without: Vec<_> = (placement().into_iter())
        .filter(|(listed, _)| *listed != host(14))
        .collect();
    let mut unplaced = agent();
    let without = directory(1, &without);
    let sync = Some(Synced {
        records: &records,
        directory: &without,
    });
    let synced = unplaced.turn(
        0,
        Inputs {
            statuses: &statuses,
            sync,
            clock: clock(0),
            ..Inputs::NONE
        },
    );
    assert_eq!(synced.refused, []);
    assert_eq!(dated(&mut unplaced), []);
}

#[test]
fn a_placed_host_outside_the_table_changes_boot_on_a_later_stamp_or_on_an_acknowledgment_of_a_recent_heartbeat()
 {
    let records = [record(1, OWN, Some(11))];
    let mut agent = synced(&records, &[]);
    let from = |boot: u8, sequence: u64| sealed(&header(14, boot, sequence), &[], OWN);
    let sender = WatchRefusal::Beat(BeatError::Sender);
    let turn = |agent: &mut Agent, t: u64, beat: Vec<u8>| {
        let inputs = Inputs {
            heartbeats: &[&beat],
            clock: clock(t),
            ..Inputs::NONE
        };
        assert_eq!(agent.turn(t, inputs).refused, [sender]);
        let out = at(agent, t.next_multiple_of(H), &[]);
        let (to_14, _) = beat_to(&out, 14);
        (to_14.ack, to_14.ack_boot)
    };
    assert_eq!(turn(&mut agent, 5, from(5, 7)), (7, [5; 16]));
    let kept = (7, [5; 16]);
    assert_eq!(
        turn(&mut agent, H + 1, from(4, 9)),
        kept,
        "an earlier stamp"
    );
    let twin = Header {
        boot: [0x55; 16],
        ..header(14, 5, 3)
    };
    let twin = sealed(&twin, &[], OWN);
    assert_eq!(turn(&mut agent, 2 * H + 1, twin), kept, "an equal stamp");
    let acking = Header {
        ack: 4,
        ack_boot: BOOT,
        ..header(14, 4, 10)
    };
    let acking = sealed(&acking, &[], OWN);
    let live = (10, [4; 16]);
    assert_eq!(
        turn(&mut agent, 3 * H + 1, acking),
        live,
        "an earlier stamp that acknowledges this agent's heartbeat 4, sent at 3H"
    );
    assert_eq!(
        turn(&mut agent, 4 * H + 1, from(5, 8)),
        live,
        "the earlier boot's stamp is the highest one taken, and no later one"
    );
    assert_eq!(turn(&mut agent, 5 * H + 1, from(6, 1)), (1, [6; 16]));
}

/// A second sync replaces the role lists of the first: the lists hold the roles of the second sync's records and
/// none of the first's.
#[test]
fn a_second_sync_replaces_the_role_lists_of_the_first() {
    let first = [
        record(1, OWN, Some(11)),
        record(2, OWN, None),
        record(3, 12, Some(OWN)),
    ];
    let mut agent = synced(&first, &[]);
    let roles = |shards: &[u32]| -> Vec<(Shard, VolumeId)> {
        (shards.iter())
            .map(|&shard| (Shard::new(shard).unwrap(), volume(shard)))
            .collect()
    };
    assert_eq!(agent.standby_named, roles(&[1]));
    assert_eq!(agent.roles, roles(&[1, 2, 3]));
    assert_eq!(agent.owned, Some(roles(&[1, 2])));
    let second = [record(4, 13, Some(OWN)), record(5, OWN, Some(13))];
    let placement = placement();
    let out = agent.turn(
        1,
        Inputs {
            sync: Some(Synced {
                records: &second,
                directory: &directory(1, &placement),
            }),
            clock: clock(1),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(agent.standby_named, roles(&[5]));
    assert_eq!(agent.roles, roles(&[4, 5]));
    assert_eq!(agent.owned, Some(roles(&[5])));
}

/// A sink that keeps every report it receives.
#[derive(Default)]
struct Kept(Vec<Vec<u8>>);

impl ReportSink for Kept {
    fn deliver(&mut self, report: &[u8]) {
        self.0.push(report.to_vec());
    }
}

/// The serving status of `shard` carrying its owner's report entry.
fn reporting_status(shard: u32) -> Status {
    let serving = status(shard, Phase::Serving);
    Status {
        entry: Some(VolumeEntry {
            volume: serving.volume,
            shard: serving.shard,
            tenure: serving.tenure,
            ..bare("vol-0", RecordedRole::Owner)
        }),
        ..serving
    }
}

/// A serving status of `shard` whose entry reads a pressure gauge above its limit, which `VolumeEntry::encode`
/// refuses.
fn overfull_status(shard: u32) -> Status {
    let serving = reporting_status(shard);
    let entry = serving.entry.unwrap();
    let over = Gauge::Known {
        used: 5,
        limit: NonZeroU64::new(4).unwrap(),
    };
    let pressure = crate::failover::report::Pressure {
        full: over,
        ..entry.pressure
    };
    Status {
        entry: Some(VolumeEntry { pressure, ..entry }),
        ..serving
    }
}

fn listed_then_unlisted_turns() -> (Outputs, Outputs) {
    full_turns(reporting_status)
}

/// An agent whose detector takes [`MAX_ENTRIES`] + 1 shards.
fn wide_agent() -> Agent {
    let mut wide = bounds();
    wide.shards = MAX_ENTRIES + 1;
    Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (host(OWN), BOOT, 500),
        wide,
        keys(host(OWN)),
        reporting(host(OWN), REPORT_US),
    )
    .unwrap()
}

/// The outputs of two turns of an agent that holds [`MAX_ENTRIES`] + 1 shards: the first syncs only shard
/// [`MAX_ENTRIES`] + 1 and the second, one report period later, syncs shards 1 to [`MAX_ENTRIES`] while the dropped
/// role's process keeps publishing `dropped` of its shard. Each turn receives the dropped role's status first, so
/// its row stays fresh and leads the agent's table.
fn full_turns(dropped: fn(u32) -> Status) -> (Outputs, Outputs) {
    let mut agent = wide_agent();
    let placement = placement();
    let unlisted = MAX_ENTRIES as u32 + 1;
    let turn = |agent: &mut Agent, now, shards: std::ops::RangeInclusive<u32>| {
        let records: Vec<_> = (shards.clone())
            .map(|shard| record(shard, OWN, Some(11)))
            .collect();
        let statuses: Vec<_> = std::iter::once(dropped(unlisted))
            .chain((shards.filter(|shard| *shard != unlisted)).map(reporting_status))
            .collect();
        let out = agent.turn(
            now,
            Inputs {
                statuses: &statuses,
                sync: Some(Synced {
                    records: &records,
                    directory: &directory(1, &placement),
                }),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        assert_eq!(out.seal_refused, None);
        out
    };
    let first = turn(&mut agent, 0, unlisted..=unlisted);
    let full = turn(&mut agent, REPORT_US, 1..=MAX_ENTRIES as u32);
    (first, full)
}

#[test]
fn a_full_report_seals_every_listed_row_s_entry_before_an_unlisted_row_s() {
    let (first, full) = listed_then_unlisted_turns();
    let first = first.report.expect("the first turn seals");
    let full = full.report.expect("one period later");
    let mut reader = Reader::default();
    assert_eq!(reader.accept(&first, reader_key).unwrap().entries.len(), 1);
    let report = reader.accept(&full, reader_key).unwrap();
    let shards: Vec<u32> = report.entries.iter().map(|e| e.shard.get()).collect();
    assert_eq!(
        shards,
        (1..=MAX_ENTRIES as u32).collect::<Vec<_>>(),
        "the report's entries are the listed roles'"
    );
    assert_eq!(
        report.host.producer_missing,
        Members::Known {
            used: 0,
            limit: MAX_ENTRIES as u64
        }
    );
}

/// The unlisted role's entry is one the codec refuses, and the seal reaches it behind the [`MAX_ENTRIES`] listed
/// entries of the full report: that report counts it.
#[test]
fn a_full_report_counts_a_refused_entry_behind_its_last_entry() {
    let (first, full) = full_turns(overfull_status);
    assert_eq!((first.entries_refused, full.entries_refused), (1, 1));
    let full = full.report.expect("one period later");
    let report = Reader::default().accept(&full, reader_key).unwrap();
    assert_eq!(report.entries.len(), MAX_ENTRIES);
    assert_eq!(report.host.entries_refused, Some(1));
}

/// The rule of a full heartbeat over the listed shards 1 to [`MAX_ENTRIES`]: it holds an entry of a shard outside
/// them only when it holds every listed shard's entry.
fn listed_roles_first(beat: &[u32]) -> Result<(), &'static str> {
    let listed = 1..=MAX_ENTRIES as u32;
    let unlisted = beat.iter().any(|shard| !listed.contains(shard));
    let complete = listed.clone().all(|shard| beat.contains(&shard));
    if unlisted && !complete {
        return Err("an unlisted role's entry displaced a listed role's");
    }
    Ok(())
}

/// The shards of the heartbeat `out` sends to host 11.
fn beat_shards(out: &Outputs) -> Vec<u32> {
    let (_, entries) = beat_to(out, 11);
    entries.iter().map(|entry| entry.shard.get()).collect()
}

#[test]
fn a_full_heartbeat_holds_every_listed_role_before_an_unlisted_one() {
    const { assert!(beat::MAX_ENTRIES == MAX_ENTRIES) };
    let (first, full) = listed_then_unlisted_turns();
    assert_eq!(beat_shards(&first), [MAX_ENTRIES as u32 + 1]);
    let full = beat_shards(&full);
    assert_eq!(listed_roles_first(&full), Ok(()));
    assert_eq!(full, (1..=MAX_ENTRIES as u32).collect::<Vec<_>>());
}

/// Control of [`a_full_heartbeat_holds_every_listed_role_before_an_unlisted_one`]: under the `kept-order` plant
/// `Agent::beat` takes the fresh statuses in the agent's kept order, so the full turn's heartbeat holds the dropped
/// role's entry, which the agent keeps first, in the place of the last listed role's and fails
/// [`listed_roles_first`].
#[test]
fn control_a_heartbeat_in_kept_order_fails_the_listed_first_rule() {
    let (first, full) = planted("kept-order", listed_then_unlisted_turns);
    assert_eq!(beat_shards(&first), [MAX_ENTRIES as u32 + 1]);
    let full = beat_shards(&full);
    assert_eq!(
        listed_roles_first(&full),
        Err("an unlisted role's entry displaced a listed role's")
    );
    let kept: Vec<u32> = std::iter::once(MAX_ENTRIES as u32 + 1)
        .chain(1..MAX_ENTRIES as u32)
        .collect();
    assert_eq!(full, kept);
}

pub(crate) fn reader_key(h: Host) -> Option<ReportKey> {
    Some(ReportKey::derive(&host_key(h)))
}

#[test]
fn a_report_holds_one_entry_per_fresh_status_with_an_admissible_entry_and_verifies_under_its_report_key()
 {
    let records = [
        record(1, OWN, Some(11)),
        record(2, OWN, Some(11)),
        record(3, OWN, Some(11)),
        record(4, OWN, Some(11)),
        record(6, OWN, Some(11)),
        record(5, 13, Some(OWN)),
    ];
    let first = [reporting_status(3)];
    let mut agent = agent();
    let placement = placement();
    let sync = Synced {
        records: &records,
        directory: &directory(1, &placement),
    };
    let out = agent.turn(
        0,
        Inputs {
            statuses: &first,
            sync: Some(sync),
            clock: clock(0),
            wall_us: 1_000,
            ..Inputs::NONE
        },
    );
    let mut sink = Kept::default();
    out.deliver(&mut sink);
    let later = STALE_US + REPORT_US;
    let sample = HostSample {
        headroom: Headroom {
            ram: Gauge::known(3, 8),
            ..HostSample::UNAVAILABLE.headroom
        },
        recovery_io: Gauge::known(5, 9),
    };
    let withdrawn = Status {
        phase: Phase::Withdrawn,
        ended: Some(Ended::Rerun),
        ..reporting_status(2)
    };
    let statuses = [
        reporting_status(1),
        withdrawn,
        status(4, Phase::Recovering),
        status(5, Phase::Standby),
    ];
    let out = agent.turn(
        later,
        Inputs {
            statuses: &statuses,
            clock: clock(later),
            wall_us: 2_000,
            host: sample,
            ..Inputs::NONE
        },
    );
    assert_eq!(out.seal_refused, None);
    out.deliver(&mut sink);
    assert_eq!(sink.0.len(), 2, "one report each period");
    assert_eq!(
        sink.0.last(),
        out.report.as_ref(),
        "the sink receives the sealed bytes unchanged"
    );
    let mut reader = Reader::default();
    let early = reader.accept(&sink.0[0], reader_key).unwrap();
    assert_eq!(early.entries.len(), 1);
    let report = reader.accept(&sink.0[1], reader_key).unwrap();
    assert_eq!((report.writer.host, report.sequence), (host(OWN), 2));
    let volumes: Vec<_> = report.entries.iter().map(|e| e.volume).collect();
    assert_eq!(
        volumes,
        [statuses[0].volume, statuses[1].volume],
        "the stale status of shard 3 has no entry"
    );
    let labels: Vec<_> = (report.entries.iter())
        .map(|e| (e.shard, e.phase, e.ended))
        .collect();
    assert_eq!(
        labels,
        [
            (statuses[0].shard, Some(Phase::Serving), None),
            (
                statuses[1].shard,
                Some(Phase::Withdrawn),
                Some(Ended::Rerun)
            ),
        ],
        "each entry carries its status's volume, shard, phase and exit"
    );
    assert_eq!(report.host.build, BUILD);
    let stated = InstanceId::new(STATED);
    assert!(stated.is_some());
    assert_eq!(
        (early.host.instance, report.host.instance),
        (stated, stated),
        "each report states the agent's instance, with a host sample and with none"
    );
    let (writer, build, _) = reporting(host(OWN), REPORT_US);
    let own = (host(OWN), BOOT, 500);
    let unread = (writer, build, None);
    let built = Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        own,
        bounds(),
        keys(host(OWN)),
        unread,
    );
    let first = Inputs {
        clock: clock(0),
        wall_us: 1_000,
        ..Inputs::NONE
    };
    let out = built.unwrap().turn(0, first);
    let sealed = Reader::default().accept(out.report.as_ref().unwrap(), reader_key);
    assert_eq!(sealed.unwrap().host.instance, None);
    assert_eq!(
        (
            report.host.headroom,
            report.host.recovery_io,
            report.sealed_at_us
        ),
        (sample.headroom, sample.recovery_io, 2_000),
        "the caller's sample and wall clock reach the report"
    );
    assert_eq!(report.host.health, Some(Health::Healthy));
    assert_eq!(
        report.host.producer_missing,
        Members::Known { used: 3, limit: 5 }
    );
    let census = Detector::of(&agent.watch().census());
    let trusted = Detector {
        clock: Some(ClockTrust::Trusted),
        ..census
    };
    assert_eq!(report.host.detector, trusted);
    assert_eq!(report.host.entries_refused, Some(0));
}

#[test]
fn a_report_states_the_clock_trust_that_a_nomination_at_its_seal_reads() {
    let age = bounds().arbiter.clock_age;
    let sampled = |sampled_at: u64| Clock::Trusted { sampled_at };
    for (now, clock, stated) in [
        (age, sampled(0), ClockTrust::Trusted),
        (age + 1, sampled(0), ClockTrust::Untrusted),
        (0, sampled(1), ClockTrust::Untrusted),
        (0, Clock::Untrusted, ClockTrust::Untrusted),
    ] {
        let first = Inputs {
            clock,
            wall_us: 1_000,
            ..Inputs::NONE
        };
        let out = agent().turn(now, first);
        let sealed = Reader::default().accept(out.report.as_ref().unwrap(), reader_key);
        let report = sealed.unwrap();
        assert_eq!(report.host.detector.clock, Some(stated), "{now} {clock:?}");
    }
}

#[test]
fn a_report_counts_each_entry_its_codec_refuses_and_holds_the_others() {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let kept = reporting_status(1);
    let refused = overfull_status(2);
    assert!(refused.entry.unwrap().encode().is_err());
    let listed = directory(1, &placement());
    let sync = Synced {
        records: &records,
        directory: &listed,
    };
    let out = agent().turn(
        0,
        Inputs {
            statuses: &[kept, refused],
            sync: Some(sync),
            clock: clock(0),
            wall_us: 1_000,
            ..Inputs::NONE
        },
    );
    assert_eq!((out.seal_refused, out.entries_refused), (None, 1));
    let sealed = Reader::default().accept(out.report.as_ref().unwrap(), reader_key);
    let report = sealed.unwrap();
    assert_eq!(report.host.entries_refused, Some(1));
    let volumes: Vec<_> = report.entries.iter().map(|e| e.volume).collect();
    assert_eq!(volumes, [kept.volume]);
}

#[test]
fn a_host_with_no_tenure_seals_one_valid_empty_report_per_period() {
    let records = [record(1, 11, Some(OWN))];
    let statuses = [status(1, Phase::Standby)];
    let mut agent = synced(&records, &statuses);
    let mut sink = Kept::default();
    let mut sealed_at = vec![0];
    for t in (5..=100).step_by(5) {
        let out = agent.turn(
            t,
            Inputs {
                statuses: &statuses,
                clock: clock(t),
                wall_us: t,
                ..Inputs::NONE
            },
        );
        if out.report.is_some() {
            sealed_at.push(t);
        }
        out.deliver(&mut sink);
    }
    assert_eq!(sealed_at, [0, 30, 60, 90], "one report per period");
    assert_eq!(sink.0.len(), 3, "the sync turn's report went undelivered");
    let mut reader = Reader::default();
    for (sequence, bytes) in (2..).zip(&sink.0) {
        let report = reader.accept(bytes, reader_key).unwrap();
        assert_eq!(report.sequence, sequence);
        assert!(
            report.entries.is_empty(),
            "this standby status carries no entry"
        );
    }
}

/// The hosts of the probing scenario: the observer in partition 9, the suspect 11 and host 12 in partition 1, and
/// nine probers 50 to 58, each in a partition of its own.
fn probing_placement() -> Vec<(Host, Partition)> {
    let mut placement = vec![
        (host(OWN), Partition(9)),
        (host(11), Partition(1)),
        (host(12), Partition(1)),
    ];
    placement.extend((50..=58).map(|h| (host(h), Partition(h as u32))));
    placement
}

/// The agent of `own` in the probing scenario, synced with shard 1 owned by 11 and stood by by the observer.
fn probing_agent(own: u64) -> Agent {
    let records = [record(1, 11, Some(OWN))];
    probing_agent_over(own, &probing_placement(), &records, &[])
}

/// At time 0, the agent for `own` receives `statuses` in the same turn that it syncs `records` over `placement`.
fn probing_agent_over(
    own: u64,
    placement: &[(Host, Partition)],
    records: &[ShardRecord],
    statuses: &[Status],
) -> Agent {
    probing_agent_bounded(own, placement, records, statuses, bounds())
}

/// [`probing_agent_over`] with the detector bounds `watch`.
fn probing_agent_bounded(
    own: u64,
    placement: &[(Host, Partition)],
    records: &[ShardRecord],
    statuses: &[Status],
    watch: WatchBounds,
) -> Agent {
    let mut agent = Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (host(own), boot_of(host(own)), 500),
        watch,
        keys(host(own)),
        reporting(host(own), REPORT_US),
    )
    .unwrap();
    let out = agent.turn(
        0,
        Inputs {
            statuses,
            sync: Some(Synced {
                records,
                directory: &directory(1, placement),
            }),
            clock: clock(0),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    agent
}

/// The observer's agent after three silent windows of suspect 11, with the probe requests its last turn sent.
fn probing() -> (Agent, Outputs) {
    let mut agent = probing_agent(OWN);
    for t in [10, 20] {
        at(&mut agent, t, &[]);
    }
    let out = at(&mut agent, 30, &[]);
    (agent, out)
}

pub(super) fn sent_request(out: &Outputs, to: u64) -> ProbeRequest {
    let (_, bytes) = (out.probes.iter())
        .find(|(prober, bytes)| *prober == host(to) && bytes[2] != ASK)
        .unwrap_or_else(|| panic!("no request to {to}"));
    match probe::decode(bytes, host(to), |h| Some(probe_key(h))).unwrap() {
        (from, boot, Message::Request(request)) if (from, boot) == (host(OWN), BOOT) => request,
        decoded => panic!("not a request of the observer: {decoded:?}"),
    }
}

#[test]
fn probe_requests_go_only_to_probers_outside_the_suspects_partition() {
    let (agent, out) = probing();
    let request = agent.watch().probes().next().expect("an open probe round");
    assert_eq!(request.suspect, host(11));
    let mut to: Vec<u64> = out.probes.iter().map(|(prober, _)| prober.get()).collect();
    to.sort_unstable();
    to.dedup();
    assert_eq!(
        to.len(),
        8,
        "one request per prober, up to the vote record's size"
    );
    assert!(
        to.iter().all(|prober| (50..=58).contains(prober)),
        "none to the observer, the suspect or host 12 of the suspect's partition: {to:?}"
    );
    for prober in to {
        assert_eq!(sent_request(&out, prober), request, "{prober}");
    }
    let quiet = at(&mut probing().0, 35, &[]);
    assert!(quiet.probes.is_empty(), "one request per window");
}

#[test]
fn an_answering_agent_replies_with_its_detectors_reading_and_the_bound_reply_reaches_the_detector()
{
    let (mut observer, out) = probing();
    let mut prober = probing_agent(50);
    for t in [10, 20, 30] {
        at(&mut prober, t, &[]);
    }
    let held = prober.watch().liveness(host(11)).unwrap();
    assert!(matches!(held, Liveness::Dead(_)), "{held:?}");
    let asked: Vec<_> = (out.probes.iter())
        .filter(|(to, _)| *to == host(50))
        .map(|(_, bytes)| bytes.to_vec())
        .collect();
    let answered = at(&mut prober, 31, &asked);
    assert!(
        answered.probes_refused.is_empty(),
        "{:?}",
        answered.probes_refused
    );
    let [(to, reply)] = answered.probes[..] else {
        panic!("one reply: {:?}", answered.probes);
    };
    assert_eq!(to, host(OWN));
    let decoded = probe::decode(&reply, host(OWN), |h| Some(probe_key(h))).unwrap();
    let Liveness::Dead(suspicion) = held else {
        unreachable!()
    };
    assert_eq!(
        decoded,
        (
            host(50),
            BOOT,
            Message::Reply {
                request: sent_request(&out, 50),
                reading: Reading::Dead(suspicion.failure),
            }
        )
    );
    let before = observer.watch().snapshot();
    let bound = at(&mut observer, 32, &[reply.to_vec()]);
    assert!(bound.probes_refused.is_empty() && bound.refused.is_empty());
    assert_ne!(
        observer.watch().snapshot(),
        before,
        "the vote reached the detector"
    );
    let replayed = at(&mut observer, 33, &[reply.to_vec()]);
    assert_eq!(replayed.probes_refused, [ProbeError::Unrequested]);
    let about = |suspect| ProbeRequest {
        suspect: host(suspect),
        ..sent_request(&out, 50)
    };
    let untracked = Message::Request(about(77));
    let bytes = probe::encode(&untracked, BOOT, host(OWN), host(50), &probe_key(host(OWN)));
    let refused = at(&mut prober, 34, &[bytes.to_vec()]);
    assert_eq!(refused.probes_refused, [ProbeError::Untracked]);
    assert!(refused.probes.is_empty());
}

/// The unrequested replies to the open round's request: one from `unasked`, a prober the observer did not ask, and
/// two from prober 50, which it asked, naming the request with another suspect partition or an earlier issue time.
fn unrequested(request: ProbeRequest, unasked: u64) -> [Vec<u8>; 3] {
    let moved = ProbeRequest {
        partition: Partition(77),
        ..request
    };
    let earlier = ProbeRequest {
        issued: request.issued - 1,
        ..request
    };
    [
        answer(request, unasked, host(OWN), SILENT),
        answer(moved, 50, host(OWN), SILENT),
        answer(earlier, 50, host(OWN), SILENT),
    ]
}

/// For each unrequested reply on its own, the observer's refusals and whether its detector changed.
fn unrequested_reply() -> Vec<(Vec<ProbeError>, bool)> {
    let (_, out) = probing();
    let unasked = (50..=58)
        .find(|prober| out.probes.iter().all(|(to, _)| *to != host(*prober)))
        .expect("one of the nine probers goes unasked");
    let replies = unrequested(sent_request(&out, 50), unasked);
    (replies.iter())
        .map(|reply| {
            let (mut agent, _) = probing();
            let before = agent.watch().snapshot();
            let unasked = at(&mut agent, 31, std::slice::from_ref(reply));
            (unasked.probes_refused, agent.watch().snapshot() != before)
        })
        .collect()
}

#[test]
fn a_forged_or_unrequested_reply_never_reaches_the_detector() {
    for (refused, changed) in unrequested_reply() {
        assert_eq!((refused, changed), (vec![ProbeError::Unrequested], false));
    }
    let (mut agent, out) = probing();
    let request = sent_request(&out, 50);
    let before = agent.watch().snapshot();
    let mut tampered = answer(request, 50, host(OWN), SILENT);
    let last = tampered.len() - 1;
    tampered[last] ^= 1;
    let reply = Message::Reply {
        request,
        reading: SILENT,
    };
    let wrong_key = probe::encode(&reply, BOOT, host(50), host(OWN), &probe_key(host(51)));
    let forged = at(&mut agent, 31, &[tampered, wrong_key.to_vec()]);
    assert_eq!(forged.probes_refused, [ProbeError::Tag, ProbeError::Tag]);
    assert_eq!(
        agent.watch().snapshot(),
        before,
        "the detector is unchanged"
    );
    let bound = at(&mut agent, 32, &[answer(request, 50, host(OWN), SILENT)]);
    assert!(
        bound.probes_refused.is_empty(),
        "{:?}",
        bound.probes_refused
    );
    assert_ne!(agent.watch().snapshot(), before);
}

#[test]
fn the_control_that_skips_the_binding_fails_the_unrequested_reply_scenario() {
    for (refused, changed) in planted("unbound", unrequested_reply) {
        assert!(
            refused.is_empty() && changed,
            "the control passes the unrequested reply to the detector: {refused:?}"
        );
    }
}

#[test]
fn keys_from_a_host_projection_check_a_peers_probe_tags() {
    use crate::failover::zone_loop::directory::{DerivedKey, Directory, HostProjection};
    use crate::failover::zone_loop::tests::directory::{host_key as listed_key, listing};
    let refused = |exchanged: bool| {
        let keyed = |host: u64| match (exchanged, host) {
            (true, 2) => 3,
            (true, 3) => 2,
            _ => host,
        };
        let listing = listing(3, 1);
        let derived = |h: &Host| {
            let key = listed_key(keyed(h.get()));
            [
                (*h, DerivedKey::Heartbeat(beat::BeatKey::derive(&key))),
                (*h, DerivedKey::Probe(ProbeKey::derive(&key))),
            ]
        };
        let hosts: Vec<Host> = listing.hosts.iter().map(|entry| entry.host).collect();
        let keys = hosts.iter().flat_map(derived).collect();
        let directory = Directory::<HostProjection>::new(listing, keys).unwrap();
        let mut agent = Agent::new(
            (&HostGate::qualified(), &Source::INITIAL),
            (host(1), BOOT, 500),
            bounds(),
            Keys::of(&listed_key(1)),
            reporting(host(1), REPORT_US),
        )
        .unwrap();
        let synced = agent.turn(
            0,
            Inputs {
                sync: Some(Synced {
                    records: &[],
                    directory: &directory,
                }),
                clock: clock(0),
                ..Inputs::NONE
            },
        );
        assert!(synced.refused.is_empty(), "{:?}", synced.refused);
        let request = ProbeRequest {
            suspect: host(3),
            ..sent_request(&probing().1, 50)
        };
        let asked = Message::Request(request);
        let sealed = |under: u64| {
            let key = ProbeKey::derive(&listed_key(under));
            probe::encode(&asked, BOOT, host(2), host(1), &key).to_vec()
        };
        let own = at(&mut agent, 1, &[sealed(2)]).probes_refused;
        let other = at(&mut agent, 2, &[sealed(3)]).probes_refused;
        (own, other)
    };
    assert_eq!(
        refused(false),
        (vec![ProbeError::Untracked], vec![ProbeError::Tag]),
        "the directory's probe key of host 2 verifies its request; host 3's does not"
    );
    assert_eq!(
        refused(true),
        (vec![ProbeError::Tag], vec![ProbeError::Untracked]),
        "a directory that lists the keys of hosts 2 and 3 exchanged"
    );
}

#[test]
fn requests_spread_over_partitions_before_a_second_prober_of_one() {
    let mut placement = vec![(host(OWN), Partition(9)), (host(11), Partition(1))];
    placement.extend((50..=54).map(|h| (host(h), Partition(2))));
    placement.extend((55..=58).map(|h| (host(h), Partition(h as u32))));
    let records = [record(1, 11, Some(OWN))];
    let mut agent = probing_agent_over(OWN, &placement, &records, &[]);
    let mut asked = Vec::new();
    for t in [10, 20, 30, 40] {
        let out = at(&mut agent, t, &[]);
        if !out.probes.is_empty() {
            asked.push(
                out.probes
                    .iter()
                    .map(|(prober, _)| prober.get())
                    .collect::<Vec<_>>(),
            );
        }
    }
    let [first, second] = &asked[..] else {
        panic!("two rounds of requests: {asked:?}");
    };
    for to in [first, second] {
        assert_eq!(to.len(), 8, "{to:?}");
        let partitions: Vec<u64> = (to[..5].iter())
            .map(|&prober| if prober <= 54 { 2 } else { prober })
            .collect();
        let mut distinct = partitions.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(
            distinct.len(),
            5,
            "one prober of each of the five partitions before a second of any: {to:?}"
        );
        assert!(
            to[5..].iter().all(|prober| (50..=54).contains(prober)),
            "{to:?}"
        );
    }
    let lead = |to: &[u64]| to.iter().copied().find(|prober| *prober <= 54);
    assert_ne!(
        lead(first),
        lead(second),
        "the next round asks another host of partition 2 first"
    );
}

#[test]
fn a_reply_naming_a_request_the_agent_did_not_send_never_reaches_the_detector() {
    let (mut agent, out) = probing();
    let request = sent_request(&out, 50);
    let earlier = ProbeRequest {
        issued: request.issued - 1,
        ..request
    };
    let before = agent.watch().snapshot();
    let unsent = at(&mut agent, 31, &[answer(earlier, 50, host(OWN), SILENT)]);
    assert_eq!(unsent.probes_refused, [ProbeError::Unrequested]);
    assert!(unsent.refused.is_empty());
    assert_eq!(agent.watch().snapshot(), before);
    let second = at(&mut agent, 40, &[]);
    let next = sent_request(&second, 50);
    assert_eq!(next.round, 2);
    let mixed = ProbeRequest { round: 1, ..next };
    let before = agent.watch().snapshot();
    let unsent = at(&mut agent, 41, &[answer(mixed, 50, host(OWN), SILENT)]);
    assert_eq!(
        unsent.probes_refused,
        [ProbeError::Unrequested],
        "round 1 with round 2's issue time is no sent request"
    );
    assert_eq!(agent.watch().snapshot(), before);
    let bound = at(&mut agent, 42, &[answer(next, 50, host(OWN), SILENT)]);
    assert!(bound.probes_refused.is_empty() && bound.refused.is_empty());
    let snapshot = agent.watch().snapshot();
    assert!(
        snapshot.contains("class: ObserverClass(1)") && !snapshot.contains("ObserverClass(50)"),
        "the vote carries the prober class, not the prober's partition: {snapshot}"
    );
}

#[test]
fn an_alive_reply_in_the_judging_window_still_vetoes_the_cycle() {
    let (mut agent, _) = probing();
    at(&mut agent, 40, &[]);
    let last = at(&mut agent, 50, &[]);
    let request = sent_request(&last, 50);
    assert_eq!(request.round, 3, "the last probe round");
    at(&mut agent, 60, &[]);
    assert!(
        agent.watch().probes().next().is_none(),
        "the judging window takes no new request"
    );
    assert_eq!(agent.watch().census().suspected, 1);
    let late = at(
        &mut agent,
        61,
        &[answer(request, 50, host(OWN), Reading::Alive)],
    );
    assert!(
        late.probes_refused.is_empty() && late.refused.is_empty(),
        "{:?} {:?}",
        late.probes_refused,
        late.refused
    );
    assert_eq!(
        agent.watch().census().suspected,
        0,
        "the veto takes the suspect out of the count"
    );
}

#[test]
fn each_liveness_reading_answers_its_reply_reading() {
    use crate::failover::detect::{Failure, ObservationGeneration, Suspicion};
    let suspicion = |failure| Suspicion {
        generation: ObservationGeneration(1),
        failure,
        since: 0,
    };
    assert_eq!(super::reading(Liveness::Alive), Reading::Alive);
    assert_eq!(super::reading(Liveness::Unknown), Reading::Unknown);
    for failure in [Failure::Silent, Failure::Gray, Failure::Declared] {
        assert_eq!(
            super::reading(Liveness::Dead(suspicion(failure))),
            Reading::Dead(failure)
        );
    }
}

fn reply_under(prober: &mut Agent, now: u64, asked: &[Vec<u8>], clock: Clock) -> Reading {
    let answered = prober.turn(
        now,
        Inputs {
            probes: &slices(asked),
            clock,
            ..Inputs::NONE
        },
    );
    let [(_, reply)] = answered.probes[..] else {
        panic!("one reply: {:?}", answered.probes);
    };
    match probe::decode(&reply, host(OWN), |h| Some(probe_key(h))).unwrap() {
        (_, _, Message::Reply { reading, .. }) => reading,
        decoded => panic!("a reply: {decoded:?}"),
    }
}

fn prober_beside(held: &[Status], declares: bool) -> (Agent, Vec<Vec<u8>>) {
    let records = [record(1, 11, Some(OWN)), record(2, 50, Some(11))];
    let mut prober = probing_agent_over(50, &probing_placement(), &records, held);
    for t in 1..=30 {
        if declares && t % H == 8 {
            let beat = Header {
                healthy: false,
                ..header(11, 1, t / H + 1)
            };
            let out = prober.turn(
                t,
                Inputs {
                    heartbeats: &[&sealed(&beat, &[], 50)],
                    clock: clock(t),
                    ..Inputs::NONE
                },
            );
            assert!(out.refused.is_empty(), "{:?}", out.refused);
        }
        if t % H == 0 {
            at(&mut prober, t, &[]);
        }
    }
    let (_, out) = probing();
    let asked = (out.probes.iter())
        .filter(|(to, _)| *to == host(50))
        .map(|(_, bytes)| bytes.to_vec())
        .collect();
    (prober, asked)
}

#[test]
fn an_unhealthy_prober_answers_dead_for_a_declared_and_for_a_silent_suspect() {
    use crate::failover::detect::Failure;
    let held = [status(2, Phase::Held)];
    for (declares, failure) in [(true, Failure::Declared), (false, Failure::Silent)] {
        let (mut prober, asked) = prober_beside(&held, declares);
        assert!(!prober.healthy(30));
        assert_eq!(
            reply_under(&mut prober, 31, &asked, clock(31)),
            Reading::Dead(failure)
        );
    }
}

#[test]
fn a_prober_whose_clock_is_untrusted_answers_unknown_for_a_dead_reading() {
    use crate::failover::detect::Failure;
    for phase in [Phase::Serving, Phase::Held] {
        let owned = [status(2, phase)];
        for (declares, failure) in [(true, Failure::Declared), (false, Failure::Silent)] {
            let (mut prober, asked) = prober_beside(&owned, declares);
            assert_eq!(prober.healthy(30), phase == Phase::Serving);
            assert_eq!(
                reply_under(&mut prober, 31, &asked, clock(31)),
                Reading::Dead(failure)
            );
            let (mut prober, asked) = prober_beside(&owned, declares);
            assert_eq!(
                reply_under(&mut prober, 31, &asked, Clock::Untrusted),
                Reading::Unknown,
                "{phase:?} {failure:?}"
            );
        }
    }
}

#[test]
fn a_prober_that_hears_the_suspect_answers_alive() {
    let mut prober = probing_agent(50);
    for (sequence, t) in [10, 20, 30].into_iter().enumerate() {
        let beat = sealed(&header(11, 1, sequence as u64 + 1), &[], 50);
        let out = prober.turn(
            t,
            Inputs {
                heartbeats: &[&beat],
                clock: clock(t),
                ..Inputs::NONE
            },
        );
        assert!(out.refused.is_empty(), "{:?}", out.refused);
    }
    assert_eq!(prober.watch().liveness(host(11)), Some(Liveness::Alive));
    let (_, out) = probing();
    let asked: Vec<_> = (out.probes.iter())
        .filter(|(to, _)| *to == host(50))
        .map(|(_, bytes)| bytes.to_vec())
        .collect();
    let answered = at(&mut prober, 31, &asked);
    let [(_, reply)] = answered.probes[..] else {
        panic!("one reply: {:?}", answered.probes);
    };
    let decoded = probe::decode(&reply, host(OWN), |h| Some(probe_key(h))).unwrap();
    assert_eq!(
        decoded.2,
        Message::Reply {
            request: sent_request(&out, 50),
            reading: Reading::Alive,
        }
    );
}

#[test]
fn a_prober_that_never_heard_the_suspect_answers_unknown_and_vetoes_nothing() {
    let (mut observer, out) = probing();
    let mut prober = probing_agent(50);
    assert_eq!(prober.watch().liveness(host(11)), Some(Liveness::Alive));
    let asked: Vec<_> = (out.probes.iter())
        .filter(|(to, _)| *to == host(50))
        .map(|(_, bytes)| bytes.to_vec())
        .collect();
    let answered = at(&mut prober, 1, &asked);
    let [(_, reply)] = answered.probes[..] else {
        panic!("one reply: {:?}", answered.probes);
    };
    let decoded = probe::decode(&reply, host(OWN), |h| Some(probe_key(h))).unwrap();
    assert_eq!(
        decoded.2,
        Message::Reply {
            request: sent_request(&out, 50),
            reading: Reading::Unknown,
        },
        "a prober that admitted no heartbeat from the suspect has no ALIVE observation to relay"
    );
    assert_eq!(observer.watch().census().suspected, 1);
    let bound = at(&mut observer, 31, &[reply.to_vec()]);
    assert!(
        bound.probes_refused.is_empty() && bound.refused.is_empty(),
        "{:?} {:?}",
        bound.probes_refused,
        bound.refused
    );
    assert_eq!(
        observer.watch().census().suspected,
        1,
        "the reply of a prober with no observation leaves the suspicion standing"
    );
}

/// Prober 50's turn at `now` over `beats` and the observer's open request about suspect 11: the reading of its
/// reply and the heartbeats it refused.
fn answered(prober: &mut Agent, now: u64, beats: &[Vec<u8>]) -> (Reading, Vec<WatchRefusal>) {
    let (_, out) = probing();
    let asked: Vec<_> = (out.probes.iter())
        .filter(|(to, _)| *to == host(50))
        .map(|(_, bytes)| bytes.to_vec())
        .collect();
    let turn = prober.turn(
        now,
        Inputs {
            heartbeats: &slices(beats),
            probes: &slices(&asked),
            clock: clock(now),
            ..Inputs::NONE
        },
    );
    // The turn's probes also hold the requests the prober sends about its own suspects.
    let replies: Vec<Reading> = (turn.probes.iter())
        .filter(|(to, _)| *to == host(OWN))
        .filter_map(
            |(_, bytes)| match probe::decode(bytes, host(OWN), |h| Some(probe_key(h))) {
                Ok((_, _, Message::Reply { reading, .. })) => Some(reading),
                _ => None,
            },
        )
        .collect();
    let [reading] = replies[..] else {
        panic!("one reply: {replies:?}");
    };
    (reading, turn.refused)
}

#[test]
fn a_prober_inside_new_peer_grace_relays_the_alive_reading_of_a_suspect_it_hears() {
    let mut prober = probing_agent(50);
    let beat = sealed(&header(11, 1, 1), &[], 50);
    assert_eq!(
        answered(&mut prober, 5, &[beat]),
        (Reading::Alive, vec![]),
        "the heartbeat admitted in this turn backs the reading"
    );
}

#[test]
fn a_retracked_prober_answers_unknown_until_it_admits_a_heartbeat_of_the_new_generation() {
    let mut prober = probing_agent(50);
    for (sequence, t) in [10, 20, 30].into_iter().enumerate() {
        let beat = sealed(&header(11, 1, sequence as u64 + 1), &[], 50);
        let (reading, refused) = answered(&mut prober, t + 1, &[beat]);
        assert_eq!((reading, refused), (Reading::Alive, vec![]), "{t}");
    }
    let sync = |prober: &mut Agent,
                now,
                version,
                records: &[ShardRecord],
                placement: &[(Host, Partition)]| {
        let out = prober.turn(
            now,
            Inputs {
                sync: Some(Synced {
                    records,
                    directory: &directory(version, placement),
                }),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        assert_eq!(prober.watch().liveness(host(11)), Some(Liveness::Alive));
    };
    // Suspect 11 gains a target the prober stands by for, which opens a newer observation generation.
    let gained = [record(1, 11, Some(OWN)), record(3, 11, Some(50))];
    sync(&mut prober, 32, 1, &gained, &probing_placement());
    assert_eq!(
        answered(&mut prober, 33, &[]),
        (Reading::Unknown, vec![]),
        "the reading the retrack starts with rests on no heartbeat"
    );
    let replayed = sealed(&header(11, 1, 3), &[], 50);
    assert_eq!(
        answered(&mut prober, 34, &[replayed]),
        (Reading::Unknown, vec![WatchRefusal::Replay]),
        "a refused heartbeat backs nothing"
    );
    for t in [42, 52] {
        at(&mut prober, t, &[]);
    }
    assert_eq!(prober.watch().liveness(host(11)), Some(Liveness::Alive));
    assert_eq!(
        answered(&mut prober, 53, &[]),
        (Reading::Unknown, vec![]),
        "past the new grace with two empty windows the reading is still ALIVE, with no heartbeat behind it"
    );
    let newer = sealed(&header(11, 1, 4), &[], 50);
    assert_eq!(
        answered(&mut prober, 54, &[newer]),
        (Reading::Alive, vec![])
    );
    // Suspect 11 moves partition, which opens another generation; the heartbeat that establishes its next boot
    // arrives in the generation that boot opens.
    let mut moved = probing_placement();
    moved[1].1 = Partition(77);
    sync(&mut prober, 55, 2, &gained, &moved);
    assert_eq!(answered(&mut prober, 56, &[]), (Reading::Unknown, vec![]));
    let rebooted = sealed(&header(11, 2, 1), &[], 50);
    assert_eq!(
        answered(&mut prober, 57, &[rebooted]),
        (Reading::Alive, vec![])
    );
}

#[test]
fn a_stalled_suspicion_that_grace_withholds_answers_unknown() {
    let mut graced = bounds();
    graced.detect.peer_grace = 60;
    let records = [record(1, 11, Some(OWN))];
    // The suspect sends one heartbeat each window with flat counters and pending work. Each is fresh when the prober
    // answers, and D = 3 stalled windows stand at the close at 40, inside the grace of 60.
    let flat = |sequence| {
        let beat = Header {
            io: 1,
            completions: 1,
            ..header(11, 1, sequence)
        };
        vec![sealed(&beat, &[], 50)]
    };
    let mut prober = probing_agent_bounded(50, &probing_placement(), &records, &[], graced);
    for (sequence, t) in [(1, 5), (2, 11), (3, 21), (4, 31)] {
        assert_eq!(
            answered(&mut prober, t, &flat(sequence)),
            (Reading::Alive, vec![]),
            "{t}: fewer than D stalled windows"
        );
    }
    assert_eq!(
        answered(&mut prober, 41, &flat(5)),
        (Reading::Unknown, vec![]),
        "D stalled windows stand behind the reading the grace keeps ALIVE"
    );
    assert_eq!(prober.watch().liveness(host(11)), Some(Liveness::Alive));
}

#[test]
fn an_alive_answer_needs_a_heartbeat_inside_both_age_limits() {
    let records = [record(1, 11, Some(OWN))];
    let beat = |sequence| vec![sealed(&header(11, 1, sequence), &[], 50)];
    // h = 10, jitter = 5, D = 3: the limit is h + jitter = 15, below D * h - tau - jitter = 25 at tau = 0.
    let mut prober = probing_agent(50);
    assert_eq!(answered(&mut prober, 9, &beat(1)).0, Reading::Alive);
    // One empty window stands at 21, and the heartbeat of 9 is 12 old: the answer follows the age and no window.
    assert_eq!(answered(&mut prober, 21, &[]).0, Reading::Alive);
    assert_eq!(answered(&mut prober, 24, &[]).0, Reading::Alive, "15 old");
    assert_eq!(answered(&mut prober, 25, &[]).0, Reading::Unknown, "16 old");
    assert_eq!(answered(&mut prober, 26, &beat(2)).0, Reading::Alive);
    // h = 10, jitter = 8, D = 2: D * h - tau - jitter = 12 is the lower limit, so 11 is the oldest ALIVE.
    let mut wide = bounds();
    (wide.detect.d, wide.detect.jitter) = (2, 8);
    let mut prober = probing_agent_bounded(50, &probing_placement(), &records, &[], wide);
    assert_eq!(answered(&mut prober, 9, &beat(1)).0, Reading::Alive);
    assert_eq!(answered(&mut prober, 20, &[]).0, Reading::Alive, "11 old");
    assert_eq!(answered(&mut prober, 21, &[]).0, Reading::Unknown, "12 old");
    // A clock error of tau = 1 lowers that limit to D * h - tau - jitter = 11, so 10 is the oldest ALIVE.
    wide.detect.tau = 1;
    let mut prober = probing_agent_bounded(50, &probing_placement(), &records, &[], wide);
    assert_eq!(answered(&mut prober, 9, &beat(1)).0, Reading::Alive);
    assert_eq!(answered(&mut prober, 19, &[]).0, Reading::Alive, "10 old");
    assert_eq!(answered(&mut prober, 20, &[]).0, Reading::Unknown, "11 old");
}

/// The prober's agent synced at `at` over the probing placement with `watch` bounds.
fn late_prober(at: u64, watch: WatchBounds) -> Agent {
    let records = [record(1, 11, Some(OWN))];
    let placement = probing_placement();
    let mut prober = Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (host(50), boot_of(host(50)), 500),
        watch,
        keys(host(50)),
        reporting(host(50), REPORT_US),
    )
    .unwrap();
    let synced = prober.turn(
        at,
        Inputs {
            sync: Some(Synced {
                records: &records,
                directory: &directory(1, &placement),
            }),
            clock: clock(at),
            ..Inputs::NONE
        },
    );
    assert!(synced.refused.is_empty(), "{:?}", synced.refused);
    prober
}

#[test]
fn a_prober_that_paused_or_received_the_last_heartbeat_later_answers_unknown() {
    let last = vec![sealed(&header(11, 1, 1), &[], 50)];
    // A pause: the last heartbeat arrives at 8, its window closes at 15, and the next turn is the request's at 41.
    // That turn closes the window unobserved, which leaves no empty window standing.
    let mut paused = late_prober(5, bounds());
    assert_eq!(answered(&mut paused, 8, &last).0, Reading::Alive);
    at(&mut paused, 15, &[]);
    assert_eq!(
        answered(&mut paused, 41, &[]),
        (Reading::Unknown, vec![]),
        "33 old"
    );
    // Skew inside the jitter bound: the observer receives the heartbeat at 8 and asks at 40; the prober, synced at
    // 2, receives it at 13, so one empty window stands at its close at 32.
    let mut skewed = late_prober(2, bounds());
    assert_eq!(answered(&mut skewed, 13, &last).0, Reading::Alive);
    for t in [22, 32] {
        at(&mut skewed, t, &[]);
    }
    assert_eq!(
        answered(&mut skewed, 41, &[]),
        (Reading::Unknown, vec![]),
        "28 old"
    );
    // D = 2: the observer receives the heartbeat at 9 and asks at 30; the prober, synced at 13, receives it at 14
    // and its close at 23 holds it, so no empty window stands at 31.
    let mut two = bounds();
    two.detect.d = 2;
    let mut skewed = late_prober(13, two);
    assert_eq!(answered(&mut skewed, 14, &last).0, Reading::Alive);
    at(&mut skewed, 23, &[]);
    assert_eq!(
        answered(&mut skewed, 31, &[]),
        (Reading::Unknown, vec![]),
        "17 old, past D * h - tau - jitter = 15"
    );
}

#[test]
fn a_prober_answers_unknown_once_it_hears_a_silent_suspect_again() {
    let mut prober = late_prober(0, bounds());
    for t in [10, 20, 30] {
        at(&mut prober, t, &[]);
    }
    assert_eq!(answered(&mut prober, 31, &[]).0, SILENT);
    let back = vec![sealed(&header(11, 1, 1), &[], 50)];
    assert_eq!(
        answered(&mut prober, 35, &back),
        (Reading::Unknown, vec![]),
        "the suspect's healthy heartbeat arrived at 35"
    );
}

fn asked_about_one_of_three_owners_heard_in_one_window_of_two() -> (Reading, Option<usize>) {
    let records = [
        record(1, 11, Some(OWN)),
        record(2, 12, Some(OWN)),
        record(3, 51, Some(OWN)),
    ];
    let mut prober = probing_agent_over(50, &probing_placement(), &records, &[]);
    let mut repair = None;
    for n in 1..=10 {
        let mut beats = vec![sealed(&header(OWN, 1, n), &[], 50)];
        if n >= 4 && n % 2 == 0 {
            beats.extend([11, 12, 51].map(|owner| sealed(&header(owner, 1, n), &[], 50)));
        }
        let heard = prober.turn(
            n * 10 - 5,
            Inputs {
                heartbeats: &slices(&beats),
                clock: clock(n * 10 - 5),
                ..Inputs::NONE
            },
        );
        assert!(heard.refused.is_empty(), "{:?}", heard.refused);
        repair = at(&mut prober, n * 10, &[]).repair;
    }
    let (reading, refused) = answered(&mut prober, 101, &[]);
    assert!(refused.is_empty(), "{refused:?}");
    (reading, repair.map(|repair| repair.suspects))
}

#[test]
fn a_prober_of_three_silent_suspects_heard_now_and_then_answers_unknown_past_their_return_span() {
    assert_eq!(
        asked_about_one_of_three_owners_heard_in_one_window_of_two(),
        (Reading::Unknown, Some(3)),
        "the owners are heard at 35, 55, 75 and 95, their return span of 50 ends at 85, and the request comes at 101"
    );
    let rule_off = crate::failover::detect::tests::planted(
        "returning-reads-dead",
        asked_about_one_of_three_owners_heard_in_one_window_of_two,
    );
    assert_eq!(rule_off, (Reading::Unknown, Some(3)));
}

#[test]
fn a_prober_whose_windows_trail_the_observers_answers_unknown_until_its_own_suspicion() {
    let mut observer = probing_agent(OWN);
    // The prober syncs at 5, so each of its windows closes 5 after the observer's.
    let mut prober = late_prober(5, bounds());
    let last = |to| sealed(&header(11, 1, 1), &[], to);
    // The suspect's last heartbeat reaches both hosts at 8.
    for (agent, to) in [(&mut observer, OWN), (&mut prober, 50)] {
        let out = agent.turn(
            8,
            Inputs {
                heartbeats: &[&last(to)],
                clock: clock(8),
                ..Inputs::NONE
            },
        );
        assert!(out.refused.is_empty(), "{:?}", out.refused);
    }
    for t in [10, 20, 30] {
        at(&mut observer, t, &[]);
        at(&mut prober, t + 5, &[]);
    }
    // The observer closes its third empty window at 40 and asks; the prober has closed two.
    let asked = |out: &Outputs| -> Vec<Vec<u8>> {
        (out.probes.iter())
            .filter(|(to, _)| *to == host(50))
            .map(|(_, bytes)| bytes.to_vec())
            .collect()
    };
    let replies = |turn: &Outputs| -> Vec<Vec<u8>> {
        (turn.probes.iter())
            .filter(|(to, bytes)| {
                *to == host(OWN)
                    && matches!(
                        probe::decode(bytes, host(OWN), |h| Some(probe_key(h))),
                        Ok((_, _, Message::Reply { .. }))
                    )
            })
            .map(|(_, bytes)| bytes.to_vec())
            .collect()
    };
    let reading = |reply: &[u8]| match probe::decode(reply, host(OWN), |h| Some(probe_key(h))) {
        Ok((_, _, Message::Reply { reading, .. })) => reading,
        decoded => panic!("not a reply: {decoded:?}"),
    };
    let first = at(&mut observer, 40, &[]);
    assert_eq!(observer.watch().census().suspected, 1);
    assert_eq!(prober.watch().liveness(host(11)), Some(Liveness::Alive));
    let early = replies(&at(&mut prober, 41, &asked(&first)));
    assert_eq!(
        early.iter().map(|reply| reading(reply)).collect::<Vec<_>>(),
        [Reading::Unknown],
        "the heartbeat behind the prober's ALIVE reading is 33 old"
    );
    let bound = at(&mut observer, 42, &early);
    assert!(bound.probes_refused.is_empty() && bound.refused.is_empty());
    assert_eq!(
        observer.watch().census().suspected,
        1,
        "the trailing prober's reply leaves the suspicion standing"
    );
    // The prober closes its third empty window at 45 and answers the observer's next round DEAD.
    at(&mut prober, 45, &[]);
    let second = at(&mut observer, 50, &[]);
    let late = replies(&at(&mut prober, 51, &asked(&second)));
    assert_eq!(
        late.iter().map(|reply| reading(reply)).collect::<Vec<_>>(),
        [SILENT]
    );
}

/// Prober 50 uses `trail` as its sync time and `watch` as its detector bounds. The observer and the prober admit
/// suspect 11's heartbeats at 18, 28 and 38, each reporting the suspect unhealthy, and tick at each of their window
/// closes. At 40 the observer closes its third declaring window and asks prober 50. Returns the readings of the
/// prober's replies at 41 and the observer's probe requests open after it admits them.
fn replies_about_an_unhealthy_suspect(trail: u64, watch: WatchBounds) -> (Vec<Reading>, usize) {
    use crate::failover::detect::{Failure, Suspicion};
    let mut observer = probing_agent(OWN);
    let mut prober = late_prober(trail, watch);
    for t in 1..40 {
        if t % H == 0 {
            at(&mut observer, t, &[]);
        }
        if t > trail && (t - trail).is_multiple_of(H) {
            at(&mut prober, t, &[]);
        }
        if t >= 18 && t % H == 8 {
            let beat = Header {
                healthy: false,
                ..header(11, 1, t / H)
            };
            for (agent, to) in [(&mut observer, OWN), (&mut prober, 50)] {
                let out = agent.turn(
                    t,
                    Inputs {
                        heartbeats: &[&sealed(&beat, &[], to)],
                        clock: clock(t),
                        ..Inputs::NONE
                    },
                );
                assert!(out.refused.is_empty(), "{:?}", out.refused);
            }
        }
    }
    let first = at(&mut observer, 40, &[]);
    assert!(
        matches!(
            observer.watch().liveness(host(11)),
            Some(Liveness::Dead(Suspicion {
                failure: Failure::Declared,
                ..
            }))
        ),
        "the close at 40 reads three declaring windows"
    );
    if trail.is_multiple_of(H) {
        at(&mut prober, 40, &[]);
    }
    let asked: Vec<Vec<u8>> = (first.probes.iter())
        .filter(|(to, _)| *to == host(50))
        .map(|(_, bytes)| bytes.to_vec())
        .collect();
    let turn = at(&mut prober, 41, &asked);
    let (replies, readings): (Vec<Vec<u8>>, Vec<Reading>) = (turn.probes.iter())
        .filter(|(to, _)| *to == host(OWN))
        .filter_map(
            |(_, bytes)| match probe::decode(bytes, host(OWN), |h| Some(probe_key(h))) {
                Ok((_, _, Message::Reply { reading, .. })) => Some((bytes.to_vec(), reading)),
                _ => None,
            },
        )
        .unzip();
    let bound = at(&mut observer, 42, &replies);
    assert!(bound.probes_refused.is_empty() && bound.refused.is_empty());
    (readings, observer.watch().probes().count())
}

/// A prober whose windows trail the observer's has closed two of the three declaring windows when the observer
/// asks, and a prober inside new-peer grace has closed three with its suspicion held back. Each answers UNKNOWN
/// about a suspect whose heartbeats report it unhealthy, and the observer's probe cycle stays open.
#[test]
fn a_prober_answers_unknown_while_the_suspects_heartbeats_report_it_unhealthy() {
    let mut graced = bounds();
    graced.detect.peer_grace = 100;
    let answers = [(5, bounds()), (0, graced)]
        .map(|(trail, watch)| replies_about_an_unhealthy_suspect(trail, watch));
    assert_eq!(
        answers,
        [(vec![Reading::Unknown], 1), (vec![Reading::Unknown], 1)],
        "the trailing prober, then the prober in grace"
    );
}

#[test]
fn a_sent_request_unanswered_past_its_vote_lifetime_takes_no_reply() {
    let (mut agent, out) = probing();
    let request = sent_request(&out, 50);
    let deadline = request.issued + agent.watch().reach() + H;
    let (mut kept, _) = probing();
    let last = at(
        &mut kept,
        deadline,
        &[answer(request, 50, host(OWN), SILENT)],
    );
    assert!(
        !last.probes_refused.contains(&ProbeError::Unrequested),
        "a reply at the binding's deadline is bound: {:?}",
        last.probes_refused
    );
    let late = at(
        &mut agent,
        deadline + 1,
        &[answer(request, 50, host(OWN), SILENT)],
    );
    assert_eq!(
        late.probes_refused,
        [ProbeError::Unrequested],
        "the first turn past the deadline refuses it"
    );
    assert!(
        late.refused.is_empty(),
        "the reply never reaches the detector: {:?}",
        late.refused
    );
}

#[test]
fn a_self_suspecting_prober_answers_unknown() {
    let records = [
        record(1, 11, Some(OWN)),
        record(2, 12, Some(OWN)),
        record(3, 51, Some(OWN)),
    ];
    let mut prober = probing_agent_over(50, &probing_placement(), &records, &[]);
    let mut repaired = false;
    for t in [10, 20, 30] {
        repaired |= at(&mut prober, t, &[]).repair.is_some();
    }
    assert!(repaired, "four silent peers make the prober suspect itself");
    assert!(prober.healthy(30));
    assert!(matches!(
        prober.watch().liveness(host(11)),
        Some(Liveness::Dead(_))
    ));
    let (_, out) = probing();
    let asked: Vec<_> = (out.probes.iter())
        .filter(|(to, _)| *to == host(50))
        .map(|(_, bytes)| bytes.to_vec())
        .collect();
    let answered = at(&mut prober, 31, &asked);
    let [(_, reply)] = answered.probes[..] else {
        panic!("one reply: {:?}", answered.probes);
    };
    let decoded = probe::decode(&reply, host(OWN), |h| Some(probe_key(h))).unwrap();
    assert!(
        matches!(
            decoded.2,
            Message::Reply {
                reading: Reading::Unknown,
                ..
            }
        ),
        "{decoded:?}"
    );
}

#[test]
fn a_prober_stays_degraded_until_a_tick_at_or_after_its_self_suspicion_deadline() {
    let records = [
        record(1, 11, Some(OWN)),
        record(2, 12, Some(OWN)),
        record(3, 51, Some(OWN)),
    ];
    let mut prober = probing_agent_over(50, &probing_placement(), &records, &[]);
    for t in [10, 20] {
        at(&mut prober, t, &[]);
    }
    // The tick of the windows due at 30 runs at 31, so the dwell of 20 ends at 51, between two ticks.
    let until = |out: &Outputs| out.repair.map(|repair| repair.until);
    assert_eq!(until(&at(&mut prober, 31, &[])), Some(51));
    // A sync leaves two suspects, the owner 11 and the standby, below the threshold of three.
    let out = prober.turn(
        32,
        Inputs {
            sync: Some(Synced {
                records: &records[..1],
                directory: &directory(1, &probing_placement()),
            }),
            clock: clock(32),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    for t in [40, 50] {
        assert_eq!(until(&at(&mut prober, t, &[])), Some(51), "{t}");
    }
    assert_eq!(
        answered(&mut prober, 52, &[]),
        (Reading::Unknown, vec![]),
        "the deadline of 51 has passed and the last tick ran at 50"
    );
    assert_eq!(until(&at(&mut prober, 60, &[])), None);
    assert_eq!(answered(&mut prober, 61, &[]), (SILENT, vec![]));
}

#[test]
fn a_reply_to_a_request_of_an_earlier_boot_never_binds() {
    let records = [record(1, 11, Some(OWN))];
    let placement = probing_placement();
    let booted = |boot: [u8; 16]| {
        let mut agent = Agent::new(
            (&HostGate::qualified(), &Source::INITIAL),
            (host(OWN), boot, 500),
            bounds(),
            keys(host(OWN)),
            reporting(host(OWN), REPORT_US),
        )
        .unwrap();
        let sync = Synced {
            records: &records,
            directory: &directory(1, &placement),
        };
        let synced = Inputs {
            sync: Some(sync),
            clock: clock(0),
            ..Inputs::NONE
        };
        agent.turn(0, synced);
        let mut out = Outputs::default();
        for t in [10, 20, 30] {
            out = at(&mut agent, t, &[]);
        }
        (agent, out)
    };
    let (_, earlier) = booted([0xE1; 16]);
    let (mut agent, current) = booted(BOOT);
    let request = sent_request(&current, 50);
    let reply = Message::Reply {
        request,
        reading: SILENT,
    };
    let sealed =
        |boot| probe::encode(&reply, boot, host(50), host(OWN), &probe_key(host(50))).to_vec();
    let (_, old_boot, old_request) = probe::decode(
        &earlier
            .probes
            .iter()
            .find(|(to, _)| *to == host(50))
            .unwrap()
            .1,
        host(50),
        |h| Some(probe_key(h)),
    )
    .unwrap();
    assert_eq!(
        old_request,
        Message::Request(request),
        "both boots ask the same request"
    );
    let before = agent.watch().snapshot();
    let stale = at(&mut agent, 31, &[sealed(old_boot)]);
    assert_eq!(stale.probes_refused, [ProbeError::Unrequested]);
    assert_eq!(agent.watch().snapshot(), before);
    let bound = at(&mut agent, 32, &[sealed(BOOT)]);
    assert!(bound.probes_refused.is_empty() && bound.refused.is_empty());
    assert_ne!(agent.watch().snapshot(), before);
}

#[test]
fn an_entry_naming_another_volume_or_shard_is_left_out_and_counted_missing() {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let foreign = Status {
        entry: Some(VolumeEntry {
            volume: volume(9),
            ..reporting_status(2).entry.unwrap()
        }),
        ..reporting_status(2)
    };
    let mut agent = synced(&records, &[reporting_status(1), foreign]);
    let out = at(&mut agent, REPORT_US, &[]);
    let report = Reader::default()
        .accept(out.report.as_ref().unwrap(), reader_key)
        .unwrap();
    let shards: Vec<_> = report.entries.iter().map(|e| e.shard.get()).collect();
    assert_eq!(
        shards,
        [1],
        "the entry naming vol-09 for shard 2 is left out"
    );
    assert_eq!(report.host.entries_refused, Some(1));
    assert_eq!(
        report.host.producer_missing,
        Members::Known { used: 1, limit: 2 }
    );
}

#[test]
fn a_parked_owners_report_keeps_its_last_entry_with_the_flip_flag_and_exit_label() {
    let records = [record(1, OWN, Some(11))];
    let serving = reporting_status(1);
    let last = Status {
        entry: serving.entry.map(|entry| VolumeEntry {
            flip: true,
            serving: Some(State::Withdrawn),
            ..entry
        }),
        ..serving
    };
    let parked = last.parked(&Exit::Retire(Target::of(&records[0])));
    assert_eq!((parked.tenure, parked.entry), (None, last.entry));
    let mut agent = synced(&records, &[parked]);
    let out = at(&mut agent, REPORT_US, &[]);
    let report = Reader::default()
        .accept(out.report.as_ref().unwrap(), reader_key)
        .unwrap();
    let entries: Vec<_> = (report.entries.iter())
        .map(|e| (e.shard.get(), e.flip, e.phase, e.ended))
        .collect();
    assert_eq!(
        entries,
        [(1, true, Some(Phase::Parked), Some(Ended::Retire))],
        "the reconciler reads the retirement request from the parked owner's entry"
    );
    assert_eq!(
        report.host.producer_missing,
        Members::Known { used: 0, limit: 1 }
    );
}

/// The rollout gate's decision on a move of the host `record` names standby, over the rollout fixture's view of
/// the record's two hosts and its shard, in which the owner's fresh report is `report`.
fn standby_s_move(record: &ShardRecord, report: &HostReport) -> Decision {
    let standby = record.standby.unwrap();
    let mut world = World::new();
    let hosted = world.hosts[&host(1)].clone();
    world.hosts = [record.owner, standby]
        .map(|at| (at, hosted.clone()))
        .into();
    world.records.clear();
    world.entries.clear();
    world.states.clear();
    world.put(*record);
    let mut view = world.observation();
    let owner = (view.hosts.iter_mut()).find(|fact| fact.host == record.owner);
    owner.unwrap().report = Some(report);
    let id = MoveId::new([1; 16]);
    let command = Command::HostMove { host: standby, id };
    gate_tests::gate().tick(&view, vec![command]).decisions[0]
}

/// A park keeps the entry of the tenure that ended, and a tenure that ends while its authority still serves leaves
/// that entry serving. The agent seals it with the phase `Parked`. The rollout gate, handed the report as its
/// reader decodes it, refuses a move of the standby's host with the owner not serving: the parked owner has
/// stopped its devices, and the move would take the shard's standby down beside it. The same status ahead of the
/// park, with the phase `Serving`, is the control: on its report the gate accepts the move. Each decoded entry is
/// the owner's entry ahead of the park whole, with the status's phase and end label alone laid over it, so the
/// refused entry holds the role and the tenure the gate finds it by, and the refusal is of its service.
#[test]
fn a_parked_owners_kept_serving_entry_refuses_a_move_of_its_standby_s_host() {
    let records = [record(1, OWN, Some(11))];
    let last = reporting_status(1);
    let serving = Status {
        entry: last.entry.map(|entry| VolumeEntry {
            serving: Some(State::Serving),
            ..entry
        }),
        ..last
    };
    let kept = serving
        .entry
        .expect("the serving status holds the owner's entry");
    let parked = serving.parked(&Exit::Retired);
    let decisions = [serving, parked].map(|status| {
        let mut agent = synced(&records, &[status]);
        let out = at(&mut agent, REPORT_US, &[]);
        let report = Reader::default()
            .accept(out.report.as_ref().unwrap(), reader_key)
            .unwrap();
        let sealed = VolumeEntry {
            phase: Some(status.phase),
            ended: status.ended,
            ..kept
        };
        assert_eq!(report.entries, [sealed]);
        standby_s_move(&records[0], &report)
    });
    assert_eq!(
        decisions,
        [
            Decision::Accepted,
            Decision::Refused(Reason::OwnerNotServing)
        ]
    );
}

#[test]
fn a_report_before_any_accepted_sync_reads_its_producer_gauge_unavailable_and_a_held_host_unhealthy()
 {
    let mut agent = agent();
    let out = at(&mut agent, 0, &[]);
    let early = Reader::default()
        .accept(out.report.as_ref().unwrap(), reader_key)
        .unwrap();
    assert_eq!(early.host.producer_missing, Members::Unavailable);
    let held = [status(1, Phase::Held)];
    let mut agent = synced(&[record(1, OWN, Some(11))], &held);
    let out = at(&mut agent, REPORT_US, &[]);
    let report = Reader::default()
        .accept(out.report.as_ref().unwrap(), reader_key)
        .unwrap();
    assert_eq!(report.host.health, Some(Health::Unhealthy));
}

#[test]
fn a_degraded_prober_still_relays_an_alive_reading() {
    let records = [record(1, 11, Some(OWN)), record(2, 50, Some(11))];
    let held = [status(2, Phase::Held)];
    let mut prober = probing_agent_over(50, &probing_placement(), &records, &held);
    for (sequence, t) in [10, 20, 30].into_iter().enumerate() {
        let beat = sealed(&header(11, 1, sequence as u64 + 1), &[], 50);
        prober.turn(
            t,
            Inputs {
                heartbeats: &[&beat],
                clock: clock(t),
                ..Inputs::NONE
            },
        );
    }
    assert!(!prober.healthy(30));
    assert_eq!(prober.watch().liveness(host(11)), Some(Liveness::Alive));
    let (_, out) = probing();
    let asked: Vec<_> = (out.probes.iter())
        .filter(|(to, _)| *to == host(50))
        .map(|(_, bytes)| bytes.to_vec())
        .collect();
    let answered = at(&mut prober, 31, &asked);
    let [(_, reply)] = answered.probes[..] else {
        panic!("one reply: {:?}", answered.probes);
    };
    let decoded = probe::decode(&reply, host(OWN), |h| Some(probe_key(h))).unwrap();
    assert!(
        matches!(
            decoded.2,
            Message::Reply {
                reading: Reading::Alive,
                ..
            }
        ),
        "{decoded:?}"
    );
}

#[test]
fn a_sync_that_moves_a_prober_drops_its_binding() {
    let (mut agent, out) = probing();
    let request = sent_request(&out, 50);
    let records = [record(1, 11, Some(OWN))];
    let moved: Vec<_> = (probing_placement().into_iter())
        .map(|(h, p)| (h, if h == host(50) { Partition(60) } else { p }))
        .collect();
    let synced = agent.turn(
        31,
        Inputs {
            sync: Some(Synced {
                records: &records,
                directory: &directory(2, &moved),
            }),
            clock: clock(31),
            ..Inputs::NONE
        },
    );
    assert!(synced.refused.is_empty(), "{:?}", synced.refused);
    let late = at(&mut agent, 32, &[answer(request, 50, host(OWN), SILENT)]);
    assert_eq!(late.probes_refused, [ProbeError::Unrequested]);
}

/// A sync that leaves a prober in its partition keeps the binding of the request sent to it before the sync, so
/// the prober's DEAD reply reaches the detector.
#[test]
fn a_sync_that_keeps_a_probers_partition_keeps_its_binding() {
    let (mut agent, out) = probing();
    let request = sent_request(&out, 50);
    let records = [record(1, 11, Some(OWN))];
    let placement = probing_placement();
    let synced = agent.turn(
        31,
        Inputs {
            sync: Some(Synced {
                records: &records,
                directory: &directory(1, &placement),
            }),
            clock: clock(31),
            ..Inputs::NONE
        },
    );
    assert!(synced.refused.is_empty(), "{:?}", synced.refused);
    let before = agent.watch().snapshot();
    let late = at(&mut agent, 32, &[answer(request, 50, host(OWN), SILENT)]);
    assert!(
        late.probes_refused.is_empty() && late.refused.is_empty(),
        "{:?} {:?}",
        late.probes_refused,
        late.refused
    );
    assert_ne!(
        agent.watch().snapshot(),
        before,
        "the detector took the vote"
    );
}

#[test]
fn a_moved_probers_alive_reply_still_vetoes() {
    let (mut agent, out) = probing();
    let request = sent_request(&out, 50);
    let records = [record(1, 11, Some(OWN))];
    let moved: Vec<_> = (probing_placement().into_iter())
        .map(|(h, p)| (h, if h == host(50) { Partition(60) } else { p }))
        .collect();
    let synced = agent.turn(
        31,
        Inputs {
            sync: Some(Synced {
                records: &records,
                directory: &directory(2, &moved),
            }),
            clock: clock(31),
            ..Inputs::NONE
        },
    );
    assert!(synced.refused.is_empty(), "{:?}", synced.refused);
    assert_eq!(agent.watch().census().suspected, 1);
    let veto = at(
        &mut agent,
        32,
        &[answer(request, 50, host(OWN), Reading::Alive)],
    );
    assert!(
        veto.probes_refused.is_empty() && veto.refused.is_empty(),
        "{:?} {:?}",
        veto.probes_refused,
        veto.refused
    );
    assert_eq!(agent.watch().census().suspected, 0, "the veto arrived");
}

#[test]
fn the_detector_refuses_the_alive_reply_of_a_prober_a_sync_unplaced_or_moved_beside_the_suspect() {
    // `None` removes prober 50 from the placement; partition 1 is suspect 11's.
    for moved_to in [None, Some(Partition(1))] {
        let (mut agent, out) = probing();
        let request = sent_request(&out, 50);
        let records = [record(1, 11, Some(OWN))];
        let placement: Vec<_> = (probing_placement().into_iter())
            .filter_map(|(h, p)| match (h == host(50), moved_to) {
                (false, _) => Some((h, p)),
                (true, to) => to.map(|to| (h, to)),
            })
            .collect();
        let elsewhere: &[Host] = match moved_to {
            None => &[host(50)],
            Some(_) => &[],
        };
        let listed = directory_keyed(2, (&placement, elsewhere), host_key, host_key);
        let synced = agent.turn(
            31,
            Inputs {
                sync: Some(Synced {
                    records: &records,
                    directory: &listed,
                }),
                clock: clock(31),
                ..Inputs::NONE
            },
        );
        assert!(synced.refused.is_empty(), "{:?}", synced.refused);
        let late = at(
            &mut agent,
            32,
            &[answer(request, 50, host(OWN), Reading::Alive)],
        );
        assert!(
            late.probes_refused.is_empty(),
            "{moved_to:?}: the binding passes ALIVE: {:?}",
            late.probes_refused
        );
        assert_eq!(late.refused, [WatchRefusal::Prober], "{moved_to:?}");
        assert_eq!(
            agent.watch().census().suspected,
            1,
            "{moved_to:?}: the detector takes no veto from a prober outside its eligible placement"
        );
    }
}

#[test]
fn successive_requests_ask_every_partition_when_more_than_max_probers_are_placed() {
    let mut placement = vec![(host(OWN), Partition(9)), (host(11), Partition(1))];
    placement.extend((40..=49).map(|h| (host(h), Partition(h as u32))));
    let records = [record(1, 11, Some(OWN))];
    let mut agent = probing_agent_over(OWN, &placement, &records, &[]);
    let mut asked = std::collections::BTreeSet::new();
    let mut rounds = 0;
    for t in (10..=60).step_by(10) {
        let out = at(&mut agent, t, &[]);
        if !out.probes.is_empty() {
            rounds += 1;
            assert!(out.probes.len() <= 8, "{:?}", out.probes);
        }
        asked.extend(out.probes.iter().map(|(to, _)| to.get()));
    }
    assert!(rounds >= 2, "two requests or more: {rounds}");
    assert_eq!(
        asked.into_iter().collect::<Vec<_>>(),
        (40..=49).collect::<Vec<_>>(),
        "ten partitions, eight a request: successive requests cover all ten"
    );
}

#[test]
fn requests_beside_two_kept_probers_still_ask_every_other_host() {
    let mut placement = vec![(host(OWN), Partition(9)), (host(11), Partition(1))];
    placement.extend((40..56).map(|h| (host(h), Partition(h as u32 / 2))));
    let records = [record(1, 11, Some(OWN))];
    let mut watch = bounds();
    watch.detect.hosts = 64;
    let mut agent = probing_agent_bounded(OWN, &placement, &records, &[], watch);
    let mut beside = std::collections::BTreeSet::new();
    let mut replies = Vec::new();
    for now in (10..=110).step_by(10) {
        let out = at(&mut agent, now, &replies);
        let asked = asked_by(&out);
        let kept = [40, 42].into_iter().filter(|prober| asked.contains(prober));
        replies = kept
            .map(|prober| answer(sent_request(&out, prober), prober, host(OWN), SILENT))
            .collect();
        if now >= 50 {
            assert_eq!(
                replies.len(),
                2,
                "hosts 40 and 42 keep their places at {now}"
            );
            beside.extend(asked);
        }
    }
    assert_eq!(
        beside.into_iter().collect::<Vec<_>>(),
        (40..56).collect::<Vec<_>>(),
        "eight partitions of two hosts, six places a request beside the two kept: the requests from 50 on, \
         behind the DEAD answers of hosts 40 and 42 to the request of 40, cover every host"
    );
}

#[test]
fn requests_at_a_quorum_of_max_probers_keep_seven_places_and_rotate_the_eighth() {
    let mut placement = vec![(host(OWN), Partition(9)), (host(11), Partition(1))];
    placement.extend((20..36).map(|h| (host(h), Partition(h as u32))));
    let records = [record(1, 11, Some(OWN))];
    let mut watch = bounds();
    watch.detect.hosts = 64;
    watch.arbiter.k = MAX_PROBERS;
    type Row = (&'static str, Option<u64>, u64, [u64; 7], &'static [u64]);
    let rows: [Row; 2] = [
        (
            "hosts 20 to 27 answer each request they receive DEAD, so a request leaves every window from 30 on: \
             hosts 20 to 26 keep a place, and the eighth place asks host 27 for the counts 1 to 7 and hosts 28 \
             to 35 for the counts 8 to 15, which are the requests of 110 to 180",
            None,
            180,
            [20, 21, 22, 23, 24, 25, 26],
            &[27, 28, 29, 30, 31, 32, 33, 34, 35],
        ),
        (
            "host 27 answers ALIVE behind the DEAD answers of hosts 20 to 26, so each cycle is vetoed and a \
             request leaves every third window: host 27 keeps the ALIVE place and hosts 20 to 25 the six DEAD \
             places beside it, and the eighth place asks host 26 for the counts 1 to 6 and hosts 28 to 35 for \
             the counts 7 to 15, which are the requests of 240 to 480",
            Some(27),
            480,
            [20, 21, 22, 23, 24, 25, 27],
            &[26, 28, 29, 30, 31, 32, 33, 34, 35],
        ),
    ];
    for (name, alive, until, kept, rotating) in rows {
        let mut agent = probing_agent_bounded(OWN, &placement, &records, &[], watch);
        let mut eighth = std::collections::BTreeSet::new();
        let mut replies = Vec::new();
        for now in (10..=until).step_by(10) {
            let out = at(&mut agent, now, &replies);
            let asked = asked_by(&out);
            let mut answering: Vec<u64> = (asked.iter().copied())
                .filter(|prober| (20..28).contains(prober))
                .collect();
            answering.sort_by_key(|&prober| Some(prober) == alive);
            replies = (answering.into_iter())
                .map(|prober| {
                    let reading = match Some(prober) == alive {
                        true => Reading::Alive,
                        false => SILENT,
                    };
                    answer(sent_request(&out, prober), prober, host(OWN), reading)
                })
                .collect();
            if now > 30 && !asked.is_empty() {
                let other: Vec<u64> = (asked.iter().copied())
                    .filter(|prober| !kept.contains(prober))
                    .collect();
                assert_eq!(
                    (asked.len(), other.len()),
                    (MAX_PROBERS, 1),
                    "the kept places at {now}: {asked:?}"
                );
                eighth.extend(other);
            }
        }
        assert_eq!(
            eighth.into_iter().collect::<Vec<u64>>(),
            rotating,
            "sixteen partitions of one host under a quorum of MAX_PROBERS, where the eighth place's window \
             moves by one group a request, so the request with count n asks the first host from group n % 16 \
             on that keeps no place: {name}"
        );
    }
}

#[test]
fn a_quorum_of_max_probers_is_gathered_behind_eight_declared_answers_to_a_silent_suspicion() {
    let mut placement = vec![(host(OWN), Partition(9)), (host(11), Partition(1))];
    placement.extend((20..36).map(|h| (host(h), Partition(h as u32))));
    let records = [record(1, 11, Some(OWN))];
    let mut watch = bounds();
    watch.detect.hosts = 64;
    watch.arbiter.k = MAX_PROBERS;
    let standby = [status(1, Phase::Standby)];
    let mut agent = probing_agent_bounded(OWN, &placement, &records, &standby, watch);
    let reading = |prober| Some(if prober < 28 { DECLARED } else { SILENT });
    assert_eq!(
        nominated_by(&mut agent, reading, 90),
        Some(50),
        "sixteen partitions of one host under a quorum of MAX_PROBERS, hosts 20 to 27 answering declared and \
         hosts 28 to 35 silent: the request of 30 asks hosts 20 to 27, whose eight declared votes fill the \
         suspect's vote places and keep no place; the request of 40 asks hosts 28 to 35, whose eight silent \
         answers take those places one for one, and the tick of 50 counts them"
    );
}

#[test]
fn two_suspects_probed_in_the_same_windows_each_ask_every_partition() {
    // A request covers at most eight partitions, so each silent suspect needs at least two requests to reach all
    // nine.
    let records = [record(1, 11, Some(OWN)), record(2, 12, Some(OWN))];
    let mut agent = probing_agent_over(OWN, &probing_placement(), &records, &[]);
    let mut asked = [11, 12].map(|suspect| (suspect, std::collections::BTreeSet::new()));
    for t in (10..=120).step_by(10) {
        let out = at(&mut agent, t, &[]);
        for (to, bytes) in &out.probes {
            let decoded = probe::decode(bytes, *to, |h| Some(probe_key(h))).unwrap();
            let Message::Request(request) = decoded.2 else {
                panic!("the observer answers no request here: {decoded:?}");
            };
            let (_, probers) = (asked.iter_mut())
                .find(|(suspect, _)| host(*suspect) == request.suspect)
                .expect("a request about suspect 11 or 12");
            probers.insert(to.get());
        }
    }
    for (suspect, probers) in asked {
        assert_eq!(
            probers.into_iter().collect::<Vec<_>>(),
            (50..=58).collect::<Vec<_>>(),
            "successive requests about suspect {suspect} cover all nine partitions"
        );
    }
}

fn sparse_placement(partitions: u64) -> Vec<(Host, Partition)> {
    let mut placement = vec![(host(OWN), Partition(9)), (host(11), Partition(1))];
    for p in 2..2 + partitions {
        placement.extend((0..16).map(|at| (host(20 * p + at), Partition(p as u32))));
    }
    placement
}

fn wide(rounds: u32) -> WatchBounds {
    let mut watch = bounds();
    watch.detect.hosts = 64;
    watch.arbiter.rounds = rounds;
    watch
}

fn standby_over(
    placement: &[(Host, Partition)],
    retired: &[u64],
    (owner, watch): (u64, WatchBounds),
) -> Agent {
    let records = [record(1, owner, Some(OWN))];
    let mut agent = Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (host(OWN), BOOT, 500),
        watch,
        keys(host(OWN)),
        reporting(host(OWN), REPORT_US),
    )
    .unwrap();
    let out = agent.turn(
        0,
        Inputs {
            statuses: &[status(1, Phase::Standby)],
            sync: Some(Synced {
                records: &records,
                directory: &directory_stated(1, (placement, &[]), retired, host_key, host_key),
            }),
            clock: clock(0),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    agent
}

fn asked_by(out: &Outputs) -> Vec<u64> {
    let requests = out.probes.iter().filter(|(_, bytes)| bytes[2] != ASK);
    let mut to: Vec<u64> = requests.map(|(prober, _)| prober.get()).collect();
    to.sort_unstable();
    to
}

fn nominated_by(
    agent: &mut Agent,
    reading: impl Fn(u64) -> Option<Reading>,
    until: u64,
) -> Option<u64> {
    nominated_beside(agent, reading, &[], until)
}

fn nominated_beside(
    agent: &mut Agent,
    reading: impl Fn(u64) -> Option<Reading>,
    beating: &[u64],
    until: u64,
) -> Option<u64> {
    let mut replies = Vec::new();
    for now in (10..=until).step_by(10) {
        let beats: Vec<Vec<u8>> = (beating.iter())
            .map(|&sender| sealed(&header(sender, 7, now), &[], OWN))
            .collect();
        let out = agent.turn(
            now,
            Inputs {
                heartbeats: &slices(&beats),
                probes: &slices(&replies),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        if !nominations(&out).is_empty() {
            return Some(now);
        }
        let read = |prober: u64| Some((prober, reading(prober)?));
        replies = (asked_by(&out).into_iter().filter_map(read))
            .map(|(prober, reading)| answer(sent_request(&out, prober), prober, host(OWN), reading))
            .collect();
    }
    None
}

#[test]
fn a_lost_owner_is_nominated_once_the_rotation_has_asked_an_answering_prober_in_each_of_two_partitions()
 {
    // Requests about the silent owner leave at 30, 40 and 50 and then three every five windows: a cycle with no
    // quorum spends three rounds, its judging window and one UNKNOWN window. Without a kept prober, host 1's
    // request `n` asks four consecutive places per partition, starting at `(n + 1) % 16` and wrapping at 16, so
    // the sixteen requests through 280 ask every host. A prober keeps a place from its first DEAD answer. Both
    // probers answer the same request by 280, so the next tick nominates the owner by 290 for every pair of
    // places among the 30 silent hosts.
    let nominated_at = |a: u64, b: u64| {
        let mut agent = standby_over(&sparse_placement(2), &[], (11, wide(3)));
        let silent = |prober| [40 + a, 60 + b].contains(&prober).then_some(SILENT);
        nominated_by(&mut agent, silent, 290)
    };
    for (a, b) in (0..16).flat_map(|a| (0..16).map(move |b| (a, b))) {
        assert!(nominated_at(a, b).is_some(), "places {a} and {b}");
        let mut agent = standby_over(&sparse_placement(2), &[], (11, wide(3)));
        let probers = [40 + a, 60 + b];
        let silent = |prober| probers.contains(&prober).then_some(SILENT);
        assert_eq!(
            nominated_beside(&mut agent, silent, &probers, 40),
            Some(40),
            "places {a} and {b}: the two probers' heartbeats of each window rank them ahead of the 30 silent \
             hosts, so the request of 30 asks both"
        );
    }
    let mut agent = standby_over(&sparse_placement(2), &[], (11, wide(3)));
    assert_eq!(nominated_beside(&mut agent, |_| None, &[50, 70], 20), None);
    let beats = [50, 70].map(|sender| sealed(&header(sender, 7, 30), &[], OWN));
    let first = agent.turn(
        30,
        Inputs {
            heartbeats: &slices(&beats),
            clock: clock(30),
            ..Inputs::NONE
        },
    );
    assert_eq!(
        asked_by(&first),
        [41, 42, 43, 50, 61, 62, 63, 70],
        "hosts 50 and 70 sent a heartbeat in each window: the request asks them and, behind them, the three \
         silent hosts of each partition that the rotation has reached"
    );
    assert_eq!(
        nominated_at(1, 4),
        Some(40),
        "the request of 30 asks places 1 to 4"
    );
    assert_eq!(
        nominated_at(0, 8),
        Some(240),
        "place 8 answers the fifth request, of 90, and holds its place beside place 0 in the thirteenth, of 230"
    );
    let apart: Vec<(Host, Partition)> = (1..=11).map(|h| (host(h), Partition(h as u32))).collect();
    for (a, b) in (3..=11).flat_map(|a| (a + 1..=11).map(move |b| (a, b))) {
        let mut agent = standby_over(&apart, &[], (2, wide(1)));
        let silent = |prober| [a, b].contains(&prober).then_some(SILENT);
        assert!(
            nominated_by(&mut agent, silent, 70).is_some(),
            "hosts {a} and {b}: nine prober partitions of one host and eight places, so the request of 30 asks \
             hosts 3 to 10 and the next, of 60 under one round, asks host 11 beside a prober kept from the first"
        );
    }
}

#[test]
fn an_owner_that_one_prober_hears_is_nominated_by_no_cycle_that_passes_that_prober() {
    let answers = |prober| match prober {
        41 => Some(Reading::Alive),
        42 | 62 => Some(SILENT),
        _ => None,
    };
    let mut agent = standby_over(&sparse_placement(2), &[], (11, wide(3)));
    assert_eq!(
        nominated_by(&mut agent, answers, 400),
        None,
        "host 41 answers ALIVE to the request of 30 and leads each later request, so each cycle is vetoed, \
         though hosts 42 and 62 answer DEAD and the rotation's own places pass host 41 from the second request on"
    );
    let mut agent = standby_over(&sparse_placement(2), &[], (11, wide(3)));
    assert_eq!(
        nominated_by(
            &mut agent,
            |prober| answers(prober).filter(|_| prober != 41),
            400
        ),
        Some(40),
        "the control: with host 41 silent the two DEAD votes nominate"
    );
}

#[test]
fn a_silent_vote_takes_the_place_of_a_declared_vote_under_a_silent_suspicion() {
    let mut apart = vec![(host(OWN), Partition(9)), (host(11), Partition(1))];
    apart.extend((20..36).map(|h| (host(h), Partition(h as u32))));
    type Row = (&'static str, std::ops::RangeInclusive<u64>, bool, u64);
    let rows: [Row; 3] = [
        ("hosts 20 to 26 answer declared", 20..=26, false, 50),
        ("hosts 29 to 35 answer declared", 29..=35, false, 40),
        (
            "hosts 20 to 26 answer declared and all sixteen send heartbeats",
            20..=26,
            true,
            50,
        ),
    ];
    for (name, declared, beating, at) in rows {
        let answers = |prober: u64| match declared.contains(&prober) {
            true => Some(DECLARED),
            false => Some(SILENT),
        };
        let beats: Vec<u64> = (20..36).filter(|_| beating).collect();
        let mut agent = standby_over(&apart, &[], (11, wide(3)));
        assert_eq!(
            nominated_beside(&mut agent, answers, &beats, 200),
            Some(at),
            "{name}: sixteen partitions of one host, eight places a request and eight votes a suspect. The \
             request of 30 asks hosts 20 to 27. A declared vote confirms no silent suspicion: where seven of \
             the eight answer declared, the silent votes of the request of 40 take the declared votes' places \
             and the tick of 50 nominates, and where all eight answer silent the tick of 40 nominates"
        );
    }
}

#[test]
fn a_prober_keeps_a_place_for_its_dead_answer_to_the_last_request_and_retired_hosts_rank_behind() {
    use Reading::{Alive, Unknown};
    type Row = (
        &'static str,
        u64,
        &'static [&'static [(u64, Reading)]],
        [u64; 8],
    );
    let rotation = [42, 43, 44, 45, 62, 63, 64, 65];
    let rows: [Row; 10] = [
        ("no answer", 2, &[&[]], rotation),
        ("an UNKNOWN answer", 2, &[&[(41, Unknown)]], rotation),
        (
            "an ALIVE answer",
            2,
            &[&[(41, Alive)]],
            [41, 42, 43, 44, 45, 62, 63, 64],
        ),
        (
            "an ALIVE answer and then none",
            2,
            &[&[(41, Alive)], &[]],
            [43, 44, 45, 46, 63, 64, 65, 66],
        ),
        (
            "a DEAD answer that reads declared beside the silent suspicion",
            2,
            &[&[(41, DECLARED)]],
            rotation,
        ),
        (
            "a DEAD answer",
            2,
            &[&[(41, SILENT)]],
            [41, 42, 43, 44, 45, 62, 63, 64],
        ),
        (
            "two DEAD answers of one partition",
            2,
            &[&[(41, SILENT), (42, SILENT)], &[(41, SILENT), (42, SILENT)]],
            [41, 43, 44, 45, 46, 63, 64, 65],
        ),
        (
            "a DEAD answer and then none",
            2,
            &[&[(41, SILENT)], &[]],
            [43, 44, 45, 46, 63, 64, 65, 66],
        ),
        (
            "a DEAD answerer that a sync moves beside the suspect",
            2,
            &[&[(41, SILENT)]],
            [43, 44, 45, 46, 62, 63, 64, 65],
        ),
        (
            "DEAD answers of three partitions under a quorum of two",
            3,
            &[&[(41, SILENT), (61, SILENT), (81, SILENT)]],
            [41, 42, 43, 61, 62, 63, 82, 83],
        ),
    ];
    for (name, partitions, answers, expected) in rows {
        let mut agent = standby_over(&sparse_placement(partitions), &[], (11, wide(3)));
        let mut now = 0;
        let mut request = |agent: &mut Agent| loop {
            now += 10;
            let out = at(agent, now, &[]);
            assert!(now <= 100, "{name}: a request leaves inside ten windows");
            if !out.probes.is_empty() {
                return (now, out);
            }
        };
        let (mut sent_at, mut sent) = request(&mut agent);
        for answers in answers {
            let replies: Vec<Vec<u8>> = (answers.iter())
                .map(|&(prober, reading)| {
                    answer(sent_request(&sent, prober), prober, host(OWN), reading)
                })
                .collect();
            let taken = at(&mut agent, sent_at + 1, &replies);
            assert!(
                taken.refused.is_empty() && taken.probes_refused.is_empty(),
                "{name}"
            );
            if name.contains("sync") {
                let beside: Vec<_> = (sparse_placement(partitions).into_iter())
                    .map(|(h, p)| (h, if h == host(41) { Partition(1) } else { p }))
                    .collect();
                let moved = agent.turn(
                    sent_at + 2,
                    Inputs {
                        sync: Some(Synced {
                            records: &[record(1, 11, Some(OWN))],
                            directory: &directory(2, &beside),
                        }),
                        clock: clock(sent_at + 2),
                        ..Inputs::NONE
                    },
                );
                assert!(moved.refused.is_empty(), "{name}: {:?}", moved.refused);
            }
            (sent_at, sent) = request(&mut agent);
        }
        assert_eq!(
            asked_by(&sent),
            expected,
            "{name}: with no prober kept, host 1's request n asks four places of each partition from place \
             (n + 1) % 16 on, one per partition before a second of any, and a kept prober takes the last of them"
        );
    }
    let mut apart = vec![(host(OWN), Partition(9)), (host(11), Partition(1))];
    apart.extend((100..148).map(|h| (host(h), Partition(h as u32))));
    let listed = |retired: &[u64]| directory_stated(1, (&apart, &[]), retired, host_key, host_key);
    let retired: Vec<u64> = (100..148).filter(|h| *h != 120).collect();
    let mut agent = standby_over(&apart, &retired, (11, bounds()));
    let mut records = vec![record(1, 11, Some(OWN))];
    records.extend([2, 3].map(|shard| record(shard, 98 + u64::from(shard), None)));
    for now in [10, 20] {
        at(&mut agent, now, &[]);
    }
    let again = agent.turn(
        21,
        Inputs {
            sync: Some(Synced {
                records: &records,
                directory: &listed(&retired[..46]),
            }),
            clock: clock(21),
            ..Inputs::NONE
        },
    );
    assert!(again.refused.is_empty(), "{:?}", again.refused);
    let placed: Vec<u64> = (agent.watch().placement().iter())
        .map(|(host, _)| host.get())
        .collect();
    assert_eq!(
        placed,
        [OWN, 11, 100, 101, 120, 147],
        "50 listed hosts under a bound of 12: the 44 retired hosts that no record names take no place, the \
         owners 100 and 101 of shards 2 and 3 keep theirs, and host 147 takes one with the second directory of \
         version 1, which lists it active"
    );
    let asked = at(&mut agent, 30, &[]);
    let order: Vec<u64> = asked.probes.iter().map(|(to, _)| to.get()).collect();
    assert_eq!(
        order,
        [120, 147, 100, 101],
        "the request names the two hosts short of retired ahead of the two retired owners"
    );
    records.extend((4..11).map(|shard| record(shard, 98 + u64::from(shard), None)));
    let over = agent.turn(
        31,
        Inputs {
            sync: Some(Synced {
                records: &records,
                directory: &listed(&retired[..46]),
            }),
            clock: clock(31),
            ..Inputs::NONE
        },
    );
    assert_eq!(
        over.refused,
        [WatchRefusal::Placement],
        "nine retired owners that records name stand in the placement: 13 hosts against the bound of 12"
    );
}

#[test]
fn a_replayed_status_of_an_earlier_tenure_or_a_falling_sample_changes_nothing() {
    let records = [record(1, OWN, Some(11))];
    let rolled = Status {
        tenure: Some((
            ShardGeneration::new(3).unwrap(),
            ActivatedEpoch::new(6).unwrap(),
        )),
        io: 5,
        ..status(1, Phase::Serving)
    };
    let mut agent = synced(&records, &[rolled]);
    assert_eq!(beat_to(&at(&mut agent, H, &[]), 11).0.io, 5);
    let earlier = status(1, Phase::Serving);
    let fell = Status { io: 4, ..rolled };
    for (t, replay) in [(2 * H, earlier), (3 * H, fell)] {
        let out = agent.turn(
            t,
            Inputs {
                statuses: &[replay],
                clock: clock(t),
                ..Inputs::NONE
            },
        );
        assert_eq!(beat_to(&out, 11).0.io, 5, "{replay:?} adds nothing");
    }
    let stale = at(&mut agent, STALE_US + 1, &[]);
    assert!(
        beat_to(&stale, 11).1.is_empty(),
        "neither replay refreshed the row received at 0"
    );
}

fn sync_at(agent: &mut Agent, now: u64, records: &[ShardRecord], statuses: &[Status]) -> Outputs {
    let placement = placement();
    let out = agent.turn(
        now,
        Inputs {
            statuses,
            sync: Some(Synced {
                records,
                directory: &directory(1, &placement),
            }),
            clock: clock(now),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    out
}

/// A status of the role's volume that the table holds from before the role's current run ends the no-status
/// check, and the hold and silence rules judge it. The sync at `H` lists the shard for other hosts and the sync
/// at `2 * H` names the role again; the row received at 0 is inside the restart grace at both, so it stays. A
/// Parked, Closing, or Serving row counts as silent when its age exceeds `RESTART_GRACE_US`. A Held row makes
/// the host unhealthy immediately.
#[test]
fn a_status_kept_from_before_a_roles_run_reports_the_role() {
    let grace = RESTART_GRACE_US;
    let named = [record(1, OWN, Some(11))];
    let relisted = |phase: Phase| {
        let mut agent = synced(&named, &[status(1, phase)]);
        sync_at(&mut agent, H, &[record(1, 11, Some(14))], &[]);
        let out = sync_at(&mut agent, 2 * H, &named, &[]);
        (agent, beat_to(&out, 11).0.healthy)
    };
    for phase in [Phase::Parked, Phase::Closing, Phase::Serving] {
        let (mut agent, healthy) = relisted(phase);
        assert!(healthy, "{phase:?}: inside the grace of its receipt");
        assert!(
            beat_to(&at(&mut agent, grace, &[]), 11).0.healthy,
            "{phase:?}: at the grace"
        );
        assert!(
            !beat_to(&at(&mut agent, grace + H, &[]), 11).0.healthy,
            "{phase:?}: silent one grace after its receipt at 0"
        );
    }
    assert!(!relisted(Phase::Held).1, "a held row counts at once");
}

/// A process whose status row a sync dropped adds only its increase when it publishes again. The role is
/// unlisted at `2 * H` and the sync one grace later drops the row received at 0. After it, with the role still
/// unlisted and with the role listed again, the unchanged status adds nothing, a falling sample and a status of an
/// earlier tenure change nothing, a grown status adds its increase, and a restarted process adds its whole counts.
/// The restarted process has its predecessor's process id and tenure and a later incarnation, so its counts, below
/// the predecessor's, add whole as a new incarnation's first sample.
#[test]
fn a_status_after_its_rows_eviction_adds_only_its_increase() {
    let grace = RESTART_GRACE_US;
    let tracked = record(2, 12, Some(11));
    let named = [record(1, OWN, Some(11)), tracked];
    let moved = [record(1, 11, Some(14)), tracked];
    let serving = status(1, Phase::Serving);
    let fell = Status { io: 90, ..serving };
    let earlier = Status {
        tenure: Some((
            ShardGeneration::new(3).unwrap(),
            ActivatedEpoch::new(2).unwrap(),
        )),
        io: 500,
        ..serving
    };
    let grown = Status {
        io: 130,
        completions: 13,
        ..serving
    };
    let restarted = Status {
        incarnation: incarnation(9),
        io: 7,
        completions: 1,
        ..serving
    };
    for relisted in [false, true] {
        let mut agent = synced(&named, &[serving]);
        let first = beat_to(&at(&mut agent, H, &[]), 11).0;
        assert_eq!((first.io, first.completions), (100, 10));
        sync_at(&mut agent, 2 * H, &moved, &[]);
        sync_at(&mut agent, grace + 3 * H, &moved, &[]);
        if relisted {
            sync_at(&mut agent, grace + 4 * H, &named, &[]);
        }
        let mut t = grace + 4 * H;
        for (sent, totals) in [
            (serving, (100, 10)),
            (fell, (100, 10)),
            (earlier, (100, 10)),
            (grown, (130, 13)),
            (restarted, (137, 14)),
        ] {
            t += H;
            let out = agent.turn(
                t,
                Inputs {
                    statuses: &[sent],
                    clock: clock(t),
                    ..Inputs::NONE
                },
            );
            let header = beat_to(&out, 11).0;
            assert_eq!(
                (header.io, header.completions),
                totals,
                "relisted {relisted}: pid {} incarnation {} tenure {:?} io {}",
                sent.pid,
                sent.incarnation.get(),
                sent.tenure,
                sent.io
            );
        }
    }
}

/// A status received on the agent's first turn has no earlier turn to bound its publication, so the heartbeat
/// counts its ages from the clock's origin: each reported age is at least the status's true age.
#[test]
fn a_status_received_on_the_first_turn_is_dated_from_the_clock_origin() {
    let mut agent = agent();
    let t = 1_000_000;
    let out = sync_at(
        &mut agent,
        t,
        &[record(1, OWN, Some(11))],
        &[status(1, Phase::Serving)],
    );
    let (_, entries) = beat_to(&out, 11);
    let ages: Vec<_> = (entries.iter())
        .map(|e| (e.read_age_us, e.report_age_us))
        .collect();
    assert_eq!(ages, [(Some(5 + t), 7 + t)]);
}

#[test]
fn the_restart_grace_defaults_to_the_constant_and_a_set_one_dates_silence_a_missing_status_and_eviction()
 {
    assert_eq!(agent().grace(), RESTART_GRACE_US);
    let grace = 10 * H;
    let named = [record(1, OWN, Some(11))];
    let moved = [record(1, 11, Some(14))];
    let healthy_at = |agent: &mut Agent, now: u64| beat_to(&at(agent, now, &[]), 11).0.healthy;
    for scaled in [false, true] {
        let make = |statuses: &[Status]| {
            let mut agent = synced(&named, statuses);
            if scaled {
                agent.set_restart_grace(grace);
            }
            agent
        };
        let mut silent = make(&[status(1, Phase::Serving)]);
        assert!(healthy_at(&mut silent, grace), "silence inside the grace");
        assert_eq!(
            healthy_at(&mut silent, grace + H),
            !scaled,
            "silence past the set grace, scaled {scaled}"
        );
        let mut unreported = make(&[]);
        assert!(
            healthy_at(&mut unreported, grace),
            "no status inside the grace"
        );
        assert_eq!(
            healthy_at(&mut unreported, grace + H),
            !scaled,
            "no status past the set grace, scaled {scaled}"
        );
        let mut evicted = make(&[status(1, Phase::Parked)]);
        sync_at(&mut evicted, H, &moved, &[]);
        sync_at(&mut evicted, grace + 2 * H, &moved, &[]);
        sync_at(&mut evicted, grace + 3 * H, &named, &[]);
        let start = grace + 3 * H;
        assert!(healthy_at(&mut evicted, start + grace));
        assert_eq!(
            healthy_at(&mut evicted, start + grace + H),
            !scaled,
            "the parked row is evicted past the set grace, scaled {scaled}"
        );
        // The syncs list the shard for other hosts and the row received at 0 holds no latch, so its age alone
        // decides: the sync at the grace keeps it and the sync one microsecond later drops it.
        let bound = if scaled { grace } else { RESTART_GRACE_US };
        let mut kept = make(&[status(1, Phase::Parked)]);
        sync_at(&mut kept, bound, &moved, &[]);
        assert_eq!(
            kept.statuses.len(),
            1,
            "an unlisted row stays at the grace, scaled {scaled}"
        );
        sync_at(&mut kept, bound + 1, &moved, &[]);
        assert!(
            kept.statuses.is_empty(),
            "an unlisted row leaves one microsecond past the grace, scaled {scaled}"
        );
    }
}

/// The rule [`sixty_second_grace`] fails by.
const SIXTY: &str = "the host health bit does not turn at a silence of 60 s";

/// Judges the restart grace of the agents `make` builds against the specification's 60 s, held here in `SIXTY_S`: a
/// named role with no status, and a process silent since its last status, each leave the host healthy at 60 s and
/// turn it unhealthy one microsecond later.
fn sixty_second_grace(make: impl Fn(&[Status]) -> Agent) -> Result<(), &'static str> {
    const SIXTY_S: u64 = 60_000_000;
    let healthy_at = |agent: &mut Agent, now: u64| beat_to(&at(agent, now, &[]), 11).0.healthy;
    let serving = [status(1, Phase::Serving)];
    for statuses in [&[][..], &serving[..]] {
        let (mut on_time, mut late) = (make(statuses), make(statuses));
        if !healthy_at(&mut on_time, SIXTY_S) || healthy_at(&mut late, SIXTY_S + 1) {
            return Err(SIXTY);
        }
    }
    Ok(())
}

/// An agent under its default grace, [`RESTART_GRACE_US`], passes [`sixty_second_grace`].
#[test]
fn the_default_restart_grace_is_sixty_seconds() {
    let named = [record(1, OWN, Some(11))];
    let default = |statuses: &[Status]| synced(&named, statuses);
    assert_eq!(sixty_second_grace(default), Ok(()));
}

/// Control of [`sixty_second_grace`]: agents whose grace is ten times the figure, or one microsecond under it, fail
/// the rule.
#[test]
fn control_a_restart_grace_other_than_sixty_seconds_fails_the_rule() {
    let named = [record(1, OWN, Some(11))];
    for grace in [600_000_000, 59_999_999] {
        let scaled = |statuses: &[Status]| {
            let mut agent = synced(&named, statuses);
            agent.set_restart_grace(grace);
            agent
        };
        assert_eq!(
            sixty_second_grace(scaled),
            Err("the host health bit does not turn at a silence of 60 s"),
            "a grace of {grace} us"
        );
    }
}

/// The status a waiting standby publishes for shard `shard` as the wait builds it: phase `Standby` at a target with
/// no tenure, and an entry in the standby role with no tenure and no serving state.
fn waiting_status(shard: u32) -> Status {
    let shard_id = Shard::new(shard).unwrap();
    let entry = VolumeEntry {
        role: Some(RecordedRole::Standby),
        volume_state: Some(Recorded::Active),
        named: Some(true),
        ..VolumeEntry::unobserved(volume(shard), shard_id)
    };
    Status {
        target: Some(Target::of(&record(shard, 12, Some(OWN)))),
        entry: Some(entry),
        ..Status::idle(shard_id, volume(shard), run(shard), Phase::Standby)
    }
}

/// The host owns shard 1 and waits as shard 2's standby. Its report holds the owner's entry and the waiting
/// standby's entry in the standby role, phase `Standby`; the producer gauge counts the owned role produced. A
/// `Standby` status whose entry claims the owner role, or a serving state, is left out.
#[test]
fn a_waiting_standbys_entry_is_sealed_and_an_owner_claim_under_its_status_is_left_out() {
    let records = [record(1, OWN, Some(11)), record(2, 12, Some(OWN))];
    let waiting = waiting_status(2);
    let mut agent = synced(&records, &[reporting_status(1), waiting]);
    let out = at(&mut agent, REPORT_US, &[]);
    let report = Reader::default()
        .accept(out.report.as_ref().unwrap(), reader_key)
        .unwrap();
    let sealed: Vec<_> = (report.entries.iter())
        .map(|e| (e.shard.get(), e.role, e.phase))
        .collect();
    assert_eq!(
        sealed,
        [
            (1, Some(RecordedRole::Owner), Some(Phase::Serving)),
            (2, Some(RecordedRole::Standby), Some(Phase::Standby)),
        ]
    );
    assert_eq!(report.entries[1].tenure, None);
    assert_eq!(
        report.host.producer_missing,
        Members::Known { used: 0, limit: 1 }
    );
    let entry = waiting.entry.unwrap();
    let claims = [
        VolumeEntry {
            role: Some(RecordedRole::Owner),
            ..entry
        },
        VolumeEntry {
            role: None,
            ..entry
        },
        VolumeEntry {
            serving: Some(State::Serving),
            ..entry
        },
        VolumeEntry {
            role: Some(RecordedRole::Replacement),
            ..entry
        },
    ];
    let tenure = (
        ShardGeneration::new(3).unwrap(),
        ActivatedEpoch::new(4).unwrap(),
    );
    let tenured = Status {
        tenure: Some(tenure),
        entry: Some(VolumeEntry {
            tenure: Some(tenure),
            ..entry
        }),
        ..waiting
    };
    let claimed = (claims.into_iter())
        .map(|claim| Status {
            entry: Some(claim),
            ..waiting
        })
        .chain([tenured]);
    for claimed in claimed {
        let mut agent = synced(&records, &[reporting_status(1), claimed]);
        let out = at(&mut agent, REPORT_US, &[]);
        let report = Reader::default()
            .accept(out.report.as_ref().unwrap(), reader_key)
            .unwrap();
        let shards: Vec<_> = report.entries.iter().map(|e| e.shard.get()).collect();
        assert_eq!(shards, [1], "{claimed:?}");
        let (_, beats) = beat_to(&out, 11);
        let beaten: Vec<_> = beats.iter().map(|e| e.shard.get()).collect();
        assert_eq!(beaten, [1], "{claimed:?}");
    }
    let unrecorded = Status {
        entry: Some(VolumeEntry {
            role: Some(RecordedRole::Unrecorded),
            named: Some(false),
            ..entry
        }),
        ..waiting
    };
    let mut agent = synced(&records, &[reporting_status(1), unrecorded]);
    let out = at(&mut agent, REPORT_US, &[]);
    let report = Reader::default()
        .accept(out.report.as_ref().unwrap(), reader_key)
        .unwrap();
    let sealed: Vec<_> = (report.entries.iter())
        .map(|e| (e.shard.get(), e.role, e.phase))
        .collect();
    assert_eq!(
        sealed[1],
        (2, Some(RecordedRole::Unrecorded), Some(Phase::Standby)),
        "an unrecorded waiting entry is sealed"
    );
}

#[test]
fn a_waiting_takeovers_entry_is_sealed_at_its_target_and_a_tenure_with_no_takeover_is_left_out() {
    use crate::failover::report::{Recovery, RecoveryKind, RecoveryOutcome, held_tenure};
    let records = [record(1, OWN, Some(11)), record(2, 12, Some(OWN))];
    let waiting = waiting_status(2);
    let target = held_tenure(waiting.target.unwrap());
    assert!(target.is_some());
    let sealed = |kind| {
        let entry = VolumeEntry {
            tenure: target,
            recovery: Recovery {
                kind: Some(kind),
                outcome: Some(RecoveryOutcome::Running),
                attempts: Some(1),
                age_us: Some(1_000),
                ..Recovery::UNAVAILABLE
            },
            ..waiting.entry.unwrap()
        };
        let status = Status {
            entry: Some(entry),
            ..waiting
        };
        let mut agent = synced(&records, &[reporting_status(1), status]);
        let out = at(&mut agent, REPORT_US, &[]);
        let report = Reader::default()
            .accept(out.report.as_ref().unwrap(), reader_key)
            .unwrap();
        let (_, beats) = beat_to(&out, 11);
        let beaten: Vec<_> = beats.iter().map(|e| e.shard.get()).collect();
        assert_eq!(beaten, [1], "{kind:?}");
        let missing = report.host.producer_missing;
        assert_eq!(missing, Members::Known { used: 0, limit: 1 }, "{kind:?}");
        let of = |e: &VolumeEntry| (e.shard.get(), e.phase, e.tenure, e.recovery.kind);
        report.entries[1..].iter().map(of).collect::<Vec<_>>()
    };
    let takeover = RecoveryKind::Takeover;
    let taking = (2, Some(Phase::Standby), target, Some(takeover));
    assert_eq!(sealed(takeover), [taking]);
    assert_eq!(sealed(RecoveryKind::Restart), []);
}

/// A waiting status leaves the volume's progress baseline to the last tenure's status: an owner status at a tenure,
/// then a `Standby` status of the same volume and incarnation, then a replay of the owner status add the owner's
/// counts once.
#[test]
fn a_waiting_status_leaves_the_owner_baseline_so_a_replay_adds_nothing() {
    let records = [record(1, OWN, Some(11))];
    let owner = status(1, Phase::Serving);
    let mut agent = synced(&records, &[owner]);
    let waiting = waiting_status(1);
    assert_eq!(waiting.run(), owner.run(), "one incarnation");
    for (now, statuses) in [(1, vec![waiting]), (2, vec![owner])] {
        agent.turn(
            now,
            Inputs {
                statuses: &statuses,
                clock: clock(now),
                ..Inputs::NONE
            },
        );
    }
    let out = at(&mut agent, H, &[]);
    let (header, _) = beat_to(&out, 11);
    assert_eq!(
        (header.io, header.completions),
        (owner.io, owner.completions),
        "the owner's counts, once"
    );
}

/// A `Standby` status counts no tenure's progress, with a tenure or without one: an owner status at a tenure, then
/// a `Standby` status of the same volume and incarnation that names a later tenure and counts of its own, then a
/// replay of the owner status and an owner sample of higher counts add the owner's counts once. The `Standby`
/// status leaves the baseline at the owner's tenure, so the agent takes both owner statuses.
#[test]
fn a_waiting_status_with_a_tenure_adds_no_progress_and_leaves_the_owner_baseline() {
    let records = [record(1, OWN, Some(11))];
    let owner = status(1, Phase::Serving);
    let mut agent = synced(&records, &[owner]);
    let (generation, epoch) = owner.tenure.unwrap();
    let later = ShardGeneration::new(generation.get() + 1).unwrap();
    let waiting = Status {
        tenure: Some((later, epoch)),
        io: 7,
        completions: 3,
        ..waiting_status(1)
    };
    assert_eq!(waiting.run(), owner.run(), "one incarnation");
    let advanced = Status {
        io: owner.io + 50,
        completions: owner.completions + 5,
        ..owner
    };
    for (now, statuses) in [(1, vec![waiting]), (2, vec![owner]), (3, vec![advanced])] {
        agent.turn(
            now,
            Inputs {
                statuses: &statuses,
                clock: clock(now),
                ..Inputs::NONE
            },
        );
    }
    let out = at(&mut agent, H, &[]);
    let (header, _) = beat_to(&out, 11);
    assert_eq!(
        (header.io, header.completions),
        (advanced.io, advanced.completions),
        "the owner's counts, once"
    );
}

/// A waiting status's entry for a role this host owns produces no owner entry: the producer gauge counts the owned
/// role missing.
#[test]
fn a_waiting_entry_for_an_owned_role_counts_the_role_missing() {
    let records = [record(1, OWN, Some(11))];
    let mut agent = synced(&records, &[waiting_status(1)]);
    let out = at(&mut agent, REPORT_US, &[]);
    let report = Reader::default()
        .accept(out.report.as_ref().unwrap(), reader_key)
        .unwrap();
    assert_eq!(report.entries.len(), 1, "the waiting entry is sealed");
    assert_eq!(
        report.host.producer_missing,
        Members::Known { used: 1, limit: 1 }
    );
}

/// No reader of the agent takes a waiting standby for an owner: on a host that owns shard 1 and waits as shard 2's
/// standby, the heartbeat carries the owner's tenure alone, the peer read time goes to the serving process alone,
/// the host reads healthy, and a nomination of shard 2 goes to the waiting process.
#[test]
fn a_waiting_standby_beside_an_owned_shard_reads_as_no_owner() {
    let records = [record(1, OWN, Some(11)), record(2, 12, Some(OWN))];
    let serving = status(1, Phase::Serving);
    let mut agent = synced(&records, &[serving, waiting_status(2)]);
    let entry = beat::Entry {
        shard: Shard::new(9).unwrap(),
        generation: ShardGeneration::new(3).unwrap(),
        epoch: ActivatedEpoch::new(2).unwrap(),
        volume: VolumeState::Active,
        report_age_us: 0,
        read_age_us: Some(0),
    };
    let acking = sealed(
        &Header {
            ack: 1,
            ack_boot: BOOT,
            ..header(11, 1, 1)
        },
        &[entry],
        OWN,
    );
    let out = agent.turn(
        5,
        Inputs {
            heartbeats: &[&acking],
            clock: clock(5),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    let read = Inbound::Peer { read_at: Some(0) };
    assert_eq!(peers(&out), [(serving.volume, read)]);
    let out = at(&mut agent, H, &[]);
    let (_, beats) = beat_to(&out, 11);
    let shards: Vec<_> = beats.iter().map(|e| e.shard.get()).collect();
    assert_eq!(shards, [1], "the owner's tenure alone");
    assert!(agent.healthy(H));
    let (_, out) = nominated(&records, &[serving, waiting_status(2)]);
    let sent: Vec<_> = nominations(&out).iter().map(|(to, ..)| *to).collect();
    assert!(
        !sent.is_empty() && sent.iter().all(|to| *to == volume(2)),
        "a nomination reaches the waiting process alone: {sent:?}"
    );
}

/// A waiting process that stops publishes no further status, and the health bit follows the last synced record of
/// its role. The host owns shard 1 with a standby on host 11 and waits as shard 2's standby; shard 1's process keeps
/// publishing. One restart grace after the wait's last status the host reads healthy while the record names it
/// standby, and the sync keeps the row because it lists the role for this host. A record that names this host owner
/// with no standby, as a takeover or a planned transfer leaves it, keeps the host healthy. The sync whose record
/// names a standby on another host turns the bit false in its own turn: the kept row's receipt is older than the
/// grace, and the bit is host-wide, so it reads false beside the fresh entry of shard 1's serving owner.
#[test]
fn a_stopped_waiting_process_moves_the_health_bit_only_once_a_sync_names_its_host_owner_with_a_standby_elsewhere()
 {
    let grace = RESTART_GRACE_US;
    let owned = record(1, OWN, Some(11));
    let serving = [status(1, Phase::Serving)];
    let standby = [owned, record(2, 12, Some(OWN))];
    let mut agent = synced(&standby, &[serving[0], waiting_status(2)]);
    let healthy = |out: &Outputs| beat_to(out, 11).0.healthy;
    let waited = sync_at(&mut agent, grace + H, &standby, &serving);
    assert!(
        healthy(&waited),
        "a wait silent past the grace under a record that names this host standby"
    );
    let unprotected = [owned, record(2, OWN, None)];
    let promoted = sync_at(&mut agent, grace + 2 * H, &unprotected, &serving);
    assert!(healthy(&promoted), "this host owner with no standby");
    let protected = [owned, record(2, OWN, Some(11))];
    let designated = sync_at(&mut agent, grace + 3 * H, &protected, &serving);
    let (header, entries) = beat_to(&designated, 11);
    assert!(
        !header.healthy,
        "this host owner with a standby on another host: the kept row reads silent at once"
    );
    let shards: Vec<_> = entries.iter().map(|e| e.shard.get()).collect();
    assert_eq!(
        shards,
        [1],
        "shard 1's serving owner is fresh under the false bit"
    );
}

/// The refusal class of a restart that read `read` and held after a bump whose reply is unknown.
pub(crate) fn unknown_bump(read: Target) -> crate::failover::report::RecoveryRefusal {
    use crate::failover::restart::{Check, Refused};
    use crate::storage::store::StoreError;
    crate::failover::report::RecoveryRefusal::from(&Refused {
        check: Check::Bump(StoreError::Unknown),
        flip: None,
        recovery: Some(read),
    })
}

/// The final status [`held_status`](super::super::recover::held_status) builds for the run `run` of `record`'s
/// shard whose restart read `record` and held after a bump whose reply is unknown.
pub(crate) fn held_final(record: &ShardRecord, run: Run) -> Status {
    let holder = crate::failover::poll::Holder {
        volume: record.active,
        ..crate::failover::takeover::tests::holder_of(host(OWN))
    };
    let mut recovery = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
    recovery.start(crate::failover::report::RecoveryKind::Restart, 0);
    recovery.refuse(unknown_bump(Target::of(record)));
    let exit = Exit::Held {
        recovery: Target::of(record),
    };
    super::super::recover::held_status((&holder, record.shard, run), &exit, &recovery, 5)
        .expect("a held restart's final status")
}

/// The parked status [`uncompletable_status`](super::super::recover::uncompletable_status) builds for the run
/// `run` of `record`'s shard, whose restart read `record` and refused `check`, one of the two checks of a record
/// that no host can complete on: the named checkpoint, whose refusal carries no recovery hint, or the page cap,
/// whose refusal names the read tenure as its hint.
pub(crate) fn parked_uncompletable(
    record: &ShardRecord,
    check: crate::failover::restart::Check,
    run: Run,
) -> Status {
    use crate::failover::report::{RecoveryKind, RecoveryRefusal, RecoveryStatus};
    use crate::failover::restart::{Check, Refused};
    let holder = crate::failover::poll::Holder {
        volume: record.active,
        ..crate::failover::takeover::tests::holder_of(record.owner)
    };
    let hinted = check != Check::Named;
    let refused = Refused {
        check: check.clone(),
        flip: None,
        recovery: hinted.then(|| Target::of(record)),
    };
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    recovery.start(RecoveryKind::Restart, 0);
    recovery.refuse(RecoveryRefusal::from(&refused));
    let exit = Exit::Refused(crate::host::Refusal::Restart(check));
    let key = (&holder, record.shard, run);
    super::super::recover::uncompletable_status(key, &exit, &recovery)
        .expect("the parked status of a restart refused on such a record")
}

pub(crate) fn unsent_bump(read: Target) -> crate::failover::report::RecoveryRefusal {
    use crate::failover::restart::{Check, Refused};
    use crate::storage::store::{Refusal, StoreError};
    crate::failover::report::RecoveryRefusal::from(&Refused {
        check: Check::Bump(StoreError::Refused(Refusal::Unsent)),
        flip: None,
        recovery: Some(read),
    })
}

pub(crate) fn held_unsent_final(record: &ShardRecord, run: Run) -> Status {
    let holder = crate::failover::poll::Holder {
        volume: record.active,
        ..crate::failover::takeover::tests::holder_of(host(OWN))
    };
    let mut recovery = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
    recovery.start(crate::failover::report::RecoveryKind::Restart, 0);
    recovery.refuse(unsent_bump(Target::of(record)));
    let exit = Exit::Held {
        recovery: Target::of(record),
    };
    super::super::recover::held_status((&holder, record.shard, run), &exit, &recovery, 5)
        .expect("the final status of a restart held on a bump that returned Unsent")
}

pub(crate) fn refused_final(
    record: &ShardRecord,
    run: Run,
    check: crate::failover::restart::Check,
) -> Status {
    use crate::failover::restart::Refused;
    let holder = crate::failover::poll::Holder {
        volume: record.active,
        ..crate::failover::takeover::tests::holder_of(record.owner)
    };
    let target = Target::of(record);
    let refused = Refused {
        check,
        flip: None,
        recovery: Some(target),
    };
    let mut recovery = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
    recovery.start(crate::failover::report::RecoveryKind::Restart, 0);
    recovery.refuse(crate::failover::report::RecoveryRefusal::from(&refused));
    let exit = super::super::recover::restart_exit(&refused);
    super::super::recover::held_status((&holder, record.shard, run), &exit, &recovery, 5)
        .expect("the final status of a restart that ended held at the check")
}

/// The report entries the agent seals at `now` with `statuses` received at that turn and, when given, `records`
/// synced at it.
fn sealed_entries(
    agent: &mut Agent,
    now: u64,
    statuses: &[Status],
    records: Option<&[ShardRecord]>,
) -> Vec<VolumeEntry> {
    let placement = placement();
    let listed = directory(1, &placement);
    let out = agent.turn(
        now,
        Inputs {
            statuses,
            sync: records.map(|records| Synced {
                records,
                directory: &listed,
            }),
            clock: clock(now),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    let report = out.report.expect("a report is due");
    Reader::default()
        .accept(&report, reader_key)
        .unwrap()
        .entries
        .clone()
}

/// HELD-RESTART-LATCH: the final status of a restart held after a bump whose reply is unknown seals its diagnostic
/// entry, the tenure `(g, 2E)` of the target the restart read with every tenure-keyed count null, while the latch
/// stands, no status kept of the volume for a later report takes its place, and the entry is among the first
/// [`MAX_ENTRIES`] that seal. The three reports read here keep no such status, have room and hold it, two of them
/// past the status's freshness bound. The status gives no heartbeat entry and no progress credit.
#[test]
fn a_held_restart_s_final_status_seals_its_entry_past_the_freshness_bound_with_no_heartbeat_entry()
{
    let records = [record(1, OWN, None), record(2, OWN, None)];
    // Counts on the final status that a credit would add to the heartbeat's totals.
    let held = Status {
        io: 50,
        completions: 5,
        ..held_final(&records[0], run(7))
    };
    let serving = status(2, Phase::Serving);
    let mut agent = synced(&records, &[held, serving]);
    let fresh = at(&mut agent, H, &[]);
    let (header, beats) = beat_to(&fresh, 11);
    let shards: Vec<u32> = beats.iter().map(|entry| entry.shard.get()).collect();
    assert_eq!(shards, [2], "only the tenured twin gives a heartbeat entry");
    assert_eq!(
        (header.io, header.completions),
        (serving.io, serving.completions),
        "the held status adds no progress credit"
    );
    let tenure = Some((
        records[0].generation,
        ActivatedEpoch::new(2 * records[0].attempts).unwrap(),
    ));
    for now in [REPORT_US, STALE_US + REPORT_US, 10 * STALE_US] {
        let entries = sealed_entries(&mut agent, now, &[], None);
        let held: Vec<_> = entries
            .iter()
            .filter(|entry| entry.shard.get() == 1)
            .collect();
        assert_eq!(held.len(), 1, "at {now}: {entries:?}");
        let entry = held[0];
        assert!(entry.held_restart(), "at {now}: {entry:?}");
        assert_eq!((entry.tenure, entry.phase), (tenure, Some(Phase::Held)));
    }
}

/// HELD-RESTART-LATCH's successor rule and four of the events that end the latch. A turn past the restart grace and
/// an erased store end it too, and have cases of their own. A later status of the latched
/// incarnation does, with a tenure or without one, where it is no status delivered again. So does a later
/// incarnation's `Starting` status, unless it names no tenure, carries no entry and is labelled `held`: that one
/// keeps the latch, and the late final status of the incarnation it replaced changes nothing. So does a sync with
/// no record that supports the latch. A record of the shard older than the restart's read supports it, whichever
/// host it names owner. One at the read target or one attempt above it, in the target's generation, supports it
/// where it names this host owner of the volume. And an agent that starts again holds no latch until a final status
/// reaches it.
#[test]
fn the_held_restart_latch_clears_on_each_of_its_four_events_and_takes_no_late_final_status() {
    let records = [record(1, OWN, None)];
    let held = held_final(&records[0], run(7));
    let latched = |agent: &mut Agent, now, statuses: &[Status], sync: Option<&[ShardRecord]>| {
        let entries = sealed_entries(agent, now, statuses, sync);
        entries.iter().any(VolumeEntry::held_restart)
    };
    // A later status of the volume.
    let mut agent = synced(&records, &[held]);
    let later = Status::idle(held.shard, held.volume, run(7), Phase::Recovering);
    assert!(!latched(&mut agent, REPORT_US, &[later], None));
    // A later status of the volume that names a tenure, an owner's and a `Standby` one.
    for phase in [Phase::Serving, Phase::Standby] {
        let mut agent = synced(&records, &[held]);
        let tenured = Status {
            tenure: status(1, Phase::Serving).tenure,
            ..Status::idle(held.shard, held.volume, run(7), phase)
        };
        assert!(tenured.tenure.is_some(), "the status names a tenure");
        assert!(
            !latched(&mut agent, REPORT_US, &[tenured], None),
            "{phase:?}"
        );
    }
    let mut agent = synced(&records, &[held]);
    let unlabelled = Status::idle(held.shard, held.volume, run(8), Phase::Starting);
    let starting = Status {
        ended: Some(Ended::Held),
        ..unlabelled
    };
    assert!(
        latched(&mut agent, REPORT_US, &[starting], None),
        "the successor's Starting status keeps the latch"
    );
    assert!(
        latched(&mut agent, 2 * REPORT_US, &[starting, held], None),
        "a redelivered Starting status and the late final status keep it"
    );
    assert_eq!(agent.carried, [(held.volume, REPORT_US)], "and its grace");
    let entered = Status {
        entry: Some(VolumeEntry::unobserved(held.volume, held.shard)),
        ..starting
    };
    let later = Status {
        ended: Some(Ended::Rerun),
        ..Status::idle(held.shard, held.volume, run(9), Phase::Starting)
    };
    for (name, ends) in [
        ("the successor's first status with an entry", entered),
        ("a Starting status with no exit label", unlabelled),
        ("a Starting status behind a run that ended otherwise", later),
    ] {
        let mut agent = synced(&records, &[held]);
        assert!(latched(&mut agent, REPORT_US, &[starting], None), "{name}");
        assert!(!latched(&mut agent, 2 * REPORT_US, &[ends], None), "{name}");
    }
    // A redelivery of the latched status keeps it.
    let mut agent = synced(&records, &[held]);
    assert!(latched(&mut agent, REPORT_US, &[held], None));
    // A sync at the read target and at one attempt above it keeps the latch; another owner, another active volume,
    // a target two above, a record of another shard older than the read, a record of a later generation at the
    // read's attempts, or the record a flip of the read writes, the next generation at no attempt, clears it.
    let other_shard = ShardRecord {
        attempts: 1,
        ..record(2, OWN, None)
    };
    let generation = records[0].generation.get() + 1;
    let later_generation = ShardRecord {
        generation: ShardGeneration::new(generation).unwrap(),
        ..records[0]
    };
    let flipped = crate::failover::flip::flipped(&records[0]).expect("the read names a spare");
    let bumped = ShardRecord {
        attempts: records[0].attempts + 1,
        ..records[0]
    };
    assert!(latched(&mut agent, 2 * REPORT_US, &[], Some(&records)));
    assert!(latched(&mut agent, 3 * REPORT_US, &[], Some(&[bumped])));
    for moved in [
        ShardRecord {
            owner: host(11),
            ..records[0]
        },
        ShardRecord {
            active: volume(9),
            ..records[0]
        },
        ShardRecord {
            attempts: records[0].attempts + 2,
            ..records[0]
        },
        other_shard,
        later_generation,
        flipped,
    ] {
        let mut agent = synced(&records, &[held]);
        assert!(
            !latched(&mut agent, REPORT_US, &[], Some(&[moved])),
            "{moved:?}"
        );
    }
    // A sync of a record older than the read keeps the latch.
    let older = ShardRecord {
        attempts: records[0].attempts - 1,
        owner: host(11),
        ..records[0]
    };
    let mut agent = synced(&records, &[held]);
    assert!(latched(&mut agent, REPORT_US, &[], Some(&[older])));
    // The generation orders ahead of the attempts: a record of the generation before the read's is older at the
    // read's attempts and at two above them, where the same record at the read's generation clears the latch.
    let before = ShardGeneration::new(records[0].generation.get() - 1).unwrap();
    for (attempts, case) in [
        (records[0].attempts, "at the read's attempts"),
        (records[0].attempts + 2, "two attempts above the read's"),
    ] {
        let earlier = ShardRecord {
            generation: before,
            attempts,
            owner: host(11),
            ..records[0]
        };
        let mut agent = synced(&records, &[held]);
        assert!(
            latched(&mut agent, REPORT_US, &[], Some(&[earlier])),
            "a record of an earlier generation {case}"
        );
    }
    // A sync that lists no record of the shard ends the host's role in it and clears the latch, and a later sync
    // that lists the record again sets none.
    let mut agent = synced(&records, &[held]);
    let other = [ShardRecord {
        attempts: 1,
        ..record(2, OWN, None)
    }];
    assert!(!latched(&mut agent, REPORT_US, &[], Some(&other)));
    assert!(!latched(&mut agent, 2 * REPORT_US, &[], Some(&records)));
    // A final status that arrives after the sync that would have cleared its latch sets none, in either order of
    // the two; the volume's row still takes the status.
    for moved in [
        ShardRecord {
            owner: host(11),
            ..records[0]
        },
        ShardRecord {
            attempts: records[0].attempts + 2,
            ..records[0]
        },
        other_shard,
        later_generation,
        flipped,
    ] {
        let mut agent = synced(&[moved], &[]);
        assert!(
            !latched(&mut agent, REPORT_US, &[held], None),
            "after the sync: {moved:?}"
        );
        let row = (agent.statuses.iter()).find(|kept| kept.status.volume == held.volume);
        assert_eq!(row.map(|kept| kept.status.pid), Some(held.pid));
        assert!(!latched(&mut agent, 2 * REPORT_US, &[], None));
    }
    // A sync that supports the final status lets it latch on a later turn, and so does an agent with no sync yet.
    let mut agent = synced(&records, &[]);
    assert!(latched(&mut agent, REPORT_US, &[held], None));
    // The agent keeps the latch in memory only: one that starts again behind that seal, with no sync, holds none until
    // a final status reaches it.
    drop(agent);
    let mut restarted = self::agent();
    assert!(restarted.latched.is_empty(), "an agent that starts again");
    assert!(
        !latched(&mut restarted, REPORT_US, &[], None),
        "ahead of the final status"
    );
    assert!(
        latched(&mut restarted, 2 * REPORT_US, &[held], None),
        "behind the final status"
    );
}

/// A turn applies its sync ahead of its statuses, so a final held status is judged against the sync of its own turn.
/// One that arrives with the first sync that lists its record, after a sync of another shard alone, latches and
/// seals its entry in that turn's report. One that arrives with a sync that does not support it sets no latch,
/// though the sync before that turn supported it.
#[test]
fn a_final_held_status_is_judged_against_the_sync_of_its_own_turn() {
    let records = [record(1, OWN, None), record(2, OWN, None)];
    let held = held_final(&records[0], run(7));
    let latched = |agent: &mut Agent, statuses: &[Status], sync: &[ShardRecord]| {
        let entries = sealed_entries(agent, REPORT_US, statuses, Some(sync));
        entries.iter().any(VolumeEntry::held_restart)
    };
    let mut agent = synced(&records[1..], &[]);
    assert!(
        latched(&mut agent, &[held], &records),
        "the status and the first sync that lists its record, in one turn"
    );
    let generation = records[0].generation.get() + 1;
    let later_generation = ShardRecord {
        generation: ShardGeneration::new(generation).unwrap(),
        ..records[0]
    };
    let mut agent = synced(&records[..1], &[]);
    assert!(
        !latched(&mut agent, &[held], &[later_generation]),
        "the status and a sync that does not support it, in one turn"
    );
    // A sync the detector refuses, here for a named standby its placement lacks, leaves the kept sync to judge the
    // status.
    let mut agent = synced(&records[..1], &[]);
    let unplaced = [ShardRecord {
        standby: Some(host(11)),
        ..later_generation
    }];
    let refused = Synced {
        records: &unplaced,
        directory: &directory(2, &[]),
    };
    let out = agent.turn(
        REPORT_US,
        Inputs {
            statuses: &[held],
            sync: Some(refused),
            clock: clock(REPORT_US),
            ..Inputs::NONE
        },
    );
    assert_eq!(out.refused, [WatchRefusal::Placement]);
    assert_eq!(agent.latched.len(), 1, "the kept sync supports the status");
}

/// [`Agent::erased`] ends the latch of the volume it is told, with the count that runs on it, and leaves the
/// entry of a status the agent took within three status periods; it changes nothing of another volume. An
/// agent with no sync takes the final status of a held restart of shard 1's volume and of shard 2's, which it
/// latches, and a serving status of shard 3's volume with its entry, a fresh row: its first report carries the
/// three entries. A `Starting` status labelled `held` of a later incarnation of the first volume then starts the
/// restart grace of that volume's latch. Told that the stores of the first and the third volume were erased,
/// the agent holds no count of the first volume and seals shard 2's entry and shard 3's, the third volume's as
/// its status gave it, in each report through three status periods behind that status's receipt, and shard 2's
/// alone behind them. A second word for the third volume inside those periods changes nothing of that. A final
/// held status of an incarnation below the first volume's newest, taken behind the
/// word, sets no latch, as ahead of it, and the final held status of a later incarnation latches. An agent that
/// dropped every volume's statuses would seal no entry of shard 2; one that dropped the third volume's row with
/// the word would seal shard 2's entry alone in the first report behind it; one that kept the latch would seal
/// shard 1's entry there; one whose second word dropped the status that stays would seal shard 2's entry alone
/// at three status periods; one that kept the row past its three periods would seal shard 3's entry behind them;
/// and one that forgot its order of incarnations would latch the late status.
#[test]
fn erased_ends_the_latch_of_its_volume_alone_and_leaves_a_fresh_status_its_entry_for_three_status_periods()
 {
    let records = [record(1, OWN, None), record(2, OWN, None)];
    let (first, second) = (
        held_final(&records[0], run(7)),
        held_final(&records[1], run(7)),
    );
    let row = reporting_status(3);
    let mut agent = agent();
    let sealed = |agent: &mut Agent, now: u64, statuses: &[Status]| {
        let mut entries = sealed_entries(agent, now, statuses, None);
        entries.sort_unstable_by_key(|entry| entry.shard.get());
        entries
    };
    let shards = |entries: &[VolumeEntry]| -> Vec<u32> {
        entries.iter().map(|entry| entry.shard.get()).collect()
    };
    let before = sealed(&mut agent, 0, &[first, second, row]);
    assert_eq!(shards(&before), [1, 2, 3]);
    let started = starting_behind(&records[0], 8, Some(Ended::Held));
    assert_eq!(
        shards(&sealed(&mut agent, REPORT_US, &[started])),
        [1, 2, 3]
    );
    assert_eq!(
        agent.carried.len(),
        1,
        "the restart grace runs on the latch"
    );
    agent.erased(first.volume);
    agent.erased(row.volume);
    assert!(
        agent.carried.is_empty() && agent.noticed.is_empty(),
        "no count of the first volume runs on"
    );
    let behind = sealed(&mut agent, 2 * REPORT_US, &[]);
    assert_eq!(shards(&behind), [2, 3], "the first report behind the word");
    assert_eq!(behind[1], before[2], "the entry as its status gave it");
    let stated = (
        row.volume,
        row.shard,
        row.tenure,
        Some(row.phase),
        row.ended,
    );
    let carried = &behind[1];
    assert_eq!(
        (
            carried.volume,
            carried.shard,
            carried.tenure,
            carried.phase,
            carried.ended
        ),
        stated
    );
    let late = held_final(&records[0], run(6));
    assert_eq!(
        shards(&sealed(&mut agent, 3 * REPORT_US, &[late])),
        [2, 3],
        "a late status"
    );
    // A second word inside the three status periods finds no row of the volume and leaves the status that stays.
    agent.erased(row.volume);
    const {
        assert!(
            3 * REPORT_US < STALE_US,
            "the row is fresh through each turn above"
        )
    };
    assert_eq!(
        shards(&sealed(&mut agent, STALE_US, &[])),
        [2, 3],
        "three status periods behind the row's receipt"
    );
    assert_eq!(
        shards(&sealed(&mut agent, STALE_US + REPORT_US, &[])),
        [2],
        "behind the three status periods"
    );
    let later = held_final(&records[0], run(9));
    assert_eq!(
        shards(&sealed(&mut agent, STALE_US + 2 * REPORT_US, &[later])),
        [1, 2]
    );
    assert_eq!(
        shards(&sealed(&mut agent, STALE_US + 3 * REPORT_US, &[])),
        [1, 2]
    );
}

/// [`Agent::erased`] drops the exit of an ended incarnation that the agent keeps of its volume for a later
/// report, and leaves another volume's. An agent with no sync takes the last status of a process of shard
/// 1's volume and of one of shard 2's, each of a tenure that withdrew to restart and states its exit: the
/// agent keeps each exit for the entries of the volume's next incarnation, and no report has carried
/// either as an ended exit. Told that the store of the first volume was erased, the agent takes a
/// successor's status of each volume, and the report it then seals carries the kept exit in shard 2's
/// entry and none in shard 1's. An agent whose word ended the latch and left the kept exits would carry
/// shard 1's as well.
#[test]
fn erased_drops_the_exit_kept_of_its_volume_for_a_later_report_and_leaves_another_volume_s() {
    use crate::failover::report::{ExitStatus, Restart};
    let withdrew = ExitStatus::Restarting(Restart::TransferUnknown);
    let ((first, _), (second, kept)) = (leaving(1, withdrew), leaving(2, withdrew));
    let mut agent = agent();
    let sealed = sealed_entries(&mut agent, 0, &[first, second], None);
    let ended: Vec<_> = sealed.iter().map(|entry| entry.ended_exit).collect();
    assert_eq!(ended, [None, None], "no report has carried a kept exit");
    agent.erased(first.volume);
    let later = [successor(1, 1), successor(2, 1)];
    let entries = sealed_entries(&mut agent, REPORT_US, &later, None);
    let mut exits: Vec<_> = (entries.iter())
        .map(|entry| (entry.shard.get(), entry.ended_exit))
        .collect();
    exits.sort_unstable_by_key(|&(shard, _)| shard);
    assert_eq!(exits, [(1, None), (2, Some(kept))]);
}

/// A fresh row beside the latch of a held load seals its own entry once [`Agent::erased`] ended that latch. An
/// agent with no sync takes a waiting standby's status with its entry, a fresh row, and then the final status of
/// a bring-up held on a collided or a metadata-failed load of the same volume, which latches beside the row and
/// takes none: the report carries the final entry alone for the volume. Told that the volume's store was
/// erased, the agent seals the standby's own entry, in each report through three status periods behind that
/// status's receipt and in none behind them. An agent whose word dropped the row with the latch would seal no
/// entry of the volume behind the word, and one that kept the latch would seal the final entry.
#[test]
fn a_fresh_row_beside_a_held_load_s_latch_seals_its_own_entry_behind_erased() {
    use crate::failover::report::Metadata;
    let records = [record(2, OWN, Some(11))];
    let waiting = waiting_status(2);
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        let mut agent = agent();
        let own = sealed_entries(&mut agent, 0, &[waiting], None);
        assert_eq!(own.len(), 1, "{ending:?}: the standby's own entry");
        let held = unrefused_load_final(&records[0], waiting.run(), ending);
        let latched = sealed_entries(&mut agent, REPORT_US, &[held], None);
        assert_eq!(
            latched,
            [held.entry.unwrap()],
            "{ending:?}: the final entry alone"
        );
        agent.erased(waiting.volume);
        for now in [2 * REPORT_US, STALE_US] {
            let behind = sealed_entries(&mut agent, now, &[], None);
            assert_eq!(behind, own, "{ending:?}: the row's entry at {now}");
        }
        let stale = sealed_entries(&mut agent, STALE_US + REPORT_US, &[], None);
        assert_eq!(stale, [], "{ending:?}: behind the three status periods");
    }
}

/// A status that stays behind [`Agent::erased`] ends at the next status of its volume that the agent takes, and
/// the agent keeps it as no last status. An agent with no sync seals a serving tenure's count of 3 unanswered
/// commands and then takes, where no seal is due, that tenure's status with a count of 4, which no report
/// carried. Told that the volume's store was erased, the agent seals that status's entry with its 4 in the next
/// report where it takes no status; where it takes the first status of the shard's next tenure, that report
/// carries the successor's entry with its zero; and where it takes a `Starting` status of a later incarnation,
/// which carries no entry, that report carries no entry of the shard. An agent whose word dropped the row would
/// seal no entry in the first history, and one whose word left the row in its place would keep the ended
/// tenure's last status for its count of 4 and seal that entry in the successor's place in the second.
#[test]
fn a_status_that_stays_behind_erased_ends_at_the_next_status_of_its_volume_and_is_kept_as_no_last_status()
 {
    let records = [record(1, OWN, Some(11))];
    let first = reporting_status(1).tenure.expect("a serving tenure");
    // The next attempt of the shard: an activated epoch is twice its attempt count.
    let second = (first.0, ActivatedEpoch::new(first.1.get() + 2).unwrap());
    let of = |tenure, count: u32| {
        let serving = reporting_status(1);
        let entry = VolumeEntry {
            tenure: Some(tenure),
            unanswered: Some(count),
            ..serving.entry.unwrap()
        };
        Status {
            tenure: Some(tenure),
            entry: Some(entry),
            ..serving
        }
    };
    let turned = |agent: &mut Agent, now: u64, statuses: &[Status]| {
        let inputs = Inputs {
            statuses,
            clock: clock(now),
            ..Inputs::NONE
        };
        agent.turn(now, inputs).report
    };
    let sealed = |agent: &mut Agent, now: u64, statuses: &[Status]| {
        let report = turned(agent, now, statuses).expect("a sealed report");
        let report = Reader::default().accept(&report, reader_key).unwrap();
        let entry = report.entries.iter().find(|entry| entry.shard.get() == 1);
        entry.map(|entry| (entry.tenure, entry.unanswered))
    };
    let later = starting_behind(&records[0], reporting_status(1).run().0 + 1, None);
    let histories: [(&str, &[Status], Option<_>); 3] = [
        ("no status", &[], Some((Some(first), Some(4)))),
        (
            "the next tenure's first status",
            &[of(second, 0)],
            Some((Some(second), Some(0))),
        ),
        ("a later incarnation's Starting status", &[later], None),
    ];
    for (name, next, carried) in histories {
        let mut agent = agent();
        assert_eq!(
            sealed(&mut agent, 0, &[of(first, 3)]),
            Some((Some(first), Some(3))),
            "{name}: a report carries the running tenure's count"
        );
        assert_eq!(
            turned(&mut agent, H, &[of(first, 4)]),
            None,
            "{name}: no seal is due"
        );
        agent.erased(records[0].active);
        assert_eq!(sealed(&mut agent, REPORT_US, next), carried, "{name}");
    }
}

/// HOST-HEALTH reads the rows alone, so behind [`Agent::erased`] it reads no row of the volume, also while the
/// status that stays keeps its entry in the reports. An agent whose sync lists it owner of shards 1 and 3, each
/// with a standby on another host, takes the final status of a held restart of shard 1's volume and a serving
/// status of shard 3's volume with its entry: the held row makes the host unhealthy. Told that both stores
/// were erased, the agent reads healthy, in its health function and in the report it seals next, and that
/// report carries shard 3's entry. An agent whose word left the rows in their place would go on reading the
/// held row and stay unhealthy, and so would one that read the statuses that stay for its health.
#[test]
fn erased_leaves_host_health_no_row_of_its_volume_under_a_sync() {
    let records = [record(1, OWN, Some(11)), record(3, OWN, Some(11))];
    let held = held_final(&records[0], run(7));
    let serving = reporting_status(3);
    let mut agent = synced(&records, &[held, serving]);
    assert!(!agent.healthy(0), "the held process reads held");
    agent.erased(held.volume);
    agent.erased(serving.volume);
    assert!(agent.healthy(0), "no row of either volume is read");
    let inputs = Inputs {
        clock: clock(REPORT_US),
        ..Inputs::NONE
    };
    let out = agent.turn(REPORT_US, inputs);
    let report = Reader::default()
        .accept(out.report.as_ref().expect("a sealed report"), reader_key)
        .unwrap();
    assert_eq!(report.host.health, Some(Health::Healthy));
    let shards: Vec<u32> = (report.entries.iter())
        .map(|entry| entry.shard.get())
        .collect();
    assert_eq!(shards, [3], "the status that stays keeps its entry");
}

/// In a full report a status that stays behind [`Agent::erased`] stands behind the fresh rows, whose order
/// stands. An agent with no sync takes serving statuses of [`MAX_ENTRIES`] + 1 volumes: its report holds the
/// entries of the first [`MAX_ENTRIES`] rows, in the rows' order. Told that the first volume's store was
/// erased, the agent seals the entries of the rows of shards 2 to [`MAX_ENTRIES`] + 1, in that order, and
/// leaves the first volume's out: the status that stays is the one that gives way. Told the same of the
/// second volume, it seals the entries of the rows that are left, in their order, and behind them the first
/// volume's, in the one place the rows leave. An agent that kept a status that stays at its row's place
/// would seal shard 1's entry ahead of the rows in the second report, and one that sealed no such status
/// in a full report would leave the last place of the third empty.
#[test]
fn a_full_report_seals_the_fresh_rows_entries_ahead_of_a_status_that_stays_behind_erased() {
    let cap = MAX_ENTRIES as u32;
    let all: Vec<Status> = (1..=cap + 1).map(reporting_status).collect();
    let mut agent = agent();
    let shards = |agent: &mut Agent, now: u64, statuses: &[Status]| -> Vec<u32> {
        let entries = sealed_entries(agent, now, statuses, None);
        entries.iter().map(|entry| entry.shard.get()).collect()
    };
    assert_eq!(
        shards(&mut agent, 0, &all),
        (1..=cap).collect::<Vec<_>>(),
        "the cap leaves the last row's entry out"
    );
    agent.erased(all[0].volume);
    assert_eq!(
        shards(&mut agent, REPORT_US, &[]),
        (2..=cap + 1).collect::<Vec<_>>(),
        "the status that stays gives way to the fresh rows"
    );
    agent.erased(all[1].volume);
    let behind: Vec<u32> = (3..=cap + 1).chain([1]).collect();
    assert_eq!(
        shards(&mut agent, 2 * REPORT_US, &[]),
        behind,
        "the first status that stays takes the place the rows leave"
    );
}

/// A final held status is judged against the last sync alone. After a sync whose record moved two attempts past the
/// restart's read and then a lagging sync of a record older than the read, the restart's final held status latches,
/// since a record older than the read supports a latch. The latch stands on a turn with no sync and clears on the
/// next sync that does not support it, here the moved record's, after which the final status delivered again sets
/// no latch.
#[test]
fn a_final_status_after_a_moved_then_a_lagging_sync_latches_until_the_next_current_sync() {
    let records = [record(1, OWN, None)];
    let held = held_final(&records[0], run(7));
    let latched = |agent: &mut Agent, now, statuses: &[Status], sync: Option<&[ShardRecord]>| {
        let entries = sealed_entries(agent, now, statuses, sync);
        entries.iter().any(VolumeEntry::held_restart)
    };
    let moved = ShardRecord {
        attempts: records[0].attempts + 2,
        ..records[0]
    };
    let older = ShardRecord {
        attempts: records[0].attempts - 1,
        ..records[0]
    };
    let mut agent = synced(&[moved], &[]);
    assert!(!latched(&mut agent, REPORT_US, &[], Some(&[older])));
    assert!(
        latched(&mut agent, 2 * REPORT_US, &[held], None),
        "the final status after the lagging sync"
    );
    assert!(
        latched(&mut agent, 3 * REPORT_US, &[], None),
        "a turn with no sync"
    );
    assert!(
        !latched(&mut agent, 4 * REPORT_US, &[], Some(&[moved])),
        "the moved record's sync"
    );
    assert!(
        !latched(&mut agent, 5 * REPORT_US, &[held], None),
        "the final status again, after the moved record's sync"
    );
}

/// A lagging sync of a record older than the restart's read keeps the latch past the restart grace, and with it
/// the row that holds the latch's own final status: when the current record returns, the health bit reads the held
/// process at once.
#[test]
fn a_latch_kept_through_an_older_record_keeps_its_row_and_the_health_bit() {
    let records = [record(1, OWN, Some(11))];
    let held = held_final(&records[0], run(7));
    let latched = |agent: &mut Agent, now, sync: &[ShardRecord]| {
        let entries = sealed_entries(agent, now, &[], Some(sync));
        entries.iter().any(VolumeEntry::held_restart)
    };
    let mut agent = synced(&records, &[held]);
    assert!(!agent.healthy(REPORT_US));
    let older = ShardRecord {
        attempts: records[0].attempts - 1,
        owner: host(11),
        standby: None,
        ..records[0]
    };
    let late = RESTART_GRACE_US + REPORT_US;
    assert!(latched(&mut agent, late, &[older]));
    assert!(latched(&mut agent, late + REPORT_US, &records));
    assert!(
        !agent.healthy(late + REPORT_US),
        "the latched process reads held"
    );
}

/// The successor rule's accepting side: a process's own `Starting` status lets its final status latch. A
/// successor's `Starting` status labelled `held`, with no entry, takes the row, reads held and keeps the latch. The
/// predecessor's late final status then leaves the latch, the successor's row and the host's health as they were,
/// and the successor's own final status latches. After a `Closing` status, a later incarnation that published no
/// `Starting` status still latches.
#[test]
fn a_final_status_latches_after_its_own_starting_status_and_a_late_predecessor_changes_no_row() {
    let records = [record(1, OWN, Some(11))];
    let (shard, volume) = (records[0].shard, records[0].active);
    let held = |pid| held_final(&records[0], run(pid));
    let starting = |pid| Status::idle(shard, volume, run(pid), Phase::Starting);
    let behind_a_hold = |pid| Status {
        ended: Some(Ended::Held),
        ..starting(pid)
    };
    let latched = |agent: &mut Agent, now, statuses: &[Status]| {
        let entries = sealed_entries(agent, now, statuses, None);
        entries.iter().any(VolumeEntry::held_restart)
    };
    let mut agent = synced(&records, &[starting(7)]);
    assert!(
        latched(&mut agent, REPORT_US, &[held(7)]),
        "its own Starting status"
    );
    assert!(!agent.healthy(REPORT_US), "the held process reads held");
    assert!(
        latched(&mut agent, 2 * REPORT_US, &[behind_a_hold(8)]),
        "the successor's Starting status keeps the latch"
    );
    assert!(
        !agent.healthy(2 * REPORT_US),
        "the successor's exit label reads held"
    );
    assert!(
        latched(&mut agent, 3 * REPORT_US, &[held(7)]),
        "the late predecessor leaves the latch"
    );
    assert!(
        !agent.healthy(3 * REPORT_US),
        "the late predecessor leaves the health bit"
    );
    assert_eq!(agent.carried, [(volume, 2 * REPORT_US)], "and the grace");
    let row = (agent.statuses.iter())
        .find(|kept| kept.status.volume == volume)
        .unwrap();
    assert_eq!((row.status.pid, row.status.phase), (8, Phase::Starting));
    assert!(
        latched(&mut agent, 4 * REPORT_US, &[held(8)]),
        "the successor's own final status"
    );
    assert_eq!(
        agent.latched,
        [held(8)],
        "in the place of its predecessor's"
    );
    let mut agent = synced(&records, &[starting(7)]);
    let closing = Status::idle(shard, volume, run(7), Phase::Closing);
    assert!(!latched(&mut agent, REPORT_US, &[closing]));
    assert!(
        latched(&mut agent, 2 * REPORT_US, &[held(9)]),
        "a later process with no Starting status"
    );
    assert!(!agent.healthy(2 * REPORT_US));
}

/// The row the agent keeps for `volume`: its run and phase.
pub(crate) fn row_of(agent: &Agent, volume: VolumeId) -> Option<(Run, Phase)> {
    (agent.statuses.iter())
        .find(|kept| kept.status.volume == volume)
        .map(|kept| (kept.status.run(), kept.status.phase))
}

/// A predecessor's final held status delivered after a successor that reuses its process id started and served:
/// `Err` names the first effect of the late status on the successor's row, latch or health bit.
fn late_final_over_a_reused_pid() -> Result<(), String> {
    let records = [record(1, OWN, Some(11))];
    let (shard, volume) = (records[0].shard, records[0].active);
    let first = Incarnation::next(None, 1).unwrap();
    let predecessor = (7, first);
    let successor = (7, Incarnation::next(Some(first), 1).unwrap());
    let started = [
        Status::idle(shard, volume, predecessor, Phase::Starting),
        Status::idle(shard, volume, predecessor, Phase::Recovering),
    ];
    let restarted = [
        Status::idle(shard, volume, successor, Phase::Starting),
        Status {
            volume,
            pid: successor.0,
            incarnation: successor.1,
            ..status(1, Phase::Serving)
        },
    ];
    let mut agent = synced(&records, &started);
    sealed_entries(&mut agent, REPORT_US, &restarted, None);
    let held = held_final(&records[0], predecessor);
    let entries = sealed_entries(&mut agent, 2 * REPORT_US, &[held], None);
    let row = row_of(&agent, volume);
    if row != Some((successor, Phase::Serving)) {
        return Err(format!(
            "the late final status replaced the successor's serving row: {row:?}"
        ));
    }
    if entries.iter().any(VolumeEntry::held_restart) {
        return Err(format!(
            "the late final status latched over the successor: {entries:?}"
        ));
    }
    match agent.healthy(2 * REPORT_US) {
        true => Ok(()),
        false => Err("the late final status turned the successor's host unhealthy".to_owned()),
    }
}

/// A predecessor's `Closing` status with the counts of its last serving sample, delivered after its successor's final
/// held status: `Err` names the first effect of the late status on the successor's row, latch or health bit.
fn late_closing_over_a_held_successor() -> Result<(), String> {
    let records = [record(1, OWN, Some(11))];
    let (shard, volume) = (records[0].shard, records[0].active);
    let first = Incarnation::next(None, 1).unwrap();
    let (predecessor, successor) = ((7, first), (8, Incarnation::next(Some(first), 1).unwrap()));
    let serving = Status {
        volume,
        pid: predecessor.0,
        incarnation: predecessor.1,
        ..status(1, Phase::Serving)
    };
    let closing = Status {
        phase: Phase::Closing,
        ..serving
    };
    let started = Status::idle(shard, volume, predecessor, Phase::Starting);
    let mut agent = synced(&records, &[started, serving]);
    let starting = Status::idle(shard, volume, successor, Phase::Starting);
    sealed_entries(&mut agent, REPORT_US, &[starting], None);
    let held = held_final(&records[0], successor);
    let entries = sealed_entries(&mut agent, 2 * REPORT_US, &[held], None);
    assert!(entries.iter().any(VolumeEntry::held_restart), "{entries:?}");
    let entries = sealed_entries(&mut agent, 3 * REPORT_US, &[closing], None);
    let row = row_of(&agent, volume);
    if row != Some((successor, Phase::Held)) {
        return Err(format!(
            "the late Closing status replaced the successor's held row: {row:?}"
        ));
    }
    if !entries.iter().any(VolumeEntry::held_restart) {
        return Err(format!(
            "the late Closing status erased the successor's diagnostic: {entries:?}"
        ));
    }
    match agent.healthy(3 * REPORT_US) {
        true => Err("the late Closing status turned the held successor's host healthy".to_owned()),
        false => Ok(()),
    }
}

/// INCARNATION-ORDER over a reused process id: a predecessor's final held status that arrives after a successor with
/// the same process id started and served is a status of an earlier incarnation. It leaves the successor's serving
/// row, sets no latch and leaves the health bit.
#[test]
fn a_predecessors_late_final_status_leaves_the_serving_row_of_a_successor_with_its_pid() {
    assert_eq!(late_final_over_a_reused_pid(), Ok(()));
}

/// INCARNATION-ORDER over a `Closing` status: a predecessor's `Closing` status with the counts of its last serving
/// sample, delivered after its successor's final held status, is a status of an earlier incarnation. It leaves the
/// successor's held row, its latch and its diagnostic entry.
#[test]
fn a_predecessors_late_closing_status_leaves_the_held_row_and_latch_of_its_successor() {
    assert_eq!(late_closing_over_a_held_successor(), Ok(()));
}

/// The control of INCARNATION-ORDER: with the agent taking a status of an incarnation below its volume's newest, each
/// trace's late status replaces the successor's row, and the plant fires.
#[test]
fn the_control_that_takes_an_older_incarnation_s_status_fails_both_late_status_traces() {
    let replaced = |trace: fn() -> Result<(), String>, row: &str| {
        let result = planted("unordered", trace);
        assert!(fired(), "the plant changed no decision");
        assert!(
            result.as_ref().is_err_and(|error| error.starts_with(row)),
            "{result:?}"
        );
    };
    replaced(
        late_final_over_a_reused_pid,
        "the late final status replaced the successor's serving row",
    );
    replaced(
        late_closing_over_a_held_successor,
        "the late Closing status replaced the successor's held row",
    );
}

/// A process whose `Starting` status the cell lost before a take still latches its final status, since its
/// incarnation is not below the newest that the agent took of the volume. It is above it where the earlier process
/// ended with no `Closing` status, alone or with a successor of its own, and it is the newest itself where the later
/// process published an ordinary status first. The volume's row and the health bit then read the held process.
#[test]
fn a_final_status_of_a_later_process_latches_with_no_starting_status_of_its_own() {
    let records = [record(1, OWN, Some(11))];
    let (shard, volume) = (records[0].shard, records[0].active);
    let held = |pid| held_final(&records[0], run(pid));
    let starting = |pid| Status::idle(shard, volume, run(pid), Phase::Starting);
    let latched = |agent: &mut Agent, now, statuses: &[Status]| {
        let entries = sealed_entries(agent, now, statuses, None);
        entries.iter().any(VolumeEntry::held_restart)
    };
    let row = |agent: &Agent| {
        let kept = (agent.statuses.iter()).find(|kept| kept.status.volume == volume);
        kept.map(|kept| (kept.status.pid, kept.status.phase))
    };
    let mut agent = synced(&records, &[starting(7)]);
    assert!(
        latched(&mut agent, REPORT_US, &[held(9)]),
        "no Closing status from 7 and no Starting status from 9"
    );
    assert!(!agent.healthy(REPORT_US), "the held process reads held");
    assert_eq!(row(&agent), Some((9, Phase::Held)));
    let mut agent = synced(&records, &[starting(7)]);
    assert!(!latched(&mut agent, REPORT_US, &[starting(8)]));
    assert!(
        latched(&mut agent, 2 * REPORT_US, &[held(9)]),
        "a process later than the newest named one and the one it replaced"
    );
    let mut agent = synced(&records, &[starting(7)]);
    let recovering = Status::idle(shard, volume, run(9), Phase::Recovering);
    assert!(!latched(&mut agent, REPORT_US, &[recovering]));
    assert!(
        latched(&mut agent, 2 * REPORT_US, &[held(9)]),
        "an ordinary status of 9 and no Starting status from it"
    );
    assert_eq!(row(&agent), Some((9, Phase::Held)));
}

/// INCARNATION-ORDER drops every status of an incarnation below the volume's newest: a late final status after a
/// successor's repeated `Starting` status, and one two incarnations below, changes no row and latches nothing, and an
/// older incarnation's ordinary status leaves the successor's row; a process's own repeated `Starting` status keeps
/// its incarnation the newest, so its final status latches.
#[test]
fn every_status_of_an_incarnation_below_the_volume_s_newest_is_dropped() {
    let records = [record(1, OWN, Some(11))];
    let (shard, volume) = (records[0].shard, records[0].active);
    let held = |pid| held_final(&records[0], run(pid));
    let starting = |pid| Status::idle(shard, volume, run(pid), Phase::Starting);
    let latched = |agent: &mut Agent, now, statuses: &[Status]| {
        let entries = sealed_entries(agent, now, statuses, None);
        entries.iter().any(VolumeEntry::held_restart)
    };
    let mut agent = synced(&records, &[starting(7)]);
    assert!(!latched(&mut agent, REPORT_US, &[starting(8)]));
    assert!(!latched(&mut agent, 2 * REPORT_US, &[starting(8)]));
    assert!(
        !latched(&mut agent, 3 * REPORT_US, &[held(7)]),
        "the late predecessor after a repeated Starting status"
    );
    assert!(agent.healthy(3 * REPORT_US));
    assert!(latched(&mut agent, 4 * REPORT_US, &[held(8)]));
    let mut agent = synced(&records, &[starting(7)]);
    assert!(!latched(&mut agent, REPORT_US, &[starting(7)]));
    assert!(
        latched(&mut agent, 2 * REPORT_US, &[held(7)]),
        "its own repeated Starting status"
    );
    let mut agent = synced(&records, &[starting(7)]);
    assert!(!latched(&mut agent, REPORT_US, &[starting(8)]));
    assert!(!latched(&mut agent, 2 * REPORT_US, &[starting(9)]));
    assert!(
        !latched(&mut agent, 3 * REPORT_US, &[held(8)]),
        "the process the newest one replaced"
    );
    assert!(
        !latched(&mut agent, 4 * REPORT_US, &[held(7)]),
        "two incarnations below the newest"
    );
    let recovering = Status::idle(shard, volume, run(8), Phase::Recovering);
    assert!(!latched(&mut agent, 5 * REPORT_US, &[recovering]));
    let row = (agent.statuses.iter()).find(|kept| kept.status.volume == volume);
    assert_eq!(
        row.map(|kept| (kept.status.run(), kept.status.phase)),
        Some((run(9), Phase::Starting)),
        "an older incarnation's ordinary status"
    );
    assert!(latched(&mut agent, 6 * REPORT_US, &[held(9)]));
}

/// INCARNATION-ORDER for the progress totals: a late status of an incarnation below the volume's newest that carries
/// a tenure and counts of its own leaves the heartbeat's totals and the newest incarnation's baseline as they were,
/// so that incarnation's next status adds only its increase.
#[test]
fn a_late_tenured_status_of_an_older_incarnation_adds_no_progress_and_leaves_the_baseline() {
    let records = [record(1, OWN, Some(11))];
    let successor = Status {
        pid: 9,
        incarnation: incarnation(9),
        ..status(1, Phase::Serving)
    };
    let late = Status {
        pid: 8,
        incarnation: incarnation(8),
        io: 500,
        completions: 50,
        ..successor
    };
    let grown = Status {
        io: 130,
        completions: 13,
        ..successor
    };
    let mut agent = synced(&records, &[successor]);
    for (t, sent, totals) in [(H, late, (100, 10)), (2 * H, grown, (130, 13))] {
        let out = agent.turn(
            t,
            Inputs {
                statuses: &[sent],
                clock: clock(t),
                ..Inputs::NONE
            },
        );
        let header = beat_to(&out, 11).0;
        assert_eq!(
            (header.io, header.completions),
            totals,
            "after the status of pid {} with io {}",
            sent.pid,
            sent.io
        );
    }
}

/// A status the replay checks reject, a sample of an earlier tenure of the latched status's incarnation, leaves the
/// latch standing.
#[test]
fn a_rejected_replay_leaves_the_held_restart_latch() {
    let records = [record(1, OWN, None)];
    let later = status(1, Phase::Serving);
    let replay = Status {
        tenure: Some((
            ShardGeneration::new(3).unwrap(),
            ActivatedEpoch::new(2).unwrap(),
        )),
        ..later
    };
    let held = held_final(&records[0], later.run());
    let mut agent = synced(&records, &[later]);
    let entries = sealed_entries(&mut agent, REPORT_US, &[held], None);
    assert!(entries.iter().any(VolumeEntry::held_restart));
    let entries = sealed_entries(&mut agent, 2 * REPORT_US, &[replay], None);
    assert!(entries.iter().any(VolumeEntry::held_restart), "{entries:?}");
}

/// A latched held restart credits no owned role in the producer-missing gauge: its process has ended.
#[test]
fn a_latched_held_restart_counts_its_owned_role_missing() {
    let records = [record(1, OWN, None)];
    let held = held_final(&records[0], run(7));
    let mut agent = synced(&records, &[held]);
    let out = at(&mut agent, 10 * STALE_US, &[]);
    let report = Reader::default()
        .accept(out.report.as_ref().unwrap(), reader_key)
        .unwrap();
    assert!(report.entries.iter().any(VolumeEntry::held_restart));
    assert_eq!(
        report.host.producer_missing,
        Members::Known { used: 1, limit: 1 }
    );
}

/// A latched held-unsent entry, the final entry of a restart held on a bump its client did not send, credits no
/// owned role in the producer-missing gauge: it is the final entry of an attempt that will not serve the role. The
/// agent owns the shard and takes the final status in a turn. Two later reports, read in their order through one
/// reader, which takes the second only as a report sealed behind the first, each hold the entry and read the one
/// owned role missing: the one sealed a report period later, while the status is fresh, and the one sealed past the
/// status's freshness bound.
#[test]
fn a_latched_held_unsent_entry_counts_its_owned_role_missing() {
    let records = [record(1, OWN, None)];
    let held = held_unsent_final(&records[0], run(7));
    let mut agent = synced(&records, &[held]);
    let mut reader = Reader::default();
    for now in [REPORT_US, 10 * STALE_US] {
        let out = at(&mut agent, now, &[]);
        let report = reader
            .accept(out.report.as_ref().unwrap(), reader_key)
            .unwrap();
        assert!(
            report.entries.iter().any(VolumeEntry::held_unsent),
            "at {now}"
        );
        assert_eq!(
            report.host.producer_missing,
            Members::Known { used: 1, limit: 1 },
            "at {now}"
        );
    }
}

/// The final entry of a held load behind a restart through the lineage arm, whose recovery part is a completed one of
/// kind `lineage`: the agent seals it past the status's freshness bound, the reader decodes it in the held load's
/// shape and no other, and it credits no owned role in the producer-missing gauge. The alarm evaluator reads the
/// agent's own decoded reports. On the first, `load-refused` fires alone; over four of them it has fired once and
/// `producer-missing` once. `hold-recorded-holder`, which reads the kind `lineage` too, stays quiet.
#[test]
fn a_held_load_behind_a_lineage_restart_seals_in_its_shape_and_pages_no_recorded_holder() {
    use crate::failover::report::alarm_tests::report_rows_over;
    use crate::failover::report::{HeldShape, Recovery, RecoveryKind, RecoveryOutcome};
    let records = [record(1, OWN, None)];
    let held = load_final_behind(RecoveryKind::Lineage, &records[0], run(7), unreadable());
    let mut agent = synced(&records, &[held]);
    let mut reader = Reader::default();
    let reports = [0, 1, 2, 3].map(|period| {
        let now = 10 * STALE_US + period * REPORT_US;
        let out = at(&mut agent, now, &[]);
        let sealed = out.report.expect("a report each period");
        (now, reader.accept(&sealed, reader_key).unwrap())
    });
    let part = Recovery {
        kind: Some(RecoveryKind::Lineage),
        outcome: Some(RecoveryOutcome::Completed),
        attempts: Some(1),
        age_us: Some(5),
        ..Recovery::UNAVAILABLE
    };
    for (now, report) in &reports {
        let [entry] = report.entries[..] else {
            panic!("at {now}: one entry: {:?}", report.entries);
        };
        assert_eq!(entry.recovery, part, "at {now}");
        assert_eq!(entry.held_shape(), Some(HeldShape::Load), "at {now}");
        assert!(entry.held_load() && !entry.held_restart() && !entry.held_unsent());
        let missing = Members::Known { used: 1, limit: 1 };
        assert_eq!(report.host.producer_missing, missing, "at {now}");
    }
    let fired = |reports: &[(u64, HostReport)]| {
        report_rows_over(reports.iter().map(|(at_us, report)| (*at_us, report)))
    };
    let refused = ("load-refused".to_owned(), 1);
    assert_eq!(fired(&reports[..1]), std::slice::from_ref(&refused));
    let missing = ("producer-missing".to_owned(), 1);
    let mut both = fired(&reports);
    both.sort();
    assert_eq!(both, [refused, missing]);
}

/// The control: under the plant `held-credit` the gauge credits the final held entry of a restart whose bump was
/// not sent and of a held load, so the case above reads the held-unsent entry's owned role produced in the first
/// report it checks and fails on its comparison of the gauge, whose left side is the gauge that report sealed. The
/// expected text opens with that comparison's label, the turn at `REPORT_US`, so a failure at the later report
/// alone does not pass.
#[test]
#[should_panic(
    expected = "at 30\n  left: Known { used: 0, limit: 1 }\n right: Known { used: 1, limit: 1 }"
)]
fn the_control_that_credits_a_final_held_entry_fails_the_held_unsent_case() {
    planted(
        "held-credit",
        a_latched_held_unsent_entry_counts_its_owned_role_missing,
    );
}

/// The plant `held-credit` leaves uncredited the entry of a restart held after a bump whose reply is unknown, the
/// shape `VolumeEntry::held_restart` names: under it the case of a latched held restart reads its owned role
/// missing, as it does with no plant armed.
#[test]
fn the_plant_that_credits_a_final_held_entry_leaves_a_held_restart_s_entry_uncredited() {
    planted(
        "held-credit",
        a_latched_held_restart_counts_its_owned_role_missing,
    );
}

/// `VolumeEntry::held_restart` takes one held shape alone, that of a restart held after a bump whose reply is unknown
/// (`HeldShape::BumpUnknown`): it takes the entry `held_status` builds for one and refuses each departure from it,
/// and the well-formed entry of a restart held on a bump that was not sent.
#[test]
fn the_held_restart_predicate_refuses_each_departure_from_its_shape() {
    use crate::failover::report::{
        Exit as ExitRequest, ExitOperation, ExitStatus, Recovery, RecoveryCheck, RecoveryKind,
        RecoveryNext, StoreClass,
    };
    let entry = held_final(&record(1, OWN, None), run(7)).entry.unwrap();
    assert!(entry.held_restart());
    let r = entry.recovery;
    let with = |recovery: Recovery| VolumeEntry { recovery, ..entry };
    let zero = Some((
        ShardGeneration::new(3).unwrap(),
        ActivatedEpoch::new(0).unwrap(),
    ));
    let departures = [
        (
            "role",
            VolumeEntry {
                role: Some(RecordedRole::Standby),
                ..entry
            },
        ),
        (
            "tenure",
            VolumeEntry {
                tenure: None,
                ..entry
            },
        ),
        (
            "epoch 0",
            VolumeEntry {
                tenure: zero,
                ..entry
            },
        ),
        (
            "phase",
            VolumeEntry {
                phase: Some(Phase::Parked),
                ..entry
            },
        ),
        (
            "exit label",
            VolumeEntry {
                ended: Some(Ended::Rerun),
                ..entry
            },
        ),
        (
            "serving",
            VolumeEntry {
                serving: Some(State::Withdrawn),
                ..entry
            },
        ),
        (
            "flip",
            VolumeEntry {
                flip: true,
                ..entry
            },
        ),
        (
            "served",
            VolumeEntry {
                served: Some(0),
                ..entry
            },
        ),
        (
            "report age",
            VolumeEntry {
                report_age_us: Some(1),
                ..entry
            },
        ),
        (
            "read defects",
            VolumeEntry {
                read_defects: Some(0),
                ..entry
            },
        ),
        (
            "exit request",
            VolumeEntry {
                exit: Some(ExitRequest {
                    operation: ExitOperation::new([7; 16]).unwrap(),
                    status: ExitStatus::Received,
                }),
                ..entry
            },
        ),
        (
            "volume state",
            VolumeEntry {
                volume_state: Some(Recorded::Active),
                ..entry
            },
        ),
        (
            "kind",
            with(Recovery {
                kind: Some(RecoveryKind::Lineage),
                ..r
            }),
        ),
        ("outcome", with(Recovery { outcome: None, ..r })),
        (
            "check",
            with(Recovery {
                check: Some(RecoveryCheck::FirstReport),
                ..r
            }),
        ),
        (
            "next",
            with(Recovery {
                next: Some(RecoveryNext::Stop),
                ..r
            }),
        ),
        (
            "store",
            with(Recovery {
                store: Some(StoreClass::Log),
                ..r
            }),
        ),
    ];
    for (name, departed) in departures {
        assert!(!departed.held_restart(), "{name}");
    }
    let unsent = held_unsent_final(&record(1, OWN, None), run(7))
        .entry
        .unwrap();
    assert!(unsent.held_unsent(), "a well-formed entry of another shape");
    assert!(!unsent.held_restart(), "a bump that was not sent");
}

/// The hand-over's retry loop: a publication refused once and then accepted takes two calls, and one always
/// refused takes every try.
#[test]
fn the_hand_over_retries_a_refused_publication_up_to_its_tries() {
    use super::super::recover::retried;
    let calls = Cell::new(0);
    let once = retried(4, || {
        calls.set(calls.get() + 1);
        calls.get() > 1
    });
    assert_eq!((once, calls.get()), (Ok(()), 2));
    calls.set(0);
    let never = retried(4, || {
        calls.set(calls.get() + 1);
        false
    });
    assert_eq!((never, calls.get()), (Err(()), 4));
}

/// `own_entry`'s rule for a `Held` status with no tenure: its entry with a tenure seals only where the status carries
/// the exit label `held` and names a target whose `(g, 2E)` the entry carries, and the entry names the status's volume
/// and shard and has a held shape. The entries of a bump whose reply is unknown and of a refusal seal, and each
/// malformed variant of the first seals nothing.
#[test]
fn a_held_status_seals_a_tenured_entry_only_in_the_held_restart_s_shape() {
    let records = [record(1, OWN, None)];
    let held = held_final(&records[0], run(7));
    let entry = held.entry.unwrap();
    let other = Target {
        attempts: records[0].attempts + 1,
        ..Target::of(&records[0])
    };
    let variants = [
        (
            "no exit label",
            Status {
                ended: None,
                ..held
            },
        ),
        (
            "no target",
            Status {
                target: None,
                ..held
            },
        ),
        (
            "another target",
            Status {
                target: Some(other),
                ..held
            },
        ),
        (
            "a serving state",
            Status {
                entry: Some(VolumeEntry {
                    serving: Some(State::Withdrawn),
                    ..entry
                }),
                ..held
            },
        ),
        (
            "a count",
            Status {
                entry: Some(VolumeEntry {
                    served: Some(0),
                    ..entry
                }),
                ..held
            },
        ),
        (
            "another next step",
            Status {
                entry: Some(VolumeEntry {
                    recovery: crate::failover::report::Recovery {
                        next: Some(crate::failover::report::RecoveryNext::Restart),
                        ..entry.recovery
                    },
                    ..entry
                }),
                ..held
            },
        ),
    ];
    for (name, status) in variants {
        let mut agent = synced(&records, &[status]);
        let entries = sealed_entries(&mut agent, REPORT_US, &[], None);
        assert!(entries.is_empty(), "{name}: {entries:?}");
    }
    let mut agent = synced(&records, &[held]);
    assert_eq!(sealed_entries(&mut agent, REPORT_US, &[], None), [entry]);
    let unavailable = VolumeEntry {
        recovery: crate::failover::report::Recovery {
            store: Some(crate::failover::report::StoreClass::Unavailable),
            ..entry.recovery
        },
        ..entry
    };
    let refused = Status {
        entry: Some(unavailable),
        ..held
    };
    let mut agent = synced(&records, &[refused]);
    assert_eq!(
        sealed_entries(&mut agent, REPORT_US, &[], None),
        [unavailable],
        "a refusal at another store class is a held shape"
    );
}

/// A final status handed over in a turn with no report due reaches the next report, which seals past the status's
/// freshness bound: the latch, not the status's freshness, carries it there.
#[test]
fn a_held_restart_s_entry_handed_over_with_no_report_due_reaches_the_next_seal_past_its_freshness_bound()
 {
    let records = [record(1, OWN, None)];
    let held = held_final(&records[0], run(7));
    let mut agent = synced(&records, &[]);
    let out = agent.turn(
        1,
        Inputs {
            statuses: &[held],
            clock: clock(1),
            ..Inputs::NONE
        },
    );
    assert!(out.report.is_none(), "no report is due at the hand-over");
    let later = STALE_US + 2 * REPORT_US;
    let entries = sealed_entries(&mut agent, later, &[], None);
    assert_eq!(entries, [held.entry.unwrap()]);
}

/// `hand_over` retries a publication the held cell refuses and returns the status after its last try; a free cell
/// takes it, and `waiting` reads `false` once the agent's caller took it.
#[test]
fn a_final_status_the_held_cell_refuses_returns_to_its_caller_and_a_free_cell_takes_it() {
    use super::super::link::StatusCell;
    use super::super::recover::hand_over;
    let cell = StatusCell::default();
    let held = held_final(&record(1, OWN, None), run(7));
    {
        let _held = cell.hold();
        assert_eq!(hand_over(&cell, held, 4), Err(Box::new(held)));
    }
    assert_eq!(hand_over(&cell, held, 4), Ok(()));
    assert!(cell.waiting());
    assert_eq!(cell.take(), Some(held));
    assert!(!cell.waiting());
}

/// A final held status that the cell holds untaken when the volume's next incarnation publishes its `Starting`
/// status is replaced there, so the agent's caller takes the successor's status alone and the cell drops the final
/// one.
#[test]
fn a_final_status_replaced_untaken_by_a_successor_leaves_the_successor_s_row_and_health_and_no_latch()
 {
    use super::super::link::StatusCell;
    use super::super::recover::hand_over;
    let records = [record(1, OWN, Some(11))];
    let (shard, volume) = (records[0].shard, records[0].active);
    let starting = |pid: u32| Status {
        ended: (pid > 7).then_some(Ended::Held),
        ..Status::idle(shard, volume, run(pid), Phase::Starting)
    };
    let held = held_final(&records[0], run(7));
    let cell = StatusCell::default();
    assert!(cell.publish(starting(7)));
    let first: Vec<Status> = cell.take().into_iter().collect();
    assert_eq!(first, [starting(7)]);
    let mut agent = synced(&records, &first);
    assert_eq!(hand_over(&cell, held, 4), Ok(()));
    assert!(cell.waiting(), "the final status waits for its take");
    assert!(cell.publish(starting(8)), "the successor's publication");
    let taken: Vec<Status> = cell.take().into_iter().collect();
    assert_eq!(taken, [starting(8)], "the cell kept the later status");
    assert_eq!(cell.take(), None, "the final status is never taken");
    let entries = sealed_entries(&mut agent, REPORT_US, &taken, None);
    let mut both = synced(&records, &first);
    let in_order = sealed_entries(&mut both, REPORT_US, &[held, starting(8)], None);
    let second = VolumeEntry {
        phase: Some(Phase::Starting),
        ended: Some(Ended::Held),
        ..VolumeEntry::unobserved(volume, shard)
    };
    assert_eq!(
        entries,
        [second],
        "the report of the turn over the taken status"
    );
    assert_eq!(
        in_order,
        [held.entry.unwrap()],
        "the latch of a final status the agent took stands through the successor's Starting status"
    );
    for (agent, received) in [(&agent, "the taken status"), (&both, "both statuses")] {
        assert_eq!(
            row_of(agent, volume),
            Some((run(8), Phase::Starting)),
            "{received}"
        );
        let newest: Vec<_> = (agent.newest.iter())
            .map(|kept| (kept.volume, kept.incarnation))
            .collect();
        assert_eq!(newest, [(volume, incarnation(8))], "{received}");
        assert!(!agent.healthy(REPORT_US), "{received}");
    }
    assert!(agent.latched.is_empty(), "the taken status");
    assert_eq!(both.latched, [held], "both statuses");
}

/// `held_status` builds a final status from a held exit and a restart attempt that ended held in a diagnostic shape:
/// here a bump whose reply is unknown (`HeldShape::BumpUnknown`), one that found the store unavailable
/// (`HeldShape::Refusal`) and one that was not sent (`HeldShape::BumpUnsent`). A bump the store denied gives none,
/// and neither does another exit, an attempt that still runs or that completed, an attempt of another kind, no
/// attempt or a read at `E = 0`.
#[test]
fn held_status_builds_only_the_held_restart_s_final_status() {
    use super::super::recover::held_status;
    use crate::failover::report::{RecoveryKind, RecoveryRefusal, RecoveryStatus};
    use crate::failover::restart::{Check, Refused};
    use crate::storage::store::StoreError;
    let read = record(1, OWN, None);
    let target = Target::of(&read);
    let holder = crate::failover::poll::Holder {
        volume: read.active,
        ..crate::failover::takeover::tests::holder_of(host(OWN))
    };
    let mut running = RecoveryStatus::NO_ATTEMPT;
    running.start(RecoveryKind::Restart, 0);
    let held = Exit::Held { recovery: target };
    let unavailable = RecoveryRefusal::from(&Refused {
        check: Check::Bump(StoreError::Unavailable),
        flip: None,
        recovery: Some(target),
    });
    let refused = |mut status: RecoveryStatus, refusal| {
        status.refuse(refusal);
        status
    };
    let unknown = refused(running, unknown_bump(target));
    let built = |exit: &Exit, recovery: RecoveryStatus| {
        held_status((&holder, read.shard, run(7)), exit, &recovery, 5)
    };
    let status = built(&held, unknown).unwrap();
    assert_eq!(
        (status.phase, status.tenure, status.target, status.ended),
        (Phase::Held, None, Some(target), Some(Ended::Held))
    );
    assert_eq!((status.io, status.completions, status.pending), (0, 0, 0));
    assert!(status.entry.unwrap().held_restart());
    assert_eq!(built(&Exit::Stopped, unknown), None);
    let refused_at = built(&held, refused(running, unavailable)).unwrap();
    let shape = refused_at.entry.unwrap().held_shape();
    assert_eq!(
        shape,
        Some(crate::failover::report::HeldShape::Refusal),
        "an attempt another refusal ended"
    );
    let unsent = RecoveryRefusal::from(&Refused {
        check: Check::Bump(StoreError::Refused(crate::storage::store::Refusal::Unsent)),
        flip: None,
        recovery: Some(target),
    });
    let status = built(&held, refused(running, unsent)).unwrap();
    assert_eq!(
        (status.phase, status.tenure, status.target, status.ended),
        (Phase::Held, None, Some(target), Some(Ended::Held))
    );
    let entry = status.entry.unwrap();
    assert!(entry.held_unsent() && !entry.held_restart());
    let denied = RecoveryRefusal::from(&Refused {
        check: Check::Bump(StoreError::Refused(crate::storage::store::Refusal::Denied)),
        flip: None,
        recovery: Some(target),
    });
    assert_eq!(
        built(&held, refused(running, denied)),
        None,
        "a bump the store denied"
    );
    assert_eq!(built(&Exit::Stopped, refused(running, unsent)), None);
    assert_eq!(built(&held, running), None, "an attempt that still runs");
    let mut completed = running;
    completed.complete();
    assert_eq!(built(&held, completed), None, "a completed attempt");
    let mut fresh = RecoveryStatus::NO_ATTEMPT;
    fresh.start(RecoveryKind::Fresh, 0);
    assert_eq!(
        built(&held, refused(fresh, unknown_bump(target))),
        None,
        "an attempt of another kind"
    );
    assert_eq!(built(&held, RecoveryStatus::NO_ATTEMPT), None);
    let unread = Exit::Held {
        recovery: Target {
            attempts: 0,
            ..target
        },
    };
    assert_eq!(built(&unread, unknown), None);
}

/// The control: a latch that gives its candidate only while a row of its volume is fresh drops the held restart's
/// entry from the report sealed past the freshness bound, since no row of the volume came behind the final status.
#[test]
fn the_control_whose_latch_keeps_the_freshness_rule_drops_the_held_restart_s_entry() {
    let records = [record(1, OWN, None)];
    let held = held_final(&records[0], run(7));
    let entries = planted("fresh-latch", || {
        let mut agent = synced(&records, &[held]);
        sealed_entries(&mut agent, 10 * STALE_US, &[], None)
    });
    assert!(
        entries.is_empty(),
        "the planted fresh latch drops the held restart's entry: {entries:?}"
    );
}

/// The status of shard 1's process with no tenure, in `phase` and with the exit label `ended`, whose entry names
/// no tenure either and holds the role `Owner` alone: the shape of the final status of an incarnation that ended
/// ahead of serving.
fn untenured(phase: Phase, ended: Ended) -> Status {
    let shard = Shard::new(1).unwrap();
    let entry = VolumeEntry {
        role: Some(RecordedRole::Owner),
        ..VolumeEntry::unobserved(volume(1), shard)
    };
    Status {
        entry: Some(entry),
        ended: Some(ended),
        ..Status::idle(shard, volume(1), run(1), phase)
    }
}

/// The report the agent seals one report period behind its receipt of `status`, on a host that owns shard 1
/// alone.
fn sealed_untenured(status: Status) -> crate::failover::report::HostReport {
    let mut agent = synced(&[record(1, OWN, Some(11))], &[status]);
    let out = at(&mut agent, REPORT_US, &[]);
    Reader::default()
        .accept(out.report.as_ref().unwrap(), reader_key)
        .unwrap()
}

/// The phase and the exit label of each entry of `report`.
fn labels(report: &crate::failover::report::HostReport) -> Vec<(Option<Phase>, Option<Ended>)> {
    (report.entries.iter())
        .map(|entry| (entry.phase, entry.ended))
        .collect()
}

/// An owned role whose one entry is the final entry of an incarnation that ended ahead of serving reads missing
/// in the producer-missing gauge: the agent seals an entry that names no tenure under each phase but `Standby`,
/// and credits its owned role only under `Parked`, whose process still runs, and `Held`. A final entry of phase
/// `Starting`, `Recovering`, `Withdrawn` or `Closing` is sealed with its phase and exit label and leaves the
/// role missing, and so does one of phase `Serving`, which no end builds; with that rule removed each of those
/// rows reads the role produced. The agent latches none of these statuses, where it latches a held restart's:
/// the report sealed past the freshness bound of a row's status holds no entry, also where the status names a
/// target the synced record supports, as a latch asks.
#[test]
fn an_owned_role_whose_one_entry_is_an_early_end_s_reads_missing() {
    let rows = [
        (Phase::Starting, Ended::Rerun, 1),
        (Phase::Starting, Ended::Fault, 1),
        (Phase::Recovering, Ended::Held, 1),
        (Phase::Withdrawn, Ended::Held, 1),
        (Phase::Closing, Ended::Held, 1),
        (Phase::Serving, Ended::Stopped, 1),
        (Phase::Parked, Ended::Retire, 0),
        (Phase::Held, Ended::Held, 0),
    ];
    for (phase, ended, missing) in rows {
        let report = sealed_untenured(untenured(phase, ended));
        assert_eq!(labels(&report), [(Some(phase), Some(ended))], "{phase:?}");
        let expected = Members::Known {
            used: missing,
            limit: 1,
        };
        assert_eq!(
            report.host.producer_missing, expected,
            "{phase:?} {ended:?}"
        );
        let listed = record(1, OWN, Some(11));
        let aimed = Status {
            target: Some(Target::of(&listed)),
            ..untenured(phase, ended)
        };
        let mut agent = synced(&[listed], &[aimed]);
        let late = sealed_entries(&mut agent, 10 * STALE_US, &[], None);
        assert!(late.is_empty(), "{phase:?}: {late:?}");
    }
}

/// The control: a gauge that credits the final entry of an incarnation that ended ahead of serving reads the
/// owned role produced, where the agent's rule reads it missing.
#[test]
fn the_control_that_credits_an_early_end_s_entry_reads_its_owned_role_produced() {
    let status = untenured(Phase::Starting, Ended::Fault);
    let report = planted("early-credit", || sealed_untenured(status));
    assert_eq!(
        labels(&report),
        [(Some(Phase::Starting), Some(Ended::Fault))]
    );
    assert_eq!(
        report.host.producer_missing,
        Members::Known { used: 0, limit: 1 },
        "the gauge credits the final entry of an incarnation that ended ahead of serving"
    );
}

/// A prober that reads suspect 11 declared answers DEAD declared after its observed declaring close. When a pause
/// spans the next window, the late close reads the declaration gray, though that window admitted an unhealthy
/// heartbeat, as a prober that ticked on time reads it after the empty window that follows.
#[test]
fn a_prober_whose_pause_spans_a_window_answers_a_declaration_gray() {
    use crate::failover::detect::Failure;
    // Prober 50 admits an unhealthy heartbeat of suspect 11 in each window to 40 and ticks at each close to 30.
    let declaring = || {
        let mut prober = probing_agent(50);
        for (sequence, t) in [1, 2, 3, 4].into_iter().zip([5, 15, 25, 35]) {
            let beat = Header {
                healthy: false,
                ..header(11, 1, sequence)
            };
            let out = prober.turn(
                t,
                Inputs {
                    heartbeats: &[&sealed(&beat, &[], 50)],
                    clock: clock(t),
                    ..Inputs::NONE
                },
            );
            assert!(out.refused.is_empty(), "{:?}", out.refused);
            if t < 35 {
                at(&mut prober, t + 5, &[]);
            }
        }
        prober
    };
    let mut paused = declaring();
    assert_eq!(
        answered(&mut paused, 36, &[]).0,
        Reading::Dead(Failure::Declared),
        "the close at 30 read three declaring windows"
    );
    assert_eq!(
        answered(&mut paused, 55, &[]).0,
        Reading::Dead(Failure::Gray),
        "the tick at 55 closes the window opened at 30 unobserved"
    );
    let mut on_time = declaring();
    assert_eq!(
        answered(&mut on_time, 40, &[]).0,
        Reading::Dead(Failure::Declared),
        "an observed declaring close"
    );
    at(&mut on_time, 50, &[]);
    assert_eq!(
        answered(&mut on_time, 55, &[]).0,
        Reading::Dead(Failure::Gray),
        "the window closed at 50 admitted no heartbeat"
    );
}

/// The real reply path carries the detector's declared reading: after three declaring windows prober 50 answers
/// DEAD declared, and once it admits a healthy heartbeat of suspect 11 it answers DEAD gray.
#[test]
fn a_prober_answers_a_declaration_declared_until_a_healthy_heartbeat_then_gray() {
    use crate::failover::detect::Failure;
    let mut prober = probing_agent(50);
    for (sequence, t) in [1, 2, 3].into_iter().zip([5, 15, 25]) {
        let beat = Header {
            healthy: false,
            ..header(11, 1, sequence)
        };
        let (_, refused) = answered(&mut prober, t, &[sealed(&beat, &[], 50)]);
        assert!(refused.is_empty(), "{refused:?}");
        at(&mut prober, t + 5, &[]);
    }
    assert_eq!(
        answered(&mut prober, 31, &[]).0,
        Reading::Dead(Failure::Declared),
        "the close at 30 read three declaring windows"
    );
    let healthy = sealed(&header(11, 1, 4), &[], 50);
    assert_eq!(
        answered(&mut prober, 32, &[healthy]),
        (Reading::Dead(Failure::Gray), vec![]),
        "a healthy heartbeat admitted since the close"
    );
}

/// The final status [`held_load_status`](super::super::recover::held_load_status) builds for the run `run` of
/// `record`'s shard whose restart wrote `record` and whose bring-up held on the warm load `load`.
fn load_final(
    record: &ShardRecord,
    run: Run,
    load: crate::failover::report::RefusedLoad,
) -> Status {
    load_final_behind(
        crate::failover::report::RecoveryKind::Restart,
        record,
        run,
        load,
    )
}

/// [`load_final`] for a restart whose recovery part completed as `kind`.
fn load_final_behind(
    kind: crate::failover::report::RecoveryKind,
    record: &ShardRecord,
    run: Run,
    load: crate::failover::report::RefusedLoad,
) -> Status {
    let holder = crate::failover::poll::Holder {
        volume: record.active,
        ..crate::failover::takeover::tests::holder_of(host(OWN))
    };
    let mut recovery = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
    recovery.start(kind, 0);
    recovery.complete();
    let exit = Exit::Held {
        recovery: Target::of(record),
    };
    super::super::recover::held_load_status(
        (&holder, record.shard, run),
        (&exit, Some(load)),
        recovery,
        5,
    )
    .expect("a held load's final status")
}

/// [`load_final`] for a warm load refused `unreadable` before its stage.
pub(crate) fn held_load_final(record: &ShardRecord, run: Run) -> Status {
    load_final(record, run, unreadable())
}

/// What a warm load refused `unreadable` before its stage reports of itself.
fn unreadable() -> crate::failover::report::RefusedLoad {
    crate::failover::report::RefusedLoad {
        metadata: crate::failover::report::Metadata::Unloadable,
        refusal: Some(crate::storage::LoadRefusal::Unreadable),
        cause: None,
        class: None,
        retention: None,
        served: 0,
    }
}

/// HELD-RESTART-LATCH for a bring-up held on a refused warm load: its final status seals its entry, at the tenure
/// `(g, 2E)` its restart's bump wrote, with the load's refusal and a served count of zero, while the latch stands,
/// no status kept of the volume for a later report takes its place, and the entry is among the first
/// [`MAX_ENTRIES`] that seal. The three reports read here keep no such status, have room and hold it, two of them
/// past the status's freshness bound. The status gives no heartbeat entry and no progress credit.
///
/// The next incarnation's `Starting` status, with no entry and labelled `held`, keeps the latch, and that of the
/// incarnation behind it, labelled `rerun`, clears it. On a second agent the latch clears on a sync whose record
/// names another owner one attempt above the status's target.
#[test]
fn a_held_load_s_final_status_seals_its_entry_past_the_freshness_bound_with_no_heartbeat_entry() {
    let records = [record(1, OWN, None), record(2, OWN, None)];
    let held = Status {
        io: 50,
        completions: 5,
        ..held_load_final(&records[0], run(7))
    };
    let serving = status(2, Phase::Serving);
    let mut agent = synced(&records, &[held, serving]);
    let fresh = at(&mut agent, H, &[]);
    let (header, beats) = beat_to(&fresh, 11);
    let shards: Vec<u32> = beats.iter().map(|entry| entry.shard.get()).collect();
    assert_eq!(shards, [2], "only the tenured twin gives a heartbeat entry");
    assert_eq!(
        (header.io, header.completions),
        (serving.io, serving.completions),
        "the held status adds no progress credit"
    );
    let tenure = Some((
        records[0].generation,
        ActivatedEpoch::new(2 * records[0].attempts).unwrap(),
    ));
    let of_shard = |entries: Vec<VolumeEntry>| -> Vec<VolumeEntry> {
        let own = entries.into_iter().filter(|entry| entry.shard.get() == 1);
        own.collect()
    };
    for now in [REPORT_US, STALE_US + REPORT_US, 10 * STALE_US] {
        let entries = of_shard(sealed_entries(&mut agent, now, &[], None));
        assert_eq!(entries.len(), 1, "at {now}: {entries:?}");
        let entry = entries[0];
        assert!(entry.held_load(), "at {now}: {entry:?}");
        assert_eq!((entry.tenure, entry.phase), (tenure, Some(Phase::Held)));
        let refusal = Some(crate::storage::LoadRefusal::Unreadable);
        assert_eq!((entry.load_refusal, entry.served), (refusal, Some(0)));
    }
    let starting = |pid: u32| Status {
        ended: Some(if pid == 8 { Ended::Held } else { Ended::Rerun }),
        ..Status::idle(held.shard, held.volume, run(pid), Phase::Starting)
    };
    let next = 11 * STALE_US;
    let after = of_shard(sealed_entries(&mut agent, next, &[starting(8)], None));
    assert_eq!(
        after,
        [held.entry.unwrap()],
        "the next incarnation's Starting status keeps the latch"
    );
    let ended = of_shard(sealed_entries(
        &mut agent,
        next + REPORT_US,
        &[starting(9)],
        None,
    ));
    let third = VolumeEntry {
        phase: Some(Phase::Starting),
        ended: Some(Ended::Rerun),
        ..VolumeEntry::unobserved(held.volume, held.shard)
    };
    assert_eq!(
        ended,
        [third],
        "the Starting status of the incarnation behind it ends the latch's entry and seals the third start"
    );
    let mut agent = synced(&records, &[held]);
    let moved = ShardRecord {
        owner: host(11),
        attempts: records[0].attempts + 1,
        ..records[0]
    };
    let taken = of_shard(sealed_entries(&mut agent, REPORT_US, &[], Some(&[moved])));
    assert_eq!(taken, [], "a sync that names another owner one attempt on");
}

/// A held load's final entry that carries the load's cause and the clock's class encodes and decodes to itself, and
/// the agent seals it in a report with the refusal, the cause and the class it was handed.
#[test]
fn a_held_load_s_entry_with_a_cause_round_trips_and_is_sealed_with_it() {
    use crate::failover::report::{ClockClass, RecoveryKind, RecoveryStatus, RefusedLoad};
    use crate::storage::{LoadCause, LoadRefusal};
    let records = [record(1, OWN, None)];
    let holder = crate::failover::poll::Holder {
        volume: records[0].active,
        ..crate::failover::takeover::tests::holder_of(host(OWN))
    };
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    recovery.start(RecoveryKind::Restart, 0);
    recovery.complete();
    let exit = Exit::Held {
        recovery: Target::of(&records[0]),
    };
    let load = RefusedLoad {
        metadata: crate::failover::report::Metadata::Unloadable,
        refusal: Some(LoadRefusal::Unrestorable),
        cause: Some(LoadCause::Clock),
        class: Some(ClockClass::WriterOrder),
        retention: None,
        served: 0,
    };
    let place = (&holder, records[0].shard, run(7));
    let held = super::super::recover::held_load_status(place, (&exit, Some(load)), recovery, 5)
        .expect("a held load's final status");
    let entry = held.entry.expect("the final status's entry");
    let carried = (
        Some(LoadRefusal::Unrestorable),
        Some(LoadCause::Clock),
        Some(ClockClass::WriterOrder),
    );
    let read = |entry: &VolumeEntry| (entry.load_refusal, entry.load_cause, entry.clock_class);
    assert!(entry.held_load());
    assert_eq!(read(&entry), carried);
    let encoded = entry.encode().expect("the entry encodes");
    assert_eq!(VolumeEntry::decode(&encoded), Ok(entry));
    let mut agent = synced(&records, &[held]);
    let sealed = sealed_entries(&mut agent, REPORT_US, &[], None);
    let own: Vec<VolumeEntry> = (sealed.into_iter())
        .filter(|entry| entry.shard == records[0].shard)
        .collect();
    assert_eq!(own.len(), 1, "{own:?}");
    assert!(own[0].held_load(), "{:?}", own[0]);
    assert_eq!(read(&own[0]), carried);
}

/// A status whose entry names the cause `clock` with no class, or a class beside another cause or none, gives the
/// report no entry, and the report seals with the entry of the host's other volume: the agent's seal is not refused,
/// at the first turn behind the status and again one report past the freshness bound with the other volume alone
/// refreshed. The status is the final one of a held load and, in a second pass, a serving one with its tenure. An
/// agent that hands such an entry to its writer has the whole report refused for it. Each report sealed while the
/// status is fresh counts the entry in `entries_refused`, and the report past the freshness bound counts none.
#[test]
fn an_entry_whose_cause_and_class_do_not_pair_is_left_out_and_the_other_volume_s_entry_seals() {
    use crate::failover::report::ClockClass;
    use crate::storage::{LoadCause, LoadRefusal};
    let records = [record(1, OWN, None), record(2, OWN, None)];
    let other = reporting_status(2);
    let held = held_load_final(&records[0], run(7));
    let serving = reporting_status(1);
    let unpaired = |status: Status, cause, class| Status {
        entry: status.entry.map(|entry| VolumeEntry {
            load_refusal: Some(LoadRefusal::Unrestorable),
            load_cause: cause,
            clock_class: class,
            ..entry
        }),
        ..status
    };
    let clocked = Some(LoadCause::Clock);
    let cases = [
        (
            "a held load, clock with no class",
            unpaired(held, clocked, None),
        ),
        (
            "a held load, a class beside saved",
            unpaired(held, Some(LoadCause::Saved), Some(ClockClass::Contract)),
        ),
        (
            "a tenure, clock with no class",
            unpaired(serving, clocked, None),
        ),
        (
            "a tenure, a class beside no cause",
            unpaired(serving, None, Some(ClockClass::Other)),
        ),
    ];
    let placement = placement();
    let listed = directory(1, &placement);
    let missing = Members::Known { used: 1, limit: 2 };
    for (name, status) in cases {
        let mut agent = agent();
        let turns = [
            (0, &[status, other][..], true, 1),
            (REPORT_US, &[][..], false, 1),
            (STALE_US + 2 * REPORT_US, &[other][..], false, 0),
        ];
        for (sequence, (now, statuses, first, left_out)) in (1..).zip(turns) {
            let inputs = Inputs {
                statuses,
                sync: first.then_some(Synced {
                    records: &records,
                    directory: &listed,
                }),
                clock: clock(now),
                ..Inputs::NONE
            };
            let out = agent.turn(now, inputs);
            assert_eq!(out.seal_refused, None, "{name} at {now}");
            let report = out.report.expect("a report is due");
            let sealed = Reader::default().accept(&report, reader_key).unwrap();
            assert_eq!(sealed.sequence, sequence, "{name} at {now}");
            let shards: Vec<u32> = (sealed.entries.iter())
                .map(|entry| entry.shard.get())
                .collect();
            assert_eq!(shards, [2], "{name} at {now}");
            assert_eq!(sealed.host.producer_missing, missing, "{name} at {now}");
            assert_eq!(out.entries_refused, left_out, "{name} at {now}");
            let counted = sealed.host.entries_refused;
            assert_eq!(counted, Some(left_out), "{name} at {now}");
        }
    }
}

fn beside_a_sound_volume(status: Status) -> Outputs {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let placement = placement();
    let listed = directory(1, &placement);
    let inputs = Inputs {
        statuses: &[status, reporting_status(2)],
        sync: Some(Synced {
            records: &records,
            directory: &listed,
        }),
        clock: clock(0),
        ..Inputs::NONE
    };
    agent().turn(0, inputs)
}

fn sealed_shards(out: &Outputs) -> (Vec<u32>, Members) {
    assert_eq!(out.seal_refused, None);
    let report = out.report.as_ref().expect("a report is due");
    let report = Reader::default().accept(report, reader_key).unwrap();
    assert_eq!(report.sequence, 1, "the writer's first report");
    let shards = (report.entries.iter())
        .map(|entry| entry.shard.get())
        .collect();
    (shards, report.host.producer_missing)
}

/// The heartbeat takes a tenure's volume state from `Status::entry` even when the report's encoding check leaves
/// that entry out.
#[test]
fn an_entry_left_out_of_the_report_still_gives_its_volume_state_to_the_heartbeat() {
    use crate::failover::report::ReportError;
    use crate::storage::{LoadCause, LoadRefusal};
    let serving = reporting_status(1);
    let retired = Status {
        entry: serving.entry.map(|entry| VolumeEntry {
            volume_state: Some(Recorded::Retired),
            load_refusal: Some(LoadRefusal::Unrestorable),
            load_cause: Some(LoadCause::Clock),
            ..entry
        }),
        ..serving
    };
    let stamped = VolumeEntry {
        phase: Some(retired.phase),
        ..retired.entry.unwrap()
    };
    assert_eq!(stamped.encode(), Err(ReportError::Flag));
    let out = beside_a_sound_volume(retired);
    let missing = Members::Known { used: 1, limit: 2 };
    assert_eq!(sealed_shards(&out), (vec![2], missing));
    let (_, entries) = beat_to(&out, 11);
    let mut states: Vec<(u32, VolumeState)> = (entries.iter())
        .map(|entry| (entry.shard.get(), entry.volume))
        .collect();
    states.sort_unstable_by_key(|&(shard, _)| shard);
    assert_eq!(
        states,
        [(1, VolumeState::Retired), (2, VolumeState::Active)],
        "the heartbeat reads the volume state of the entry the report leaves out"
    );
}

#[test]
fn an_entry_with_a_load_cause_and_no_refusal_is_left_out_and_the_other_volume_s_entry_seals() {
    use crate::failover::report::{ClockClass, ReportError};
    use crate::storage::LoadCause;
    let serving = reporting_status(1);
    let caused = Status {
        entry: serving.entry.map(|entry| VolumeEntry {
            load_cause: Some(LoadCause::Clock),
            clock_class: Some(ClockClass::Contract),
            ..entry
        }),
        ..serving
    };
    let stamped = VolumeEntry {
        phase: Some(caused.phase),
        ..caused.entry.unwrap()
    };
    assert_eq!(stamped.encode(), Err(ReportError::Field));
    let missing = Members::Known { used: 1, limit: 2 };
    assert_eq!(
        sealed_shards(&beside_a_sound_volume(caused)),
        (vec![2], missing)
    );
}

#[test]
fn an_entry_that_encodes_only_without_its_status_s_exit_label_is_left_out_and_the_other_volume_s_entry_seals()
 {
    use crate::failover::report::ReportError;
    let held = held_final(&record(1, OWN, Some(11)), run(7));
    let entry = held.entry.expect("the diagnostic entry");
    assert_eq!(entry.encode().map(drop), Ok(()));
    let stopped = Status {
        tenure: entry.tenure,
        ended: Some(Ended::Stopped),
        ..held
    };
    let stamped = VolumeEntry {
        phase: Some(stopped.phase),
        ended: stopped.ended,
        ..entry
    };
    assert_eq!(stamped.encode(), Err(ReportError::Field));
    let missing = Members::Known { used: 1, limit: 2 };
    assert_eq!(
        sealed_shards(&beside_a_sound_volume(stopped)),
        (vec![2], missing)
    );
}

/// A seal lays the count of [`Inputs::attempts`] into each entry of the shard and volume it names that says a
/// count, and changes no other entry. An agent is given the statuses of three shards' volumes, whose entries
/// say 1, 3 and no attempts, in turns a report period apart. With no count given, each entry carries its
/// status's own. With 9 for the first volume, that volume's entry alone reads 9, in the turn that takes the
/// statuses and in one that takes none; with 9 for the volume whose entry says no count, every entry reads
/// what its status says; and with 9 for the first volume under the second's shard, so does every entry. A
/// seal that laid the count into every entry would read 9 for the second volume, and one that laid it where
/// no count stands would report attempts that no status said. In the last turn a seal that matched by the
/// shard alone would read 9 for the second volume, and one that matched by the volume alone 9 for the first.
#[test]
fn a_seal_lays_the_given_attempt_count_into_a_said_count_of_its_own_shard_and_volume_alone() {
    let said = |shard: u32, count: Option<u32>| {
        let mut status = reporting_status(shard);
        let entry = status.entry.as_mut().expect("a status with an entry");
        entry.recovery.attempts = count;
        status
    };
    let statuses = [said(1, Some(1)), said(2, Some(3)), said(3, None)];
    let [first, second, third] = statuses.map(|status| (status.shard, status.volume));
    let own = [Some(1), Some(3), None];
    let turns: [(&str, &[Status], _, _); 5] = [
        ("none given", &statuses, None, own),
        (
            "the first",
            &statuses,
            Some((first, 9)),
            [Some(9), Some(3), None],
        ),
        (
            "the first, no status",
            &[],
            Some((first, 9)),
            [Some(9), Some(3), None],
        ),
        ("the third", &statuses, Some((third, 9)), own),
        (
            "a shard apart",
            &statuses,
            Some(((second.0, first.1), 9)),
            own,
        ),
    ];
    let mut agent = wide_agent();
    for (at, (name, statuses, given, reads)) in (0..).zip(turns) {
        let given = given.map(|((shard, volume), count)| (shard, volume, count));
        let inputs = Inputs {
            statuses,
            attempts: given.as_slice(),
            ..Inputs::NONE
        };
        let report = agent.turn(at * REPORT_US, inputs).report;
        let report = report.expect("a report is due");
        let sealed = Reader::default().accept(&report, reader_key).unwrap();
        let counts: Vec<_> = (sealed.entries.iter())
            .map(|entry| entry.recovery.attempts)
            .collect();
        assert_eq!(counts, reads, "{name}");
    }
}

/// [`Agent::takes`] answers for a status as the receipt and the seal then do with it. `receive` and `takes`
/// read the order and replay rules from one function, and `takes` asks of the entry what the seal asks:
/// this table holds its answer to what the agent then does. Each
/// row asks `takes` of one agent, gives that agent the status in a turn whose seal is due, and reads what
/// the agent did: whether the status took its volume's row at that turn, whether the sealed report carries
/// the status's own entry under its phase and label, and the report's count of refused entries. Each row's
/// entry says its row's number as its attempt count, so no other row's entry reads as its own. The
/// expectations are literals, and `takes` answers true exactly where the status took the row and the report
/// carries its entry. The rows stand on each side of each rule: a tenure's sample again with equal counts is
/// taken, and one whose `io` fell or whose `completions` fell is dropped; a status of an earlier tenure is
/// dropped, and one of a later tenure with lower counts and one of a later incarnation under an earlier
/// tenure are taken; a status of an earlier incarnation is dropped, and one of the same incarnation is
/// taken; an entry that is its status's own and does not encode under the status's exit label is taken by
/// the receipt and left out by the seal, which counts it; a final held status is taken and sealed from its
/// latch; a `Starting` status with no entry of that incarnation is dropped behind it, and one of the next
/// incarnation, and a second one of that, are taken and carry nothing; and the final status of a hold on a
/// collided load, which takes no row and is latched, is sealed from its latch: for that last row alone
/// `takes` answers true where the status stands as its volume's latch and the report carries its entry. A
/// `takes` that answered by another rule than the receipt's or the seal's fails the row on that rule's
/// side.
#[test]
fn takes_answers_for_each_status_as_the_receipt_and_the_seal_then_do() {
    let sample = |nth: u32, run: u32, epoch: u32, (io, completions): (u64, u64)| {
        let serving = reporting_status(1);
        let tenure = ShardGeneration::new(3).zip(ActivatedEpoch::new(epoch));
        let mut entry = VolumeEntry {
            tenure,
            ..serving.entry.expect("the serving entry")
        };
        entry.recovery.attempts = Some(nth);
        Status {
            incarnation: incarnation(run),
            tenure,
            io,
            completions,
            entry: Some(entry),
            ..serving
        }
    };
    let numbered = |nth: u32, status: Status| {
        let mut entry = status.entry.expect("an entry");
        entry.recovery.attempts = Some(nth);
        Status {
            entry: Some(entry),
            ..status
        }
    };
    let held =
        |nth: u32, run_of: u32| numbered(nth, held_final(&record(1, OWN, Some(11)), run(run_of)));
    let unstamped = {
        let held = held(10, 7);
        Status {
            tenure: held.entry.and_then(|entry| entry.tenure),
            ended: Some(Ended::Stopped),
            ..held
        }
    };
    let starting = |run_of: u32| Status {
        ended: Some(Ended::Held),
        ..Status::idle(
            Shard::new(1).unwrap(),
            volume(1),
            run(run_of),
            Phase::Starting,
        )
    };
    let held_load = collided_load_final(&record(1, OWN, Some(11)), run(10));
    // The row's name, its status, whether the receipt takes it, whether the seal carries its entry, and the
    // report's count of refused entries.
    let rows = [
        (
            "a tenure's first sample",
            sample(0, 5, 4, (100, 10)),
            true,
            true,
            0,
        ),
        (
            "the sample again, equal counts",
            sample(1, 5, 4, (100, 10)),
            true,
            true,
            0,
        ),
        (
            "a sample whose io fell",
            sample(2, 5, 4, (99, 10)),
            false,
            false,
            0,
        ),
        (
            "a sample whose completions fell",
            sample(3, 5, 4, (100, 9)),
            false,
            false,
            0,
        ),
        (
            "an earlier tenure",
            sample(4, 5, 2, (500, 50)),
            false,
            false,
            0,
        ),
        (
            "a sample whose counts rose",
            sample(5, 5, 4, (101, 11)),
            true,
            true,
            0,
        ),
        (
            "a later tenure, lower counts",
            sample(6, 5, 6, (1, 1)),
            true,
            true,
            0,
        ),
        (
            "a later incarnation, an earlier tenure",
            sample(7, 6, 2, (0, 0)),
            true,
            true,
            0,
        ),
        (
            "an earlier incarnation",
            sample(8, 5, 6, (900, 900)),
            false,
            false,
            0,
        ),
        (
            "the same incarnation",
            sample(9, 6, 2, (0, 0)),
            true,
            true,
            0,
        ),
        (
            "an entry its status's label refuses",
            unstamped,
            true,
            false,
            1,
        ),
        ("a final held status", held(11, 8), true, true, 0),
        (
            "a start with no entry behind that end",
            starting(8),
            false,
            false,
            0,
        ),
        (
            "a start with no entry, the next incarnation",
            starting(9),
            true,
            false,
            0,
        ),
        (
            "a second start of that incarnation",
            starting(9),
            true,
            false,
            0,
        ),
        (
            "a held load's final status, which takes no row",
            numbered(15, held_load),
            false,
            true,
            0,
        ),
    ];
    let mut agent = agent();
    for (turn, (name, status, took, carried, refused)) in (0..).zip(rows) {
        let now = turn * REPORT_US;
        let said = agent.takes(&status);
        let inputs = Inputs {
            statuses: &[status],
            clock: clock(now),
            wall_us: 1_000,
            ..Inputs::NONE
        };
        let out = agent.turn(now, inputs);
        assert_eq!(out.seal_refused, None, "{name}");
        let report = out.report.as_ref().expect("a report is due each turn");
        let report = Reader::default().accept(report, reader_key).unwrap();
        let row = |kept: &super::Received| kept.status == status && kept.at == now;
        let own = Agent::own_entry(&status).map(|own| Agent::stamped(&status, own));
        let did = (
            agent.statuses.iter().any(row),
            own.is_some_and(|own| report.entries.contains(&own)),
            out.entries_refused,
        );
        assert_eq!(did, (took, carried, refused), "{name}");
        // The last row alone takes no row of its volume: there `takes` answers for the volume's latch.
        let kept = took || (turn == 15 && agent.latched.contains(&status));
        assert_eq!(said, kept && carried, "{name}");
    }
}

/// [`Agent::takes`] answers as the receipt does where INCARNATION-ORDER is read otherwise. The trace gives an
/// agent a status of one incarnation of a volume, asks `takes` of a status of the incarnation below it whose
/// entry is its own and encodes, and gives the agent that status in a turn whose seal is due. With no control
/// armed the receipt drops the status, the report carries no entry of it and `takes` answers false. Under the
/// control that takes a status of an incarnation below its volume's newest, the receipt takes the volume's row
/// for it, the report carries its entry and `takes` answers true. The case rejects a `takes` that holds the
/// order rule apart from the receipt's, in lines that do not read the control: it answers false under the
/// control. A copy of the rule that reads the control as well passes the case.
#[test]
fn takes_answers_as_the_receipt_does_under_the_control_that_takes_an_older_incarnation_s_status() {
    let sample = |run: u32, epoch: u32| {
        let serving = reporting_status(1);
        let tenure = ShardGeneration::new(3).zip(ActivatedEpoch::new(epoch));
        let entry = VolumeEntry {
            tenure,
            ..serving.entry.expect("the serving entry")
        };
        Status {
            incarnation: incarnation(run),
            tenure,
            entry: Some(entry),
            ..serving
        }
    };
    let (newest, late) = (sample(6, 2), sample(5, 4));
    // What `takes` says of the late status ahead of its turn, whether that turn's receipt took the volume's
    // row for it, and whether the turn's report carries its entry.
    let trace = || {
        let mut agent = agent();
        sealed_entries(&mut agent, 0, &[newest], None);
        let said = agent.takes(&late);
        let entries = sealed_entries(&mut agent, REPORT_US, &[late], None);
        let took = agent.statuses.iter().any(|kept| kept.status == late);
        let own = Agent::own_entry(&late).map(|own| Agent::stamped(&late, own));
        (said, took, own.is_some_and(|own| entries.contains(&own)))
    };
    assert_eq!(trace(), (false, false, false), "no control armed");
    let controlled = planted("unordered", trace);
    assert!(fired(), "the plant changed no decision");
    assert_eq!(controlled, (true, true, true), "the control armed");
}

/// A `Held` status with no tenure seals an entry that carries one only in a closed shape. The held load's final
/// status seals its entry; the same status with a serving state on the entry, a served count above zero, no
/// refusal, a tenure other than its target's, no exit label or no target seals none.
#[test]
fn a_held_status_with_no_tenure_seals_a_held_load_s_entry_in_its_shape_alone() {
    let records = [record(1, OWN, None)];
    let held = held_load_final(&records[0], run(7));
    let entry = held.entry.expect("the held load's entry");
    let sealed = |status: Status| {
        let mut agent = synced(&records, &[status]);
        let entries = sealed_entries(&mut agent, REPORT_US, &[], None);
        entries
            .iter()
            .filter(|entry| entry.shard.get() == 1)
            .count()
    };
    assert_eq!(sealed(held), 1, "the held load's final status");
    let with = |entry: VolumeEntry| Status {
        entry: Some(entry),
        ..held
    };
    let later = ActivatedEpoch::new(2 * records[0].attempts + 2).unwrap();
    let rows = [
        (
            "a serving state",
            with(VolumeEntry {
                serving: Some(crate::failover::serving::State::Recovering),
                ..entry
            }),
        ),
        (
            "a served count above zero",
            with(VolumeEntry {
                served: Some(1),
                ..entry
            }),
        ),
        (
            "no refusal",
            with(VolumeEntry {
                load_refusal: None,
                ..entry
            }),
        ),
        (
            "a tenure other than the target's",
            with(VolumeEntry {
                tenure: Some((records[0].generation, later)),
                ..entry
            }),
        ),
        (
            "no exit label",
            Status {
                ended: None,
                ..held
            },
        ),
        (
            "no target",
            Status {
                target: None,
                ..held
            },
        ),
    ];
    for (row, status) in rows {
        assert_eq!(sealed(status), 0, "{row}");
    }
}

/// For a warm load that ended `unloadable` with a refusal, `held_load_status` builds a final status behind a held
/// exit alone: another exit, no load, a served count above zero, a cause and a class that do not pair, the recovery
/// part of an unknown-bump hold and a target at `E = 0` give none. The status it builds has the held restart's form:
/// phase `Held`, no tenure, the held target, the exit label and no count.
#[test]
fn held_load_status_builds_only_the_held_load_s_final_status() {
    use super::super::recover::held_load_status;
    use crate::failover::report::{Metadata, RecoveryKind, RecoveryStatus, RefusedLoad};
    use crate::storage::LoadRefusal;
    let wrote = record(1, OWN, None);
    let target = Target::of(&wrote);
    let holder = crate::failover::poll::Holder {
        volume: wrote.active,
        ..crate::failover::takeover::tests::holder_of(host(OWN))
    };
    let mut completed = RecoveryStatus::NO_ATTEMPT;
    completed.start(RecoveryKind::Restart, 0);
    let mut unknown = completed;
    completed.complete();
    unknown.refuse(unknown_bump(target));
    let held = Exit::Held { recovery: target };
    let load = RefusedLoad {
        metadata: Metadata::Unloadable,
        refusal: Some(LoadRefusal::StaleWrite),
        cause: None,
        class: None,
        retention: None,
        served: 0,
    };
    let built = |exit: &Exit, load, recovery| {
        held_load_status((&holder, wrote.shard, run(7)), (exit, load), recovery, 5)
    };
    let status = built(&held, Some(load), completed).unwrap();
    assert_eq!(
        (status.phase, status.tenure, status.target, status.ended),
        (Phase::Held, None, Some(target), Some(Ended::Held))
    );
    assert_eq!((status.io, status.completions, status.pending), (0, 0, 0));
    let entry = status.entry.unwrap();
    assert!(entry.held_load());
    assert_eq!(
        (
            entry.metadata,
            entry.load_refusal,
            entry.retention,
            entry.served
        ),
        (
            Some(Metadata::Unloadable),
            Some(LoadRefusal::StaleWrite),
            None,
            Some(0)
        )
    );
    assert_eq!(
        entry.tenure,
        crate::failover::report::held_tenure(target),
        "the tenure the restart's bump wrote"
    );
    let clocked = RefusedLoad {
        refusal: Some(LoadRefusal::Unrestorable),
        cause: Some(crate::storage::LoadCause::Clock),
        class: Some(crate::failover::report::ClockClass::Contract),
        ..load
    };
    let clocked = built(&held, Some(clocked), completed)
        .unwrap()
        .entry
        .unwrap();
    assert!(clocked.held_load());
    assert_eq!(
        (
            clocked.load_refusal,
            clocked.load_cause,
            clocked.clock_class
        ),
        (
            Some(LoadRefusal::Unrestorable),
            Some(crate::storage::LoadCause::Clock),
            Some(crate::failover::report::ClockClass::Contract)
        ),
        "the held entry carries the load's cause and the clock's class"
    );
    let unpaired = [
        RefusedLoad {
            refusal: Some(LoadRefusal::Unrestorable),
            cause: Some(crate::storage::LoadCause::Clock),
            class: None,
            ..load
        },
        RefusedLoad {
            cause: Some(crate::storage::LoadCause::Saved),
            class: Some(crate::failover::report::ClockClass::Contract),
            ..load
        },
        RefusedLoad {
            cause: None,
            class: Some(crate::failover::report::ClockClass::MissingInput),
            ..load
        },
    ];
    for load in unpaired {
        assert_eq!(
            built(&held, Some(load), completed),
            None,
            "{load:?}: a cause and a class the entry's code cannot hold"
        );
    }
    assert_eq!(built(&Exit::Stopped, Some(load), completed), None);
    assert_eq!(built(&Exit::Retire(target), Some(load), completed), None);
    assert_eq!(built(&held, None, completed), None);
    let served = RefusedLoad { served: 1, ..load };
    assert_eq!(built(&held, Some(served), completed), None);
    assert_eq!(
        built(&held, Some(load), unknown),
        None,
        "the recovery part of a restart held after an unknown bump"
    );
    let unread = Exit::Held {
        recovery: Target {
            attempts: 0,
            ..target
        },
    };
    assert_eq!(built(&unread, Some(load), completed), None);
}

fn built_under(time: &Source<'_>, watch: WatchBounds) -> Result<Agent, Unbuilt> {
    Agent::new(
        (&HostGate::qualified(), time),
        (host(OWN), BOOT, 500),
        watch,
        keys(host(OWN)),
        reporting(host(OWN), REPORT_US),
    )
}

fn refused_bounds() -> WatchBounds {
    WatchBounds {
        per_tick: 0,
        ..bounds()
    }
}

#[test]
fn an_agent_in_the_initial_time_namespace_is_built_and_its_bounds_are_judged() {
    for time in [Source::INITIAL, Source::SINGLE] {
        let mut agent = built_under(&time, bounds()).unwrap();
        assert!(agent.healthy(0));
        let out = agent.turn(0, Inputs::NONE);
        assert!(out.refused.is_empty() && out.messages.is_empty());
        let refused = Unbuilt::Watch(WatchRefusal::Bounds);
        assert_eq!(built_under(&time, refused_bounds()).err(), Some(refused));
    }
}

#[test]
fn an_agent_in_another_time_namespace_is_refused_ahead_of_its_bounds_check() {
    let other = PROC_TIME_INIT_INO + 1;
    let refused = Unbuilt::TimeNamespace(Refused::Other { inode: other });
    for watch in [bounds(), refused_bounds()] {
        let built = built_under(&Source::reading(other), watch);
        assert_eq!(built.err(), Some(refused));
    }
}

#[test]
fn an_agent_whose_time_namespace_is_unread_is_refused_ahead_of_its_bounds_check() {
    let kind = std::io::ErrorKind::NotFound;
    let refused = Unbuilt::TimeNamespace(Refused::Unverified { kind });
    for watch in [bounds(), refused_bounds()] {
        let built = built_under(&Source::unreadable(kind), watch);
        assert_eq!(built.err(), Some(refused));
    }
}

#[test]
fn an_agent_that_is_not_built_prints_the_line_of_its_refusal() {
    let line = |time: &Source<'_>, watch: WatchBounds| {
        let refused = built_under(time, watch).err();
        refused.map(|refused| refused.to_string())
    };
    let own = bounds;
    assert_eq!(
        line(&Source::reading(4_026_532_916), own()).as_deref(),
        Some(
            "time_namespace::Refused::Other inode=4026532916 initial=4026531834 rule=ONE-TIME-NAMESPACE"
        )
    );
    assert_eq!(
        line(&Source::unreadable(std::io::ErrorKind::NotFound), own()).as_deref(),
        Some(
            "time_namespace::Refused::Unverified kind=NotFound path=/proc/thread-self/ns rule=ONE-TIME-NAMESPACE"
        )
    );
    assert_eq!(
        line(&Source::INITIAL, refused_bounds()).as_deref(),
        Some("WatchRefusal::Bounds")
    );
}

const ATTEMPT_US: u64 = 1_000;

fn waiting(target: Target, outcome: RecoveryOutcome, sampled_us: Option<u64>) -> Status {
    waiting_on(1, target, outcome, sampled_us)
}

fn waiting_on(
    shard: u32,
    target: Target,
    outcome: RecoveryOutcome,
    sampled_us: Option<u64>,
) -> Status {
    let entry = VolumeEntry {
        shard: Shard::new(shard).unwrap(),
        tenure: held_tenure(target),
        recovery: Recovery {
            kind: Some(RecoveryKind::Takeover),
            outcome: Some(outcome),
            attempts: Some(1),
            age_us: Some(ATTEMPT_US),
            ..Recovery::UNAVAILABLE
        },
        ..bare(volume(shard).as_str(), RecordedRole::Standby)
    };
    assert!(entry.waiting_takeover());
    Status {
        target: Some(target),
        entry: Some(entry),
        sampled_us,
        ..status(shard, Phase::Standby)
    }
}

fn sealed_age(out: &Outputs) -> Option<Option<u64>> {
    let report = out.report.as_ref()?;
    let report = Reader::default().accept(report, reader_key).unwrap();
    assert_eq!(report.entries.len(), 1);
    Some(report.entries[0].recovery.age_us)
}

#[test]
fn a_status_s_schema_10_values_seal_as_the_status_carries_them() {
    use crate::failover::report::{Exit, ExitOperation, ExitStatus, Retention};
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let exit = Exit {
        operation: ExitOperation::new([7; 16]).unwrap(),
        status: ExitStatus::Overtaken,
    };
    let account = Retention {
        first_damage: None,
        installed: Some(5),
        omitted: None,
        expired: Some(3),
        held_units: 0,
        failed_units: 0,
        unread_units: 0,
        disputed_units: None,
        disputed_blocks: None,
        suffix_damage: 0,
        suffix_tails: 0,
        suffix_dropped: 0,
        suffix_unread: 0,
        suffix_wide: None,
        slot_superseded: 0,
        slot_withheld: 0,
    };
    let plain = reporting_status(2).entry.unwrap();
    let rows: [(&str, Option<Ended>, VolumeEntry); 4] = [
        ("role-changed", Some(Ended::RoleChanged), plain),
        ("takeover", Some(Ended::Takeover), plain),
        (
            "overtaken",
            None,
            VolumeEntry {
                exit: Some(exit),
                ..plain
            },
        ),
        (
            "a witness beside an expired count and an unknown omitted count",
            None,
            VolumeEntry {
                retention: Some(account),
                witness: Some(true),
                ..plain
            },
        ),
    ];
    for (name, ended, entry) in rows {
        let later = Status {
            entry: Some(entry),
            ended,
            ..reporting_status(2)
        };
        let mut agent = synced(&records, &[reporting_status(1), later]);
        let out = at(&mut agent, REPORT_US, &[]);
        assert_eq!(out.seal_refused, None, "{name}");
        let report = Reader::default()
            .accept(out.report.as_ref().expect(name), reader_key)
            .unwrap();
        assert_eq!(report.schema, 16, "{name}");
        let shards: Vec<_> = report.entries.iter().map(|e| e.shard.get()).collect();
        assert_eq!(shards, [1, 2], "{name}");
        let sealed = VolumeEntry {
            phase: Some(later.phase),
            ended,
            ..entry
        };
        assert_eq!(report.entries[1], sealed, "{name}");
    }
}

#[test]
fn a_status_whose_entry_states_a_count_of_schema_13_seals_its_volume_with_the_count() {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let plain = reporting_status(2).entry.unwrap();
    for count in [0, 7] {
        let later = Status {
            entry: Some(VolumeEntry {
                holds_refused: Some(count),
                ..plain
            }),
            ..reporting_status(2)
        };
        let mut agent = synced(&records, &[reporting_status(1), later]);
        let out = at(&mut agent, REPORT_US, &[]);
        assert_eq!(
            (out.seal_refused, out.entries_refused),
            (None, 0),
            "{count}"
        );
        let sealed = out.report.as_ref().expect("a report");
        let report = Reader::default().accept(sealed, reader_key).unwrap();
        assert_eq!(report.schema, 16);
        let shards: Vec<_> = report.entries.iter().map(|e| e.shard.get()).collect();
        assert_eq!(shards, [1, 2], "{count}");
        let carried = VolumeEntry {
            phase: Some(later.phase),
            holds_refused: Some(count),
            ..plain
        };
        assert_eq!(report.entries[1], carried, "{count}");
    }
}

#[test]
fn a_status_seals_its_volume_at_schema_16_with_the_members_that_its_link_version_carries() {
    use crate::failover::report::{Exceeded, GetRefusals, PutRefusals};
    use crate::host::link::{Message, STATUS_LEN, decode, encode_status};
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let stated = reporting_status(2);
    let mut sent = [0; STATUS_LEN];
    encode_status(&stated, &mut sent).unwrap();
    let behind = 3 + 3 + 4 + 4 + 8 + 22 + 12 + 20 + 6 * 8 + 611;
    let connect = [1, 0, 0, 0, 0, 0, 1, 0xCC, 0xF0];
    let counts: Vec<u8> = (1..=9).flat_map(|at| [0, 0, 1, at]).collect();
    let device: Vec<u8> = (1..=5).flat_map(|at| [0, 0, 0, at, 0, 0, 0, 0]).collect();
    let members = [&connect[..], &counts, &device, &[3]].concat();
    let refused: Vec<u8> = (1..=6).flat_map(|at| [0, 0, 3, at]).collect();
    let later = [&members[..], &[0, 0, 2, 1], &refused].concat();
    let plain = VolumeEntry {
        phase: Some(stated.phase),
        ..stated.entry.unwrap()
    };
    let whole = VolumeEntry {
        connect_us: Some(118_000),
        put_refusals: PutRefusals {
            journal: Some(0x0101),
            class: Some(0x0102),
            slots: Some(0x0103),
            runs: Some(0x0104),
            retired: Some(0x0105),
            client: Some(0x0106),
            other: Some(0x0107),
        },
        fills_waiting: Some(0x0108),
        store_silent: Some(0x0109),
        exceeded: Some(Exceeded {
            volume_iops_us: 1 << 32,
            volume_throughput_us: 2 << 32,
            instance_iops_us: 3 << 32,
            instance_throughput_us: 4 << 32,
        }),
        grown_bytes: Some(5 << 32),
        ..plain
    };
    let latest = VolumeEntry {
        unanswered: Some(0x0201),
        get_refusals: GetRefusals {
            busy: Some(0x0301),
            peer: Some(0x0302),
            table: Some(0x0303),
            reads: Some(0x0304),
            deadline: Some(0x0305),
            followers: Some(0x0306),
        },
        ..whole
    };
    for (version, members, carried) in [
        (15_u16, &[][..], plain),
        (16, &members, whole),
        (17, &later, latest),
    ] {
        let mut status = [&sent[..behind], members, &sent[STATUS_LEN - 8..]].concat();
        status[..2].copy_from_slice(&version.to_be_bytes());
        let Ok(Message::Status(read)) = decode(&status) else {
            panic!("a status of link version {version} reads");
        };
        let mut agent = synced(&records, &[reporting_status(1), *read]);
        let out = at(&mut agent, REPORT_US, &[]);
        assert_eq!((out.seal_refused, out.entries_refused), (None, 0));
        let sealed = out.report.as_ref().expect("a report");
        let report = Reader::default().accept(sealed, reader_key).unwrap();
        assert_eq!((report.schema, report.entries.len()), (16, 2));
        assert_eq!(report.entries[1], carried, "link version {version}");
    }
}

#[test]
fn a_waiting_standby_s_takeover_age_counts_from_the_clock_reading_it_was_sampled_at() {
    let records = [record(1, 11, Some(OWN))];
    let target = Target::of(&records[0]);
    let sealed = |sampled_us: Option<u64>, turns: &[u64]| {
        let mut agent = synced(&records, &[]);
        for &turn in turns {
            at(&mut agent, turn, &[]);
        }
        let out = agent.turn(
            REPORT_US,
            Inputs {
                statuses: &[waiting(target, RecoveryOutcome::Running, sampled_us)],
                clock: clock(REPORT_US),
                ..Inputs::NONE
            },
        );
        sealed_age(&out).expect("a report")
    };
    const STALL_US: u64 = REPORT_US / 2;
    assert_eq!(sealed(Some(0), &[]), Some(ATTEMPT_US + REPORT_US));
    assert_eq!(
        sealed(Some(0), &[STALL_US]),
        Some(ATTEMPT_US + REPORT_US),
        "a turn between the sample and the publication shortens no age"
    );
    assert_eq!(sealed(Some(STALL_US), &[]), Some(ATTEMPT_US + STALL_US));
    for unread in [None, Some(REPORT_US + 1)] {
        assert_eq!(sealed(unread, &[]), None, "sampled at {unread:?}");
    }
}

/// The observer's own part of a turn at `now` that takes no nomination away: a trusted clock and a serving process.
fn sound(now: u64) -> (Clock, Phase) {
    (clock(now), Phase::Serving)
}

/// Each report from 60 on: its time, the refusal's age and whether [`Watch::revalidate`] mints a witness then. `reads`
/// gives probers 21 and 22's readings of owner 11, `beats` its heartbeats, and `own` the observer's clock and the
/// phase of its own process of shard 2, whose hold makes the observer unhealthy.
fn refused_seals(
    until: u64,
    reads: impl Fn(u64) -> [Reading; 2],
    beats: impl Fn(u64) -> Option<Header>,
    own: impl Fn(u64) -> (Clock, Phase),
) -> Vec<(u64, Option<u64>, bool)> {
    refused_seals_beside(|_| Some(true), until, reads, beats, own)
}

fn refused_seals_beside(
    health_of_12_and_14: impl Fn(u64) -> Option<bool>,
    until: u64,
    reads: impl Fn(u64) -> [Reading; 2],
    beats: impl Fn(u64) -> Option<Header>,
    own: impl Fn(u64) -> (Clock, Phase),
) -> Vec<(u64, Option<u64>, bool)> {
    let records = [
        record(1, 11, Some(OWN)),
        record(2, OWN, Some(11)),
        record(3, 12, None),
        record(4, 14, None),
    ];
    let target = Target::of(&records[0]);
    let mut agent = synced(&records, &[]);
    let mut seals = Vec::new();
    for now in (H..=until).step_by(H as usize) {
        let requests: Vec<_> = agent.watch().probes().collect();
        let votes: Vec<_> = (requests.into_iter())
            .flat_map(|request| {
                let voted = [21, 22].into_iter().zip(reads(now));
                voted.map(move |(prober, read)| answer(request, prober, host(OWN), read))
            })
            .collect();
        let others = [12, 14].into_iter().filter_map(|owner| {
            health_of_12_and_14(now).map(|healthy| Header {
                healthy,
                ..header(owner, 1, now / H)
            })
        });
        let beats: Vec<_> = (beats(now).into_iter().chain(others))
            .map(|beat| sealed(&beat, &[], OWN))
            .collect();
        let (clock, phase) = own(now);
        let waits = waiting(target, RecoveryOutcome::Refused, Some(now));
        let out = agent.turn(
            now,
            Inputs {
                statuses: &[waits, status(2, phase)],
                heartbeats: &slices(&beats),
                probes: &slices(&votes),
                clock,
                ..Inputs::NONE
            },
        );
        assert_eq!((&out.refused, &out.probes_refused), (&vec![], &vec![]));
        let mints = (agent.kept.iter()).any(|kept| {
            (agent
                .watch
                .revalidate(&kept.nominated, now, clock, phase != Phase::Held))
            .is_some()
        });
        let sealed = sealed_age(&out).filter(|_| now >= 60);
        seals.extend(sealed.map(|age| (now, age, mints)));
    }
    seals
}

fn lapsing(now: u64) -> [Reading; 2] {
    match now.is_multiple_of(REPORT_US) {
        true => [Reading::Unknown; 2],
        false => [SILENT; 2],
    }
}

#[test]
fn a_silent_owner_s_refusal_keeps_its_age_at_seals_that_each_meet_a_lapsed_quorum() {
    let seals = refused_seals(300, lapsing, |_| None, sound);
    let expected: Vec<_> = (60..=300)
        .step_by(REPORT_US as usize)
        .map(|at| (at, Some(ATTEMPT_US), false))
        .collect();
    assert_eq!(seals, expected);
}

#[test]
fn each_sign_of_a_living_owner_takes_the_age_from_the_next_sealed_refusal() {
    type Reads = fn(u64) -> [Reading; 2];
    type Beats = fn(u64) -> Option<Header>;
    let vetoed: Reads = |now| match now {
        50 => [SILENT, Reading::Alive],
        _ => [SILENT; 2],
    };
    let lapsed: Reads = |now| match now {
        ..=80 => [SILENT; 2],
        _ => [Reading::Unknown; 2],
    };
    let healthy: Beats = |now| (now >= 50).then(|| header(11, 1, now / H));
    let stalled: Beats = |now| {
        let beat = header(11, 1, now / H);
        (now >= 40).then_some(Header {
            io: 1,
            completions: 1,
            ..beat
        })
    };
    let returned: Beats = |now| {
        let beat = header(11, 1, now / H);
        [10, 20, 30, 80, 90].contains(&now).then_some(Header {
            io: 1,
            completions: 1,
            ..beat
        })
    };
    let silent: Reads = |_| [SILENT; 2];
    let stood = Some(ATTEMPT_US);
    let rows: [(&str, Reads, Beats, [Option<u64>; 4]); 5] = [
        ("silence", silent, |_| None, [stood; 4]),
        (
            "a vote ALIVE at 50",
            vetoed,
            |_| None,
            [None, stood, stood, stood],
        ),
        ("heartbeats with progress", silent, healthy, [None; 4]),
        ("heartbeats with none", silent, stalled, [None; 4]),
        (
            "no quorum and two empty windows, gray at 120 and silent from 130",
            lapsed,
            returned,
            [None, None, None, stood],
        ),
    ];
    for (row, reads, beats, ages) in rows {
        let seals = refused_seals(150, reads, beats, sound);
        let read: Vec<_> = seals.iter().map(|&(at, age, _)| (at, age)).collect();
        let expected: Vec<_> = [60, 90, 120, 150].into_iter().zip(ages).collect();
        assert_eq!(read, expected, "{row}: {seals:?}");
    }
}

/// From 60 on the quorum has lapsed in every row, so no row mints a witness and the first row's age rests on the
/// lapsed quorum alone.
#[test]
fn a_lapsed_quorum_excuses_no_other_refusal_and_no_heartbeat_of_the_owner() {
    type Reads = fn(u64) -> [Reading; 2];
    type Beats = fn(u64) -> Option<Header>;
    type Own = fn(u64) -> (Clock, Phase);
    let lapsed: Reads = |now| match now {
        ..60 => [SILENT; 2],
        _ => [Reading::Unknown; 2],
    };
    let gray: Reads = |now| match now {
        ..60 => [SILENT; 2],
        _ => [Reading::Dead(Failure::Gray), Reading::Unknown],
    };
    let one: Reads = |now| match now {
        ..60 => [SILENT; 2],
        _ => [SILENT, Reading::Unknown],
    };
    let none: Beats = |_| None;
    let alternate: Beats = |now| {
        let arrives = [50, 70, 90].contains(&now);
        arrives.then(|| header(11, 1, now / H))
    };
    let untrusted: Own = |now| match now {
        ..60 => sound(now),
        _ => (Clock::Untrusted, Phase::Serving),
    };
    let ahead: Own = |now| match now {
        ..60 => sound(now),
        _ => (clock(now + 1), Phase::Serving),
    };
    let unhealthy: Own = |now| match now {
        ..60 => sound(now),
        _ => (clock(now), Phase::Held),
    };
    let stood = Some(ATTEMPT_US);
    let rows: [(&str, Reads, Beats, Own, Option<u64>); 9] = [
        ("no vote counts", lapsed, none, sound, stood),
        ("one vote counts", one, none, sound, stood),
        ("no vote, an untrusted clock", lapsed, none, untrusted, None),
        ("one vote, an untrusted clock", one, none, untrusted, None),
        (
            "no vote, a clock ahead of the turn",
            lapsed,
            none,
            ahead,
            None,
        ),
        (
            "no vote, an unhealthy observer",
            lapsed,
            none,
            unhealthy,
            stood,
        ),
        (
            "one vote, an unhealthy observer",
            one,
            none,
            unhealthy,
            stood,
        ),
        ("one gray vote", gray, none, sound, None),
        (
            "a heartbeat in every other window",
            lapsed,
            alternate,
            sound,
            None,
        ),
    ];
    for (row, reads, beats, own, age) in rows {
        let seals = refused_seals(90, reads, beats, own);
        assert_eq!(seals.last(), Some(&(90, age, false)), "{row}: {seals:?}");
    }

    type Health = fn(u64) -> Option<bool>;
    let declared: Beats = |now| {
        Some(Header {
            healthy: false,
            ..header(11, 1, now / H)
        })
    };
    let declaring: Health = |now| Some(now < 50);
    let falling_silent: Health = |now| (now <= 50).then_some(true);
    let rows: [(&str, Beats, Health, Option<u64>); 3] = [
        ("a declared suspicion", declared, |_| Some(true), stood),
        (
            "a declared suspicion, braked by three declarations",
            declared,
            declaring,
            None,
        ),
        (
            "an observer that suspects itself on three silent owners",
            none,
            falling_silent,
            None,
        ),
    ];
    for (row, beats, health, age) in rows {
        let seals = refused_seals_beside(health, 90, lapsed, beats, sound);
        let expected = [(60, stood, false), (90, age, false)];
        assert_eq!(seals, expected, "{row}");
    }
}

#[test]
fn a_nomination_of_one_shard_keeps_no_age_of_another_shard_s_refusal_at_the_same_tenure() {
    let records = [record(1, 11, Some(OWN)), record(2, 12, Some(OWN))];
    let targets = [Target::of(&records[0]), Target::of(&records[1])];
    assert_eq!(held_tenure(targets[0]), held_tenure(targets[1]));
    for (silent, heard, ages) in [
        (11, 12, [Some(ATTEMPT_US), None]),
        (12, 11, [None, Some(ATTEMPT_US)]),
    ] {
        let mut agent = synced(&records, &[]);
        let mut read = None;
        for now in (H..=60).step_by(H as usize) {
            let refused = RecoveryOutcome::Refused;
            let votes = dead_votes(&agent);
            let out = agent.turn(
                now,
                Inputs {
                    statuses: &[
                        waiting_on(1, targets[0], refused, Some(now)),
                        waiting_on(2, targets[1], refused, Some(now)),
                    ],
                    heartbeats: &slices(&[sealed(&header(heard, 1, now / H), &[], OWN)]),
                    probes: &slices(&votes),
                    clock: clock(now),
                    ..Inputs::NONE
                },
            );
            if let Some(report) = &out.report {
                let report = Reader::default().accept(report, reader_key).unwrap();
                let age = |shard: u32| {
                    (report.entries.iter())
                        .find(|entry| entry.shard == Shard::new(shard).unwrap())
                        .map(|entry| entry.recovery.age_us)
                };
                read = age(1).zip(age(2)).map(|(one, two)| (now, [one, two]));
            }
        }
        assert_eq!(read, Some((60, ages)), "owner {silent} is silent");
    }
}

#[test]
fn a_new_agent_and_a_refusal_of_an_earlier_attempt_seal_no_age_and_a_running_attempt_keeps_its_own()
{
    let records = [record(1, 11, Some(OWN))];
    let target = Target::of(&records[0]);
    let earlier = Target {
        attempts: target.attempts - 1,
        ..target
    };
    let sampled = |agent: &mut Agent, at: u64, waits: Status| {
        let out = agent.turn(
            at,
            Inputs {
                statuses: &[waits],
                clock: clock(at),
                ..Inputs::NONE
            },
        );
        sealed_age(&out).expect("a report")
    };
    let seals = |agent: &mut Agent, at: u64, target: Target, outcome: RecoveryOutcome| {
        sampled(agent, at, waiting(target, outcome, Some(at)))
    };
    let refused = RecoveryOutcome::Refused;
    for (row, of, sample, age) in [
        ("the nominated attempt", target, Some(60), Some(ATTEMPT_US)),
        (
            "sampled ahead of the seal",
            target,
            Some(55),
            Some(ATTEMPT_US + 5),
        ),
        ("with no sample", target, None, None),
        ("sampled behind the seal", target, Some(61), None),
        ("an earlier attempt", earlier, Some(60), None),
    ] {
        let (mut agent, _) = nominated(&records, &[status(1, Phase::Standby)]);
        at(&mut agent, 50, &[]);
        let sealed = sampled(&mut agent, 60, waiting(of, refused, sample));
        assert_eq!(sealed, age, "{row}");
    }
    let mut agent = synced(&records, &[]);
    for now in [10, 20] {
        at(&mut agent, now, &[]);
    }
    let waits = waiting(target, refused, Some(REPORT_US));
    assert_eq!(sampled(&mut agent, REPORT_US, waits), None);
    for now in [30, 40] {
        let votes = dead_votes(&agent);
        at(&mut agent, now, &votes);
    }
    at(&mut agent, 50, &[]);
    let kept = sampled(&mut agent, 2 * REPORT_US, waits);
    let aged = ATTEMPT_US + REPORT_US;
    assert_eq!(kept, Some(aged), "behind the new agent's own nomination");
    let mut agent = synced(&records, &[]);
    assert_eq!(seals(&mut agent, REPORT_US, target, refused), None);
    let running = seals(&mut agent, 2 * REPORT_US, target, RecoveryOutcome::Running);
    assert_eq!(running, Some(ATTEMPT_US));
}

#[test]
fn a_seal_past_the_last_status_s_life_holds_no_entry_and_a_fresh_refusal_ages_to_the_seal() {
    const WINDOW: u64 = STALE_US / 3;
    const SAMPLED: u64 = WINDOW / 4;
    const PUBLISHES: u64 = 5;
    const SEALS: u64 = 10;
    let mut watch = bounds();
    let (detect, arbiter) = (&mut watch.detect, &mut watch.arbiter);
    for of in [
        &mut detect.h,
        &mut detect.jitter,
        &mut detect.peer_grace,
        &mut detect.dwell,
        &mut arbiter.h,
        &mut arbiter.holder_grace,
        &mut arbiter.dwell,
    ] {
        *of *= WINDOW / H;
    }
    let records = [record(1, 11, Some(OWN))];
    let target = Target::of(&records[0]);
    let placement = placement();
    for lag in 0..PUBLISHES {
        let mut agent = Agent::new(
            (&HostGate::qualified(), &Source::INITIAL),
            (host(OWN), BOOT, 500),
            watch,
            keys(host(OWN)),
            reporting(host(OWN), SEALS * WINDOW),
        )
        .unwrap();
        let mut seals = Vec::new();
        for window in 0..=6 * SEALS {
            let now = window * WINDOW;
            let sampled_us = now.checked_sub(SAMPLED);
            let waits = [waiting(target, RecoveryOutcome::Refused, sampled_us)];
            let publishes = (window + lag).is_multiple_of(PUBLISHES);
            let votes = dead_votes(&agent);
            let out = agent.turn(
                now,
                Inputs {
                    statuses: if publishes { &waits } else { &[] },
                    probes: &slices(&votes),
                    clock: clock(now),
                    sync: (window == 0).then_some(Synced {
                        records: &records,
                        directory: &directory(1, &placement),
                    }),
                    ..Inputs::NONE
                },
            );
            if let Some(report) = out.report.filter(|_| window > 0) {
                let report = Reader::default().accept(&report, reader_key).unwrap();
                let entry = report.entries.first();
                seals.push((window, entry.map(|entry| entry.recovery.age_us)));
            }
        }
        let age_us = ATTEMPT_US + SAMPLED + lag * WINDOW;
        let entry = (lag * WINDOW <= STALE_US).then_some(Some(age_us));
        let expected: Vec<_> = (1..=6).map(|at| (at * SEALS, entry)).collect();
        assert_eq!(seals, expected, "{lag} windows behind the last status");
    }
}

pub(crate) fn unheld_parked(shard: u32) -> Status {
    use crate::failover::report::{
        Recovery, RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryOutcome,
    };
    let (at, on) = (Shard::new(shard).unwrap(), volume(shard));
    let recovery = Recovery {
        kind: Some(RecoveryKind::Restart),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::Unheld),
        next: Some(RecoveryNext::Hold),
        attempts: Some(1),
        age_us: None,
        ..Recovery::UNAVAILABLE
    };
    let entry = VolumeEntry {
        role: Some(RecordedRole::Owner),
        recovery,
        ..VolumeEntry::unobserved(on, at)
    };
    Status {
        entry: Some(entry),
        ended: Some(Ended::Refused),
        ..Status::idle(at, on, run(shard), Phase::Parked)
    }
}

#[test]
fn an_unheld_parked_status_reads_silent_once_its_receipt_is_older_than_the_restart_grace() {
    let grace = RESTART_GRACE_US;
    let named = [record(1, OWN, Some(11))];
    let unheld = unheld_parked(1);
    assert!(health(&named, &[unheld], grace), "at the grace");
    assert!(!health(&named, &[unheld], grace + 1), "past the grace");
    let unnamed = [record(1, OWN, None), record(2, 12, Some(11))];
    assert!(health(&unnamed, &[unheld], grace + 1), "no standby");
    let entryless = Status {
        entry: None,
        ..unheld
    };
    let mut suffix_only = unheld;
    let part = &mut suffix_only.entry.as_mut().unwrap().recovery;
    part.check = Some(crate::failover::report::RecoveryCheck::SuffixOnly);
    let tenured = Status {
        tenure: Some((
            ShardGeneration::new(3).unwrap(),
            ActivatedEpoch::new(4).unwrap(),
        )),
        ..unheld
    };
    let of = |entry: VolumeEntry| Status {
        entry: Some(entry),
        ..unheld
    };
    let own = unheld.entry.unwrap();
    let another_volume = of(VolumeEntry {
        volume: volume(2),
        ..own
    });
    let another_shard = of(VolumeEntry {
        shard: Shard::new(2).unwrap(),
        ..own
    });
    let entry_tenured = of(VolumeEntry {
        tenure: tenured.tenure,
        ..own
    });
    let retire = Status {
        ended: Some(Ended::Retire),
        ..unheld
    };
    let replacement = of(VolumeEntry {
        role: Some(RecordedRole::Replacement),
        ..own
    });
    let shape = crate::failover::report::tests::replacement_restarting().1[0];
    assert_eq!(
        (shape.role, shape.phase, shape.ended, shape.tenure),
        (
            Some(RecordedRole::Replacement),
            Some(Phase::Parked),
            Some(Ended::Retire),
            None
        )
    );
    assert_eq!(shape.recovery.outcome, own.recovery.outcome);
    assert_eq!(shape.recovery.check, own.recovery.check);
    let restarting = Status {
        ended: shape.ended,
        entry: Some(VolumeEntry {
            volume: own.volume,
            shard: own.shard,
            ..shape
        }),
        ..unheld
    };
    let closing = Status {
        phase: Phase::Closing,
        ..unheld
    };
    let rows = [
        ("entryless", entryless),
        ("suffix-only", suffix_only),
        ("tenured", tenured),
        ("another volume's entry", another_volume),
        ("another shard's entry", another_shard),
        ("an entry that keeps a tenure", entry_tenured),
        ("the label retire", retire),
        ("a replacement's entry", replacement),
        ("the report's replacement-restarting shape", restarting),
        ("a closing status with the no-holder entry", closing),
    ];
    let stale: Vec<&str> = (rows.iter())
        .filter(|(_, parked)| !health(&named, &[*parked], STALE_US))
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(stale, [""; 0], "each row reads healthy at 3 s");
    let exempt: Vec<&str> = (rows.iter())
        .filter(|(_, parked)| health(&named, &[*parked], 10 * grace))
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(exempt, [""; 0], "each row reads unhealthy at ten graces");
    let mut agent = synced(&named, &[unheld]);
    let mut now = 0;
    while now <= 2 * grace {
        now += super::STATUS_US;
        let inputs = Inputs {
            statuses: &[unheld],
            clock: clock(now),
            ..Inputs::NONE
        };
        drop(agent.turn(now, inputs));
        assert!(agent.healthy(now), "a standing park at {now}");
    }
    assert!(agent.healthy(now + grace), "stopped, at the grace");
    assert!(!agent.healthy(now + grace + 1), "stopped, past the grace");
}

#[test]
fn the_agent_tells_an_unheld_park_s_entry_from_an_early_end_s_and_a_waiting_standby_s() {
    use crate::failover::report::{Recovery, RecoveryKind, RecoveryOutcome, held_tenure};
    let records = [
        record(1, OWN, Some(11)),
        record(2, OWN, Some(11)),
        record(3, 11, Some(OWN)),
    ];
    let parked = Status {
        io: 7,
        completions: 5,
        ..unheld_parked(1)
    };
    let (second, third) = (Shard::new(2).unwrap(), Shard::new(3).unwrap());
    let early = Status {
        io: 3,
        completions: 2,
        ended: Some(Ended::Rerun),
        entry: Some(VolumeEntry {
            role: Some(RecordedRole::Owner),
            ..VolumeEntry::unobserved(volume(2), second)
        }),
        ..Status::idle(second, volume(2), run(2), Phase::Starting)
    };
    let target = Target::of(&records[2]);
    let waiting = Status {
        target: Some(target),
        entry: Some(VolumeEntry {
            shard: third,
            tenure: held_tenure(target),
            recovery: Recovery {
                kind: Some(RecoveryKind::Takeover),
                outcome: Some(RecoveryOutcome::Refused),
                attempts: Some(1),
                age_us: Some(1_000),
                ..Recovery::UNAVAILABLE
            },
            ..bare(volume(3).as_str(), RecordedRole::Standby)
        }),
        ..Status::idle(third, volume(3), run(3), Phase::Standby)
    };
    assert!(waiting.entry.unwrap().waiting_takeover());
    let mut agent = synced(&records, &[parked, early, waiting]);
    let out = at(&mut agent, REPORT_US, &[]);
    let report = Reader::default()
        .accept(out.report.as_ref().unwrap(), reader_key)
        .unwrap();
    let sealed: Vec<_> = (report.entries.iter())
        .map(|entry| {
            let tenured = entry.tenure.is_some();
            (entry.shard.get(), entry.phase, entry.role, tenured)
        })
        .collect();
    let owner = Some(RecordedRole::Owner);
    assert_eq!(
        sealed,
        [
            (1, Some(Phase::Parked), owner, false),
            (2, Some(Phase::Starting), owner, false),
            (3, Some(Phase::Standby), Some(RecordedRole::Standby), true),
        ]
    );
    assert_eq!(
        report.host.producer_missing,
        Members::Known { used: 1, limit: 2 },
        "the park's entry credits its owned role and the early end's leaves its role missing"
    );
    let (header, entries) = beat_to(&out, 11);
    assert!(entries.is_empty(), "{entries:?}");
    assert_eq!(
        (header.io, header.completions),
        (0, 0),
        "a status with no tenure adds no progress"
    );
    assert!(header.healthy);
}

/// [`load_final`] for a warm load that ended `ending`, `collided` or `metadata-failed`, behind an account that names
/// no damage.
pub(crate) fn unrefused_load_final(
    record: &ShardRecord,
    run: Run,
    ending: crate::failover::report::Metadata,
) -> Status {
    let load = crate::failover::report::RefusedLoad {
        metadata: ending,
        refusal: None,
        cause: None,
        class: None,
        retention: Some(crate::failover::report::tests::undamaged(0)),
        served: 0,
    };
    let last = load_final(record, run, load);
    assert_eq!(last.entry.and_then(|entry| entry.metadata), Some(ending));
    last
}

/// [`unrefused_load_final`] for a warm load that ended `collided`.
pub(crate) fn collided_load_final(record: &ShardRecord, run: Run) -> Status {
    unrefused_load_final(record, run, crate::failover::report::Metadata::Collided)
}

/// `held_load_status` builds the final status of a hold on a load that ended `collided` or `metadata-failed` behind
/// its account: the held load's form, with the ending's own label, no refusal, no cause and the account the load
/// decided, here one that names a first damage. It builds none for either ending with no account, and none for an
/// unloadable ending that carries no refusal.
#[test]
fn held_load_status_builds_a_collided_or_metadata_failed_load_s_final_status_behind_its_account() {
    use super::super::recover::held_load_status;
    use crate::failover::report::{Metadata, RecoveryKind, RecoveryStatus, RefusedLoad};
    let wrote = record(1, OWN, None);
    let target = Target::of(&wrote);
    let holder = crate::failover::poll::Holder {
        volume: wrote.active,
        ..crate::failover::takeover::tests::holder_of(host(OWN))
    };
    let mut completed = RecoveryStatus::NO_ATTEMPT;
    completed.start(RecoveryKind::Restart, 0);
    completed.complete();
    let held = Exit::Held { recovery: target };
    let built =
        |load| held_load_status((&holder, wrote.shard, run(7)), (&held, load), completed, 5);
    let account = crate::failover::report::alarm_tests::controls::retention_damage().fault;
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        let load = RefusedLoad {
            metadata: ending,
            refusal: None,
            cause: None,
            class: None,
            retention: account,
            served: 0,
        };
        let status = built(Some(load)).expect("the final status");
        assert_eq!(
            (status.phase, status.tenure, status.target, status.ended),
            (Phase::Held, None, Some(target), Some(Ended::Held)),
            "{ending:?}"
        );
        let entry = status.entry.unwrap();
        assert!(entry.held_unrefused_load(), "{ending:?}: {entry:?}");
        assert_eq!(
            (entry.metadata, entry.load_refusal, entry.load_cause),
            (Some(ending), None, None),
            "{ending:?}"
        );
        assert_eq!(
            (entry.retention, entry.served),
            (account, Some(0)),
            "{ending:?}"
        );
        let unaccounted = RefusedLoad {
            retention: None,
            ..load
        };
        assert_eq!(built(Some(unaccounted)), None, "{ending:?}: no account");
    }
    let unrefused = RefusedLoad {
        metadata: Metadata::Unloadable,
        refusal: None,
        cause: None,
        class: None,
        retention: account,
        served: 0,
    };
    assert_eq!(
        built(Some(unrefused)),
        None,
        "an unloadable ending with no refusal"
    );
}

/// HOST-HEALTH reads a bring-up held on a collided or metadata-failed load by the statuses the agent held before
/// its final status. The agent holds the incarnation's `Starting` status, received at time 0, and takes the final
/// status one report period later: the status latches and the report of that turn holds its entry, the volume's row
/// stays the `Starting` one, and the host reads healthy when that row is one restart grace old and unhealthy one
/// microsecond later, as it does for the same incarnation with no final status. An unloadable hold's final status
/// takes the row and the host reads unhealthy at once.
#[test]
fn a_collided_load_s_final_status_latches_and_leaves_its_volume_s_row_and_the_health_bit() {
    use crate::failover::report::Metadata;
    let records = [record(1, OWN, Some(11))];
    let (shard, volume) = (records[0].shard, records[0].active);
    let starting = Status::idle(shard, volume, run(7), Phase::Starting);
    let onset = |last: Option<Status>| {
        let statuses: Vec<Status> = last.into_iter().collect();
        read_at_t(&records, &[starting], &statuses)
    };
    let silent = onset(None);
    let from_the_grace = healthy_until(RESTART_GRACE_US + 1);
    assert_eq!(
        silent,
        (vec![], Some((run(7), Phase::Starting)), from_the_grace),
        "no final status: silence one grace behind the Starting status"
    );
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        let last = unrefused_load_final(&records[0], run(7), ending);
        let (entries, row, healthy) = onset(Some(last));
        assert_eq!(entries, [last.entry.unwrap()], "{ending:?}");
        assert!(entries[0].held_unrefused_load(), "{ending:?}");
        assert_eq!((row, healthy), (silent.1, silent.2), "{ending:?}");
    }
    let unloadable = held_load_final(&records[0], run(7));
    let (entries, row, healthy) = onset(Some(unloadable));
    assert_eq!(entries, [unloadable.entry.unwrap()]);
    assert_eq!(
        (row, healthy),
        (Some((run(7), Phase::Held)), [false; 5]),
        "an unloadable hold's final status takes the row"
    );
}

/// The statuses the agent's caller takes in one turn from a cell that took `published` in that order: two takes,
/// stopping at the first that gives none, which leave the cell empty.
fn taken(published: &[Status]) -> Vec<Status> {
    let cell = super::super::link::StatusCell::default();
    assert!(published.iter().all(|status| cell.publish(*status)));
    let taken = std::iter::from_fn(|| cell.take()).take(2).collect();
    assert!(!cell.waiting(), "two takes leave the cell empty");
    taken
}

/// What an agent reads that synced `records` and kept `kept` at time 0 and takes `taken` at `T`, one report period
/// later: the entries that turn seals, the row of the first record's volume, and the health bit at `T`, `G`,
/// `G + 1`, `T + G` and `T + G + 1`, where `G` is the restart grace.
fn read_at_t(
    records: &[ShardRecord],
    kept: &[Status],
    taken: &[Status],
) -> (Vec<VolumeEntry>, Option<(Run, Phase)>, [bool; 5]) {
    let mut agent = synced(records, kept);
    let entries = sealed_entries(&mut agent, REPORT_US, taken, None);
    let row = row_of(&agent, records[0].active);
    (entries, row, instants().map(|now| agent.healthy(now)))
}

/// The instants at which [`read_at_t`] reads the health bit.
fn instants() -> [u64; 5] {
    let (t, g) = (REPORT_US, RESTART_GRACE_US);
    [t, g, g + 1, t + g, t + g + 1]
}

/// The health bit at [`instants`] for a host that reads unhealthy from `onset` on.
fn healthy_until(onset: u64) -> [bool; 5] {
    instants().map(|now| now < onset)
}

/// The final status of a hold on a collided or metadata-failed load that the agent takes with no status of its
/// incarnation ahead of it leaves the row the agent kept. The agent syncs and keeps `kept` at time 0 and takes the
/// final status alone at `T`. The status latches, so the turn seals its entry alone, and it takes no row and
/// starts no count. Beside a predecessor's `Starting` row the host reads unhealthy from `G + 1`, once that row's
/// receipt at 0 is more than the grace `G` old; beside no row it reads unhealthy from `G + 1` as well, once the
/// role's unreported run, which began at 0, is that old.
///
/// The final status counts in INCARNATION-ORDER: a predecessor's status that arrives behind it is dropped, so the
/// latch and the row stand. Both hold for a load that ended `collided` and for one that ended `metadata-failed`.
#[test]
fn a_collided_load_s_final_status_taken_with_no_status_of_its_incarnation_ahead_leaves_the_row_the_agent_kept()
 {
    use crate::failover::report::Metadata;
    let records = [record(1, OWN, Some(11))];
    let (shard, volume) = (records[0].shard, records[0].active);
    let (t, g) = (REPORT_US, RESTART_GRACE_US);
    let idle = |phase: Phase| Status::idle(shard, volume, run(6), phase);
    let kept_row = Some((run(6), Phase::Starting));
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        let last = unrefused_load_final(&records[0], run(7), ending);
        for (kept, row) in [(vec![idle(Phase::Starting)], kept_row), (vec![], None)] {
            assert_eq!(
                read_at_t(&records, &kept, &[last]),
                (vec![last.entry.unwrap()], row, healthy_until(g + 1)),
                "{ending:?} beside {row:?}"
            );
        }
        let mut agent = synced(&records, &[idle(Phase::Starting)]);
        sealed_entries(&mut agent, t, &[last], None);
        let late = sealed_entries(&mut agent, 2 * t, &[idle(Phase::Closing)], None);
        assert_eq!(late, [last.entry.unwrap()], "a predecessor's late status");
        assert_eq!(row_of(&agent, volume), kept_row);
    }
}

/// The final status of a hold on a collided or metadata-failed load waits in a slot of its own in the status cell,
/// so it replaces no untaken status of its incarnation, and the health bit turns when it turns for the same hold
/// with no final status. The agent syncs and keeps `kept` at time 0. At `T` its caller takes the cell twice and
/// leaves it empty: the untaken status alone, or that status and the final status behind it. Either way the
/// untaken status takes the row at `T`. The final status, where it comes behind that one, latches and takes no row,
/// and the turn seals its entry alone; with no final status the turn seals the entry of a start that began short,
/// or none. HOST-HEALTH reads a row silent once its receipt is more than the grace `G` old, so a row received
/// at `T` turns the bit at `T + G + 1`, and it reads a non-serving row that carries the exit label `held` as held
/// at once, at `T`. Six orders, each with the same onset beside the final status as with none:
///
/// - a predecessor's `Starting` row and an untaken `Starting`: `T + G + 1`;
/// - the incarnation's own `Starting` row and an untaken `Standby`: `T + G + 1`;
/// - a predecessor's `Starting` row and an untaken `Starting` that carries the exit label `held`: `T`;
/// - a predecessor's `Closing` row and an untaken `Starting`: `T + G + 1`;
/// - no row and an untaken `Starting`: `T + G + 1`;
/// - a predecessor's `Starting` row that carries the exit label `held` and an untaken `Starting`: `T + G + 1`.
///
/// A cell of one slot, in which the final status replaced the untaken one, leaves the row the agent kept at 0 and
/// fails each order on the row. Each order holds for both endings.
#[test]
fn a_collided_load_s_final_status_behind_an_untaken_status_leaves_the_health_bit_s_onset() {
    use crate::failover::report::Metadata;
    let records = [record(1, OWN, Some(11))];
    let (shard, volume) = (records[0].shard, records[0].active);
    let (t, g) = (REPORT_US, RESTART_GRACE_US);
    let idle = |pid: u32, phase: Phase| Status::idle(shard, volume, run(pid), phase);
    let starting = idle(7, Phase::Starting);
    let labelled = |status: Status| Status {
        ended: Some(Ended::Held),
        ..status
    };
    let predecessor = idle(6, Phase::Starting);
    let short = |ended: Option<Ended>| VolumeEntry {
        phase: Some(Phase::Starting),
        ended,
        ..VolumeEntry::unobserved(volume, shard)
    };
    let orders = [
        (vec![predecessor], starting, t + g + 1, vec![short(None)]),
        (vec![starting], idle(7, Phase::Standby), t + g + 1, vec![]),
        (
            vec![predecessor],
            labelled(starting),
            t,
            vec![short(Some(Ended::Held))],
        ),
        (
            vec![idle(6, Phase::Closing)],
            starting,
            t + g + 1,
            vec![short(None)],
        ),
        (vec![], starting, t + g + 1, vec![]),
        (
            vec![labelled(predecessor)],
            starting,
            t + g + 1,
            vec![short(None)],
        ),
    ];
    for (order, (kept, untaken, onset, sealed)) in orders.into_iter().enumerate() {
        let (row, healthy) = (Some((untaken.run(), untaken.phase)), healthy_until(onset));
        assert_eq!(
            read_at_t(&records, &kept, &taken(&[untaken])),
            (sealed, row, healthy),
            "order {order}: no final status"
        );
        for ending in [Metadata::Collided, Metadata::MetadataFailed] {
            let last = unrefused_load_final(&records[0], run(7), ending);
            assert_eq!(
                read_at_t(&records, &kept, &taken(&[untaken, last])),
                (vec![last.entry.unwrap()], row, healthy),
                "order {order}: the final status, {ending:?}"
            );
        }
    }
}

/// The status cell keeps the final status of a hold on a collided or metadata-failed load in its second slot. A take
/// gives an untaken status of the first slot ahead of it, the cell reads as waiting until the take that leaves both
/// slots empty, and a publication or a take that the held cell refuses changes neither slot. A status that
/// `Agent::follows` does not name goes to the first slot and replaces an untaken one there, an unloadable hold's
/// final status included, and so does a status that carries the final entry under another phase, with no exit label,
/// with no target or with a tenure of its own: the slot follows the agent's whole test of the final status. A later
/// final status of the second slot replaces a waiting one.
///
/// A successor's `Starting` status published while the final status waits discards it: one take gives the successor's
/// status and leaves the cell empty. A status of the final status's own incarnation that goes to the first slot
/// discards nothing in the second: both wait, and two takes give them in the slots' order.
#[test]
fn the_status_cell_gives_a_collided_load_s_final_status_behind_an_untaken_status() {
    use crate::failover::report::Metadata;
    let records = [record(1, OWN, Some(11))];
    let starting = |pid: u32| {
        Status::idle(
            records[0].shard,
            records[0].active,
            run(pid),
            Phase::Starting,
        )
    };
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        let last = unrefused_load_final(&records[0], run(7), ending);
        let cell = super::super::link::StatusCell::default();
        assert!(cell.publish(starting(7)) && cell.publish(last));
        {
            let _held = cell.hold();
            assert!(!cell.publish(starting(8)) && cell.take().is_none());
        }
        assert_eq!((cell.take(), cell.waiting()), (Some(starting(7)), true));
        assert_eq!((cell.take(), cell.waiting()), (Some(last), false));
        assert_eq!(taken(&[last]), [last], "{ending:?}: alone");
        let later = unrefused_load_final(&records[0], run(8), ending);
        assert_eq!(taken(&[last, later]), [later], "{ending:?}: a later one");
        let departures: [fn(&mut Status); 4] = [
            |status| status.phase = Phase::Parked,
            |status| status.ended = None,
            |status| status.target = None,
            |status| status.tenure = status.entry.unwrap().tenure,
        ];
        for (at, depart) in departures.into_iter().enumerate() {
            let mut departed = last;
            depart(&mut departed);
            let replaced = taken(&[departed, starting(7)]);
            assert_eq!(replaced, [starting(7)], "{ending:?}: departure {at}");
        }
        assert!(cell.publish(last) && cell.publish(starting(8)));
        let successor = (cell.take(), cell.waiting());
        assert_eq!(successor, (Some(starting(8)), false), "{ending:?}");
        let own = taken(&[last, starting(7)]);
        assert_eq!(own, [starting(7), last], "{ending:?}: its own incarnation");
    }
    let unloadable = held_load_final(&records[0], run(7));
    assert_eq!(taken(&[starting(7), unloadable]), [unloadable]);
}

/// Behind a cleared latch no report holds the entry of a row its incarnation's status replaced. A waiting
/// standby's status stands fresh with its entry when the volume's next incarnation publishes `Starting` and then
/// hands over the final status of a hold on a collided load. The agent takes both in one turn: the `Starting`
/// status takes the row and the final status latches. A sync that lists the record two attempts past the status's
/// target clears the latch, and the report of that turn holds no entry of the volume, since the `Starting` row
/// carries none. A cell in which the final status replaced the `Starting` one leaves the standby's row, and that
/// report holds the standby's entry again.
#[test]
fn a_cleared_latch_of_a_collided_load_brings_back_no_entry_of_a_row_its_incarnation_replaced() {
    let records = [record(2, OWN, Some(11))];
    let waiting = waiting_status(2);
    let next = run(waiting.pid + 1);
    let starting = Status::idle(waiting.shard, waiting.volume, next, Phase::Starting);
    let last = collided_load_final(&records[0], next);
    let mut agent = synced(&records, &[waiting]);
    let latched = sealed_entries(&mut agent, REPORT_US, &taken(&[starting, last]), None);
    assert_eq!(latched, [last.entry.unwrap()], "while the latch stands");
    let moved = ShardRecord {
        attempts: records[0].attempts + 2,
        ..records[0]
    };
    let at = 2 * REPORT_US;
    assert!(at < STALE_US, "the standby's status is fresh");
    let cleared = sealed_entries(&mut agent, at, &[], Some(&[moved]));
    let second = VolumeEntry {
        phase: Some(Phase::Starting),
        ..VolumeEntry::unobserved(starting.volume, starting.shard)
    };
    assert_eq!(
        cleared,
        [second],
        "the second start's entry and none of the replaced row"
    );
}

/// The heartbeat reads the row of the incarnation that held. A predecessor's serving status stands fresh, with a
/// tenure and a pending count, when the volume's next incarnation publishes `Starting` and then hands over the
/// final status of a hold on a collided load. The agent takes both in one turn, so the row is the `Starting` one:
/// the heartbeat of that turn holds no entry and a pending count of zero. A cell in which the final status
/// replaced the `Starting` one leaves the predecessor's row, and the heartbeat carries its tenure's entry and its
/// pending count.
#[test]
fn a_heartbeat_behind_a_collided_load_s_final_status_reads_its_incarnation_s_row() {
    let records = [record(1, OWN, Some(11))];
    let serving = status(1, Phase::Serving);
    assert!(serving.tenure.is_some() && serving.pending > 0);
    let next = run(serving.pid + 1);
    let starting = Status::idle(serving.shard, serving.volume, next, Phase::Starting);
    let last = collided_load_final(&records[0], next);
    let mut agent = synced(&records, &[serving]);
    let out = agent.turn(
        H,
        Inputs {
            statuses: &taken(&[starting, last]),
            clock: clock(H),
            ..Inputs::NONE
        },
    );
    let (header, entries) = beat_to(&out, 11);
    assert_eq!((entries.len(), header.pending), (0, 0));
}

/// The latch of a hold on a collided load keeps no row. Behind the `Starting` status and the final status, a lagging
/// sync of a record older than the restart's read names another owner, so the records stop listing the role while
/// the latch stands: the `Starting` row leaves once it is older than the restart grace, as it does with no latch.
/// When the current record returns, the role starts an unreported run of a full grace, so the host reads healthy
/// through one grace behind that sync and unhealthy one microsecond later. An unloadable hold's latch keeps its row
/// through the same syncs, and the host reads unhealthy when the record returns.
///
/// Each latch reads the row of its own volume. With a collided latch on one volume and an unloadable latch on a
/// second, a lagging sync that finds both rows older than the grace leaves the second volume's row and drops the
/// first's: a sync that let any latch keep every row would keep both, and one that let a collided latch end every
/// latch's keeping would drop both.
#[test]
fn a_collided_load_s_latch_keeps_no_row_past_the_grace_of_a_role_the_records_stop_listing() {
    let records = [record(1, OWN, Some(11))];
    let volume = records[0].active;
    let starting = Status::idle(records[0].shard, volume, run(7), Phase::Starting);
    let older = ShardRecord {
        attempts: records[0].attempts - 1,
        owner: host(11),
        standby: None,
        ..records[0]
    };
    let late = RESTART_GRACE_US + 2 * REPORT_US;
    let back = late + REPORT_US;
    let run_of = |last: Option<Status>| {
        let mut agent = synced(&records, &[starting]);
        let statuses: Vec<Status> = last.into_iter().collect();
        sealed_entries(&mut agent, REPORT_US, &statuses, None);
        let lagging = sealed_entries(&mut agent, late, &[], Some(&[older]));
        let row = row_of(&agent, volume);
        let returned = sealed_entries(&mut agent, back, &[], Some(&records));
        let healthy = [back, back + RESTART_GRACE_US, back + RESTART_GRACE_US + 1];
        (
            [lagging.len(), returned.len()],
            row,
            healthy.map(|now| agent.healthy(now)),
        )
    };
    let unlatched = run_of(None);
    assert_eq!(
        unlatched,
        ([0, 0], None, [true, true, false]),
        "no final status: the row leaves and the role's run starts when the record returns"
    );
    let unloadable = run_of(Some(held_load_final(&records[0], run(7))));
    assert_eq!(
        unloadable,
        ([1, 1], Some((run(7), Phase::Held)), [false, false, false]),
        "an unloadable hold's latch keeps its row"
    );
    let both = [records[0], record(2, OWN, Some(11))];
    let other = both[1].active;
    let lagging = both.map(|record| ShardRecord {
        attempts: record.attempts - 1,
        owner: host(11),
        standby: None,
        ..record
    });
    use crate::failover::report::Metadata;
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        let last = unrefused_load_final(&records[0], run(7), ending);
        assert_eq!(
            run_of(Some(last)),
            ([1, 1], unlatched.1, unlatched.2),
            "{ending:?}: the latch stands and keeps no row"
        );
        let finals = [last, held_load_final(&both[1], run(8))];
        let mut agent = synced(&both, &[starting]);
        sealed_entries(&mut agent, REPORT_US, &finals, None);
        let sealed = sealed_entries(&mut agent, back, &[], Some(&lagging));
        assert_eq!(sealed.len(), 2, "{ending:?}: both latches stand");
        assert_eq!(
            (row_of(&agent, volume), row_of(&agent, other)),
            (None, Some((run(8), Phase::Held))),
            "{ending:?}: each latch reads its own volume's row"
        );
    }
}

/// A report holds at most one entry a volume, and the report's codec refuses a second. A waiting standby's status
/// carries an entry of its volume, which the report holds until the final status of a bring-up held on a collided
/// load latches beside that row, which it does not replace. With the latch standing and a place for it within the
/// entry cap, the report holds the final entry alone for that volume though the standby's status is still fresh,
/// where sealing the row's entry beside it would leave the turn with no report. The health bit dates the process
/// from the standby's status: silent once that status is more than one grace old.
///
/// The latch hides the rows of its own volume alone, and the agent goes on to the statuses behind the final one.
/// A second volume's serving status arrives in the same turn behind the final status: the report holds that
/// volume's entry with the count the later status carries. A filter that read any latch for every volume would
/// leave the entry out, and an agent that stopped at the final status would seal the earlier count.
#[test]
fn a_collided_load_s_latched_entry_is_its_volume_s_one_entry_beside_a_fresh_row() {
    let records = [record(2, OWN, Some(11)), record(3, OWN, None)];
    let waiting = waiting_status(2);
    let volume = waiting.volume;
    assert!(waiting.entry.is_some_and(|entry| entry.volume == volume));
    let serving = reporting_status(3);
    use crate::failover::report::Metadata;
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        let mut agent = synced(&records, &[waiting, serving]);
        let of = |entries: &[VolumeEntry],
                  volume: VolumeId|
         -> Vec<(Option<RecordedRole>, Option<u64>)> {
            let own = entries.iter().filter(|entry| entry.volume == volume);
            own.map(|entry| (entry.role, entry.served)).collect()
        };
        let before = sealed_entries(&mut agent, REPORT_US, &[], None);
        assert_eq!(before.len(), 2, "one entry a volume");
        assert_eq!(
            (of(&before, volume), of(&before, serving.volume)),
            (
                vec![(Some(RecordedRole::Standby), None)],
                vec![(Some(RecordedRole::Owner), None)]
            ),
            "the standby's own entry and the serving owner's"
        );
        let collided = unrefused_load_final(&records[0], waiting.run(), ending);
        let later = Status {
            entry: serving.entry.map(|entry| VolumeEntry {
                served: Some(9),
                ..entry
            }),
            ..serving
        };
        let taken = 2 * REPORT_US;
        assert!(
            taken < STALE_US,
            "the standby's status is fresh at the take"
        );
        let entries = sealed_entries(&mut agent, taken, &[collided, later], None);
        let own: Vec<VolumeEntry> = (entries.iter().filter(|entry| entry.volume == volume))
            .copied()
            .collect();
        assert_eq!(own, [collided.entry.unwrap()], "the final entry alone");
        assert_eq!(
            (entries.len(), of(&entries, serving.volume)),
            (2, vec![(Some(RecordedRole::Owner), Some(9))]),
            "the other volume's entry, from the status taken behind the final one"
        );
        assert_eq!(
            row_of(&agent, volume),
            Some((waiting.run(), Phase::Standby))
        );
        let healthy = [taken, RESTART_GRACE_US, RESTART_GRACE_US + 1];
        assert_eq!(
            healthy.map(|now| agent.healthy(now)),
            [true, true, false],
            "silence dates from the standby's status"
        );
    }
}

/// The shards whose entries `entries` holds, in shard order.
fn shards_held(entries: &[VolumeEntry]) -> Vec<u32> {
    let mut shards: Vec<u32> = entries.iter().map(|entry| entry.shard.get()).collect();
    shards.sort_unstable();
    shards
}

/// The report behind a final status that latches at the entry cap: the shards it holds and the entry of the latched
/// volume. An agent before its first sync holds a fresh row for each of shards 1 to [`MAX_ENTRIES`] + 1, in that
/// order and in one pass, each with an entry that seals, so its report holds shards 1 to [`MAX_ENTRIES`] and leaves
/// the last row's entry out. The next incarnation of shard 5's volume then hands over the final status `last`
/// builds, which latches, and the agent seals the report read here in the turn that takes it.
fn full_report_behind(last: fn(&ShardRecord, Run) -> Status) -> (Vec<u32>, Option<VolumeEntry>) {
    let cut = MAX_ENTRIES as u32 + 1;
    let rows: Vec<Status> = (1..=cut).map(reporting_status).collect();
    let mut agent = wide_agent();
    let full = sealed_entries(&mut agent, 0, &rows, None);
    assert_eq!(shards_held(&full), (1..cut).collect::<Vec<_>>());
    let held = last(&record(5, OWN, None), run(rows[4].pid + 1));
    let entries = sealed_entries(&mut agent, REPORT_US, &[held], None);
    let own = entries.iter().find(|entry| entry.volume == held.volume);
    (shards_held(&entries), own.copied())
}

/// The latch of a hold on a collided load costs its volume no place that its fresh row holds. Its final status
/// takes no row, and its volume's fresh row holds a place among the first [`MAX_ENTRIES`] rows that seal: the report
/// behind the latch holds the volume, with the final entry, and leaves out the row it left out before. A seal that
/// chains the latch behind the rows of its pass seals that last row's entry and none of the latched volume.
#[test]
fn a_collided_load_s_latch_keeps_its_volume_s_place_in_a_full_report() {
    let (shards, own) = full_report_behind(collided_load_final);
    assert_eq!(
        shards,
        (1..=MAX_ENTRIES as u32).collect::<Vec<_>>(),
        "the latched volume, and not the row the cap left out"
    );
    assert!(
        own.is_some_and(|entry| entry.held_unrefused_load()),
        "{own:?}"
    );
}

/// At the entry cap each latch keeps the place of its own rule. An agent before its first sync holds a fresh row
/// for each of shards 1 to [`MAX_ENTRIES`] + 1, in that order and in one pass, each with an entry that seals. One
/// turn then takes two final statuses that latch. Shard 5's is a restart held at a named check, of the incarnation
/// of its volume's row, so it leaves that row as it stood: its latch stands behind the rows of the pass, where the
/// cap leaves it out, and the row gives no candidate. Shard 7's is a hold on a collided load, of the next
/// incarnation, which takes no row: its latch stands at its volume's row. The report holds every shard but 5 in the
/// rows' order, with the hold's final entry for shard 7 between the entries of shards 6 and 8. A seal that puts the
/// refusal's latch at its row's place holds shard 5 and leaves the last row out, a seal that chains every latch
/// behind the rows of its pass in the order in which the latches were set holds shard 5's latch and no entry of
/// shard 7, and a seal that puts the hold's latch behind the rows and ahead of the refusal's seals shard 7's entry
/// last.
#[test]
fn a_refusal_s_latch_stands_behind_its_pass_and_a_collided_load_s_at_its_row_in_a_full_report() {
    let cut = MAX_ENTRIES as u32 + 1;
    let rows: Vec<Status> = (1..=cut).map(reporting_status).collect();
    let mut agent = wide_agent();
    let full = sealed_entries(&mut agent, 0, &rows, None);
    assert_eq!(shards_held(&full), (1..cut).collect::<Vec<_>>());
    let refused = first_report(&record(5, OWN, None), rows[4].pid);
    let collided = collided_load_final(&record(7, OWN, None), run(rows[6].pid + 1));
    let entries = sealed_entries(&mut agent, REPORT_US, &[refused, collided], None);
    let sealed: Vec<u32> = entries.iter().map(|entry| entry.shard.get()).collect();
    assert_eq!(
        sealed,
        (1..5).chain(6..=cut).collect::<Vec<_>>(),
        "the rows of the pass with the hold's latch at its row, and not the refusal's latch"
    );
    let own = entries.iter().find(|entry| entry.volume == collided.volume);
    assert_eq!(own.copied(), collided.entry, "the hold's final entry");
}

/// A refusal's latch stands behind the rows of its own pass and ahead of the next pass's rows. An agent syncs
/// records that list shards 1 to [`MAX_ENTRIES`] and holds a fresh row for each of shards 1 to [`MAX_ENTRIES`] + 1,
/// in that order, each with an entry that seals: the report holds the listed shards and leaves the unlisted row's
/// entry out. Shard 5's restart then ends held at a named check, in the incarnation of its volume's row, so its
/// final status leaves that row as it stood and latches. The report of the turn that takes it holds the other
/// listed rows' entries in their order, then the latch's final entry, and leaves the unlisted row's out. A seal
/// that puts the refusal's latch behind the rows of both passes seals the unlisted row's entry and none of shard 5,
/// and a seal that puts it at its row's place seals shard 5's entry between the entries of shards 4 and 6.
#[test]
fn a_refusal_s_latch_stands_behind_its_listed_pass_and_ahead_of_an_unlisted_row_in_a_full_report() {
    let listed = MAX_ENTRIES as u32;
    let records: Vec<ShardRecord> = (1..=listed)
        .map(|shard| record(shard, OWN, Some(11)))
        .collect();
    let rows: Vec<Status> = (1..=listed + 1).map(reporting_status).collect();
    let mut agent = wide_agent();
    let full = sealed_entries(&mut agent, 0, &rows, Some(&records));
    assert_eq!(shards_held(&full), (1..=listed).collect::<Vec<_>>());
    let refused = first_report(&records[4], rows[4].pid);
    let entries = sealed_entries(&mut agent, REPORT_US, &[refused], None);
    let sealed: Vec<u32> = entries.iter().map(|entry| entry.shard.get()).collect();
    assert_eq!(
        sealed,
        (1..5).chain(6..=listed).chain([5]).collect::<Vec<_>>(),
        "the listed rows, then the refusal's latch, and not the unlisted row"
    );
    assert_eq!(
        entries.last().copied(),
        refused.entry,
        "the refusal's final entry"
    );
}

/// A latch whose final status took its volume's row stands behind the rows of its own pass while that row is fresh,
/// so a final status that takes the place of a row with no entry costs no sealing row of its pass a place. An agent
/// before its first sync holds a fresh row for each of shards 1 to [`MAX_ENTRIES`] + 1, in that order and in one
/// pass, and shard 5's row is the `Starting` status of its incarnation, which carries no entry: the report holds the
/// [`MAX_ENTRIES`] other shards. The held restart's final status of that incarnation then takes shard 5's row and
/// latches, and the report of the turn that takes it holds the same shards and no entry of the latched volume. A
/// seal that puts a latch at its own fresh row's place also where the row that its final status replaced sealed no
/// entry seals the latch's entry and leaves the last row's out.
///
/// Once shard 1's row is stale and the others are fresh again, one row fewer seals, and the latch's final entry
/// takes the place left. A seal that never offers the latch leaves that place empty.
#[test]
fn a_held_restart_s_latch_that_adds_a_listing_takes_no_place_of_its_own_pass_in_a_full_report() {
    let cut = MAX_ENTRIES as u32 + 1;
    let mut rows: Vec<Status> = (1..=cut).map(reporting_status).collect();
    let fifth = rows[4];
    rows[4] = Status::idle(fifth.shard, fifth.volume, fifth.run(), Phase::Starting);
    let kept: Vec<u32> = (1..5).chain(6..=cut).collect();
    let mut agent = wide_agent();
    let before = sealed_entries(&mut agent, 0, &rows, None);
    assert_eq!(shards_held(&before), kept, "the row seals none");
    let held = held_final(&record(5, OWN, None), fifth.run());
    let full = sealed_entries(&mut agent, REPORT_US, &[held], None);
    assert_eq!(shards_held(&full), kept, "the latch takes no place");
    let fewer: Vec<Status> = (2..5).chain(6..=cut).map(reporting_status).collect();
    let free = sealed_entries(&mut agent, STALE_US + REPORT_US, &fewer, None);
    assert_eq!(
        shards_held(&free),
        (2..=cut).collect::<Vec<_>>(),
        "the latch takes the place that shard 1 left"
    );
    let own = free.iter().find(|entry| entry.volume == held.volume);
    assert_eq!(own.copied(), held.entry, "the held restart's final entry");
}

/// The latch of a hold on a collided load that has no row to stand at costs no candidate of either pass a place.
/// [`MAX_ENTRIES`] - 1 listed rows seal, the listed role of shard [`MAX_ENTRIES`] holds a fresh row that seals no
/// entry, and one unlisted row seals, so the report holds [`MAX_ENTRIES`] entries, the unlisted row's among them.
/// The listed volume then takes the final status of a hold
/// on a collided load, which latches and takes no row: the next report holds the same volumes and no entry of the
/// latched one, and the latch's entry seals once a listed row has gone stale and left a place free. The row that
/// seals no entry carries none, or carries one that does not encode. A seal that puts the latch at the place of a
/// row that seals no entry, or behind the rows of the listed pass, seals the latch's entry in the full report and
/// leaves the unlisted row's out.
#[test]
fn a_latch_that_adds_a_listing_takes_no_other_volume_s_place_in_a_full_report() {
    use crate::failover::report::ClockClass;
    use crate::storage::LoadCause;
    let latched = MAX_ENTRIES as u32;
    let unlisted = latched + 1;
    let records: Vec<ShardRecord> = (1..=latched)
        .map(|shard| record(shard, OWN, Some(11)))
        .collect();
    let role = &records[latched as usize - 1];
    let serving = reporting_status(latched);
    let unencodable = Status {
        entry: serving.entry.map(|entry| VolumeEntry {
            load_cause: Some(LoadCause::Clock),
            clock_class: Some(ClockClass::Contract),
            ..entry
        }),
        ..serving
    };
    let starting = Status::idle(role.shard, role.active, serving.run(), Phase::Starting);
    let forms = [
        ("no entry", starting),
        ("an entry that does not encode", unencodable),
    ];
    for (name, row) in forms {
        let sealing = (1..latched).chain([unlisted]).map(reporting_status);
        let rows: Vec<Status> = sealing.clone().chain([row]).collect();
        let mut agent = wide_agent();
        let before = sealed_entries(&mut agent, 0, &rows, Some(&records));
        let kept: Vec<u32> = (1..latched).chain([unlisted]).collect();
        assert_eq!(shards_held(&before), kept, "{name}: the row seals none");
        let last = collided_load_final(role, row.run());
        let full = sealed_entries(&mut agent, REPORT_US, &[last], None);
        assert_eq!(shards_held(&full), kept, "{name}: the latch takes no place");
        let fewer: Vec<Status> = sealing.skip(1).collect();
        let free = sealed_entries(&mut agent, STALE_US + REPORT_US, &fewer, None);
        let own = free.iter().find(|entry| entry.volume == role.active);
        assert_eq!(
            shards_held(&free),
            (2..=unlisted).collect::<Vec<_>>(),
            "{name}"
        );
        assert!(
            own.is_some_and(|entry| entry.held_unrefused_load()),
            "{name}: {own:?}"
        );
    }
}

/// A latch whose final status took its volume's row keeps its pass once that row is stale. Of [`MAX_ENTRIES`] listed
/// roles, the one in the middle holds the row of a held restart's final status, which latches; the other listed rows
/// and one unlisted row stay fresh. Read past the freshness bound behind the held row's receipt, the report holds
/// the other listed rows' entries in their order, then the latch's final entry, and leaves the unlisted row's out:
/// the latch stands behind the rows of the listed pass and ahead of every unlisted row. A seal that puts the latch
/// ahead of its pass's rows, or at the stale row's own place, holds the same shards in another order.
#[test]
fn a_held_restart_s_latch_keeps_its_listed_pass_once_its_row_is_stale() {
    let listed = MAX_ENTRIES as u32;
    let (latched, unlisted) = (listed / 2, listed + 1);
    let records: Vec<ShardRecord> = (1..=listed)
        .map(|shard| record(shard, OWN, Some(11)))
        .collect();
    let held = held_final(&records[latched as usize - 1], run(latched));
    let mut rows: Vec<Status> = (1..=unlisted).map(reporting_status).collect();
    rows[latched as usize - 1] = held;
    let mut agent = wide_agent();
    sync_at(&mut agent, 0, &records, &rows);
    rows.remove(latched as usize - 1);
    let entries = sealed_entries(&mut agent, STALE_US + REPORT_US, &rows, None);
    let sealed: Vec<u32> = entries.iter().map(|entry| entry.shard.get()).collect();
    assert_eq!(
        sealed,
        (1..latched)
            .chain(latched + 1..=listed)
            .chain([latched])
            .collect::<Vec<_>>(),
        "the other listed rows, then the listed latch, and not the unlisted row"
    );
    assert_eq!(entries.last().copied(), held.entry, "the final entry");
}

fn first_report(record: &ShardRecord, pid: u32) -> Status {
    use crate::failover::restart::{Check, Failed};
    refused_final(record, run(pid), Check::FirstReport(Failed(None)))
}

fn starting_behind(record: &ShardRecord, pid: u32, ended: Option<Ended>) -> Status {
    Status {
        ended,
        ..Status::idle(record.shard, record.active, run(pid), Phase::Starting)
    }
}

fn held_entries(agent: &mut Agent, now: u64, statuses: &[Status]) -> usize {
    let entries = sealed_entries(agent, now, statuses, None);
    let held = entries.iter().filter(|entry| entry.held_shape().is_some());
    held.count()
}

#[test]
fn a_starting_status_whose_label_is_not_held_ends_a_latch_whose_successor_the_cell_lost() {
    use super::super::link::StatusCell;
    let records = [record(1, OWN, None)];
    for (label, kept) in [(Ended::Rerun, 0), (Ended::Held, 1)] {
        let cell = StatusCell::default();
        let mut agent = synced(&records, &[first_report(&records[0], 7)]);
        assert_eq!(held_entries(&mut agent, REPORT_US, &[]), 1, "{label:?}");
        assert!(cell.publish(starting_behind(&records[0], 8, Some(Ended::Held))));
        assert!(cell.publish(starting_behind(&records[0], 9, Some(label))));
        let taken: Vec<Status> = cell.take().into_iter().collect();
        assert_eq!(taken.len(), 1, "the cell kept run 9's status alone");
        assert_eq!(
            held_entries(&mut agent, 2 * REPORT_US, &taken),
            kept,
            "run 8 ended {label:?} behind a Starting status the agent never took"
        );
    }
}

#[test]
fn a_starting_status_delivered_again_behind_its_own_final_status_changes_no_latch_and_no_row() {
    let records = [record(1, OWN, Some(11))];
    let volume = records[0].active;
    let moved = [ShardRecord {
        attempts: records[0].attempts + 2,
        ..records[0]
    }];
    let other = [record(2, OWN, Some(11))];
    // During restart grace, `agent.healthy(now)` returns `false` for `held_final` and `true` for `first_report`.
    let finals = [
        (held_final(&records[0], run(8)), false),
        (first_report(&records[0], 8), true),
    ];
    type History<'a> = (
        &'a str,
        Option<&'a [ShardRecord]>,
        &'a [&'a [ShardRecord]],
        bool,
    );
    let histories: [History<'_>; 3] = [
        ("the latch stands", None, &[], true),
        ("a sync dropped the latch", None, &[&other, &records], false),
        ("a sync kept the latch unset", Some(&moved), &[], false),
    ];
    for ((last, healthy), (history, with, later, stands)) in
        (finals.iter()).flat_map(|last| histories.iter().map(move |history| (*last, *history)))
    {
        let name = format!("{:?}, {history}", last.entry.unwrap().held_shape());
        let starting = starting_behind(&records[0], 8, None);
        let mut agent = synced(&records, &[starting]);
        sealed_entries(&mut agent, REPORT_US, &[last], with);
        let mut now = REPORT_US;
        for sync in later {
            now += REPORT_US;
            sealed_entries(&mut agent, now, &[], Some(sync));
        }
        now += REPORT_US;
        let row = |agent: &Agent| {
            let kept = agent
                .statuses
                .iter()
                .find(|kept| kept.status.volume == volume);
            kept.map(|kept| (kept.status.phase, kept.at))
        };
        let (before, latched) = (row(&agent), agent.latched.clone());
        assert_eq!(latched.len(), usize::from(stands), "{name}");
        assert_eq!(agent.healthy(now), healthy, "{name}");
        sealed_entries(&mut agent, now, &[starting], None);
        assert_eq!(agent.latched, latched, "{name}: the replay moves no latch");
        assert_eq!(row(&agent), before, "{name}: the replay moves no row");
        assert_eq!(agent.healthy(now), healthy, "{name}");
    }
}

#[test]
fn a_latch_carried_by_a_later_starting_status_ends_past_the_restart_grace_of_the_first_and_moves_no_health()
 {
    let records = [record(1, OWN, Some(11))];
    let finals = [
        held_final(&records[0], run(7)),
        first_report(&records[0], 7),
    ];
    for (last, second) in finals.iter().flat_map(|last| [(*last, 8), (*last, 9)]) {
        let shape = (last.entry.unwrap().held_shape(), second);
        let starting = starting_behind(&records[0], 8, Some(Ended::Held));
        let later = starting_behind(&records[0], second, Some(Ended::Held));
        let mut agent = synced(&records, &[last]);
        let mut bare = synced(&records, &[]);
        assert_eq!(
            held_entries(&mut agent, REPORT_US, &[starting]),
            1,
            "{shape:?}"
        );
        assert_eq!(
            held_entries(&mut bare, REPORT_US, &[starting]),
            0,
            "{shape:?}"
        );
        let carried = REPORT_US;
        let again = carried + RESTART_GRACE_US / 2;
        assert_eq!(held_entries(&mut agent, again, &[later]), 1, "{shape:?}");
        sealed_entries(&mut bare, again, &[later], None);
        for (after, kept) in [(RESTART_GRACE_US, 1), (RESTART_GRACE_US + REPORT_US, 0)] {
            let now = carried + after;
            assert_eq!(
                held_entries(&mut agent, now, &[]),
                kept,
                "{shape:?}: {after} us behind the first Starting status"
            );
            sealed_entries(&mut bare, now, &[], None);
            assert_eq!(
                agent.healthy(now),
                bare.healthy(now),
                "{shape:?} at {after}"
            );
        }
    }
}

/// HELD-RESTART-LATCH: a notice of a later incarnation whose statuses are not read starts a count of its own,
/// and the first `Starting` status labelled `held` of a later incarnation that the agent takes while the latch
/// stands starts the restart grace, once. Each history latches a final held status of run 7 at time 0, under the
/// product's grace of 60 s, and gives what its row lists, a notice or such a status of a run at a time in
/// seconds; the row's last number is the time through which the latch stands. The latch is read in a turn with
/// no status at that time and in a turn one microsecond behind it, which ends it. A notice at 2 s and such a
/// status at 30 s leave the latch through 90 s. The notice alone leaves it through 62 s. Behind that status, a
/// further one at 50 s and a further notice at 55 s renew nothing. A further notice at 40 s renews nothing of the
/// notice's count. A status taken in the turn one microsecond past the notice's count finds no latch. A status at
/// 2 s and a notice at 30 s leave the latch through 62 s. An agent that counted the grace from the notice alone
/// would end the first history's latch behind 62 s, one that let each such status start it again would hold the
/// third history's past 90 s, and one that let a notice start it again would hold the last history's past 62 s.
#[test]
fn a_starting_status_labelled_held_behind_a_notice_starts_the_restart_grace_of_the_latch_once() {
    const S: u64 = 1_000_000;
    assert_eq!(
        RESTART_GRACE_US,
        60 * S,
        "the times below are counted under this grace"
    );
    #[derive(Clone, Copy)]
    enum Heard {
        Notice(u64, u32),
        Started(u64, u32),
    }
    use Heard::{Notice, Started};
    let histories: [(&str, &[Heard], u64); 6] = [
        (
            "a status behind a notice",
            &[Notice(2 * S, 8), Started(30 * S, 9)],
            90 * S,
        ),
        ("a notice alone", &[Notice(2 * S, 8)], 62 * S),
        (
            "a later status and a later notice behind the status",
            &[
                Notice(2 * S, 8),
                Started(30 * S, 9),
                Started(50 * S, 10),
                Notice(55 * S, 11),
            ],
            90 * S,
        ),
        (
            "a later notice",
            &[Notice(2 * S, 8), Notice(40 * S, 9)],
            62 * S,
        ),
        (
            "a status past the notice's count",
            &[Notice(2 * S, 8), Started(62 * S + 1, 9)],
            62 * S,
        ),
        (
            "a notice behind a status",
            &[Started(2 * S, 8), Notice(30 * S, 9)],
            62 * S,
        ),
    ];
    let records = [record(1, OWN, Some(11))];
    let volume = records[0].active;
    for (name, heard, stands) in histories {
        let mut agent = synced(&records, &[held_final(&records[0], run(7))]);
        assert_eq!(
            agent.latched.len(),
            1,
            "{name}: the final held status latches"
        );
        let mut turn = |now: u64, statuses: &[Status], unread: &[(VolumeId, Incarnation)]| {
            let inputs = Inputs {
                statuses,
                unread,
                clock: clock(now),
                ..Inputs::NONE
            };
            let out = agent.turn(now, inputs);
            assert!(out.refused.is_empty(), "{name}: {:?}", out.refused);
            agent.latched.len()
        };
        let mut given = heard.iter().copied().peekable();
        let at = |heard: &Heard| match *heard {
            Notice(at, _) | Started(at, _) => at,
        };
        // The times the latch is read at, each behind what the history gives up to it.
        for (now, latched) in [(62 * S, 1), (stands, 1), (stands + 1, 0)] {
            while let Some(next) = given.next_if(|next| at(next) <= now) {
                match next {
                    Notice(at, pid) => turn(at, &[], &[(volume, incarnation(pid))]),
                    Started(at, pid) => {
                        let status = starting_behind(&records[0], pid, Some(Ended::Held));
                        turn(at, &[status], &[])
                    }
                };
            }
            assert_eq!(
                turn(now, &[], &[]),
                latched,
                "{name}: the latch at {now} us"
            );
        }
        assert!(given.next().is_none(), "{name}: each event was given");
    }
}

/// HELD-RESTART-LATCH: a sync that ends a latch ends the count of a notice with it. An agent with a sync latches
/// a final held status of run 7 at time 0, under the product's grace of 60 s, and takes a notice of run 8 at
/// 2 s, which starts the notice's count. A sync at 3 s whose record moved two attempts past the restart's read
/// supports the latch no longer and ends it. At 4 s a sync of the record the restart read stands again, and the
/// agent takes the final held status of run 9, which latches. The turn one restart grace and one microsecond
/// behind the notice leaves the latch of run 9 standing. An agent whose sync kept the notice's count for a
/// volume that is no longer latched would end the new latch in that turn.
#[test]
fn a_sync_that_ends_a_latch_ends_the_count_of_a_notice_with_it() {
    const S: u64 = 1_000_000;
    assert_eq!(RESTART_GRACE_US, 60 * S, "the product's grace");
    let records = [record(1, OWN, Some(11))];
    let volume = records[0].active;
    let moved = ShardRecord {
        attempts: records[0].attempts + 2,
        ..records[0]
    };
    let mut agent = synced(&records, &[held_final(&records[0], run(7))]);
    let placement = placement();
    let listed = directory(1, &placement);
    let mut turn = |now: u64,
                    statuses: &[Status],
                    unread: &[(VolumeId, Incarnation)],
                    records: Option<&[ShardRecord]>| {
        let inputs = Inputs {
            statuses,
            unread,
            sync: records.map(|records| Synced {
                records,
                directory: &listed,
            }),
            clock: clock(now),
            ..Inputs::NONE
        };
        let out = agent.turn(now, inputs);
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        (agent.latched.iter())
            .map(|held| held.incarnation)
            .collect::<Vec<Incarnation>>()
    };
    let notice = 2 * S;
    assert_eq!(
        turn(notice, &[], &[(volume, incarnation(8))], None),
        [incarnation(7)],
        "the notice leaves the latch of run 7 and starts its count"
    );
    assert_eq!(
        turn(3 * S, &[], &[], Some(&[moved])),
        Vec::<Incarnation>::new(),
        "the moved record's sync ends the latch"
    );
    let again = held_final(&records[0], run(9));
    assert_eq!(
        turn(4 * S, &[again], &[], Some(&records)),
        [incarnation(9)],
        "the final held status of run 9 latches"
    );
    assert_eq!(
        turn(notice + RESTART_GRACE_US + 1, &[], &[], None),
        [incarnation(9)],
        "one restart grace and one microsecond behind the notice"
    );
}

/// HELD-RESTART-LATCH: each way in which a latch ends takes the latch's count with it, the grace's and a
/// notice's alike, so a latch that is set behind it stands on no older count; a notice and a `Starting` status
/// labelled `held` at equal times are taken in the turn's own order; and a second volume's count runs on beside
/// all of it. Each history latches a final held status of run 7 for two volumes at time 0, under the product's
/// grace of 60 s and a sync that lists both records. The second volume hears a notice of its run 8 at 3 s and
/// nothing more: in every history its latch stands at 63 s and is gone one microsecond later. The first volume
/// hears what its row lists, at times in microseconds, and the row reads its latch in turns with nothing and the
/// times its two counts run from.
///
/// Four ways end a latch: a final held status that takes its place, here of run 9 with no `Starting` status of
/// that run taken; a `Starting` status with no label; a sync whose record moved two attempts past the restart's
/// read; and the caller's word that the store was erased. Each is given at 20 s or 30 s behind a notice at 2 s
/// and, in a row of its own, behind a labelled `Starting` status at 2 s, and behind each a final held status of
/// run 9 latches at 30 s. That latch stands one microsecond past 62 s, where the older count would have ended
/// it, and at 200 s, since no count runs on it. A labelled status at 62 s, the last instant of a notice's count
/// from 2 s, finds the latch and starts the grace: the latch stands at 122 s and is gone one microsecond later.
/// A labelled status and a notice in one turn leave one count on the latch, the grace's, from that turn; the
/// history cannot show which of the two the turn took first, and the sealer's row of a final status with a
/// notice in one turn shows that order. A sync that ends the latch in the
/// notice's own turn leaves the notice nothing to count on, and a sync that the agent turns down in the notice's
/// turn leaves the view it kept, so the latch stands and the notice starts its count. A final held status in the
/// turn in which a count ran out, one microsecond past 62 s, latches with no count: the turn ends the older
/// latch with its count ahead of its statuses. An agent that kept a notice's count through a final
/// status in the latch's place would end the latch of run 9 at the first turn past 62 s, and so would one that
/// kept either count through a clearing status, a sync or the caller's word.
#[test]
fn each_end_of_a_latch_ends_its_counts_with_it_and_a_second_volume_s_count_runs_on() {
    const S: u64 = 1_000_000;
    assert_eq!(
        RESTART_GRACE_US,
        60 * S,
        "the times below are counted under this grace"
    );
    #[derive(Clone, Copy)]
    enum Act {
        /// A notice of the run.
        Notice(u32),
        /// A `Starting` status of the run, labelled `held`.
        Started(u32),
        /// Such a status of the first run and a notice of the second, in one turn.
        Both(u32, u32),
        /// A `Starting` status of the run with no label.
        Cleared(u32),
        /// A final held status of the run.
        Final(u32),
        /// A sync whose record of the first volume's shard moved two attempts past the restart's read.
        Moved,
        /// That sync and a notice of the run, in one turn.
        MovedNotice(u32),
        /// A sync that the agent turns down, for a standby its placement lacks, and a notice of the run, in
        /// one turn.
        RefusedNotice(u32),
        /// A sync of the records the restarts read and a final held status of the run, in one turn.
        FinalSynced(u32),
        /// The caller's word that the first volume's store was erased.
        Erased,
        /// The run whose final status stands latched for the first volume, read in a turn with nothing.
        Latched(Option<u32>),
        /// The times the first volume's counts run from, the grace's and a notice's, read with no turn.
        Counts(Option<u64>, Option<u64>),
        /// A notice of run 8 of the second volume.
        Beside,
        /// Whether the second volume's latch stands, read in a turn with nothing.
        BesideLatched(bool),
    }
    use Act::{
        Beside, BesideLatched, Both, Cleared, Counts, Erased, Final, FinalSynced, Latched, Moved,
        MovedNotice, Notice, RefusedNotice, Started,
    };
    let past = 62 * S + 1;
    let anew = [(past, Latched(Some(9))), (200 * S, Latched(Some(9)))];
    let none = (20 * S, Counts(None, None));
    let gone = (20 * S, Latched(None));
    let histories: [(&str, Vec<(u64, Act)>); 14] = [
        (
            "a final status in the place of a latch with a notice's count",
            vec![
                (2 * S, Notice(8)),
                (2 * S, Counts(None, Some(2 * S))),
                (30 * S, Final(9)),
                (30 * S, Counts(None, None)),
            ],
        ),
        (
            "a final status in the place of a latch whose grace runs",
            vec![
                (2 * S, Started(8)),
                (2 * S, Counts(Some(2 * S), None)),
                (30 * S, Final(9)),
                (30 * S, Counts(None, None)),
            ],
        ),
        (
            "a status that clears a latch with a notice's count",
            vec![
                (2 * S, Notice(8)),
                (20 * S, Cleared(9)),
                gone,
                none,
                (30 * S, Final(9)),
            ],
        ),
        (
            "a status that clears a latch whose grace runs",
            vec![
                (2 * S, Started(8)),
                (20 * S, Cleared(9)),
                gone,
                none,
                (30 * S, Final(9)),
            ],
        ),
        (
            "a sync that ends a latch with a notice's count",
            vec![
                (2 * S, Notice(8)),
                (20 * S, Moved),
                gone,
                none,
                (30 * S, FinalSynced(9)),
            ],
        ),
        (
            "a sync that ends a latch whose grace runs",
            vec![
                (2 * S, Started(8)),
                (20 * S, Moved),
                gone,
                none,
                (30 * S, FinalSynced(9)),
            ],
        ),
        (
            "the caller's word behind a notice's count",
            vec![
                (2 * S, Notice(8)),
                (20 * S, Erased),
                gone,
                none,
                (30 * S, Final(9)),
            ],
        ),
        (
            "the caller's word while the grace runs",
            vec![
                (2 * S, Started(8)),
                (20 * S, Erased),
                gone,
                none,
                (30 * S, Final(9)),
            ],
        ),
        (
            "a sync in the notice's turn",
            vec![
                (2 * S, MovedNotice(8)),
                (2 * S, Latched(None)),
                (2 * S, Counts(None, None)),
                (30 * S, FinalSynced(9)),
            ],
        ),
        (
            "a status at the end of the notice's count",
            vec![
                (2 * S, Notice(8)),
                (62 * S, Started(9)),
                (62 * S, Counts(Some(62 * S), None)),
                (past, Latched(Some(7))),
                (122 * S, Latched(Some(7))),
                (122 * S + 1, Latched(None)),
            ],
        ),
        (
            "a status and a notice in one turn",
            vec![
                (2 * S, Both(8, 9)),
                (2 * S, Counts(Some(2 * S), None)),
                (62 * S, Latched(Some(7))),
                (past, Latched(None)),
            ],
        ),
        (
            "a sync that is turned down in the notice's turn",
            vec![
                (2 * S, RefusedNotice(8)),
                (2 * S, Latched(Some(7))),
                (2 * S, Counts(None, Some(2 * S))),
                (62 * S, Latched(Some(7))),
                (past, Latched(None)),
            ],
        ),
        (
            "a final status in the turn in which a notice's count ran out",
            vec![
                (2 * S, Notice(8)),
                (past, Final(9)),
                (past, Counts(None, None)),
                (past, Latched(Some(9))),
                (200 * S, Latched(Some(9))),
            ],
        ),
        (
            "a final status in the turn in which the grace ran out",
            vec![
                (2 * S, Started(8)),
                (past, Final(9)),
                (past, Counts(None, None)),
                (past, Latched(Some(9))),
                (200 * S, Latched(Some(9))),
            ],
        ),
    ];
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let (volume, beside) = (records[0].active, records[1].active);
    let moved = [
        ShardRecord {
            attempts: records[0].attempts + 2,
            ..records[0]
        },
        records[1],
    ];
    let placement = placement();
    let listed = directory(1, &placement);
    let turn = |agent: &mut Agent,
                now: u64,
                statuses: &[Status],
                unread: &[(VolumeId, Incarnation)],
                records: Option<&[ShardRecord]>| {
        let inputs = Inputs {
            statuses,
            unread,
            sync: records.map(|records| Synced {
                records,
                directory: &listed,
            }),
            clock: clock(now),
            ..Inputs::NONE
        };
        let out = agent.turn(now, inputs);
        assert!(out.refused.is_empty(), "{:?}", out.refused);
    };
    for (nth, (name, mut heard)) in histories.into_iter().enumerate() {
        // The first nine histories set a latch anew and read it where the older count would have ended it.
        if nth < 9 {
            heard.extend(anew);
        }
        heard.extend([
            (3 * S, Beside),
            (63 * S, BesideLatched(true)),
            (63 * S + 1, BesideLatched(false)),
        ]);
        heard.sort_by_key(|&(at, _)| at);
        let held = [
            held_final(&records[0], run(7)),
            held_final(&records[1], run(7)),
        ];
        let mut agent = synced(&records, &held);
        assert_eq!(agent.latched.len(), 2, "{name}: both final statuses latch");
        for (at, act) in heard {
            let labelled = |pid: u32| starting_behind(&records[0], pid, Some(Ended::Held));
            match act {
                Notice(pid) => turn(&mut agent, at, &[], &[(volume, incarnation(pid))], None),
                Started(pid) => turn(&mut agent, at, &[labelled(pid)], &[], None),
                Both(started, noticed) => {
                    let unread = [(volume, incarnation(noticed))];
                    turn(&mut agent, at, &[labelled(started)], &unread, None);
                }
                Cleared(pid) => {
                    let bare = starting_behind(&records[0], pid, None);
                    turn(&mut agent, at, &[bare], &[], None);
                }
                Final(pid) => {
                    let last = held_final(&records[0], run(pid));
                    turn(&mut agent, at, &[last], &[], None);
                }
                Moved => turn(&mut agent, at, &[], &[], Some(&moved)),
                MovedNotice(pid) => {
                    let unread = [(volume, incarnation(pid))];
                    turn(&mut agent, at, &[], &unread, Some(&moved));
                }
                RefusedNotice(pid) => {
                    let refused = Synced {
                        records: &moved,
                        directory: &directory(2, &[]),
                    };
                    let inputs = Inputs {
                        unread: &[(volume, incarnation(pid))],
                        sync: Some(refused),
                        clock: clock(at),
                        ..Inputs::NONE
                    };
                    let out = agent.turn(at, inputs);
                    assert_eq!(out.refused, [WatchRefusal::Placement], "{name}");
                }
                FinalSynced(pid) => {
                    let last = held_final(&records[0], run(pid));
                    turn(&mut agent, at, &[last], &[], Some(&records));
                }
                Erased => agent.erased(volume),
                Latched(wanted) => {
                    turn(&mut agent, at, &[], &[], None);
                    let of = |held: &Status| held.volume == volume;
                    let latched = agent.latched.iter().find(|held| of(held));
                    assert_eq!(
                        latched.map(|held| held.incarnation),
                        wanted.map(incarnation),
                        "{name}: the latch at {at} us"
                    );
                }
                Counts(grace, notice) => {
                    let from = |counts: &[(VolumeId, u64)]| {
                        let own = counts.iter().find(|&&(of, _)| of == volume);
                        own.map(|&(_, from)| from)
                    };
                    assert_eq!(
                        (from(&agent.carried), from(&agent.noticed)),
                        (grace, notice),
                        "{name}: the counts at {at} us"
                    );
                }
                Beside => turn(&mut agent, at, &[], &[(beside, incarnation(8))], None),
                BesideLatched(wanted) => {
                    turn(&mut agent, at, &[], &[], None);
                    let stands = agent.latched.iter().any(|held| held.volume == beside);
                    assert_eq!(
                        stands, wanted,
                        "{name}: the second volume's latch at {at} us"
                    );
                }
            }
        }
    }
}

#[test]
fn a_latched_refusal_seals_one_entry_of_its_volume_beside_a_fresh_row_with_an_entry() {
    use crate::failover::restart::{Check, Failed, Lineage};
    let records = [record(1, OWN, None), record(2, OWN, None)];
    let checks = [
        Check::FirstReport(Failed(None)),
        Check::Lineage(Lineage::Preempt(Failed(None))),
    ];
    for check in checks {
        let fresh = [reporting_status(1), reporting_status(2)];
        // The refusal of the fresh row's own run leaves that row beside the latch at the seal; the refusal of a
        // later run leaves the latch as the volume's only entry at the seal.
        for (of, kept) in [(fresh[0].run(), true), (run(8), false)] {
            let last = refused_final(&records[0], of, check.clone());
            let shape = last.entry.unwrap().held_shape();
            let mut agent = synced(&records, &fresh);
            let inputs = Inputs {
                statuses: &[last],
                clock: clock(REPORT_US),
                ..Inputs::NONE
            };
            let out = agent.turn(REPORT_US, inputs);
            let row = (agent.statuses.iter()).find(|row| row.status.volume == records[0].active);
            let beside = row.is_some_and(|row| row.status.entry.is_some());
            assert_eq!(beside, kept, "{shape:?}: the row's entry beside the latch");
            assert_eq!(agent.latched, [last], "{shape:?}");
            assert_eq!(out.seal_refused, None, "{shape:?}: the report seals");
            let report = out.report.expect("a report is due");
            let report = Reader::default().accept(&report, reader_key).unwrap();
            let mut shapes: Vec<_> = (report.entries.iter())
                .map(|entry| (entry.shard.get(), entry.held_shape()))
                .collect();
            shapes.sort_by_key(|&(shard, _)| shard);
            assert_eq!(shapes, [(1, shape), (2, None)], "one entry a volume");
        }
    }
}

#[test]
fn a_final_refusal_taken_with_no_status_of_its_run_leaves_the_row_of_a_starting_status() {
    let records = [record(1, OWN, Some(11))];
    let volume = records[0].active;
    let closing = Status::idle(records[0].shard, volume, run(7), Phase::Closing);
    let cases = [
        ("a Closing row of an earlier run", vec![closing], None),
        ("no row", vec![], None),
        (
            "a latch of an earlier run",
            vec![first_report(&records[0], 7)],
            Some(Ended::Held),
        ),
    ];
    for (name, before, label) in cases {
        let mut agent = synced(&records, &before);
        let mut bare = synced(&records, &before);
        let last = first_report(&records[0], 8);
        let starting = starting_behind(&records[0], 8, label);
        assert_eq!(held_entries(&mut agent, REPORT_US, &[last]), 1, "{name}");
        sealed_entries(&mut bare, REPORT_US, &[starting], None);
        assert_eq!(
            row_of(&agent, volume),
            Some((run(8), Phase::Starting)),
            "{name}"
        );
        assert_eq!(
            (agent.healthy(REPORT_US), bare.healthy(REPORT_US)),
            (label.is_none(), label.is_none()),
            "{name}: a row labelled held reads a hold inside the grace"
        );
        for now in [2 * REPORT_US, RESTART_GRACE_US, 2 * RESTART_GRACE_US] {
            sealed_entries(&mut agent, now, &[], None);
            sealed_entries(&mut bare, now, &[], None);
            assert_eq!(agent.healthy(now), bare.healthy(now), "{name} at {now}");
        }
        assert!(
            !agent.healthy(2 * RESTART_GRACE_US),
            "{name}: silent past the grace"
        );
    }
}

#[test]
fn a_carried_latch_that_ends_ahead_of_its_grace_leaves_the_next_latch_of_its_volume_its_own() {
    let records = [record(1, OWN, None)];
    let other = [record(2, OWN, None)];
    let unlabelled = starting_behind(&records[0], 9, None);
    type End<'a> = (
        &'a str,
        &'a [Status],
        Option<&'a [ShardRecord]>,
        Option<&'a [ShardRecord]>,
    );
    let ends: [End<'_>; 2] = [
        (
            "a sync with no record of the shard",
            &[],
            Some(&other),
            Some(&records),
        ),
        (
            "a Starting status with no exit label",
            &[unlabelled],
            None,
            None,
        ),
    ];
    let held = |agent: &mut Agent, now, statuses: &[Status], sync| {
        let entries = sealed_entries(agent, now, statuses, sync);
        let held = entries.iter().filter(|entry| entry.held_shape().is_some());
        held.count()
    };
    for (name, statuses, sync, relisted) in ends {
        let mut agent = synced(&records, &[first_report(&records[0], 7)]);
        let starting = starting_behind(&records[0], 8, Some(Ended::Held));
        let carried = REPORT_US;
        assert_eq!(held(&mut agent, carried, &[starting], None), 1, "{name}");
        assert_eq!(
            held(&mut agent, 2 * REPORT_US, statuses, sync),
            0,
            "{name}: the carried latch ends"
        );
        let last = first_report(&records[0], 9);
        assert_eq!(
            held(&mut agent, 3 * REPORT_US, &[last], relisted),
            1,
            "{name}"
        );
        let past = carried + RESTART_GRACE_US + REPORT_US;
        assert_eq!(
            held(&mut agent, past, &[], None),
            1,
            "{name}: one grace behind the earlier latch's carried status"
        );
    }
}

#[test]
fn a_final_refusal_published_behind_its_untaken_starting_status_reaches_the_agent_behind_it() {
    use super::super::link::StatusCell;
    use super::super::recover::hand_over;
    use crate::failover::restart::{Check, Failed, Lineage};
    let records = [record(1, OWN, Some(11))];
    let volume = records[0].active;
    let cases = [
        (
            "a held predecessor that left no latch",
            vec![starting_behind(&records[0], 7, None)],
            Some(Ended::Held),
        ),
        (
            "a rerun behind an older latch",
            vec![first_report(&records[0], 6)],
            Some(Ended::Rerun),
        ),
        ("a first start", vec![], None),
    ];
    let refusals = [
        Check::FirstReport(Failed(None)),
        Check::Lineage(Lineage::Preempt(Failed(None))),
    ];
    let each = cases
        .iter()
        .flat_map(|case| refusals.iter().map(move |check| (case, check)));
    for ((name, before, label), check) in each {
        let (name, label) = (format!("{name}, {check:?}"), *label);
        let starting = starting_behind(&records[0], 8, label);
        let last = refused_final(&records[0], run(8), check.clone());
        let cell = StatusCell::default();
        assert!(cell.publish(starting), "{name}");
        assert_eq!(hand_over(&cell, last, 4), Ok(()), "{name}");
        let taken: Vec<Status> = std::iter::from_fn(|| cell.take()).collect();
        assert_eq!(taken, [starting, last], "{name}: the order of the takes");
        let mut agent = synced(&records, before);
        let mut both = synced(&records, before);
        sealed_entries(&mut agent, REPORT_US, &taken, None);
        sealed_entries(&mut both, REPORT_US, &[starting, last], None);
        let row = (agent.statuses.iter()).find(|kept| kept.status.volume == volume);
        assert_eq!(row.map(|kept| kept.status), Some(starting), "{name}");
        assert_eq!(agent.latched, [last], "{name}");
        for now in [REPORT_US, 2 * REPORT_US, RESTART_GRACE_US] {
            assert_eq!(agent.healthy(now), both.healthy(now), "{name} at {now}");
        }
        let held = label == Some(Ended::Held);
        assert_eq!(agent.healthy(REPORT_US), !held, "{name}");
    }
}

#[test]
fn a_refusal_s_latch_keeps_no_row_of_an_unlisted_role_past_the_restart_grace() {
    use crate::failover::restart::{Check, Failed, Lineage};
    let records = [record(1, OWN, Some(11))];
    let older = ShardRecord {
        attempts: records[0].attempts - 1,
        owner: host(11),
        standby: None,
        ..records[0]
    };
    let checks = [
        Check::FirstReport(Failed(None)),
        Check::Lineage(Lineage::Preempt(Failed(None))),
    ];
    let (shard, volume) = (records[0].shard, records[0].active);
    let rows = [
        Status::idle(shard, volume, run(8), Phase::Closing),
        starting_behind(&records[0], 8, None),
        starting_behind(&records[0], 8, Some(Ended::Held)),
    ];
    for (check, row) in checks
        .iter()
        .flat_map(|check| rows.iter().map(move |row| (check.clone(), *row)))
    {
        let last = refused_final(&records[0], run(8), check);
        let shape = (last.entry.unwrap().held_shape(), row.phase, row.ended);
        let mut agent = synced(&records, &[row]);
        let mut bare = synced(&records, &[row]);
        sealed_entries(&mut agent, REPORT_US, &[last], None);
        sealed_entries(&mut bare, REPORT_US, &[], None);
        let lagging = RESTART_GRACE_US + 2 * REPORT_US;
        let entries = sealed_entries(&mut agent, lagging, &[], Some(&[older]));
        assert_eq!(
            entries.len(),
            1,
            "{shape:?}: the older record keeps the latch"
        );
        sealed_entries(&mut bare, lagging, &[], Some(&[older]));
        for after in [REPORT_US, RESTART_GRACE_US, 2 * RESTART_GRACE_US] {
            let now = lagging + after;
            sealed_entries(&mut agent, now, &[], Some(&records));
            sealed_entries(&mut bare, now, &[], Some(&records));
            assert_eq!(
                agent.healthy(now),
                bare.healthy(now),
                "{shape:?} at {after}"
            );
        }
        assert!(!bare.healthy(lagging + 2 * RESTART_GRACE_US), "{shape:?}");
    }
}

#[test]
fn a_sealed_account_keeps_its_counts_and_grades_its_omitted_entry_as_load_damage() {
    use crate::failover::report::Retention;
    use crate::failover::rollout::tests as rollout;
    use crate::failover::rollout::{Reason, State};
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let account = Retention {
        first_damage: None,
        installed: Some(5),
        omitted: Some(1),
        expired: Some(0),
        held_units: 0,
        failed_units: 0,
        unread_units: 0,
        disputed_units: None,
        disputed_blocks: None,
        suffix_damage: 0,
        suffix_tails: 0,
        suffix_dropped: 0,
        suffix_unread: 0,
        suffix_wide: None,
        slot_superseded: 0,
        slot_withheld: 0,
    };
    for witness in [None, Some(true)] {
        let entry = VolumeEntry {
            retention: Some(account),
            witness,
            ..reporting_status(2).entry.unwrap()
        };
        let later = Status {
            entry: Some(entry),
            ..reporting_status(2)
        };
        let mut agent = synced(&records, &[reporting_status(1), later]);
        let out = at(&mut agent, REPORT_US, &[]);
        let report = Reader::default()
            .accept(out.report.as_ref().unwrap(), reader_key)
            .unwrap();
        let sealed = report.entries[1];
        let mut world = rollout::solo();
        let mut gate = rollout::gate();
        let start = rollout::start(rollout::A, rollout::release(1, rollout::NEW));
        let first = rollout::tick(&mut gate, &mut world, vec![start]);
        world.later(20);
        world.complete(&first.admitted[0]);
        world.entry(1).retention = sealed.retention;
        let read = rollout::tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), Some(Reason::LoadDamage), "{witness:?}");
        assert_eq!(read.state, State::Halted, "{witness:?}");
        assert_eq!((sealed.retention, sealed.witness), (Some(account), witness));
    }
}

#[test]
fn a_status_whose_account_holds_an_unknown_count_seals_the_count_as_unknown() {
    use crate::failover::report::Retention;
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let account = |installed, omitted| Retention {
        first_damage: None,
        installed,
        omitted,
        expired: Some(3),
        held_units: 0,
        failed_units: 0,
        unread_units: 0,
        disputed_units: None,
        disputed_blocks: None,
        suffix_damage: 0,
        suffix_tails: 0,
        suffix_dropped: 0,
        suffix_unread: 0,
        suffix_wide: None,
        slot_superseded: 0,
        slot_withheld: 0,
    };
    let past = u64::from(u32::MAX);
    let rows = [
        (Some(5), None, (Some(5), None)),
        (None, Some(3), (None, Some(3))),
        (Some(past), Some(past + 7), (None, None)),
        (Some(5), Some(4), (Some(5), Some(4))),
    ];
    let sealed_with = |installed, omitted| {
        let entry = VolumeEntry {
            retention: Some(account(installed, omitted)),
            ..reporting_status(2).entry.unwrap()
        };
        let later = Status {
            entry: Some(entry),
            ..reporting_status(2)
        };
        let mut agent = synced(&records, &[reporting_status(1), later]);
        let out = at(&mut agent, REPORT_US, &[]);
        assert_eq!(out.seal_refused, None);
        let report = Reader::default()
            .accept(out.report.as_ref().unwrap(), reader_key)
            .unwrap();
        report.entries.clone()
    };
    for (installed, omitted, sealed) in rows {
        let entries = sealed_with(installed, omitted);
        let shards: Vec<_> = entries.iter().map(|e| e.shard.get()).collect();
        assert_eq!(shards, [1, 2], "{installed:?} {omitted:?}");
        let kept = entries[1].retention.unwrap();
        assert_eq!((kept.installed, kept.omitted), sealed);
        assert_eq!(kept.expired, Some(3));
    }
    for omitted in [0, 2] {
        let entries = sealed_with(Some(5), Some(omitted));
        let shards: Vec<_> = entries.iter().map(|e| e.shard.get()).collect();
        assert_eq!(shards, [1, 2], "3 expired beside {omitted} omitted");
        let kept = entries[1].retention.unwrap();
        assert_eq!((kept.omitted, kept.expired), (Some(omitted), Some(3)));
    }
}

pub(crate) fn sealed_of(
    change: impl FnOnce(&mut VolumeEntry),
    ended: Option<Ended>,
) -> Option<VolumeEntry> {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let mut entry = reporting_status(2).entry.unwrap();
    change(&mut entry);
    let later = Status {
        entry: Some(entry),
        ended,
        ..reporting_status(2)
    };
    let mut agent = synced(&records, &[reporting_status(1), later]);
    let out = at(&mut agent, REPORT_US, &[]);
    let report = Reader::default()
        .accept(out.report.as_ref()?, reader_key)
        .ok()?;
    (report.entries.into_iter()).find(|entry| entry.shard.get() == 2)
}

#[test]
fn a_fault_end_behind_a_kept_takeover_tickets_once_through_its_successor_s_entry() {
    use crate::failover::report::alarm_tests::fired_on_entries;
    use crate::host::supervise::{Core, Event, Output, Policy, Terms};
    const S: u64 = 1_000_000;
    let terms = Terms {
        backoff_us: S,
        cap_us: 8 * S,
        run_behind_us: 12 * S,
        start_us: 40 * S,
        tries: 3,
    };
    let mut core = Core::new(Policy::new(terms, None).unwrap(), None, &Source::INITIAL).unwrap();
    let mut now_us = 5 * S;
    let mut started = |core: &mut Core, ended: Option<Option<Ended>>| {
        if let Some(label) = ended {
            let incarnation = core.last().expect("a run to end");
            let end = Event::End {
                incarnation,
                now_us: now_us + S,
                label,
                planned: false,
                unpublished: None,
            };
            let Some(Output::Wake { at_us }) = core.step(end) else {
                panic!("the end of {incarnation:?} starts no backoff");
            };
            now_us = at_us;
        }
        let Some(Output::Start { ended, .. }) = core.step(Event::Tick { now_us }) else {
            panic!("the tick at {now_us} starts no run");
        };
        ended
    };
    assert_eq!(started(&mut core, None), None);
    let taken = Some(Ended::Takeover);
    assert_eq!(started(&mut core, Some(taken)), taken);
    let behind = started(&mut core, Some(Some(Ended::Fault)));
    let entry = sealed_of(|_| {}, behind).expect("the successor's entry");
    assert_eq!(entry.ended, Some(Ended::Fault));
    let row = "owner-ended-fault";
    assert_eq!(fired_on_entries(row, &[entry; 3]), 1, "one ticket");
    let silent = sealed_of(|_| {}, started(&mut core, Some(None))).expect("its entry");
    assert_eq!(silent.ended, taken, "the takeover stays kept");
    assert_eq!(fired_on_entries(row, &[silent; 3]), 0, "no fault read");
}

/// The agent keeps a tenure's last status for the next sealed report only where one of the counts that
/// [`Agent::kept_counts`] names stands above what a sealed report carried for the tenure. A report seals a
/// tenure's count of 3 unanswered commands. Where the tenure's last status still reads 3 and its successor's
/// first status reads a known zero, the next report carries the successor's entry with its zero; where the last
/// status reads 4, that report carries the ended tenure's entry with its 4. An agent that keeps each last status
/// whose count stands above zero seals the ended tenure's 3 again in the successor's place.
#[test]
fn a_last_status_stands_in_the_next_report_for_a_count_above_the_sealed_one_and_for_no_count_a_report_carried()
 {
    let records = [record(1, OWN, Some(11))];
    let first = reporting_status(1).tenure.expect("a serving tenure");
    // The next attempt of the shard: an activated epoch is twice its attempt count.
    let second = (first.0, ActivatedEpoch::new(first.1.get() + 2).unwrap());
    let of = |tenure, count: u32| {
        let serving = reporting_status(1);
        let entry = VolumeEntry {
            tenure: Some(tenure),
            unanswered: Some(count),
            ..serving.entry.unwrap()
        };
        Status {
            tenure: Some(tenure),
            entry: Some(entry),
            ..serving
        }
    };
    let sealed = |agent: &mut Agent, now: u64, statuses: &[Status]| {
        let inputs = Inputs {
            statuses,
            clock: clock(now),
            ..Inputs::NONE
        };
        let out = agent.turn(now, inputs);
        let report = Reader::default()
            .accept(out.report.as_ref().expect("a sealed report"), reader_key)
            .unwrap();
        let entry = report.entries.iter().find(|entry| entry.shard.get() == 1);
        entry.map(|entry| (entry.tenure, entry.unanswered))
    };
    for (last, next) in [(3, (second, 0)), (4, (first, 4))] {
        let mut agent = synced(&records, &[of(first, 3)]);
        assert_eq!(
            sealed(&mut agent, REPORT_US, &[]),
            Some((Some(first), Some(3))),
            "a report carries the running tenure's count"
        );
        let behind = [of(first, last), of(second, 0)];
        assert_eq!(
            sealed(&mut agent, 2 * REPORT_US, &behind),
            Some((Some(next.0), Some(next.1))),
            "a last status that reads {last}"
        );
    }
}

#[test]
fn an_agent_one_link_version_behind_its_owner_takes_no_status_and_seals_the_role_with_no_producer()
{
    use crate::host::link::{LinkError, Message, STATUS_LEN, VERSION, decode, encode_status};
    let records = [record(1, OWN, Some(11))];
    let serving = reporting_status(1);
    let mut bytes = [0; STATUS_LEN];
    assert_eq!(encode_status(&serving, &mut bytes), Ok(STATUS_LEN));
    let taken = |bytes: &[u8]| match decode(bytes) {
        Ok(Message::Status(status)) => vec![*status],
        Err(LinkError::Version) => Vec::new(),
        other => panic!("{other:?}"),
    };
    let own = taken(&bytes);
    bytes[..2].copy_from_slice(&(crate::host::link::READS.1 + 1).to_be_bytes());
    let later = taken(&bytes);
    assert_eq!((own.as_slice(), later.len()), ([serving].as_slice(), 0));
    let now = RESTART_GRACE_US + REPORT_US;
    for (statuses, healthy, missing, shards) in [(own, true, 0, vec![1]), (later, false, 1, vec![])]
    {
        let mut agent = synced(&records, &[]);
        let out = agent.turn(
            now,
            Inputs {
                statuses: &statuses,
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        assert_eq!(beat_to(&out, 11).0.healthy, healthy);
        let report = Reader::default()
            .accept(out.report.as_ref().unwrap(), reader_key)
            .unwrap();
        let sealed: Vec<u32> = report.entries.iter().map(|e| e.shard.get()).collect();
        assert_eq!(sealed, shards);
        let health = match healthy {
            true => Health::Healthy,
            false => Health::Unhealthy,
        };
        assert_eq!(report.host.health, Some(health));
        assert_eq!(
            report.host.producer_missing,
            Members::Known {
                used: missing,
                limit: 1
            }
        );
    }
}

fn leaving(
    shard: u32,
    status: crate::failover::report::ExitStatus,
) -> (Status, crate::failover::report::EndedExit) {
    use crate::failover::report::{EndedExit, Exit, ExitOperation, Withdrawal};
    let serving = reporting_status(shard);
    let exit = Exit {
        operation: ExitOperation::new([7; 16]).unwrap(),
        status,
    };
    let entry = VolumeEntry {
        serving: Some(State::Withdrawn),
        withdrawal: Some(Withdrawal::Planned),
        exit: Some(exit),
        ..serving.entry.unwrap()
    };
    let left = EndedExit {
        exit,
        tenure: serving.tenure.unwrap(),
        withdrawal: Some(Withdrawal::Planned),
    };
    let leaving = Status {
        entry: Some(entry),
        ..serving
    };
    (leaving, left)
}

fn successor(shard: u32, above: u32) -> Status {
    let serving = reporting_status(shard);
    let (generation, epoch) = serving.tenure.unwrap();
    let tenure = Some((generation, ActivatedEpoch::new(epoch.get() + 2).unwrap()));
    Status {
        incarnation: incarnation(shard + above),
        tenure,
        entry: serving.entry.map(|entry| VolumeEntry { tenure, ..entry }),
        ..serving
    }
}

#[test]
fn the_exit_of_an_ended_process_seals_in_each_entry_of_its_successor_and_in_none_of_its_own() {
    use crate::failover::report::{ExitStatus, Restart, Resume};
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let rows = [
        (ExitStatus::Received, false),
        (ExitStatus::Draining, false),
        (ExitStatus::Resumed(Resume::Deadline), false),
        (ExitStatus::Withdrawn, true),
        (ExitStatus::Waiting, true),
        (ExitStatus::Exited, true),
        (ExitStatus::Restarting(Restart::Planned), true),
        (ExitStatus::Overtaken, true),
    ];
    let beside = Status {
        incarnation: incarnation(9),
        ..reporting_status(2)
    };
    for (status, kept) in rows {
        let (leaving, left) = leaving(1, status);
        let mut agent = synced(&records, &[leaving, beside]);
        let own = sealed_entries(&mut agent, REPORT_US, &[], None);
        let exits: Vec<_> = own.iter().map(|e| (e.exit, e.ended_exit)).collect();
        let expected = [(leaving.entry.unwrap().exit, None), (None, None)];
        assert_eq!(exits, expected, "{status:?}");
        let next = successor(1, 1);
        for round in 2..5 {
            let statuses = [next, beside];
            let entries = sealed_entries(&mut agent, round * REPORT_US, &statuses, None);
            let read: Vec<_> = (entries.iter())
                .map(|e| (e.shard.get(), e.exit, e.ended_exit, e.tenure))
                .collect();
            let expected = [
                (1, None, kept.then_some(left), next.tenure),
                (2, None, None, beside.tenure),
            ];
            assert_eq!(read, expected, "{status:?} in report {round}");
        }
    }
}

#[test]
fn a_successor_that_never_publishes_leaves_no_entry_and_the_role_reads_with_no_producer() {
    use crate::failover::report::ExitStatus;
    let records = [record(1, OWN, Some(11))];
    let (leaving, _) = leaving(1, ExitStatus::Exited);
    let mut agent = synced(&records, &[leaving]);
    let now = (STALE_US / REPORT_US + 2) * REPORT_US;
    let out = at(&mut agent, now, &[]);
    let report = Reader::default()
        .accept(out.report.as_ref().unwrap(), reader_key)
        .unwrap();
    assert_eq!(report.entries.len(), 0);
    assert_eq!(
        report.host.producer_missing,
        Members::Known { used: 1, limit: 1 }
    );
}

#[test]
fn a_kept_exit_ends_at_its_volume_s_next_exit_at_a_record_past_the_next_tenure_and_with_the_agent()
{
    use crate::failover::report::{Exit, ExitOperation, ExitStatus};
    let records = [record(1, OWN, Some(11))];
    let exited = records[0].attempts;
    let at_attempts = |owner: u64, attempts: u32| {
        [ShardRecord {
            attempts,
            ..record(1, owner, Some(11))
        }]
    };
    let generation = records[0].generation.get();
    let of_generation = |generation: u64, attempts: u32| {
        [ShardRecord {
            generation: ShardGeneration::new(generation).unwrap(),
            attempts,
            ..record(1, OWN, Some(11))
        }]
    };
    let (leaving, left) = leaving(1, ExitStatus::Exited);
    assert_eq!(left.tenure.0.get(), generation);
    let next = successor(1, 1);
    let carried = |agent: &mut Agent, now: u64, statuses: &[Status], records: &[ShardRecord]| {
        let entries = sealed_entries(agent, now, statuses, Some(records));
        assert_eq!(entries.len(), 1, "{entries:?}");
        entries[0].ended_exit
    };
    let rows = [
        ("the next tenure", at_attempts(OWN, exited + 1), Some(left)),
        ("one attempt past it", at_attempts(OWN, exited + 2), None),
        (
            "several attempts past it in one period",
            at_attempts(OWN, exited + 4),
            None,
        ),
        (
            "another owner past it",
            at_attempts(11, exited + 2),
            Some(left),
        ),
        (
            "the next generation at no attempt",
            of_generation(generation + 1, 0),
            None,
        ),
        (
            "an earlier generation past its attempts",
            of_generation(generation - 1, exited + 2),
            Some(left),
        ),
        (
            "another shard alone past it",
            [ShardRecord {
                attempts: exited + 2,
                ..record(2, OWN, Some(11))
            }],
            Some(left),
        ),
    ];
    for (name, later, kept) in rows {
        let mut agent = synced(&records, &[leaving]);
        let first = carried(&mut agent, 2 * REPORT_US, &[next], &records);
        assert_eq!(first, Some(left), "{name}");
        let read = carried(&mut agent, 3 * REPORT_US, &[next], &later);
        assert_eq!(read, kept, "{name}");
        let again = carried(&mut agent, 4 * REPORT_US, &[next], &records);
        assert_eq!(
            again, kept,
            "{name}: a record read again at the admitted tenure"
        );
    }
    let own = Exit {
        operation: ExitOperation::new([9; 16]).unwrap(),
        status: ExitStatus::Received,
    };
    let asked = Status {
        entry: next.entry.map(|entry| VolumeEntry {
            exit: Some(own),
            ..entry
        }),
        ..next
    };
    let mut agent = synced(&records, &[leaving]);
    let first = carried(&mut agent, 2 * REPORT_US, &[next], &records);
    assert_eq!(first, Some(left));
    let read = sealed_entries(&mut agent, 3 * REPORT_US, &[asked], None);
    let exits: Vec<_> = read.iter().map(|e| (e.exit, e.ended_exit)).collect();
    assert_eq!(
        exits,
        [(Some(own), None)],
        "the successor's own exit request"
    );
    let read = carried(&mut agent, 4 * REPORT_US, &[next], &records);
    assert_eq!(read, None, "the exit stays ended once the request is gone");
    let mut restarted = synced(&records, &[next]);
    let read = sealed_entries(&mut restarted, REPORT_US, &[], None);
    let exits: Vec<_> = read.iter().map(|e| e.ended_exit).collect();
    assert_eq!(exits, [None], "an agent that started behind the exit");
}

#[test]
fn an_exit_that_arrives_behind_a_sync_past_its_next_tenure_is_not_kept() {
    use crate::failover::report::ExitStatus;
    let records = [record(1, OWN, Some(11))];
    let exited = records[0].attempts;
    let at_attempts = |owner: u64, attempts: u32| {
        [ShardRecord {
            attempts,
            ..record(1, owner, Some(11))
        }]
    };
    let (leaving, left) = leaving(1, ExitStatus::Exited);
    let next = successor(1, 1);
    let carried = |agent: &mut Agent, now: u64| {
        let entries = sealed_entries(agent, now, &[next], None);
        assert_eq!(entries.len(), 1, "{entries:?}");
        entries[0].ended_exit
    };
    let rows = [
        ("the next tenure", at_attempts(OWN, exited + 1), Some(left)),
        ("one attempt past it", at_attempts(OWN, exited + 2), None),
        (
            "another owner past it",
            at_attempts(11, exited + 2),
            Some(left),
        ),
    ];
    for (name, later, kept) in rows {
        let mut agent = synced(&records, &[reporting_status(1)]);
        sealed_entries(&mut agent, REPORT_US, &[leaving], Some(&later));
        let read = carried(&mut agent, 2 * REPORT_US);
        assert_eq!(read, kept, "{name}: the sync and the exit in one turn");
        let mut agent = synced(&records, &[reporting_status(1)]);
        sealed_entries(&mut agent, REPORT_US, &[], Some(&later));
        sealed_entries(&mut agent, 2 * REPORT_US, &[leaving], None);
        let read = carried(&mut agent, 3 * REPORT_US);
        assert_eq!(read, kept, "{name}: the exit a turn behind the sync");
    }
}

#[test]
fn a_kept_exit_outlives_a_process_that_ends_with_no_exit_of_its_own_and_seals_in_a_held_restart() {
    use crate::failover::report::{ExitStatus, Restart};
    let records = [record(1, OWN, Some(11))];
    let (leaving, left) = leaving(1, ExitStatus::Restarting(Restart::TransferUnknown));
    let mut agent = synced(&records, &[leaving]);
    let second = successor(1, 1);
    let third = successor(1, 2);
    for (round, status) in [(2, second), (3, third)] {
        let entries = sealed_entries(&mut agent, round * REPORT_US, &[status], None);
        let read: Vec<_> = entries.iter().map(|e| e.ended_exit).collect();
        assert_eq!(read, [Some(left)], "report {round}");
    }
    let held = held_final(&records[0], run(9));
    let entries = sealed_entries(&mut agent, 4 * REPORT_US, &[held], None);
    assert_eq!(entries.len(), 1, "{entries:?}");
    let entry = entries[0];
    assert!(entry.held_restart(), "{entry:?}");
    assert_eq!((entry.exit, entry.ended_exit), (None, Some(left)));
}

#[test]
fn an_entry_the_agent_seals_under_no_status_neither_keeps_replaces_nor_ends_an_exit() {
    use crate::failover::report::{Exit, ExitOperation, ExitStatus, Restart};
    let records = [record(1, OWN, Some(11))];
    let (valid, left) = leaving(1, ExitStatus::Exited);
    let entry = valid.entry.unwrap();
    let (generation, epoch) = valid.tenure.unwrap();
    let earlier = Some((generation, ActivatedEpoch::new(epoch.get() - 2).unwrap()));
    let hold = held_final(&records[0], run(7)).entry.unwrap().recovery;
    let held = VolumeEntry {
        recovery: hold,
        ..entry
    };
    assert!(held.encode().is_ok(), "the codec takes it under no phase");
    let (own_entry, codec) = ((true, false), (false, true));
    let rows = [
        (
            "another volume",
            VolumeEntry {
                volume: volume(2),
                ..entry
            },
            Phase::Serving,
            own_entry,
        ),
        (
            "another tenure",
            VolumeEntry {
                tenure: earlier,
                ..entry
            },
            Phase::Serving,
            own_entry,
        ),
        (
            "a witness beside no retention account",
            VolumeEntry {
                witness: Some(true),
                ..entry
            },
            Phase::Serving,
            codec,
        ),
        (
            "a hold's recovery under the phase held",
            held,
            Phase::Held,
            codec,
        ),
    ];
    let next = successor(1, 1);
    let carried = |agent: &mut Agent| {
        let entries = sealed_entries(agent, 2 * REPORT_US, &[next], None);
        assert_eq!(entries.len(), 1, "{entries:?}");
        entries[0].ended_exit
    };
    let sealed_and_refused = |agent: &mut Agent, status: Status| {
        let inputs = Inputs {
            statuses: &[status],
            clock: clock(REPORT_US),
            ..Inputs::NONE
        };
        let out = agent.turn(REPORT_US, inputs);
        let report = out.report.expect("a report is due");
        let sealed = Reader::default().accept(&report, reader_key).unwrap();
        (sealed.entries.len(), out.entries_refused)
    };
    let refused = ExitStatus::Restarting(Restart::TransferRefused);
    for (name, wrong, phase, refuser) in rows {
        for status in [refused, ExitStatus::Received] {
            let exit = Exit {
                operation: ExitOperation::new([9; 16]).unwrap(),
                status,
            };
            let wrong = VolumeEntry {
                exit: Some(exit),
                ..wrong
            };
            let mismatched = Status {
                phase,
                entry: Some(wrong),
                ..valid
            };
            let reported = VolumeEntry {
                phase: Some(phase),
                ended: mismatched.ended,
                ..wrong
            };
            let refuses = (
                Agent::own_entry(&mismatched).is_none(),
                reported.encode().is_err(),
            );
            assert_eq!(refuses, refuser, "{name}: one of the two refuses it");
            let mut agent = synced(&records, &[reporting_status(1)]);
            let own = sealed_and_refused(&mut agent, mismatched);
            assert_eq!(own, (0, 1), "{name}, {status:?}: left out and counted");
            assert_eq!(carried(&mut agent), None, "{name}, {status:?}: none kept");
            let mut agent = synced(&records, &[valid]);
            sealed_entries(&mut agent, REPORT_US, &[mismatched], None);
            let read = carried(&mut agent);
            assert_eq!(read, Some(left), "{name}, {status:?}: one kept");
        }
    }
    let own = Status {
        entry: Some(VolumeEntry {
            exit: Some(Exit {
                operation: ExitOperation::new([9; 16]).unwrap(),
                status: refused,
            }),
            ..entry
        }),
        ..valid
    };
    let mut agent = synced(&records, &[valid]);
    sealed_entries(&mut agent, REPORT_US, &[own], None);
    let replaced = carried(&mut agent).map(|ended| ended.exit.status);
    assert_eq!(replaced, Some(refused), "the status's own entry");
}

#[test]
fn an_ended_exit_in_a_status_s_own_entry_is_sealed_in_no_entry() {
    use crate::failover::report::ExitStatus;
    let records = [record(1, OWN, Some(11))];
    let (_, left) = leaving(1, ExitStatus::Exited);
    let next = successor(1, 1);
    let supplied = Status {
        entry: next.entry.map(|entry| VolumeEntry {
            ended_exit: Some(left),
            ..entry
        }),
        ..next
    };
    let stamped = Agent::stamped(&supplied, supplied.entry.unwrap());
    assert!(stamped.encode().is_ok(), "a report's codec takes the entry");
    let mut agent = synced(&records, &[supplied]);
    let sealed = sealed_entries(&mut agent, REPORT_US, &[], None);
    let read: Vec<_> = (sealed.iter())
        .map(|entry| (entry.shard.get(), entry.tenure, entry.ended_exit))
        .collect();
    assert_eq!(read, [(1, supplied.tenure, None)], "the agent kept no exit");
}

#[test]
fn an_ended_exit_in_another_shard_s_entry_leaves_a_kept_exit_to_the_report_of_its_own_shard() {
    use crate::failover::report::ExitStatus;
    let records = [record(1, OWN, Some(11))];
    let later = [ShardRecord {
        attempts: records[0].attempts + 2,
        ..record(1, OWN, Some(11))
    }];
    let (leaving, left) = leaving(1, ExitStatus::Exited);
    let next = successor(1, 1);
    let other = Shard::new(2).unwrap();
    let moved = Status {
        shard: other,
        entry: next.entry.map(|entry| VolumeEntry {
            shard: other,
            ended_exit: Some(left),
            ..entry
        }),
        ..next
    };
    let mut agent = synced(&records, &[leaving]);
    let sealed = sealed_entries(&mut agent, REPORT_US, &[moved], None);
    let read: Vec<_> = (sealed.iter())
        .map(|entry| (entry.shard.get(), entry.ended_exit))
        .collect();
    assert_eq!(read, [(2, None)], "another shard's entry of the volume");
    let own = sealed_entries(&mut agent, 2 * REPORT_US, &[successor(1, 2)], Some(&later));
    let read: Vec<_> = (own.iter())
        .map(|entry| (entry.shard.get(), entry.ended_exit))
        .collect();
    assert_eq!(
        read,
        [(1, Some(left))],
        "the kept exit's first report of its shard"
    );
}

#[test]
fn a_replayed_sample_of_a_kept_exit_s_own_operation_leaves_the_exit_as_the_agent_kept_it() {
    use crate::failover::report::{Exit, ExitOperation, ExitStatus, Restart};
    let records = [record(1, OWN, Some(11))];
    let next = successor(1, 1);
    let carried = |samples: &[Status]| {
        let mut agent = synced(&records, &samples[..1]);
        for (turn, sample) in (1u64..).zip(&samples[1..]) {
            sealed_entries(&mut agent, turn * REPORT_US, &[*sample], None);
        }
        let now = samples.len() as u64 * REPORT_US;
        let entries = sealed_entries(&mut agent, now, &[next], None);
        assert_eq!(entries.len(), 1, "{entries:?}");
        entries[0].ended_exit
    };
    let ends = [
        ExitStatus::Exited,
        ExitStatus::Overtaken,
        ExitStatus::Restarting(Restart::TransferRefused),
    ];
    let earlier = [
        ExitStatus::Received,
        ExitStatus::Draining,
        ExitStatus::Withdrawn,
        ExitStatus::Waiting,
    ];
    for end in ends {
        let (ended, left) = leaving(1, end);
        for replay in earlier {
            let (replayed, _) = leaving(1, replay);
            let read = carried(&[ended, replayed]);
            assert_eq!(read, Some(left), "{end:?}, then {replay:?}");
        }
    }
    for kept in [ExitStatus::Withdrawn, ExitStatus::Waiting] {
        let (withdrawn, left) = leaving(1, kept);
        for replay in [ExitStatus::Received, ExitStatus::Draining] {
            let (replayed, _) = leaving(1, replay);
            let read = carried(&[withdrawn, replayed]);
            assert_eq!(read, Some(left), "{kept:?}, then {replay:?}");
        }
    }
    let steps = [
        ExitStatus::Withdrawn,
        ExitStatus::Waiting,
        ExitStatus::Exited,
    ];
    let forward: Vec<_> = steps.iter().map(|&step| leaving(1, step).0).collect();
    let (_, exited) = leaving(1, ExitStatus::Exited);
    assert_eq!(carried(&forward), Some(exited), "the operation's own steps");
    let (ended, _) = leaving(1, ExitStatus::Exited);
    let asked = |status: ExitStatus| Status {
        entry: ended.entry.map(|entry| VolumeEntry {
            exit: Some(Exit {
                operation: ExitOperation::new([9; 16]).unwrap(),
                status,
            }),
            ..entry
        }),
        ..ended
    };
    let read = carried(&[ended, asked(ExitStatus::Received)]);
    assert_eq!(read, None, "the incarnation's next request");
    let read = carried(&[ended, asked(ExitStatus::Waiting)]).map(|ended| ended.exit.status);
    assert_eq!(
        read,
        Some(ExitStatus::Waiting),
        "its next request, withdrawn"
    );
}

/// The entries an agent seals of one volume over three reports. The first report holds `last`, the entry of an
/// owner process at its end. The next two hold the entry of the process that follows it on the volume, which
/// serves one attempt on and carries no exit request of its own.
pub(crate) fn sealed_behind(last: VolumeEntry) -> Vec<VolumeEntry> {
    let (generation, epoch) = last.tenure.expect("the ended process names its tenure");
    let records = [ShardRecord {
        shard: last.shard,
        active: last.volume,
        generation,
        attempts: epoch.get() / 2,
        ..record(1, OWN, Some(11))
    }];
    let ended = Status {
        tenure: last.tenure,
        entry: Some(last),
        ..Status::idle(last.shard, last.volume, run(1), Phase::Serving)
    };
    let tenure = Some((generation, ActivatedEpoch::new(epoch.get() + 2).unwrap()));
    let next = Status {
        incarnation: incarnation(2),
        tenure,
        entry: Some(VolumeEntry {
            volume: last.volume,
            shard: last.shard,
            tenure,
            ..bare("vol-0", RecordedRole::Owner)
        }),
        ..ended
    };
    let mut agent = synced(&records, &[ended]);
    let mut sealed = sealed_entries(&mut agent, REPORT_US, &[], None);
    for round in 2..4 {
        sealed.extend(sealed_entries(&mut agent, round * REPORT_US, &[next], None));
    }
    assert_eq!(sealed.len(), 3, "{sealed:?}");
    sealed
}

#[test]
fn a_refused_transfer_tickets_once_behind_its_successor_s_status_and_again_behind_its_next_exit() {
    use crate::failover::report::alarm_tests::fired_on_entries;
    use crate::failover::report::{Exit, ExitOperation, ExitStatus, Restart};
    let row = "exit-restarting";
    let records = [record(1, OWN, Some(11))];
    let refused = ExitStatus::Restarting(Restart::TransferRefused);
    let (leaving, _) = leaving(1, refused);
    let mut agent = synced(&records, &[leaving]);
    let mut history = sealed_entries(&mut agent, REPORT_US, &[], None);
    assert_eq!(fired_on_entries(row, &history), 0, "the owner's own exit");
    let next = successor(1, 1);
    for round in 2..6 {
        history.extend(sealed_entries(&mut agent, round * REPORT_US, &[next], None));
        assert_eq!(fired_on_entries(row, &history), 1, "report {round}");
    }
    let asking = |status: ExitStatus| Status {
        entry: next.entry.map(|entry| VolumeEntry {
            exit: Some(Exit {
                operation: ExitOperation::new([9; 16]).unwrap(),
                status,
            }),
            ..entry
        }),
        ..next
    };
    for (round, status) in [(6, ExitStatus::Received), (7, refused)] {
        history.extend(sealed_entries(
            &mut agent,
            round * REPORT_US,
            &[asking(status)],
            None,
        ));
        let cleared = history.last().unwrap().ended_exit;
        assert_eq!(
            (cleared, fired_on_entries(row, &history)),
            (None, 1),
            "{status:?}"
        );
    }
    let third = successor(1, 2);
    for round in 8..10 {
        history.extend(sealed_entries(
            &mut agent,
            round * REPORT_US,
            &[third],
            None,
        ));
        assert_eq!(fired_on_entries(row, &history), 2, "report {round}");
    }
}

#[test]
fn a_failed_transfer_whose_record_passes_its_next_tenure_ahead_of_a_report_tickets_at_the_first_report()
 {
    use crate::failover::report::alarm_tests::fired_on_entries;
    use crate::failover::report::{ExitStatus, Restart};
    let records = [record(1, OWN, Some(11))];
    let later = [ShardRecord {
        attempts: records[0].attempts + 2,
        ..record(1, OWN, Some(11))
    }];
    for failed in [Restart::TransferRefused, Restart::TransferUnknown] {
        let (leaving, left) = leaving(1, ExitStatus::Restarting(failed));
        let mut agent = synced(&records, &[leaving]);
        let out = sync_at(&mut agent, REPORT_US / 2, &later, &[]);
        assert_eq!(out.report, None, "{failed:?}: the sync seals no report");
        let next = successor(1, 1);
        let (mut history, mut carried) = (Vec::new(), Vec::new());
        for round in 1..4 {
            let sealed = sealed_entries(&mut agent, round * REPORT_US, &[next], Some(&later));
            carried.extend(sealed.iter().map(|entry| entry.ended_exit));
            history.extend(sealed);
            let fired = fired_on_entries("exit-restarting", &history);
            assert_eq!(fired, 1, "{failed:?}: report {round}");
        }
        assert_eq!(carried, [Some(left), None, None], "{failed:?}");
    }
}

#[test]
fn a_held_load_s_final_entry_keeps_its_form_beside_a_kept_exit() {
    use crate::failover::report::{ExitStatus, Metadata};
    let records = [record(1, OWN, Some(11))];
    let (leaving, left) = leaving(1, ExitStatus::Exited);
    let finals = [
        unrefused_load_final(&records[0], run(9), Metadata::Collided),
        unrefused_load_final(&records[0], run(9), Metadata::MetadataFailed),
        held_load_final(&records[0], run(9)),
    ];
    for last in finals {
        let plain = last.entry.unwrap();
        assert!(plain.held_load(), "{plain:?}");
        let mut agent = synced(&records, &[leaving]);
        let entries = sealed_entries(&mut agent, 2 * REPORT_US, &[last], None);
        assert_eq!(entries.len(), 1, "{entries:?}");
        let entry = entries[0];
        assert_eq!(entry.ended_exit, Some(left));
        assert!(entry.held_load(), "{entry:?}");
        assert_eq!(entry.held_unrefused_load(), plain.held_unrefused_load());
        assert_eq!(entry.held_shape(), plain.held_shape());
    }
}

#[test]
fn a_later_sample_of_a_kept_exit_behind_a_record_past_its_next_tenure_reaches_the_first_report() {
    use crate::failover::report::alarm_tests::fired_on_entries;
    use crate::failover::report::{ExitStatus, Restart};
    let records = [record(1, OWN, Some(11))];
    let later = [ShardRecord {
        attempts: records[0].attempts + 2,
        ..record(1, OWN, Some(11))
    }];
    let refused = ExitStatus::Restarting(Restart::TransferRefused);
    for (kept, in_one_turn) in [
        (ExitStatus::Withdrawn, true),
        (ExitStatus::Waiting, true),
        (ExitStatus::Withdrawn, false),
    ] {
        let (waiting, _) = leaving(1, kept);
        let (ended, left) = leaving(1, refused);
        let mut agent = synced(&records, &[waiting]);
        let out = match in_one_turn {
            true => sync_at(&mut agent, REPORT_US / 2, &later, &[ended]),
            false => {
                sync_at(&mut agent, REPORT_US / 4, &later, &[]);
                sync_at(&mut agent, REPORT_US / 2, &later, &[ended])
            }
        };
        assert_eq!(out.report, None, "{kept:?}: no report is sealed yet");
        let next = successor(1, 1);
        let first = sealed_entries(&mut agent, REPORT_US, &[next], Some(&later));
        let carried: Vec<_> = first.iter().map(|entry| entry.ended_exit).collect();
        assert_eq!(carried, [Some(left)], "{kept:?} {in_one_turn}");
        let mut history = first;
        history.extend(sealed_entries(
            &mut agent,
            2 * REPORT_US,
            &[next],
            Some(&later),
        ));
        assert_eq!(history[1].ended_exit, None, "{kept:?} {in_one_turn}");
        assert_eq!(fired_on_entries("exit-restarting", &history), 1, "{kept:?}");
    }
}

#[test]
fn a_kept_exit_stays_behind_a_refused_seal_until_a_sealed_report_carried_it() {
    use crate::failover::report::{ExitStatus, ReportError, SealError};
    let records = [record(1, OWN, Some(11))];
    let later = [ShardRecord {
        attempts: records[0].attempts + 2,
        ..record(1, OWN, Some(11))
    }];
    let (leaving, left) = leaving(1, ExitStatus::Exited);
    let next = successor(1, 1);
    let mut agent = synced(&records, &[leaving]);
    let over = Gauge::Known {
        used: 2,
        limit: NonZeroU64::MIN,
    };
    let inputs = Inputs {
        statuses: &[next],
        clock: clock(REPORT_US),
        host: HostSample {
            recovery_io: over,
            ..HostSample::UNAVAILABLE
        },
        ..Inputs::NONE
    };
    let out = agent.turn(REPORT_US, inputs);
    assert_eq!(out.entries_refused, 0, "the successor's entry encodes");
    let refusal = Some(SealError::Field(ReportError::Field));
    assert_eq!((out.report, out.seal_refused), (None, refusal));
    for (round, carried) in [(1, Some(left)), (2, None)] {
        let now = round * REPORT_US + 1;
        let entries = sealed_entries(&mut agent, now, &[next], Some(&later));
        assert_eq!(entries.len(), 1, "{entries:?}");
        assert_eq!(entries[0].ended_exit, carried, "report {round}");
    }
}

fn declared_owner_s_listing_and_nominations(
    records: &[ShardRecord],
    owned: &[Status],
) -> (Vec<u32>, Vec<VolumeId>) {
    let shards: Vec<u32> = records.iter().map(|record| record.shard.get()).collect();
    let waits: Vec<Status> = (shards.iter())
        .map(|&shard| status(shard, Phase::Standby))
        .collect();
    let placement = probing_placement();
    let mut owner = probing_agent_over(11, &placement, records, owned);
    let mut standby = probing_agent_over(OWN, &placement, records, &waits);
    let (mut listed, mut nominated) = (Vec::new(), Vec::new());
    for t in (2 * H..=9 * H).step_by(H as usize) {
        let sent = owner.turn(
            t - 7,
            Inputs {
                statuses: owned,
                clock: clock(t - 7),
                ..Inputs::NONE
            },
        );
        let (header, entries) = beat_to(&sent, OWN);
        assert!(!header.healthy, "{t}: the held process");
        let entries: Vec<u32> = entries.iter().map(|entry| entry.shard.get()).collect();
        assert!(listed.is_empty() || listed == entries, "{t}: {entries:?}");
        listed = entries;
        let beats: Vec<Vec<u8>> = (sent.heartbeats.iter())
            .filter(|(to, _)| *to == host(OWN))
            .map(|(_, bytes)| bytes.clone())
            .collect();
        let admitted = standby.turn(
            t - 6,
            Inputs {
                heartbeats: &slices(&beats),
                clock: clock(t - 6),
                ..Inputs::NONE
            },
        );
        assert!(admitted.refused.is_empty(), "{:?}", admitted.refused);
        nominated.extend(
            nominations(&admitted)
                .into_iter()
                .map(|(volume, ..)| volume),
        );
        let requests: Vec<_> = standby.watch().probes().collect();
        let votes: Vec<Vec<u8>> = (requests.into_iter())
            .flat_map(|r| [50, 51].map(|prober| answer(r, prober, host(OWN), DECLARED)))
            .collect();
        let out = standby.turn(
            t,
            Inputs {
                statuses: &waits,
                probes: &slices(&votes),
                clock: clock(t),
                ..Inputs::NONE
            },
        );
        assert!(out.probes_refused.is_empty(), "{:?}", out.probes_refused);
        nominated.extend(nominations(&out).into_iter().map(|(volume, ..)| volume));
    }
    nominated.sort_unstable();
    nominated.dedup();
    (listed, nominated)
}

#[test]
fn a_held_owners_heartbeat_keeps_the_shards_whose_tenures_it_lists_from_the_standbys_nomination() {
    let superseded = ShardRecord {
        attempts: 4,
        ..record(4, 11, Some(OWN))
    };
    let records = [
        record(1, 11, Some(OWN)),
        record(2, 11, Some(OWN)),
        record(3, 11, Some(OWN)),
        superseded,
    ];
    let held = Status {
        ended: Some(Ended::Held),
        ..status(1, Phase::Held)
    };
    let owned = [
        held,
        status(2, Phase::Serving),
        status(3, Phase::Serving),
        status(4, Phase::Serving),
    ];
    let (listed, nominated) = declared_owner_s_listing_and_nominations(&records, &owned);
    assert_eq!(listed, [2, 3, 4], "one entry a serving tenure");
    assert_eq!(nominated, [volume(1), volume(4)]);
}

#[test]
fn an_unhealthy_heartbeat_leaves_out_a_tenure_whose_last_report_is_older_than_the_grace() {
    let records = [1, 2, 3, 4].map(|shard| record(shard, 11, Some(OWN)));
    let held = Status {
        ended: Some(Ended::Held),
        ..status(1, Phase::Held)
    };
    let stalled = Status {
        report_age_us: Some(RESTART_GRACE_US),
        ..status(2, Phase::Serving)
    };
    let withdrawn = Status {
        phase: Phase::Withdrawn,
        ended: Some(Ended::Held),
        report_age_us: None,
        ..status(3, Phase::Serving)
    };
    let owned = [held, stalled, withdrawn, status(4, Phase::Serving)];
    let (listed, nominated) = declared_owner_s_listing_and_nominations(&records, &owned);
    assert_eq!(
        listed,
        [4],
        "the tenure whose Report is younger than the grace"
    );
    assert_eq!(nominated, [volume(1), volume(2), volume(3)]);
    let (listed, nominated) = declared_owner_s_listing_and_nominations(&records, &owned[1..]);
    assert_eq!(listed, [4], "the withdrawn tenure's label alone declares");
    assert_eq!(nominated, [volume(1), volume(2), volume(3)]);
}
#[path = "agent_pair_tests.rs"]
mod pair;
#[path = "agent_wire_tests.rs"]
mod wire;
