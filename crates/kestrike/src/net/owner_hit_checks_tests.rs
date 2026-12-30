use crate::storage::owner_fixture::{
    Device, Shape, arena, publish, sequence_storage_for_puts, storage, storage_filling,
    storage_reading_ahead,
};
use crate::storage::volume_fixture::{arena_sized, attach_with};
use crate::storage::{CpuSet, Crc32c, EngineBudget, take_ring_words};

use super::auth::KeyRing;
use super::datagram::{HEADER_LEN, PeerId};
use super::fetch::{Outcome, Releases};
use super::frame::{AUTHENTICATED_LEN, Direction, Header, Kind, Status, put_body_at};
use super::geometry::FRAGMENT_LEN;
use super::hit_walk::{Keyed, ThreadWalk};
use super::link::{Faults, network};
use super::owner::DropReason;
use super::owner_tests::{
    Mux, OWNER, PRINCIPALS, RECEIPT_TURNS, TestOwner, client, collect, drive, entries, key, open,
    payload, pool, start_on,
};
use super::put_tests::{Scene, request, scene_roomy_over};
use super::put_turn_tests::{THREE, Upload, free, piece, ready};

const FRAGMENT: usize = FRAGMENT_LEN as usize;

fn a_get_over_two_read_buffers(walked: bool) -> ((u64, u64), u64, u32) {
    let (metadata, body) = (10, 3 * FRAGMENT + 5);
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 43, [Faults::default(); 2]);
    let object = payload(metadata + body, 44);
    let mut device = Device::new(&storage, &buffers);
    publish(&storage, &mut device, &key(1), metadata, &object);
    let mut budget = EngineBudget::new(1 << 20);
    let mut taker = device
        .volume
        .check_hits_apart(1, &mut budget)
        .expect("the volume's one taker")
        .remove(0);
    let (mut owner, control) =
        start_on(OWNER, &storage, device, &receive, Mux::new(vec![owner_end]));
    let keys = KeyRing::load(&PRINCIPALS[..1], &entries()[..1], 1, &mut budget)
        .expect("the thread's copy of the owner's keys");
    let mut walk = ThreadWalk::new(Crc32c::detect());
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let start_turn = open(&mut client, &mut owner, &control, &nets, 0);
    let before = owner.volume_report();
    let id = client
        .get(
            key(1),
            metadata as u32,
            body as u32,
            start_turn * 100,
            30_000_000,
        )
        .unwrap();
    let (mut bytes, mut taken) = (Vec::new(), 0);
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        start_turn,
        20_000,
        |clients| {
            loop {
                let took = if walked {
                    taker.take_one_with(&mut Keyed {
                        walk: &mut walk,
                        keys: &keys,
                    })
                } else {
                    taker.take_one()
                };
                if !took {
                    break;
                }
                taken += 1;
            }
            collect(clients[0], id, &mut bytes);
            clients[0].outcome(id).is_some()
        },
    );
    assert_eq!(client.outcome(id), Some(Outcome::Complete));
    assert_eq!(bytes, object);
    let after = owner.volume_report();
    assert_eq!(
        after.reads_submitted - before.reads_submitted,
        2,
        "premise: the object lies in two read buffers"
    );
    assert_eq!(owner.verdicts_taken(), 2, "one verdict for each read");
    (
        owner.staged_digests(),
        after.validated_bytes - before.validated_bytes,
        taken,
    )
}

#[test]
fn a_get_of_a_handed_hit_sends_each_fragment_in_one_buffer_with_the_digest_the_checking_thread_made()
 {
    let (staged, folded, taken) = a_get_over_two_read_buffers(true);
    assert_eq!(
        staged,
        (0b1101, 0b0010),
        "the second of the four fragments lies in both buffers"
    );
    assert!(
        (folded as usize) < FRAGMENT,
        "the owner folded {folded} bytes, more than a header"
    );
    assert_eq!(taken, 4, "four chunks of the record's two commands");
}

#[test]
fn a_checking_thread_that_makes_the_sums_alone_leaves_every_digest_to_the_sender() {
    let (staged, folded, taken) = a_get_over_two_read_buffers(false);
    assert_eq!(staged, (0, 0b1111));
    assert!((folded as usize) < FRAGMENT);
    assert_eq!(taken, 4);
}

