//! The first tenure the replay drives: a cold volume over fresh media, the store double and the tenure's client of it.

use crate::failover::records::{Record, ShardRecord, VolumeRecord};
use crate::failover::restart::tests as restart_tests;
use crate::failover::takeover::tests::{c_host, with_c};
use crate::storage::checkpoint::PossiblyNamed;
use crate::storage::device::BufferArena;
use crate::storage::owner_fixture::{Commit, TestPlatform};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key, Read};
use crate::storage::store_tests::{client, shard};
use crate::storage::volume_fixture::{Device, step};
use crate::storage::warm_sim::{cold, layout};
use crate::storage::{IO_UNIT, Storage, WorkBudget};

/// The rounds a volume command or a removal record's block may take.
const ROUNDS: usize = 256;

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

    /// The payload units of the volume, and those the allocator's ledger counts free.
    pub(super) fn payload_units(&self) -> [usize; 2] {
        let report = self.storage.pool_report().expect("a live pool");
        let free = report.ledger.expect("a readable ledger").raw.free;
        let units = report.descriptor.geometry.payload_units();
        [units as usize, free / IO_UNIT]
    }

    /// Ticks the volume until `done` answers, at most [`ROUNDS`] times.
    pub(super) fn ticked<T>(
        &mut self,
        mut done: impl FnMut(&mut Device<'s, 'a>) -> Option<T>,
    ) -> Option<T> {
        let mut out = Vec::with_capacity(16);
        (0..ROUNDS).find_map(|_| {
            step(&mut self.dev.volume, &self.dev.control, &mut out);
            out.clear();
            done(&mut self.dev)
        })
    }

    /// One eviction step: the commit of the entry the hand takes, if it takes one.
    pub(super) fn evict(&self) -> Result<Option<Commit>, String> {
        let step = self.storage.evict_step(&mut budget(), |_, _| true);
        step.map(|report| report.commit)
            .map_err(|error| format!("evict {error:?}"))
    }

    /// Slot service behind enough certifications for a retired slot that holds no right to return. Returns the visits
    /// it made to retired slots.
    pub(super) fn serve(&self) -> usize {
        let served = (0..8).map(|_| {
            let _ = self
                .storage
                .certify(&mut budget())
                .expect("a certification");
            let report = self.storage.service(&mut budget()).expect("slot service");
            report.visited
        });
        served.sum()
    }

    /// The media bytes of device unit `unit`.
    pub(super) fn unit(&self, unit: u32) -> Vec<u8> {
        (self.dev.control).device(unit as usize * IO_UNIT, IO_UNIT)
    }

    /// Whether device unit `unit` holds the zero bytes of fresh media.
    pub(super) fn blank(&self, unit: u32) -> bool {
        self.unit(unit).iter().all(|&byte| byte == 0)
    }

    /// The stored shard record and its version.
    pub(super) fn stored(&self) -> (ShardRecord, u64) {
        let store = self.records.0.borrow();
        let item = store
            .current(&Key::Shard(shard()))
            .expect("a stored record");
        let record = ShardRecord::decode(&item.value).expect("a shard record");
        (record, item.version.get())
    }
}
