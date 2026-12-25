//! An accepted sync binds peer keys to the placement for that directory version.

use std::collections::{BTreeMap, BTreeSet};

use super::tests::{
    OWN, REPORT_US, agent, beat_to, boot_of, dead_votes, fired, host_key, keys, nominations,
    placement, planted, projection, projection_of, record, reporting, slices, status, synced,
    votes_on,
};
use super::{Agent, Inputs, Outputs, Synced};
use crate::failover::arbiter::Partition;
use crate::failover::detect::Liveness;
use crate::failover::detect::beat::{self, BeatError, BeatKey, Header};
use crate::failover::detect::host::{ProbeRequest, WatchRefusal};
use crate::failover::detect::probe::{self, Message, ProbeError, ProbeKey};
use crate::failover::detect::tests::{SILENT, bounds, clock, header, sealed};
use crate::failover::records::{Host, ShardRecord};
use crate::failover::report::Phase;
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::zone_loop::directory::HostProjection;
use crate::host::HostGate;
use crate::host::link::Status;

const OWNER: u64 = 11;
const PROBERS: [u64; 2] = [21, 22];
const STEP: u64 = 5;

struct Listed {
    version: u64,
    placement: Vec<(Host, Partition)>,
    keys: HostProjection,
}

impl Listed {
    fn of(version: u64, placement: &[(Host, Partition)]) -> Self {
        Self {
            version,
            placement: placement.to_vec(),
            keys: projection(placement),
        }
    }

    fn synced<'a>(&'a self, records: &'a [ShardRecord]) -> Synced<'a> {
        Synced {
            records,
            version: self.version,
            placement: &self.placement,
            keys: &self.keys,
        }
    }
}

fn placed(hosts: &[u64]) -> Vec<(Host, Partition)> {
    let listed = |(h, _): &(Host, Partition)| hosts.contains(&h.get());
    placement().into_iter().filter(listed).collect()
}

fn agent_of(own: u64) -> Agent {
    Agent::new(
        &HostGate::qualified(),
        (host(own), boot_of(host(own)), 500),
        bounds(),
        keys(host(own)),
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
    nominated: Vec<Target>,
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
        let mut sent = Vec::new();
        for (own, agent) in &mut self.agents {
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
                let targets = nominations(&out).into_iter().map(|(_, target, _)| target);
                self.nominated.extend(targets);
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
    let target = Target::of(&zone(Some(OWN))[0]);
    assert!(
        !mesh.nominated.is_empty() && mesh.nominated.iter().all(|named| *named == target),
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

const REKEYED: [u8; 32] = [0x5A; 32];

fn rekeyed(version: u64, changed: u64) -> Listed {
    let placement = placement();
    let key = |h: Host| match h.get() == changed {
        true => REKEYED,
        false => host_key(h),
    };
    Listed {
        version,
        keys: projection_of(&placement, key),
        placement,
    }
}

fn sealed_under(header: &Header, host_key: &[u8; 32]) -> Vec<u8> {
    let mut out = vec![0; beat::MAX_LEN];
    let key = BeatKey::derive(host_key);
    let len = beat::encode(header, &[], host(OWN), &key, &mut out).unwrap();
    out.truncate(len);
    out
}

fn answer_under(request: ProbeRequest, prober: u64, host_key: &[u8; 32]) -> Vec<u8> {
    let reply = Message::Reply {
        request,
        reading: SILENT,
    };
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
    let votes = votes_on(&agent, |request| request.suspect == host(12));
    let out = turned(&mut agent, now, Some(changed.synced(&records)), &[], &votes);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(
        owners(&out),
        [12],
        "silence heard under host 11's earlier key nominates nothing; host 12 keeps its votes"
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
    let changed = rekeyed(2, 11);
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
    let older_boot = sealed_under(&header(11, 4, 1), &REKEYED);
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
    loop {
        now += 10;
        assert!(
            now <= 90,
            "the silent owner is nominated inside nine windows"
        );
        let votes = dead_votes(&agent);
        if owners(&turned(&mut agent, now, None, &[], &votes)) == [11] {
            break;
        }
    }
    let changed = rekeyed(2, PROBERS[0]);
    now += 10;
    let out = turned(&mut agent, now, Some(changed.synced(&records)), &[], &[]);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(
        owners(&out),
        [0; 0],
        "the vote host 21 cast under its earlier key no longer counts toward the quorum"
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
                    answer_under(*request, PROBERS[0], &REKEYED),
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
        let records = [record(1, 11, Some(OWN)), record(2, 21, Some(OWN))];
        assert_eq!(
            refused_whole(&first, stale.synced(&records)),
            [WatchRefusal::Version]
        );
        assert_eq!(
            refused_whole(&first, stale.synced(&[])),
            [WatchRefusal::Version]
        );
    }
}

#[test]
fn a_sync_whose_keys_lack_a_placed_host_is_refused() {
    let first = Listed::of(1, &placement());
    let records = [record(1, 11, Some(OWN))];
    let lacking = Listed {
        version: 2,
        placement: placement(),
        keys: projection(&placed(&[OWN, 11, 12, 13, 21, 22])),
    };
    assert_eq!(
        refused_whole(&first, lacking.synced(&records)),
        [WatchRefusal::Unkeyed(host(14))],
        "hosts 14 and 31 are placed without keys, and host 14 stands first in the placement"
    );
    let mut fresh = agent();
    let out = turned(&mut fresh, 0, Some(lacking.synced(&records)), &[], &[]);
    assert_eq!(out.refused, [WatchRefusal::Unkeyed(host(14))]);
    assert_eq!(out.heartbeats, [], "the agent holds no placement");
    let out = turned(&mut fresh, 10, Some(first.synced(&records)), &[], &[]);
    assert!(
        out.refused.is_empty(),
        "the refused version is not in force, so a lower one is taken: {:?}",
        out.refused
    );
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
    let records = [record(1, 11, Some(OWN))];
    let moved: Vec<(Host, Partition)> = (placement().into_iter())
        .map(|(h, p)| (h, if h == host(31) { Partition(6) } else { p }))
        .collect();
    let mut reordered = placement();
    reordered.swap(4, 5);
    let mut wider = placement();
    wider.push((host(99), Partition(7)));
    let placements = [moved, reordered, placed(&[OWN, 11, 12, 13, 14, 21, 22])];
    for other in placements {
        let listed = Listed {
            version: 1,
            placement: other,
            keys: projection(&placement()),
        };
        assert_eq!(
            refused_whole(&first, listed.synced(&records)),
            [WatchRefusal::Divergent],
            "another placement: {:?}",
            listed.placement
        );
    }
    let keys = [
        rekeyed(1, 31).keys,
        rekeyed(1, 11).keys,
        projection(&placed(&[OWN, 11, 12, 13, 14, 21, 22])),
        projection(&wider),
    ];
    for (at, other) in keys.into_iter().enumerate() {
        let listed = Listed {
            version: 1,
            placement: placement(),
            keys: other,
        };
        assert_eq!(
            refused_whole(&first, listed.synced(&records)),
            [WatchRefusal::Divergent],
            "other keys, case {at}"
        );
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
    let unplaced = Listed {
        version: 2,
        placement: placed(&[OWN, 11, 12, 13, 14, 21, 22]),
        keys: projection(&placement()),
    };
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
        "version 2 lists host 31 outside the placement, and its request is answered"
    );
    let unlisted = Listed::of(3, &unplaced.placement);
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