fn a_get_through_two_threads(epochs: [u32; 2], ends: [u32; 2]) -> (u64, u64) {
    let (metadata, body) = (10, 3 * FRAGMENT + 5);
    let storage = storage_reading_ahead(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 43, [Faults::default(); 2]);
    let object = payload(metadata + body, 44);
    let mut device = Device::new(&storage, &buffers);
    publish(&storage, &mut device, &key(1), metadata, &object);
    let mut budget = EngineBudget::new(1 << 20);
    let mut takers = (device.volume)
        .check_hits_apart(2, &mut budget)
        .expect("a taker for each thread");
    let (mut owner, control) =
        start_on(OWNER, &storage, device, &receive, Mux::new(vec![owner_end]));
    owner.hold_results(&mut budget).expect("a row of results");
    let mut threads = epochs.map(|epoch| {
        let keys = KeyRing::load(&PRINCIPALS[..1], &entries()[..1], epoch, &mut budget)
            .expect("the thread's copy of the keys");
        (keys, ThreadWalk::new(Crc32c::detect()))
    });
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let turn = open(&mut client, &mut owner, &control, &nets, 0);
    let (now, wait) = (turn * 100, 30_000_000);
    let id = client
        .get(key(1), metadata as u32, body as u32, now, wait)
        .unwrap();
    let (mut bytes, mut turns, mut taken) = (Vec::new(), 0, [0; 2]);
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        20_000,
        |clients| {
            turns += 1;
            for (at, wait) in ends.into_iter().enumerate() {
                let (keys, walk) = &mut threads[at];
                while turns > wait && takers[at].take_one_with(&mut Keyed { walk, keys }) {
                    taken[at] += 1;
                }
            }
            collect(clients[0], id, &mut bytes);
            assert!(turns > 40 || bytes.is_empty(), "no command is checked yet");
            clients[0].outcome(id).is_some()
        },
    );
    assert_eq!(client.outcome(id), Some(Outcome::Complete));
    assert_eq!(bytes, object);
    assert_eq!(taken, [2, 2], "premise: each thread took one command");
    owner.staged_digests()
}

#[test]
fn a_key_change_between_the_two_threads_of_one_hit_leaves_the_later_epoch_s_digests_to_the_sender()
{
    for ends in [[40, 80], [80, 40], [40, 40]] {
        for (epochs, made, sent) in [
            ([1, 1], 0b1101, 0b0010),
            ([1, 2], 0b0001, 0b1110),
            ([2, 1], 0b1100, 0b0011),
        ] {
            assert_eq!(
                a_get_through_two_threads(epochs, ends),
                (made, sent),
                "keys of the epochs {epochs:?}, the threads end behind the turns {ends:?}"
            );
        }
    }
}

#[test]
fn an_owner_with_two_named_cpus_has_each_thread_hash_one_command_of_a_large_hit() {
    let (metadata, body) = (10, 3 * FRAGMENT + 5);
    let storage = storage_reading_ahead(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 43, [Faults::default(); 2]);
    let object = payload(metadata + body, 44);
    let mut device = Device::new(&storage, &buffers);
    publish(&storage, &mut device, &key(1), metadata, &object);
    let (mut owner, control) =
        start_on(OWNER, &storage, device, &receive, Mux::new(vec![owner_end]));
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    let cpus: Vec<usize> = permitted.cpus().take(2).collect();
    let [_, _] = cpus[..] else {
        return;
    };
    let mut budget = EngineBudget::new(1 << 20);
    let plain = owner.start_bytes().expect("the owner's charges");
    owner
        .check_bodies_on(&cpus, &mut budget)
        .expect("the checking threads start");
    assert_eq!(owner.body_check_threads(), 2);
    assert_eq!(owner.start_bytes(), Some(plain + budget.used()));
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let turn = open(&mut client, &mut owner, &control, &nets, 0);
    let (now, wait) = (turn * 100, 600_000_000);
    let id = client
        .get(key(1), metadata as u32, body as u32, now, wait)
        .unwrap();
    let mut bytes = Vec::new();
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        6_000_000,
        |clients| {
            std::thread::yield_now();
            collect(clients[0], id, &mut bytes);
            clients[0].outcome(id).is_some()
        },
    );
    assert_eq!(client.outcome(id), Some(Outcome::Complete));
    assert_eq!(bytes, object);
    let whole = object.len() as u64;
    assert_eq!(owner.hits_hashed(), (whole, whole));
    let each = owner.hits_hashed_by_thread();
    assert!(
        matches!(each[..], [one, two] if one > 0 && two > 0 && one + two == whole),
        "{each:?} of {whole} bytes"
    );
}

