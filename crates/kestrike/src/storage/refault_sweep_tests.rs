//! The hand's return to the tail behind four victims a member, which waits for requests that ask for the
//! sweep's victims, through the public storage surface and the eviction step.
//!
//! Each case stands nine members at every selection: key 0, read once and so the tail whose mark the first
//! selection clears, and eight unread keys above it, one of them published in the round. A round publishes one
//! key no round named before and evicts once. The hand takes key `r` in round `r`: rounds 1 to 8 take the keys
//! that stood when the sweep began, which it does not count, round 9 takes the first key bound since, and round
//! 44 the 36th, four for each of the nine members. A hand that returns to the tail does so at its next
//! candidate, in round 45, and takes key 0 there, unread since round 1. A hand that keeps SIEVE's order takes
//! key 45 and never comes to key 0, since each round's victim is unread and the hand's distance from the head
//! stands.

use std::collections::BTreeMap;

use super::evict::Commit;
use super::evict_tests::{drain, generous, ready};
use super::lookup::LookupError;
use super::lookup_tests::{lookup, publish};
use super::publish_tests::RETRIES;
use crate::index::Key;

/// Sixteen slots give a table of four marks, so the mark of a round's victim stands at the round's end.
const SLOTS: usize = 16;
/// The members ahead of the first round.
const MEMBERS: u32 = 8;
const ROUNDS: u32 = 120;

fn key(n: u32) -> Key {
    let mut key = [0u8; 32];
    key[..4].copy_from_slice(&n.to_le_bytes());
    key[31] = 1;
    key
}

/// Runs [`ROUNDS`] rounds and returns the round whose victim was key 0. A round that `asks` names ends with a
/// request for its victim's key, which finds no object.
fn old_key_s_round(asks: impl Fn(u32) -> bool) -> Option<u32> {
    let storage = ready(SLOTS);
    let mut reader = storage.register().unwrap();
    let mut keys = BTreeMap::new();
    let bind = |keys: &mut BTreeMap<usize, u32>, n: u32| {
        let id = publish(&storage, key(n), u64::MAX, &[7; 24]);
        keys.insert(id.slot_index(), n);
    };
    (0..MEMBERS).for_each(|n| bind(&mut keys, n));
    drop(lookup(&mut reader, &key(0), RETRIES).unwrap());
    let mut gone = None;
    for round in 1..=ROUNDS {
        bind(&mut keys, MEMBERS + round - 1);
        let report = storage.evict_step(&mut generous(), |_, _| true).unwrap();
        let Some(Commit::Evicted { victim, .. }) = report.commit else {
            panic!("round {round} took no victim: {report:?}");
        };
        let taken = keys.remove(&victim.slot_index()).unwrap();
        drain(&storage);
        if taken == 0 {
            gone = Some(round);
        }
        if asks(round) {
            let asked = lookup(&mut reader, &key(taken), RETRIES);
            assert!(
                matches!(asked, Err(LookupError::Missing)),
                "round {round}: the victim's key is gone"
            );
        }
    }
    gone
}

#[test]
fn a_sweep_whose_victims_no_request_asks_for_keeps_sieve_s_order_past_four_victims_a_member() {
    assert_eq!(
        old_key_s_round(|_| false),
        None,
        "no request asked for a victim, so the hand never returns to the tail and key 0 stands"
    );
}

#[test]
fn a_sweep_whose_victims_requests_ask_for_returns_to_the_tail_behind_four_victims_a_member() {
    assert_eq!(
        old_key_s_round(|_| true),
        Some(45),
        "each round's request asked for its victim, so the hand returns behind the 36th counted victim"
    );
}

#[test]
fn one_ask_answers_24_victims_of_a_sweep_and_two_answer_36() {
    assert_eq!(
        old_key_s_round(|round| round == 9),
        None,
        "one ask answers 24 victims, and the sweep counts 36 ahead of its return"
    );
    assert_eq!(
        old_key_s_round(|round| round == 9 || round == 10),
        Some(45),
        "two asks answer 48 victims"
    );
}
