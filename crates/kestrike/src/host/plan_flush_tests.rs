//! These tests relate each device kind's suffix flush age to the number of journal blocks a fixed sequence of
//! changes occupies.

use std::sync::atomic::Ordering;

use super::{
    AskedTwice, BlockAChange, CEILING_ROUNDS, LAB, PUTS, Plan, Reach, Round, SLOTS, STORE_STOPPED,
    Stage, Status, Stepping, Volume, VolumeRecord, configured, created, first_generation,
    fresh_tests, get, hosted, journal_at_rest, laid, media, nvme_facts, opened, planned,
    planned_on, put, recorded_on, shared_table, single, single_reach_served, single_reach_serving,
    tenure, tenure_under, topped, uploads, volume_record,
};
use crate::bind::DeviceKind;
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, delta_blocks};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::lane::Plane;
use crate::host::plan::{SUFFIX, SUFFIX_SMALL};
use crate::host::recover::Role;
use crate::host::serve::loop_tests::journal_units;
use crate::net::owner_tests::OWNER;
use crate::net::{Outcome as Fetched, RequestId, SessionState, UploadOutcome};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::owner_fixture::set_clock;
use crate::storage::{CacheVersion, SuffixRefusal, SuffixShort};

/// `None` plans a shared volume.
fn bounds_of(config: &Config, kind: Option<DeviceKind>) -> SuffixBounds {
    let plan = match kind {
        Some(kind) => planned_on(config, kind),
        None => planned(config),
    };
    let plan = plan.expect("the configuration plans");
    let plane = Plane(Box::new(fresh_tests::plane()));
    let hosted = hosted(&plan, &std::rc::Rc::default());
    plan.serving(plane, config.periods, hosted).bounds
}

#[test]
fn a_plan_seals_a_suffix_block_at_250_microseconds_on_nvme_at_two_milliseconds_on_ebs_and_at_one_nanosecond_on_hdd()
 {
    let config = configured();
    let nvme = bounds_of(&config, Some(DeviceKind::Nvme));
    assert_eq!(
        (nvme.limits.flush_ns, nvme.limits.rest_ns),
        (250_000, 50_000_000)
    );
    assert_eq!(SUFFIX.limits.rest_ns, 50_000_000);
    let gathered = SuffixBounds {
        limits: SuffixLimits {
            flush_ns: 2_000_000,
            rest_ns: 10_000_000,
            ..SUFFIX.limits
        },
        ..SUFFIX
    };
    for kind in [None, Some(DeviceKind::Ebs)] {
        assert_eq!(bounds_of(&config, kind), gathered, "{kind:?}");
    }
    let hdd = bounds_of(&config, Some(DeviceKind::Hdd));
    assert_eq!((hdd.limits.flush_ns, hdd.limits.rest_ns), (1, 50_000_000));
}

#[test]
fn an_hdd_plan_queues_256_blocks_and_holds_256_uncertified_over_a_region_of_1024_blocks_or_more() {
    let sized = |keys_max| {
        let config = Config {
            keys_max,
            ..configured()
        };
        let plan = planned_on(&config, DeviceKind::Hdd).expect("the configuration plans");
        let region = crate::failover::records::delta_blocks(&plan.layout());
        (region, bounds_of(&config, Some(DeviceKind::Hdd)))
    };
    let wide = SuffixBounds {
        limits: SuffixLimits {
            queue_blocks: 256,
            uncertified: 256,
            ..SUFFIX.limits
        },
        step: 256,
        margin: 128,
    };
    assert_eq!(SUFFIX.limits.queue_blocks, 8);
    assert_eq!(sized(256), (1027, wide));
    assert_eq!(sized(255), (1023, SUFFIX_SMALL));
    assert_eq!(wide.admitted(), Ok(()));
}

/// The region of a plan of `keys_max` keys on `kind` and its bounds: the blocks above the certified end, the queue,
/// the step and the margin, then the flush age.
fn sized(keys_max: u64, kind: Option<DeviceKind>) -> (u64, (u64, usize, u64, u64), u64) {
    let config = Config {
        keys_max,
        ..configured()
    };
    let plan = match kind {
        Some(kind) => planned_on(&config, kind),
        None => planned(&config),
    };
    let plan = plan.expect("the configuration plans");
    let region = crate::failover::records::delta_blocks(&plan.layout());
    let bounds = bounds_of(&config, kind);
    let limits = bounds.limits;
    let blocks = (
        limits.uncertified,
        limits.queue_blocks,
        bounds.step,
        bounds.margin,
    );
    assert_eq!(
        bounds.admitted_over(region),
        Ok(()),
        "{keys_max} keys on {kind:?}"
    );
    (region, blocks, u64::from(limits.flush_ns))
}

const WIDE: (u64, usize, u64, u64) = (256, 8, 256, 128);
const SMALL_ROW: (u64, usize, u64, u64) = (64, 8, 64, 32);

#[test]
fn a_plan_of_every_kind_holds_256_uncertified_blocks_a_step_of_256_and_a_margin_of_128_over_a_region_of_1024_blocks_or_more()
 {
    assert_eq!(2 * (256 + 128) + 256, 1_024);
    let queued = (WIDE.0, 256, WIDE.2, WIDE.3);
    let kinds = [
        (None, WIDE, 2_000_000),
        (Some(DeviceKind::Ebs), WIDE, 2_000_000),
        (Some(DeviceKind::Hdd), queued, 1),
        (Some(DeviceKind::Nvme), WIDE, 250_000),
    ];
    for (kind, wide, flush_ns) in kinds {
        assert_eq!(sized(256, kind), (1_027, wide, flush_ns), "{kind:?}");
        assert_eq!(sized(255, kind), (1_023, SMALL_ROW, flush_ns), "{kind:?}");
        assert_eq!(sized(64, kind), (259, SMALL_ROW, flush_ns), "{kind:?}");
    }
}

/// A row of 2,048 uncertified blocks has a step of 2,048 blocks and a margin of 1,024 blocks and requires a region
/// of at least `2 * (2,048 + 1,024) + 2,048` blocks. `delta_blocks` returns `4 * keys_max + 3`, so 2,048 keys is
/// the minimum for a region of at least 8,192 blocks.
#[test]
fn each_kind_s_plan_holds_2048_uncertified_blocks_over_a_region_of_8192_blocks_or_more_and_queues_128_on_nvme_1100_on_hdd_and_8_on_a_volume_with_no_stated_rate()
 {
    assert_eq!(2 * (2_048 + 1_024) + 2_048, 8_192);
    let nvme = Some(DeviceKind::Nvme);
    let row = (2_048, 128, 2_048, 1_024);
    assert_eq!(sized(4_096, nvme), (16_387, row, 250_000));
    assert_eq!(sized(2_048, nvme), (8_195, row, 250_000));
    assert_eq!(sized(2_047, nvme), (8_191, WIDE, 250_000));
    let hdd = Some(DeviceKind::Hdd);
    let row = (2_048, 1_100, 2_048, 1_024);
    assert_eq!(sized(4_096, hdd), (16_387, row, 1));
    assert_eq!(sized(2_048, hdd), (8_195, row, 1));
    let queued = (WIDE.0, 256, WIDE.2, WIDE.3);
    assert_eq!(sized(2_047, hdd), (8_191, queued, 1));
    let row = (2_048, 8, 2_048, 1_024);
    for kind in [None, Some(DeviceKind::Ebs)] {
        assert_eq!(sized(4_096, kind), (16_387, row, 2_000_000), "{kind:?}");
        assert_eq!(sized(2_048, kind), (8_195, row, 2_000_000), "{kind:?}");
        assert_eq!(sized(2_047, kind), (8_191, WIDE, 2_000_000), "{kind:?}");
    }
}

/// A volume that leaves a rate out keeps its queue of 8 beside one block a command.
#[test]
fn an_ebs_plan_queues_32_blocks_where_both_rates_of_its_volume_are_stated_and_8_where_one_is_left_out()
 {
    let (operations, bytes) = (Some(64_000), Some(4_000_000_000));
    let rows = [
        ((operations, bytes), 32),
        ((operations, None), 8),
        ((None, bytes), 8),
        ((None, None), 8),
    ];
    for ((volume_iops, volume_bytes_per_sec), queue) in rows {
        let config = Config {
            keys_max: 4_096,
            volume_iops,
            volume_bytes_per_sec,
            ..configured()
        };
        for kind in [None, Some(DeviceKind::Ebs)] {
            let limits = bounds_of(&config, kind).limits;
            assert_eq!(
                (limits.uncertified, limits.queue_blocks),
                (2_048, queue),
                "{kind:?} under {volume_iops:?} and {volume_bytes_per_sec:?}"
            );
        }
    }
}

#[test]
fn a_new_volume_s_plan_lays_out_four_delta_blocks_a_key_up_to_65536_on_nvme_and_on_hdd_and_up_to_16384_on_ebs()
 {
    assert_eq!(
        (4 * 4_096 + 3, 4 * 16_383 + 3, 4 * 16_384 + 3),
        (16_387, 65_535, 65_539)
    );
    let rows = [
        (DeviceKind::Nvme, (2_048, 128, 2_048, 1_024), 250_000),
        (DeviceKind::Hdd, (2_048, 1_100, 2_048, 1_024), 1),
    ];
    for (kind, row, flush_ns) in rows {
        let kind = Some(kind);
        assert_eq!(sized(16_383, kind), (65_535, row, flush_ns), "{kind:?}");
        assert_eq!(sized(16_384, kind), (65_539, row, flush_ns), "{kind:?}");
        assert_eq!(sized(65_536, kind), (65_539, row, flush_ns), "{kind:?}");
    }
    let row = (2_048, 8, 2_048, 1_024);
    for kind in [None, Some(DeviceKind::Ebs)] {
        assert_eq!(sized(16_384, kind), (16_387, row, 2_000_000), "{kind:?}");
        assert_eq!(sized(65_536, kind), (16_387, row, 2_000_000), "{kind:?}");
    }
}

fn vetted(plan: &Plan, layout: Layout) -> Result<(), String> {
    let shard = match plan.reach {
        Reach::Shared => fresh_tests::shard_record(0),
        reach => single(fresh_tests::shard_record(0), reach),
    };
    let volume = VolumeRecord {
        layout,
        ..volume_record()
    };
    plan.vet(&volume, &shard)
}

#[test]
fn a_plan_by_the_record_plans_each_layout_of_up_to_16384_delta_blocks_on_every_kind_and_vets_it() {
    assert_eq!(
        (laid(1_024, 16_384).units, laid(16_384, 16_384).units),
        (4_220, 18_008)
    );
    let keys = [
        1, 64, 255, 256, 1_024, 4_095, 4_096, 4_097, 8_000, 16_383, 16_384, 65_536,
    ];
    let kinds = [
        None,
        Some(DeviceKind::Ebs),
        Some(DeviceKind::Nvme),
        Some(DeviceKind::Hdd),
    ];
    for keys_max in keys {
        let config = Config {
            keys_max,
            ..configured()
        };
        let first = laid(keys_max, 16_384);
        let region = (4 * keys_max).clamp(256, 16_384) + 3;
        assert_eq!(delta_blocks(&first), region, "{keys_max} keys");
        let shared = planned(&config).expect("the sizing plans on a shared volume");
        assert_eq!(shared.layout(), topped(keys_max, 16_384), "{keys_max} keys");
        for kind in kinds {
            let plan = recorded_on(&config, kind, &first);
            let plan =
                plan.unwrap_or_else(|refused| panic!("{keys_max} keys on {kind:?}: {refused}"));
            assert_eq!(plan.layout(), first, "{keys_max} keys on {kind:?}");
            assert_eq!(vetted(&plan, first), Ok(()), "{keys_max} keys on {kind:?}");
            let plane = Plane(Box::new(fresh_tests::plane()));
            let hosted = hosted(&plan, &std::rc::Rc::default());
            let bounds = plan.serving(plane, config.periods, hosted).bounds;
            assert_eq!(
                bounds.admitted_over(region),
                Ok(()),
                "{keys_max} keys on {kind:?}"
            );
        }
    }
}

