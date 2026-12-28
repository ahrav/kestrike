//! An accepted sync binds peer keys to the placement for that directory version.

use std::collections::{BTreeMap, BTreeSet};

use super::tests::{
    OWN, REPORT_US, agent, at, beat_to, boot_of, dead_votes, directory, directory_keyed, fired,
    host_key, keys, nominations, placement, planted, record, reporting, sent_request, slices,
    status, synced,
};
use super::{Agent, Inputs, Keys, Outputs, Synced};
use crate::failover::arbiter::Partition;
use crate::failover::detect::Liveness;
use crate::failover::detect::beat::{self, BeatError, BeatKey, Header};
use crate::failover::detect::host::{ProbeRequest, Reading, WatchRefusal};
use crate::failover::detect::probe::{self, Message, ProbeError, ProbeKey};
use crate::failover::detect::tests::{SILENT, bounds, clock, header, sealed};
use crate::failover::records::{Host, ShardRecord, VolumeId};
use crate::failover::report::Phase;
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::sim::instance_of_host;
use crate::failover::standbys::Zone;
use crate::failover::zone_loop::directory::{
    Color, DerivedKey, Directory, DirectoryRefusal, DirectoryState, HostEntry, HostProjection,
    Listing, Placement,
};
use crate::host::HostGate;
use crate::host::link::Status;
use crate::host::time_namespace::Source;

const OWNER: u64 = 11;
const PROBERS: [u64; 2] = [21, 22];
const STEP: u64 = 5;

struct Listed(Directory<HostProjection>);

impl Listed {
    fn of(version: u64, placement: &[(Host, Partition)]) -> Self {
        Self(directory(version, placement))
    }

    fn beside(version: u64, placement: &[(Host, Partition)], elsewhere: &[u64]) -> Self {
        let elsewhere: Vec<Host> = elsewhere.iter().copied().map(host).collect();
        let listed = (placement, &elsewhere[..]);
        Self(directory_keyed(version, listed, host_key, host_key))
    }

    fn synced<'a>(&'a self, records: &'a [ShardRecord]) -> Synced<'a> {
        Synced {
            records,
            directory: &self.0,
        }
    }
}

fn placed(hosts: &[u64]) -> Vec<(Host, Partition)> {
    let listed = |(h, _): &(Host, Partition)| hosts.contains(&h.get());
    placement().into_iter().filter(listed).collect()
}

fn agent_of(own: u64) -> Agent {
    Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (host(own), boot_of(host(own)), 500),
        bounds(),
        keys(host(own)),
        reporting(host(own), REPORT_US),
    )
    .unwrap()
}

fn agent_under(own: u64, host_key: &[u8; 32], boot: u8) -> Agent {
    Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (host(own), [boot; 16], 500 + u64::from(boot)),
        bounds(),
        Keys::of(host_key),
        reporting(host(own), REPORT_US),
    )
    .unwrap()
}

#[derive(Default)]
struct Mail {
    beats: Vec<Vec<u8>>,
    probes: Vec<Vec<u8>>,
}

#[derive(Default)]
struct Mesh {
    agents: BTreeMap<u64, Agent>,
    mail: BTreeMap<u64, Mail>,
    nominated: Vec<(VolumeId, Target)>,
    refused: BTreeSet<String>,
    suspecting: BTreeSet<u64>,
}

impl Mesh {
    fn start(&mut self, hosts: &[u64]) {
        for own in hosts {
            self.agents.insert(*own, agent_of(*own));
        }
    }

    fn step(&mut self, now: u64, listed: &Listed, records: &[ShardRecord]) {
        self.step_each(now, |_| (listed, records));
    }

    fn step_each<'a>(&mut self, now: u64, view: impl Fn(u64) -> (&'a Listed, &'a [ShardRecord])) {
        let mut sent = Vec::new();
        for (own, agent) in &mut self.agents {
            let (listed, records) = view(*own);
            let mail = self.mail.remove(own).unwrap_or_default();
            let waits = |r: &&ShardRecord| r.standby == Some(host(*own));
            let waiting = |r: &ShardRecord| Status {
                pending: 0,
                ..status(r.shard.get(), Phase::Standby)
            };
            let statuses: Vec<Status> = records.iter().filter(waits).map(waiting).collect();
            let out = agent.turn(
                now,
                Inputs {
                    statuses: &statuses,
                    heartbeats: &slices(&mail.beats),
                    probes: &slices(&mail.probes),
                    sync: Some(listed.synced(records)),
                    clock: clock(now),
                    ..Inputs::NONE
                },
            );
            if *own == OWN {
                let sent = nominations(&out).into_iter();
                self.nominated
                    .extend(sent.map(|(volume, target, _)| (volume, target)));
            }
            let refused = out.refused.iter().map(|refusal| format!("{refusal:?}"));
            let probes = out.probes_refused.iter().map(|r| format!("probe {r:?}"));
            self.refused.extend(refused.chain(probes));
            if out.repair.is_some() {
                self.suspecting.insert(*own);
            }
            sent.push(out);
        }
        for out in sent {
            for (to, bytes) in out.heartbeats {
                self.mail.entry(to.get()).or_default().beats.push(bytes);
            }
            for (to, bytes) in out.probes {
                let mail = self.mail.entry(to.get()).or_default();
                mail.probes.push(bytes.to_vec());
            }
        }
    }

    fn run(
        &mut self,
        times: std::ops::RangeInclusive<u64>,
        listed: &Listed,
        records: &[ShardRecord],
    ) {
        for now in times.step_by(STEP as usize) {
            self.step(now, listed, records);
        }
    }
}

fn zone(standby: Option<u64>) -> [ShardRecord; 3] {
    [
        record(1, OWNER, standby),
        record(2, PROBERS[0], Some(PROBERS[1])),
        record(3, 31, Some(PROBERS[0])),
    ]
}

fn joined_standby() -> Mesh {
    let before = Listed::of(1, &placed(&[11, 12, 13, 14, 21, 22, 31]));
    let after = Listed::of(2, &placement());
    let mut mesh = Mesh::default();
    mesh.start(&[OWNER, PROBERS[0], PROBERS[1], 31]);
    mesh.run(0..=20, &before, &zone(None));
    let records = zone(Some(OWN));
    mesh.start(&[OWN]);
    mesh.run(25..=100, &after, &records);
    assert_eq!(mesh.nominated, [], "the owner's heartbeats keep it alive");
    mesh.agents.remove(&OWNER);
    mesh.run(105..=300, &after, &records);
    mesh
}