const WIDE_READ: u32 = 128 * 1024;
const LARGE: usize = 241_011;

fn large_storage() -> crate::storage::Storage<crate::storage::test_platform::TestPlatform> {
    let shape = Shape {
        units: 960,
        slots: 8,
    };
    sequence_storage_for_puts(33 * FRAGMENT, shape, (6, OWNER.put.puts, 6))
}

fn a_large_get_through_two_threads(epochs: [u32; 2], ends: [u32; 2]) -> (u64, u64) {
    let (metadata, body) = (10, LARGE - 10);
    let storage = large_storage();
    let buffers = arena_sized(8, WIDE_READ, 8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 45, [Faults::default(); 2]);
    let object = payload(LARGE, 46);
    let (volume, control) = attach_with(&storage, &buffers, WIDE_READ);
    let mut device = Device { volume, control };
    publish(&storage, &mut device, &key(1), metadata, &object);
    let mut budget = EngineBudget::new(1 << 20);
    let mut takers = (device.volume)
        .check_hits_apart(2, &mut budget)
        .expect("a taker for each thread");
    let (mut owner, control) =
        start_on(OWNER, &storage, device, &receive, Mux::new(vec![owner_end]));
    owner.hold_results(&mut budget).expect("a row of results");
    let mut threads = epochs.map(|epoch| {
        let keys = KeyRing::load(&PRINCIPALS[..1], &entries()[..1], epoch, &mut budget)
            .expect("the thread's copy of the keys");
        (keys, ThreadWalk::new(Crc32c::detect()))
    });
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let turn = open(&mut client, &mut owner, &control, &nets, 0);
    let (now, wait) = (turn * 100, 30_000_000);
    let id = client
        .get(key(1), metadata as u32, body as u32, now, wait)
        .unwrap();
    let (mut bytes, mut turns, mut taken) = (Vec::new(), 0, [0; 2]);
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        20_000,
        |clients| {
            turns += 1;
            for (at, wait) in ends.into_iter().enumerate() {
                let (keys, walk) = &mut threads[at];
                while turns % 100 == wait && takers[at].take_one_with(&mut Keyed { walk, keys }) {
                    taken[at] += 1;
                }
            }
            collect(clients[0], id, &mut bytes);
            clients[0].outcome(id).is_some()
        },
    );
    assert_eq!(client.outcome(id), Some(Outcome::Complete));
    assert!(bytes == object, "the object's own bytes");
    assert_eq!(taken, [17, 15], "each thread took a part of both commands");
    let hashed = threads.map(|(_, walk)| walk.told().read().1);
    assert_eq!(hashed.iter().sum::<u64>(), LARGE as u64, "each byte once");
    owner.staged_digests()
}

#[test]
fn each_fragment_of_a_hit_cut_between_two_threads_has_its_digest_from_the_one_that_holds_it() {
    let all = (1 << 30) - 1;
    let (heads, joint) = (0x007f_00ff, 1 << 15);
    for ends in [[40, 80], [80, 40]] {
        for (epochs, made) in [
            ([1, 1], all & !joint),
            ([1, 2], heads),
            ([2, 1], all & !joint & !heads),
        ] {
            assert_eq!(
                a_large_get_through_two_threads(epochs, ends),
                (made, all & !made),
                "keys of the epochs {epochs:?}, the threads end at the turns {ends:?}"
            );
        }
    }
}

#[test]
fn an_owner_with_three_named_cpus_hashes_each_byte_of_a_cut_hit_once() {
    let storage = large_storage();
    let buffers = arena_sized(8, WIDE_READ, 8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 45, [Faults::default(); 2]);
    let object = payload(LARGE, 47);
    let (volume, control) = attach_with(&storage, &buffers, WIDE_READ);
    let mut device = Device { volume, control };
    publish(&storage, &mut device, &key(1), 0, &object);
    let (mut owner, control) =
        start_on(OWNER, &storage, device, &receive, Mux::new(vec![owner_end]));
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    let cpus: Vec<usize> = permitted.cpus().take(3).collect();
    if cpus.len() < 3 {
        return;
    }
    let mut budget = EngineBudget::new(1 << 20);
    let plain = owner.start_bytes().expect("the owner's charges");
    owner
        .check_bodies_on(&cpus, &mut budget)
        .expect("the checking threads start");
    assert_eq!(owner.start_bytes(), Some(plain + budget.used()));
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let turn = open(&mut client, &mut owner, &control, &nets, 0);
    let (now, wait) = (turn * 100, 600_000_000);
    let id = client.get(key(1), 0, LARGE as u32, now, wait).unwrap();
    let mut bytes = Vec::new();
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        6_000_000,
        |clients| {
            std::thread::yield_now();
            collect(clients[0], id, &mut bytes);
            clients[0].outcome(id).is_some()
        },
    );
    assert_eq!(client.outcome(id), Some(Outcome::Complete));
    assert!(bytes == object, "the object's own bytes");
    assert_eq!(owner.hits_hashed(), (LARGE as u64, LARGE as u64));
    let each = owner.hits_hashed_by_thread();
    assert!(
        matches!(each[..], [one, two, 0] if one >= 65_536 + 49_152 && two >= 65_536 - 8_192),
        "{each:?}: the two lowest threads took both commands in halves"
    );
}

