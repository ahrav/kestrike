use std::sync::atomic::Ordering;

use super::{
    BEGUN, LAB, Round, STORE_US, SlotRun, Stepping, Volume, WHOLE_SLOT, alone_at_a_gigabyte,
    configured, opened, planned, standing, tenure_under,
};
use crate::failover::records::{UNIT_ENTRIES, delta_blocks};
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

type Steps = &'static [(u64, u64)];

fn at(steps: Steps, now: u64) -> u64 {
    let step = steps.iter().rev().find(|(from_us, _)| *from_us <= now);
    step.map_or(0, |(_, value)| *value)
}

fn sum(steps: Steps, now: u64) -> u64 {
    let ends = steps.iter().skip(1).map(|step| step.0).chain([u64::MAX]);
    (steps.iter().zip(ends))
        .map(|((from_us, rate), end_us)| now.min(end_us).saturating_sub(*from_us) * rate)
        .sum::<u64>()
        / 1_000_000
}

struct Table {
    keys_max: u64,
    slots: u32,
    units: u32,
    members: u64,
    walk_slots: Option<u32>,
    region: u64,
}

const WHOLE: Table = Table {
    keys_max: 960_920,
    slots: SLOTS,
    units: UNITS,
    members: SLOTS as u64,
    walk_slots: None,
    region: REGION,
};

const LARGE: Table = Table {
    keys_max: 1_500_000,
    slots: 1_507_080,
    units: 36_760,
    members: 1_500_000,
    walk_slots: Some(410),
    region: REGION,
};

const HUGE: Table = Table {
    keys_max: 3_000_000,
    slots: 3_007_080,
    units: 73_345,
    members: 3_000_000,
    walk_slots: Some(410),
    region: 65_539,
};

const KEPT: Table = Table {
    region: REGION,
    ..HUGE
};

#[derive(Debug)]
struct Turned {
    exit: Exit,
    blocks: u64,
    taken: u64,
    capacity: u64,
    other: u64,
    passes: u32,
    least_left: u64,
    begun: Vec<(u64, u64)>,
}

struct Projected;

impl Drop for Projected {
    fn drop(&mut self) {
        project_members(None);
        WHOLE_SLOT.set(None);
        STORE_US.set(None);
        BEGUN.take();
    }
}

fn turned(table: &Table, store_us: Steps, blocks_a_second: Steps) -> Turned {
    let _alone = alone_at_a_gigabyte();
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_bytes: 2 << 30,
        engine_bytes: 1 << 30,
        keys_max: table.keys_max,
        object_bytes: 1 << 10,
        ..configured()
    };
    assert_eq!(
        (config.volume_iops, config.volume_bytes_per_sec),
        (None, None)
    );
    let plan = match table.region {
        REGION => standing(&config),
        _ => planned(&config),
    };
    let plan = plan.expect("the sizing plans");
    let layout = plan.layout();
    assert_eq!(
        (layout.entries, layout.slot_units, delta_blocks(&layout)),
        (table.slots, table.units, table.region),
        "premise: the table's slots, 41 to a unit and one unit more"
    );
    let units = 1 + table.members.div_ceil(UNIT_ENTRIES) as u32;
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let _projected = Projected;
    project_members(Some(table.members));
    let each = SlotRun {
        each: true,
        ..SlotRun::default()
    };
    WHOLE_SLOT.set(Some((units, each)));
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
        STORE_US.set(Some(at(store_us, elapsed)));
        while offered < sum(blocks_a_second, elapsed) {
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
        store_us: 20_000,
        walk_slots: table.walk_slots,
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
    let from = began.map_or(0, |(from, _)| from);
    let begun = (BEGUN.take().into_iter())
        .filter(|(now, _)| *now >= from)
        .map(|(now, left)| (now - from, left))
        .collect();
    Turned {
        exit,
        blocks,
        taken,
        capacity,
        other,
        passes,
        least_left,
        begun,
    }
}

