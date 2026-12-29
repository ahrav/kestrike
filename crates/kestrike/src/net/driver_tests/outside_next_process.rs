//! The next process of a client host, behind a takeover that the process before it followed: it holds no word of the
//! shard's tenure, since a client keeps the route in its memory alone.

use super::*;

/// How the former owner stands while the next process starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Former {
    /// It answers on under its own tenure. The double's owner has no window that ends.
    Answers,
    /// It read its shard's record, which names the later tenure.
    Deposed,
    Gone,
}

/// The next client process of the scene, over memory that lives to the test's end, at the same addresses.
fn next_process<'m>(scene: &mut Owners<'m>, slots: &[Slot<'_>]) {
    let count = scene.cells.len() as u32;
    let mut budget = EngineBudget::new(1 << 26);
    let packets = Box::leak(Box::new(test_arena(SHAPE.batch + 24 * count, 16_384)));
    let sourcing = Box::leak(Box::new(arena(4 * count)));
    let kind = crate::storage::PoolKind::PacketReceive;
    let receive = PacketPool::new(packets, kind, SHAPE.receive_reserve).unwrap();
    let receive = &*Box::leak(Box::new(receive));
    let capacity =
        std::num::NonZeroU32::new(routes_needed(slots.len(), count as usize) as u32).unwrap();
    let routes = Arc::new(ShardRoutes::new(capacity, &mut budget).unwrap());
    let memory = DriverMemory {
        receive,
        endpoint: SHAPE.validate(packets.config()).unwrap(),
        peers: (0..count)
            .map(|_| PeerMemory {
                releases: Box::leak(Box::new(
                    Releases::new(SHAPE.request_slots, &mut budget).unwrap(),
                )),
                sources: sources(sourcing, 4, &mut budget).unwrap(),
            })
            .collect(),
        routes: routes.clone(),
    };
    let clients = vec![client_config(0); count as usize];
    let config = DriverConfig {
        clients: &clients,
        entries: ENTRIES,
        slots,
        key_function: key_number,
        policy: POLICY,
        ..config()
    };
    let ends = (scene.cells.iter())
        .map(|cell| cell.address.across())
        .collect();
    let mut drawn = 0;
    let nonce = |nonce: &mut [u8; 16]| {
        drawn += 1;
        fixed(0xD0 + drawn)(nonce)
    };
    let keys = &entries()[..1];
    let driver = Driver::new(config, memory, Mux::new(ends), keys, 1, &mut budget, nonce)
        .expect("the driver builds");
    // The process before it ends with no further frame.
    drop(std::mem::replace(&mut scene.driver, driver));
    (scene.routes, scene.rows) = (routes, Vec::new());
}

/// Version 1 of a key stands at the former owner. The shard moves, the old process follows it and purges version 1
/// at the new owner. What a get of the old process answers then, and what the first gets of the next process answer,
/// one each round from its first READY on.
fn behind_a_takeover(
    former: Former,
    late_rounds: u64,
) -> (Outcome, Vec<(Outcome, Option<u32>, usize)>) {
    let slots = &a_pair_and_one()[..1];
    let mut seen = None;
    owners(0x7A50, slots, 2, 2, |mut scene| {
        let name = key(100);
        scene.launch(0, (SHARDS[0], 1, 0));
        scene.until(400, "the owner serves", |scene| scene.serves(0));
        assert_eq!(scene.put(name, 1, b"version 1").outcome, Outcome::Published);
        scene.launch(1, (SHARDS[0], 2, 0));
        scene.until(8_000, "the new owner serves", |scene| scene.serves(1));
        let purge = scene.submit(name, Request::Invalidate { low: 1, high: 1 }, &[], 400_000);
        let purged = scene.end(purge, 400);
        assert_eq!(
            (purged.outcome, purged.endpoint),
            (Outcome::Acknowledged, Some(1))
        );
        let old = scene.submit(name, Request::Get, &[], 400_000);
        let old = scene.end(old, 400).outcome;
        let now = scene.now();
        match former {
            Former::Answers => {}
            Former::Deposed => {
                install_deposed_view_of(scene.cells[0].owner.as_mut().expect("the owner"), now);
            }
            Former::Gone => scene.kill(0),
        }
        scene.cells[1].silent = late_rounds > 0;
        next_process(&mut scene, slots);
        let mut answers = Vec::new();
        for round in 0..400 {
            scene.cells[1].silent = round < late_rounds;
            if scene.rows().iter().any(|row| row.session.active.is_some()) && answers.len() < 3 {
                let get = scene.submit(name, Request::Get, &[], 400_000);
                let got = scene.end(get, 4_000);
                answers.push((got.outcome, got.endpoint, got.bytes().len()));
            } else {
                scene.round();
            }
        }
        seen = Some((old, answers));
    });
    seen.expect("the case ran")
}

#[test]
fn outside_rows_of_the_next_process_behind_a_takeover() {
    for former in [Former::Answers, Former::Deposed, Former::Gone] {
        for late_rounds in [0, 20] {
            let (old, next) = behind_a_takeover(former, late_rounds);
            println!(
                "NEXT {former:?} new_owner_late_rounds={late_rounds} old={old:?} next={next:?}"
            );
        }
    }
}
