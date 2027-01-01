//! The objects at rest that `kestrike-inspect plan` prints for a new volume, held against a first start over it.

use std::sync::atomic::Ordering;

use super::{
    LAB, LIMITS, QUEUE, Round, Upload, UploadOutcome, Volume, configured, hdd_facts, nvme_facts,
    planned_on, put_for, rotating, single_reach_serving, tenure, turning_key,
};
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::fresh::tests::volume_record;
use crate::failover::records::{Reach, VolumeRecord};
use crate::failover::single_reach::tests::{created, first_generation, single};
use crate::host::Exit;
use crate::host::config::{Config, ENGINE_BYTES};
use crate::host::fencer_tests::shared_table;
use crate::host::plan::sizing::Sizing;
use crate::host::recover::Role;
use crate::net::owner_tests::OWNER;
use crate::storage::device::sim::media;

/// The rounds without a PUT behind which the owner's maintenance has ended what it owes.
const SETTLED: u32 = 2_000;

/// One client fills a new volume of `kind`, whose driver keeps `queue` commands or the plan's own count for `None`,
/// with objects of the largest size. Returns the objects that maintenance evicted once `objects` of them were published
/// and the volume stood still, and once one more was.
fn evicted_at(config: &Config, (kind, queue): (DeviceKind, Option<u32>), objects: u64) -> [u64; 2] {
    let plan = planned_on(config, kind).expect("the sizing plans");
    let bytes = config.volume_bytes;
    let volume = match kind {
        DeviceKind::Ebs => Volume::fresh(&plan, bytes),
        DeviceKind::Hdd => rotating(&plan, bytes),
        DeviceKind::Nvme => {
            let record = VolumeRecord {
                layout: plan.layout(),
                ..volume_record()
            };
            let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
            Volume {
                store: created(shard, |shared| fresh_tests::store(shared, record)),
                media: media(bytes),
                registry: shared_table(Vec::new()),
            }
        }
    };
    let object = vec![0x5A_u8; config.object_bytes as usize];
    let (mut upload, mut published, mut still): (Upload, _, _) = (None, 0_u64, 0_u32);
    let mut evicted = Vec::new();
    let script = &mut |round: &mut Round<'_, '_>| {
        if evicted.len() == 2 {
            return;
        }
        if published < objects + evicted.len() as u64 {
            let named = (turning_key(published as u32), 0);
            let body = (&object[..], 3_600_000);
            match put_for(&mut round.clients[0], &mut upload, named, body, round.now).0 {
                None => {}
                Some(UploadOutcome::Published) => (published, still) = (published + 1, 0),
                Some(other) => {
                    panic!("a PUT ended {other:?} behind {published} publications")
                }
            }
            return;
        }
        still += 1;
        if still == SETTLED {
            evicted.push(round.storage.maintain_totals().evicted);
            round.stop.store(evicted.len() == 2, Ordering::Relaxed);
        }
    };
    LIMITS.set(Some(config.limits));
    QUEUE.set(queue);
    let exit = match kind {
        DeviceKind::Ebs => tenure(&plan, bytes, (Role::Fresh, &volume), (1, true), script).0,
        DeviceKind::Hdd | DeviceKind::Nvme => {
            let facts = match kind {
                DeviceKind::Hdd => hdd_facts(bytes),
                _ => nvme_facts(bytes),
            };
            let serving = (1, Some(LAB));
            single_reach_serving((kind, facts), &plan, (bytes, &volume), serving, script)
        }
    };
    LIMITS.set(None);
    QUEUE.set(None);
    assert_eq!(exit, Exit::Stopped);
    evicted.try_into().expect("two readings")
}

/// An operator counts his owners by the objects that the command prints. So for each kind, and with no kind named, a
/// first start over the new volume rests exactly as many: with that count published the owner has evicted none, and
/// one object more costs one. In the first two sizes the units bind and in the third the slots do. The start keeps the
/// plan's marks also where the controller of a rotating disk gives its queue pair 64 entries and not the 256 that the
/// plan asks. A command that plans an `ebs` volume with no mapped device prints more objects than the start leaves room
/// for.
#[test]
fn a_first_start_rests_the_objects_that_the_command_prints_for_a_new_volume_and_evicts_one_for_one_more()
 {
    const MIB: u64 = 1 << 20;
    for (volume_bytes, keys_max, object_bytes) in [
        (64 * MIB, 1_024, 253_888),
        (96 * MIB, 4_096, 20_000),
        (64 * MIB, 1_024, 1_000),
    ] {
        let config = Config {
            volume_bytes,
            keys_max,
            object_bytes,
            endpoint: OWNER.endpoint,
            ..configured()
        };
        for kind in [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd] {
            let named = NvmeBinding::of_kind(kind.name());
            let printed = [named.as_ref(), None].map(|named| {
                let volume = (named, None);
                let sizing = Sizing::over(
                    volume_bytes,
                    keys_max,
                    object_bytes,
                    ENGINE_BYTES,
                    None,
                    volume,
                );
                sizing.expect("the sizing plans").rest
            });
            let at = format!("{kind}: {volume_bytes} bytes, {keys_max} keys of {object_bytes}");
            assert!(kind != DeviceKind::Ebs || printed[0] == printed[1], "{at}");
            let short = (kind == DeviceKind::Hdd).then_some(Some(64));
            for queue in [None].into_iter().chain(short) {
                let evicted = evicted_at(&config, (kind, queue), printed[0]);
                assert_eq!(evicted, [0, 1], "{at}, {queue:?}: {printed:?}");
            }
        }
    }
}