#[test]
fn a_plan_by_the_record_admits_16384_65536_and_262144_delta_blocks_on_every_kind_and_refuses_32768_with_its_blocks()
 {
    let config = Config {
        keys_max: 16_384,
        ..configured()
    };
    let (first, between, new) = (
        laid(16_384, 16_384),
        laid(16_384, 32_768),
        laid(16_384, 65_536),
    );
    assert_eq!(
        (first.units, between.units, new.units),
        (18_008, 34_392, 67_160)
    );
    let wide = Config {
        keys_max: 65_536,
        volume_bytes: 4 << 30,
        ..configured()
    };
    let longest = [laid(65_536, 262_144), topped(65_536, 262_144)];
    assert_eq!(longest.map(|layout| delta_blocks(&layout)), [262_147; 2]);
    let kinds = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd].map(Some);
    for kind in kinds.into_iter().chain([None]) {
        for layout in longest {
            let plan = recorded_on(&wide, kind, &layout).expect("the record plans");
            assert_eq!(plan.layout(), layout, "{kind:?}");
        }
    }
    let words = |recorded: Layout, planned: Layout, way: &str| {
        format!(
            "the volume record holds another layout than the plan's: {recorded:?} against {planned:?}; {way}"
        )
    };
    let unplanned = |blocks: u64| {
        format!(
            "no `keys_max` plans the recorded layout at this `object_bytes`; its delta region holds {blocks} \
             blocks"
        )
    };
    let by_record = |most: u64, made: u64| {
        format!(
            "a `keys_max` of 16384 plans the recorded layout under a delta region of up to {most} blocks, \
             which this plan's device kind admits beside this plan's {made}: a start that plans by its \
             volume's record (`Plan::recorded`) plans it"
        )
    };
    let top = topped(16_384, 65_536);
    let among = "a `keys_max` of 16384 plans the recorded layout with the slots of its removals among its \
        `keys_max` and 64 entries and a delta region of up to 16384 blocks, a form this plan's device kind \
        admits beside this plan's: a start that plans by its volume's record (`Plan::recorded`) plans it";
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let fresh = planned_on(&config, kind).expect("the sizing plans");
        assert_eq!(fresh.layout(), top, "{kind:?}");
        assert_eq!(vetted(&fresh, top), Ok(()), "{kind:?}");
        assert_eq!(
            vetted(&fresh, first),
            Err(words(first, top, among)),
            "{kind:?}"
        );
        for layout in [first, new, top] {
            let plan = recorded_on(&config, Some(kind), &layout).expect("the record plans");
            assert_eq!(plan.layout(), layout, "{kind:?}");
            assert_eq!(vetted(&plan, layout), Ok(()), "{kind:?}");
        }
        let kept = recorded_on(&config, Some(kind), &first).expect("the record plans");
        assert_eq!(
            vetted(&kept, new),
            Err(words(new, first, &by_record(65_536, 16_384))),
            "{kind:?}"
        );
        let refused =
            recorded_on(&config, Some(kind), &between).expect_err("no region lays it out");
        assert_eq!(refused.keys, ["keys_max", "object_bytes"], "{kind:?}");
        assert_eq!(
            refused.refusal,
            words(between, top, &unplanned(32_771)),
            "{kind:?}"
        );
        assert_eq!(
            vetted(&fresh, between),
            Err(words(between, top, &unplanned(32_771))),
            "{kind:?}"
        );
    }
    for kind in [None, Some(DeviceKind::Ebs)] {
        let fresh = match kind {
            Some(kind) => planned_on(&config, kind),
            None => planned(&config),
        };
        let fresh = fresh.expect("the sizing plans");
        assert_eq!(
            fresh.layout(),
            topped(16_384, 16_384),
            "{kind:?}: a new volume holds 16,384 blocks and the slots of its removals above its keys"
        );
        for layout in [first, new] {
            let plan = recorded_on(&config, kind, &layout).expect("the record plans");
            assert_eq!(plan.layout(), layout, "{kind:?}");
            assert_eq!(vetted(&plan, layout), Ok(()), "{kind:?}");
            let plane = Plane(Box::new(fresh_tests::plane()));
            let hosted = hosted(&plan, &std::rc::Rc::default());
            let bounds = plan.serving(plane, config.periods, hosted).bounds;
            assert_eq!(
                bounds.admitted_over(delta_blocks(&layout)),
                Ok(()),
                "{kind:?}: the tenure's suffix opens over the record's region"
            );
        }
        assert_eq!(delta_blocks(&new), 65_539);
        assert_eq!(
            vetted(&fresh, new),
            Err(words(
                new,
                topped(16_384, 16_384),
                &among.replace("up to 16384 blocks", "up to 65536 blocks")
            )),
            "{kind:?}"
        );
        let refused = recorded_on(&config, kind, &between).expect_err("no region lays it out");
        assert_eq!(refused.keys, ["keys_max", "object_bytes"], "{kind:?}");
        assert_eq!(
            refused.refusal,
            words(between, topped(16_384, 16_384), &unplanned(32_771)),
            "{kind:?}"
        );
    }
    let served = Config {
        keys_max: 16_384,
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let long = recorded_on(&served, None, &new).expect("the record plans");
    assert_eq!(
        uploads(&long, served.volume_bytes, (1, 1_024), false),
        [UploadOutcome::Published],
        "an owner opens a volume whose record holds 65,539 delta blocks and publishes on it"
    );
}

#[test]
fn a_new_volume_holds_its_removal_slots_above_its_keys_and_a_record_laid_out_without_them_plans_as_it_lies()
 {
    let rows = [
        (Some(DeviceKind::Nvme), 1_024_u64, 65_536, 68, 68, 4 + 68),
        (Some(DeviceKind::Ebs), 4_096, 16_384, 260, 260, 4 + 260),
        (
            Some(DeviceKind::Hdd),
            16_384,
            65_536,
            1_028,
            631,
            64 + 1_028,
        ),
        (None, 1_024, 16_384, 68, 34, 64),
    ];
    let marks = |plan: &Plan| {
        let volume = plan.storage.volume();
        let floor = volume.maintenance.map(|marks| marks.min_free_slots);
        (volume.slot_count as u64, floor, plan.rest.slots)
    };
    for (kind, keys_max, most, above, rests, among) in rows {
        let config = Config {
            keys_max,
            volume_bytes: 16 << 30,
            object_bytes: 4096,
            ..configured()
        };
        let (old, new) = (laid(keys_max, most), topped(keys_max, most));
        assert_eq!(new.entries - old.entries, above as u32, "{kind:?}");
        let fresh = match kind {
            Some(kind) => planned_on(&config, kind),
            None => planned(&config),
        };
        let fresh = fresh.expect("the sizing plans");
        assert_eq!(fresh.layout(), new, "{kind:?}: a new volume");
        let slots = keys_max + 64;
        assert_eq!(
            marks(&fresh),
            (slots + above, Some(64 + above as usize), rests),
            "{kind:?}: the slots above the keys stay free with the 64, so `keys_max` objects rest"
        );
        let kept = recorded_on(&config, kind, &old).expect("the earlier record plans");
        assert_eq!(
            kept.layout(),
            old,
            "{kind:?}: no start lays a volume out again"
        );
        assert_eq!(marks(&kept), (slots, Some(among), rests), "{kind:?}");
        assert_eq!(vetted(&kept, old), Ok(()), "{kind:?}");
        let by_record = recorded_on(&config, kind, &new).expect("the new record plans");
        assert_eq!(
            (by_record.layout(), marks(&by_record)),
            (new, marks(&fresh))
        );
        let named = (4 * keys_max).clamp(16_384, most);
        let words = |recorded: Layout, planned: Layout, place: &str| {
            format!(
                "the volume record holds another layout than the plan's: {recorded:?} against {planned:?}; a \
                 `keys_max` of {keys_max} plans the recorded layout with the slots of its removals {place} its \
                 `keys_max` and 64 entries and a delta region of up to {named} blocks, a form this plan's \
                 device kind admits beside this plan's: a start that plans by its volume's record \
                 (`Plan::recorded`) plans it"
            )
        };
        assert_eq!(
            vetted(&kept, new),
            Err(words(new, old, "above")),
            "{kind:?}: a plan of the earlier form refuses a record with the slots above"
        );
        assert_eq!(
            vetted(&fresh, old),
            Err(words(old, new, "among")),
            "{kind:?}"
        );
    }
    for (keys, above, most, plans) in [
        (16_384_u64, 1_028_u64, 65_536_u64, true),
        (4_096, 260, 16_384, true),
        (4_096, 260, 65_536, false),
        (1_024, 68, 16_384, false),
        (57, 7, 16_384, true),
        (58, 7, 16_384, false),
    ] {
        let earlier = laid(keys + above, most) == topped(keys, most);
        assert_eq!(
            earlier,
            plans,
            "{keys} keys under {most} blocks: `laid` is an earlier build's layout, which equals a record \
             with {above} slots above at `keys_max` {} where both delta regions stand at their limit or at \
             256 blocks",
            keys + above
        );
    }
}

const CHANGES: u64 = 700;
const APART_NS: u64 = 20_000;

/// Counts the journal blocks occupied by [`CHANGES`] REMOVEs under `bounds`, starting with the journal at rest and
/// appending one REMOVE per round. From the first REMOVE the script advances the storage's clock, which the
/// journal reads, by [`APART_NS`] a round.
fn blocks_of(bounds: SuffixBounds) -> u64 {
    let config = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the lab configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let (mut rounds, mut open) = (0_u64, false);
    let (mut from, mut taken, mut blocks) = (None::<(u64, u64, u64)>, 0_u64, None::<u64>);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !open {
            open = rounds % 50 == 0 && opened(&volume);
            if !open && rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let log = round
            .storage
            .with_suffix(|log| (log.idle(), log.head(), log.durable()));
        let (idle, head, durable) = log.expect("the capture mutex is free ahead of the poll");
        let at_rest = idle && head == durable;
        let (began, base, first) = match from {
            Some(from) => from,
            None if at_rest => *from.insert((rounds, round.now * 1_000, head)),
            None => return,
        };
        let now = base + (rounds - began) * APART_NS;
        set_clock(round.storage, &[Some(now)]);
        if taken < CHANGES {
            let appended = round.storage.probe_append(now);
            assert!(matches!(appended, Some(Ok(_))), "{taken}: {appended:?}");
            taken += 1;
        } else if at_rest {
            blocks = Some(head - first);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        bounds: Some(bounds),
        ..LAB
    };
    let fresh = (Role::Fresh, &volume);
    let serving = (1, Some(stepping));
    let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, serving, script);
    assert_eq!(exit, Exit::Stopped);
    blocks.expect("the journal came to rest behind the changes")
}

