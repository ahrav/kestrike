//! These tests fill a volume through the driver and owner while delaying simulated device writes by a configurable number of turns.

use std::collections::BTreeMap;

use crate::net::driver::{OperationId, Outcome, Request, Taken};
use crate::net::frame::Status;
use crate::net::geometry::FRAGMENT_LEN;
use crate::net::owner_tests::{OWNER, payload};
use crate::net::put::PutConfig;
use crate::net::serve::ServeConfig;
use crate::net::session::Caps;
use crate::net::{OwnerConfig, PutReport};
use crate::storage::owner_fixture::Shape;
use crate::storage::{CacheVersion, Operation};

use super::{Limits, SIZES, Scene, Sizes, scene_sized, slot_zero};

const IN_FLIGHT: u32 = 8;

const EIGHT: OwnerConfig = OwnerConfig {
    caps: Caps {
        slots: 16,
        window: 4,
    },
    serve: ServeConfig {
        slots: 16,
        ..OWNER.serve
    },
    request_slots: 16,
    peer_requests: 16,
    get_reserve: 8,
    peer_get_reserve: 8,
    put: PutConfig {
        puts: IN_FLIGHT,
        peer_puts: IN_FLIGHT,
        run_waiters: IN_FLIGHT,
        ..OWNER.put
    },
    ..OWNER
};

const SMALL: usize = FRAGMENT_LEN as usize + 4;

const LARGE: usize = LARGE_FRAGMENTS as usize * FRAGMENT_LEN as usize + 4;

const LARGE_FRAGMENTS: u32 = 12;

const WRITE_TURNS: u64 = 2;

const FULL: Sizes = Sizes {
    entries: IN_FLIGHT + 2,
    limits: Limits {
        metadata_cap: 64,
        body_cap: LARGE_FRAGMENTS * FRAGMENT_LEN,
    },
    store_body: (LARGE_FRAGMENTS * FRAGMENT_LEN) as usize,
    owner: EIGHT,
    shape: Some(Shape {
        units: 1008,
        slots: 400,
    }),
    ..SIZES
};

fn name(n: u32) -> [u8; 32] {
    let mut key = [0u8; 32];
    key[..4].copy_from_slice(&n.to_le_bytes());
    key[31] = 0x5A;
    key
}