#[test]
fn a_shard_whose_standby_no_other_agent_can_hear_is_taken_over_when_its_owner_ends() {
    let mesh = joined_standby();
    let record = zone(Some(OWN))[0];
    let expected = (record.active, Target::of(&record));
    assert!(
        !mesh.nominated.is_empty() && mesh.nominated.iter().all(|named| *named == expected),
        "the owner ended at 100 and the run ends at 300: the standby's agent hands its process {:?}",
        mesh.nominated
    );
    assert_eq!(mesh.refused, BTreeSet::new());
    assert_eq!(mesh.suspecting, BTreeSet::new());
}

fn three_joined() -> (Mesh, u64) {
    let before = Listed::of(1, &placed(&[11, 14, 21, 22, 31]));
    let after = Listed::of(2, &placement());
    let mut mesh = Mesh::default();
    mesh.start(&[OWNER, PROBERS[0], PROBERS[1], 31]);
    mesh.run(0..=20, &before, &zone(None));
    let mut records = zone(Some(OWN)).to_vec();
    records.push(record(4, 12, Some(13)));
    mesh.start(&[OWN, 12, 13]);
    mesh.run(25..=200, &after, &records);
    (mesh, 200)
}

#[test]
fn three_hosts_that_join_a_zone_whose_agents_run_are_heard_by_every_agent() {
    let (mesh, now) = three_joined();
    for (own, agent) in &mesh.agents {
        for joined in [OWN, 12, 13].into_iter().filter(|joined| joined != own) {
            let watch = agent.watch();
            assert_eq!(
                (watch.liveness(host(joined)), watch.hears(host(joined), now)),
                (Some(Liveness::Alive), true),
                "host {own} reads host {joined}"
            );
        }
    }
    assert_eq!(mesh.refused, BTreeSet::new());
    assert_eq!(
        mesh.suspecting,
        BTreeSet::new(),
        "no agent returned a repair demand"
    );
}

#[test]
fn the_control_that_keeps_the_keys_of_its_first_sync_fails_both_joins() {
    let mesh = planted("first-keys", joined_standby);
    assert!(fired(), "the plant changed a sync");
    assert_eq!(
        mesh.nominated,
        [],
        "the control's probers answer no request of the standby"
    );
    let sender = ["Beat(Sender)", "probe Sender"].map(String::from);
    assert_eq!(mesh.refused, BTreeSet::from(sender));
    let (mesh, _) = planted("first-keys", three_joined);
    assert!(fired(), "the plant changed a sync");
    assert_eq!(
        mesh.suspecting,
        BTreeSet::from([OWNER, PROBERS[0], PROBERS[1], 31]),
        "each agent built before the three hosts joined suspects itself"
    );
}

fn joined_owner() -> (Mesh, Listed, Vec<ShardRecord>) {
    let before = Listed::of(1, &placed(&[OWN, 11, 13, 14, 21, 22, 31]));
    let after = Listed::of(2, &placement());
    let mut records = zone(Some(OWN)).to_vec();
    records.push(record(4, OWNER, Some(31)));
    let mut mesh = Mesh::default();
    mesh.start(&[OWN, OWNER, PROBERS[0], PROBERS[1], 31]);
    mesh.run(0..=20, &before, &records);
    records[0] = record(1, 12, Some(OWN));
    mesh.start(&[12]);
    mesh.run(25..=200, &after, &records);
    (mesh, after, records)
}

#[test]
fn a_working_owner_listed_after_its_standby_started_is_nominated_for_no_takeover() {
    let (mut mesh, after, records) = joined_owner();
    assert_eq!(
        mesh.nominated,
        [],
        "host 12 owns shard 1 from 25 to 200 and heartbeats"
    );
    let watch = mesh.agents[&OWN].watch();
    assert_eq!(
        (watch.liveness(host(12)), watch.hears(host(12), 200)),
        (Some(Liveness::Alive), true),
        "the standby reads its owner"
    );
    assert_eq!(mesh.refused, BTreeSet::new());
    assert_eq!(mesh.suspecting, BTreeSet::new());
    mesh.agents.remove(&12);
    mesh.run(205..=300, &after, &records);
    let expected = (records[0].active, Target::of(&records[0]));
    assert!(
        !mesh.nominated.is_empty() && mesh.nominated.iter().all(|named| *named == expected),
        "host 12 ended at 200 and the run ends at 300: the standby's agent hands its process {:?}",
        mesh.nominated
    );
}

fn three_joined_beside_a_standby() -> Mesh {
    let before = Listed::of(1, &placed(&[OWN, 11, 21, 22, 31]));
    let after = Listed::of(2, &placement());
    let owned = |standbys: [Option<u64>; 3]| {
        [
            record(1, OWNER, Some(OWN)),
            record(2, PROBERS[0], standbys[0]),
            record(3, PROBERS[1], standbys[1]),
            record(4, 31, standbys[2]),
        ]
    };
    let mut mesh = Mesh::default();
    mesh.start(&[OWN, OWNER, PROBERS[0], PROBERS[1], 31]);
    mesh.run(0..=20, &before, &owned([None; 3]));
    let records = owned([12, 13, 14].map(Some));
    mesh.start(&[12, 13, 14]);
    mesh.run(25..=100, &after, &records);
    assert_eq!(mesh.nominated, [], "the owner's heartbeats keep it alive");
    mesh.agents.remove(&OWNER);
    mesh.run(105..=300, &after, &records);
    mesh
}

#[test]
fn a_standby_beside_three_hosts_listed_later_is_nominated_when_its_owner_ends() {
    let mesh = three_joined_beside_a_standby();
    let record = record(1, OWNER, Some(OWN));
    let expected = (record.active, Target::of(&record));
    assert!(
        !mesh.nominated.is_empty() && mesh.nominated.iter().all(|named| *named == expected),
        "the owner ended at 100 and the run ends at 300: the standby's agent hands its process {:?}",
        mesh.nominated
    );
    assert_eq!(mesh.refused, BTreeSet::new());
    assert_eq!(
        mesh.suspecting,
        BTreeSet::new(),
        "no agent returned a repair demand"
    );
}