#[test]
fn changes_twenty_microseconds_apart_share_a_block_by_fourteen_on_nvme_by_two_on_hdd_and_fill_each_block_on_ebs()
 {
    let config = configured();
    let blocks = |kind| blocks_of(bounds_of(&config, kind));
    assert_eq!(blocks(Some(DeviceKind::Nvme)), CHANGES / 14);
    assert_eq!(blocks(Some(DeviceKind::Hdd)), CHANGES / 2);
    for kind in [None, Some(DeviceKind::Ebs)] {
        assert_eq!(
            blocks(kind),
            CHANGES.div_ceil(54),
            "{kind:?}: two milliseconds hold a hundred of these changes and a block holds 54 of them, so each \
             block is sealed when the 55th does not fit it and not when its first is two milliseconds old"
        );
    }
}

const PACE_ROUNDS: u64 = 1_800;
const A_ROUND: u64 = 18;

fn paced_under_a_store_of_ten_milliseconds(bounds: SuffixBounds) -> (u64, u64) {
    let config = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the lab configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let (mut rounds, mut open, mut began) = (0_u64, false, None::<u64>);
    let (mut taken, mut refused) = (0_u64, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !open {
            open = rounds % 50 == 0 && opened(&volume);
            assert!(rounds < 20 * CEILING_ROUNDS, "the suffix never opened");
            return;
        }
        let log = round
            .storage
            .with_suffix(|log| (log.idle(), log.head(), log.durable()));
        let (idle, head, durable) = log.expect("the capture mutex is free ahead of the poll");
        let began = match began {
            Some(began) => began,
            None if idle && head == durable => *began.insert(rounds),
            None => return,
        };
        if rounds >= began + PACE_ROUNDS {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        for _ in 0..A_ROUND {
            match round.storage.probe_append(round.now * 1_000) {
                Some(Ok(_)) => taken += 1,
                Some(Err(SuffixRefusal::Reserved | SuffixRefusal::Uncertified)) => refused += 1,
                other => panic!("{taken} taken, {refused} refused: {other:?}"),
            }
        }
    };
    let stepping = Stepping {
        bounds: Some(bounds),
        store_us: 10_000,
        ..LAB
    };
    let fresh = (Role::Fresh, &volume);
    let serving = (1, Some(stepping));
    let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, serving, script);
    assert_eq!(exit, Exit::Stopped);
    (taken, refused)
}

#[test]
fn under_a_store_of_ten_milliseconds_an_nvme_plan_s_bounds_refuse_no_record_of_a_block_each_third_round()
 {
    let config = configured();
    let nvme = bounds_of(&config, Some(DeviceKind::Nvme));
    let offered = PACE_ROUNDS * A_ROUND;
    assert_eq!(paced_under_a_store_of_ten_milliseconds(nvme), (offered, 0));
    let small = SuffixBounds {
        limits: SuffixLimits {
            flush_ns: nvme.limits.flush_ns,
            ..SUFFIX_SMALL.limits
        },
        ..SUFFIX_SMALL
    };
    let (taken, refused) = paced_under_a_store_of_ten_milliseconds(small);
    assert_eq!(taken + refused, offered);
    assert!(
        refused > 0,
        "premise: at this pace the bounds of a region under 1,024 blocks refuse records"
    );
}

