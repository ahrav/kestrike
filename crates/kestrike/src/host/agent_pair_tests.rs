use super::{
    Agent, Inputs, OWN, REPORT_US, Synced, answer, boot_of, keys, placement, record, reporting,
    slices, status,
};
use crate::failover::detect::host::Reading;
use crate::failover::detect::tests::{DECLARED, SILENT, bounds, clock};
use crate::failover::records::{Host, VolumeId};
use crate::failover::report::Phase;
use crate::failover::sim::host;
use crate::host::HostGate;
use crate::host::link::Inbound;

const PEER: u64 = 11;
const WINDOWS: u64 = 120;

fn agent_of(own: u64, boot: [u8; 16], booted_at_us: u64) -> Agent {
    let all = [OWN, 11, 12, 13, 14, 21, 22, 31];
    let peers: Vec<Host> = (all.into_iter())
        .filter(|peer| *peer != own)
        .map(host)
        .collect();
    Agent::new(
        &HostGate::qualified(),
        (host(own), boot, booted_at_us),
        bounds(),
        keys(host(own), &peers),
        reporting(host(own), REPORT_US),
    )
    .unwrap()
}

fn nominations(messages: &[(VolumeId, Inbound)]) -> usize {
    (messages.iter())
        .filter(|(_, message)| matches!(message, Inbound::Nominate(_)))
        .count()
}

fn votes(agent: &Agent, own: u64, reading: Reading) -> Vec<Vec<u8>> {
    let requests: Vec<_> = agent.watch().probes().collect();
    (requests.into_iter())
        .flat_map(|request| [21, 22].map(|prober| answer(request, prober, host(own), reading)))
        .collect()
}

fn crossed(first_holds: bool, second_holds: bool) -> [Vec<VolumeId>; 2] {
    let records = [
        record(1, PEER, Some(OWN)),
        record(2, OWN, Some(PEER)),
        record(3, PEER, Some(OWN)),
        record(4, OWN, Some(PEER)),
    ];
    let placement = placement();
    let mut agents = [
        agent_of(OWN, boot_of(host(OWN)), 500),
        agent_of(PEER, boot_of(host(PEER)), 500),
    ];
    let roles = [
        (OWN, [2, 4], [1, 3], first_holds),
        (PEER, [1, 3], [2, 4], second_holds),
    ];
    let mut inbound: [Vec<Vec<u8>>; 2] = [Vec::new(), Vec::new()];
    let mut sent: [Vec<VolumeId>; 2] = [Vec::new(), Vec::new()];
    for now in (0..=WINDOWS * 10).step_by(10) {
        for (at, &(own, owned, waits, holds)) in roles.iter().enumerate() {
            let phase = if holds { Phase::Held } else { Phase::Serving };
            let statuses = [
                status(owned[0], phase),
                status(owned[1], Phase::Serving),
                status(waits[0], Phase::Standby),
                status(waits[1], Phase::Standby),
            ];
            let replies = votes(&agents[at], own, DECLARED);
            let beats = std::mem::take(&mut inbound[at]);
            let out = agents[at].turn(
                now,
                Inputs {
                    statuses: &statuses,
                    heartbeats: &slices(&beats),
                    probes: &slices(&replies),
                    sync: (now == 0).then_some(Synced {
                        records: &records,
                        placement: &placement,
                    }),
                    clock: clock(now),
                    ..Inputs::NONE
                },
            );
            let other = roles[1 - at].0;
            let to_other = (out.heartbeats.into_iter()).filter(|(to, _)| *to == host(other));
            inbound[1 - at].extend(to_other.map(|(_, bytes)| bytes));
            let nominated = (out.messages.iter())
                .filter(|(_, message)| matches!(message, Inbound::Nominate(_)));
            sent[at].extend(nominated.map(|(volume, _)| *volume));
        }
    }
    for volumes in &mut sent {
        volumes.sort_unstable();
        volumes.dedup();
    }
    sent
}

#[test]
fn two_held_owners_that_stand_by_for_each_other_are_each_nominated() {
    let held_by = |owner: u64| record(if owner == OWN { 2 } else { 1 }, owner, None).active;
    let none = Vec::new();
    assert_eq!(crossed(false, true), [vec![held_by(PEER)], none.clone()]);
    assert_eq!(crossed(true, false), [none, vec![held_by(OWN)]]);
    assert_eq!(
        crossed(true, true),
        [vec![held_by(PEER)], vec![held_by(OWN)]],
        "each host's served shard keeps its owner"
    );
}

