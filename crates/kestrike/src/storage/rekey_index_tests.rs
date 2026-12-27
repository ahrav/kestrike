//! `Storage::rekey_index` installs a key pair only while the readiness reads `Loading` and the index is empty.

use super::owner::{Rekey, Storage};
use super::publish_tests::{TRIES, budget, completed, key, storage_config, storage_from};
use super::readiness::{Event, State};
use super::test_platform::TestPlatform;
use crate::index::{KeyHasher, KeyPair, Prefetch};

fn pair() -> KeyPair {
    KeyPair::new(0x0051_a7ed, 0x0ddb_a110)
}

fn two_shards() -> Storage<TestPlatform> {
    let index = super::publish_tests::index_config(&[4, 4], (1, 1), 1);
    let page = super::publish_tests::PAGE;
    let storage = storage_from(&storage_config(8), &index, TestPlatform::heap(page));
    storage.platform.ticks(&[Some(1)]);
    assert_ne!(storage.index_key_pair(), Some(pair()), "premise");
    assert_eq!(
        storage.capture_key_pair(),
        storage.index_key_pair(),
        "premise"
    );
    assert_eq!(as_reader(&storage), None, "premise");
    storage
}

fn as_reader(storage: &Storage<TestPlatform>) -> Option<KeyPair> {
    use super::owner::READER_CAPTURE;
    READER_CAPTURE.set(true);
    let stated = storage.capture_key_pair();
    READER_CAPTURE.set(false);
    stated
}

fn routes_under(storage: &Storage<TestPlatform>, pair: KeyPair) -> bool {
    let hasher = KeyHasher::keyed(pair);
    let geometry = storage.index_geometry().expect("an indexed storage");
    (0..=u8::MAX)
        .map(key)
        .all(|key| storage.route(&key) == hasher.route_unpaid(&key, geometry, Prefetch::NONE))
}

#[test]
fn a_loading_storage_with_an_empty_index_routes_under_the_installed_pair() {
    let storage = two_shards();
    assert_eq!(storage.readiness.apply(Event::Attach), Ok(State::Loading));
    assert!(!routes_under(&storage, pair()), "premise");
    assert_eq!(storage.rekey_index(pair()), Rekey::Installed);
    assert_eq!(storage.index_key_pair(), Some(pair()));
    assert_eq!(storage.capture_key_pair(), Some(pair()));
    assert_eq!(as_reader(&storage), Some(pair()));
    assert!(routes_under(&storage, pair()));
    assert_eq!(storage.rekey_index(pair()), Rekey::Installed);
    let other = KeyPair::new(3, 4);
    assert_eq!(storage.rekey_index(other), Rekey::Occupied);
    assert_eq!(storage.index_key_pair(), Some(pair()));
}

#[test]
fn a_storage_outside_loading_keeps_the_pair_it_drew() {
    let live = [
        Event::Attach,
        Event::LoadComplete,
        Event::BeginReplay {
            matches: true,
            rows: 0,
        },
    ];
    for (events, state) in [(&live[..0], State::Detached), (&live[..], State::Live)] {
        let storage = two_shards();
        let drawn = storage.index_key_pair().expect("an indexed storage");
        for event in events {
            storage.readiness.apply(*event).expect("a readiness move");
        }
        assert_eq!(storage.readiness.state(), state);
        assert_eq!(storage.rekey_index(pair()), Rekey::NotLoading, "{state:?}");
        assert_eq!(storage.index_key_pair(), Some(drawn), "{state:?}");
        assert_eq!(storage.capture_key_pair(), Some(drawn), "{state:?}");
        assert_eq!(as_reader(&storage), None, "{state:?}");
        assert!(routes_under(&storage, drawn), "{state:?}");
    }
}

#[test]
fn a_loading_storage_whose_index_holds_a_key_keeps_the_pair_it_drew() {
    let storage = two_shards();
    let drawn = storage.index_key_pair().expect("an indexed storage");
    let published = completed(&storage, key(7)).publish(TRIES, &mut budget());
    assert!(published.is_ok(), "premise: the key is visible");
    assert_eq!(storage.readiness.apply(Event::Attach), Ok(State::Loading));
    assert_eq!(storage.rekey_index(pair()), Rekey::Occupied);
    assert_eq!(storage.index_key_pair(), Some(drawn));
}