fn ring_words_of_a_get(len: usize) -> ([usize; 3], (u64, u64)) {
    let storage = large_storage();
    let buffers = arena_sized(8, WIDE_READ, 8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 45, [Faults::default(); 2]);
    let object = payload(len, 48);
    let (volume, control) = attach_with(&storage, &buffers, WIDE_READ);
    let mut device = Device { volume, control };
    publish(&storage, &mut device, &key(1), 0, &object);
    let mut budget = EngineBudget::new(1 << 20);
    let takers = device.volume.check_hits_apart(1, &mut budget);
    let mut taker = takers.expect("the volume's one taker").remove(0);
    let (mut owner, control) =
        start_on(OWNER, &storage, device, &receive, Mux::new(vec![owner_end]));
    let keys = KeyRing::load(&PRINCIPALS[..1], &entries()[..1], 1, &mut budget)
        .expect("the thread's copy of the owner's keys");
    let mut walk = ThreadWalk::new(Crc32c::detect());
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let turn = open(&mut client, &mut owner, &control, &nets, 0);
    let (now, wait) = (turn * 100, 30_000_000);
    let id = client.get(key(1), 0, len as u32, now, wait).unwrap();
    let mut bytes = Vec::new();
    take_ring_words();
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        20_000,
        |clients| {
            let (walk, keys) = (&mut walk, &keys);
            while taker.take_one_with(&mut Keyed { walk, keys }) {}
            collect(clients[0], id, &mut bytes);
            clients[0].outcome(id).is_some()
        },
    );
    assert_eq!(client.outcome(id), Some(Outcome::Complete), "{len} bytes");
    assert!(bytes == object, "{len} bytes: the object's own");
    (take_ring_words(), owner.staged_digests())
}

#[test]
fn a_hit_s_result_crosses_in_the_words_of_its_fragments_and_each_job_s_end_in_one() {
    let joint = 1 << 15;
    for (len, words, jobs, whole) in [
        (1_000, 0, 0, 1),
        (4_096, 5, 1, 1),
        (8_192, 5, 1, 1),
        (65_536, 2 + 4 + 8 * 2, 1, 0xff),
        (253_888, 2 * (2 + 8 + 16 * 2), 2, 0x7fff_ffff & !joint),
    ] {
        let (counted, (cached, _)) = ring_words_of_a_get(len);
        assert_eq!(counted, [words, words, jobs], "{len} bytes");
        assert_eq!(cached, whole, "{len} bytes: each whole fragment's digest");
    }
}

