//! `Observation::undecoded` lists the key and `CodecError` for each lookup that fails to decode.

use crate::failover::loss::{Health, Receipt};
use crate::failover::reconcile::StandbyGate;
use crate::failover::reconcile_tests::unnamed;
use crate::failover::records::{CodecError, Record, VolumeId, VolumeRecord};
use crate::failover::sim::layout;
use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
use crate::failover::zone_loop::observe::UndecodedLookups;
use crate::failover::zone_loop::sources::Unreachable;
use crate::storage::store::Key;
use crate::storage::store::sim::Arm;

use super::loss::overwrite;
use super::observe::{Fixture, S, START, condition, error, id, reconciler, volume};
use super::survey::{roomy_fixture, surveyed};

const SHORT: [u8; 8] = [0xff; 8];
const NAMED: usize = 3;

fn orphan(number: u8) -> VolumeId {
    VolumeId::new(&format!("vol-e{number}")).unwrap()
}

/// The fixture's shard records name other volumes, so the loop looks up `volume`'s record.
fn list_impaired(fixture: &mut Fixture, volume: VolumeId) {
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    fixture.world.volume(volume, impaired);
}

/// Bytes `4..6` encode the record format in big-endian order.
fn unread_format(volume: VolumeId) -> Vec<u8> {
    let mut bytes = unnamed(volume, layout()).encode();
    bytes[4..6].copy_from_slice(&u16::MAX.to_be_bytes());
    bytes
}

fn refusal<R: Record>(bytes: &[u8]) -> CodecError {
    R::decode(bytes).err().unwrap()
}

fn changes(
    fixture: &mut Fixture,
    held: &mut UndecodedLookups,
    step: u64,
) -> Vec<(Key, CodecError)> {
    let survey = surveyed(fixture, START + step * 10 * S);
    held.changes(survey.observation(), NAMED)
}

/// The count of unnamed volumes reads the orphans on a call with no loss in view, and the lookup reads them beside
/// shard 2's lost volume. Orphan 2 distinguishes a missing record from a decode failure.
#[test]
fn a_volume_record_that_does_not_decode_is_listed_by_the_count_and_by_the_lookup() {
    let mut fixture = roomy_fixture(6, 2);
    let unread = unread_format(orphan(3));
    let expected = [
        (Key::Volume(orphan(1)), refusal::<VolumeRecord>(&SHORT)),
        (Key::Volume(orphan(3)), refusal::<VolumeRecord>(&unread)),
    ];
    assert_eq!(
        expected.map(|(_, error)| error),
        [CodecError::Length, CodecError::Version]
    );
    overwrite(&fixture.store, Key::Volume(orphan(1)), SHORT.to_vec());
    overwrite(&fixture.store, Key::Volume(orphan(3)), unread);
    for number in 1..=3 {
        list_impaired(&mut fixture, orphan(number));
    }
    let counted = surveyed(&mut fixture, START);
    assert_eq!(counted.observation().undecoded, expected, "the count");
    fixture.world.volume(volume(2), error());
    let looked_up = surveyed(&mut fixture, START + 10 * S);
    assert_eq!(looked_up.observation().undecoded, expected, "the lookup");
}

/// When the directory omits shard 1, `undecoded` lists its receipt error before the error for `orphan(1)`, and
/// `changes` returns the two in key order, the volume before the receipt.
#[test]
fn an_omitted_issuer_s_receipt_that_does_not_decode_is_listed_ahead_of_the_volumes() {
    let mut fixture = roomy_fixture(6, 2);
    let gate = StandbyGate::qualified();
    let evidence = (volume(1), Health::Lost);
    reconciler(&fixture.store)
        .replacement(&gate, id(1), evidence, 0, layout())
        .unwrap();
    fixture.world.volume(volume(2), error());
    for step in 0..10 {
        surveyed(&mut fixture, START + step * 10 * S);
    }
    let mut reduced = fixture.listing.clone().unwrap();
    reduced.shards.retain(|entry| entry.shard == id(2));
    reduced.version += 1;
    fixture.listing = Some(reduced);
    overwrite(&fixture.store, Key::Replacement(id(1)), SHORT.to_vec());
    overwrite(&fixture.store, Key::Volume(orphan(1)), SHORT.to_vec());
    list_impaired(&mut fixture, orphan(1));
    let survey = surveyed(&mut fixture, START + 100 * S);
    let expected = [
        (Key::Replacement(id(1)), refusal::<Receipt>(&SHORT)),
        (Key::Volume(orphan(1)), refusal::<VolumeRecord>(&SHORT)),
    ];
    assert_eq!(survey.observation().undecoded, expected);
    let mut held = UndecodedLookups::default();
    let in_key_order = [expected[1], expected[0]];
    assert_eq!(held.changes(survey.observation(), 1), in_key_order);
    assert_eq!(held.changes(survey.observation(), 1), in_key_order[1..]);
}

