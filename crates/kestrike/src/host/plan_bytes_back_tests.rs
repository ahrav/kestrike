use std::sync::atomic::Ordering;

use super::{
    DeviceKind, OWNERS, Round, SLOTS, SOURCES, TURNS, Volume, WINDOW, configured, created,
    first_generation, fresh_tests, media, nvme_facts, planned_on, put, shared_table, single,
    single_reach_serving, turning_key, volume_record,
};
use crate::failover::records::{Reach, VolumeRecord};
use crate::host::Exit;
use crate::host::config::Config;
use crate::net::owner_tests::OWNER;
use crate::net::{GET_WINDOW, Outcome as Fetched, RequestId, UploadOutcome};
use crate::storage::Operation;

const SIZES: [usize; 4] = [8_076, 8_192, 15_743, 241_059];
const CLIENTS: u8 = 8;
const LIMIT: u64 = 3_650_000;

/// The hits asked in ten rounds of 100 microseconds.
const TEN_ROUNDS: u64 = 84;

/// Each client asks in two rounds of sixteen. A hit takes two rounds or more, so it ends behind its client's last ask,
/// and no later GET takes its wire slot ahead of its receipt.
const TURN: u64 = 2;

const SPAN: u64 = 240;

/// A client sends a hit's last receipt this long behind the last fragment.
const RECEIPT_US: u64 = 500;

struct Carried {
    /// The rounds that each hit took, in the order of the asks.
    rounds: Vec<u64>,
    /// The most bytes of read commands that the drive held at the end of a round.
    read: u64,
}

struct Hit {
    peer: usize,
    id: RequestId,
    size: usize,
    asked: u64,
    bytes: Vec<u8>,
    rounds: Option<u64>,
}

/// `asks` names the client and the size of each hit that a round asks.
fn carried(at_once: bool, asks: impl Fn(u64) -> Vec<(usize, usize)>) -> Carried {
    let config = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let config = super::clients::crowded(config, CLIENTS);
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    OWNERS.set(Some(2));
    SLOTS.set(Some(40));
    WINDOW.set(Some(GET_WINDOW));
    SOURCES.set(Some(128));
    TURNS.set(8);
    let bytes = |size| (0..size).map(move |at| (at % 251 + size % 7) as u8);
    let objects = SIZES.map(|size| bytes(size).collect::<Vec<u8>>());
    let (mut upload, mut stored) = (None, 0);
    let (mut rounds, mut start) = (0_u64, u64::MAX);
    let (mut hits, mut read) = (Vec::<Hit>::new(), 0);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        assert_eq!(round.seats, (168, LIMIT, 288), "premise: half of a drive");
        if let Some(object) = objects.get(stored) {
            let key = (turning_key(stored as u32), 0);
            let client = &mut round.clients[0];
            if let Some(outcome) = put(client, &mut upload, key, object, round.now).0 {
                assert_eq!(outcome, UploadOutcome::Published);
                (stored, start) = (stored + 1, rounds + 100);
            }
            return;
        }
        let Some(since) = rounds.checked_sub(start) else {
            return;
        };
        round.pace.set(2);
        let held = round.control.held();
        let held = held.iter().filter(|held| held.operation == Operation::Read);
        read = read.max(held.map(|held| u64::from(held.len)).sum());
        for client in round.clients.iter_mut() {
            for _ in 0..8 {
                client.poll(round.now);
            }
        }
        for hit in hits.iter_mut().filter(|hit| hit.rounds.is_none()) {
            let client = &mut round.clients[hit.peer];
            while let Some(fragment) = client.take(hit.id) {
                hit.bytes.extend_from_slice(fragment.bytes());
            }
            if let Some(outcome) = client.outcome(hit.id) {
                let whole = hit.bytes == objects[hit.size];
                assert_eq!((outcome, whole), (Fetched::Complete, true));
                assert!(client.retire(hit.id), "an ended GET retires");
                (hit.rounds, hit.bytes) = (Some(since - hit.asked), Vec::new());
            }
        }
        if at_once {
            for client in round.clients.iter_mut() {
                client.poll(round.now + RECEIPT_US);
            }
        }
        for (peer, size) in asks(since) {
            let key = turning_key(size as u32);
            let id = round.clients[peer].get(key, 0, 1 << 20, round.now, 2_000_000);
            hits.push(Hit {
                peer,
                id: id.expect("the session holds the GET"),
                size,
                asked: since,
                bytes: Vec::new(),
                rounds: None,
            });
        }
        if since > SPAN && hits.iter().all(|hit| hit.rounds.is_some()) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held = (config.volume_bytes, &volume);
    let serving = (usize::from(CLIENTS), None);
    let exit = single_reach_serving(device, &plan, held, serving, script);
    OWNERS.set(None);
    SLOTS.set(None);
    WINDOW.set(None);
    SOURCES.set(None);
    TURNS.set(1);
    assert_eq!(exit, Exit::Stopped);
    Carried {
        rounds: hits.into_iter().filter_map(|hit| hit.rounds).collect(),
        read,
    }
}

fn four_sizes(since: u64) -> Vec<(usize, usize)> {
    let peer = (since / TURN) as usize % usize::from(CLIENTS);
    let of = |rounds: u64| rounds.min(SPAN) * TEN_ROUNDS / 10;
    (of(since)..of(since + 1))
        .map(|hit| (peer, hit as usize % SIZES.len()))
        .collect()
}

#[test]
fn hits_whose_receipts_come_500_us_late_are_carried_as_hits_with_receipts_at_once_are() {
    let [at_once, late] = [true, false].map(|at_once| carried(at_once, four_sizes));
    let spent = |carried: &Carried| carried.rounds.iter().sum::<u64>();
    let longest = |carried: &Carried| carried.rounds.iter().max().copied();
    assert_eq!(late.rounds.len(), at_once.rounds.len());
    assert!(
        100 * spent(&late) <= 101 * spent(&at_once) && longest(&late) <= longest(&at_once),
        "{} hits took {} rounds, {:?} at the most, and {} and {:?} with receipts at once",
        late.rounds.len(),
        spent(&late),
        longest(&late),
        spent(&at_once),
        longest(&at_once)
    );
    assert!(late.read <= LIMIT && at_once.read <= LIMIT);
}

#[test]
fn a_burst_of_large_hits_leaves_no_more_bytes_with_the_drive_than_the_owner_s_half_of_its_limit() {
    let burst = |since: u64| match since {
        0 => (0..64).map(|hit| (hit % usize::from(CLIENTS), 3)).collect(),
        _ => Vec::new(),
    };
    assert_eq!(
        carried(false, burst).read,
        15 * 472 * 512,
        "15 records of 241,059 bytes of body, 472 sectors each, stand under 3,650,000 bytes and a 16th does not"
    );
}
