//! Plans over a volume record whose delta region is longer than any that a new volume takes.

use std::sync::atomic::Ordering;

use super::{
    Fetched, Plan, Round, UploadOutcome, Volume, configured, delta_blocks, fresh_tests, get,
    hosted, journal_at_rest, laid, object_key, planned_on, put, recorded_on, tenure, topped,
};
use crate::bind::DeviceKind;
use crate::failover::records::{Layout, Suffix};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::lane::Plane;
use crate::host::recover::Role;
use crate::net::owner_tests::OWNER;
use crate::storage::{Crc32c, IO_UNIT, SuffixLog};

const KINDS: [DeviceKind; 3] = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd];

/// An owner of `keys_max` objects of 1,024 bytes on a volume of 12,800 GiB.
fn large(keys_max: u64) -> Config {
    Config {
        keys_max,
        volume_bytes: 12_800 << 30,
        object_bytes: 1 << 10,
        engine_bytes: 8 << 30,
        ..configured()
    }
}

/// A build that lists 262,144 blocks as its longest region refuses each of these records on every kind.
#[test]
fn a_start_by_its_record_plans_up_to_1048576_delta_blocks_with_removal_slots_above_the_table_or_within_it()
 {
    // By hand: four blocks a key up to 1,048,576, and the three by which the prefix reaches a whole root unit.
    let rows = [
        (100_000, 400_003, [410_392, 409_780]),
        (262_144, 1_048_579, [1_074_860, 1_074_176]),
        (12_000_000, 1_048_579, [2_220_016, 2_219_332]),
    ];
    for (keys, blocks, units) in rows {
        let forms = [topped(keys, 1_048_576), laid(keys, 1_048_576)];
        assert_eq!(forms.map(|layout| layout.units), units, "{keys} keys");
        for (layout, kind) in forms.iter().flat_map(|form| KINDS.map(|kind| (form, kind))) {
            let plan = recorded_on(&large(keys), Some(kind), layout);
            let plan = plan.unwrap_or_else(|refused| panic!("{keys} keys on {kind}: {refused}"));
            assert_eq!(plan.layout(), *layout, "{keys} keys on {kind}");
            assert_eq!(delta_blocks(layout), blocks, "{keys} keys");
        }
    }
}

/// Two rates of an `io2` volume and 42,000,000 keys, whose two passes let in more than 262,144 blocks. By hand, 1,048,576
/// blocks are a 64th of 256 GiB, and the stated bytes carry them in 1.1 of the 6 seconds: the volume's space and rate allow
/// that length on 256 GiB, and on one unit less the space refuses it. A build that lets a new volume take each length that
/// its start reads lays it out in the first row.
#[test]
fn a_build_that_plans_a_recorded_region_of_1048576_blocks_lays_out_262144_under_the_same_configuration()
 {
    for volume_bytes in [256 << 30, (256 << 30) - 4_096] {
        let config = Config {
            volume_bytes,
            volume_iops: Some(64_000),
            volume_bytes_per_sec: Some(4_000_000_000),
            ..large(42_000_000)
        };
        let new = planned_on(&config, DeviceKind::Ebs).expect("the sizing plans");
        assert_eq!(new.layout(), topped(42_000_000, 262_144), "{volume_bytes}");
        let longer = topped(42_000_000, 1_048_576);
        let stands = recorded_on(&config, Some(DeviceKind::Ebs), &longer);
        assert_eq!(stands.expect("the record plans").layout(), longer);
    }
}

