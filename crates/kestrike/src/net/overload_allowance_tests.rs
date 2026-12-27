//! Client 0 uploads while a stalled reader holds GETs open.

use crate::sim::round::Actor;
use crate::storage::owner_fixture::{Shape, storage_apart};
use crate::storage::{CacheVersion, DomainReport, WorkBudget};

use super::adapters::FRAGMENT;
use super::fetch::Outcome;
use super::frame::Status;
use super::owner::OwnerConfig;
use super::owner_tests::{FOUR_SLOTS, OWNER, PRINCIPALS, client_config, key, payload};
use super::put_tests::{SOURCES, Scene, scene_built};
use super::requests::RequestId;
use super::serve::PressureRefusals;
use super::session::Caps;
use super::upload::{PrepareRefused, UploadOutcome};

const READER: usize = 1;
const HOT: u8 = 5;
const LONG: usize = 15 * 16_384;
const POOL: Shape = Shape {
    units: 512,
    slots: 16,
};

fn turn(scene: &mut Scene<'_, '_>) {
    scene.turn_with(&mut [(Actor::Client(0), &mut |clients, _, now| {
        let _ = clients[0].poll(now);
        let _ = clients[1].poll(now);
    })]);
}

fn upload(scene: &mut Scene<'_, '_>, name: u8, object: &[u8]) -> Result<(), String> {
    let now = scene.turn * 100;
    let id = scene.clients[0]
        .put(key(name), CacheVersion(0), now, 1_000_000)
        .map_err(|refused| format!("client:{refused:?}"))?;
    let mut prepared = false;
    for _ in 0..4_000 {
        turn(scene);
        let client = &mut scene.clients[0];
        if let Some(outcome) = client.put_outcome(id) {
            let _ = client.abandon(id);
            let _ = client.retire(id);
            return match outcome {
                UploadOutcome::Published => Ok(()),
                other => Err(format!("{other:?}")),
            };
        }
        if !prepared {
            match client.prepare(id, 0, object.len() as u32, 60_000) {
                Ok(()) => prepared = true,
                Err(PrepareRefused::Phase) => {}
                Err(other) => return Err(format!("prepare:{other:?}")),
            }
        }
        if prepared {
            for (index, piece) in object.chunks(FRAGMENT).enumerate() {
                let _ = client.supply(id, index as u32, piece);
            }
        }
    }
    Err("no outcome in 4000 turns".to_string())
}

fn open_get(scene: &mut Scene<'_, '_>) -> RequestId {
    let now = scene.turn * 100;
    let get = scene.clients[READER].get(key(HOT), 0, 1 << 20, now, 30_000_000);
    get.expect("the reader's GET of the hot key")
}

fn domain(scene: &Scene<'_, '_>) -> DomainReport {
    scene
        .storage
        .domain_report()
        .expect("a storage with watermarks")
}

fn charges(scene: &Scene<'_, '_>) -> (u64, u64) {
    let domain = domain(scene);
    (domain.retired_units, domain.apart_units)
}

fn settled(scene: &mut Scene<'_, '_>) -> Option<u64> {
    (1..=256).find(|_| {
        turn(scene);
        let domain = domain(scene);
        domain.retired_units < domain.retired_limit
    })
}

fn opened(scene: &Scene<'_, '_>, gets: &[RequestId]) -> usize {
    let open = |get: &&RequestId| scene.clients[READER].outcome(**get).is_none();
    gets.iter().filter(open).count()
}
fn uploads_beside_one_open_get(owner: OwnerConfig, read_ops: u32) {
    let storage = storage_apart(POOL, read_ops, LONG, (1, 2, 0), 8);
    let settings = (owner, true);
    let client = client_config(0);
    scene_built(
        storage,
        settings,
        client,
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            let empty = domain(&scene).free_units;
            upload(&mut scene, HOT, &payload(LONG, 31)).expect("the hot object published");
            let free = domain(&scene).free_units;
            let units = empty - free;
            let get = open_get(&mut scene);
            for _ in 0..12 {
                turn(&mut scene);
            }
            let mut budget = WorkBudget::new(1 << 12);
            let removed = scene.owner.invalidate(&key(HOT), 4, &mut budget);
            removed.expect("the INVALIDATE removed the hot object");
            assert_eq!(
                charges(&scene),
                (units, 0),
                "the removal stands at T, one largest charge"
            );
            settled(&mut scene).expect("the GET's units leave T while the GET is open");
            let held = domain(&scene);
            assert_eq!(
                (held.retired_units, held.apart_units, held.free_units),
                (0, units, free),
                "the GET's right holds the units apart and out of the free set"
            );
            let refused = scene.owner.put_report().reserve_refused_retired;
            for probe in 0..3u8 {
                let object = payload(FRAGMENT, 71 + u64::from(probe));
                upload(&mut scene, 60 + probe, &object)
                    .expect("no upload is refused beside the GET");
            }
            let after = domain(&scene);
            assert_eq!(
                (
                    scene.owner.put_report().reserve_refused_retired,
                    opened(&scene, &[get]),
                    after.apart_units,
                    after.claimable_units
                ),
                (refused, 1, units, after.free_units - after.reserve_units),
                "three uploads published under the open GET, with R of the {} free units kept",
                after.free_units
            );
            assert!(after.free_units < free);
            let records = scene.live() - scene.owner.put_occupancy().live;
            assert_eq!(
                (scene.owner.live_gets(), records),
                (1, 1),
                "gets equals the table's live GET records"
            );
            scene.clients[READER].cancel(get);
            for _ in 0..64 {
                turn(&mut scene);
            }
            let records = scene.live() - scene.owner.put_occupancy().live;
            assert_eq!(
                (scene.owner.live_gets(), records, charges(&scene)),
                (0, 0, (0, 0)),
                "the cancelled GET's record is released and its units returned"
            );
            assert_eq!(domain(&scene).free_units, after.free_units + units);
        },
    );
}