#[test]
fn an_owner_whose_checks_run_on_a_named_cpu_has_that_thread_sum_and_digest_a_hit() {
    let (metadata, body) = (10, 3 * FRAGMENT + 5);
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 43, [Faults::default(); 2]);
    let object = payload(metadata + body, 44);
    let mut device = Device::new(&storage, &buffers);
    publish(&storage, &mut device, &key(1), metadata, &object);
    let (mut owner, control) =
        start_on(OWNER, &storage, device, &receive, Mux::new(vec![owner_end]));
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    let cpu = permitted.cpus().last().expect("a permitted CPU");
    let mut budget = EngineBudget::new(1 << 20);
    let plain = owner.start_bytes().expect("the owner's charges");
    let mut charged = Vec::new();
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let mut turn = open(&mut client, &mut owner, &control, &nets, 0);
    // The first start hands the volume's one taker to the thread; the second finds it given and ends that thread, which leaves each hit's checks to the owner.
    for (threads_fold, least, most) in [(true, 0, FRAGMENT - 1), (false, body, usize::MAX)] {
        owner
            .check_bodies_on(&[cpu], &mut budget)
            .expect("the checking thread starts");
        assert_eq!(owner.body_check_threads(), 1);
        let ring = budget.used();
        assert!(
            ring > 0,
            "the first start charges the ring of a hit's chunks"
        );
        assert_eq!(owner.start_bytes(), Some(plain + ring));
        let before = owner.volume_report();
        let (now, wait) = (turn * 100, 600_000_000);
        let id = client
            .get(key(1), metadata as u32, body as u32, now, wait)
            .unwrap();
        let mut bytes = Vec::new();
        turn = drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            6_000_000,
            |clients| {
                let had = bytes.len();
                collect(clients[0], id, &mut bytes);
                let ended = clients[0].outcome(id).is_some();
                if !ended && bytes.len() == had {
                    rest();
                }
                ended
            },
        );
        assert_eq!(client.outcome(id), Some(Outcome::Complete));
        assert_eq!(bytes, object);
        assert!(client.retire(id), "the finished GET retires");
        let after = owner.volume_report();
        assert_eq!(after.reads_submitted - before.reads_submitted, 2);
        let folded = (after.validated_bytes - before.validated_bytes) as usize;
        assert!(
            (least..=most).contains(&folded),
            "the owner folded {folded} bytes with the thread's fold {threads_fold}"
        );
        let joined = if threads_fold { 0b1101 } else { 0b1111 };
        assert_eq!(
            owner.staged_digests(),
            (joined, 0b0010),
            "each count gathers over both hits"
        );
        charged.push(ring);
    }
    assert_eq!(
        charged[0], charged[1],
        "the second start charges no second ring"
    );
}

#[test]
fn the_owner_counts_each_hit_s_bytes_under_the_keyed_hash_and_under_the_crc() {
    let sizes = [
        (10, 1_000),
        (64, 4_096),
        (0, 2 * FRAGMENT),
        (10, 3 * FRAGMENT + 5),
    ];
    let storage = storage_filling(4, 4);
    let buffers = crate::storage::volume_fixture::arena_with(8, 5);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 43, [Faults::default(); 2]);
    let mut device = Device::new(&storage, &buffers);
    let mut objects = Vec::new();
    for (name, (metadata, body)) in (1u8..).zip(sizes) {
        let object = payload(metadata + body, 44 + u64::from(name));
        publish(&storage, &mut device, &key(name), metadata, &object);
        objects.push((name, metadata, body, object));
    }
    let (mut owner, control) =
        start_on(OWNER, &storage, device, &receive, Mux::new(vec![owner_end]));
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    let cpu = permitted.cpus().last().expect("a permitted CPU");
    owner
        .check_bodies_on(&[cpu], &mut EngineBudget::new(1 << 20))
        .expect("the checking thread starts");
    assert!(owner.hits_checked_apart());
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let mut turn = open(&mut client, &mut owner, &control, &nets, 0);
    assert_eq!(owner.hits_hashed(), (0, 0));
    let mut asked = 0;
    for (name, metadata, body, object) in &objects {
        let (now, wait) = (turn * 100, 600_000_000);
        let id = client
            .get(key(*name), *metadata as u32, *body as u32, now, wait)
            .unwrap();
        let mut bytes = Vec::new();
        turn = drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            6_000_000,
            |clients| {
                std::thread::yield_now();
                collect(clients[0], id, &mut bytes);
                clients[0].outcome(id).is_some()
            },
        );
        assert_eq!(client.outcome(id), Some(Outcome::Complete));
        assert_eq!(&bytes, object);
        assert!(client.retire(id), "the finished GET retires");
        asked += (metadata + body) as u64;
        assert_eq!(
            owner.hits_hashed(),
            (asked, asked),
            "behind the hit of {metadata} and {body} bytes"
        );
    }
    assert_eq!(asked, 1_010 + 4_160 + 16_384 + 24_591);
    assert_eq!(owner.hits_hashed(), (46_145, 46_145));
}

const PEER: usize = 1;
const OTHER: usize = 0;

/// An upload's own 30 s end it after 300,000 rounds of the scene's clock.
const ROUNDS: u64 = 400_000;

fn rest() {
    std::thread::sleep(std::time::Duration::from_micros(50));
}

pub(super) fn wrongly_tagged(scene: &Scene<'_, '_>, peer: usize, frame: &[u8]) -> Vec<u8> {
    let mut header: [u8; HEADER_LEN] = *frame.first_chunk().expect("a whole header");
    header[AUTHENTICATED_LEN] ^= 1;
    let route = (OWNER.endpoint, Direction::ClientToOwner);
    scene.rings[peer].datagram(PeerId(0), route, &header, &frame[put_body_at(frame)..])
}