/// The largest table that a storage indexes, the largest volume that it places objects on and, on `ebs`, the highest
/// rates that an owner's file can state.
#[test]
fn no_new_volume_of_any_kind_takes_more_than_262144_delta_blocks() {
    let keys_max = (1 << 31) - 2 - 64;
    let volume_bytes = (1 << 37) * 4_096;
    for kind in KINDS {
        let rate = (kind == DeviceKind::Ebs).then_some(u64::MAX);
        let new = |keys_max, volume_bytes| {
            let config = Config {
                keys_max,
                volume_bytes,
                object_bytes: 1 << 10,
                engine_bytes: 1 << 46,
                volume_iops: rate,
                volume_bytes_per_sec: rate,
                ..configured()
            };
            planned_on(&config, kind).map(|plan| delta_blocks(&plan.layout()))
        };
        assert_eq!(new(keys_max, volume_bytes).ok(), Some(262_147), "{kind}");
        let past = [
            (keys_max + 1, volume_bytes),
            (keys_max, volume_bytes + 4_096),
        ];
        let past = past.map(|(keys, bytes)| new(keys, bytes).ok());
        assert_eq!(past, [None, None], "premise: {kind} plans none larger");
    }
}

/// The bounds of a tenure's log in blocks (uncertified, queue, step, margin), the blocks left at which a pass starts,
/// and the blocks above a standing checkpoint with which an exit takes no pass.
fn held(plan: &Plan, config: &Config) -> ((u64, usize, u64, u64), u64, u64) {
    let plane = Plane(Box::new(fresh_tests::plane()));
    let serving = plan.serving(plane, config.periods, hosted(plan, &Default::default()));
    let (bounds, layout) = (serving.bounds, plan.layout());
    assert_eq!(bounds.admitted_over(delta_blocks(&layout)), Ok(()));
    let own = Suffix {
        session: 1,
        start: 0,
        certified: 0,
        end: bounds.step,
    };
    let mut log = SuffixLog::default();
    let shard = fresh_tests::shard_record(0).shard;
    assert!(log.open((Crc32c::detect(), shard), (bounds.limits, &layout), own, 0));
    let (_, _, pass) = serving.capture.expect("an owner captures");
    let limits = bounds.limits;
    let blocks = (
        limits.uncertified,
        limits.queue_blocks,
        bounds.step,
        bounds.margin,
    );
    (blocks, log.exit_reach(), pass.defer_blocks)
}

#[test]
fn a_plan_over_1048579_delta_blocks_starts_its_passes_at_half_of_them_and_is_charged_for_their_records()
 {
    let config = large(8_700_000);
    let plan = |layout: Layout| {
        let plan = recorded_on(&config, Some(DeviceKind::Hdd), &layout);
        plan.expect("the record plans")
    };
    let today = plan(topped(8_700_000, 262_144));
    let longer = plan(topped(8_700_000, 1_048_576));
    // The row of 2,048 uncertified blocks asks 8,192 of a region, and a longer one moves no bound of the log.
    let row = (2_048, 1_100, 2_048, 1_024);
    assert_eq!(held(&today, &config), (row, 131_073, 65_536));
    assert_eq!(held(&longer, &config), (row, 524_289, 262_144));
    // By hand: a pass writes 212,197 units at 122,071 ns and walks 8,700,000 objects at 840 ns, 33.211 s, and the region
    // holds the blocks of two.
    let rates = [&today, &longer].map(Plan::region_blocks_a_second);
    assert_eq!(rates, [3_946, 15_786]);
    // By hand, over 786,432 blocks more: 192 bytes a block. A block has 3,980 bytes of payload. Behind a removal by name
    // and a live object for each of 8,707,080 slots, 8 and 73 bytes of it, and 262,144 extents of 8, the shorter region
    // has room for 4,602,390 later fills of 73. The longer one holds all that three of four tenures can bring, 21,518,850
    // more at 260 bytes of memory, and then the whole identity of each removal, 96 bytes more. The volume has as many
    // payload units fewer, so four maps of one bit a unit take 98,304 bytes less each, and a list of four bytes for each
    // 256 units takes 12,288 less.
    let more = 786_432 * 192 + 21_518_850 * 260 + 8_707_080 * 96 - 4 * 98_304 - 12_288;
    assert_eq!(more, 6_581_370_120);
    // A start's allowance is its charges and a 32nd of them.
    let charges = [&longer, &today].map(|plan| plan.allowance() - plan.allowance() / 33);
    assert_eq!(charges[0] - charges[1], more);
}