#[test]
fn one_open_get_of_an_invalidated_object_keeps_no_upload_refused_at_the_allowance() {
    uploads_beside_one_open_get(OWNER, OWNER.request_slots);
}

#[test]
fn an_owner_with_fewer_backed_reads_than_request_slots_refuses_no_upload_for_a_get_held_object() {
    let wider = OwnerConfig {
        caps: Caps {
            slots: 3,
            ..OWNER.caps
        },
        request_slots: 6,
        peer_requests: 3,
        ..OWNER
    };
    assert!(wider.put.puts > 0, "premise: the owner admits PUTs");
    uploads_beside_one_open_get(wider, 4);
}
#[test]
fn a_reader_of_gets_and_acks_alone_keeps_no_upload_refused_across_the_refreshes_of_one_key() {
    let storage = storage_apart(POOL, OWNER.request_slots, LONG, (1, 3, 0), 8);
    let settings = (OWNER, true);
    let client = client_config(0);
    scene_built(
        storage,
        settings,
        client,
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            let empty = domain(&scene).free_units;
            upload(&mut scene, HOT, &payload(LONG, 31)).expect("the hot object published");
            let units = empty - domain(&scene).free_units;
            // The reader's two open GETs take both wire slots of its session, so the scene's own GET ends and leaves its table first.
            for _ in 0..40 {
                turn(&mut scene);
            }
            let template = scene.template_id(READER);
            assert!(
                scene.clients[READER].retire(template),
                "premise: the scene's own GET ended"
            );
            let mut gets = Vec::new();
            for round in 0..2u8 {
                gets.push(open_get(&mut scene));
                for _ in 0..12 {
                    turn(&mut scene);
                }
                let refresh = payload(LONG, 131 + u64::from(round));
                upload(&mut scene, HOT, &refresh).expect("the refresh published");
                settled(&mut scene).expect("the replaced version leaves T under its open GET");
                let object = payload(FRAGMENT, 71 + u64::from(round));
                upload(&mut scene, 60 + round, &object)
                    .expect("no upload of another key is refused");
            }
            let domain = domain(&scene);
            assert_eq!(
                (
                    charges(&scene),
                    opened(&scene, &gets),
                    scene.owner.put_report().reserve_refused_retired,
                    domain.claimable_units
                ),
                (
                    (0, 2 * units),
                    2,
                    0,
                    domain.free_units - domain.reserve_units
                ),
                "two replaced versions stand apart under two open GETs, with R of the {} free units kept",
                domain.free_units
            );
        },
    );
}

#[test]
fn one_peers_open_gets_past_the_cap_refuse_that_peer_and_no_other_get_of_the_key() {
    // The reader holds three GETs open beside the scene's own: a session of four wire slots over a share of four.
    let owner = FOUR_SLOTS;
    let storage = storage_apart(POOL, owner.request_slots, LONG, (1, 2, 1), 3);
    let client = client_config(0);
    scene_built(
        storage,
        (owner, true),
        client,
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            upload(&mut scene, HOT, &payload(LONG, 31)).expect("the hot object published");
            let gets = [0; 3].map(|_| open_get(&mut scene));
            for _ in 0..12 {
                turn(&mut scene);
            }
            let ends = gets.map(|get| scene.clients[READER].outcome(get));
            assert_eq!(
                ends,
                [None, None, Some(Outcome::Pressure(Status::ObjectPressure))],
                "the peer's third GET of the key meets the cap of two of its three rights"
            );
            let (volume, serve) = (scene.owner.volume_report(), scene.owner.serve_report());
            assert_eq!(
                (volume.holder_refused, serve.refused_pressure),
                (1, PressureRefusals::default()),
                "the cap's own count moves and no cause of request pressure does"
            );
            let now = scene.turn * 100;
            let other = scene.clients[0].get(key(HOT), 0, 1 << 20, now, 100_000);
            let other = other.expect("the other peer's GET of the key");
            let end = (0..400).find_map(|_| {
                turn(&mut scene);
                while scene.clients[0].take(other).is_some() {}
                scene.clients[0].outcome(other)
            });
            assert_eq!(
                (end, opened(&scene, &gets)),
                (Some(Outcome::Complete), 2),
                "the other peer reads the key while the capped peer's two GETs stay open"
            );
        },
    );
}
