use std::sync::atomic::Ordering;

use super::{
    BEGUN, DeviceKind, LAB, Round, SlotRun, Stage, Stepping, Volume, WHOLE_SLOT, configured,
    created, first_generation, fresh_tests, media, nvme_facts, opened, planned_on, shared_table,
    single, single_reach_serving, volume_record,
};
use crate::failover::records::{FIRST_SLOT_UNIT, Reach, UNIT_ENTRIES, VolumeRecord, delta_blocks};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::duties::capture_tests::project_members;
use crate::host::serve::loop_tests::{ROUND_US, journal_units};
use crate::net::owner_tests::OWNER;
use crate::storage::SuffixRefusal;

const REGION: u64 = 65_539;
const OBJECTS: u64 = 1_780_000;
const LAID_AT: u64 = 69_500;
const ENDS_AT: u64 = 200_000;
const CALM_US: u64 = 300;

struct Load {
    fills_a_second: u64,
    slow_from: u64,
    slow_us: u64,
}

#[derive(Debug)]
struct Pass {
    began_us: u64,
    left: u64,
    cut: u64,
    took_us: u64,
    free: u64,
}

#[derive(Debug)]
struct Laid {
    exit: Exit,
    passes: Vec<Pass>,
    refused: u64,
    first_refused_at: Option<u64>,
    other: u64,
}

struct Projected;

impl Drop for Projected {
    fn drop(&mut self) {
        project_members(None);
        WHOLE_SLOT.set(None);
        BEGUN.take();
    }
}

fn laid_then_evicting(load: &Load) -> Laid {
    let _memory = super::holding_mib(530);
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_bytes: 1 << 30,
        keys_max: OBJECTS,
        object_bytes: 1 << 10,
        engine_bytes: 1 << 32,
        ..configured()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the sizing plans");
    assert_eq!(delta_blocks(&plan.layout()), REGION, "premise");
    let slots = FIRST_SLOT_UNIT..journal_units(&plan.layout()).start;
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let _projected = Projected;
    project_members(Some(0));
    let each = SlotRun {
        each: true,
        ..SlotRun::default()
    };
    WHOLE_SLOT.set(Some((1, each)));
    let (mut rounds, mut open, mut from) = (0_u64, false, None::<u64>);
    let (mut fills, mut refused, mut other) = (0_u64, 0_u64, 0_u64);
    let (mut first_refused_at, mut cut, mut published) = (None, 0_u64, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        round.control.clear_capture();
        round.control.advance_to(now);
        let log = (round.storage).with_suffix(|log| (log.head(), log.headroom(), log.is_open()));
        let (head, room, logs) = log.expect("the capture mutex is free ahead of the poll");
        let full = head >= LAID_AT;
        let late_us = match head >= load.slow_from {
            true => load.slow_us,
            false => CALM_US,
        };
        let until = now - ROUND_US + late_us;
        let ready = round.control.ready(Stage::Post);
        for (token, candidate) in ready.into_iter().zip(round.control.candidates(Stage::Post)) {
            let [.., high, mid, low] = candidate.0;
            if slots.contains(&u64::from(u32::from_be_bytes([0, high, mid, low]))) {
                let _already_delayed = round.control.try_delay(token, until);
            }
        }
        if round.stop.load(Ordering::Relaxed) {
            return;
        }
        rounds += 1;
        if !open {
            open = logs && rounds.is_multiple_of(50) && opened(&volume);
            return;
        }
        if volume.shard().cut != cut {
            let free = (cut + REGION).saturating_sub(head);
            cut = volume.shard().cut;
            published.push((now, cut, free));
        }
        let began = *from.get_or_insert(now);
        volume.blank_behind(&plan.layout(), now);
        while fills < (now - began) * load.fills_a_second / 1_000_000 {
            fills += 1;
            match round.storage.probe_fill(now * 1_000) {
                Some(Ok(_)) => round.storage.probe_evicted(u64::from(full)),
                Some(Err(SuffixRefusal::Capacity)) => {
                    refused += 1;
                    first_refused_at.get_or_insert((head, room));
                }
                _ => other += 1,
            }
        }
        let members = OBJECTS * head.min(LAID_AT) / LAID_AT;
        project_members(Some(members));
        WHOLE_SLOT.set(WHOLE_SLOT.get().map(|(units, run)| match run.running {
            true => (units, run),
            false => (1 + members.div_ceil(UNIT_ENTRIES) as u32, run),
        }));
        if head >= ENDS_AT {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        store_us: 20_000,
        ..LAB
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held = (config.volume_bytes, &volume);
    let exit = single_reach_serving(device, &plan, held, (1, Some(stepping)), script);
    let begun = BEGUN.take().into_iter().skip(1).zip(published);
    let passes = begun.map(|((began_us, left), (ended_us, cut, free))| Pass {
        began_us,
        left,
        cut,
        took_us: ended_us - began_us,
        free,
    });
    Laid {
        exit,
        passes: passes.collect(),
        refused,
        first_refused_at: first_refused_at.map(|(head, _)| head),
        other,
    }
}

#[test]
fn an_nvme_owner_begins_each_pass_with_half_its_region_left_and_refuses_no_fill_as_its_passes_grow_beside_evictions()
 {
    // A pass stages its commands beside a suffix step, so the drive answers a command in 1.8 and 2.3 ms for the
    // passes that 1.1 and 1.3 ms gave while a pass stood still for each step.
    let rows = [
        (
            "closed fills",
            95_000,
            LAID_AT,
            2_300,
            2,
            (7_300, 4_180),
            2_250,
        ),
        (
            "the first pass beside evictions grows",
            93_300,
            81_000,
            1_800,
            2,
            (6_200, 4_110),
            7_280,
        ),
        (
            "a later pass grows",
            93_300,
            118_000,
            1_800,
            3,
            (6_200, 4_110),
            7_280,
        ),
    ];
    super::on_threads(
        rows,
        |(name, fills_a_second, slow_from, slow_us, grown, (most_ms, blocks_a_second), floor)| {
            let load = Load {
                fills_a_second,
                slow_from,
                slow_us,
            };
            let laid = laid_then_evicting(&load);
            assert_eq!(laid.exit, Exit::Stopped, "{name}: {laid:?}");
            let passes = &laid.passes;
            assert!(
                passes.len() >= 5
                    && passes[1].cut < LAID_AT
                    && LAID_AT < passes[0].cut + REGION - passes[1].free
                    && passes[grown].took_us > passes[grown - 1].took_us + 900_000,
                "premise, {name}: the second pass begins where the table has doubled, ahead of the first eviction, and \
             ends behind it, and pass {grown} takes a second longer than the one before it: {laid:?}"
            );
            assert_eq!(
                (laid.first_refused_at, laid.refused, laid.other),
                (None, 0, 0),
                "{name}: no fill meets a full region: {laid:?}"
            );
            assert!(
                32_769 - most_ms * blocks_a_second / 1_000 >= floor
                    && (passes[grown..].iter())
                        .all(|pass| pass.took_us <= most_ms * 1_000 && pass.free >= floor),
                "{name}: half of the region holds 32,769 blocks, and a pass of {most_ms} ms at the most takes \
             {blocks_a_second} a second of them: {laid:?}"
            );
            assert!(
                passes[grown + 1..].iter().all(|pass| pass.left <= 32_769),
                "{name}: a pass that lets in less than half of the region begins no earlier than with that half left: \
             {laid:?}"
            );
        },
    );
}
