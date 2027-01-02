//! The objects at rest that `kestrike-inspect plan` prints for a new volume, held against a first start over it.

use std::process::Command;
use std::sync::atomic::Ordering;

use super::{
    LAB, LIMITS, PrepareRefused, Round, Upload, UploadOutcome, Volume, configured, hdd_facts,
    nvme_facts, planned_on, put_for, rotating, single_reach_serving, tenure, turning_key,
};
use crate::bind::DeviceKind;
use crate::bind::fixture::output_quiet;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::fresh::tests::volume_record;
use crate::failover::records::{Reach, VolumeRecord};
use crate::failover::single_reach::tests::{created, first_generation, single};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::fencer_tests::shared_table;
use crate::host::recover::Role;
use crate::net::owner_tests::OWNER;
use crate::storage::AttachShape;
use crate::storage::device::sim::media;

/// The rounds without a PUT behind which the owner's maintenance has ended what it owes.
const SETTLED: u32 = 2_000;

/// The metadata bytes that an owner's plan counts beside the body of its largest object.
const METADATA: u32 = 64;

/// How long a published object lives: an hour, past the end of every run.
const LIFE_MS: u32 = 3_600_000;

/// One client fills a new volume of `kind` with objects of the largest size and their metadata. The device grants the
/// shares of an Identify answer of `commands` commands, or those of its facts for `None`. Returns the objects that
/// maintenance evicted once `objects` of them were published and the volume stood still, and once one more was, and
/// the writes that the start holds open at the most.
fn evicted_at(
    config: &Config,
    (kind, commands): (DeviceKind, Option<u32>),
    objects: u64,
) -> ([u64; 2], u32) {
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
    let body = config.object_bytes as u32;
    let object = vec![0x5A_u8; (METADATA + body) as usize];
    let (mut upload, mut published, mut still): (Upload, _, _) = (None, 0_u64, 0_u32);
    let (mut evicted, mut open_writes) = (Vec::new(), 0);
    let script = &mut |round: &mut Round<'_, '_>| {
        if evicted.len() == 2 {
            return;
        }
        open_writes = round.bounds.open_writes;
        if published < objects + evicted.len() as u64 {
            let client = &mut round.clients[0];
            // `put_for` prepares an object without metadata, so this PREPARE goes ahead of its own.
            if let Some((id, prepared @ false, _)) = &mut upload
                && client.put_outcome(*id).is_none()
            {
                let sent = client.prepare(*id, METADATA, body, LIFE_MS);
                assert!(matches!(sent, Ok(()) | Err(PrepareRefused::Phase)));
                *prepared = sent.is_ok();
                return;
            }
            let named = (turning_key(published as u32), 0);
            match put_for(client, &mut upload, named, (&object, LIFE_MS), round.now).0 {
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
    let exit = match kind {
        DeviceKind::Ebs => tenure(&plan, bytes, (Role::Fresh, &volume), (1, true), script).0,
        DeviceKind::Hdd | DeviceKind::Nvme => {
            let mut facts = match kind {
                DeviceKind::Hdd => hdd_facts(bytes),
                _ => nvme_facts(bytes),
            };
            if let Some(commands) = commands {
                let shares = AttachShape::shares(kind, commands);
                facts.identify.share(shares);
            }
            let serving = (1, Some(LAB));
            single_reach_serving((kind, facts), &plan, (bytes, &volume), serving, script)
        }
    };
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    (evicted.try_into().expect("two readings"), open_writes)
}

/// An operator counts his owners by the objects that the command prints. So for each kind, and with no kind named, a
/// first start over the new volume rests exactly as many: with that count published the owner has evicted none, and
/// one object more costs one. The slots bind in the third size and the units in the others. A body of 3,970 bytes
/// takes a second unit for its metadata alone, so a plan that leaves the metadata out prints more objects than the
/// volume rests. The start keeps the plan's marks also where the controller of a rotating disk gives its queue pair 64
/// entries, of which it uses 48: it then holds 16 writes open, and 29 on the 256 entries that the plan asks. A command
/// that plans an `ebs` volume with no mapped device prints more objects than the start leaves room for.
#[test]
fn a_first_start_rests_the_objects_that_the_command_prints_for_a_new_volume_and_evicts_one_for_one_more()
 {
    const MIB: u64 = 1 << 20;
    for (volume_bytes, keys_max, object_bytes) in [
        (64 * MIB, 1_024, 253_888),
        (96 * MIB, 4_096, 20_000),
        (64 * MIB, 1_024, 1_000),
        (96 * MIB, 4_096, 3_970),
    ] {
        let config = Config {
            volume_bytes,
            keys_max,
            object_bytes,
            endpoint: OWNER.endpoint,
            ..configured()
        };
        let printed = |kind: Option<DeviceKind>| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
            command.arg("plan");
            for (name, value) in [
                ("--volume-bytes", volume_bytes),
                ("--keys-max", keys_max),
                ("--object-bytes", object_bytes),
            ] {
                command.args([name, &value.to_string()]);
            }
            command.args(kind.iter().flat_map(|kind| ["--kind", kind.name()]));
            let printed = output_quiet(&mut command)
                .expect("the command starts")
                .stdout;
            let printed = String::from_utf8(printed).expect("the command prints text");
            let count = (printed.lines())
                .find_map(|line| line.strip_prefix("rest held_objects=")?.split(' ').next())
                .unwrap_or_else(|| panic!("no count at rest: {printed}"));
            count.parse::<u64>().expect("a decimal count")
        };
        assert_eq!(printed(None), printed(Some(DeviceKind::Ebs)));
        for (kind, commands, open_writes) in [
            (DeviceKind::Ebs, None, None),
            (DeviceKind::Nvme, None, None),
            (DeviceKind::Hdd, None, Some(29)),
            (DeviceKind::Hdd, Some(48), Some(16)),
        ] {
            let count = printed(Some(kind));
            let at = format!("{kind}: {volume_bytes} bytes, {keys_max} keys of {object_bytes}");
            let (evicted, open) = evicted_at(&config, (kind, commands), count);
            assert_eq!(evicted, [0, 1], "{at}, {commands:?}: {count}");
            assert!(
                open_writes.is_none_or(|writes| writes == open),
                "{at}: {open}"
            );
        }
    }
}
