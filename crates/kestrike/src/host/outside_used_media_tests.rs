//! These tests check which record supplies each key after restart on reused shard media.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;
use crate::failover::records::ROOT_UNITS;

const FIRST: u8 = 0xA1;
const SECOND: u8 = 0xB2;
const LATER: u64 = 7;

fn body(tag: u8, key: u8, version: u64) -> Vec<u8> {
    let mut bytes = vec![tag; 1024];
    bytes[0] = key;
    bytes[1..9].copy_from_slice(&version.to_le_bytes());
    bytes
}

fn lab() -> Config {
    Config {
        endpoint: OWNER.endpoint,
        ..configured()
    }
}

/// `filled` cuts power after the journal reaches rest following the final published PUT.
fn filled(
    plan: &Plan,
    bytes: u64,
    (role, volume): (Role, &Volume),
    (tag, version): (u8, u64),
    keys: &[u8],
) -> Volume {
    let (mut upload, mut done, mut open) = (None, 0_usize, false);
    let (mut rounds, mut cut) = (0_u64, None::<Volume>);
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut.is_some() {
            return;
        }
        rounds += 1;
        if !open {
            let record = volume.shard();
            open = record.checkpoint.is_some() && !record.ancestry.as_slice().is_empty();
            assert!(rounds <= CEILING_ROUNDS + 1_000, "the suffix did not open");
            return;
        }
        if let Some(&key) = keys.get(done) {
            let object = (object_key(key), version);
            let bytes = body(tag, key, version);
            let client = &mut round.clients[0];
            if let (Some(outcome), _) = put(client, &mut upload, object, &bytes, round.now) {
                assert_eq!(outcome, UploadOutcome::Published);
                done += 1;
            }
            return;
        }
        if journal_at_rest(round) {
            round.control.cut(7);
            cut = Some(volume.copied());
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let (_, warm) = tenure(plan, bytes, (role, volume), (1, true), script);
    assert!(
        !warm,
        "a tenure of a record that names no checkpoint loads none"
    );
    cut.expect("the power was cut behind the last PUT")
}

fn read_back(plan: &Plan, bytes: u64, volume: &Volume, keys: &[u8]) -> Vec<(Fetched, Vec<u8>)> {
    let (mut fetch, mut served) = (None, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let Some(&key) = keys.get(served.len()) else {
            round.stop.store(true, Ordering::Relaxed);
            return;
        };
        served.extend(get(
            &mut round.clients[0],
            &mut fetch,
            object_key(key),
            round.now,
        ));
    };
    let (exit, warm) = tenure(plan, bytes, (Role::Restart, volume), (1, true), script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    served
}

fn zero(volume: &Volume, units: std::ops::Range<u64>) {
    let unit = u64::try_from(IO_UNIT).expect("the unit fits");
    let at = |unit_index: u64| usize::try_from(unit_index * unit).expect("the media fits memory");
    volume.media.borrow_mut()[at(units.start)..at(units.end)].fill(0);
}

#[derive(Debug, PartialEq, Eq)]
struct Served {
    own: usize,
    earlier: usize,
    replaced: usize,
}

fn history(clear: impl FnOnce(&Plan, &Volume)) -> Served {
    let second: Vec<u8> = (31..=40).rev().collect();
    history_of(40, &second, clear, false)
}

/// `history_of` returns what the second record serves after restart for keys `1..=first`. The first record publishes those keys at version 0. Between power cuts, `clear` modifies the shared media and the second record publishes `second` at [`LATER`]. When `refused` is true, the second record's first start ends in `Held` and preserves the metadata prefix; its restart performs the writes.
fn history_of(
    first: u8,
    second: &[u8],
    clear: impl FnOnce(&Plan, &Volume),
    refused: bool,
) -> Served {
    let config = lab();
    let plan = planned(&config).expect("the lab configuration plans");
    let bytes = config.volume_bytes;
    let first: Vec<u8> = (1..=first).collect();
    let fresh = Volume::fresh(&plan, bytes);
    let written = filled(&plan, bytes, (Role::Fresh, &fresh), (FIRST, 0), &first);
    clear(&plan, &written);
    let again = Volume {
        media: Rc::clone(&written.media),
        ..Volume::fresh(&plan, bytes)
    };
    let role = if refused {
        let prefix =
            usize::try_from(plan.layout().units).expect("the prefix fits memory") * IO_UNIT;
        let before = again.media.borrow()[..prefix].to_vec();
        let idle = &mut |round: &mut Round<'_, '_>| round.stop.store(true, Ordering::Relaxed);
        let start =
            AssertUnwindSafe(|| tenure(&plan, bytes, (Role::Fresh, &again), (1, true), idle));
        let held = catch_unwind(start).expect_err("the first start over standing roots serves");
        let held = held.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(held.starts_with("the bring-up ended Held"), "{held}");
        assert!(
            again.media.borrow()[..prefix] == before[..],
            "the held start wrote the prefix"
        );
        Role::Restart
    } else {
        Role::Fresh
    };
    let cut = filled(&plan, bytes, (role, &again), (SECOND, LATER), second);
    let served = read_back(&plan, bytes, &cut, &first);
    assert_eq!(served.len(), first.len());
    let mut counts = Served {
        own: 0,
        earlier: 0,
        replaced: 0,
    };
    for (&key, (outcome, bytes)) in first.iter().zip(&served) {
        let stored = second.contains(&key);
        let earlier = *bytes == body(FIRST, key, 0);
        match outcome {
            Fetched::Complete if stored && *bytes == body(SECOND, key, LATER) => counts.own += 1,
            Fetched::Complete if stored && earlier => counts.replaced += 1,
            Fetched::Complete if earlier => counts.earlier += 1,
            Fetched::Missing if !stored => {}
            other => panic!("the GET of key {key} ended {other:?}"),
        }
    }
    counts
}

const OWN_ALONE: Served = Served {
    own: 10,
    earlier: 0,
    replaced: 0,
};

#[test]
fn a_second_record_over_media_zeroed_through_the_prefix_serves_its_own_objects_alone() {
    let served = history(|plan, volume| zero(volume, 0..plan.layout().units));
    assert_eq!(served, OWN_ALONE);
}

#[test]
fn a_second_record_over_media_whose_roots_and_delta_region_were_zeroed_serves_its_own_objects_alone()
 {
    let served = history(|plan, volume| {
        let layout = plan.layout();
        let units = layout.units;
        zero(volume, 0..ROOT_UNITS);
        zero(volume, units - delta_blocks(&layout)..units);
    });
    assert_eq!(served, OWN_ALONE);
}

/// The first format zeros the delta region before its RESET, so replay serves only the ten keys the second record published at [`LATER`].
#[test]
fn a_second_record_over_media_whose_roots_alone_were_zeroed_serves_no_object_of_the_first_record() {
    let served = history(|_, volume| zero(volume, 0..ROOT_UNITS));
    assert_eq!(
        served, OWN_ALONE,
        "the restart served the first record's objects under keys the second record never stored, or in \
         place of objects the second record published at a later version"
    );
}

/// The test clears units `0..256` between records. The first format zeros the delta region before its RESET, so replay serves only keys `11..=60` at [`LATER`].
#[test]
fn a_second_record_over_media_whose_first_megabyte_was_zeroed_serves_its_own_objects_alone() {
    let second: Vec<u8> = (11..=60).rev().collect();
    let megabyte = |plan: &Plan, volume: &Volume| {
        let layout = plan.layout();
        let cleared = 256 - (layout.units - delta_blocks(&layout));
        assert_eq!(
            cleared, 43,
            "the megabyte ends inside the first record's sixty blocks"
        );
        zero(volume, 0..256);
    };
    let served = history_of(60, &second, megabyte, false);
    let own = Served {
        own: 50,
        earlier: 0,
        replaced: 0,
    };
    assert_eq!(served, own);
}

/// On untouched media, the second record's first start ends in `Held` and preserves the metadata prefix. Its restart publishes ten keys, and replay serves only those keys.
#[test]
fn a_second_record_over_untouched_media_is_held_once_and_then_serves_its_own_objects_alone() {
    let second: Vec<u8> = (31..=40).rev().collect();
    let served = history_of(40, &second, |_, _| {}, true);
    assert_eq!(served, OWN_ALONE);
}