#[test]
fn the_control_that_keeps_the_keys_of_its_first_sync_nominates_a_working_later_owner_and_no_ended_one()
 {
    let (mesh, _, records) = planted("first-keys", joined_owner);
    assert!(fired(), "the plant changed a sync");
    let expected = (records[0].active, Target::of(&records[0]));
    assert!(
        !mesh.nominated.is_empty() && mesh.nominated.iter().all(|named| *named == expected),
        "the control's standby and probers read the working host 12 silent: {:?}",
        mesh.nominated
    );
    let mesh = planted("first-keys", three_joined_beside_a_standby);
    assert!(fired(), "the plant changed a sync");
    assert_eq!(
        mesh.nominated,
        [],
        "the control's standby suspects itself and takes no nomination"
    );
    assert_eq!(
        mesh.suspecting,
        BTreeSet::from([OWN, OWNER, PROBERS[0], PROBERS[1], 31]),
        "each agent built before the three hosts joined suspects itself"
    );
}

fn rekeyed(version: u64, changed: u64) -> Listed {
    rekeyed_in(version, &[changed], &[changed])
}

fn rekeyed_in(version: u64, beats: &[u64], probes: &[u64]) -> Listed {
    let key = |changed: &[u64], h: Host| match changed.contains(&h.get()) {
        true => rekeyed_key(h.get()),
        false => host_key(h),
    };
    let listed = (&placement()[..], &[][..]);
    Listed(directory_keyed(
        version,
        listed,
        |h| key(beats, h),
        |h| key(probes, h),
    ))
}

fn rekeyed_key(changed: u64) -> [u8; 32] {
    [changed as u8 ^ 0x5A; 32]
}

fn sealed_under(header: &Header, host_key: &[u8; 32]) -> Vec<u8> {
    let mut out = vec![0; beat::MAX_LEN];
    let key = BeatKey::derive(host_key);
    let len = beat::encode(header, &[], host(OWN), &key, &mut out).unwrap();
    out.truncate(len);
    out
}

fn answer_under(request: ProbeRequest, prober: u64, host_key: &[u8; 32]) -> Vec<u8> {
    reply_under(request, prober, SILENT, host_key)
}

fn reply_under(
    request: ProbeRequest,
    prober: u64,
    reading: Reading,
    host_key: &[u8; 32],
) -> Vec<u8> {
    let reply = Message::Reply { request, reading };
    let (own, key) = (host(OWN), ProbeKey::derive(host_key));
    probe::encode(&reply, boot_of(own), host(prober), own, &key).to_vec()
}

fn turned(
    agent: &mut Agent,
    now: u64,
    sync: Option<Synced<'_>>,
    beats: &[Vec<u8>],
    probes: &[Vec<u8>],
) -> Outputs {
    let statuses = [status(1, Phase::Standby), status(2, Phase::Standby)];
    agent.turn(
        now,
        Inputs {
            statuses: &statuses,
            heartbeats: &slices(beats),
            probes: &slices(probes),
            sync,
            clock: clock(now),
            ..Inputs::NONE
        },
    )
}

fn owners(out: &Outputs) -> Vec<u64> {
    let named = nominations(out).into_iter();
    let mut owners: Vec<u64> = named.map(|(_, target, _)| target.owner.get()).collect();
    owners.sort_unstable();
    owners
}

fn two_nominated() -> (Agent, u64) {
    let records = [record(1, 11, Some(OWN)), record(2, 12, Some(OWN))];
    let mut agent = synced(&records, &[]);
    let first = [11, 12].map(|peer| sealed(&header(peer, 5, 7), &[], OWN));
    let admitted = turned(&mut agent, 1, None, &first, &[]);
    assert!(admitted.refused.is_empty(), "{:?}", admitted.refused);
    for now in (10..=90).step_by(10) {
        let votes = dead_votes(&agent);
        if owners(&turned(&mut agent, now, None, &[], &votes)) == [11, 12] {
            return (agent, now);
        }
    }
    panic!("both silent owners are nominated inside nine windows");
}

#[test]
fn a_key_that_changes_under_a_suspected_peer_ends_its_suspicion_and_leaves_the_other_peer_s() {
    let records = [record(1, 11, Some(OWN)), record(2, 12, Some(OWN))];
    let (mut agent, nominated_at) = two_nominated();
    let changed = rekeyed(2, 11);
    let now = nominated_at + 10;
    let out = turned(&mut agent, now, Some(changed.synced(&records)), &[], &[]);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(
        owners(&out),
        [12],
        "silence heard under host 11's earlier key nominates nothing; host 12 is nominated on the votes it held"
    );
    let watch = agent.watch();
    assert_eq!(watch.liveness(host(11)), Some(Liveness::Alive));
    let unchanged = watch.liveness(host(12));
    assert!(
        matches!(unchanged, Some(Liveness::Dead(_))),
        "{unchanged:?}"
    );
    let replayed = [
        sealed(&header(12, 5, 7), &[], OWN),
        sealed(&header(12, 4, 9), &[], OWN),
    ];
    let out = turned(&mut agent, now + 1, None, &replayed, &[]);
    assert_eq!(
        out.refused,
        [WatchRefusal::Replay; 2],
        "host 12 keeps its replay floor: its admitted sequence and its boot stamp"
    );
    let mut again = Vec::new();
    for later in (now + 10..=now + 120).step_by(10) {
        let votes = dead_votes(&agent);
        again = owners(&turned(&mut agent, later, None, &[], &votes));
        if again.contains(&11) {
            break;
        }
    }
    assert_eq!(
        again,
        [11, 12],
        "host 11 stays silent under its new key and is nominated on votes of its new row"
    );
}

#[test]
fn a_heartbeat_sealed_under_a_peer_s_earlier_key_is_refused_by_its_tag_behind_the_change() {
    let records = [record(1, 11, Some(OWN))];
    let mut agent = synced(&records, &[]);
    let earlier = sealed(&header(11, 5, 7), &[], OWN);
    let out = turned(
        &mut agent,
        1,
        None,
        &[earlier.clone(), earlier.clone()],
        &[],
    );
    assert_eq!(
        out.refused,
        [WatchRefusal::Replay],
        "under the earlier key the floor refuses the heartbeat's second delivery"
    );
    let changed = rekeyed_in(2, &[11], &[]);
    let out = turned(&mut agent, 5, Some(changed.synced(&records)), &[], &[]);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    let before = agent.watch().snapshot();
    let next = sealed(&header(11, 5, 8), &[], OWN);
    let out = turned(&mut agent, 6, None, &[earlier, next], &[]);
    assert_eq!(
        out.refused,
        [WatchRefusal::Beat(BeatError::Tag); 2],
        "the admitted heartbeat and its successor under the earlier key fail the new key's tag"
    );
    assert_eq!(agent.watch().snapshot(), before);
    assert!(!agent.watch().hears(host(11), 6));
    let acknowledged = |out: &Outputs| {
        let (sent, _) = beat_to(out, 11);
        (sent.ack, sent.ack_boot)
    };
    assert_eq!(
        acknowledged(&turned(&mut agent, 10, None, &[], &[])),
        (0, [0; 16]),
        "the agent acknowledges no heartbeat it admitted under the earlier key"
    );
    let older_boot = sealed_under(&header(11, 4, 1), &rekeyed_key(11));
    let out = turned(&mut agent, 11, None, &[older_boot], &[]);
    assert!(
        out.refused.is_empty(),
        "a boot stamped below the earlier key's floor is admitted under the new key: {:?}",
        out.refused
    );
    assert!(agent.watch().hears(host(11), 11));
    assert_eq!(
        acknowledged(&turned(&mut agent, 20, None, &[], &[])),
        (1, [4; 16])
    );
}

