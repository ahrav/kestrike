//! The first tenure the replay drives: a cold volume over fresh media, the store double and the tenure's client of it.
//!
//! The atomics census reads each source file but those whose names end in `_tests.rs`, `_bench.rs` or `_model.rs`, and
//! refuses a caller of [`Storage::evict_step`] outside the maintenance stages. This file's name keeps the call in
//! [`Tenure::evict`] out of that reading.

use crate::failover::records::{ShardRecord, VolumeRecord};
use crate::failover::restart::tests as restart_tests;
use crate::failover::takeover::tests::{c_host, with_c};
use crate::storage::checkpoint::PossiblyNamed;
use crate::storage::device::BufferArena;
use crate::storage::owner_fixture::{Commit, TestPlatform};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key, Read};
use crate::storage::store_tests::{client, shard};
use crate::storage::volume_fixture::Device;
use crate::storage::warm_sim::{cold, layout};
use crate::storage::{Storage, WorkBudget};

pub(super) fn budget() -> WorkBudget {
    WorkBudget::new(1 << 16)
}

/// The first tenure: its volume over fresh media, the store double, the store client and the possibly named set of its
/// Publishes, and the last shard record its own writes left it.
pub(super) struct Tenure<'s, 'a> {
    pub(super) storage: &'s Storage<TestPlatform>,
    pub(super) dev: Device<'s, 'a>,
    pub(super) records: Shared,
    pub(super) host: Client<Shared, MemLog>,
    pub(super) possible: PossiblyNamed,
    pub(super) read: Read<ShardRecord>,
}

impl<'s, 'a> Tenure<'s, 'a> {
    /// A cold tenure over a store whose shard record names it owner, C standby and no checkpoint.
    pub(super) fn new(
        storage: &'s Storage<TestPlatform>,
        buffers: &'a BufferArena<TestPlatform>,
    ) -> Self {
        let dev = cold(storage, buffers);
        dev.control.record_attempts();
        let record = ShardRecord {
            standby: Some(c_host()),
            ..restart_tests::shard_record(4)
        };
        let volume = VolumeRecord {
            layout: layout(),
            ..with_c()
        };
        let records = restart_tests::store(record, volume);
        let mut host = client(&records);
        let read = host.read(Key::Shard(shard())).expect("the seeded record");
        let possible = PossiblyNamed::new(dev.pair(), layout(), None);
        Self {
            storage,
            dev,
            records,
            host,
            possible,
            read,
        }
    }

    /// One eviction step: the commit of the entry the hand takes, if it takes one.
    pub(super) fn evict(&self) -> Result<Option<Commit>, String> {
        let step = self.storage.evict_step(&mut budget(), |_, _| true);
        step.map(|report| report.commit)
            .map_err(|error| format!("evict {error:?}"))
    }

    /// Slot service behind enough certifications for a retired slot that holds no right to return. Returns the retired
    /// slots with no right left that wait for their removal record's block, or for the certain end to pass it, behind
    /// the last round.
    pub(super) fn serve(&self) -> usize {
        (0..8).fold(0, |_, _| {
            let _ = self
                .storage
                .certify(&mut budget())
                .expect("a certification");
            let report = self.storage.service(&mut budget()).expect("slot service");
            report.awaiting_journal
        })
    }
}
