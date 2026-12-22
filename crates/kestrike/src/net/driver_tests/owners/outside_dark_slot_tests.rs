//! These tests compare get and fill outcomes under [`Form::Standing`] and [`Form::Rerouted`] while slot 1's owner is down.
//!
//! Each history uses two slots with one endpoint each. The caller gets each key in turn and fills it if the get returns `Missing`. Under [`Form::Rerouted`], [`Plant::NextSlot`] routes slot 1's keys to slot 0's owner when the policy record marks slot 1's endpoint down.

use std::collections::BTreeSet;

use super::{Owners, SHARDS, down, owners, put_of, two_slots};
use crate::net::driver::{Outcome, Request, Terminal};
use crate::net::driver_tests::{OPEN_US, PASS_OVER_DOWN, Plant, ROUND_US, plant};
use crate::net::owner_tests::key;
use crate::storage::owner_fixture::{TestPlatform, set_clock};
use crate::storage::{CacheVersion, Storage};

/// Each get and each fill receives its own `WAIT_US` timeout at submission.
const WAIT_US: u64 = 20_000;

/// The caller makes `PASSES` passes over every key while slot 1's owner is down.
const PASSES: usize = 4;

const TRIAL_US: u64 = 40 * OPEN_US;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Standing,
    Rerouted,
    PlantAlone,
    PassOverAlone,
}

struct PassOver;

impl Drop for PassOver {
    fn drop(&mut self) {
        PASS_OVER_DOWN.set(None);
    }
}

/// Each `Tally` aggregates get and fill outcomes for one slot during one phase of a history.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Tally {
    gets: u32,
    complete: u32,
    missing: u32,
    expired: u32,
    unavailable: u32,
    failed: u32,
    gets_ended_by_endpoint_0: u32,
    gets_ended_by_endpoint_1: u32,
    get_wait_sum_us: u64,
    fills: u32,
    published: u32,
    published_by_endpoint_0: u32,
}

/// The test keys map to slot 0 for even first bytes and slot 1 for odd first bytes.
fn key_of(slot: u8, at: u8) -> [u8; 32] {
    key(100 + 2 * at + slot)
}

fn body(key: [u8; 32]) -> [u8; 300] {
    [key[0]; 300]
}

fn ended(scene: &mut Owners<'_>, key: [u8; 32], request: Request, bytes: &[u8]) -> Terminal {
    let id = scene.submit(key, request, bytes, WAIT_US);
    scene.end(id, WAIT_US / ROUND_US + 8)
}

fn ask(scene: &mut Owners<'_>, key: [u8; 32], tally: &mut Tally) -> Terminal {
    let asked_us = scene.now();
    let got = ended(scene, key, Request::Get, &[]);
    tally.gets += 1;
    tally.get_wait_sum_us += got.decided_us - asked_us;
    match got.outcome {
        Outcome::Complete => tally.complete += 1,
        Outcome::Missing => tally.missing += 1,
        Outcome::Expired => tally.expired += 1,
        Outcome::OwnerUnavailable => tally.unavailable += 1,
        Outcome::Failed => tally.failed += 1,
        other => panic!("a get ended {other:?}"),
    }
    tally.gets_ended_by_endpoint_0 += u32::from(got.endpoint == Some(0));
    tally.gets_ended_by_endpoint_1 += u32::from(got.endpoint == Some(1));
    if got.outcome == Outcome::Missing {
        let bytes = body(key);
        let put = ended(scene, key, put_of(1, &bytes), &bytes);
        tally.fills += 1;
        if put.outcome == Outcome::Published {
            tally.published += 1;
            tally.published_by_endpoint_0 += u32::from(put.endpoint == Some(0));
        }
    }
    got
}

fn start(form: Form) -> (Option<impl Sized>, PassOver) {
    let planted = matches!(form, Form::Rerouted | Form::PlantAlone).then(|| plant(Plant::NextSlot));
    PASS_OVER_DOWN.set(matches!(form, Form::Rerouted | Form::PassOverAlone).then_some(TRIAL_US));
    (planted, PassOver)
}

