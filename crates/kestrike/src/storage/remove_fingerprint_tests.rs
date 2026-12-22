//! An invalidation removes the visible object whose fingerprint equals the key's and leaves an
//! object that shares only the key's tag. Over a hasher seam that gives several keys one chain
//! and one tag with distinct fingerprints, invalidating a key with no resident removes none of
//! two residents of that tag, and invalidating the second resident's key removes that resident
//! and leaves the first; a repeat removes nothing. Over a seam that gives two unequal keys one
//! fingerprint, invalidating the key that was never published removes the resident published
//! under the other key.

use super::publish_tests::{
    TRIES, budget, candidates, completed, index_config, install_seam, key, one_chain,
    one_fingerprint, storage,
};
use super::test_platform::TestPlatform;
use super::{AllocationId, Storage};
use crate::index::Key;

/// The tag and base bucket the seams cut from a key: the low word of the seam's value.
const TAG_BITS: u64 = 0xFFFF_FFFF;

#[unit_fixture]
/// A storage with one shard whose chain holds every key of these tests, routed by `seam`.
fn seamed(seam: crate::index::Seam) -> Storage<TestPlatform> {
    // `N = 32` exceeds the chain's 28 pairs, so the chain bound binds first.
    let limits = [32usize];
    let mut storage = storage(36, &index_config(&limits, (1, 1), 1));
    install_seam(&mut storage, seam);
    storage
}

#[unit_fixture]
/// Keys whose first byte is 0x10: the seams give them one base bucket and one tag.
fn colliding(n: u8) -> Key {
    let mut k = key(0x10);
    k[1] = n;
    k
}

fn publish(storage: &Storage<TestPlatform>, key: Key) -> AllocationId {
    completed(storage, key)
        .publish(TRIES, &mut budget())
        .expect("premise: the chain has room for the publication")
}

/// The identity an invalidation of `key` ended, if any.
fn invalidate(storage: &Storage<TestPlatform>, key: &Key) -> Option<AllocationId> {
    storage
        .invalidate(key, TRIES, &mut budget())
        .expect("premise: an open, funded invalidation is acknowledged")
        .removed
        .map(|(id, _)| id)
}

#[unit_fixture]
/// Two residents and an absent key under `one_chain`: one tag, one chain, three fingerprints; the
/// first resident stands ahead of the second in the chain.
fn one_tag_three_fingerprints() -> (Storage<TestPlatform>, [Key; 3], [AllocationId; 2]) {
    let storage = seamed(one_chain);
    let keys = [colliding(0), colliding(1), colliding(2)];
    let words = keys.map(|key| one_chain(&key));
    assert!(
        words
            .iter()
            .all(|word| word & TAG_BITS == words[0] & TAG_BITS),
        "premise: the seam gives the three keys one bucket and one tag, {words:x?}"
    );
    assert!(
        words[0] != words[1] && words[0] != words[2] && words[1] != words[2],
        "premise: the seam gives the three keys three fingerprints, {words:x?}"
    );
    let first = publish(&storage, keys[0]);
    let second = publish(&storage, keys[1]);
    for key in &keys {
        assert_eq!(
            candidates(&storage, key),
            [first, second],
            "premise: both residents are candidates of every key of the tag, the first ahead"
        );
    }
    (storage, keys, [first, second])
}

/// An invalidation of a key that has no resident ends no mapping, although two residents of other
/// fingerprints share its tag and its chain: both stay visible.
#[test]
fn an_invalidation_of_an_absent_key_leaves_the_residents_that_share_only_its_tag() {
    let (storage, keys, [first, second]) = one_tag_three_fingerprints();
    let removed = invalidate(&storage, &keys[2]);
    assert_eq!(
        removed, None,
        "no visible object has the absent key's fingerprint, so the invalidation removes \
         none; it removed {removed:?} of the residents [{first:?}, {second:?}] that share only its tag"
    );
    assert_eq!(
        candidates(&storage, &keys[0]),
        [first, second],
        "the fingerprint is the identity, so residents of other fingerprints stay visible"
    );
}

/// An invalidation of the second resident's key removes that resident, the one whose fingerprint
/// equals the key's, and leaves the first, which shares the tag and stands ahead of it in the
/// chain. A repeat finds no object of the fingerprint, and the first resident's own invalidation
/// then removes it.
#[test]
fn an_invalidation_removes_the_resident_of_its_fingerprint_behind_one_of_its_tag() {
    let (storage, keys, [first, second]) = one_tag_three_fingerprints();
    let removed = invalidate(&storage, &keys[1]);
    assert_eq!(
        removed,
        Some(second),
        "the invalidation removes the visible object whose fingerprint equals the key's \
         ({second:?}), not the one ahead of it that shares only the tag ({first:?})"
    );
    assert_eq!(
        candidates(&storage, &keys[1]),
        [first],
        "the invalidation leaves no visible object with the key's fingerprint and leaves \
         the resident of another fingerprint"
    );
    let again = invalidate(&storage, &keys[1]);
    assert_eq!(
        again, None,
        "the one match the walk removed was every match, so a repeat removes nothing"
    );
    assert_eq!(candidates(&storage, &keys[0]), [first]);
    assert_eq!(invalidate(&storage, &keys[0]), Some(first));
    assert_eq!(
        candidates(&storage, &keys[0]),
        [],
        "each resident left when its own fingerprint was invalidated"
    );
}

/// Two unequal keys with one whole fingerprint: invalidating the key that was never published
/// removes the resident published under the other key.
#[test]
fn an_invalidation_removes_a_resident_published_under_another_key_of_its_fingerprint() {
    let storage = seamed(one_fingerprint);
    let (published, other) = (colliding(0), colliding(1));
    assert_ne!(published, other, "premise: the keys differ");
    assert_eq!(
        one_fingerprint(&published),
        one_fingerprint(&other),
        "premise: the seam gives the two keys one whole fingerprint"
    );
    let resident = publish(&storage, published);
    assert_eq!(candidates(&storage, &other), [resident]);
    let removed = invalidate(&storage, &other);
    assert_eq!(
        removed,
        Some(resident),
        "the object was published under a different key with an equal fingerprint, and \
         the invalidation removes it all the same"
    );
    assert_eq!(
        candidates(&storage, &published),
        [],
        "no visible object with the key's fingerprint remains"
    );
}