struct Fill<'o> {
    upload: Upload,
    object: &'o [u8],
    count: u32,
    sent: u32,
    grant: u32,
    wrong: Option<u32>,
    wrongs: u64,
    refused: u64,
    results: u32,
    errors: Vec<u16>,
}

impl<'o> Fill<'o> {
    fn ready(
        scene: &mut Scene<'_, '_>,
        (peer, at, name): (usize, u64, u8),
        object: &'o [u8],
        wrong: bool,
    ) -> Self {
        let (upload, count) = ready(scene, peer, at, name, object);
        Self {
            upload,
            object,
            count,
            sent: 0,
            grant: count.min(THREE.put.window),
            wrong: wrong.then_some(count / 2),
            wrongs: 0,
            refused: unauthenticated(scene),
            results: 0,
            errors: Vec::new(),
        }
    }

    fn ended(&self) -> bool {
        self.results > 0 || !self.errors.is_empty()
    }

    /// A refusal that finds the wrong fragment in the lane frees its place and leaves the upload open, so an
    /// upload still open behind each refusal sends that fragment again.
    fn offer(&mut self, scene: &mut Scene<'_, '_>) {
        if self.ended() {
            return;
        }
        if self.wrongs > 0 && unauthenticated(scene) - self.refused >= self.wrongs {
            self.send(scene, self.count / 2);
        }
        if self.sent < self.grant.min(self.count) {
            self.send(scene, self.sent);
            self.sent += 1;
        }
    }

    fn send(&mut self, scene: &mut Scene<'_, '_>, at: u32) {
        let peer = self.upload.peer;
        let (header, body) = piece(scene, self.upload, self.object, at);
        let mut frame = scene.sealed(peer, &header, &body, |_| {});
        if self.wrong == Some(at) {
            frame = wrongly_tagged(scene, peer, &frame);
            self.wrongs += 1;
        }
        scene.nets[peer].borrow_mut().inject(1, &frame);
    }

    fn hear(&mut self, peer: usize, replies: &[Header]) {
        let own = |reply: &&Header| peer == self.upload.peer && reply.request == self.upload.at;
        for reply in replies.iter().filter(own) {
            match reply.kind {
                Kind::PutAck => self.grant = self.grant.max(reply.grant),
                Kind::PutResult => self.results += 1,
                Kind::PutError => self.errors.push(reply.status),
                _ => {}
            }
        }
    }
}