fn start_key(n: u64) -> [u8; 32] {
    let mut key = [0x53_u8; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    key
}

fn start_object(n: u64, version: u64) -> Vec<u8> {
    let mut bytes = vec![0xC3_u8; 1024];
    bytes[..8].copy_from_slice(&n.to_le_bytes());
    bytes[8..16].copy_from_slice(&version.to_le_bytes());
    bytes
}

#[test]
fn a_restart_just_above_and_just_below_1024_delta_blocks_serves_what_a_tenure_under_the_other_bounds_published()
 {
    const KEYS: u64 = 120;
    for (keys_max, region, own, other) in [
        (256, 1_027, (256, 256, 128), SUFFIX_SMALL),
        (255, 1_023, (64, 64, 32), SUFFIX),
    ] {
        let config = Config {
            endpoint: OWNER.endpoint,
            keys_max,
            ..configured()
        };
        let plan = planned(&config).expect("the configuration plans");
        let row = format!("{keys_max} keys");
        assert_eq!(
            crate::failover::records::delta_blocks(&plan.layout()),
            region,
            "{row}"
        );
        let bounds = bounds_of(&config, None);
        let blocks = (bounds.limits.uncertified, bounds.step, bounds.margin);
        assert_eq!(blocks, own, "{row}: the plan's own bounds");
        assert_ne!(
            bounds, other,
            "{row}: the writer runs under the other bounds"
        );
        let volume = Volume::fresh(&plan, config.volume_bytes);
        let wanted = other.margin * 3 / 4;
        let (mut upload, mut sent) = (None, 0_u64);
        let mut published = std::collections::BTreeMap::new();
        let (mut cut, mut above, mut rounds) = (None::<Volume>, 0_u64, 0_u64);
        let script = &mut |round: &mut Round<'_, '_>| {
            rounds += 1;
            if cut.is_some() {
                return;
            }
            if !opened(&volume) {
                assert!(
                    rounds <= CEILING_ROUNDS + 1_000,
                    "{row}: the suffix did not open"
                );
                return;
            }
            let head = round.storage.with_suffix(|log| log.head()).unwrap_or(0);
            let certified =
                (volume.shard().ancestry.as_slice().last()).map_or(0, |own| own.certified);
            let tail = head.saturating_sub(certified);
            if upload.is_none() && sent >= KEYS && tail >= wanted {
                if journal_at_rest(round) {
                    above = tail;
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                }
                return;
            }
            let client = &mut round.clients[0];
            if client.state() != SessionState::Active {
                return;
            }
            let (n, version) = (sent % KEYS, 1 + sent / KEYS);
            let object = start_object(n, version);
            let named = (start_key(n), version);
            if let Some(outcome) = put(client, &mut upload, named, &object, round.now).0 {
                assert_eq!(outcome, UploadOutcome::Published, "{row}: PUT {sent}");
                published.insert(n, version);
                sent += 1;
            }
        };
        let writer = Stepping {
            view_us: 500_000,
            bounds: Some(other),
            ..LAB
        };
        let fresh = (Role::Fresh, &volume);
        tenure_under(&plan, config.volume_bytes, fresh, (1, Some(writer)), script);
        let cut = cut.unwrap_or_else(|| panic!("{row}: the power was cut behind {sent} PUTs"));
        assert!(
            above >= wanted && above <= other.limits.uncertified,
            "{row}: the premise: the cut leaves {above} blocks above the certified end, three quarters \
             of the writer's margin or more"
        );
        if other == SUFFIX {
            assert!(
                above > SUFFIX_SMALL.limits.uncertified,
                "{row}: the premise: the tail of {above} blocks passes the blocks the restart's own \
                 bounds hold above a certified end"
            );
        }
        let wanted: Vec<(u64, u64)> = published.into_iter().collect();
        assert_eq!(wanted.len() as u64, KEYS, "{row}");
        let (mut fetch, mut served) = (None, Vec::new());
        let (mut again, mut taken) = (None, None);
        let script = &mut |round: &mut Round<'_, '_>| {
            let client = &mut round.clients[0];
            if let Some(&(n, _)) = wanted.get(served.len()) {
                served.extend(get(client, &mut fetch, start_key(n), round.now));
                return;
            }
            if client.state() != SessionState::Active || taken.is_some() {
                return;
            }
            let object = start_object(0, u64::MAX);
            let named = (start_key(0), u64::MAX);
            if let Some(outcome) = put(client, &mut again, named, &object, round.now).0 {
                taken = Some(outcome);
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let restart = (Role::Restart, &cut);
        let ended = tenure_under(&plan, config.volume_bytes, restart, (1, Some(LAB)), script);
        assert_eq!(
            ended,
            (Exit::Stopped, true),
            "{row}: the restart loads warm"
        );
        let expected: Vec<_> = (wanted.iter())
            .map(|&(n, version)| (Fetched::Complete, start_object(n, version)))
            .collect();
        assert!(
            served == expected,
            "{row}: the restart serves each key's last published version, the tail of {above} blocks \
             above the certified end among them"
        );
        assert_eq!(
            taken,
            Some(UploadOutcome::Published),
            "{row}: the restart's tenure takes a PUT under its own bounds"
        );
    }
}

/// The fills a second the cases of a drive's rate offer. Each is a REMOVE of 73 bytes and an INSERT of 96, and a
/// block of 3,980 payload bytes holds 22 or 23 of them with their part headers, so the journal seals 4,264 blocks
/// a second: the rate at which the owner of a local drive was read, 4,250 blocks a second.
const DRIVE_FILLS: u64 = 97_000;

/// What the journal of an `nvme` owner answered the fills it was offered, and the most blocks it held past its
/// durable end.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Answered {
    offered: u64,
    taken: u64,
    queue: u64,
    ends: u64,
    queued: u64,
    /// The blocks the head passed, whether the log turned, the rounds that read the reserved end past the
    /// capacity, and the fewest blocks read between the head and the capacity.
    blocks: u64,
    turned: bool,
    past: u64,
    least_room: u64,
}

/// The `nvme` plan for 4,096 keys, whose delta region of 16,387 blocks holds the kind's row, over a fresh drive of
/// one host.
fn drive_plan() -> (Config, Plan, Volume) {
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 4_096,
        ..configured()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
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
    (config, plan, volume)
}

/// A tenure of [`drive_plan`] under [`DRIVE_FILLS`] fills a second for `span_us` microseconds, from the round that
/// finds the journal open and at rest. `bounds` replaces the plan's bounds. A store answer takes `store_us`
/// microseconds. With `stall`, each command in
/// flight `stall.0` microseconds into the fills is answered `stall.1` microseconds late; the journal's one block
/// write is among them.
fn fills_at_a_drive_s_rate(
    bounds: Option<SuffixBounds>,
    store_us: u64,
    stall: Option<(u64, u64)>,
    span_us: u64,
) -> Answered {
    let (config, plan, volume) = drive_plan();
    let (mut rounds, mut open, mut from, mut stalled) = (0_u64, false, None::<u64>, false);
    let mut answered = Answered {
        least_room: u64::MAX,
        ..Answered::default()
    };
    let mut first = None::<u64>;
    let script = &mut |round: &mut Round<'_, '_>| {
        if round.stop.load(Ordering::Relaxed) {
            return;
        }
        rounds += 1;
        if stall.is_some() {
            round.control.advance_to(round.now);
        }
        if !open {
            open = rounds % 50 == 0 && opened(&volume);
            assert!(rounds < 20 * CEILING_ROUNDS, "the suffix never opened");
            return;
        }
        let log = round
            .storage
            .with_suffix(|log| (log.idle(), log.head(), log.durable()));
        let (idle, head, durable) = log.expect("the capture mutex is free ahead of the poll");
        let began = match from {
            Some(began) => began,
            None if idle && head == durable => *from.insert(round.now),
            None => return,
        };
        let elapsed = round.now - began;
        if let Some((at_us, late_us)) = stall
            && !stalled
            && elapsed >= at_us
        {
            for token in round.control.ready(Stage::Post) {
                stalled |= (round.control)
                    .try_delay(token, round.now + late_us)
                    .is_ok();
            }
        }
        answered.queued = answered.queued.max(head - durable);
        let ends = round.storage.with_suffix(|log| {
            let (reserved, capacity) = (log.recorded().end, log.capacity());
            (
                reserved > capacity,
                capacity - head,
                log.turning().is_some(),
            )
        });
        let (past, room, turned) = ends.expect("the capture mutex is free ahead of the poll");
        answered.past += u64::from(past);
        answered.least_room = answered.least_room.min(room);
        answered.turned |= turned;
        answered.blocks = head - *first.get_or_insert(head);
        while answered.offered < elapsed * DRIVE_FILLS / 1_000_000 {
            answered.offered += 1;
            match round.storage.probe_fill(round.now * 1_000) {
                Some(Ok(_)) => answered.taken += 1,
                Some(Err(SuffixRefusal::Queue)) => answered.queue += 1,
                Some(Err(SuffixRefusal::Reserved | SuffixRefusal::Uncertified)) => {
                    answered.ends += 1;
                }
                other => panic!("{answered:?}: {other:?}"),
            }
        }
        if elapsed >= span_us {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        bounds,
        store_us,
        ..LAB
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held = (config.volume_bytes, &volume);
    let exit = single_reach_serving(device, &plan, held, (1, Some(stepping)), script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        stalled,
        stall.is_some(),
        "a command was in flight at the stall"
    );
    answered
}

/// One slow block write beside fills at a drive's rate. At 4,264 blocks a second a write of 5 ms lets 21 blocks
/// seal behind it and one of 20 ms lets 85, so the journal holds 22 and 86 blocks past its durable end, inside the
/// 128 of the `nvme` row, and refuses no fill. The row of a volume queues 8 blocks, which are 1.9 ms at that rate:
/// under it the write of 5 ms refuses fills `Queue`. The case fails on a plan that gives `nvme` that queue.
#[test]
fn one_block_write_of_5_or_of_20_milliseconds_at_a_drive_s_rate_refuses_no_fill_of_an_nvme_plan() {
    const SPAN_US: u64 = 1_000_000;
    let planned = bounds_of(&drive_plan().0, Some(DeviceKind::Nvme));
    assert_eq!(planned.limits.queue_blocks, 128);
    for (late_us, queued) in [(5_000, 21..=23), (20_000, 85..=87)] {
        let answered = fills_at_a_drive_s_rate(None, 0, Some((500_000, late_us)), SPAN_US);
        assert_eq!(
            (answered.taken, answered.queue, answered.ends),
            (answered.offered, 0, 0),
            "a block write of {late_us} microseconds: {answered:?}"
        );
        assert!(
            queued.contains(&answered.queued),
            "a block write of {late_us} microseconds: {answered:?}"
        );
    }
    let narrow = SuffixBounds {
        limits: SuffixLimits {
            queue_blocks: 8,
            ..planned.limits
        },
        ..planned
    };
    let answered = fills_at_a_drive_s_rate(Some(narrow), 0, Some((500_000, 5_000)), SPAN_US);
    assert!(
        answered.queue > 0 && answered.ends == 0 && answered.queued <= 8,
        "premise: a queue of 8 blocks refuses fills behind a block write of 5 ms: {answered:?}"
    );
}

/// The fixture's lane completes each job `store_us` microseconds after submission per store call the job issues.
/// The case sets `store_us` to 20_000 and 50_000,
/// for a store that answers in 20 and in 50 ms. A step goes out a margin under the reserved end: the `nvme` row's
/// margin of 1,024 blocks is 240 ms of the drive's rate, which holds the job that is out and the step behind it
/// at both, and the plan refuses no fill in three seconds. The row of 256 blocks, with its margin of 128, is 30
/// ms: under it a store of 20 ms refuses fills at the reserved end. The case fails on a plan that gives `nvme`
/// that row.
#[test]
fn under_a_store_that_answers_in_20_and_in_50_milliseconds_at_a_drive_s_rate_an_nvme_plan_refuses_no_fill()
 {
    const SPAN_US: u64 = 3_000_000;
    let planned = bounds_of(&drive_plan().0, Some(DeviceKind::Nvme));
    assert_eq!((planned.step, planned.margin), (2_048, 1_024));
    for store_us in [20_000, 50_000] {
        let answered = fills_at_a_drive_s_rate(None, store_us, None, SPAN_US);
        assert_eq!(
            (answered.taken, answered.queue, answered.ends),
            (answered.offered, 0, 0),
            "a job of {} microseconds: {answered:?}",
            store_us
        );
    }
    let row = SuffixBounds {
        limits: SuffixLimits {
            uncertified: SUFFIX.limits.uncertified,
            ..planned.limits
        },
        ..SUFFIX
    };
    let answered = fills_at_a_drive_s_rate(Some(row), 20_000, None, SPAN_US);
    assert!(
        answered.ends > 0 && answered.queue == 0,
        "premise: the row of 256 blocks refuses fills at its ends under a store of 20 ms: {answered:?}"
    );
}

/// What two clients' PUTs met beside fills at a drive's rate while the store or a block write stood.
#[derive(Debug)]
struct Beside {
    published: u64,
    /// The PUTs that ended `ObjectPressure`.
    refused: u64,
    /// The PUTs published while the store or the write stood, and the time of the last of them.
    standing: (u64, u64),
    /// The time from the return to the first PUT published behind it.
    first_after: Option<u64>,
    report: crate::net::PutReport,
}

/// A tenure of [`drive_plan`] in which two clients keep a PUT of 4,096 bytes each in flight while the script
/// offers the journal [`DRIVE_FILLS`] fills a second. A store answer takes 5 ms, so a job of the lane ends 10 ms
/// behind its submission. From `stands.0` to `stands.1` microseconds into the fills the store answers no job,
/// or with `write` the commands in flight at `stands.0` are answered at `stands.1`, the journal's block write
/// among them. The script stops its own fills 13 records of the widest body under the log's nearer end and 8
/// blocks under its queue bound, so the clients' PUTs alone meet either. The tenure ends 300 ms behind the return.
fn puts_beside_fills_at_a_drive_s_rate(stands: (u64, u64), write: bool) -> Beside {
    let (config, plan, volume) = drive_plan();
    let object = vec![0x5A_u8; 4_096];
    let (mut uploads, mut sent) = ([None, None], [0_u64; 2]);
    let (mut rounds, mut open, mut from, mut stalled) = (0_u64, false, None::<u64>, false);
    let (mut offered, mut published, mut refused) = (0_u64, 0_u64, 0_u64);
    let (mut standing, mut first_after) = ((0_u64, 0_u64), None::<u64>);
    let script = &mut |round: &mut Round<'_, '_>| {
        if round.stop.load(Ordering::Relaxed) {
            return;
        }
        rounds += 1;
        if write {
            round.control.advance_to(round.now);
        }
        if !open {
            open = rounds % 50 == 0 && opened(&volume);
            assert!(rounds < 20 * CEILING_ROUNDS, "the suffix never opened");
            return;
        }
        let log = round.storage.with_suffix(|log| {
            let queue = log
                .backlog(|| None)
                .map_or(0, |queue| queue.limit - queue.blocks);
            let room = log.widest_left() > 13 && queue > 8;
            (log.idle() && log.head() == log.durable(), room)
        });
        let (rests, room) = log.expect("the capture mutex is free ahead of the poll");
        let began = match from {
            Some(began) => began,
            None if rests => *from.insert(round.now),
            None => return,
        };
        let elapsed = round.now - began;
        let stands_now = (stands.0..stands.1).contains(&elapsed);
        if write && stands_now && !stalled {
            for token in round.control.ready(Stage::Post) {
                stalled |= (round.control).try_delay(token, began + stands.1).is_ok();
            }
        }
        STORE_STOPPED.set(!write && stands_now);
        while offered < elapsed * DRIVE_FILLS / 1_000_000 {
            offered += 1;
            if room {
                let taken = round.storage.probe_fill(round.now * 1_000);
                assert!(matches!(taken, Some(Ok(_))), "{elapsed}: {taken:?}");
            }
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            let named = (start_key(peer as u64), sent[peer]);
            match put(client, &mut uploads[peer], named, &object, round.now).0 {
                None => continue,
                Some(UploadOutcome::Published) => {
                    published += 1;
                    if stands_now {
                        standing = (standing.0 + 1, elapsed);
                    } else if elapsed >= stands.1 {
                        first_after.get_or_insert(elapsed - stands.1);
                    }
                }
                Some(UploadOutcome::Failed(Status::ObjectPressure)) => refused += 1,
                Some(other) => panic!("client {peer}'s PUT ended {other:?} at {elapsed}"),
            }
            sent[peer] += 1;
        }
        if elapsed >= stands.1 + 300_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        store_us: 5_000,
        ..LAB
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held = (config.volume_bytes, &volume);
    let exit = single_reach_serving(device, &plan, held, (2, Some(stepping)), script);
    STORE_STOPPED.set(false);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(stalled, write, "a command was in flight at the stall");
    Beside {
        published,
        refused,
        standing,
        first_after,
        report: PUTS.take().expect("the tenure's owner reported its PUTs"),
    }
}

#[test]
fn a_store_that_stops_for_two_seconds_holds_puts_ahead_of_their_bytes_and_admits_them_within_a_step_of_its_return()
 {
    let beside = puts_beside_fills_at_a_drive_s_rate((300_000, 2_300_000), false);
    let (puts, refused) = (&beside.report, beside.refused);
    assert_eq!(
        (puts.failed_publish, refused),
        (0, puts.refused_journal),
        "each refused PUT ended ahead of its grant: {beside:?}"
    );
    let (in_stop, last) = beside.standing;
    assert!(
        in_stop > 0 && last < 900_000,
        "the head met the standing end inside 2,048 blocks of the stop, 480 ms of the drive's rate, and the \
         clients' own 65 blocks: {beside:?}"
    );
    assert!(
        puts.record_waits <= 1 && refused == 0 && puts.journal_waits >= 2 - puts.record_waits,
        "each client's PUT waits through the 1.56 s that the end stands, except one whose fill waits at its \
         publication: {beside:?}"
    );
    assert!(
        beside
            .first_after
            .is_some_and(|after_us| after_us <= 40_000),
        "a PUT is published within four jobs of the lane behind the return: {beside:?}"
    );
    assert!(beside.published >= 2_000, "{beside:?}");
}

#[test]
fn a_block_write_that_stands_for_300_milliseconds_holds_puts_ahead_of_their_bytes_and_admits_them_at_its_end()
 {
    let beside = puts_beside_fills_at_a_drive_s_rate((300_000, 600_000), true);
    let (puts, refused) = (&beside.report, beside.refused);
    assert_eq!(
        (puts.failed_publish, refused),
        (0, puts.refused_journal),
        "each refused PUT ended ahead of its grant: {beside:?}"
    );
    assert!(refused == 0 && puts.journal_waits > 0, "{beside:?}");
    assert!(
        beside
            .first_after
            .is_some_and(|after_us| after_us <= 10_000),
        "{beside:?}"
    );
}

/// A restart behind a tenure whose reserved end stands within a step of its capacity. The `nvme` plan of 4,096 keys
/// holds a region of 16,387 blocks and reserves 2,048 at a step, 1,024 ahead of its reserved end. One client's PUTs
/// take a block each, so with the head 13,800 blocks above the cut `c` the record's last suffix ends at
/// `c + 15,360`: a whole step from there ends at `c + 17,408`, past the capacity `c + 16,387`, and the store
/// refuses such a reservation. The next tenure asks the 1,027 blocks that the capacity leaves, its log opens, and
/// the first PUT is published and an INVALIDATE of a resident is acknowledged ahead of every pass. A tenure that
/// asks the whole step opens with its log closed: the PUT ends failed for object pressure, and the INVALIDATE
/// waits until a pass has published.
#[test]
fn a_restart_whose_predecessor_reserved_within_a_step_of_the_capacity_opens_its_journal_and_takes_a_put_and_an_invalidate_at_once()
 {
    const KEYS: u64 = 8;
    const BEHIND: u64 = 13_800;
    let (config, plan, volume) = drive_plan();
    let region = crate::failover::records::delta_blocks(&plan.layout());
    assert_eq!(region, 16_387);
    let capture_of = |volume: &Volume| volume.shard().checkpoint.map_or(0, |named| named.capture);
    let (mut upload, mut sent, mut ends) = (None, 0_u64, None::<(u64, u64, u64)>);
    let script = &mut |round: &mut Round<'_, '_>| {
        if !opened(&volume) {
            return;
        }
        let record = volume.shard();
        let head = round.storage.with_suffix(|log| log.head());
        if let (Ok(head), None) = (head, upload.as_ref())
            && head >= record.cut + BEHIND
        {
            let last = record.ancestry.as_slice().last();
            ends = last.map(|last| (record.cut, head, last.end));
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let (n, version) = (sent % KEYS, 1 + sent / KEYS);
        let client = &mut round.clients[0];
        let named = (start_key(n), version);
        match put(
            client,
            &mut upload,
            named,
            &start_object(n, version),
            round.now,
        )
        .0
        {
            None => {}
            Some(UploadOutcome::Published) => sent += 1,
            Some(other) => panic!("PUT {sent} ended {other:?}"),
        }
    };
    let served = |held: (Role, &Volume),
                  stepping: Stepping,
                  script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)| {
        let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
        let serving = (1, Some(stepping));
        single_reach_served(device, &plan, config.volume_bytes, held, serving, script)
    };
    let late = Stepping {
        margin_only: true,
        ..LAB
    };
    assert_eq!(served((Role::Fresh, &volume), late, script), Exit::Stopped);
    let (cut, head, reserved) = ends.expect("the tenure stopped behind its PUTs");
    assert!(
        reserved + 2_048 > cut + region && cut + region - reserved >= 1_024,
        "premise: a whole step from the reserved end {reserved} passes the capacity of the cut {cut}, which \
         leaves the margin and more, with the head at {head}"
    );
    let last = 1 + (sent - 1) / KEYS;
    let named = capture_of(&volume);
    let (mut upload, mut put_ended, mut asked, mut acked) = (None, None, false, false);
    let (mut rounds, mut installed, mut published) = (0_u64, 0_u64, None::<bool>);
    let script = &mut |round: &mut Round<'_, '_>| {
        (rounds, installed) = (rounds + 1, round.installed);
        let client = &mut round.clients[0];
        if put_ended.is_none() {
            let fill = (start_key(KEYS), 1);
            put_ended = put(client, &mut upload, fill, &start_object(KEYS, 1), round.now).0;
        }
        asked = asked || client.invalidate(start_key(0), 0, last).is_ok();
        while let Some(done) = client.take_invalidated() {
            acked |= (done.key, done.high) == (start_key(0), last);
        }
        if (put_ended.is_some() && acked) || rounds == 50_000 {
            published = Some(capture_of(&volume) != named);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    assert_eq!(served((Role::Restart, &volume), LAB, script), Exit::Stopped);
    assert_eq!(installed, KEYS, "the restart loads the residents warm");
    assert_eq!(
        (put_ended, acked, published),
        (Some(UploadOutcome::Published), true, Some(false)),
        "the PUT is published and the INVALIDATE acknowledged ahead of every pass, {rounds} rounds into the \
         tenure"
    );
}

/// The `nvme` row in a region that turns. In eight seconds at a drive's rate the journal seals 34,000 blocks,
/// twice its region of 16,387, beside a store whose answer takes 5 ms. A step reserves 2,048 blocks and ends at the
/// capacity where that is nearer; the tenure's passes publish while the fills go on, each asked the margin of 1,024
/// blocks and the blocks it lets in ahead of the capacity, so the head reaches no end and the log refuses no fill.
/// The case fails where a reservation passes the capacity and where a pass starts too late for its blocks.
#[test]
fn an_nvme_owner_s_journal_turns_twice_past_its_region_at_a_drive_s_rate_inside_its_capacity_and_refuses_no_fill()
 {
    let answered = fills_at_a_drive_s_rate(None, 5_000, None, 8_000_000);
    assert_eq!(
        (answered.taken, answered.queue, answered.ends, answered.past),
        (answered.offered, 0, 0, 0),
        "{answered:?}"
    );
    assert!(
        answered.turned && answered.blocks >= 2 * 16_387 && answered.least_room > 0,
        "{answered:?}"
    );
}

#[test]
fn a_plan_of_a_million_keys_keeps_its_kind_s_share_and_reserve_of_slots_free_and_one_of_1_024_its_spare()
 {
    let floor = |keys_max, kind: Option<DeviceKind>| {
        let config = Config {
            keys_max,
            volume_bytes: 64 << 30,
            object_bytes: 1_024,
            ..configured()
        };
        let plan = match kind {
            Some(kind) => planned_on(&config, kind),
            None => planned(&config),
        };
        let plan = plan.expect("the sizing plans");
        let marks = plan.storage.volume().maintenance;
        (
            plan.storage.volume().slot_count,
            marks.expect("the plan's watermarks").min_free_slots,
        )
    };
    assert_eq!(
        (1_000_064 / 256, 1_000_064 / 1_024, 128 * 22, 144 * 22),
        (3_906, 976, 2_816, 3_168)
    );
    assert_eq!(
        (
            87_700 * 172 / 1_000,
            58_480 * 172 / 1_000,
            7_895 * 172 / 1_000
        ),
        (15_084, 10_058, 1_357)
    );
    let rows = [
        (Some(DeviceKind::Nvme), 3_906 + 15_084),
        (Some(DeviceKind::Ebs), 976 + 10_058),
        (Some(DeviceKind::Hdd), 3_906 + 7_016),
        (None, 64 + 7_016),
    ];
    for (kind, kept) in rows {
        assert_eq!(
            floor(1_000_000, kind),
            (1_000_064 + 7_016, kept),
            "{kind:?}"
        );
    }
    assert_eq!((1_088 / 16, 1_088 / 256, 1_088 / 1_024), (68, 4, 1));
    let small = [
        (None, 64 + 68),
        (Some(DeviceKind::Nvme), 64 + 68),
        (Some(DeviceKind::Ebs), 64 + 68),
        (Some(DeviceKind::Hdd), 64 + 68),
    ];
    for (kind, kept) in small {
        assert_eq!(floor(1_024, kind), (1_088 + 68, kept), "{kind:?}");
    }
}

/// At `object_bytes = 253_888`, the largest object occupies 63 units. Two journal blocks hold the REMOVE records
/// of 110 objects, so the retired allowance is 2 x 55 x 63 + 1 units, 6,931, unless twice the units of the plan's
/// PUTs and one come to more: 48 large PUTs and 208 small ones hold 3,856 units, for 7,713. At 4,000,000,000 stated bytes a
/// second, 172 ms yields 688,000,000 bytes: 167,968 units, and more objects of one unit than the 18,576 that an owner
/// removes in that time. The low-unit mark
/// stands above the allowance by the units of the plan's PUTs and one unit, 63 units a large PUT and 4 a small
/// one.
#[test]
fn a_plan_of_a_stated_rate_keeps_what_the_rate_fills_in_172_ms_above_its_allowance_and_its_two_marks()
 {
    let read = |gib: u64, keys_max, bytes: Option<u64>| {
        let config = Config {
            keys_max,
            volume_bytes: gib << 30,
            object_bytes: 253_888,
            volume_iops: bytes.map(|_| 64_000),
            volume_bytes_per_sec: bytes,
            ..configured()
        };
        let plan = planned(&config).expect("the sizing plans");
        let marks = plan.storage.volume().maintenance;
        let marks = marks.expect("the plan's watermarks");
        let put = plan.owner.put;
        let promised = u64::from(put.puts - put.small_puts) * 63 + u64::from(put.small_puts) * 4;
        let payload = plan.storage.geometry().payload_units();
        (
            payload,
            marks.retired_units,
            marks.low_units - promised - 1,
            marks.min_free_slots,
            promised,
        )
    };
    assert_eq!(
        (2 * 55 * 63 + 1, 688_000_000 / 4_096, 108_000 * 172 / 1_000),
        (6_931, 167_968, 18_576)
    );
    let payload = (64 << 18) - (4 * (1_007_080_u64.div_ceil(41) + 1) + 9 + 262_147);
    assert_eq!((64 + 7_016, payload / 32), (7_080, 513_025));
    assert_eq!(
        (
            320_u64 * 262_144 * 80 / 1_000 / 4_096,
            320_u64 * 262_144 * 80 / 1_000 / 68_400
        ),
        (1_638, 98)
    );
    assert_eq!((48 * 63 + 208 * 4, 2 * 3_856 + 1), (3_856, 7_713));
    for (keys, floor, allowance) in [
        (200_000, 195 + 7_016, 6_931),
        (1_000_000, 976 + 18_576, 7_713),
    ] {
        let (_, retired, low, slots, _) = read(64, keys, None);
        assert_eq!(
            (retired, low, slots),
            (6_931 + 1_638, 6_931 + 1_638, 7_080),
            "{keys} keys and no stated rate"
        );
        let (_, retired, low, slots, _) = read(64, keys, Some(4_000_000_000));
        assert_eq!(
            (retired, low, slots),
            (allowance + 167_968, allowance + 167_968, floor),
            "{keys} keys at 4,000,000,000 bytes a second: a plan with small places rests a slot for each removal \
             of 172 ms, up to the 7,016 above the keys or one slot in 32"
        );
    }
    let (_, retired, low, slots, _) = read(64, 1_000_000, Some(16_000_000_000));
    assert_eq!(
        (retired, low, slots),
        (7_713 + 513_025, 7_713 + 513_025, 976 + 18_576),
        "1,000,000 keys at 16,000,000,000 bytes a second: one part in 32 of the payload bounds the units, and one \
         owner's removals the slots"
    );
    let rows = [
        (1, 225_540, 7_048, 3_314),
        (10, 2_584_836, 80_776, 39_585),
        (64, 16_691_460, 167_968, 262_116),
    ];
    for (gib, units, rest, at_rest) in rows {
        let (payload, retired, low, _, promised) = read(gib, 200_000, Some(4_000_000_000));
        let allowance = (2 * promised + 1).max(6_931.min(payload / 128));
        assert_eq!(
            (
                payload,
                retired - allowance,
                (payload - low - promised - 1) / 63
            ),
            (units, rest, at_rest),
            "{gib} GiB"
        );
    }
}

/// What the clients' fills met while each device write was answered late.
#[derive(Debug)]
struct Spell {
    /// The most PUTs the clients held at once.
    in_flight: usize,
    published: u64,
    /// The PUTs that ended `ObjectPressure`, and those that ended `StoragePressure`.
    refused: u64,
    pressed: u64,
    /// The times from BEGIN to the published result of the PUTs begun inside the spell, in microseconds, sorted.
    took_us: Vec<u64>,
    /// The most blocks the journal held past its durable end, and the greatest age of its oldest such block, in
    /// microseconds.
    queued: (u64, u64),
    report: crate::net::PutReport,
}

/// A tenure of [`drive_plan`] in which two clients keep `each` PUTs of 4,096 bytes in flight each while the script
/// offers the journal [`DRIVE_FILLS`] fills a second and the log takes what it admits. From `spell.0` to `spell.1`
/// microseconds into the fills every device command, a payload write and the journal's block write alike, is
/// answered `late_us` microseconds behind its submission. The script's own fills stand for later BEGINs: it offers
/// none in a round whose owner holds a PUT that waits for the journal, ahead of its grant or at its publication.
/// `bounds` replaces the plan's bounds. `held` caps the blocks of one journal command, and zero leaves the plan's
/// run. The tenure ends 300 ms behind the spell.
fn fills_in_flight_through_a_spell(
    bounds: Option<SuffixBounds>,
    spell: (u64, u64),
    late_us: u64,
    each: usize,
    held: usize,
) -> Spell {
    let (config, plan, volume) = drive_plan();
    super::SLOTS.set(Some(each as u32));
    let object = vec![0x5A_u8; 4_096];
    let mut uploads = vec![vec![None; each]; 2];
    let mut sent = vec![vec![(0_u64, 0_u64); each]; 2];
    let (mut rounds, mut open, mut from) = (0_u64, false, None::<u64>);
    let (mut offered, mut published, mut refused, mut pressed) = (0_u64, 0_u64, 0_u64, 0_u64);
    let (mut in_flight, mut took_us, mut queued) = (0_usize, Vec::new(), (0_u64, 0_u64));
    let script = &mut |round: &mut Round<'_, '_>| {
        if round.stop.load(Ordering::Relaxed) {
            return;
        }
        rounds += 1;
        round.control.advance_to(round.now);
        if !open {
            open = rounds % 50 == 0 && opened(&volume);
            assert!(rounds < 20 * CEILING_ROUNDS, "the suffix never opened");
            return;
        }
        let now_ns = round.now * 1_000;
        crate::storage::SuffixLog::hold_runs(held);
        let log = round.storage.with_suffix(|log| {
            let backlog = log.backlog(|| Some(now_ns));
            let held = backlog.map_or((0, 0), |held| (held.blocks, held.age_ns.unwrap_or(0)));
            (log.idle() && log.head() == log.durable(), held)
        });
        let (rests, held) = log.expect("the capture mutex is free ahead of the poll");
        let began = match from {
            Some(began) => began,
            None if rests => *from.insert(round.now),
            None => return,
        };
        let elapsed = round.now - began;
        if (spell.0..spell.1).contains(&elapsed) {
            for token in round.control.ready(Stage::Post) {
                let _ = round.control.try_delay(token, round.now + late_us);
            }
        }
        queued = (queued.0.max(held.0), queued.1.max(held.1 / 1_000));
        let waits = PUTS
            .get()
            .is_some_and(|puts| puts.record_waiters != 0 || puts.run_waiters != 0);
        while offered < elapsed * DRIVE_FILLS / 1_000_000 {
            offered += 1;
            if !waits {
                let _ = round.storage.probe_fill(now_ns);
            }
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (place, upload) in uploads[peer].iter_mut().enumerate() {
                let (version, begun) = &mut sent[peer][place];
                if upload.is_none() {
                    *begun = elapsed;
                }
                let named = (start_key((peer * each + place) as u64), *version);
                match put(client, upload, named, &object, round.now).0 {
                    None => continue,
                    Some(UploadOutcome::Published) => {
                        published += 1;
                        if (spell.0..spell.1).contains(begun) {
                            took_us.push(elapsed - *begun);
                        }
                    }
                    Some(UploadOutcome::Failed(Status::ObjectPressure)) => refused += 1,
                    Some(UploadOutcome::Failed(Status::StoragePressure)) => pressed += 1,
                    Some(other) => panic!("client {peer}'s PUT ended {other:?} at {elapsed}"),
                }
                *version += 1;
            }
        }
        let held = uploads.iter().flatten().filter(|upload| upload.is_some());
        in_flight = in_flight.max(held.count());
        if elapsed >= spell.1 + 300_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        bounds,
        store_us: 5_000,
        ..LAB
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held = (config.volume_bytes, &volume);
    let exit = single_reach_serving(device, &plan, held, (2, Some(stepping)), script);
    super::SLOTS.set(None);
    assert_eq!(exit, Exit::Stopped);
    took_us.sort_unstable();
    Spell {
        in_flight,
        published,
        refused,
        pressed,
        took_us,
        queued,
        report: PUTS.take().expect("the tenure's owner reported its PUTs"),
    }
}

/// The comparison run limits each journal write command to one block. The queue of 128 blocks stands full, and a
/// fill that asks for room waits at its publication.
#[test]
fn fills_in_flight_through_a_spell_of_slow_writes_wait_for_the_journal_and_none_is_refused() {
    const LATE_US: u64 = 1_500;
    crate::storage::ROOM_UNASKED.set(true);
    let unasked = fills_in_flight_through_a_spell(None, (300_000, 500_000), LATE_US, 11, 1);
    crate::storage::ROOM_UNASKED.set(false);
    let puts = unasked.report;
    assert!(
        puts.failed_publish > 0 && unasked.refused == puts.failed_publish + puts.refused_journal,
        "premise: a publication that asks no room is refused behind its body in the spell: {unasked:?}"
    );
    let spell = fills_in_flight_through_a_spell(None, (300_000, 500_000), LATE_US, 11, 1);
    let puts = spell.report;
    assert_eq!(spell.in_flight, 22, "eleven fills a client");
    assert_eq!(
        (
            spell.refused,
            spell.pressed,
            puts.failed_publish,
            puts.refused_journal,
            puts.record_waiters
        ),
        (0, 0, 0, 0, 0),
        "{spell:?}"
    );
    const WIDEST: u64 = 5;
    assert!(
        puts.record_waits > 0 && spell.queued.0 >= 128 - WIDEST,
        "premise: the queue of 128 stood too full for a record of the widest body, {WIDEST} blocks, and fills \
         waited at their publication: {spell:?}"
    );
    let longest_us = spell.took_us.last().copied().unwrap_or(0);
    assert!(
        spell.took_us.len() >= 400 && longest_us <= 14 * LATE_US,
        "a fill begun in the spell waits six block writes for its grant at the most, one write for its body \
         and six block writes for its record: {spell:?}"
    );
}

#[test]
fn sixteen_blocks_a_command_drain_a_spell_of_1_5_ms_writes_and_under_writes_of_6_ms_the_queue_fills_and_no_fill_is_refused()
 {
    const SPELL: (u64, u64) = (300_000, 500_000);
    const FLUSH_US: u64 = 250;
    // `READ_US` accounts for sampling delay in the queue-age bounds.
    const READ_US: u64 = 200;
    let unrefused = |spell: &Spell| {
        let puts = spell.report;
        let refusals = (spell.refused, spell.pressed);
        refusals == (0, 0) && (puts.failed_publish, puts.refused_journal) == (0, 0)
    };
    let short = fills_in_flight_through_a_spell(None, SPELL, 1_500, 11, 0);
    assert!(unrefused(&short), "{short:?}");
    assert_eq!(
        (short.report.record_waits, short.report.journal_waits),
        (0, 0),
        "no fill waits for the journal: {short:?}"
    );
    assert!(
        short.queued.0 <= 16 && short.queued.1 <= FLUSH_US + 2 * 1_500 + READ_US,
        "one command carries what waited through the write before it, so the oldest block waits the flush \
         interval and two writes: {short:?}"
    );
    let longest_us = short.took_us.last().copied().unwrap_or(0);
    assert!(
        short.took_us.len() >= 400 && longest_us <= 2 * 1_500,
        "a fill begun in the spell takes its body's write and no wait for the journal: {short:?}"
    );
    let long = fills_in_flight_through_a_spell(None, SPELL, 6_000, 11, 0);
    assert!(unrefused(&long), "{long:?}");
    assert!(
        long.report.record_waits > 0 && long.queued.0 == 128,
        "premise: writes of 6 ms seal more blocks than 16 a command carry, so the queue stood full and fills \
         waited at their publication: {long:?}"
    );
    assert!(
        long.queued.1 <= FLUSH_US + 8 * 6_000 + 3 * READ_US,
        "128 blocks leave in eight commands: {long:?}"
    );
    let longest_us = long.took_us.last().copied().unwrap_or(0);
    assert!(
        long.took_us.len() >= 400 && longest_us <= 2 * 6_000,
        "a fill begun in the spell waits one command for its record beside its body's write: {long:?}"
    );
}

#[test]
fn a_power_cut_while_a_replacement_gathers_serves_its_older_version_and_keeps_an_acknowledged_invalidate_out()
 {
    const KEYS: u64 = 4;
    let config = Config {
        keys_max: 4_096,
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let puts = (0..KEYS).map(|n| (n, 1)).chain([(1, 2), (0, 2)]);
    let mut puts: std::collections::VecDeque<(u64, u64)> = puts.collect();
    let (mut upload, mut asked, mut acked) = (None, false, false);
    let mut lost = None::<(Volume, u64)>;
    let script = &mut |round: &mut Round<'_, '_>| {
        if lost.is_some() || !opened(&volume) {
            return;
        }
        let at_rest = journal_at_rest(round);
        let client = &mut round.clients[0];
        while let Some(done) = client.take_invalidated() {
            acked |= (done.key, done.high) == (start_key(1), 2);
        }
        if puts.len() == 1 && !acked {
            asked = asked || client.invalidate(start_key(1), 0, 2).is_ok();
            return;
        }
        if puts.len() == 2 && upload.is_none() && !at_rest {
            return;
        }
        let Some(&(n, version)) = puts.front() else {
            return;
        };
        let named = (start_key(n), version);
        match put(
            client,
            &mut upload,
            named,
            &start_object(n, version),
            round.now,
        )
        .0
        {
            None => return,
            Some(UploadOutcome::Published) => puts.pop_front(),
            Some(other) => panic!("PUT {n} of version {version} ended {other:?}"),
        };
        if puts.is_empty() {
            let backlog = round.storage.suffix_backlog().expect("the log is open");
            round.control.cut(7);
            lost = Some((volume.copied(), backlog.blocks));
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    tenure(
        &plan,
        config.volume_bytes,
        (Role::Fresh, &volume),
        (1, true),
        script,
    );
    let (cut, blocks) = lost.expect("the power was cut behind the last PUT");
    assert_eq!(
        blocks, 1,
        "premise: the last PUT's record waits in the open block"
    );
    let (mut fetch, mut served) = (None, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let n = served.len() as u64;
        if n == KEYS {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        served.extend(get(
            &mut round.clients[0],
            &mut fetch,
            start_key(n),
            round.now,
        ));
    };
    let restart = (Role::Restart, &cut);
    let ended = tenure(&plan, config.volume_bytes, restart, (1, true), script);
    assert_eq!(ended, (Exit::Stopped, true), "the restart loads warm");
    let older = |n| (Fetched::Complete, start_object(n, 1));
    assert_eq!(
        served,
        [older(0), (Fetched::Missing, Vec::new()), older(2), older(3)],
        "key 0 answers the version that its lost replacement had replaced, and key 1 none at or below its \
         INVALIDATE"
    );
}

/// An INVALIDATE can name the newest version of a key alone. The version below it left with the record of the PUT that
/// replaced it. Once that record is durable the key answers neither version behind a power cut, whether the removal's
/// own record still waited in its block or stood in the journal.
#[test]
fn an_invalidate_of_the_newest_version_alone_brings_no_durably_replaced_version_back_behind_a_power_cut()
 {
    let config = Config {
        keys_max: 4_096,
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    for recorded in [false, true] {
        let volume = Volume::fresh(&plan, config.volume_bytes);
        let mut puts = std::collections::VecDeque::from([(0, 1), (1, 1), (1, 2)]);
        let (mut upload, mut asked, mut answered) = (None, false, false);
        let mut lost = None::<(Volume, (usize, usize))>;
        let script = &mut |round: &mut Round<'_, '_>| {
            if lost.is_some() || !opened(&volume) {
                return;
            }
            let at_rest = journal_at_rest(round);
            let client = &mut round.clients[0];
            if let Some(&(n, version)) = puts.front() {
                let object = start_object(n, version);
                let named = (start_key(n), version);
                match put(client, &mut upload, named, &object, round.now).0 {
                    None => {}
                    Some(UploadOutcome::Published) => drop(puts.pop_front()),
                    Some(other) => panic!("PUT {n} of version {version} ended {other:?}"),
                }
                return;
            }
            if !asked {
                asked = at_rest && client.invalidate(start_key(1), 2, 2).is_ok();
                return;
            }
            answered |= client.take_invalidated().is_some();
            if answered && (at_rest || !recorded) {
                let queued = round.storage.with_suffix(|log| log.queued());
                round.control.cut(7);
                lost = Some((volume.copied(), queued.expect("a free capture mutex")));
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let fresh = (Role::Fresh, &volume);
        tenure(&plan, config.volume_bytes, fresh, (1, true), script);
        let (cut, (blocks, open)) = lost.expect("the power was cut behind the INVALIDATE's answer");
        assert_eq!(
            (blocks, open > 0),
            (usize::from(!recorded), !recorded),
            "premise: the journal was at rest ahead of the INVALIDATE, so the one block that waits at the cut \
             holds the removal. It is the open block, no part of which was sent to the drive. None waits once \
             the removal is durable. recorded: {recorded}"
        );
        let (mut fetch, mut served) = (None, Vec::new());
        let script = &mut |round: &mut Round<'_, '_>| {
            let n = served.len() as u64;
            if n == 2 {
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
            let client = &mut round.clients[0];
            served.extend(get(client, &mut fetch, start_key(n), round.now));
        };
        let restart = (Role::Restart, &cut);
        let ended = tenure(&plan, config.volume_bytes, restart, (1, true), script);
        assert_eq!(ended, (Exit::Stopped, true), "the restart loads warm");
        let kept = (Fetched::Complete, start_object(0, 1));
        assert_eq!(
            served,
            [kept, (Fetched::Missing, Vec::new())],
            "recorded: {recorded}"
        );
    }
}

#[test]
fn an_invalidate_answered_while_the_door_is_shut_stays_out_behind_a_power_cut_that_takes_its_waiting_block()
 {
    const KEYS: u64 = 4;
    const WAITED_US: u64 = 20_000;
    let _each = BlockAChange::held();
    let config = Config {
        keys_max: 64,
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    assert_eq!(
        delta_blocks(&plan.layout()),
        259,
        "premise: two kept blocks"
    );
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let (mut upload, mut sent) = (None, 0_u64);
    let (mut asked, mut answered) = (None::<u64>, None::<u64>);
    let mut lost = None::<(Volume, u64, u64)>;
    let script = &mut |round: &mut Round<'_, '_>| {
        if lost.is_some() || !opened(&volume) {
            return;
        }
        // Delaying later checkpoint slot writes keeps the journal full once it reaches capacity.
        round.control.advance_to(round.now);
        let slots = FIRST_SLOT_UNIT..journal_units(&round.layout).start;
        let ready = round.control.ready(Stage::Post);
        for (token, candidate) in ready.into_iter().zip(round.control.candidates(Stage::Post)) {
            let [.., high, mid, low] = candidate.0;
            if slots.contains(&u64::from(u32::from_be_bytes([0, high, mid, low]))) {
                let _ = round.control.try_delay(token, round.now + 60_000_000);
            }
        }
        let shut = round.storage.suffix_admits(1) == Some(Err(SuffixShort::Room));
        let client = &mut round.clients[0];
        if sent < KEYS || (!shut && asked.is_none()) {
            let (n, version) = (sent.min(KEYS - 1), 1 + sent);
            let object = start_object(n, version);
            let named = (start_key(n), version);
            if let Some(outcome) = put(client, &mut upload, named, &object, round.now).0 {
                assert_eq!(outcome, UploadOutcome::Published, "{sent}");
                sent += 1;
            }
            return;
        }
        if asked.is_none() && client.invalidate(start_key(1), 0, 2).is_ok() {
            asked = Some(round.now);
        }
        while let Some(done) = client.take_invalidated() {
            assert_eq!(done.key, start_key(1));
            answered.get_or_insert(round.now);
        }
        let waited = answered.is_some_and(|at| round.now >= at + WAITED_US);
        if waited {
            let backlog = round.storage.suffix_backlog().expect("the log is open");
            round.control.cut(7);
            let age_us = backlog.age_ns.unwrap_or(0) / 1_000;
            lost = Some((volume.copied(), backlog.blocks, age_us));
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    tenure(&plan, config.volume_bytes, fresh, (1, true), script);
    let (cut, blocks, age_us) = lost.expect("the INVALIDATE is answered while the door is shut");
    let took_us = answered.zip(asked).map(|(at, from)| at - from);
    assert!(
        took_us.is_some_and(|took_us| took_us <= 2_000),
        "{took_us:?}"
    );
    assert_eq!(
        blocks, 1,
        "premise: the INVALIDATE's record is in no written block"
    );
    assert!(
        age_us >= WAITED_US,
        "premise: it waits past its interval: {age_us}"
    );
    let (mut fetch, mut served) = (None, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let n = served.len() as u64;
        if n == 3 {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let client = &mut round.clients[0];
        served.extend(get(client, &mut fetch, start_key(n), round.now));
    };
    let restart = (Role::Restart, &cut);
    let ended = tenure(&plan, config.volume_bytes, restart, (1, true), script);
    assert_eq!(ended, (Exit::Stopped, true), "the restart loads warm");
    let stands = |n| (Fetched::Complete, start_object(n, 1 + n));
    assert_eq!(
        served,
        [stands(0), (Fetched::Missing, Vec::new()), stands(2)]
    );
}

const BODIES: [usize; 4] = [4_096, 30_000, 200_000, 253_888];
const FILLING: u64 = 3_000;
const COUNTED: u64 = 3_000;
const LONGEST_US: u64 = 8_000;
const GATHER_US: u64 = 2_000;
const WRITE_US: u64 = 400;
const STORE_US: u64 = 10_000;

/// `large` counts the granted large PUTs of the second half and `waited` those of them that met a run waiter;
/// `longest_us` is the longest time from a large PUT's PREPARE to its grant. `early` counts the blocks sealed
/// younger than the flush interval while a PUT waited for a run.
#[derive(Debug, Default)]
struct Granted {
    large: u64,
    waited: u64,
    longest_us: u64,
    failed: u64,
    blocks: u64,
    early: u64,
}

/// A copy of the volume as a power cut left it, with each PUT published ahead of the cut: its number, its body and
/// when its client read the result.
struct Lost {
    volume: Volume,
    at_us: u64,
    published: Vec<(u64, usize, u64)>,
}

struct Offered {
    id: RequestId,
    number: u64,
    body: usize,
    prepared: Option<u64>,
    supplied: u32,
    waited: bool,
}

fn full_config() -> Config {
    Config {
        keys_max: 4_096,
        endpoint: OWNER.endpoint,
        volume_bytes: 256 << 20,
        ..configured()
    }
}

/// PUTs of four sizes over a full volume, 330 a second. `cut_at` cuts the power, with the seed it names, in the
/// round behind the early seal of that ordinal, while the sealed block is not durable.
fn puts_on_a_full_volume(
    flush_ns: u64,
    store_us: u64,
    cut_at: Option<u64>,
) -> (Granted, Option<Lost>) {
    let config = full_config();
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let bounds = SuffixBounds {
        limits: SuffixLimits {
            flush_ns: flush_ns as _,
            ..plan.suffix.limits
        },
        ..plan.suffix
    };
    let objects = BODIES.map(|body| vec![0x5A_u8; body]);
    let mut state = 7_u64.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut draw = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let (mut rounds, mut open, mut first_head) = (0_u64, false, None::<u64>);
    let (mut offered, mut ended, mut next_due, mut next_get) = (0_u64, 0_u64, 0_u64, 0_u64);
    let mut queue = std::collections::VecDeque::<(u64, usize)>::new();
    let mut uploads: [Vec<Offered>; 2] = [Vec::new(), Vec::new()];
    let mut fetches: [Option<(RequestId, Vec<u8>)>; 2] = [None, None];
    let mut published = Vec::<(u64, usize, u64)>::new();
    let mut granted = Granted::default();
    let (mut pending, mut lost) = (None::<(u64, u64, u64)>, None::<Lost>);
    let script = &mut |round: &mut Round<'_, '_>| {
        round.control.advance_to(round.now);
        if round.stop.load(Ordering::Relaxed) {
            return;
        }
        rounds += 1;
        if !open {
            open = rounds % 50 == 0 && opened(&volume);
            assert!(rounds < 20 * CEILING_ROUNDS, "the suffix never opened");
            return;
        }
        for token in round.control.ready(Stage::Post) {
            let _ = round.control.try_delay(token, round.now + 400);
        }
        let now = round.now;
        if next_due == 0 {
            next_due = now;
        }
        while offered < FILLING + COUNTED && next_due <= now {
            let uniform = ((draw() >> 11) as f64 + 1.0) / (1_u64 << 53) as f64;
            let gap = (-uniform.ln() * 1_000_000.0 / 330.0) as u64;
            queue.push_back((offered, (draw() >> 33) as usize % BODIES.len()));
            offered += 1;
            next_due += gap.max(1);
        }
        let head = round.storage.with_suffix(|log| log.head());
        let head = head.expect("the capture mutex is free ahead of the poll");
        granted.blocks = head - *first_head.get_or_insert(head);
        let waiters = PUTS.take().map_or(0, |report| report.run_waiters);
        let backlog = round.storage.suffix_backlog().expect("the log is open");
        // One open block and no sealed one stood a round ago, younger than its interval by a round and more.
        let early = pending.is_some_and(|(was, blocks, age_ns)| {
            waiters > 0 && head == was + 1 && blocks == 1 && age_ns + 200_000 < flush_ns
        });
        pending = Some((head, backlog.blocks, backlog.age_ns.unwrap_or(u64::MAX)));
        granted.early += u64::from(early);
        if early && cut_at == Some(granted.early) {
            assert!(
                backlog.blocks > 0,
                "premise: the sealed block is not durable"
            );
            round.control.cut(granted.early);
            lost = Some(Lost {
                volume: volume.copied(),
                at_us: now,
                published: published.clone(),
            });
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            if fetches[peer].is_some() {
                let _ = get(client, &mut fetches[peer], [0; 32], now);
            } else if next_get <= now && !published.is_empty() {
                let back = draw() % 1_000.min(published.len() as u64);
                let (number, ..) = published[published.len() - 1 - back as usize];
                let _ = get(client, &mut fetches[peer], full_key(number), now);
                next_get = next_get.max(now.saturating_sub(10_000)) + 1_000;
            }
            let mine = &mut uploads[peer];
            let mut at = 0;
            while at < mine.len() {
                let put = &mut mine[at];
                let large = put.body >= 2 && put.number >= FILLING;
                if let Some(outcome) = client.put_outcome(put.id) {
                    if outcome == UploadOutcome::Unknown {
                        client.abandon(put.id);
                    }
                    assert!(client.retire(put.id), "an ended upload retires");
                    ended += 1;
                    match outcome {
                        UploadOutcome::Published => published.push((put.number, put.body, now)),
                        _ => granted.failed += 1,
                    }
                    mine.swap_remove(at);
                    continue;
                }
                let object = &objects[put.body];
                match put.prepared {
                    None => {
                        let prepared = client.prepare(put.id, 0, object.len() as u32, 60_000);
                        put.prepared = prepared.is_ok().then_some(now);
                    }
                    Some(prepared) => {
                        put.waited |= put.supplied == 0 && waiters > 0;
                        let first = client.put_first(put.id);
                        let total = object.len() as u64;
                        let count = first.map_or(0, |first| {
                            crate::net::FragmentGeometry::cut_fragments(first, total)
                        });
                        while u64::from(put.supplied) < count {
                            let first = first.expect("a count behind a READY");
                            let range = crate::net::FragmentGeometry::cut_fragment(
                                first,
                                put.supplied,
                                total,
                            );
                            let piece = &object[range.start as usize..range.end as usize];
                            if client.supply(put.id, put.supplied, piece).is_err() {
                                break;
                            }
                            if put.supplied == 0 && large {
                                granted.large += 1;
                                granted.waited += u64::from(put.waited);
                                granted.longest_us = granted.longest_us.max(now - prepared);
                            }
                            put.supplied += 1;
                        }
                    }
                }
                at += 1;
            }
            while mine.len() < 2 {
                let Some(&(number, body)) = queue.front() else {
                    break;
                };
                let sent = client.put(full_key(number), CacheVersion(0), now, 2_000_000);
                let Ok(id) = sent else {
                    break;
                };
                queue.pop_front();
                mine.push(Offered {
                    id,
                    number,
                    body,
                    prepared: None,
                    supplied: 0,
                    waited: false,
                });
            }
        }
        if ended == FILLING + COUNTED {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        bounds: Some(bounds),
        store_us,
        ..LAB
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure_under(
        &plan,
        config.volume_bytes,
        fresh,
        (2, Some(stepping)),
        script,
    );
    assert!(lost.is_some() || exit == Exit::Stopped, "{exit:?}");
    (granted, lost)
}

fn full_key(number: u64) -> [u8; 32] {
    let mut key = [0x4C_u8; 32];
    key[..8].copy_from_slice(&number.to_le_bytes());
    key
}

#[test]
fn an_ebs_journal_gathers_beside_full_volume_puts_and_seals_early_only_for_a_put_that_waits_for_its_run()
 {
    let _memory = super::holding_mib(490);
    let [each, gathered] = super::on_threads([1, 2_000_000], |flush_ns| {
        let _pace = AskedTwice::held();
        puts_on_a_full_volume(flush_ns, 0, None).0
    });
    assert_eq!((each.failed, gathered.failed), (0, 0), "{gathered:?}");
    assert!(
        gathered.blocks * 10 <= each.blocks * 6,
        "{gathered:?} beside {each:?}"
    );
    assert!(
        (1..=gathered.waited).contains(&gathered.early),
        "a block goes ahead of its interval for a waiting PUT, and at most one for each: {gathered:?}"
    );
}

/// The wrong form leaves the block that holds the run's removals open for its interval, so the PUT waits for that
/// interval's end: 26.6 ms at the longest where the block gathers for 50.
#[test]
fn a_large_put_that_waits_for_its_run_is_granted_ahead_of_the_end_of_a_block_s_interval_of_50_milliseconds()
 {
    let _memory = super::holding_mib(250);
    let _pace = AskedTwice::held();
    let (gathered, _) = puts_on_a_full_volume(50_000_000, 0, None);
    assert_eq!(gathered.failed, 0, "{gathered:?}");
    assert!(gathered.waited >= 20, "premise: {gathered:?}");
    assert!(gathered.longest_us < LONGEST_US, "{gathered:?}");
}

/// The power goes while the write of a block sealed early is out. The seal shortens no order: the block takes the
/// next LSN, and no unit that its removals free is written ahead of it.
#[test]
fn a_power_cut_during_an_early_seal_loses_no_put_older_than_the_interval_and_two_writes_and_serves_no_other_bytes()
 {
    let _memory = super::holding_mib(770);
    let objects = BODIES.map(|body| vec![0x5A_u8; body]);
    let config = full_config();
    let plan = planned(&config).expect("the configuration plans");
    super::on_threads([1, 2, 3], |ordinal| {
        let (_, lost) = puts_on_a_full_volume(2_000_000, STORE_US, Some(ordinal));
        let lost = lost.expect("premise: the tenure seals that many blocks early");
        let last = lost.published.len().saturating_sub(400);
        let asked = &lost.published[last..];
        let (mut fetch, mut served) = (None, Vec::new());
        let script = &mut |round: &mut Round<'_, '_>| {
            round.control.advance_to(round.now);
            let Some((number, ..)) = asked.get(served.len()) else {
                round.stop.store(true, Ordering::Relaxed);
                return;
            };
            let key = full_key(*number);
            served.extend(get(&mut round.clients[0], &mut fetch, key, round.now));
        };
        let restart = (Role::Restart, &lost.volume);
        let (exit, warm) = tenure(&plan, config.volume_bytes, restart, (1, true), script);
        assert_eq!((exit, warm), (Exit::Stopped, true), "{ordinal}");
        for ((number, body, at_us), (outcome, bytes)) in asked.iter().zip(&served) {
            let age_us = lost.at_us - at_us;
            match outcome {
                Fetched::Complete => assert!(*bytes == objects[*body], "{ordinal}: {number}"),
                Fetched::Missing => {}
                other => panic!("{ordinal}: PUT {number}, {age_us} us old, reads {other:?}"),
            }
        }
        let missing = |young: bool| {
            (asked.iter().zip(&served))
                .filter(|((.., at_us), (outcome, _))| {
                    let age_us = lost.at_us - at_us;
                    *outcome == Fetched::Missing
                        && (age_us <= GATHER_US + 2 * WRITE_US + 200) == young
                        && age_us < 100_000
                })
                .count()
        };
        assert_eq!(
            missing(false),
            0,
            "{ordinal}: a PUT of the last 100 ms is new to the window and is evicted by none, so one that is \
             missing is lost, and none is lost that is older than the interval and two writes of the device; \
             {} younger ones are",
            missing(true)
        );
    });
}

#[test]
fn large_puts_that_stand_behind_a_store_step_of_20_milliseconds_leave_the_journal_gathering() {
    let _memory = super::holding_mib(490);
    let [each, gathered] = super::on_threads([1, 2_000_000], |flush_ns| {
        puts_on_a_full_volume(flush_ns, 10_000, None).0
    });
    assert!(gathered.waited >= 30, "premise: {gathered:?}");
    assert!(
        gathered.blocks * 10 <= each.blocks * 6,
        "{gathered:?} beside {each:?}"
    );
}

/// Runs `clients` clients on an `nvme` owner of `keys_max` keys. The first `silent` of them take each grant of their
/// share for uploads that state 40 s, and then send nothing. From one second on the last client keeps one PUT of 8,076
/// bytes in flight, until 34 s. Each PUT publication and the measurement deadline close a gap. `longest_pause_beside`
/// returns the longest gap's duration and its closing time in milliseconds. Only the closing time uses the first round as
/// its origin.
fn longest_pause_beside((keys_max, clients, silent): (u64, usize, usize)) -> (u64, u64) {
    const SECOND: u64 = 1_000_000;
    const END: u64 = 34 * SECOND;
    let mut config = Config {
        endpoint: OWNER.endpoint,
        keys_max,
        ..configured()
    };
    for more in 2..clients {
        let mut next = config.clients[1];
        next.principal = 11 + more as u32;
        next.address = format!("10.0.0.{}:4102", 11 + more).parse().unwrap();
        config.put.push(next.principal);
        config.clients.push(next);
    }
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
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
    let object = vec![0x5A_u8; 8_076];
    let mut grants: Vec<Vec<(RequestId, bool)>> = vec![Vec::new(); silent];
    let (mut from, mut upload, mut sent) = (None, None, 0);
    let (mut last, mut longest) = (SECOND, (0, 0));
    let script = &mut |round: &mut Round<'_, '_>| {
        let since = round.now - *from.get_or_insert(round.now);
        if since < SECOND {
            for (peer, grants) in grants.iter_mut().enumerate() {
                let client = &mut round.clients[peer];
                let mut key = [0x20 + peer as u8; 32];
                key[0] = grants.len() as u8;
                let begun = client.put(key, CacheVersion(1), round.now, 40 * SECOND);
                grants.extend(begun.ok().map(|id| (id, false)));
                for (id, prepared) in grants {
                    let asks = !*prepared && client.prepare(*id, 0, 8_076, 60_000).is_ok();
                    *prepared |= asks;
                }
            }
            return;
        }
        let client = &mut round.clients[clients - 1];
        let named = (start_key(1_000 + sent % 200), sent);
        if let Some(ended) = put(client, &mut upload, named, &object, round.now).0 {
            sent += 1;
            if ended == UploadOutcome::Published {
                longest = longest.max(((since - last) / 1_000, since / 1_000));
                last = since;
            }
        }
        if since >= END {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    SLOTS.set(Some(32));
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held = (config.volume_bytes, &volume);
    let exit = single_reach_serving(device, &plan, held, (clients, Some(LAB)), script);
    SLOTS.set(None);
    assert_eq!(exit, Exit::Stopped);
    longest.max((END.saturating_sub(last) / 1_000, END / 1_000))
}

/// Under 256 keys the grants of clients that died hold the journal's room until the owner's bound on an upload's wait,
/// 30 s, though the clients stated 40. Two such clients of three stop the third from its first PUT, a second in, and one of
/// two stops the other once the journal has come to its capacity. At 256 keys no PUT waits. `docs/sizing.md` states these
/// figures.
#[test]
fn clients_that_die_with_grants_stop_the_others_until_30_s_under_256_keys_and_at_256_do_not() {
    let rows = [(255, 3, 2), (255, 2, 1), (256, 3, 2), (256, 2, 1)];
    let [both, one, none, neither] = super::on_threads(rows, longest_pause_beside);
    assert_eq!(both, (29_000, 30_000));
    assert_eq!((one.0 / 1_000, one.1), (28, 30_000), "{one:?}");
    assert!(none.0 < 10 && neither.0 < 10, "{none:?} {neither:?}");
}
