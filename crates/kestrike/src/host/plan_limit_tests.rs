//! An `ebs` owner whose file states the rates of a fast volume, with a table of 956,874 keys. The load runs in virtual
//! time on the simulated volume, beside a store that answers in 20 ms.

use std::sync::atomic::Ordering;

use super::{
    DeviceKind, LAB, LIMITS, LISTED, LISTING_US, PUTS, Role, Round, SLOTS, SOURCES, Stepping,
    TURNS, Upload, UploadOutcome, Volume, WINDOW, configured, numbered, planned, planned_on, put,
    recorded_on, tenure_under, turning_key,
};
use crate::failover::records::{Layout, delta_blocks};
use crate::host::Exit;
use crate::host::config::Config;
use crate::net::owner_tests::OWNER;
use crate::storage::{Rest, WorkBudget};

const KEYS: u64 = 956_874;
/// The PUTs that each of two clients keeps in flight: half of the plan's small places.
const EACH: usize = 104;

fn rated(volume_iops: u64, volume_bytes_per_sec: u64) -> Config {
    Config {
        volume_iops: Some(volume_iops),
        volume_bytes_per_sec: Some(volume_bytes_per_sec),
        ..unrated()
    }
}

fn unrated() -> Config {
    Config {
        endpoint: OWNER.endpoint,
        keys_max: KEYS,
        volume_bytes: 6 << 32,
        object_bytes: 241_059,
        ..configured()
    }
}

struct Set;

impl Drop for Set {
    fn drop(&mut self) {
        SLOTS.set(None);
        SOURCES.set(None);
        WINDOW.set(None);
        LIMITS.set(None);
        LISTING_US.set(None);
        TURNS.set(1);
    }
}

/// 100,000 PUTs a second of 1,000 bytes, each of a key of its own, over a table whose every key holds an object, so
/// each PUT evicts one. A removed slot returns once the store acknowledges a certified end above it. That takes a third
/// of the rest until a step is asked, and then up to three calls of 30 ms, 9,000 slots at this rate. A third of 12,960
/// slots and those leave 574 of the mark of 13,894 by that sum, and this load leaves 4,785 at the least.
///
/// Half of a rest of 7,016 slots and those pass its mark of 7,950: no slot is free in the load's first 1.2 s, and PUTs
/// wait for one. At a store of 20 ms that rest leaves 1,862. The owner's one turn a round does the work of eight, and a
/// device command takes two rounds.
#[test]
fn an_ebs_owner_at_100_000_small_puts_a_second_beside_a_store_of_30_milliseconds_keeps_a_slot_free()
{
    let _memory = super::holding_mib(1_070);
    const RATE: u64 = 100_000;
    const SPAN_US: u64 = 1_200_000;
    let config = rated(256_000, 4_194_304_000);
    let plan = planned(&config).expect("the configuration plans");
    let small = plan.shaped().small_puts as usize;
    assert_eq!(small, 2 * EACH, "premise: a place for each PUT in flight");
    assert_eq!(delta_blocks(&plan.layout()), 16_387, "premise");
    let _set = Set;
    SLOTS.set(Some(EACH as u32));
    SOURCES.set(Some(256));
    WINDOW.set(Some(16));
    TURNS.set(8);
    LIMITS.set(Some(config.limits));
    LISTING_US.set(Some(300_000));
    let object = [0x5A_u8; 1_000];
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let mut lanes: Vec<(Upload, Option<u32>)> = vec![(None, None); 2 * EACH];
    let (mut placed, mut began) = (false, None::<u64>);
    let (mut offered, mut published) = (0_u32, 0_u64);
    let (mut least_free, mut evicted) = (usize::MAX, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        round.control.clear_capture();
        if !std::mem::replace(&mut placed, true) {
            let work = || WorkBudget::new(1 << 16);
            for n in 0..KEYS {
                let reserved = round.storage.reserve(Some(4), Some(1_000), &mut work());
                let claim = reserved.expect("a claim on a volume with room");
                let Ok(bound) = claim.complete(numbered(n), u64::MAX, &mut work()) else {
                    panic!("object {n} binds");
                };
                assert!(bound.publish(4, &mut work()).is_ok(), "object {n}");
            }
            round.pace.set(2);
            return;
        }
        if round.storage.with_suffix(|log| log.is_open()) != Ok(true) {
            return;
        }
        let now = round.now;
        let elapsed = now
            - *began.get_or_insert_with(|| {
                LISTED.set(0);
                now
            });
        let domain = round.storage.domain_report().expect("the domain reads");
        least_free = least_free.min(domain.free_slots);
        let due = elapsed.min(SPAN_US) * RATE / 1_000_000;
        for (client, lanes) in round.clients.iter_mut().zip(lanes.chunks_mut(EACH)) {
            for _ in 0..TURNS.get() {
                client.poll(now);
            }
            for (upload, lane) in lanes {
                if lane.is_none() && u64::from(offered) < due {
                    offered += 1;
                    *lane = Some(offered);
                }
                let Some(name) = *lane else {
                    continue;
                };
                let key = (turning_key(name), 0);
                if let Some(end) = put(client, upload, key, &object, now).0 {
                    published += u64::from(end == UploadOutcome::Published);
                    *lane = None;
                }
            }
        }
        if elapsed >= SPAN_US && lanes.iter().all(|(_, lane)| lane.is_none()) {
            evicted = round.storage.maintain_totals().evicted;
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        store_us: 30_000,
        walk_slots: Some(410),
        ..LAB
    };
    let fresh = (Role::Fresh, &volume);
    let served = (2, Some(stepping));
    let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, served, script);
    assert_eq!(exit, Exit::Stopped);
    let puts = PUTS.get().expect("the owner's report");
    let load = SPAN_US * RATE / 1_000_000;
    assert!(
        u64::from(offered) == load && evicted >= load,
        "premise: the whole load was offered to a full table: {offered} offered, {evicted} evicted"
    );
    assert!(LISTED.get() >= 1, "premise: a listing ends in the load");
    assert_eq!(
        (published, puts.room_waits),
        (load, 0),
        "each PUT is published and none waits for a slot, beside a listing of 300 ms: {least_free} free at the least, \
         {puts:?}"
    );
    assert!(least_free > 0, "{puts:?}");
}

