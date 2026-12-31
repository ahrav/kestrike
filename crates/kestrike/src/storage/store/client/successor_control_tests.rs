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
    let account = |cause| {
        let refusal = LoadRefusal::StaleWrite;
        Ancestry::accounting(FellBack { refusal, cause }).unwrap()
    };
    let unnamed = ShardRecord {
        attempts: 2,
        ..record()
    };
    let accounted = ShardRecord {
        ancestry: account(LoadCause::Saved),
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
        ancestry: account(LoadCause::Limit),
        ..unnamed
    };
    let refused = Err(StoreError::Successor(SuccessorRule::Ancestry));
    let rows = [
        ("a clear with an account", named, accounted, refused.clone()),
        ("an account added", unnamed, accounted, refused.clone()),
        ("another account", accounted, limited, refused),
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
