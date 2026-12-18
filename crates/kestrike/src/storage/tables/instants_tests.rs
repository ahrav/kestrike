//! With distinct readings, [`step`] returns the index of the first dense member even across a pause within the
//! dense stretch. When `share` ticks produce one reading, the index may differ from that boundary by up to `share`
//! members.

use std::sync::atomic::Ordering;

use super::super::super::allocation::AllocationId;
use super::super::super::extent::ExtentLocator;
use super::super::super::owner::Storage;
use super::super::super::policy::{POLICY_NONE, PolicySlot, check_domain};
use super::super::super::portable::PortableExpiry;
use super::super::super::reserve::Restored;
use super::super::super::seeded::SplitMix64;
use super::super::super::test_platform::TestPlatform;
use super::super::lanes::tests::{Plant, SLOTS, parallel, storage};
use super::step;

const BASE: u64 = 1_700_000_000_000_000_000;
const TICK: u64 = 1_000;

fn thinned(rng: &mut SplitMix64, survivors: usize, dense: usize) -> Vec<(u64, u32)> {
    let mut instant = BASE;
    let mut members = Vec::with_capacity(survivors + dense);
    for slot in 0..survivors + dense {
        instant += match slot <= survivors {
            true => TICK * (5 + rng.below(56)),
            false => TICK,
        };
        members.push((instant, slot as u32));
    }
    members
}

fn shared(members: &[(u64, u32)], share: u64) -> Vec<(u64, u32)> {
    let width = TICK * share;
    (members.iter())
        .map(|&(instant, slot)| ((instant - BASE) / width * width, slot))
        .collect()
}

#[test]
fn the_step_is_the_oldest_member_of_the_dense_stretch() {
    for seed in 0..16 {
        let members = thinned(&mut SplitMix64::new(seed), 3_000, 1_000);
        assert_eq!(step(&members), 3_000, "seed {seed}");
    }
}

/// When `share` ticks produce one reading, the test allows `step` to differ from the dense stretch's start by at
/// most `share` members.
#[test]
fn shared_readings_place_the_step_within_one_reading() {
    for share in [2, 16, 64] {
        let members = shared(&thinned(&mut SplitMix64::new(3), 3_000, 4_000), share);
        let found = step(&members);
        assert!(
            found.abs_diff(3_000) <= share as usize,
            "share {share}: {found}"
        );
    }
}

/// A pause of 5,000 ticks between two publications of the dense stretch leaves the step at the survivors' edge.
/// `step` returns 0 for the dense stretch alone, which includes the same pause.
#[test]
fn a_pause_inside_the_dense_stretch_is_no_step() {
    let mut members = thinned(&mut SplitMix64::new(5), 3_000, 2_000);
    for member in &mut members[4_000..] {
        member.0 += 5_000 * TICK;
    }
    assert_eq!(step(&members), 3_000);
    assert_eq!(step(&members[3_000..]), 0);
}

#[test]
fn a_domain_of_one_density_one_instant_or_under_three_stretches_has_no_step() {
    let dense: Vec<(u64, u32)> = (0..4_000)
        .map(|slot| (BASE + TICK * slot, slot as u32))
        .collect();
    assert_eq!(step(&dense), 0);
    let level: Vec<(u64, u32)> = (0..4_000).map(|slot| (BASE, slot)).collect();
    assert_eq!(step(&level), 0);
    let short = thinned(&mut SplitMix64::new(7), 300, 211);
    assert_eq!(step(&short), 0);
}

#[test]
fn a_dense_stretch_of_under_one_member_in_32_is_no_step() {
    let short = thinned(&mut SplitMix64::new(9), 12_000, 380);
    assert_eq!(step(&short), 0);
    let long = thinned(&mut SplitMix64::new(9), 12_000, 400);
    assert_eq!(step(&long), 12_000);
}

fn restored(rng: &mut SplitMix64, members: &[(u64, u32)]) -> Vec<Restored> {
    let mut slots: Vec<usize> = (0..SLOTS).collect();
    for at in (1..slots.len()).rev() {
        slots.swap(at, rng.below(at as u64 + 1) as usize);
    }
    (members.iter().zip(slots))
        .map(|(&(instant, member), slot)| {
            let mut key = [0; 32];
            key[..4].copy_from_slice(&member.to_le_bytes());
            let lifetime_ms = 1 + rng.below(1000) as u32;
            Restored {
                id: AllocationId::of_record_tag((slot as u64) << 32 | 1),
                session: (1 << 32) | 2,
                version: 0,
                key,
                fingerprint: rng.next_u64(),
                expiry: PortableExpiry {
                    deadline_ns: instant + u64::from(lifetime_ms) * 1_000_000,
                    lifetime_ms,
                },
                expires_at_s: 100,
                locator: ExtentLocator::new(slot as u64, 1).unwrap().ending_at(4096),
                tail: 0,
            }
        })
        .collect()
}

fn queue(storage: &Storage<TestPlatform>) -> (Vec<u32>, u32) {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let nodes = tables.queue().nodes();
    check_domain(&nodes, tables.domain, |_| true);
    let (mut slots, mut at) = (Vec::new(), tables.domain.tail);
    while at != POLICY_NONE {
        slots.push(at);
        at = live.records()[at as usize].prev();
    }
    let hand = tables.domain.hand;
    access.release();
    (slots, hand)
}

#[test]
fn a_restored_domain_links_by_instant_and_rests_the_hand_at_the_step() {
    let mut rng = SplitMix64::new(11);
    let members = thinned(&mut rng, 500, 400);
    let bindings = restored(&mut rng, &members);
    let storage = storage(SLOTS);
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    parallel(&mut tables, live, &bindings, 4, Plant::None);
    let by_slot =
        (bindings.windows(2)).all(|pair| pair[0].id.slot_index() < pair[1].id.slot_index());
    assert!(!by_slot, "the bindings' slots stand out of instant order");
    assert_eq!(tables.order_restored(), 500);
    access.release();
    let (slots, hand) = queue(&storage);
    let expected: Vec<u32> = (bindings.iter())
        .map(|binding| binding.id.slot_index() as u32)
        .collect();
    assert_eq!(slots, expected);
    assert_eq!(hand, expected[500]);
    assert_eq!(live.eligible.load(Ordering::Relaxed), 900);
}

/// When all bindings share one instant, `Tables::order_restored` preserves the fold's links and hand.
#[test]
fn a_restored_domain_of_one_instant_keeps_the_folds_links() {
    let mut rng = SplitMix64::new(13);
    let level: Vec<(u64, u32)> = (0..900).map(|member| (BASE, member)).collect();
    let bindings = restored(&mut rng, &level);
    let storage = storage(SLOTS);
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    parallel(&mut tables, live, &bindings, 4, Plant::None);
    access.release();
    let folded = queue(&storage);
    let mut access = live.lock().unwrap();
    assert_eq!(access.tables().order_restored(), 0);
    access.release();
    assert_eq!(queue(&storage), folded);
    assert_eq!(folded.1, POLICY_NONE);
}