/// A volume that an earlier build laid out holds 7,016 slots above its keys and the 64 spare ones: 963,954 entries,
/// four slots of 23,513 units, the nine units of the prefix and 16,384 blocks, with three more by which the prefix
/// rounds to the root's four units.
const STANDING: Layout = Layout {
    units: 9 + 4 * 23_513 + 16_387,
    slots: 4,
    slot_units: 23_513,
    entries: 956_874 + 64 + 7_016,
};

/// The room of an `ebs` owner follows the rate its file states, where that is more than it keeps with none stated, and
/// moves no layout. At 4,194,304,000 bytes a second
/// the marks hold 122,880 units and 12,960 slots, and at 131,072,000 they hold 3,840 of each on a volume mapped to no kind. The storage is told two
/// thirds of them, 80 of the 120 ms, and asks for a step at half of that. The free-slot mark is one slot in 1,024 of
/// the 956,938 that no removal is counted in, 934, with the room's slots above: 13,894, and 7,080 where the 4,774 lie
/// inside the slots that the layout keeps beside its keys. With no rate stated a mapped volume keeps what its kind's
/// greatest rate retires in 80 ms, 78,125 units, and its slots of small places, 7,016, and at 131,072,000 bytes a second
/// it keeps them as well.
///
/// A mapped volume that kept its kind's reserve under a greater stated rate fails its row, and so does one that a lower
/// stated rate took it from. A layout whose slots followed
/// the rest's time refuses the standing volume.
#[test]
fn an_ebs_volume_that_stands_plans_over_its_own_layout_and_rests_by_the_rate_its_file_states() {
    let fast = rated(256_000, 4_194_304_000);
    let slow = rated(3_000, 131_072_000);
    let mapped = Some(DeviceKind::Ebs);
    let rows = [
        (&fast, None, (81_920, 8_640), 934 + 12_960),
        (&fast, mapped, (81_920, 8_640), 934 + 12_960),
        (&slow, None, (2_560, 2_560), 7_080),
        (&slow, mapped, (78_125, 7_016), 934 + 7_016),
        (&unrated(), None, (1_638, 1_638), 7_080),
        (&unrated(), mapped, (78_125, 7_016), 934 + 7_016),
    ];
    for (config, kind, (units, slots), floor) in rows {
        let row = format!(
            "{:?} bytes a second on {kind:?}",
            config.volume_bytes_per_sec
        );
        let plan = recorded_on(config, kind, &STANDING);
        let plan = plan.unwrap_or_else(|refused| panic!("{row}: {refused}"));
        assert_eq!(plan.layout(), STANDING, "{row}");
        assert_eq!(plan.rest, Rest { units, slots }, "{row}");
        let marks = plan.storage.volume().maintenance.expect("watermarks");
        assert_eq!(marks.min_free_slots, floor, "{row}");
        let new = match kind {
            Some(kind) => planned_on(config, kind),
            None => planned(config),
        };
        let new = new.expect("a new volume plans").layout();
        assert_eq!(new, STANDING, "{row}: a new volume");
    }
}