#[test]
fn a_prober_whose_key_changes_votes_again_under_its_new_key() {
    let records = [record(1, 11, Some(OWN))];
    let mut agent = synced(&records, &[]);
    let mut now = 0;
    let unanswered = loop {
        now += 10;
        assert!(
            now <= 90,
            "the silent owner is nominated inside nine windows"
        );
        let votes = dead_votes(&agent);
        let out = turned(&mut agent, now, None, &[], &votes);
        if owners(&out) == [11] {
            break sent_request(&out, PROBERS[1]);
        }
    };
    let changed = rekeyed_in(2, &[], &[PROBERS[0]]);
    now += 10;
    let out = turned(&mut agent, now, Some(changed.synced(&records)), &[], &[]);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(
        owners(&out),
        [0; 0],
        "the vote host 21 cast under its earlier key no longer counts toward the quorum"
    );
    let late = answer_under(unanswered, PROBERS[1], &host_key(host(PROBERS[1])));
    let out = turned(&mut agent, now + 1, None, &[], &[late]);
    assert_eq!(
        (out.probes_refused, out.refused),
        (vec![], vec![WatchRefusal::Stale]),
        "host 22's reply to the request of the earlier cycle is bound and authentic, and that cycle is closed"
    );
    let mut refused = Vec::new();
    for _ in 0..6 {
        now += 10;
        let asked: Vec<ProbeRequest> = agent.watch().probes().collect();
        let votes: Vec<Vec<u8>> = (asked.iter())
            .flat_map(|request| {
                let earlier = host_key(host(PROBERS[0]));
                [
                    answer_under(*request, PROBERS[0], &earlier),
                    answer_under(*request, PROBERS[1], &host_key(host(PROBERS[1]))),
                ]
            })
            .collect();
        let out = turned(&mut agent, now, None, &[], &votes);
        assert_eq!(
            owners(&out),
            [0; 0],
            "one partition's vote is no quorum at {now}"
        );
        refused.extend(out.probes_refused);
    }
    assert!(
        !refused.is_empty() && refused.iter().all(|refusal| *refusal == ProbeError::Tag),
        "each reply under host 21's earlier key fails the new key's tag: {refused:?}"
    );
    let mut sent = Vec::new();
    for _ in 0..6 {
        now += 10;
        let asked: Vec<ProbeRequest> = agent.watch().probes().collect();
        let votes: Vec<Vec<u8>> = (asked.iter())
            .flat_map(|request| {
                [
                    answer_under(*request, PROBERS[0], &rekeyed_key(PROBERS[0])),
                    answer_under(*request, PROBERS[1], &host_key(host(PROBERS[1]))),
                ]
            })
            .collect();
        let out = turned(&mut agent, now, None, &[], &votes);
        assert_eq!(out.probes_refused, [], "at {now}");
        sent = owners(&out);
        if !sent.is_empty() {
            break;
        }
    }
    assert_eq!(
        sent,
        [11],
        "host 21's votes under its new key complete the quorum"
    );
}

fn other_records() -> [Vec<ShardRecord>; 2] {
    let more = vec![record(1, 11, Some(OWN)), record(2, 21, Some(OWN))];
    [more, Vec::new()]
}

fn refused_whole(first: &Listed, refused: Synced<'_>) -> Vec<WatchRefusal> {
    let records = [record(1, 11, Some(OWN))];
    let mut pair = [agent(), agent()];
    let [subject, twin] = &mut pair;
    for agent in [&mut *subject, &mut *twin] {
        let out = turned(agent, 0, Some(first.synced(&records)), &[], &[]);
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        let beat = sealed(&header(11, 5, 7), &[], OWN);
        assert!(turned(agent, 1, None, &[beat], &[]).refused.is_empty());
    }
    let out = turned(subject, 10, Some(refused), &[], &[]);
    let unsynced = turned(twin, 10, None, &[], &[]);
    assert!(!unsynced.heartbeats.is_empty(), "a heartbeat is due at 10");
    assert_eq!(
        out.heartbeats, unsynced.heartbeats,
        "the turn sends the heartbeats of a turn with no sync, to the placement in force"
    );
    assert_eq!(subject.watch().snapshot(), twin.watch().snapshot());
    assert_eq!(
        (subject.version, &subject.roles, &subject.standby_named),
        (twin.version, &twin.roles, &twin.standby_named),
        "the version in force and the roles of the records in force"
    );
    let next = sealed(&header(11, 5, 8), &[], OWN);
    for agent in [&mut *subject, &mut *twin] {
        let again = turned(
            agent,
            11,
            Some(first.synced(&records)),
            std::slice::from_ref(&next),
            &[],
        );
        assert!(
            again.refused.is_empty(),
            "the version and the keys in force are the first sync's: {:?}",
            again.refused
        );
    }
    assert_eq!(subject.watch().snapshot(), twin.watch().snapshot());
    out.refused
}

#[test]
fn a_sync_below_the_version_in_force_changes_nothing() {
    let first = Listed::of(2, &placement());
    let older = rekeyed(1, 11);
    let fewer = Listed::of(1, &placed(&[OWN, 11, 21]));
    for stale in [&older, &fewer] {
        for records in other_records() {
            assert_eq!(
                refused_whole(&first, stale.synced(&records)),
                [WatchRefusal::Version]
            );
        }
    }
}

