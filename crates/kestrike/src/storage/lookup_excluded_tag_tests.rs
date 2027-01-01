//! A lookup whose chain summary excludes the key's tag.
//!
//! An attempt loads a stable even sequence, loads the base bucket's chain summary and,
//! unless the summary excludes the key's tag, scans the chain, then requires the same sequence. A summary that
//! excludes the tag under an unchanged sequence is the stable, complete copy of nothing, and no bucket line
//! is read.
//!
//! The fixture is the one of storage/publish_tests.rs: one shard of two base buckets under the seam
//! `tag_by_second_byte`, which puts every key in base bucket zero with the key's second byte as its tag. The
//! chain holds the tags 16 and 24. Tag 8 is absent and the summary excludes it. Tag 21 is absent and the
//! summary admits it: its summary bits are those of tag 16.
//!
//! The test makes the base bucket malformed: a snapshot of the admitted key then fails closed as `Corrupt`,
//! because it scans the bucket, and a snapshot of the excluded key still returns the empty stable copy, because
//! it reads no line of it. It computes what it checks into plain values, ends its fixtures, then asserts. A
//! premise's message starts with "premise". The loads an excluded lookup makes are counted in
//! storage/publish_tests.rs, `the_chain_summary_is_exact_after_an_insert_and_a_superset_after_a_removal`.

use std::sync::atomic::Ordering;

use super::owner::Storage;
use super::publish_tests::{
    RESERVED_BIT, RETRIES, TRIES, budget, completed, index_config, install_seam, key, report,
    storage, tag_by_second_byte,
};
use super::snapshot::SnapshotError;
use super::test_platform::TestPlatform;
use crate::index::{Bucket, BucketView, Key, ShardIndex, excludes, summary_bits};

/// The tags the chain holds.
const PRESENT: [u8; 2] = [16, 24];
/// An absent tag whose summary bits the chain lacks.
const EXCLUDED: u8 = 8;
/// An absent tag whose summary bits are those of the present tag 16: the two differ in the tag's low three
/// bits alone, which select no summary bit.
const ADMITTED: u8 = 16 | 0b101;

fn tagged(tag: u8) -> Key {
    let mut k = key(0x20);
    k[1] = tag;
    k
}

/// One shard whose base bucket zero holds the keys of `PRESENT`.
fn chain() -> Storage<TestPlatform> {
    let limits = [8usize];
    let config = index_config(&limits, (1, 1), 1);
    let mut storage = storage(16, &config);
    install_seam(&mut storage, tag_by_second_byte);
    for tag in PRESENT {
        completed(&storage, tagged(tag))
            .publish(TRIES, &mut budget())
            .unwrap();
    }
    storage
}

/// The summary word of base bucket zero.
fn summary(storage: &Storage<TestPlatform>) -> u64 {
    let index = storage.index().expect("a live storage with an index");
    let shard = index.image.shard(ShardIndex(0)).unwrap();
    // SAFETY: the index mapping is live and no publisher runs.
    let summaries = unsafe { shard.summaries(&index.mapping) };
    summaries[0].load(Ordering::SeqCst)
}

fn base_bucket(storage: &Storage<TestPlatform>) -> &Bucket {
    let index = storage.index().expect("a live storage with an index");
    let shard = index.image.shard(ShardIndex(0)).unwrap();
    // SAFETY: the index mapping is live.
    let buckets = unsafe { shard.buckets(&index.mapping) };
    &buckets[0]
}

/// `summary` and `base_bucket` each refuse a drained storage by the index's checked accessor, ahead of any
/// reference into the index mapping the finalization released.
#[test]
fn the_summary_and_base_bucket_readers_refuse_a_drained_storage_ahead_of_its_index_mapping() {
    use super::attempt_tests::{drained, refusal};
    let storage = drained(2);
    let refusals = [
        ("summary", refusal(|| summary(&storage))),
        ("base_bucket", refusal(|| base_bucket(&storage))),
    ];
    let checked = |helper| (helper, "a live storage with an index".to_owned());
    assert_eq!(refusals, ["summary", "base_bucket"].map(checked));
}

/// The test's premises: the chain holds the two present tags and nothing else, its summary is the union of
/// their bits, and that word excludes `EXCLUDED` and admits `ADMITTED`.
fn premises(word: u64, visible: usize) {
    assert_eq!(
        visible,
        PRESENT.len(),
        "premise, the chain holds the present keys alone"
    );
    assert_eq!(
        word,
        summary_bits(16) | summary_bits(24),
        "premise, the summary is the union of the present tags' bits"
    );
    assert!(
        excludes(word, u16::from(EXCLUDED)),
        "premise, the summary excludes tag {EXCLUDED}"
    );
    assert!(
        !excludes(word, u16::from(ADMITTED)),
        "premise, the summary admits the absent tag {ADMITTED}"
    );
}

/// With the base bucket malformed, a snapshot of a key the summary admits fails closed as `Corrupt`, and a
/// snapshot of the excluded key still returns the empty stable copy.
#[test]
fn an_excluded_tag_reads_no_line_of_a_malformed_chain() {
    let storage = chain();
    let word = summary(&storage);
    let visible = report(&storage, 0).visible;
    let mut reader = storage.register().unwrap();
    let mut copied = |tag: u8| {
        reader
            .enter()
            .unwrap()
            .snapshot(&tagged(tag), RETRIES, &mut budget())
            .map(|stable| stable.map(<[_]>::len))
    };
    let whole = [EXCLUDED, ADMITTED, PRESENT[0]].map(&mut copied);
    let base = base_bucket(&storage);
    let (control, next) = (base.control(), base.next());
    base.corrupt(control | RESERVED_BIT, next);
    let malformed = [EXCLUDED, ADMITTED, PRESENT[0]].map(&mut copied);
    let unmoved = summary(&storage);
    // The well-formed words go back before the fixtures end.
    base.corrupt(control, next);
    let restored = [EXCLUDED, ADMITTED, PRESENT[0]].map(&mut copied);
    drop(reader);
    drop(storage);

    premises(word, visible);
    let well_formed = [Ok(Some(0)), Ok(Some(0)), Ok(Some(1))];
    assert_eq!(
        whole, well_formed,
        "premise, on the well-formed chain the absent keys copy nothing and the present key one candidate"
    );
    assert_eq!(
        restored, well_formed,
        "premise, the planted word was the chain's only change"
    );
    assert_eq!(
        unmoved, word,
        "premise, the summary word is as before the plant"
    );
    assert_eq!(
        malformed[1..],
        [Err(SnapshotError::Corrupt), Err(SnapshotError::Corrupt)],
        "premise, a scan of the malformed base bucket fails closed, for an absent and for a present key"
    );
    assert_eq!(
        malformed[0],
        Ok(Some(0)),
        "the excluded key's snapshot is the empty stable copy: no line of the malformed bucket is read"
    );
}
