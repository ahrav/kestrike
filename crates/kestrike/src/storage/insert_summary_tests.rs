//! "The word never excludes a present tag: an insert stores the exact union over the chain's
//! occupied pairs, inside the same bracket as the pair, and a removal leaves the word unchanged, a superset of
//! the remaining tags until the next insert into the chain stores the exact union again."
//!
//! The test builds one shard of two base buckets and routes every key with a seam that takes the key's second
//! byte as its tag. It publishes keys of tags 8, 16 and 24 into base bucket zero, removes the key of tag 8,
//! publishes a key of tag 32 and replaces the key of tag 16. The four tags select four different summary bits
//! beside the one they share. After each step it reads bucket zero's summary word and looks every key of the
//! test up through a registration. Each step is observed into a value and the tests assert on the values after
//! the storage is gone.
//!
//! - `each_insert_stores_the_union_over_the_chain_and_every_published_key_is_found`: after each insert the word
//!   equals the union of `summary_bits` over the tags the chain then holds, and every key published and not
//!   removed is found; after the removal the word is unchanged; the next insert stores the union without the
//!   removed tag's bit; the replacement changes no bit.
//! - `an_insert_into_the_other_chain_leaves_this_chains_word`: the control. The same seam with the bucket taken
//!   from the key's third byte publishes the second key into base bucket one, so bucket zero's word stays the
//!   first key's bits and bucket one's word holds the second key's: the union is taken over one chain.
//! - `the_summary_word_reader_refuses_a_drained_storage_ahead_of_its_index_mapping`: the helper that reads the
//!   summary words refuses a drained storage by the index's checked accessor.

use std::sync::atomic::Ordering;

use super::LookupError;
use super::attempt_tests::invalidate;
use super::owner::Storage;
use super::publish_tests::{
    RETRIES, TRIES, budget, completed, index_config, install_seam, key, report, storage,
    tag_by_second_byte,
};
use super::test_platform::TestPlatform;
use crate::index::{Key, Seam, ShardIndex, excludes, summary_bits};

/// The tags of the test's keys, in the order the keys are first published.
const TAGS: [u8; 4] = [8, 16, 24, 32];

/// The key of the test that carries `tag` under either seam, in base bucket `bucket` under [`by_third_byte`].
fn tagged(tag: u8, bucket: u8) -> Key {
    let mut key = key(0x20);
    key[1] = tag;
    key[2] = bucket;
    key
}

/// [`tag_by_second_byte`] with the base bucket, the word's low bit, taken from the key's third byte.
fn by_third_byte(key: &Key) -> u64 {
    u64::from(key[1]) << 1 | u64::from(key[2] & 1)
}

/// What one step left: the summary words of the two base buckets, the visible count, and each test key's
/// lookup, `None` for a lease and otherwise the lookup's error.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    step: &'static str,
    words: [u64; 2],
    visible: u64,
    lookups: Vec<(u8, Option<LookupError>)>,
}

fn storage_under(seam: Seam) -> Storage<TestPlatform> {
    let limits = [8usize];
    let config = index_config(&limits, (1, 1), 1);
    let mut storage = storage(16, &config);
    install_seam(&mut storage, seam);
    assert_eq!(
        storage.index.as_ref().unwrap().geometry.shards()[0].base,
        2,
        "the seams' bucket bit needs two base buckets"
    );
    storage.platform.ticks(&[Some(1)]);
    storage
}

/// Reads the two summary words and looks up `keys`, each through the same registration.
fn seen(storage: &Storage<TestPlatform>, step: &'static str, keys: &[Key]) -> Seen {
    let index = storage.index().expect("a live storage with an index");
    let shard = index.image.shard(ShardIndex(0)).unwrap();
    // SAFETY: the index mapping is live and no publisher runs.
    let summaries = unsafe { shard.summaries(&index.mapping) };
    let words = [
        summaries[0].load(Ordering::SeqCst),
        summaries[1].load(Ordering::SeqCst),
    ];
    let mut reader = storage.register().unwrap();
    let lookups = keys
        .iter()
        .map(|key| (key[1], reader.lookup(key, RETRIES, &mut budget()).err()))
        .collect();
    Seen {
        step,
        words,
        visible: report(storage, 0).visible as u64,
        lookups,
    }
}

/// `seen` refuses a drained storage by the index's checked accessor, ahead of any reference into the index mapping
/// the finalization released.
#[test]
fn the_summary_word_reader_refuses_a_drained_storage_ahead_of_its_index_mapping() {
    use super::attempt_tests::{drained, refusal};
    let storage = drained(2);
    let refusals = [("seen", refusal(|| seen(&storage, "drained", &[])))];
    let checked = |helper| (helper, "a live storage with an index".to_owned());
    assert_eq!(refusals, ["seen"].map(checked));
}

