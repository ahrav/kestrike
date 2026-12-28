use crate::storage::owner_fixture::{Device, arena, publish, storage};
use crate::storage::{CpuSet, Crc32c, EngineBudget};

use super::auth::KeyRing;
use super::fetch::{Outcome, Releases};
use super::geometry::FRAGMENT_LEN;
use super::hit_walk::{Keyed, ThreadWalk};
use super::link::{Faults, network};
use super::owner_tests::{
    Mux, OWNER, PRINCIPALS, client, collect, drive, entries, key, open, payload, pool, start_on,
};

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
        .check_hits_apart(&mut budget)
        .expect("the volume's one taker");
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
                std::thread::yield_now();
                collect(clients[0], id, &mut bytes);
                clients[0].outcome(id).is_some()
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
        assert_eq!(owner.staged_digests(), (0b1101, 0b0010));
        charged.push(ring);
    }
    assert_eq!(
        charged[0], charged[1],
        "the second start charges no second ring"
    );
}