fn both_serve<'m>(scene: &mut Owners<'m>) -> &'m Storage<TestPlatform> {
    let first = scene.homes.last().expect("a spare storage").0;
    scene.launch(0, (SHARDS[0], 1, 0));
    scene.launch(1, (SHARDS[1], 1, 0));
    scene.until(4_000, "both owners serve", |scene| {
        scene.serves(0) && scene.serves(1)
    });
    first
}

fn darken(scene: &mut Owners<'_>) -> u64 {
    scene.kill(1);
    let stopped_us = scene.now();
    let shown = scene.submit(key_of(1, 20), Request::Get, &[], 2_000);
    let shown = scene.end(shown, 40);
    assert_eq!(
        (shown.outcome, shown.endpoint),
        (Outcome::Expired, None),
        "premise: a get sent to the stopped owner ends at its deadline"
    );
    scene.until(
        8 * OPEN_US / ROUND_US,
        "the stopped owner's record reads down",
        |scene| down(scene, 1).is_some() && scene.driver.record_of(1).failed > 0,
    );
    let down_us = scene.now() - stopped_us;
    let trial = scene.submit(key_of(1, 20), Request::Get, &[], 2_000);
    let trial = scene.end(trial, 40);
    assert_eq!(
        (trial.outcome, trial.endpoint),
        (Outcome::Expired, None),
        "premise: the first get behind the record's fall is sent to the stopped owner"
    );
    down_us
}

