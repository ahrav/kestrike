//! A broken variant of [`Client::replace`] for the negative control of the manifest successor rule, and the case of both
//! public creates over a record with an account.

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