/// The bytes of a PUT name its key and its version, so a served object says which PUT it is of.
fn object(key: u8, version: u64) -> Vec<u8> {
    let mut bytes = vec![0x5A_u8; 1_024];
    bytes[0] = key;
    bytes[1..9].copy_from_slice(&version.to_le_bytes());
    bytes
}

/// A first tenure over a record of this region publishes four objects, names a checkpoint that holds them, publishes four
/// more and a second version of the first, and loses its power. The restart loads the checkpoint and reads the journal
/// behind it: each key reads back in its last version, and a PUT is published. The payload begins past 4 GiB of the
/// volume, so an owner that holds a payload's address in 32 bits fails this case, as does a journal that opens over no
/// region of more than 262,147 blocks. A plan over the same record passes both.
#[test]
fn an_owner_over_a_record_of_1048579_delta_blocks_restarts_on_its_checkpoint_and_its_journal_and_serves_each_object()
 {
    const SAVED: usize = 4;
    let config = Config {
        volume_bytes: 5 << 30,
        endpoint: OWNER.endpoint,
        ..large(262_144)
    };
    let layout = topped(config.keys_max, 1_048_576);
    assert_eq!(delta_blocks(&layout), 1_048_579);
    assert!(layout.units * IO_UNIT as u64 > 1 << 32, "{layout:?}");
    let plan = recorded_on(&config, Some(DeviceKind::Ebs), &layout).expect("the record plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let keys = 1..=2 * SAVED as u8;
    let puts: Vec<(u8, u64)> = keys.clone().map(|key| (key, 0)).chain([(1, 1)]).collect();

    let (mut upload, mut published, mut rounds) = (None, 0, 0_u64);
    let mut cut = None::<(Volume, u64)>;
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if cut.is_some() || rounds == 100_000 {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        if published == SAVED {
            // The store's record is read each hundredth round: its copy costs more than a round.
            let record = (rounds % 100 == 0).then(|| volume.shard());
            if record.is_none_or(|record| record.ancestry.as_slice().is_empty()) {
                return;
            }
        }
        if let Some(&(key, version)) = puts.get(published) {
            let (client, bytes) = (&mut round.clients[0], object(key, version));
            let key = (object_key(key), version);
            if let Some(outcome) = put(client, &mut upload, key, &bytes, round.now).0 {
                assert_eq!(outcome, UploadOutcome::Published, "PUT {published}");
                published += 1;
            }
        } else if journal_at_rest(round) {
            let head = round.storage.with_suffix(|log| log.head());
            round.control.cut(7);
            cut = Some((volume.copied(), head.expect("the log")));
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (_, warm) = tenure(&plan, config.volume_bytes, fresh, (1, true), script);
    assert!(!warm, "a new volume holds no checkpoint");
    let (cut, head) = cut.expect("the power was cut behind the last PUT");
    let record = cut.shard();
    let units = record.checkpoint.map(|named| named.units);
    assert!(
        units == Some(2) && record.cut < head,
        "premise: the checkpoint has a unit of entries behind its first, and the journal blocks behind its cut: {record:?}, \
         {head}"
    );

    let (mut fetch, mut served, mut rounds) = (None, Vec::new(), 0_u64);
    let (mut upload, mut taken) = (None, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        let client = &mut round.clients[0];
        if let Some(key) = keys.clone().nth(served.len()) {
            served.extend(get(client, &mut fetch, object_key(key), round.now));
        } else if taken.is_none() {
            let key = (object_key(2), 1);
            taken = put(client, &mut upload, key, &object(2, 1), round.now).0;
        }
        if taken.is_some() || rounds == 10_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let restart = (Role::Restart, &cut);
    let (exit, warm) = tenure(&plan, config.volume_bytes, restart, (1, true), script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    let last = |key| (Fetched::Complete, object(key, u64::from(key == 1)));
    assert!(
        served == keys.map(last).collect::<Vec<_>>(),
        "{} served",
        served.len()
    );
    assert_eq!(taken, Some(UploadOutcome::Published));
}