#[test]
fn an_owner_of_968_000_slots_that_states_no_rate_fills_2_440_journal_blocks_a_second_for_a_minute_and_none_is_refused_by_capacity()
 {
    let runs: Vec<(u64, Turned)> = std::thread::scope(|scope| {
        let stores: [Steps; 2] = [&[(0, 4_000)], &[(0, 20_000)]];
        let runs: Vec<_> = (stores.into_iter())
            .map(|store_us| {
                (
                    store_us[0].1,
                    scope.spawn(move || turned(&WHOLE, store_us, &[(0, BLOCKS_A_SECOND)])),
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
fn an_owner_of_1_500_000_objects_starts_each_pass_at_half_its_region_under_3_500_journal_blocks_a_second_and_refuses_no_fill()
 {
    const STEP_US: u64 = SPAN_US / 2;
    let rows: [(Steps, Steps, u64); 4] = [
        (&[(0, 20_000)], &[(0, 3_500)], 0),
        (&[(0, 0)], &[(0, 3_500)], 0),
        (&[(0, 20_000)], &[(0, 1_000), (STEP_US, 3_500)], STEP_US),
        (&[(0, 0), (STEP_US, 20_000)], &[(0, 3_500)], 0),
    ];
    let runs =
        rows.map(|(store_us, load, _)| std::thread::spawn(move || turned(&LARGE, store_us, load)));
    for ((store_us, load, loaded_us), run) in rows.into_iter().zip(runs) {
        let run = run.join().expect("the tenure ends");
        let row = format!("a store of {store_us:?} us under {load:?} blocks a second");
        assert_eq!(run.exit, Exit::Stopped, "{row}: {run:?}");
        let (rest, loaded): (Vec<_>, Vec<_>) =
            (run.begun.iter()).partition(|(at_us, _)| *at_us < loaded_us);
        assert!(
            loaded.len() >= 8 && (loaded_us == 0 || rest.len() >= 3),
            "premise, {row}: the region turns under the load, behind three passes of a tenure at 1,000 blocks \
             a second: {run:?}"
        );
        assert!(
            (loaded.iter()).all(|(_, left)| (REGION / 2 - 128..=REGION / 2).contains(left)),
            "{row}: each walk begins as half the region is left. A pass reckoned at its paced share alone begins \
             at the margin of 1,024, and one reckoned at its pressed share at some 7,300: {run:?}"
        );
        assert_eq!(
            (run.capacity, run.other, run.taken),
            (0, 0, sum(load, SPAN_US) * FILLS_A_BLOCK),
            "{row}: no fill is refused. A walk of 410 slots a turn takes 0.4 s, the fixture's own: {run:?}"
        );
    }
}

#[test]
fn an_owner_of_1_500_000_objects_at_1_000_journal_blocks_a_second_starts_its_timed_passes_by_the_blocks_they_let_in()
 {
    let run = turned(&LARGE, &[(0, 20_000)], &[(0, 1_000)]);
    let [_, timed @ ..] = &run.begun[..] else {
        panic!("premise: the minute holds a pass: {run:?}");
    };
    assert!(
        timed.len() >= 4 && timed.iter().all(|(_, left)| (6_000..6_500).contains(left)),
        "a pass whose paced share lets in some 5,200 blocks begins with those and the margin left, behind the \
         tenure's first: a start of each pass at half the region would add passes at rest: {run:?}"
    );
    assert_eq!((run.capacity, run.other), (0, 0), "{run:?}");
}

#[test]
fn a_new_volume_of_3_000_000_keys_turns_its_long_region_three_times_at_3_300_blocks_a_second_and_a_standing_one_is_refused_by_capacity()
 {
    let runs = [
        (&HUGE, 4_000),
        (&HUGE, 20_000),
        (&KEPT, 4_000),
        (&KEPT, 20_000),
    ];
    let stores: [Steps; 2] = [&[(0, 4_000)], &[(0, 20_000)]];
    let runs = runs.map(|(table, store_us)| {
        let store = stores[usize::from(store_us == 20_000)];
        let run = std::thread::spawn(move || turned(table, store, &[(0, 3_300)]));
        (table.region, store_us, run)
    });
    for (region, store_us, run) in runs {
        let run = run.join().expect("the tenure ends");
        let row = format!("{region} blocks, a store of {store_us} us");
        assert_eq!(run.exit, Exit::Stopped, "{row}: {run:?}");
        if region == REGION {
            assert!(run.capacity > 0, "{row}: {run:?}");
            continue;
        }
        assert!(
            run.blocks >= 3 * region && run.passes >= 3,
            "premise, {row}: the region turns three times under passes of the whole table: {run:?}"
        );
        assert_eq!(
            (run.capacity, run.other, run.taken),
            (0, 0, 60 * 3_300 * FILLS_A_BLOCK),
            "{row}: each fill's two records are taken: {run:?}"
        );
    }
}

#[test]
fn a_plan_s_region_line_names_its_region_and_the_blocks_a_second_that_two_passes_of_its_objects_fill()
 {
    let config = |keys_max, volume_bytes| Config {
        keys_max,
        volume_bytes,
        object_bytes: 1 << 10,
        ..configured()
    };
    let line = |blocks: &str, rate: &str, took: &str| {
        Some(format!(
            "the volume's delta region holds {blocks} blocks, which two capture passes of 1566915 objects fill \
             at {rate} blocks a second; the volume's block rate asks a region of 65536 blocks, and {took}"
        ))
    };
    let holds = "it holds that region";
    let shorter =
        "it holds the shorter one, by its volume record or since the sizing refuses the longer";
    let large = config(1_566_915, 1 << 30);
    let new = planned(&large).expect("the sizing plans");
    assert_eq!(new.region_line(), line("65539", "13199", holds));
    let kept = standing(&large).expect("the record plans");
    assert_eq!(kept.region_line(), line("16387", "3300", shorter));
    let narrow = planned(&config(1_566_915, 768 << 20)).expect("the shorter region plans");
    assert_eq!(
        narrow.region_line(),
        line("16387", "3300", shorter),
        "a prefix of 219,000 units and more passes a volume of 196,608"
    );
    let below = planned(&config(1_566_914, 1 << 30)).expect("the sizing plans");
    assert_eq!(below.region_line(), None);
    for kind in [crate::bind::DeviceKind::Nvme, crate::bind::DeviceKind::Hdd] {
        let local = super::planned_on(&large, kind).expect("the sizing plans");
        assert_eq!(local.region_line(), None, "{kind}");
    }
}