fn restarted(syncs_again: bool, after: Option<Phase>) -> (usize, usize) {
    let records = [record(1, PEER, Some(OWN))];
    let placement = placement();
    let synced = Synced {
        records: &records,
        placement: &placement,
    };
    let mut standby = agent_of(OWN, boot_of(host(OWN)), 500);
    let mut owner = agent_of(PEER, boot_of(host(PEER)), 500);
    let mut inbound: [Vec<Vec<u8>>; 2] = [Vec::new(), Vec::new()];
    let (mut sent, mut beats_after) = (0, 0);
    for now in (0..=WINDOWS * 10).step_by(10) {
        let restarts = now == 300;
        if restarts {
            owner = agent_of(PEER, [0xEE; 16], 900);
        }
        let replies = votes(&standby, OWN, SILENT);
        let beats = std::mem::take(&mut inbound[0]);
        let out = standby.turn(
            now,
            Inputs {
                statuses: &[status(1, Phase::Standby)],
                heartbeats: &slices(&beats),
                probes: &slices(&replies),
                sync: (now == 0).then_some(synced),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        sent += nominations(&out.messages);
        let to_owner = (out.heartbeats.into_iter()).filter(|(to, _)| *to == host(PEER));
        inbound[1].extend(to_owner.map(|(_, bytes)| bytes));
        let beats = std::mem::take(&mut inbound[1]);
        let published = if now < 300 {
            Some(Phase::Serving)
        } else {
            after
        };
        let statuses: Vec<_> = (published.iter()).map(|phase| status(1, *phase)).collect();
        let out = owner.turn(
            now,
            Inputs {
                statuses: &statuses,
                heartbeats: &slices(&beats),
                sync: (now == 0 || (restarts && syncs_again)).then_some(synced),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        beats_after += if now >= 300 { out.heartbeats.len() } else { 0 };
        let to_standby = (out.heartbeats.into_iter()).filter(|(to, _)| *to == host(OWN));
        inbound[0].extend(to_standby.map(|(_, bytes)| bytes));
    }
    (sent, beats_after)
}

#[test]
fn an_owner_whose_agent_starts_again_without_a_sync_keeps_its_serving_shard() {
    let serving = Some(Phase::Serving);
    let (sent, beats) = restarted(true, serving);
    assert!(sent == 0 && beats > 0, "a start that syncs: {sent} {beats}");
    let (sent, beats) = restarted(false, serving);
    assert!(
        sent == 0 && beats > 0,
        "a start with no sync: {sent} {beats}"
    );
    let (sent, beats) = restarted(false, Some(Phase::Held));
    assert!(
        sent > 0 && beats > 0,
        "a start with no sync whose process holds: {sent} {beats}"
    );
    let (sent, beats) = restarted(false, None);
    assert!(
        sent > 0 && beats > 0,
        "a start with no sync and no status: {sent} {beats}"
    );
}

fn beside(first_holds: bool, second: Phase, cut: std::ops::Range<u64>) -> (usize, usize) {
    publishing(first_holds, (second, u64::MAX), cut)
}

fn publishing(
    first_holds: bool,
    (second, until): (Phase, u64),
    cut: std::ops::Range<u64>,
) -> (usize, usize) {
    let records = [record(1, PEER, Some(OWN)), record(2, PEER, Some(OWN))];
    let placement = placement();
    let synced = Synced {
        records: &records,
        placement: &placement,
    };
    let mut standby = agent_of(OWN, boot_of(host(OWN)), 500);
    let mut owner = agent_of(PEER, boot_of(host(PEER)), 500);
    owner.set_stale(30);
    let mut inbound: [Vec<Vec<u8>>; 2] = [Vec::new(), Vec::new()];
    let mut sent = [0, 0];
    for now in (0..=WINDOWS * 10).step_by(10) {
        let reading = if first_holds {
            DECLARED
        } else {
            Reading::Alive
        };
        let replies = votes(&standby, OWN, reading);
        let beats = std::mem::take(&mut inbound[0]);
        let out = standby.turn(
            now,
            Inputs {
                statuses: &[status(1, Phase::Standby), status(2, Phase::Standby)],
                heartbeats: &slices(&beats),
                probes: &slices(&replies),
                sync: (now == 0).then_some(synced),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        for (volume, message) in &out.messages {
            if matches!(message, Inbound::Nominate(_)) {
                sent[usize::from(*volume == records[1].active)] += 1;
            }
        }
        let to_owner = (out.heartbeats.into_iter()).filter(|(to, _)| *to == host(PEER));
        inbound[1].extend(to_owner.map(|(_, bytes)| bytes));
        let first = if first_holds {
            Phase::Held
        } else {
            Phase::Serving
        };
        let statuses = [status(1, first), status(2, second)];
        let beats = std::mem::take(&mut inbound[1]);
        let out = owner.turn(
            now,
            Inputs {
                statuses: &statuses[..if now < until { 2 } else { 1 }],
                heartbeats: &slices(&beats),
                sync: (now == 0).then_some(synced),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        let heard = !cut.contains(&now);
        let to_standby = (out.heartbeats.into_iter()).filter(|(to, _)| heard && *to == host(OWN));
        inbound[0].extend(to_standby.map(|(_, bytes)| bytes));
    }
    (sent[0], sent[1])
}

fn cut_off(first_holds: bool, cut: std::ops::Range<u64>) -> (usize, usize) {
    beside(first_holds, Phase::Serving, cut)
}

#[test]
fn a_standby_cut_off_from_a_declared_host_nominates_no_shard_the_host_lists() {
    let (failed, listed) = cut_off(true, 0..0);
    assert!(failed > 0 && listed == 0, "no cut: {failed} {listed}");
    let (failed, listed) = cut_off(false, 400..600);
    assert!(
        failed == 0 && listed == 0,
        "a healthy owner behind the cut: {failed} {listed}"
    );
    let (failed, listed) = cut_off(true, 400..600);
    assert!(
        failed > 0 && listed == 0,
        "a declared owner behind the cut: {failed} {listed}"
    );
    let (failed, listed) = cut_off(true, 400..430);
    assert!(
        failed > 0 && listed == 0,
        "a cut of three windows: {failed} {listed}"
    );
}

const MATE: u64 = 21;

struct Chain {
    holds_from: u64,
    cut: std::ops::Range<u64>,
    mate_holds: bool,
}

fn chained(chain: &Chain) -> (usize, usize) {
    let records = [
        record(1, PEER, Some(OWN)),
        record(2, PEER, Some(OWN)),
        record(3, MATE, Some(PEER)),
    ];
    let placement = placement();
    let hosts = [OWN, PEER, MATE];
    let mut agents = hosts.map(|own| agent_of(own, boot_of(host(own)), 500));
    let mut beats: [Vec<Vec<u8>>; 3] = Default::default();
    let mut probes: [Vec<Vec<u8>>; 3] = Default::default();
    let mut sent = [0, 0];
    for now in (0..=WINDOWS * 10).step_by(10) {
        let holds = now >= chain.holds_from;
        let owned = if holds { Phase::Held } else { Phase::Serving };
        let mate = if chain.mate_holds {
            Phase::Held
        } else {
            Phase::Serving
        };
        let statuses = [
            vec![status(1, Phase::Standby), status(2, Phase::Standby)],
            vec![
                status(1, owned),
                status(2, Phase::Serving),
                status(3, Phase::Standby),
            ],
            vec![status(3, mate)],
        ];
        let third = if now < chain.holds_from {
            Reading::Alive
        } else if now < chain.holds_from + 40 {
            Reading::Unknown
        } else {
            DECLARED
        };
        let requests: Vec<_> = agents[0].watch().probes().collect();
        let stood_in = (requests.into_iter())
            .filter(|request| request.suspect == host(PEER))
            .map(|request| answer(request, 22, host(OWN), third));
        probes[0].extend(stood_in);
        for at in 0..hosts.len() {
            let (heard, asked) = (
                std::mem::take(&mut beats[at]),
                std::mem::take(&mut probes[at]),
            );
            let out = agents[at].turn(
                now,
                Inputs {
                    statuses: &statuses[at],
                    heartbeats: &slices(&heard),
                    probes: &slices(&asked),
                    sync: (now == 0).then_some(Synced {
                        records: &records,
                        placement: &placement,
                    }),
                    clock: clock(now),
                    ..Inputs::NONE
                },
            );
            for (volume, message) in &out.messages {
                if at == 0 && matches!(message, Inbound::Nominate(_)) {
                    sent[usize::from(*volume == records[1].active)] += 1;
                }
            }
            for (to, bytes) in out.heartbeats {
                let cut = (at, to) == (1, host(OWN)) && chain.cut.contains(&now);
                if let Some(peer) = hosts.iter().position(|peer| host(*peer) == to)
                    && !cut
                {
                    beats[peer].push(bytes);
                }
            }
            for (to, bytes) in out.probes {
                let between = [(0, host(MATE)), (2, host(OWN))].contains(&(at, to));
                if let Some(peer) =
                    (hosts.iter().position(|peer| host(*peer) == to)).filter(|_| between)
                {
                    probes[peer].push(bytes.to_vec());
                }
            }
        }
    }
    (sent[0], sent[1])
}

#[test]
fn a_prober_that_holds_a_shard_of_its_own_gives_the_standby_its_second_partition() {
    for mate_holds in [false, true] {
        let (failed, listed) = chained(&Chain {
            holds_from: 0,
            cut: 0..0,
            mate_holds,
        });
        assert!(
            failed > 0 && listed == 0,
            "the prober holds {mate_holds}: {failed} {listed}"
        );
    }
}

#[test]
fn a_standby_back_from_a_cut_that_began_ahead_of_the_owner_s_hold_nominates_no_listed_shard() {
    for mate_holds in [false, true] {
        let (failed, listed) = chained(&Chain {
            holds_from: 300,
            cut: 250..600,
            mate_holds,
        });
        assert!(
            failed > 0 && listed == 0,
            "the prober holds {mate_holds}: {failed} {listed}"
        );
    }
}

fn beside_a_lost_owner(own_holds: bool) -> usize {
    let records = [record(1, PEER, Some(OWN)), record(2, OWN, Some(PEER))];
    let placement = placement();
    let synced = Synced {
        records: &records,
        placement: &placement,
    };
    let mut standby = agent_of(OWN, boot_of(host(OWN)), 500);
    let mut owner = agent_of(PEER, boot_of(host(PEER)), 500);
    let mut heard: Vec<Vec<u8>> = Vec::new();
    let mut sent = 0;
    for now in (0..=WINDOWS * 10).step_by(10) {
        let owned = if own_holds {
            Phase::Held
        } else {
            Phase::Serving
        };
        let replies = votes(&standby, OWN, SILENT);
        let beats = std::mem::take(&mut heard);
        let out = standby.turn(
            now,
            Inputs {
                statuses: &[status(2, owned), status(1, Phase::Standby)],
                heartbeats: &slices(&beats),
                probes: &slices(&replies),
                sync: (now == 0).then_some(synced),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        sent += nominations(&out.messages);
        if now < 300 {
            let out = owner.turn(
                now,
                Inputs {
                    statuses: &[status(1, Phase::Serving), status(2, Phase::Standby)],
                    sync: (now == 0).then_some(synced),
                    clock: clock(now),
                    ..Inputs::NONE
                },
            );
            let to_standby = (out.heartbeats.into_iter()).filter(|(to, _)| *to == host(OWN));
            heard.extend(to_standby.map(|(_, bytes)| bytes));
        }
    }
    sent
}

#[test]
fn a_standby_that_holds_a_shard_of_its_own_nominates_the_shard_of_a_lost_owner() {
    for own_holds in [false, true] {
        let sent = beside_a_lost_owner(own_holds);
        assert!(sent > 0, "the standby holds {own_holds}: {sent}");
    }
}

#[test]
fn a_shard_that_still_loads_beside_a_held_one_is_nominated_with_it() {
    let (failed, served) = beside(true, Phase::Serving, 0..0);
    assert!(
        failed > 0 && served == 0,
        "a served tenure: {failed} {served}"
    );
    for unserved in [Phase::Recovering, Phase::Starting] {
        let (failed, loading) = beside(true, unserved, 0..0);
        assert!(
            failed > 0 && loading > 0,
            "{unserved:?} names no tenure for the heartbeat to list: {failed} {loading}"
        );
    }
}

#[test]
fn a_served_shard_whose_status_goes_stale_leaves_the_heartbeat_and_is_nominated() {
    let (failed, listed) = publishing(true, (Phase::Serving, u64::MAX), 0..0);
    assert!(
        failed > 0 && listed == 0,
        "a status in every window: {failed} {listed}"
    );
    let (failed, stale) = publishing(true, (Phase::Serving, 300), 0..0);
    assert!(
        failed > 0 && stale > 0,
        "no status behind window 30, stale three windows on: {failed} {stale}"
    );
}