fn relaunch(scene: &mut Owners<'_>) -> u64 {
    let before = scene.driver.session_generation(1);
    let launched_us = scene.now();
    scene.launch(1, (SHARDS[1], 1, 1));
    scene.until(
        40 * OPEN_US / ROUND_US,
        "slot 1's owner serves again",
        |scene| scene.driver.session_generation(1) > before && scene.serves(1),
    );
    scene.now() - launched_us
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Read {
    passes_while_down: [[Tally; 2]; PASSES],
    slot_1_keys_sent_to_endpoint_0: usize,
    stop_to_record_down_us: u64,
    launch_to_session_us: u64,
    slot_1_after_the_return: [Tally; 2],
}

fn history(form: Form, keys: u8) -> Read {
    let _form = start(form);
    let mut read = None;
    owners(0xDA2C_0070, &two_slots(), 2, 3, |mut scene| {
        both_serve(&mut scene);
        for at in 0..keys {
            for slot in 0..2u8 {
                let key = key_of(slot, at);
                let stored = scene.put(key, 1, &body(key));
                assert_eq!(
                    (stored.outcome, stored.endpoint),
                    (Outcome::Published, Some(u32::from(slot))),
                    "premise: each slot's owner publishes its slot's keys"
                );
            }
        }
        let stop_to_record_down_us = darken(&mut scene);
        let mut passes_while_down = [[Tally::default(); 2]; PASSES];
        for pass in &mut passes_while_down {
            for at in 0..keys {
                for slot in 0..2u8 {
                    let key = key_of(slot, at);
                    let got = ask(&mut scene, key, &mut pass[slot as usize]);
                    if got.outcome == Outcome::Complete {
                        assert_eq!(got.bytes(), body(key), "a get read another key's bytes");
                    }
                }
            }
        }
        let of_slot_1: BTreeSet<_> = (0..keys).map(|at| key_of(1, at)).collect();
        let slot_1_keys_sent_to_endpoint_0 = scene.cells[0].keys.intersection(&of_slot_1).count();
        let launch_to_session_us = relaunch(&mut scene);
        let mut slot_1_after_the_return = [Tally::default(); 2];
        for round in &mut slot_1_after_the_return {
            for at in 0..keys {
                ask(&mut scene, key_of(1, at), round);
            }
        }
        read = Some(Read {
            passes_while_down,
            slot_1_keys_sent_to_endpoint_0,
            stop_to_record_down_us,
            launch_to_session_us,
            slot_1_after_the_return,
        });
    });
    read.expect("the history ran")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purge {
    AtTheReturnedOwner,
    AtTheOtherOwner,
}

type Ending = (Outcome, Option<u32>);

fn purged(purge: Purge, lifetime_ms: Option<u32>) -> ([Ending; 5], bool) {
    let _form = start(Form::Rerouted);
    let mut read = None;
    owners(0xDA2C_0071, &two_slots(), 2, 3, |mut scene| {
        let first = both_serve(&mut scene);
        darken(&mut scene);
        let key = key_of(1, 0);
        let bytes = body(key);
        let of = |ended: &Terminal| (ended.outcome, ended.endpoint);
        let asked = Request::Invalidate { low: 1, high: 1 };
        let stored = match lifetime_ms {
            None => put_of(1, &bytes),
            Some(ttl_ms) => Request::Put {
                version: CacheVersion(1),
                metadata_len: 0,
                body_len: bytes.len() as u32,
                ttl_ms,
            },
        };
        let put = ended(&mut scene, key, stored, &bytes);
        let got = ended(&mut scene, key, Request::Get, &[]);
        relaunch(&mut scene);
        let home = ended(&mut scene, key, Request::Get, &[]);
        let mut invalidated = None;
        if purge == Purge::AtTheReturnedOwner {
            invalidated = Some(ended(&mut scene, key, asked, &[]));
        }
        if lifetime_ms.is_some() {
            set_clock(first, &[Some(3_600_000_000_000)]);
        }
        darken(&mut scene);
        if purge == Purge::AtTheOtherOwner {
            invalidated = Some(ended(&mut scene, key, asked, &[]));
        }
        let last = ended(&mut scene, key, Request::Get, &[]);
        let same = last.outcome == Outcome::Complete && last.bytes() == bytes;
        let invalidated = invalidated.expect("the purge was sent");
        read = Some((
            [of(&put), of(&got), of(&home), of(&invalidated), of(&last)],
            same,
        ));
    });
    read.expect("the history ran")
}

fn tally(gets: u32) -> Tally {
    Tally {
        gets,
        ..Tally::default()
    }
}

fn served(gets: u32, endpoint: u32) -> Tally {
    Tally {
        complete: gets,
        gets_ended_by_endpoint_0: if endpoint == 0 { gets } else { 0 },
        gets_ended_by_endpoint_1: if endpoint == 1 { gets } else { 0 },
        get_wait_sum_us: u64::from(gets) * 4 * ROUND_US,
        ..tally(gets)
    }
}

fn filled(gets: u32, endpoint: u32) -> Tally {
    Tally {
        missing: gets,
        gets_ended_by_endpoint_0: if endpoint == 0 { gets } else { 0 },
        gets_ended_by_endpoint_1: if endpoint == 1 { gets } else { 0 },
        get_wait_sum_us: u64::from(gets) * 2 * ROUND_US,
        fills: gets,
        published: gets,
        published_by_endpoint_0: if endpoint == 0 { gets } else { 0 },
        ..tally(gets)
    }
}

fn returned_to_an_empty_pool(read: &Read, keys: u32) {
    assert_eq!(
        read.slot_1_after_the_return,
        [filled(keys, 1), served(keys, 1)],
        "the returned owner's empty pool"
    );
}

fn standing(read: &Read, keys: u32) {
    let expired = Tally {
        expired: keys,
        get_wait_sum_us: u64::from(keys) * WAIT_US,
        ..tally(keys)
    };
    assert_eq!(
        read.slot_1_keys_sent_to_endpoint_0, 0,
        "a frame of the dark slot's key reached the other slot's owner"
    );
    for (at, pass) in read.passes_while_down.iter().enumerate() {
        assert_eq!(*pass, [served(keys, 0), expired], "pass {at}");
    }
    returned_to_an_empty_pool(read, keys);
}

fn rerouted(read: &Read, keys: u32) {
    assert_eq!(
        read.slot_1_keys_sent_to_endpoint_0, keys as usize,
        "the dark slot's keys that reached the other slot's owner"
    );
    for (at, pass) in read.passes_while_down.iter().enumerate() {
        let slot_1 = if at == 0 {
            filled(keys, 0)
        } else {
            served(keys, 0)
        };
        assert_eq!(*pass, [served(keys, 0), slot_1], "pass {at}");
    }
    returned_to_an_empty_pool(read, keys);
}

/// While slot 1's owner is down, [`Form::Standing`] keeps slot 1's gets bound to endpoint 1. Each get expires at its 20 ms deadline, and every get of slot 0's keys completes at endpoint 0.
#[test]
fn a_dark_slot_of_one_endpoint_ends_each_get_at_its_deadline_and_sends_no_frame_elsewhere() {
    let read = history(Form::Standing, 2);
    standing(&read, 2);
    assert_eq!(read.stop_to_record_down_us, 28_200);
    standing(&history(Form::Standing, 6), 6);
}

#[test]
fn the_planted_router_alone_leaves_a_stopped_owners_gets_with_its_standing_session() {
    standing(&history(Form::PlantAlone, 2), 2);
}

#[test]
fn the_pass_over_alone_ends_a_dark_slots_gets_owner_unavailable_in_the_turn_of_their_submit() {
    for keys in [2u8, 6] {
        let read = history(Form::PassOverAlone, keys);
        let keys = u32::from(keys);
        let refused = Tally {
            unavailable: keys,
            ..tally(keys)
        };
        assert_eq!(
            read.slot_1_keys_sent_to_endpoint_0, 0,
            "a frame of the dark slot's key reached the other slot's owner"
        );
        for (at, pass) in read.passes_while_down.iter().enumerate() {
            assert_eq!(*pass, [served(keys, 0), refused], "pass {at}");
        }
        returned_to_an_empty_pool(&read, keys);
    }
}

/// Under [`Form::Rerouted`], endpoint 0 receives frames carrying slot 1's keys while slot 1's owner is down.
#[test]
#[should_panic(expected = "a frame of the dark slot's key reached the other slot's owner")]
fn negative_control_the_reroute_sends_the_dark_slots_keys_to_the_other_slots_owner() {
    standing(&history(Form::Rerouted, 2), 2);
}

/// While slot 1's owner is down, [`Form::Rerouted`] directs fills and gets for slot 1's keys to endpoint 0.
#[test]
fn under_the_reroute_the_next_slots_owner_fills_and_serves_the_dark_slots_keys() {
    rerouted(&history(Form::Rerouted, 2), 2);
}

#[test]
#[should_panic(expected = "the dark slot's keys that reached the other slot's owner")]
fn negative_control_the_standing_router_serves_no_key_of_the_dark_slot() {
    rerouted(&history(Form::Standing, 2), 2);
}

/// Under [`Form::Rerouted`], the two six-key sets compete for eight object slots at endpoint 0.
#[test]
fn under_the_reroute_a_pool_of_eight_slots_serves_neither_slots_six_keys_whole() {
    let read = history(Form::Rerouted, 6);
    assert_eq!(read.slot_1_keys_sent_to_endpoint_0, 6);
    let own = Tally {
        complete: 2,
        missing: 4,
        gets_ended_by_endpoint_0: 6,
        get_wait_sum_us: 16 * ROUND_US,
        fills: 4,
        published: 4,
        published_by_endpoint_0: 4,
        ..tally(6)
    };
    for (at, pass) in read.passes_while_down.iter().enumerate() {
        assert_eq!(*pass, [own, filled(6, 0)], "pass {at}");
    }
    returned_to_an_empty_pool(&read, 6);
}

/// Under [`Form::Rerouted`], an invalidate that endpoint 1 acknowledges leaves the copy at endpoint 0, and a get completes with that copy once slot 1's owner is down again.
#[test]
fn under_the_reroute_a_purge_at_the_returned_owner_leaves_the_other_owners_copy_served() {
    let placed = [
        (Outcome::Published, Some(0)),
        (Outcome::Complete, Some(0)),
        (Outcome::Missing, Some(1)),
    ];
    let (read, same) = purged(Purge::AtTheReturnedOwner, None);
    assert_eq!(read[..3], placed, "the copy at the other owner");
    assert_eq!(
        (read[3], read[4], same),
        (
            (Outcome::Acknowledged, Some(1)),
            (Outcome::Complete, Some(0)),
            true
        ),
        "the purge the returned owner acknowledged, and the next get while it is down again"
    );
    let (read, same) = purged(Purge::AtTheOtherOwner, None);
    assert_eq!(read[..3], placed, "the copy at the other owner");
    assert_eq!(
        (read[3], read[4], same),
        (
            (Outcome::Acknowledged, Some(0)),
            (Outcome::Missing, Some(0)),
            false
        ),
        "the purge the other owner acknowledged, and the next get"
    );
}

#[test]
fn under_the_reroute_a_copy_past_its_lifetime_is_gone_at_the_next_dark_time() {
    let placed = [
        (Outcome::Published, Some(0)),
        (Outcome::Complete, Some(0)),
        (Outcome::Missing, Some(1)),
        (Outcome::Acknowledged, Some(1)),
    ];
    let (read, same) = purged(Purge::AtTheReturnedOwner, Some(1_000));
    assert_eq!(read[..4], placed, "the copy put for a second");
    assert_eq!(
        (read[4], same),
        ((Outcome::Missing, Some(0)), false),
        "a copy an hour past a lifetime of a second"
    );
    let (read, same) = purged(Purge::AtTheReturnedOwner, Some(7_200_000));
    assert_eq!(read[..4], placed, "the copy put for two hours");
    assert_eq!(
        (read[4], same),
        ((Outcome::Complete, Some(0)), true),
        "a copy an hour into a lifetime of two hours"
    );
}

#[test]
fn outside_probe_a_dark_slot_under_each_router() {
    if std::env::var_os("OUTSIDE_DARK_SLOT").is_none() {
        return;
    }
    for keys in [2, 6] {
        for form in [
            Form::Standing,
            Form::PlantAlone,
            Form::PassOverAlone,
            Form::Rerouted,
        ] {
            let read = history(form, keys);
            let head = format!("OUTSIDE_DARK_SLOT keys={keys} form={form:?}");
            println!(
                "{head} stop_to_record_down_us={} launch_to_session_us={} slot_1_keys_sent_to_endpoint_0={}",
                read.stop_to_record_down_us,
                read.launch_to_session_us,
                read.slot_1_keys_sent_to_endpoint_0
            );
            for (at, pass) in read.passes_while_down.iter().enumerate() {
                for (slot, tally) in pass.iter().enumerate() {
                    println!("{head} pass={at} slot={slot} {tally:?}");
                }
            }
            for (at, tally) in read.slot_1_after_the_return.iter().enumerate() {
                println!("{head} after_the_return round={at} slot=1 {tally:?}");
            }
        }
    }
    for purge in [Purge::AtTheReturnedOwner, Purge::AtTheOtherOwner] {
        println!(
            "OUTSIDE_DARK_SLOT purge={purge:?} {:?}",
            purged(purge, None)
        );
    }
    println!(
        "OUTSIDE_DARK_SLOT purge=AtTheReturnedOwner lifetime_ms=1000 {:?}",
        purged(Purge::AtTheReturnedOwner, Some(1_000))
    );
    println!(
        "OUTSIDE_DARK_SLOT purge=AtTheReturnedOwner lifetime_ms=7200000 {:?}",
        purged(Purge::AtTheReturnedOwner, Some(7_200_000))
    );
}
