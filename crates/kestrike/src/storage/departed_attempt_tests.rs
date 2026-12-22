//! `Storage::begin_fill` refuses `InProgress` on an occupied record whose
//! association is current and whose key equals the caller's, whether or not its owner has
//! departed, since the record is that key's attempt until service frees it.
//!
//! Each test runs one shard whose fill table has three records, so the table keeps a Free record
//! at every same-key `begin_fill`: a refusal is `InProgress` for the key's record, never
//! `FillSlotsFull` for the table. The judgments read `begin_fill`'s answer and every record of the
//! table, decoded, before and after it.

use super::attempt::BeginError;
use super::attempt_tests::{begin, departed, invalidate, live, ready, records, revoked, service};
use super::fill::Record;
use super::owner::Storage;
use super::publish_tests::key;
use super::test_platform::TestPlatform;

/// Records of the shard's fill table.
const FILLS: usize = 3;

/// How the first attempt's owner leaves.
#[derive(Debug, Clone, Copy)]
enum Exit {
    Abort,
    Drop,
}

#[unit_fixture]
/// A same-key `begin_fill` refuses `InProgress` and changes no record, in a table that holds a
/// Free record.
fn refuses_in_progress(storage: &Storage<TestPlatform>, key: &crate::index::Key, when: &str) {
    let before = records(storage);
    assert!(
        before.contains(&Record::Free),
        "premise, {when}: the table holds a Free record, so a refusal is not for a full table"
    );
    for ask in 0..2 {
        assert_eq!(
            begin(storage, key).err(),
            Some(BeginError::InProgress),
            "{when}, ask {ask}: the key's record is its attempt until service frees it"
        );
        assert_eq!(
            records(storage),
            before,
            "{when}, ask {ask}: a refusal changes no record"
        );
    }
}

#[unit_fixture]
/// An attempt on a key departs by `exit`. Until a service pass frees its record, a same-key
/// `begin_fill` refuses `InProgress` and changes no record, while another key is granted; after
/// the pass the key is granted with a new serial.
fn a_departed_attempt_refuses_until_service(exit: Exit) {
    let storage = ready(FILLS);
    let (k1, k2, k3) = (key(1), key(2), key(3));
    let first = begin(&storage, &k1).expect("premise: the first attempt on the key is granted");
    assert_eq!(first.serial(), 1);
    assert_eq!(records(&storage), [live(1), Record::Free, Record::Free]);
    refuses_in_progress(&storage, &k1, "the owner is live");

    match exit {
        Exit::Abort => first.abort(),
        Exit::Drop => drop(first),
    }
    assert_eq!(
        records(&storage),
        [departed(1, false), Record::Free, Record::Free],
        "premise, {exit:?}: the owner departed and no service pass ran"
    );
    refuses_in_progress(&storage, &k1, "the owner departed, no service pass yet");

    // Another key is granted beside the departed record, and the departed key stays refused.
    let other = begin(&storage, &k2).expect("another key is granted while the key is refused");
    assert_eq!(other.serial(), 2);
    assert_eq!(
        records(&storage),
        [departed(1, false), live(2), Record::Free]
    );
    refuses_in_progress(&storage, &k1, "after another key's grant");

    // The service pass frees the departed record, and the key is granted.
    let pass = service(&storage);
    assert_eq!(
        (pass.released, pass.retained),
        (1, 1),
        "the pass frees the departed record and keeps the live one"
    );
    assert_eq!(records(&storage), [Record::Free, live(2), Record::Free]);
    let again = begin(&storage, &k1).expect("the key is granted once service freed its record");
    assert_eq!(again.serial(), 3);
    assert_eq!(records(&storage), [live(3), live(2), Record::Free]);
    assert_eq!(
        begin(&storage, &k3).map(|granted| granted.serial()),
        Ok(4),
        "another key is granted throughout"
    );
    drop((again, other));
}

#[test]
fn an_aborted_attempt_refuses_its_key_in_progress_until_service_frees_the_record() {
    a_departed_attempt_refuses_until_service(Exit::Abort);
}

#[test]
fn a_dropped_attempt_refuses_its_key_in_progress_until_service_frees_the_record() {
    a_departed_attempt_refuses_until_service(Exit::Drop);
}

/// An invalidation of the key revokes the association of a live attempt: the refusal ends with no
/// service pass, and the key is granted a second record beside the revoked one.
#[test]
fn an_invalidation_of_a_live_attempt_s_key_ends_the_refusal_without_service() {
    let storage = ready(FILLS);
    let (k1, k2) = (key(1), key(2));
    let first = begin(&storage, &k1).unwrap();
    let other = begin(&storage, &k2).expect("another key is granted");
    assert_eq!(records(&storage), [live(1), live(2), Record::Free]);
    refuses_in_progress(&storage, &k1, "the owner is live");

    assert_eq!(invalidate(&storage, &k1).unwrap().revoked, Some(1));
    assert_eq!(records(&storage), [revoked(1), live(2), Record::Free]);
    let again =
        begin(&storage, &k1).expect("the invalidation ends the refusal with no service pass");
    assert_eq!(again.serial(), 3);
    assert_eq!(records(&storage), [revoked(1), live(2), live(3)]);
    // The other key's association was not the one revoked.
    assert_eq!(begin(&storage, &k2).err(), Some(BeginError::InProgress));
    drop((first, other, again));
}

/// An invalidation of the key revokes the association of a departed, unserviced attempt: the key
/// is refused `InProgress` up to the invalidation and granted after it, with no service pass
/// between the departure and the grant.
#[test]
fn an_invalidation_of_a_departed_unserviced_attempt_s_key_ends_the_refusal_without_service() {
    for exit in [Exit::Abort, Exit::Drop] {
        let storage = ready(FILLS);
        let (k1, k2) = (key(1), key(2));
        let first = begin(&storage, &k1).unwrap();
        match exit {
            Exit::Abort => first.abort(),
            Exit::Drop => drop(first),
        }
        assert_eq!(
            records(&storage),
            [departed(1, false), Record::Free, Record::Free]
        );
        refuses_in_progress(&storage, &k1, "the owner departed, no service pass yet");
        let other = begin(&storage, &k2).expect("another key is granted while the key is refused");
        assert_eq!(other.serial(), 2);
        refuses_in_progress(&storage, &k1, "after another key's grant");

        assert_eq!(
            invalidate(&storage, &k1).unwrap().revoked,
            Some(1),
            "{exit:?}"
        );
        assert_eq!(
            records(&storage),
            [departed(1, true), live(2), Record::Free],
            "{exit:?}: the departed record is revoked and no service pass freed it"
        );
        let again =
            begin(&storage, &k1).expect("the invalidation ends the refusal with no service pass");
        assert_eq!(again.serial(), 3, "{exit:?}");
        assert_eq!(records(&storage), [departed(1, true), live(2), live(3)]);
        drop((other, again));
    }
}