/// For unchanged errors, `changes` returns the remaining records in key order and retains the first `NAMED` of
/// them.
#[test]
fn each_call_returns_the_records_behind_the_three_that_the_call_before_it_named() {
    let mut fixture = roomy_fixture(6, 2);
    let mut held = UndecodedLookups::default();
    for number in [4, 2, 7, 1, 6, 3, 5] {
        overwrite(&fixture.store, Key::Volume(orphan(number)), SHORT.to_vec());
        list_impaired(&mut fixture, orphan(number));
    }
    let all: Vec<_> = (1..=7)
        .map(|number| (Key::Volume(orphan(number)), CodecError::Length))
        .collect();
    let returned: Vec<_> = (0..4)
        .map(|step| changes(&mut fixture, &mut held, step))
        .collect();
    let expected = [&all[..], &all[3..], &all[6..], &[][..]].map(<[_]>::to_vec);
    assert_eq!(returned, expected);
}

#[test]
fn a_record_behind_the_named_three_that_decodes_by_the_next_call_is_not_returned() {
    let mut fixture = roomy_fixture(6, 2);
    let mut held = UndecodedLookups::default();
    for number in 1..=4 {
        overwrite(&fixture.store, Key::Volume(orphan(number)), SHORT.to_vec());
        list_impaired(&mut fixture, orphan(number));
    }
    assert_eq!(changes(&mut fixture, &mut held, 0).len(), 4);
    let decodable = unnamed(orphan(4), layout()).encode();
    overwrite(&fixture.store, Key::Volume(orphan(4)), decodable);
    assert_eq!(changes(&mut fixture, &mut held, 1), []);
}

#[test]
fn a_record_that_stands_is_returned_once_and_again_when_its_error_changes() {
    let mut fixture = roomy_fixture(6, 2);
    let mut held = UndecodedLookups::default();
    let key = Key::Volume(orphan(1));
    overwrite(&fixture.store, key, SHORT.to_vec());
    list_impaired(&mut fixture, orphan(1));
    let returned: Vec<_> = (0..6)
        .map(|step| changes(&mut fixture, &mut held, step))
        .collect();
    let mut expected = vec![Vec::new(); 6];
    expected[0] = vec![(key, CodecError::Length)];
    assert_eq!(returned, expected);
    overwrite(&fixture.store, key, unread_format(orphan(1)));
    let again = [(key, CodecError::Version)];
    assert_eq!(changes(&mut fixture, &mut held, 6), again);
    assert_eq!(changes(&mut fixture, &mut held, 7), []);
}

/// A successful decode in a complete survey clears the remembered failure, so `changes` reports the same key and
/// error if the failure recurs.
#[test]
fn a_record_that_decodes_and_then_fails_again_is_returned_twice() {
    let mut fixture = roomy_fixture(6, 2);
    let mut held = UndecodedLookups::default();
    let key = Key::Volume(orphan(1));
    let failed = [(key, CodecError::Length)];
    overwrite(&fixture.store, key, SHORT.to_vec());
    list_impaired(&mut fixture, orphan(1));
    assert_eq!(changes(&mut fixture, &mut held, 0), failed);
    let decodable = unnamed(orphan(1), layout()).encode();
    overwrite(&fixture.store, key, decodable);
    let survey = surveyed(&mut fixture, START + 10 * S);
    let observation = survey.observation();
    assert!(observation.complete.store && observation.complete.volumes);
    assert_eq!(held.changes(observation, NAMED), []);
    overwrite(&fixture.store, key, SHORT.to_vec());
    assert_eq!(changes(&mut fixture, &mut held, 2), failed);
    assert_eq!(changes(&mut fixture, &mut held, 3), []);
}

/// A survey that stops at the directory and a survey with an unavailable lookup both leave
/// `Observation::undecoded` empty and mark the store source incomplete. `changes` returns nothing for the
/// surveys that read the same bytes afterward.
#[test]
fn a_tick_that_ends_at_the_directory_or_leaves_the_lookup_unanswered_keeps_the_record() {
    let mut fixture = roomy_fixture(6, 2);
    let mut held = UndecodedLookups::default();
    let key = Key::Volume(orphan(1));
    overwrite(&fixture.store, key, SHORT.to_vec());
    list_impaired(&mut fixture, orphan(1));
    let failed = [(key, CodecError::Length)];
    assert_eq!(changes(&mut fixture, &mut held, 0), failed);
    let unread = (fixture.zone).observe(Err(Unreachable), &mut fixture.world, START + 10 * S);
    assert!(unread.zone.is_err() && unread.undecoded.is_empty());
    assert_eq!(held.changes(&unread, NAMED), []);
    assert_eq!(changes(&mut fixture, &mut held, 2), []);
    // The census read and three reads for each of the two shards pass; the eighth read is the lookup.
    for _ in 0..7 {
        fixture.store.schedule(Arm::Pass);
    }
    fixture.store.schedule(Arm::Unavailable);
    let survey = surveyed(&mut fixture, START + 30 * S);
    let observation = survey.observation();
    assert!(!observation.complete.store && observation.undecoded.is_empty());
    assert_eq!(held.changes(observation, NAMED), []);
    assert_eq!(changes(&mut fixture, &mut held, 4), []);
}