#[test]
fn a_key_list_that_lacks_a_listed_host_builds_no_directory_to_sync() {
    let entry = |&(host, partition): &(Host, Partition)| HostEntry {
        host,
        instance: instance_of_host(host),
        placement: Placement {
            zone: Zone(1),
            partition,
            color: Color(0),
        },
        state: DirectoryState::Active,
    };
    let listing = Listing {
        version: 2,
        zone: Zone(1),
        zone_hold: false,
        host_roles_max: 1,
        hosts: placement().iter().map(entry).collect(),
        shards: Vec::new(),
        disks: Vec::new(),
    };
    let pair = |h: u64| {
        let key = host_key(host(h));
        [
            (host(h), DerivedKey::Heartbeat(BeatKey::derive(&key))),
            (host(h), DerivedKey::Probe(ProbeKey::derive(&key))),
        ]
    };
    let keyed = |hosts: &[u64]| hosts.iter().copied().flat_map(pair).collect();
    let lacking: Vec<(Host, DerivedKey)> = keyed(&[OWN, 11, 12, 13, 21, 22]);
    let built = Directory::<HostProjection>::new(listing.clone(), lacking);
    assert_eq!(
        built.err(),
        Some(DirectoryRefusal::MissingKey(host(14))),
        "hosts 14 and 31 are listed without keys, and host 14 is the lower"
    );
    let mut one_kind: Vec<(Host, DerivedKey)> = keyed(&[OWN, 11, 12, 13, 14, 21, 22, 31]);
    one_kind.pop();
    let built = Directory::<HostProjection>::new(listing, one_kind);
    assert_eq!(built.err(), Some(DirectoryRefusal::MissingKey(host(31))));
}

#[test]
fn a_sync_at_the_version_in_force_takes_its_records_over_the_same_placement_and_keys() {
    let listed = Listed::of(1, &placement());
    let mut agent = agent();
    let one = [record(1, 11, Some(OWN))];
    assert!(
        turned(&mut agent, 0, Some(listed.synced(&one)), &[], &[])
            .refused
            .is_empty()
    );
    let beat = sealed(&header(11, 5, 7), &[], OWN);
    assert!(
        turned(&mut agent, 1, None, std::slice::from_ref(&beat), &[])
            .refused
            .is_empty()
    );
    assert_eq!(agent.watch().liveness(host(12)), None);
    let two = [record(1, 11, Some(OWN)), record(2, 12, Some(OWN))];
    let again = Listed::of(1, &placement());
    let out = turned(&mut agent, 2, Some(again.synced(&two)), &[beat], &[]);
    assert_eq!(
        out.refused,
        [WatchRefusal::Replay],
        "the sync is taken, and host 11 keeps the floor that refuses its replayed heartbeat"
    );
    assert_eq!(
        agent.watch().liveness(host(12)),
        Some(Liveness::Alive),
        "the detector tracks the owner the second record names"
    );
}

#[test]
fn a_sync_that_names_the_version_in_force_with_another_placement_or_other_keys_is_refused() {
    let first = Listed::of(1, &placement());
    let moved: Vec<(Host, Partition)> = (placement().into_iter())
        .map(|(h, p)| (h, if h == host(31) { Partition(6) } else { p }))
        .collect();
    let fewer = placed(&[OWN, 11, 12, 13, 14, 21, 22]);
    let others = [
        ("host 31 in another partition", Listed::of(1, &moved)),
        (
            "host 31 in another zone, with its keys",
            Listed::beside(1, &fewer, &[31]),
        ),
        ("host 31's keys", rekeyed(1, 31)),
        ("host 11's heartbeat key", rekeyed_in(1, &[11], &[])),
        ("host 11's probe key", rekeyed_in(1, &[], &[11])),
        ("no host 31", Listed::of(1, &fewer)),
        (
            "a host 99 of another zone",
            Listed::beside(1, &placement(), &[99]),
        ),
    ];
    for (name, other) in &others {
        for records in other_records() {
            assert_eq!(
                refused_whole(&first, other.synced(&records)),
                [WatchRefusal::Divergent],
                "{name}"
            );
        }
    }
}