/// The union of `summary_bits` over `tags`.
fn union(tags: &[u8]) -> u64 {
    tags.iter()
        .fold(0, |word, &tag| word | summary_bits(u16::from(tag)))
}

/// The lookups a chain holding exactly `present` answers for the test's keys.
fn lookups(present: &[u8]) -> Vec<(u8, Option<LookupError>)> {
    TAGS.iter()
        .map(|tag| {
            let missing = (!present.contains(tag)).then_some(LookupError::Missing);
            (*tag, missing)
        })
        .collect()
}

#[test]
fn the_scenarios_tags_select_different_summary_bits() {
    for (at, tag) in TAGS.iter().enumerate() {
        let own = summary_bits(u16::from(*tag)) & !1;
        assert_eq!(
            own.count_ones(),
            1,
            "tag {tag} selects one bit beside bit 0"
        );
        for other in &TAGS[..at] {
            assert!(
                excludes(summary_bits(u16::from(*other)), u16::from(*tag)),
                "the bits of tag {other} alone exclude tag {tag}"
            );
        }
    }
}

#[test]
fn each_insert_stores_the_union_over_the_chain_and_every_published_key_is_found() {
    let keys = TAGS.map(|tag| tagged(tag, 0));
    let observed = {
        let storage = storage_under(tag_by_second_byte);
        let mut observed = vec![seen(&storage, "the empty chain", &keys)];
        for (at, step) in [
            "the insert of tag 8",
            "the insert of tag 16",
            "the insert of tag 24",
        ]
        .into_iter()
        .enumerate()
        {
            completed(&storage, keys[at])
                .publish(TRIES, &mut budget())
                .unwrap();
            observed.push(seen(&storage, step, &keys));
        }
        invalidate(&storage, &keys[0]).unwrap();
        observed.push(seen(&storage, "the removal of tag 8", &keys));
        completed(&storage, keys[3])
            .publish(TRIES, &mut budget())
            .unwrap();
        observed.push(seen(&storage, "the insert of tag 32", &keys));
        completed(&storage, keys[1])
            .replace(TRIES, &mut budget())
            .unwrap();
        observed.push(seen(&storage, "the replacement of tag 16", &keys));
        observed
    };
    // Per step: the tags whose union the word holds, and the tags the chain holds.
    let expected: [(&str, &[u8], &[u8]); 7] = [
        ("the empty chain", &[], &[]),
        ("the insert of tag 8", &[8], &[8]),
        ("the insert of tag 16", &[8, 16], &[8, 16]),
        ("the insert of tag 24", &[8, 16, 24], &[8, 16, 24]),
        ("the removal of tag 8", &[8, 16, 24], &[16, 24]),
        ("the insert of tag 32", &[16, 24, 32], &[16, 24, 32]),
        ("the replacement of tag 16", &[16, 24, 32], &[16, 24, 32]),
    ];
    let expected: Vec<Seen> = expected
        .into_iter()
        .map(|(step, summarized, present)| Seen {
            step,
            words: [union(summarized), 0],
            visible: present.len() as u64,
            lookups: lookups(present),
        })
        .collect();
    for (seen, expected) in observed.iter().zip(&expected) {
        assert_eq!(
            seen, expected,
            "after {} the chain's summary word is the union over its occupied pairs (a superset after a removal) and excludes no present tag",
            expected.step
        );
    }
    assert_eq!(observed.len(), expected.len());
}

#[test]
fn an_insert_into_the_other_chain_leaves_this_chains_word() {
    let keys = [tagged(8, 0), tagged(16, 1)];
    let observed = {
        let storage = storage_under(by_third_byte);
        let mut observed = Vec::new();
        for (at, step) in [
            "the insert of tag 8",
            "the insert of tag 16 into the other chain",
        ]
        .into_iter()
        .enumerate()
        {
            completed(&storage, keys[at])
                .publish(TRIES, &mut budget())
                .unwrap();
            observed.push(seen(&storage, step, &keys));
        }
        observed
    };
    let expected = [
        Seen {
            step: "the insert of tag 8",
            words: [union(&[8]), 0],
            visible: 1,
            lookups: vec![(8, None), (16, Some(LookupError::Missing))],
        },
        Seen {
            step: "the insert of tag 16 into the other chain",
            words: [union(&[8]), union(&[16])],
            visible: 2,
            lookups: vec![(8, None), (16, None)],
        },
    ];
    assert_eq!(observed, expected);
}
