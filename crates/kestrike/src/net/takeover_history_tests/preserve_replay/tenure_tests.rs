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
use crate::storage::device::sim::Stage;
use crate::storage::owner_fixture::{Commit, TestPlatform};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key, Read};
use crate::storage::store_tests::{client, shard};
use crate::storage::volume_fixture::{Device, step};
use crate::storage::warm_sim::{cold, layout};
use crate::storage::{Storage, WorkBudget};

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

    /// Polls the volume until its device holds one write to execute, and moves that write's bytes. Its completion is
    /// never posted, so the tenure dies with the write outstanding. That the write is the removal record's shows in the
    /// block's bytes alone.
    pub(super) fn land_waiting(&mut self) -> Result<(), String> {
        let (mut out, control) = (Vec::with_capacity(16), &self.dev.control);
        for _ in 0..ROUNDS {
            let _ = self.dev.volume.poll_storage(0, &mut out);
            match control.ready(Stage::Execute)[..] {
                [] => {}
                [write] => {
                    control.hold(write);
                    control.execute(write);
                    let held = control.held().into_iter().find(|held| held.token == write);
                    let waits = held.is_some_and(|held| !held.posted).then_some(());
                    return waits.ok_or_else(|| "land: no write waits for its completion".into());
                }
                ref waiting => return Err(format!("land: {} commands wait", waiting.len())),
            }
        }
        Err("land: no write waits".into())
    }

    /// One eviction step: the commit of the entry the hand takes, if it takes one.
    pub(super) fn evict(&self) -> Result<Option<Commit>, String> {
        let step = self.storage.evict_step(&mut budget(), |_, _| true);
        step.map(|report| report.commit)
            .map_err(|error| format!("evict {error:?}"))
    }

    /// Slot service behind enough certifications for a retired slot that holds no right to return. Returns the retired
    /// slots with no right left that wait for their removal record's block, or for a certified end past it, behind the
    /// last round.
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