#[test]
fn a_fill_granted_ahead_of_the_install_is_superseded_and_a_fresh_fill_of_its_key_is_found() {
    use super::FillReserveError;
    use super::attempt_tests::{begin, departed, ready, records};
    use super::fill::Record;
    use super::lookup_tests::lookup;
    use super::publish_tests::RETRIES;
    use super::volume_fixture::{Device, ample_io, arena, settle};
    use super::writable_tests::{admit, next_claim, partition, returned_claim};

    let mut storage = ready(3);
    storage.install_hasher(KeyHasher::with_key_pair(1, 2));
    let storage = storage;
    let k = key(1);
    let drawn = storage.index_key_pair().expect("an indexed storage");
    let geometry = storage.index_geometry().expect("an indexed storage");
    let print = |pair: KeyPair| {
        let route = KeyHasher::keyed(pair).route_unpaid(&k, geometry, Prefetch::NONE);
        route.expect("an enabled shard").fingerprint()
    };
    assert_ne!(print(drawn), print(pair()), "premise: the fingerprints");
    let before = partition(&storage);
    let held = begin(&storage, &k).expect("a grant ahead of the attach");
    let claim = next_claim(&storage, &k);
    assert_eq!(storage.readiness.apply(Event::Attach), Ok(State::Loading));
    assert_eq!(storage.rekey_index(pair()), Rekey::Installed);
    let live = [
        Event::LoadComplete,
        Event::BeginReplay {
            matches: true,
            rows: 0,
        },
    ];
    for event in live {
        storage.readiness.apply(event).expect("a readiness move");
    }
    assert_eq!(storage.readiness.state(), State::Live);

    let admitted = admit(&storage, 4, 20);
    let refused = held.reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget());
    assert_eq!(refused.err(), Some(FillReserveError::Superseded));
    returned_claim(&storage, claim);
    assert_eq!(partition(&storage), before);
    let reserved = |shard| super::publish_tests::report(&storage, shard).reserved;
    assert_eq!(reserved(0), 0);
    assert_eq!(
        records(&storage),
        [departed(1, false), Record::Free, Record::Free]
    );

    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let fresh = begin(&storage, &k).expect("a grant behind the install");
    let mut fill = fresh
        .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
        .expect("a reservation under the installed pair");
    let payload = [7u8; 24];
    assert_eq!(
        fill.receive(&mut dev.volume, &payload, &mut ample_io()),
        Ok(payload.len())
    );
    settle(&mut dev.volume, &dev.control);
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .expect("a publication under the installed pair");
    let mut reader = storage.register().expect("a registration");
    let hit = lookup(&mut reader, &k, RETRIES).expect("a lookup under the installed pair");
    assert_eq!(dev.read(&hit), payload);
    drop((hit, lease, reader));
}

#[test]
fn a_fill_reserved_ahead_of_an_install_is_superseded_at_its_publication() {
    use super::FillPublishError;
    use super::attempt_tests::{begin, ready};
    use super::volume_fixture::{Device, ample_io, arena, settle};
    use super::writable_tests::admit;

    let mut storage = ready(3);
    storage.install_hasher(KeyHasher::with_key_pair(1, 2));
    let storage = storage;
    let k = key(1);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let held = begin(&storage, &k).expect("a grant ahead of the install");
    let admitted = admit(&storage, 4, 20);
    let mut fill = held
        .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut budget())
        .expect("a reservation ahead of the install");
    let payload = [7u8; 24];
    assert_eq!(
        fill.receive(&mut dev.volume, &payload, &mut ample_io()),
        Ok(payload.len())
    );
    settle(&mut dev.volume, &dev.control);
    let index = storage.index().expect("an indexed storage");
    assert!(
        index.hasher.rekey(pair()),
        "the install behind the claim, as where the claim overlaps the emptiness sample"
    );
    let refused = fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget());
    assert_eq!(refused.err(), Some(FillPublishError::Superseded));
}
