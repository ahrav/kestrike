//! A withdrawal on a live volume: new fills, a granted lease and a fill in flight.
//!
//! "Fill admission withdrew for the rest of the attach; lookups and granted read rights keep
//! working, except that a slot carrying the recovered-origin marker grants only while the word reads `Live`.
//! Withheld"
//!
//! The scenario holds one published object under a lease and one fill reserved, with the first four of its
//! twenty-four payload bytes received and no write submitted, on a `Live` volume, then calls `Storage::withdraw`
//! with the serving authority left as the fixture attached it. After the call the in-flight fill receives the
//! rest of its payload, the record's one write is submitted and reaches its terminal as written, and the fill is
//! ready. A reservation of a new key refuses `FillReserveError::Closed`, the leased slot's word is unchanged and
//! the lease reads its exact bytes, a reader registered after the call looks the object up and reads the same
//! bytes through its new lease, and the in-flight fill publishes and reads back its bytes. The counterpart runs
//! the same steps without the withdrawal: the new key's reservation is admitted.

use super::super::lookup_tests::lookup;
use super::super::publication_tests::{DEADLINE, publish, reserved};
use super::super::publish_tests::{RETRIES, TRIES, budget, key};
use super::super::readiness::State;
use super::super::volume_fixture::{Device, ample_io, arena_with};
use super::super::writable::FillReserveError;
use super::journal_tests::storage_with;

/// The payload of the object under `key(n)` with a body of twenty `n` bytes, the key's first four bytes and then
/// the body, which is what a read of the object returns.
fn stored(n: u8) -> Vec<u8> {
    [&key(n)[..4], &[n; 20]].concat()
}

/// The check: after `withdraw` a new fill refuses `Closed`, the lease keeps its right, and the fill in flight
/// receives the rest of its payload, has its write end as written and publishes.
#[test]
fn withdrawal_refuses_a_new_fill_closed_and_keeps_the_lease_and_the_in_flight_fill() {
    let storage = storage_with(|_| {});
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
    let lease = publish(&storage, &mut dev, &key(1), &[1; 20]).unwrap();
    storage
        .service_fills(crate::index::ShardIndex(0), 4, &mut budget())
        .unwrap();
    let submitted = dev.volume.report().writes_submitted;
    let mut in_flight = reserved(&storage, &key(2), &[2; 20]).unwrap();
    assert_eq!(
        in_flight.receive(&mut dev.volume, &stored(2)[..4], &mut ample_io()),
        Ok(4)
    );
    assert_eq!(
        dev.volume.report().writes_submitted,
        submitted,
        "premise: the fill's first four bytes submit no write"
    );
    let slot = lease.id().slot_index();
    let word = storage.live_pool().unwrap().word(slot);
    assert_eq!(
        dev.volume.readiness(),
        State::Live,
        "premise: the volume is Live before the withdrawal"
    );

    assert_eq!(
        storage.withdraw(),
        State::Withheld,
        "premise: the withdrawal moves the word to Withheld"
    );
    assert_eq!(dev.volume.readiness(), State::Withheld);

    dev.fill(&mut in_flight, &stored(2)[4..]);
    assert_eq!(
        dev.volume.report().writes_submitted,
        submitted + 1,
        "the record's one write was submitted after the withdrawal"
    );
    assert!(
        in_flight.is_ready(&dev.volume),
        "the write submitted after the withdrawal ended as written"
    );
    assert_eq!(
        reserved(&storage, &key(3), &[3; 8]).err(),
        Some(FillReserveError::Closed),
        "fill admission withdrew for the rest of the attach"
    );
    assert_eq!(
        storage.live_pool().unwrap().word(slot),
        word,
        "the withdrawal changes no count of the leased slot"
    );
    assert_eq!(
        dev.read(&lease),
        stored(1),
        "a granted read right keeps working"
    );
    let mut reader = storage.register().unwrap();
    let found = lookup(&mut reader, &key(1), RETRIES)
        .expect("a lookup of a published key keeps working after the withdrawal");
    assert_eq!(
        dev.read(&found),
        stored(1),
        "a lease granted after the withdrawal reads the object"
    );
    drop(found);
    let second = in_flight
        .publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())
        .expect("an in-flight fill keeps its reservation across the withdrawal");
    assert_eq!(dev.read(&second), stored(2));
    // The fixture holds two fill records; fill service frees the records of the refused attempt and of the
    // published fill, so the next attempt begins and meets the reservation's own refusal.
    storage
        .service_fills(crate::index::ShardIndex(0), 4, &mut budget())
        .unwrap();
    assert_eq!(
        reserved(&storage, &key(5), &[5; 8]).err(),
        Some(FillReserveError::Closed),
        "the in-flight fill's publication reopens nothing"
    );

    drop((lease, second));
    let _ = dev.volume.close();
    assert_eq!(dev.volume.readiness(), State::Closed);
    assert_eq!(storage.withdraw(), State::Closed);
}

/// The counterpart without the withdrawal: the same lease and in-flight fill, which receives the rest of its
/// payload where the withdrawal would stand, and the new key's reservation is admitted.
#[test]
fn without_a_withdrawal_the_live_volume_admits_the_new_fill() {
    let storage = storage_with(|_| {});
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
    let lease = publish(&storage, &mut dev, &key(1), &[1; 20]).unwrap();
    storage
        .service_fills(crate::index::ShardIndex(0), 4, &mut budget())
        .unwrap();
    let mut in_flight = reserved(&storage, &key(2), &[2; 20]).unwrap();
    assert_eq!(
        in_flight.receive(&mut dev.volume, &stored(2)[..4], &mut ample_io()),
        Ok(4)
    );
    assert_eq!(dev.volume.readiness(), State::Live);
    dev.fill(&mut in_flight, &stored(2)[4..]);

    let admitted = reserved(&storage, &key(3), &[3; 8]);
    assert!(
        admitted.is_ok(),
        "a Live volume admits a new fill: {:?}",
        admitted.as_ref().err()
    );
    drop(admitted);
    assert_eq!(dev.read(&lease), stored(1));
    let second = in_flight
        .publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())
        .expect("the in-flight fill publishes");
    assert_eq!(dev.read(&second), stored(2));
    assert_eq!(dev.volume.readiness(), State::Live);
    drop((lease, second));
}