fn slow_writes(scene: &Scene<'_, '_>, seen: &mut BTreeMap<u64, Option<u64>>, turns: u64) {
    let pending: Vec<_> = (scene.control.held().into_iter())
        .filter(|command| !command.posted && matches!(command.operation, Operation::Write))
        .collect();
    seen.retain(|ordinal, _| pending.iter().any(|command| command.ordinal == *ordinal));
    for command in pending {
        match seen.get(&command.ordinal).copied() {
            None => {
                if scene.control.try_hold(command.token).is_ok() {
                    seen.insert(command.ordinal, Some(scene.turn));
                }
            }
            Some(Some(at)) if scene.turn - at >= turns => {
                scene.control.release(command.token);
                seen.insert(command.ordinal, None);
            }
            Some(_) => {}
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Ended {
    published: u32,
    unpublished: Vec<u32>,
    most_victims: u64,
}

fn fill(
    scene: &mut Scene<'_, '_>,
    names: std::ops::Range<u32>,
    len: impl Fn(u32) -> usize,
) -> Ended {
    let mut ended = Ended::default();
    let mut seen = BTreeMap::new();
    let mut live: Vec<(u32, OperationId)> = Vec::new();
    let mut next = names.start;
    let mut rounds = 0u64;
    while next < names.end || !live.is_empty() {
        while live.len() < IN_FLIGHT as usize && next < names.end {
            let object = payload(len(next), u64::from(next));
            let request = Request::Put {
                version: CacheVersion(1),
                metadata_len: 4,
                body_len: object.len() as u32 - 4,
                ttl_ms: 600_000,
            };
            live.push((next, scene.submit(name(next), request, &object, 30_000_000)));
            next += 1;
        }
        let evicted = scene.storage.maintain_totals().evicted;
        scene.round();
        let victims = scene.storage.maintain_totals().evicted - evicted;
        ended.most_victims = ended.most_victims.max(victims);
        slow_writes(scene, &mut seen, WRITE_TURNS);
        live.retain(|(n, id)| match scene.take(*id) {
            Taken::Done(terminal) => {
                match (terminal.outcome, terminal.status) {
                    (Outcome::Published, None) => ended.published += 1,
                    (Outcome::Failed, Some(Status::StoragePressure)) => ended.unpublished.push(*n),
                    other => panic!("PUT {n} ended {other:?}"),
                }
                false
            }
            _ => true,
        });
        rounds += 1;
        assert!(rounds < 1_000_000, "the fills end: {ended:?}");
    }
    ended
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    ended: Ended,
    clean_reserve: u64,
    retired: u64,
    payload: u64,
    slots: u64,
    waited: u64,
}

fn run(sizes: Sizes, population: usize, fills: u32, len: impl Fn(u32) -> usize) -> Run {
    let turnover = (TWO_VOLUMES / population) as u32;
    run_over(sizes, turnover, |_| population, fills, len)
}

const TWO_VOLUMES: usize = 2 * 1008 * 4096;

fn run_over(
    sizes: Sizes,
    turnover: u32,
    population: impl Fn(u32) -> usize,
    fills: u32,
    len: impl Fn(u32) -> usize,
) -> Run {
    let mut outcome = None;
    scene_sized(0x5EED_F011, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        fill(&mut scene, 0..turnover, population);
        let report = |scene: &Scene<'_, '_>| -> PutReport {
            scene.owner.as_ref().expect("an owner stands").put_report()
        };
        let before = report(&scene);
        let ended = fill(&mut scene, 100_000..100_000 + fills, len);
        let after = report(&scene);
        outcome = Some(Run {
            ended,
            clean_reserve: after.reserve_refused_clean_reserve
                - before.reserve_refused_clean_reserve,
            retired: after.reserve_refused_retired - before.reserve_refused_retired,
            payload: after.reserve_refused_payload - before.reserve_refused_payload,
            slots: after.reserve_refused_slots - before.reserve_refused_slots,
            waited: after.room_waits - before.room_waits,
        });
        scene.drain();
    });
    outcome.expect("the scene ran")
}

fn refused(run: &Run) -> (u64, u64, u64, u64) {
    (run.clean_reserve, run.retired, run.payload, run.slots)
}

#[test]
fn large_fills_over_a_full_volume_of_small_objects_all_publish() {
    let ran = run(FULL, SMALL, 48, |_| LARGE);
    assert_eq!(
        (ran.ended.published, refused(&ran)),
        (48, (0, 0, 0, 0)),
        "{ran:?}"
    );
    assert!(
        ran.ended.most_victims > 1,
        "premise: one turn took several small victims for a large fill: {ran:?}"
    );
}

#[test]
fn small_fills_over_a_full_volume_of_small_objects_all_publish() {
    let ran = run(FULL, SMALL, 48, |_| SMALL);
    assert_eq!(
        (ran.ended.published, refused(&ran)),
        (48, (0, 0, 0, 0)),
        "{ran:?}"
    );
}

#[test]
fn large_fills_over_a_full_volume_of_large_objects_all_publish() {
    let ran = run(FULL, LARGE, 48, |_| LARGE);
    assert_eq!(
        (ran.ended.published, refused(&ran)),
        (48, (0, 0, 0, 0)),
        "{ran:?}"
    );
}

#[test]
fn nine_small_fills_to_one_large_over_small_objects_refuse_no_large_fill() {
    let large = |n: u32| n % 10 == 9;
    let ran = run(FULL, SMALL, 400, |n| if large(n) { LARGE } else { SMALL });
    let large_refused: Vec<_> = (ran.ended.unpublished.iter())
        .filter(|n| large(**n))
        .collect();
    assert!(large_refused.is_empty(), "{ran:?}");
    assert_eq!(
        (ran.ended.published, refused(&ran)),
        (400, (0, 0, 0, 0)),
        "{ran:?}"
    );
}

fn nine_to_one(n: u32) -> usize {
    if n % 10 == 9 { LARGE } else { SMALL }
}

#[test]
fn nine_small_fills_to_one_large_over_a_volume_of_small_and_large_objects_all_publish() {
    let turnover = (TWO_VOLUMES * 10 / (9 * SMALL + LARGE)) as u32;
    let ran = run_over(FULL, turnover, nine_to_one, 400, nine_to_one);
    assert_eq!(
        (ran.ended.published, refused(&ran)),
        (400, (0, 0, 0, 0)),
        "{ran:?}"
    );
}

#[test]
fn largest_objects_meet_retired_pressure_under_one_charge_and_none_under_two_charges_and_one_unit()
{
    let one = Sizes {
        retired: (1, 0),
        ..FULL
    };
    let ran = run(one, LARGE, 48, |_| LARGE);
    assert!(
        ran.waited > 0 && (ran.ended.published, refused(&ran)) == (48, (0, 0, 0, 0)),
        "under one charge a retired victim is the whole allowance, so fills wait for its return and \
         publish behind it: {ran:?}"
    );
    let ran = run(FULL, LARGE, 48, |_| LARGE);
    assert_eq!(
        (ran.ended.published, refused(&ran), ran.waited),
        (48, (0, 0, 0, 0), 0),
        "{ran:?}"
    );
}

fn idle_calls(rounds: u32) -> (u32, Vec<usize>) {
    let mut seen = (0, Vec::new());
    scene_sized(0x5EED_F011, slot_zero, &[], FULL, |mut scene| {
        scene.open(1);
        let calls = |scene: &Scene<'_, '_>| {
            let report = scene.owner.as_ref().expect("an owner stands").report();
            report.maintained + report.maintenance_refused
        };
        for _ in 0..rounds {
            let before = calls(&scene);
            scene.round();
            let made = calls(&scene) - before;
            assert!(made <= 1, "one maintenance call a turn at the most");
            if made == 1 {
                let owner = scene.owner.as_ref().expect("an owner stands");
                seen.0 += 1;
                seen.1.push(owner.maintain_spent().0);
            }
        }
        scene.drain();
    });
    seen
}

#[test]
fn a_turn_with_no_fill_makes_one_call_each_rest_interval_of_nineteen_steps() {
    let (calls, steps) = idle_calls(5_000);
    assert_eq!(
        calls, 500,
        "an owner at rest makes one maintenance call each tenth round"
    );
    assert!(
        steps.iter().all(|spent| *spent == 19),
        "a call on a volume at its watermarks spends 19 steps: {steps:?}"
    );
}