/// A stated rate raises what an owner keeps free and never lowers it. On a volume of 8 GiB that states 4,000 operations
/// and 1,073,741,824 bytes a second, 120 ms of the rate are 31,457 units, and the kind's greatest rate retires 78,125
/// in 80 ms, which the same volume keeps with no rate stated. At 4,194,304,000 bytes the rate's 122,880 stand above.
///
/// The wrong form keeps the stated rate's units alone: the free room is then so small that it lies in pieces, and no
/// run of the largest body's 63 units is among them.
#[test]
fn a_stated_rate_keeps_no_less_free_than_the_same_ebs_volume_with_no_rate_stated() {
    let sized = |gib: u64, bytes: Option<u64>| Config {
        volume_bytes: gib << 30,
        keys_max: 200_000,
        volume_iops: bytes.map(|_| 4_000),
        volume_bytes_per_sec: bytes,
        ..unrated()
    };
    let kept = |config: &Config, kind| {
        let plan = match kind {
            Some(kind) => planned_on(config, kind),
            None => planned(config),
        };
        let plan = plan.expect("the configuration plans");
        let marks = plan.storage.volume().maintenance.expect("watermarks");
        // The retired allowance less what the PUTs of the plan and two journal blocks take of it.
        let put = plan.owner.put;
        let small = u64::from(put.small_puts);
        let promised = u64::from(put.puts) * 63 - small * 59;
        let beside =
            (2 * promised + 1).max(6_931.min(plan.storage.geometry().payload_units() / 128));
        (
            plan.rest,
            marks.retired_units - beside,
            marks.min_free_slots,
        )
    };
    let mapped = Some(DeviceKind::Ebs);
    for (gib, kind) in [(8, mapped), (64, mapped), (8, None), (64, None)] {
        let (rest, units, slots) = kept(&sized(gib, None), kind);
        for mib in [90, 125, 500, 1_024, 2_048, 4_000, 16_000] {
            let row = format!("{gib} GiB on {kind:?} at {mib} MiB a second");
            let (stated, low, floor) = kept(&sized(gib, Some(mib << 20)), kind);
            assert!(
                stated.units >= rest.units && stated.slots >= rest.slots,
                "{row}: the storage is told {stated:?}, and {rest:?} with no rate"
            );
            assert!(
                low >= units && floor >= slots,
                "{row}: the marks hold {low} units for removals and {floor} slots, and {units} and {slots} with \
                 no rate"
            );
        }
    }
    let (rest, ..) = kept(&sized(8, Some(1 << 30)), mapped);
    assert_eq!(rest.units, 78_125);
    let (rest, ..) = kept(&sized(64, Some(4_000 << 20)), mapped);
    assert_eq!(rest.units, 81_920, "80 ms of 4,194,304,000 bytes a second");
}
