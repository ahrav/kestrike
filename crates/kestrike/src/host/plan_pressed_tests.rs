use std::sync::atomic::Ordering;

use super::pace::Projected;
use super::{
    BEGUN, DeviceKind, LAB, ROUND_US, Round, SlotRun, Stepping, Upload, UploadOutcome, Volume,
    WHOLE_SLOT, configured, created, first_generation, fresh_tests, media, nvme_facts, opened,
    planned_on, put, shared_table, single, single_reach_serving, turning_key, volume_record,
};
use crate::failover::records::{Reach, UNIT_ENTRIES, VolumeRecord, delta_blocks};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::duties::capture_tests::project_members;
use crate::net::owner_tests::OWNER;

const OBJECTS: u64 = 3_000_000;
const REGION: u64 = 65_539;
const BLOCKS_A_SECOND: u64 = 13_200;
const FILLS_A_SECOND: u64 = 391_600;
const LOAD_US: u64 = 9_000_000;

#[derive(Debug, Default)]
struct Loaded {
    fills: u64,
    refused: u64,
    blocks: u64,
    uploads: u64,
    longest_us: u64,
    least_left: u64,
}

#[test]
fn an_nvme_owner_s_uploads_go_on_through_each_pass_that_a_journal_of_13_200_blocks_a_second_presses()
 {
    let _memory = super::holding_mib(1_350);
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_bytes: 4 << 30,
        keys_max: OBJECTS,
        object_bytes: 1_000,
        engine_bytes: 1 << 33,
        ..configured()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the sizing plans");
    let layout = plan.layout();
    assert_eq!(delta_blocks(&layout), REGION, "premise");
    let record = VolumeRecord {
        layout,
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let _projected = Projected;
    project_members(Some(OBJECTS));
    let units = 1 + OBJECTS.div_ceil(UNIT_ENTRIES) as u32;
    let each = SlotRun {
        each: true,
        ..SlotRun::default()
    };
    WHOLE_SLOT.set(Some((units, each)));
    let object = vec![0x5A_u8; 1_000];
    let mut loaded = Loaded {
        least_left: u64::MAX,
        ..Loaded::default()
    };
    let (mut rounds, mut open, mut began) = (0_u64, false, None::<(u64, u64)>);
    let (mut upload, mut key, mut ended_at): (Upload, u32, u64) = (None, 0, 0);
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        round.control.clear_capture();
        if round.stop.load(Ordering::Relaxed) {
            return;
        }
        rounds += 1;
        if !open {
            open = rounds.is_multiple_of(50) && opened(&volume);
            return;
        }
        let log = (round.storage).with_suffix(|log| (log.head(), log.headroom()));
        let Ok((head, Some((left, _)))) = log else {
            return;
        };
        volume.blank_behind(&layout, now);
        let (from, first) = *began.get_or_insert((now, head));
        if ended_at == 0 {
            ended_at = now;
        }
        loaded.blocks = head - first;
        loaded.least_left = loaded.least_left.min(left);
        let offered = (now - from) * FILLS_A_SECOND / 1_000_000;
        while loaded.fills + loaded.refused < offered {
            match round.storage.probe_fill(now * 1_000) {
                Some(Ok(_)) => loaded.fills += 1,
                _ => loaded.refused += 1,
            }
        }
        let named = (turning_key(key), 0);
        let outcome = put(&mut round.clients[0], &mut upload, named, &object, now).0;
        if let Some(outcome) = outcome {
            key += 1;
            if outcome == UploadOutcome::Published {
                loaded.uploads += 1;
                loaded.longest_us = loaded.longest_us.max(now - ended_at);
                ended_at = now;
            }
        }
        loaded.longest_us = loaded.longest_us.max(now - ended_at);
        if now - from >= LOAD_US {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        store_us: 5_000,
        ..LAB
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held = (config.volume_bytes, &volume);
    let exit = single_reach_serving(device, &plan, held, (1, Some(stepping)), script);
    assert_eq!(exit, Exit::Stopped, "{loaded:?}");
    let passes = BEGUN.take().len();
    assert!(
        passes >= 3 && loaded.blocks >= 2 * REGION - REGION / 2,
        "premise: two passes ran beside the load: {passes} begun, {loaded:?}"
    );
    assert!(
        loaded.longest_us <= 200 * ROUND_US && loaded.refused == 0,
        "a pass of {units} units that outlasts half of the region at {BLOCKS_A_SECOND} blocks a second leaves no room \
         for a record until its publication: {loaded:?}"
    );
}
