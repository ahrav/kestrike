use std::sync::atomic::Ordering;

use super::{
    LAB, Round, SlotRun, Stepping, Volume, WHOLE_SLOT, configured, opened, planned, tenure_under,
};
use crate::failover::records::delta_blocks;
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::duties::capture_tests::project_members;
use crate::host::recover::Role;
use crate::net::owner_tests::OWNER;
use crate::storage::SuffixRefusal;

const SLOTS: u32 = 968_000;
const UNITS: u32 = 23_611;
const REGION: u64 = 16_387;
const BLOCKS_A_SECOND: u64 = 2_440;
const FILLS_A_BLOCK: u64 = 6;
const SPAN_US: u64 = 60_000_000;

#[derive(Debug)]
struct Turned {
    exit: Exit,
    blocks: u64,
    taken: u64,
    capacity: u64,
    other: u64,
    passes: u32,
    least_left: u64,
}

struct Projected;

impl Drop for Projected {
    fn drop(&mut self) {
        project_members(None);
        WHOLE_SLOT.set(None);
    }
}

fn turned(store_us: u64, blocks_a_second: u64) -> Turned {
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_bytes: 1 << 30,
        keys_max: 960_920,
        object_bytes: 1 << 10,
        ..configured()
    };
    assert_eq!(
        (config.volume_iops, config.volume_bytes_per_sec),
        (None, None)
    );
    let plan = planned(&config).expect("the sizing plans");
    let layout = plan.layout();
    assert_eq!(
        (layout.entries, layout.slot_units, delta_blocks(&layout)),
        (SLOTS, UNITS, REGION),
        "premise: 968,000 slots, 41 to a unit and one unit more, over the short region"
    );
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let _projected = Projected;
    project_members(Some(u64::from(SLOTS)));
    let each = SlotRun {
        each: true,
        ..SlotRun::default()
    };
    WHOLE_SLOT.set(Some((UNITS, each)));
    let (mut open, mut rounds) = (false, 0_u64);
    let mut began = None::<(u64, u64)>;
    let (mut offered, mut taken, mut capacity, mut other) = (0_u64, 0_u64, 0_u64, 0_u64);
    let (mut blocks, mut least_left) = (0_u64, u64::MAX);
    let script = &mut |round: &mut Round<'_, '_>| {
        if round.stop.load(Ordering::Relaxed) {
            return;
        }
        rounds += 1;
        round.control.clear_capture();
        if !open {
            open = rounds.is_multiple_of(50) && opened(&volume);
            return;
        }
        let read = round
            .storage
            .with_suffix(|log| (log.head(), log.headroom()));
        let Ok((head, Some((left, _)))) = read else {
            return;
        };
        let now = round.now;
        let (from, first) = *began.get_or_insert((now, head));
        let elapsed = now - from;
        (blocks, least_left) = (head - first, least_left.min(left));
        while offered < elapsed * blocks_a_second / 1_000_000 {
            offered += 1;
            for _ in 0..FILLS_A_BLOCK {
                match round.storage.probe_fill(now * 1_000) {
                    Some(Ok(_)) => taken += 1,
                    Some(Err(SuffixRefusal::Capacity)) => capacity += 1,
                    Some(Err(_)) | None => other += 1,
                }
            }
        }
        if elapsed >= SPAN_US {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        view_us: 500_000,
        store_us,
        ..LAB
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure_under(
        &plan,
        config.volume_bytes,
        fresh,
        (1, Some(stepping)),
        script,
    );
    let passes = WHOLE_SLOT.get().map_or(0, |(_, run)| run.passes);
    Turned {
        exit,
        blocks,
        taken,
        capacity,
        other,
        passes,
        least_left,
    }
}

#[test]
fn an_owner_of_968_000_slots_that_states_no_rate_fills_2_440_journal_blocks_a_second_for_a_minute_and_none_is_refused_by_capacity()
 {
    let runs: Vec<(u64, Turned)> = std::thread::scope(|scope| {
        let runs: Vec<_> = [4_000_u64, 20_000]
            .into_iter()
            .map(|store_us| {
                (
                    store_us,
                    scope.spawn(move || turned(store_us, BLOCKS_A_SECOND)),
                )
            })
            .collect();
        (runs.into_iter())
            .map(|(store_us, run)| (store_us, run.join().expect("the tenure ends")))
            .collect()
    });
    for (store_us, run) in runs {
        assert_eq!(run.exit, Exit::Stopped, "a store of {store_us} us: {run:?}");
        let fills = SPAN_US / 1_000_000 * BLOCKS_A_SECOND * FILLS_A_BLOCK;
        assert!(
            run.blocks >= SPAN_US / 1_000_000 * BLOCKS_A_SECOND - 16 && run.passes >= 8,
            "premise, a store of {store_us} us: the journal took a block for each offer and turned its region \
             under passes of the whole table: {run:?}"
        );
        assert_eq!(
            (run.capacity, run.other, run.taken),
            (0, 0, fills),
            "a store of {store_us} us: each fill's two records are taken and none is refused, by the capacity \
             or otherwise: {run:?}"
        );
    }
}

#[test]
fn the_plan_states_the_journal_blocks_a_second_that_a_pressed_pass_of_its_whole_slot_carries() {
    let pressed = |keys_max: u64, kind: Option<crate::bind::DeviceKind>| {
        let config = Config {
            keys_max,
            volume_bytes: 1 << 30,
            object_bytes: 1 << 10,
            ..configured()
        };
        let plan = match kind {
            Some(kind) => super::planned_on(&config, kind),
            None => planned(&config),
        };
        let plan = plan.expect("the sizing plans");
        let layout = plan.layout();
        (
            delta_blocks(&layout),
            layout.slot_units,
            plan.pressed_blocks_a_second(),
        )
    };
    let quarter = 16_387 / 4 * 1_000_000_000_u64;
    assert_eq!(
        (
            quarter / (23_611 * 61_036),
            quarter / (23_611 * 30_518),
            quarter / (5_052 * 61_036),
            quarter / (5_052 * 30_518)
        ),
        (2_842, 5_684, 13_283, 26_566)
    );
    for kind in [None, Some(crate::bind::DeviceKind::Ebs)] {
        assert_eq!(
            pressed(960_920, kind),
            (REGION, UNITS, Some(2_842 + 5_684)),
            "{kind:?}: a quarter of the region at 61,036 ns a unit and a quarter at 30,518 ns"
        );
        assert_eq!(
            pressed(200_000, kind),
            (REGION, 5_052, Some(13_283 + 26_566)),
            "{kind:?}: a slot of 5,052 units"
        );
    }
    for kind in [crate::bind::DeviceKind::Nvme, crate::bind::DeviceKind::Hdd] {
        let (_, _, rate) = pressed(200_000, Some(kind));
        assert_eq!(
            rate, None,
            "{kind}: a policy with no interval between its paced and its fast one"
        );
    }
}