fn run(scene: &mut Scene<'_, '_>, fills: &mut [Fill<'_>]) {
    for _ in 0..ROUNDS {
        let sent: u32 = fills.iter().map(|fill| fill.sent).sum();
        fills.iter_mut().for_each(|fill| fill.offer(scene));
        let offered: u32 = fills.iter().map(|fill| fill.sent).sum();
        let mut idle = sent == offered;
        scene.turns(1);
        for peer in [OTHER, PEER] {
            let replies = scene.replies(peer);
            idle &= replies.is_empty();
            fills.iter_mut().for_each(|fill| fill.hear(peer, &replies));
        }
        if fills.iter().all(Fill::ended) {
            return;
        }
        if idle {
            rest();
        }
    }
    let left: Vec<_> = (fills.iter())
        .map(|fill| (fill.sent, fill.grant, fill.count, fill.results))
        .collect();
    panic!("an upload stays open behind {ROUNDS} rounds: {left:?}");
}

fn hit(scene: &mut Scene<'_, '_>, name: u8) -> (Option<Outcome>, Vec<u8>, usize) {
    let before = scene.owner.volume_report().validated_bytes;
    let (now, wait) = (scene.turn * 100, 600_000_000);
    let id = (scene.clients[OTHER].get(key(name), 0, 1 << 20, now, wait))
        .expect("the client admits the GET");
    let (mut bytes, mut outcome) = (Vec::new(), None);
    for _ in 0..ROUNDS {
        let had = bytes.len();
        scene.read_round(OTHER);
        collect(&mut scene.clients[OTHER], id, &mut bytes);
        outcome = scene.clients[OTHER].outcome(id);
        if outcome.is_some() {
            break;
        }
        if bytes.len() == had {
            rest();
        }
    }
    assert!(scene.clients[OTHER].retire(id), "the ended GET retires");
    for _ in 0..RECEIPT_TURNS {
        scene.read_round(OTHER);
    }
    let folded = scene.owner.volume_report().validated_bytes - before;
    (outcome, bytes, folded as usize)
}

fn fills_cross_on_the_checking_thread(len: usize, ahead: bool, wrong: bool) {
    let case = format!("{len} bytes, lends ahead {ahead}, a wrong tag {wrong}");
    let (largest, shape) = (
        33 * FRAGMENT,
        Shape {
            units: 960,
            slots: 8,
        },
    );
    let storage = sequence_storage_for_puts(largest, shape, (6, THREE.put.puts, 6));
    scene_roomy_over(storage, THREE, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(ahead);
        let permitted = CpuSet::current().expect("the thread's affinity reads");
        let cpu = permitted.cpus().last().expect("a permitted CPU");
        let mut budget = EngineBudget::new(1 << 20);
        (scene.owner.check_bodies_on(&[cpu], &mut budget)).expect("the checking thread starts");
        assert_eq!(
            (
                scene.owner.body_check_threads(),
                scene.owner.hits_checked_apart()
            ),
            (1, true),
            "premise: the owner's one body checker is the thread, which also holds the hits' taker"
        );
        let idle = free(&scene);
        let objects = [
            payload(len, 4301),
            payload(253_888, 4302),
            payload(45_000, 4303),
        ];
        let mut fills = [
            Fill::ready(&mut scene, (PEER, request(1, 1), 5), &objects[0], wrong),
            Fill::ready(&mut scene, (PEER, request(0, 1), 6), &objects[1], false),
            Fill::ready(&mut scene, (OTHER, request(1, 1), 7), &objects[2], false),
        ];
        let (verdicts, refused) = (scene.owner.body_verdicts(), unauthenticated(&scene));
        run(&mut scene, &mut fills);
        let taken = scene.owner.body_verdicts() - verdicts;
        let ends: Vec<_> = (fills.iter())
            .map(|fill| (fill.results, fill.errors.clone()))
            .collect();
        let sent: u32 = fills.iter().map(|fill| fill.sent).sum();
        let whole: u32 = fills[1..].iter().map(|fill| fill.count).sum();
        if !wrong {
            assert_eq!(ends, [(1, vec![]), (1, vec![]), (1, vec![])], "{case}");
            assert_eq!(
                taken,
                whole + fills[0].count,
                "{case}: the thread made the verdict of every fragment, and the turn checked none"
            );
        } else {
            let refusal = vec![Status::IntegrityError as u16];
            assert_eq!(
                ends,
                [(0, refusal), (1, vec![]), (1, vec![])],
                "{case}: the wrong tag ends its own upload, and the two bodies beside it publish"
            );
            let wrongs = fills[0].wrongs;
            assert!(
                (1..=wrongs).contains(&(unauthenticated(&scene) - refused)),
                "{case}: {wrongs} frames with a wrong tag"
            );
            let least = whole + fills[0].count / 2 + 1;
            let sent = sent + wrongs as u32 - 1;
            assert!(
                (least..=sent).contains(&taken),
                "{case}: the thread made {taken} verdicts of {sent} fragments sent"
            );
        }
        let published = scene.owner.put_report().published;
        assert_eq!(published, if wrong { 2 } else { 3 }, "{case}");
        scene.reopen(OTHER);
        if wrong {
            assert!(!scene.visible(5), "{case}: nothing is published");
            let (outcome, bytes, _) = hit(&mut scene, 5);
            assert_eq!(
                (outcome, bytes.len()),
                (Some(Outcome::Missing), 0),
                "{case}: no hit"
            );
            assert_eq!(scene.live(), 0, "{case}: every upload's place is free");
            assert_eq!(free(&scene), idle, "{case}: every packet is back");
            let again = Fill::ready(&mut scene, (PEER, request(1, 2), 5), &objects[0], false);
            let mut again = [again];
            run(&mut scene, &mut again);
            assert_eq!(
                (again[0].results, &again[0].errors[..]),
                (1, &[][..]),
                "{case}: the key and the wire slot take the next upload"
            );
        }
        for (name, object) in (5..).zip(&objects) {
            let (outcome, bytes, folded) = hit(&mut scene, name);
            assert_eq!(outcome, Some(Outcome::Complete), "{case}: key {name}");
            assert!(
                bytes == *object,
                "{case}: key {name} returns its fill's bytes"
            );
            assert!(
                folded < object.len().min(FRAGMENT),
                "{case}: key {name}: the owner folded {folded} bytes of the hit, more than a header"
            );
        }
        assert_eq!(free(&scene), idle, "{case}: every packet is back");
    });
}