#[test]
fn a_host_keeps_its_keys_while_a_version_lists_it_and_loses_them_with_its_listing() {
    let records = [record(1, 11, Some(OWN))];
    let mut agent = synced(&records, &[]);
    let request = |suspect: u64| {
        let request = ProbeRequest {
            suspect: host(suspect),
            partition: Partition(1),
            generation: crate::failover::detect::ObservationGeneration(1),
            cycle: 1,
            round: 1,
            issued: 0,
        };
        let asked = Message::Request(request);
        let (to, key) = (host(OWN), ProbeKey::derive(&host_key(host(31))));
        probe::encode(&asked, boot_of(host(31)), host(31), to, &key).to_vec()
    };
    let out = turned(&mut agent, 1, None, &[], &[request(11), request(12)]);
    assert_eq!(out.probes_refused, [ProbeError::Untracked]);
    assert_eq!(
        out.probes.len(),
        1,
        "host 31's request about host 11 is answered"
    );
    let fewer = placed(&[OWN, 11, 12, 13, 14, 21, 22]);
    let unplaced = Listed::beside(2, &fewer, &[31]);
    let out = turned(
        &mut agent,
        2,
        Some(unplaced.synced(&records)),
        &[],
        &[request(11)],
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(out.probes_refused, []);
    assert_eq!(
        out.probes.len(),
        1,
        "version 2 lists host 31 in another zone, outside the placement, and its request is answered"
    );
    let unlisted = Listed::of(3, &fewer);
    let out = turned(
        &mut agent,
        3,
        Some(unlisted.synced(&records)),
        &[],
        &[request(11)],
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(
        out.probes_refused,
        [ProbeError::Sender],
        "version 3 lists no host 31"
    );
    assert_eq!(out.probes, []);
}

#[test]
fn a_probe_key_that_changes_alone_leaves_the_peer_s_heartbeat_floor_and_row() {
    let records = [record(1, 11, Some(OWN))];
    let mut agent = synced(&records, &[]);
    let admitted = sealed(&header(11, 5, 7), &[], OWN);
    let out = turned(&mut agent, 1, None, std::slice::from_ref(&admitted), &[]);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    let probe_alone = rekeyed_in(2, &[], &[11]);
    let out = turned(&mut agent, 5, Some(probe_alone.synced(&records)), &[], &[]);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert!(
        agent.watch().hears(host(11), 5),
        "the heartbeat key stands, and so does the heartbeat admitted under it"
    );
    let older_boot = sealed(&header(11, 4, 9), &[], OWN);
    let out = turned(&mut agent, 6, None, &[admitted, older_boot], &[]);
    assert_eq!(
        out.refused,
        [WatchRefusal::Replay; 2],
        "both still verify under the unchanged heartbeat key, and the kept floor refuses them"
    );
    let (sent, _) = beat_to(&turned(&mut agent, 10, None, &[], &[]), 11);
    assert_eq!(
        (sent.ack, sent.ack_boot),
        (7, [5; 16]),
        "the acknowledgment of the heartbeat stands with its key"
    );
}

fn probing() -> (Agent, Outputs) {
    let mut agent = synced(&[record(1, 11, Some(OWN))], &[]);
    for now in [10, 20] {
        at(&mut agent, now, &[]);
    }
    let out = at(&mut agent, 30, &[]);
    (agent, out)
}

#[test]
fn a_reply_to_a_request_sent_before_its_prober_s_probe_key_changed_is_unrequested() {
    let records = [record(1, 11, Some(OWN))];
    let (mut agent, out) = probing();
    let request = sent_request(&out, PROBERS[0]);
    assert_eq!(sent_request(&out, PROBERS[1]), request);
    let changed = rekeyed_in(2, &[], &[PROBERS[0]]);
    let late = [
        answer_under(request, PROBERS[0], &rekeyed_key(PROBERS[0])),
        answer_under(request, PROBERS[1], &host_key(host(PROBERS[1]))),
    ];
    let out = turned(&mut agent, 31, Some(changed.synced(&records)), &[], &late);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(
        out.probes_refused,
        [ProbeError::Unrequested],
        "host 21 was asked under its earlier key; host 22's binding stands"
    );
    assert_eq!(
        owners(&at(&mut agent, 40, &[])),
        [0; 0],
        "one vote is no quorum"
    );
}

fn vetoed_by(prober: u64) -> Agent {
    let (mut agent, out) = probing();
    assert_eq!(agent.watch().census().suspected, 1);
    let request = sent_request(&out, prober);
    let reply = reply_under(request, prober, Reading::Alive, &host_key(host(prober)));
    let out = at(&mut agent, 31, &[reply]);
    assert!(out.refused.is_empty() && out.probes_refused.is_empty());
    assert_eq!(
        agent.watch().census().suspected,
        0,
        "the ALIVE reply vetoes"
    );
    agent
}

#[test]
fn a_veto_cast_under_a_prober_s_earlier_probe_key_ends_with_that_key() {
    let records = [record(1, 11, Some(OWN))];
    let mut kept = vetoed_by(PROBERS[0]);
    let other = rekeyed_in(2, &[], &[PROBERS[1]]);
    let out = turned(&mut kept, 32, Some(other.synced(&records)), &[], &[]);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(
        kept.watch().census().suspected,
        0,
        "the veto of host 21 stands while another prober's key changes"
    );
    assert!(
        at(&mut kept, 40, &[]).probes.is_empty(),
        "no new cycle opens"
    );
    let mut ended = vetoed_by(PROBERS[0]);
    let changed = rekeyed_in(2, &[], &[PROBERS[0]]);
    let out = turned(&mut ended, 32, Some(changed.synced(&records)), &[], &[]);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(
        ended.watch().census().suspected,
        1,
        "host 21's veto was authenticated under the key the sync replaced"
    );
    let asked = at(&mut ended, 40, &[]);
    assert!(
        !asked.probes.is_empty(),
        "the suspect's next window opens a new probe cycle"
    );
}

#[test]
fn a_veto_stands_while_one_of_its_probers_stands_and_its_end_leaves_a_newer_cycle_open() {
    let records = [record(1, 11, Some(OWN))];
    let own_key = |prober: u64| host_key(host(prober));
    let mut agent = vetoed_by(PROBERS[0]);
    let reopened = [40, 50, 60].map(|now| at(&mut agent, now, &[]));
    let request = sent_request(&reopened[2], PROBERS[1]);
    let alive = reply_under(request, PROBERS[1], Reading::Alive, &own_key(PROBERS[1]));
    let second = turned(&mut agent, 61, None, &[], &[alive]);
    assert!(second.refused.is_empty() && second.probes_refused.is_empty());
    for (version, probes, suspected) in [(2, &PROBERS[1..], 0), (3, &PROBERS[..], 1)] {
        let changed = rekeyed_in(version, &[], probes);
        let out = turned(
            &mut agent,
            60 + version,
            Some(changed.synced(&records)),
            &[],
            &[],
        );
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        assert_eq!(
            agent.watch().census().suspected,
            suspected,
            "hosts 21 and 22 each answered ALIVE, and version {version} changes the probe keys of {probes:?}"
        );
    }
    for (name, moved_to) in [
        ("into the suspect's partition", Some(Partition(1))),
        ("out of the placement", None),
    ] {
        let mut agent = vetoed_by(PROBERS[0]);
        let placement: Vec<(Host, Partition)> = (placement().into_iter())
            .filter_map(|(h, p)| match (h == host(PROBERS[0]), moved_to) {
                (false, _) => Some((h, p)),
                (true, to) => to.map(|to| (h, to)),
            })
            .collect();
        let elsewhere: &[u64] = match moved_to {
            None => &PROBERS[..1],
            Some(_) => &[],
        };
        let moved = Listed::beside(2, &placement, elsewhere);
        let out = turned(&mut agent, 32, Some(moved.synced(&records)), &[], &[]);
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        assert_eq!(
            agent.watch().census().suspected,
            1,
            "a sync that moves host 21 {name} ends its veto, as the detector refuses its ALIVE reply from there"
        );
    }
    let mut agent = vetoed_by(PROBERS[0]);
    let reopened = [40, 50, 60].map(|now| at(&mut agent, now, &[]));
    let changed = rekeyed_in(2, &[], &PROBERS[..1]);
    let out = turned(&mut agent, 61, Some(changed.synced(&records)), &[], &[]);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    let dead = [PROBERS[1], 31]
        .map(|prober| answer_under(sent_request(&reopened[2], prober), prober, &own_key(prober)));
    let out = turned(&mut agent, 62, None, &[], &dead);
    assert_eq!(
        (out.refused, out.probes_refused),
        (vec![], vec![]),
        "the cycle opened at 60 stands behind the end of host 21's veto of 31, and takes the replies to its request"
    );
    assert_eq!(owners(&turned(&mut agent, 70, None, &[], &[])), [11]);
}

#[test]
fn a_sync_ends_the_votes_and_bindings_of_the_probers_whose_probe_key_it_changes_and_no_others() {
    type Row = (
        &'static str,
        Reading,
        (&'static [u64], &'static [u64]),
        &'static [WatchRefusal],
        &'static [(u64, Reading, bool, bool)],
    );
    let rows: [Row; 6] = [
        (
            "host 31's probe key, whose one answer read UNKNOWN",
            Reading::Unknown,
            (&[], &[31]),
            &[],
            &[],
        ),
        (
            "host 21's heartbeat key",
            Reading::Unknown,
            (&[21], &[]),
            &[],
            &[(21, SILENT, false, true)],
        ),
        (
            "the suspect's probe key",
            Reading::Unknown,
            (&[], &[11]),
            &[],
            &[],
        ),
        (
            "host 21's probe key beside two other DEAD votes",
            SILENT,
            (&[], &[21]),
            &[],
            &[(21, Reading::Alive, true, false), (22, SILENT, false, true)],
        ),
        (
            "host 21's probe key in a sync with two records of one shard",
            Reading::Unknown,
            (&[], &[21]),
            &[WatchRefusal::Duplicate],
            &[(21, SILENT, false, true)],
        ),
        (
            "host 21's probe key in a sync that names an unplaced host",
            Reading::Unknown,
            (&[], &[21]),
            &[WatchRefusal::Placement],
            &[(21, SILENT, false, true)],
        ),
    ];
    for (name, third, (beats, probes), refused, late) in rows {
        let (mut agent, out) = probing();
        let votes = [(21, SILENT), (22, SILENT), (31, third)].map(|(prober, reading)| {
            let request = sent_request(&out, prober);
            reply_under(request, prober, reading, &host_key(host(prober)))
        });
        let out = turned(&mut agent, 40, None, &[], &votes);
        assert_eq!(owners(&out), [11], "{name}: two DEAD votes nominate at 40");
        let mut records = vec![record(1, 11, Some(OWN))];
        match refused {
            [WatchRefusal::Duplicate] => records.push(record(1, 12, Some(OWN))),
            [WatchRefusal::Placement] => records.push(record(2, 99, Some(OWN))),
            _ => {}
        }
        let changed = rekeyed_in(2, beats, probes);
        let synced = turned(&mut agent, 41, Some(changed.synced(&records)), &[], &[]);
        assert_eq!(synced.refused, refused, "{name}");
        for (n, &(prober, reading, rekeyed, taken)) in late.iter().enumerate() {
            let key = match rekeyed {
                true => rekeyed_key(prober),
                false => host_key(host(prober)),
            };
            let watch = agent.watch();
            let (before, suspected) = (watch.snapshot(), watch.census().suspected);
            let reply = reply_under(sent_request(&out, prober), prober, reading, &key);
            let answered = turned(&mut agent, 42 + n as u64, None, &[], &[reply]);
            let unrequested: &[ProbeError] = match taken {
                true => &[],
                false => &[ProbeError::Unrequested],
            };
            assert_eq!(
                (answered.refused, answered.probes_refused),
                (vec![], unrequested.to_vec()),
                "{name}: host {prober}'s reply to the request of 40"
            );
            let watch = agent.watch();
            assert_eq!(
                (watch.snapshot() != before, watch.census().suspected),
                (taken, suspected),
                "{name}: host {prober}'s reply reaches the detector only where it binds, and vetoes nothing"
            );
        }
        assert_eq!(
            owners(&turned(&mut agent, 50, None, &[], &[])),
            [11],
            "{name}: the nomination is sent again at 50 on the votes that stand, with no new reply"
        );
    }
}

#[test]
fn a_sync_the_detector_refuses_behind_the_agent_s_judgment_takes_no_key_and_no_version() {
    let first = Listed::of(1, &placement());
    let twice = [record(1, 11, Some(OWN)), record(1, 12, Some(OWN))];
    assert_eq!(
        refused_whole(&first, rekeyed(2, 11).synced(&twice)),
        [WatchRefusal::Duplicate],
        "version 2 holds every placed host's keys, and the detector refuses its two records of shard 1"
    );
    let unplaced = [record(1, 11, Some(OWN)), record(2, 99, Some(OWN))];
    assert_eq!(
        refused_whole(&first, rekeyed(2, 11).synced(&unplaced)),
        [WatchRefusal::Placement]
    );
}

#[test]
fn the_version_in_force_is_the_last_accepted_one() {
    let records = [record(1, 11, Some(OWN))];
    let mut agent = agent();
    let (first, second) = (Listed::of(1, &placement()), rekeyed(2, 31));
    for (now, listed) in [(0, &first), (1, &second)] {
        let out = turned(&mut agent, now, Some(listed.synced(&records)), &[], &[]);
        assert!(out.refused.is_empty(), "{:?}", out.refused);
    }
    let out = turned(&mut agent, 2, Some(first.synced(&records)), &[], &[]);
    assert_eq!(out.refused, [WatchRefusal::Version]);
    let other = Listed::of(2, &placement());
    let out = turned(&mut agent, 3, Some(other.synced(&records)), &[], &[]);
    assert_eq!(
        out.refused,
        [WatchRefusal::Divergent],
        "version 2 is in force with host 31's changed keys"
    );
    let out = turned(&mut agent, 4, Some(second.synced(&records)), &[], &[]);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
}

#[test]
fn two_peers_whose_keys_change_in_one_sync_each_start_anew() {
    let records = [record(1, 11, Some(OWN)), record(2, 12, Some(OWN))];
    let (mut agent, nominated_at) = two_nominated();
    let changed = rekeyed_in(2, &[11, 12], &[11, 12]);
    let now = nominated_at + 10;
    let out = turned(&mut agent, now, Some(changed.synced(&records)), &[], &[]);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(owners(&out), [0; 0]);
    for peer in [11, 12] {
        let (sent, _) = beat_to(&out, peer);
        assert_eq!(
            (sent.ack, sent.ack_boot),
            (0, [0; 16]),
            "the sync turn's heartbeat to host {peer} acknowledges no heartbeat of its earlier key"
        );
    }
    let earlier = [11, 12].map(|peer| sealed(&header(peer, 5, 8), &[], OWN));
    let out = turned(&mut agent, now + 1, None, &earlier, &[]);
    assert_eq!(out.refused, [WatchRefusal::Beat(BeatError::Tag); 2]);
    let older_boots = [11, 12].map(|peer| sealed_under(&header(peer, 4, 1), &rekeyed_key(peer)));
    let out = turned(&mut agent, now + 2, None, &older_boots, &[]);
    assert!(
        out.refused.is_empty(),
        "each peer's floor ended with its heartbeat key: {:?}",
        out.refused
    );
    for peer in [11, 12] {
        assert_eq!(
            agent.watch().liveness(host(peer)),
            Some(Liveness::Alive),
            "{peer}"
        );
    }
    let out = turned(&mut agent, now + 10, None, &[], &[]);
    for peer in [11, 12] {
        let (sent, _) = beat_to(&out, peer);
        assert_eq!((sent.ack, sent.ack_boot), (1, [4; 16]), "{peer}");
    }
}

fn key_change(observers_at: u64, owner_at: u64) -> (Option<u64>, bool) {
    let (before, after) = (Listed::of(1, &placement()), rekeyed(2, OWNER));
    let records = zone(Some(OWN));
    let mut mesh = Mesh::default();
    mesh.start(&[OWN, OWNER, PROBERS[0], PROBERS[1], 31]);
    mesh.run(0..=95, &before, &records);
    assert_eq!(mesh.nominated, []);
    let mut first = None;
    for now in (100..=400).step_by(STEP as usize) {
        if now == owner_at {
            let rebuilt = agent_under(OWNER, &rekeyed_key(OWNER), 0xB7);
            mesh.agents.insert(OWNER, rebuilt);
        }
        mesh.step_each(now, |own| {
            let switched = match own == OWNER {
                true => now >= owner_at,
                false => now >= observers_at,
            };
            (if switched { &after } else { &before }, &records[..])
        });
        if first.is_none() && !mesh.nominated.is_empty() {
            first = Some(now);
        }
    }
    (first, mesh.agents[&OWN].watch().hears(host(OWNER), 400))
}

#[test]
fn a_running_host_whose_key_changes_reads_silent_until_both_sides_hold_the_new_key() {
    assert_eq!(
        key_change(100, 120),
        (None, true),
        "the observers take the new key at 100 and admit the owner's first heartbeat under it at 125, inside \
         the third window"
    );
    assert_eq!(
        key_change(100, 130),
        (None, true),
        "the owner's first heartbeat under the new key arrives at 135, behind three empty windows, and the \
         standby, which hears the silent owner again, nominates nothing"
    );
    assert_eq!(
        key_change(140, 100),
        (None, true),
        "the owner seals under the new key from 100, and the observers take it at 140, ahead of that turn's tick"
    );
    assert_eq!(
        key_change(145, 100),
        (Some(140), true),
        "three windows read the owner silent under its earlier key, and its standby nominates it at the fourth"
    );
}

#[test]
fn a_prober_that_takes_the_join_s_version_later_answers_the_standby_from_then_on() {
    let before = Listed::of(1, &placed(&[11, 12, 13, 14, 21, 22, 31]));
    let after = Listed::of(2, &placement());
    let (earlier, records) = (zone(None), zone(Some(OWN)));
    let lagging = PROBERS[1];
    let mut mesh = Mesh::default();
    mesh.start(&[OWNER, PROBERS[0], lagging, 31]);
    mesh.run(0..=20, &before, &earlier);
    mesh.start(&[OWN]);
    let late = |own: u64| match own == lagging {
        true => (&before, &earlier[..]),
        false => (&after, &records[..]),
    };
    for now in (25..=100).step_by(STEP as usize) {
        mesh.step_each(now, late);
    }
    mesh.agents.remove(&OWNER);
    for now in (105..=200).step_by(STEP as usize) {
        mesh.step_each(now, late);
    }
    let voted = format!("{:?}", Some(host(lagging)));
    assert!(
        !mesh.agents[&OWN].watch().snapshot().contains(&voted),
        "the standby holds no vote of host 22 at 200"
    );
    let record = records[0];
    assert!(
        mesh.nominated
            .contains(&(record.active, Target::of(&record))),
        "hosts 21 and 31, in two partitions, hold the standby's keys and answer it"
    );
    let by_sender = |mesh: &Mesh| {
        let refused = mesh
            .refused
            .iter()
            .filter(|refusal| refusal.contains("Sender"));
        refused.cloned().collect::<Vec<String>>()
    };
    assert_eq!(
        by_sender(&mesh),
        ["Beat(Sender)", "probe Sender"],
        "host 22, on version 1, refuses the standby's heartbeats and requests by their sender"
    );
    assert_eq!(mesh.agents[&lagging].watch().liveness(host(OWN)), None);
    mesh.refused.clear();
    mesh.run(205..=260, &after, &records);
    assert_eq!(by_sender(&mesh), Vec::<String>::new());
    assert!(
        mesh.agents[&lagging].watch().hears(host(OWN), 260),
        "host 22 takes version 2 at 205 and hears the standby"
    );
    assert!(
        mesh.agents[&OWN].watch().snapshot().contains(&voted),
        "the standby holds host 22's vote on a request sent behind 205"
    );
}

#[test]
fn a_directory_that_lists_other_keys_for_this_host_than_its_own_is_refused() {
    let records = [record(1, 11, Some(OWN))];
    let first = Listed::of(1, &placement());
    let others = [
        (
            "the heartbeat key, at the version in force",
            rekeyed_in(1, &[OWN], &[]),
        ),
        (
            "the probe key, at the version in force",
            rekeyed_in(1, &[], &[OWN]),
        ),
        (
            "the heartbeat key, at a higher version",
            rekeyed_in(2, &[OWN], &[]),
        ),
        (
            "the probe key, at a higher version",
            rekeyed_in(2, &[], &[OWN]),
        ),
    ];
    for (name, other) in &others {
        for other_records in other_records() {
            assert_eq!(
                refused_whole(&first, other.synced(&other_records)),
                [WatchRefusal::Miskeyed],
                "{name}"
            );
        }
        let mut fresh = agent();
        let out = turned(&mut fresh, 0, Some(other.synced(&records)), &[], &[]);
        assert_eq!(
            out.refused,
            [WatchRefusal::Miskeyed],
            "a first sync: {name}"
        );
        assert_eq!(out.heartbeats, [], "the agent holds no placement");
        let out = turned(&mut fresh, 1, Some(first.synced(&records)), &[], &[]);
        assert!(
            out.refused.is_empty(),
            "the refused first sync left no version in force, so version 1 is taken: {name}: {:?}",
            out.refused
        );
    }
    let others = placed(&[11, 12, 13, 14, 21, 22, 31]);
    let (unlisted, elsewhere) = (
        Listed::beside(1, &others, &[]),
        Listed::beside(1, &others, &[OWN]),
    );
    for (name, held, other) in [
        ("lists", &unlisted, &elsewhere),
        ("no longer lists", &elsewhere, &unlisted),
    ] {
        assert_eq!(
            refused_whole(held, other.synced(&records)),
            [WatchRefusal::Divergent],
            "a directory of the version in force that {name} this host in another zone, with its own keys"
        );
    }
    let mut fresh = agent();
    let out = turned(&mut fresh, 0, Some(unlisted.synced(&records)), &[], &[]);
    assert!(
        out.refused.is_empty(),
        "a directory that lists no entry of this host states no key for it, and its sync is taken: {:?}",
        out.refused
    );
}
