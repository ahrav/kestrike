//! Each case exchanges heartbeats between two production host agents. Probers 21 and 22 answer every open probe
//! request with the reading the case names.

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

/// Host 1 owns shard 2 and stands by for shard 1. Host 11 owns shard 1 and stands by for shard 2. `crossed` returns
/// each agent's outgoing nomination count over [`WINDOWS`] windows, in host order (1, 11).
fn crossed(first_holds: bool, second_holds: bool) -> (usize, usize) {
    let records = [record(1, PEER, Some(OWN)), record(2, OWN, Some(PEER))];
    let placement = placement();
    let mut agents = [
        agent_of(OWN, boot_of(host(OWN)), 500),
        agent_of(PEER, boot_of(host(PEER)), 500),
    ];
    let roles = [(OWN, 2, 1, first_holds), (PEER, 1, 2, second_holds)];
    let mut inbound: [Vec<Vec<u8>>; 2] = [Vec::new(), Vec::new()];
    let mut sent = [0, 0];
    for now in (0..=WINDOWS * 10).step_by(10) {
        for (at, &(own, owned, waits, holds)) in roles.iter().enumerate() {
            let phase = if holds { Phase::Held } else { Phase::Serving };
            let statuses = [status(owned, phase), status(waits, Phase::Standby)];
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
            sent[at] += nominations(&out.messages);
        }
    }
    (sent[0], sent[1])
}

/// With `DECLARED` probe replies, each standby nominates the other host's shard when that host reports
/// `Phase::Held`.
#[test]
fn two_held_owners_that_stand_by_for_each_other_are_each_nominated() {
    let (first, second) = crossed(false, true);
    assert!(first > 0 && second == 0, "host 11 holds: {first} {second}");
    let (first, second) = crossed(true, false);
    assert!(first == 0 && second > 0, "host 1 holds: {first} {second}");
    let (first, second) = crossed(true, true);
    assert!(first > 0 && second > 0, "both hold: {first} {second}");
}

fn restarted(syncs_again: bool) -> (usize, usize) {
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
        let out = owner.turn(
            now,
            Inputs {
                statuses: &[status(1, Phase::Serving)],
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
    let (sent, beats) = restarted(true);
    assert!(sent == 0 && beats > 0, "a start that syncs: {sent} {beats}");
    let (sent, beats) = restarted(false);
    assert!(
        sent == 0 && beats > 0,
        "a start with no sync: {sent} {beats}"
    );
}
