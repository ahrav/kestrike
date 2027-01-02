//! A broken variant of [`Client::replace`] for the negative control of the manifest successor rule, and the writes
//! that a shard record of format 8 refuses.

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

/// READ-FORMAT-WRITTEN: each write of a shard record over a stored one of format 8 is refused ahead of its request,
/// also where the record it would store has an earlier format, as the flip's, the supersession's and the first
/// checkpoint's have. The same write over the same record with no account commits in one request. A planned transfer
/// and a clear have no row: both need a named checkpoint, which no record of format 8 holds.
#[test]
fn every_writer_over_a_stored_format_8_record_is_refused_before_any_request() {
    use super::Enrolled;
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::{
        CodecError, Execution, Host, Label, LabelState, NamedCheckpoint, ShardRecord,
        TenureBinding, VolumeId,
    };
    use crate::failover::retire::{Retirement, Role, Target, Trigger};
    use crate::storage::FormatId;
    use crate::storage::store::{Key, sim::MemLog, sim::Shared};
    use crate::storage::store_tests::{
        accounted, bumped_witness, client, instance_reach, planted, record, shard,
    };
    type Writer = fn(&mut Client<Shared, MemLog>, &Read<ShardRecord>) -> Result<(), StoreError>;
    const ID: FormatId = FormatId([7; 16]);
    fn host(value: u64) -> Host {
        Host::new(value).unwrap()
    }
    fn session_of(record: &ShardRecord) -> crate::storage::Session {
        let before = ShardRecord {
            attempts: record.attempts - 1,
            ancestry: Default::default(),
            ..*record
        };
        bumped_witness(&planted(&before)).2
    }
    let shared = ShardRecord {
        attempts: 2,
        standby: Some(host(77)),
        ..record()
    };
    let single = instance_reach(shared);
    let pending = ShardRecord {
        label: Some(Label {
            state: LabelState::Pending,
            id: ID,
        }),
        ..single
    };
    let rows: [(&str, ShardRecord, Writer); 12] = [
        ("the bump", shared, |writer, read| {
            writer.bump(read).map(drop)
        }),
        ("the bound bump", single, |writer, read| {
            let binding = TenureBinding {
                instance: InstanceId::new("i-0123456789abcdef0").unwrap(),
                execution: Execution::new(*b"incarnat"),
            };
            writer.bump_bound(read, binding).map(drop)
        }),
        ("the takeover", shared, |writer, read| {
            let target = Target::of(read.value());
            writer.take_over(read, target, host(77)).map(drop)
        }),
        ("the designation", shared, |writer, read| {
            let target = Target::of(read.value());
            writer.designate(read, target, host(78)).map(drop)
        }),
        ("the pending label", single, |writer, read| {
            let session = session_of(read.value());
            let enrolled = Enrolled::planted(read.clone());
            writer.label_pending(&enrolled, &session, ID).map(drop)
        }),
        ("the committed label", pending, |writer, read| {
            let session = session_of(read.value());
            let enrolled = Enrolled::planted(read.clone());
            writer.label_commit(&enrolled, &session, ID).map(drop)
        }),
        ("the spare's removal", shared, |writer, read| {
            let target = Target::of(read.value());
            let (spare, _) = read.value().spare.unwrap();
            let request = Retirement::new(shard(), spare, Role::Spare, target, Trigger::Events);
            writer.retire(read, &request.unwrap()).map(drop)
        }),
        ("the confirming write", shared, |writer, read| {
            writer.confirm_shard(read).map(drop)
        }),
        ("a batch", shared, |writer, read| {
            let mut written = writer.replace_all([(read, *read.value())]);
            written.pop().unwrap().map(drop)
        }),
        ("the first checkpoint", shared, |writer, read| {
            let named = NamedCheckpoint {
                slot: 1,
                session: (3 << 32) | 4,
                capture: 1,
                units: 4,
            };
            let next = ShardRecord {
                checkpoint: Some(named),
                ancestry: Default::default(),
                ..*read.value()
            };
            writer.replace(read, next).map(drop)
        }),
        ("the flip", shared, |writer, read| {
            writer.flip(read).map(drop)
        }),
        ("the supersession", single, |writer, read| {
            let volume = VolumeId::new("vol-0c").unwrap();
            writer.supersede(read, volume, host(78)).map(drop)
        }),
    ];
    let refused = (Err(StoreError::Codec(CodecError::Field)), 0);
    let mut found = Vec::new();
    for (name, unaccounted, write) in rows {
        for (prior, expected) in [
            (unaccounted, (Ok(()), 1)),
            (accounted(unaccounted), refused),
        ] {
            let store = planted(&prior);
            let mut writer = client(&store);
            let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            let asked = store.0.borrow().asked();
            let written = write(&mut writer, &read);
            let sent = store.0.borrow().asked() - asked;
            if (written, sent) != expected {
                let format = prior.version();
                found.push(format!(
                    "{name} over format {format}: {written:?}, sent {sent}"
                ));
            }
        }
    }
    assert!(found.is_empty(), "READ-FORMAT-WRITTEN: {found:#?}");
}

#[test]
fn neither_create_introduces_a_record_with_an_account_and_neither_sends_a_request() {
    use crate::failover::records::{CodecError, Reach, ShardRecord};
    use crate::net::ownership::ShardGeneration;
    use crate::storage::store::{Key, sim::Shared};
    use crate::storage::store_tests::{accounted, client, record, shard};
    let shared = accounted(ShardRecord {
        attempts: 2,
        ..record()
    });
    let attached = ShardRecord {
        generation: ShardGeneration::new(1).unwrap(),
        reach: Reach::Attached,
        spare: None,
        ..shared
    };
    for record in [shared, attached] {
        for whole in [false, true] {
            let store = Shared::new();
            let mut writer = client(&store);
            let created = match whole {
                false => writer.create(Key::Shard(shard()), record),
                true => writer.create_shard(record),
            };
            let held = store.0.borrow();
            assert_eq!(
                (created.map(drop), held.asked(), held.keys().count()),
                (Err(StoreError::Codec(CodecError::Field)), 0, 0),
                "{:?}, with its pages {whole}",
                record.reach
            );
        }
    }
}