fn unauthenticated(scene: &Scene<'_, '_>) -> u64 {
    scene.owner.report().dropped_by[DropReason::Unauthenticated as usize]
}

#[test]
fn a_fill_of_4_096_and_of_253_888_bytes_checked_on_a_named_cpu_s_thread_publishes_and_its_hit_through_that_thread_returns_its_bytes()
 {
    for len in [4_096, 253_888] {
        for ahead in [true, false] {
            fills_cross_on_the_checking_thread(len, ahead, false);
        }
    }
}

#[test]
fn a_wrong_tag_in_the_middle_fragment_of_a_fill_checked_on_the_thread_publishes_nothing_serves_no_hit_and_frees_its_place()
 {
    for len in [4_096, 253_888] {
        for ahead in [true, false] {
            fills_cross_on_the_checking_thread(len, ahead, true);
        }
    }
}

/// The whole charge is read on an owner whose budget holds it. Rejects a start that leaves a charge out of the owner's
/// bytes when the budget refuses the next one, and one that gives up the volume's one set of takers with it.
#[test]
fn a_start_of_the_checks_that_the_budget_refuses_part_way_keeps_each_charge_and_starts_later() {
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    let cpu = permitted.cpus().last().expect("a permitted CPU");
    let started = |limit: Option<usize>| {
        let storage = storage(8);
        let buffers = arena(8);
        let receive = pool();
        let (_client_end, owner_end, _net) = network(64, 8384, 43, [Faults::default(); 2]);
        let device = Device::new(&storage, &buffers);
        let (mut owner, _control) =
            start_on(OWNER, &storage, device, &receive, Mux::new(vec![owner_end]));
        let plain = owner.start_bytes().expect("the owner's charges");
        let held = limit.map_or(0, |limit| {
            let mut short = EngineBudget::new(limit);
            let refused = owner.check_bodies_on(&[cpu], &mut short);
            refused.expect_err("the budget is a byte short");
            assert_eq!(owner.start_bytes(), Some(plain + short.used()));
            short.used()
        });
        let mut budget = EngineBudget::new(1 << 24);
        let started = owner.check_bodies_on(&[cpu], &mut budget);
        started.expect("the checking thread starts");
        assert_eq!(owner.start_bytes(), Some(plain + held + budget.used()));
        held + budget.used()
    };
    let whole = started(None);
    assert_eq!(started(Some(whole - 1)), whole);
}

/// Each checking thread has job and verdict queues of its own. The expected charges are equal steps: the
/// second and the third thread add the same bytes, and a thread the owner charged before adds none.
#[test]
fn an_owner_charges_its_budget_for_the_queues_of_each_checking_thread_beyond_the_first() {
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let (_client_end, owner_end, _net) = network(64, 8384, 43, [Faults::default(); 2]);
    let device = Device::new(&storage, &buffers);
    let (mut owner, _control) =
        start_on(OWNER, &storage, device, &receive, Mux::new(vec![owner_end]));
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    let cpu = permitted.cpus().last().expect("a permitted CPU");
    let plain = owner.start_bytes().expect("the owner's charges");
    let mut budget = EngineBudget::new(1 << 24);
    let mut used = |owner: &mut TestOwner<'_, '_, '_>, threads: usize| {
        let started = owner.check_bodies_on(&vec![cpu; threads], &mut budget);
        started.expect("the checking threads start");
        assert_eq!(owner.body_check_threads(), threads);
        assert_eq!(owner.start_bytes(), Some(plain + budget.used()));
        budget.used()
    };
    let one = used(&mut owner, 1);
    let two = used(&mut owner, 2);
    let three = used(&mut owner, 3);
    assert!(
        two > one,
        "an owner that starts a second thread and charges the queues of one"
    );
    assert_eq!(
        three - two,
        two - one,
        "each thread's queues are the same bytes"
    );
    assert_eq!(
        used(&mut owner, 2),
        three,
        "the owner charged three threads' queues before"
    );
    let mut tight = EngineBudget::new(two - one - 1);
    let refused = owner.check_bodies_on(&[cpu; 4], &mut tight);
    let refused = refused.expect_err("a budget one byte short of a fourth thread's queues");
    assert!(
        refused
            .to_string()
            .contains("3 checking threads beyond the first"),
        "{refused}"
    );
    assert_eq!((owner.body_check_threads(), tight.used()), (2, 0));
}
