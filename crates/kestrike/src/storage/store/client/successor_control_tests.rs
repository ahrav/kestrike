//! Broken variants of [`Client::replace`] and [`Client::replace_all`] for the negative control of the manifest successor
//! rule, and the case of the refusal that stands behind the rule.

use super::{Client, Read, Store, StoreError, Tracked, WatermarkLog};

impl<S: Store, L: WatermarkLog> Client<S, L> {
    /// Writes `next` over `read` by an exact-version compare-and-swap whatever successor rule `next` breaks.
    pub(crate) fn replace_without_successor_rule<R: Tracked>(
        &mut self,
        read: &Read<R>,
        next: R,
    ) -> Result<Read<R>, StoreError> {
        let written = self.admit().and_then(|()| self.exact_one(read, next));
        self.settle_one(written)
    }

    /// [`Client::replace_without_successor_rule`] through the writes of [`Client::replace_all`].
    fn replace_all_without_successor_rule<R: Tracked>(
        &mut self,
        read: &Read<R>,
        next: R,
    ) -> Result<Read<R>, StoreError> {
        let written =
            self.batch(|client| client.exact_all(usize::MAX, |_, _| Ok(()), [(read, next)]));
        self.settle(written).pop().expect("one write")
    }
}

/// NO-NEW-ACCOUNT stands at both doors of an exact-version write, where no successor rule judges the pair: a record
/// that would give the store an account it lacks, or another than it holds, is refused before any request, and one
/// that keeps the account it read commits.
#[test]
fn each_exact_write_refuses_an_account_the_read_record_lacks_before_any_request() {
    use crate::failover::records::{Ancestry, NamedCheckpoint, ShardRecord, SuccessorRule};
    use crate::failover::report::FellBack;
    use crate::storage::store::Key;
    use crate::storage::store_tests::{client, planted, record, shard};
    use crate::storage::{LoadCause, LoadRefusal};
    let account = |refusal, cause| Ancestry::accounting(FellBack { refusal, cause }).unwrap();
    let unnamed = ShardRecord {
        attempts: 2,
        ..record()
    };
    let accounted = ShardRecord {
        ancestry: account(LoadRefusal::StaleWrite, LoadCause::Saved),
        ..unnamed
    };
    let named = ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot: 1,
            session: (3 << 32) | 2,
            capture: 1,
            units: 4,
        }),
        ..unnamed
    };
    let limited = ShardRecord {
        ancestry: account(LoadRefusal::StaleWrite, LoadCause::Limit),
        ..unnamed
    };
    let bounded = ShardRecord {
        ancestry: account(LoadRefusal::Bounds, LoadCause::Saved),
        ..unnamed
    };
    let refused = Err(StoreError::Successor(SuccessorRule::Ancestry));
    let rows = [
        ("a clear with an account", named, accounted, refused),
        ("an account added", unnamed, accounted, refused),
        ("another cause", accounted, limited, refused),
        ("another refusal", accounted, bounded, refused),
        ("the account kept", accounted, accounted, Ok(accounted)),
    ];
    for (what, prior, next, expected) in rows {
        for all in [false, true] {
            let store = planted(&prior);
            let mut writer = client(&store);
            let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            let requests = store.0.borrow().requests(&Key::Shard(shard()));
            let written = match all {
                false => writer.replace_without_successor_rule(&read, next),
                true => writer.replace_all_without_successor_rule(&read, next),
            };
            let sent = store.0.borrow().requests(&Key::Shard(shard())) - requests;
            assert_eq!(sent, u64::from(expected.is_ok()), "{what}, all {all}");
            assert_eq!(
                written.map(|read| *read.value()),
                expected,
                "{what}, all {all}"
            );
        }
    }
}

/// Both public creates refuse a valid record with an account over an empty store, ahead of any request for the record
/// or a page. Its cut is zero and it holds no suffix, so a ceiling that weighs the width alone would let it through.
#[test]
fn neither_create_introduces_a_record_with_an_account_and_neither_sends_a_request() {
    use crate::failover::records::{Ancestry, CodecError, Reach, ShardRecord};
    use crate::failover::report::FellBack;
    use crate::net::ownership::ShardGeneration;
    use crate::storage::store::{Key, sim::Shared};
    use crate::storage::store_tests::{client, record, shard};
    use crate::storage::{LoadCause, LoadRefusal};
    let account = FellBack {
        refusal: LoadRefusal::StaleWrite,
        cause: LoadCause::Saved,
    };
    let shared = ShardRecord {
        attempts: 2,
        ancestry: Ancestry::accounting(account).unwrap(),
        ..record()
    };
    let attached = ShardRecord {
        generation: ShardGeneration::new(1).unwrap(),
        reach: Reach::Attached,
        spare: None,
        ..shared
    };
    for record in [shared, attached] {
        let reach = record.reach;
        assert!(
            record.storable(),
            "premise: {reach:?}: a successor stores it"
        );
        for whole in [false, true] {
            let store = Shared::new();
            let mut writer = client(&store);
            let created = match whole {
                false => writer.create(Key::Shard(shard()), record),
                true => writer.create_shard(record),
            };
            assert_eq!(
                created.map(drop),
                Err(StoreError::Codec(CodecError::Version)),
                "{reach:?}, with its pages {whole}"
            );
            let held = store.0.borrow();
            assert_eq!(held.asked(), 0, "{reach:?}, with its pages {whole}");
            assert_eq!(held.keys().count(), 0, "{reach:?}, with its pages {whole}");
        }
    }
}
