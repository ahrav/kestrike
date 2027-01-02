use std::sync::atomic::Ordering;

use super::{
    BEGUN, ENGINE_BYTES, LAB, LIMITS, Round, STORE_US, SlotRun, Stage, Stepping, TURN_ROUNDS,
    Volume, WHOLE_SLOT, configured, holding_mib, opened, planned, standing, tenure_under,
};
use crate::failover::records::{FIRST_SLOT_UNIT, UNIT_ENTRIES, delta_blocks};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::duties::capture_tests::project_members;
use crate::host::recover::Role;
use crate::host::serve::loop_tests::{ROUND_US, journal_units};
use crate::net::owner_tests::OWNER;
use crate::storage::{IO_UNIT, SuffixRefusal};

const SLOTS: u32 = 968_000;
const UNITS: u32 = 23_611;
const REGION: u64 = 16_387;
const BLOCKS_A_SECOND: u64 = 2_440;
const SPAN_US: u64 = 20_000_000;
const MINUTE_US: u64 = 60_000_000;

pub(super) type Steps = &'static [(u64, u64)];

fn at(steps: Steps, now: u64) -> u64 {
    let step = steps.iter().rev().find(|(from_us, _)| *from_us <= now);
    step.map_or(0, |(_, value)| *value)
}

pub(super) fn sum(steps: Steps, now: u64) -> u64 {
    let ends = steps.iter().skip(1).map(|step| step.0).chain([u64::MAX]);
    (steps.iter().zip(ends))
        .map(|((from_us, rate), end_us)| now.min(end_us).saturating_sub(*from_us) * rate)
        .sum::<u64>()
        / 1_000_000
}

struct Table {
    keys_max: u64,
    /// The operations and the bytes a second that the volume's record states.
    stated: Option<(u64, u64)>,
    volume_bytes: u64,
    engine_bytes: u64,
    slots: u32,
    units: u32,
    members: u64,
    walk_slots: Option<u32>,
    unit_us: Option<u64>,
    /// The first unit command of the span's second half takes this much longer.
    stall_us: Option<u64>,
    region: u64,
    /// The fills go on for this long behind the first block.
    span_us: u64,
    /// The peak of a tenure over the table, read alone in a process.
    mib: u32,
}

const WHOLE: Table = Table {
    keys_max: 960_920,
    stated: None,
    volume_bytes: 1 << 30,
    engine_bytes: ENGINE_BYTES,
    slots: SLOTS,
    units: UNITS,
    members: SLOTS as u64,
    walk_slots: None,
    unit_us: None,
    stall_us: None,
    region: REGION,
    span_us: SPAN_US,
    mib: 330,
};

const LARGE: Table = Table {
    keys_max: 1_500_000,
    stated: None,
    volume_bytes: 1 << 30,
    engine_bytes: ENGINE_BYTES,
    slots: 1_507_080,
    units: 36_760,
    members: 1_500_000,
    walk_slots: Some(410),
    unit_us: None,
    stall_us: None,
    region: REGION,
    span_us: SPAN_US,
    mib: 460,
};

const SLOW: Table = Table {
    keys_max: 1_532_918,
    stated: None,
    volume_bytes: 1 << 30,
    engine_bytes: ENGINE_BYTES,
    slots: 1_539_998,
    units: 37_562,
    members: 1_532_000,
    walk_slots: Some(4_100),
    unit_us: Some(2_000),
    stall_us: None,
    region: REGION,
    span_us: SPAN_US,
    mib: 460,
};

const HUGE: Table = Table {
    keys_max: 3_000_000,
    stated: None,
    volume_bytes: 4 << 30,
    engine_bytes: 4 * ENGINE_BYTES,
    slots: 3_007_080,
    units: 73_345,
    members: 3_000_000,
    walk_slots: Some(410),
    unit_us: Some(2_200),
    stall_us: None,
    region: REGION,
    span_us: SPAN_US,
    mib: 860,
};

#[derive(Debug, Default)]
pub(super) struct UnitCommands {
    pub(super) stall_us: Option<u64>,
    one_arm: bool,
    open: Vec<(u64, bool, u64)>,
    most_open: usize,
    busy_us: u64,
    pub(super) written: u64,
    read: u64,
    read_under_write: u32,
}

impl UnitCommands {
    /// With `one_arm` the device serves one command at a time, in the order it took them.
    pub(super) fn of(one_arm: bool) -> Self {
        Self {
            one_arm,
            ..Self::default()
        }
    }

    pub(super) fn answer(&mut self, round: &Round<'_, '_>, unit_us: u64, late: bool) {
        let (now, control) = (round.now, round.control);
        control.advance_to(now);
        self.open.retain(|(until, ..)| *until >= now);
        let slots = FIRST_SLOT_UNIT..journal_units(&round.layout).start;
        let ready = control.ready(Stage::Post);
        for (token, candidate) in ready.into_iter().zip(control.candidates(Stage::Post)) {
            let [.., write, more, less, high, mid, low] = candidate.0;
            let start = u64::from(u32::from_be_bytes([0, high, mid, low]));
            let stall_us = self.stall_us.filter(|_| late).unwrap_or(0);
            let sent = now - TURN_ROUNDS.get() * ROUND_US;
            let ahead = self.open.iter().map(|(until, ..)| *until);
            let begins = ahead.filter(|_| self.one_arm).fold(sent, u64::max);
            let until = begins + unit_us + stall_us;
            if !slots.contains(&start) || control.try_delay(token, until).is_err() {
                continue;
            }
            if late {
                self.stall_us = None;
            }
            let units = u64::from(u16::from_be_bytes([more, less])) / (IO_UNIT as u64 / 512);
            let written = write == 1;
            match written {
                true => self.written += units,
                false => self.read += units,
            }
            let under = |(_, written, at): &(u64, bool, u64)| *written && *at == start;
            self.read_under_write += u32::from(!written && self.open.iter().any(under));
            self.open.push((until, written, start));
        }
        self.most_open = self.most_open.max(self.open.len());
        self.busy_us += if self.open.is_empty() {
            0
        } else {
            TURN_ROUNDS.get() * ROUND_US
        };
    }
}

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
    commands: UnitCommands,
}

pub(super) struct Projected;

impl Drop for Projected {
    fn drop(&mut self) {
        project_members(None);
        WHOLE_SLOT.set(None);
        STORE_US.set(None);
        TURN_ROUNDS.set(1);
        BEGUN.take();
        LIMITS.set(None);
    }
}

fn turned(table: &Table, store_us: Steps, blocks_a_second: Steps) -> Turned {
    let _memory = holding_mib(table.mib);
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_bytes: table.volume_bytes,
        engine_bytes: table.engine_bytes,
        keys_max: table.keys_max,
        volume_iops: table.stated.map(|(operations, _)| operations),
        volume_bytes_per_sec: table.stated.map(|(_, bytes)| bytes),
        object_bytes: 1 << 10,
        ..configured()
    };
    let plan = match table.region {
        REGION => standing(&config),
        _ => planned(&config),
    };
    let plan = plan.expect("the sizing plans");
    let layout = plan.layout();
    assert_eq!(
        (layout.entries, layout.slot_units, delta_blocks(&layout)),
        (table.slots, table.units, table.region),
        "premise: the table's slots, 41 to a unit and one unit more, over the short region"
    );
    let units = 1 + table.members.div_ceil(UNIT_ENTRIES) as u32;
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let _projected = Projected;
    LIMITS.set(table.stated.map(|_| config.limits));
    project_members(Some(table.members));
    let each = SlotRun {
        each: true,
        ..SlotRun::default()
    };
    WHOLE_SLOT.set(Some((units, each)));
    let (mut open, mut rounds) = (false, 0_u64);
    let mut began = None::<(u64, u64)>;
    let (mut taken, mut capacity, mut other) = (0_u64, 0_u64, 0_u64);
    let (mut blocks, mut least_left) = (0_u64, u64::MAX);
    let mut commands = UnitCommands {
        stall_us: table.stall_us,
        ..UnitCommands::default()
    };
    let script = &mut |round: &mut Round<'_, '_>| {
        if let Some(unit_us) = table.unit_us {
            let late = began.is_some_and(|(from, _)| round.now - from >= table.span_us / 2);
            commands.answer(round, unit_us, late);
        }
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
        volume.blank_behind(&layout, now);
        let (from, first) = *began.get_or_insert((now, head));
        let elapsed = now - from;
        (blocks, least_left) = (head - first, least_left.min(left));
        STORE_US.set(Some(at(store_us, elapsed)));
        while blocks < sum(blocks_a_second, elapsed) {
            match round.storage.probe_fill(now * 1_000) {
                Some(Ok(_)) => {
                    taken += 1;
                    let head = round.storage.with_suffix(|log| log.head());
                    blocks = head.expect("the log took a record") - first;
                }
                Some(Err(SuffixRefusal::Capacity)) => {
                    capacity += 1;
                    break;
                }
                Some(Err(_)) | None => {
                    other += 1;
                    break;
                }
            }
        }
        if elapsed >= table.span_us {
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
        commands,
    }
}

#[test]
fn an_owner_of_968_000_slots_that_states_no_rate_fills_2_440_journal_blocks_a_second_for_twenty_seconds_and_none_is_refused_by_capacity()
 {
    let stores: [Steps; 2] = [&[(0, 4_000)], &[(0, 20_000)]];
    let load: Steps = &[(0, BLOCKS_A_SECOND)];
    let runs = super::on_threads(stores, |store_us| {
        (store_us[0].1, turned(&WHOLE, store_us, load))
    });
    for (store_us, run) in runs {
        assert_eq!(run.exit, Exit::Stopped, "a store of {store_us} us: {run:?}");
        assert!(
            run.blocks >= SPAN_US / 1_000_000 * BLOCKS_A_SECOND - 16
                && run.taken >= 23 * run.blocks
                && run.passes >= 5,
            "premise, a store of {store_us} us: the journal sealed the blocks of the rate, each as full with 23 \
             fills, and turned its region under passes of the whole table: {run:?}"
        );
        assert_eq!(
            (run.capacity, run.other),
            (0, 0),
            "a store of {store_us} us: no fill is refused, by the capacity or otherwise: {run:?}"
        );
    }
}

#[test]
fn an_owner_of_1_500_000_objects_starts_each_pass_at_half_its_region_under_3_500_journal_blocks_a_second_and_refuses_no_fill()
 {
    const STEP_US: u64 = 30_000_000;
    const STEPPED: Table = Table {
        span_us: STEP_US + 20_000_000,
        ..LARGE
    };
    // The first row holds a store of 20 ms under the whole load, and the second a store of none and one of 20 ms.
    let rows: [(&'static Table, Steps, Steps, u64); 2] = [
        (
            &STEPPED,
            &[(0, 20_000)],
            &[(0, 1_000), (STEP_US, 3_500)],
            STEP_US,
        ),
        (
            &LARGE,
            &[(0, 0), (LARGE.span_us / 2, 20_000)],
            &[(0, 3_500)],
            0,
        ),
    ];
    let runs = super::on_threads(rows, |(table, store_us, load, _)| {
        turned(table, store_us, load)
    });
    for ((_, store_us, load, loaded_us), run) in rows.into_iter().zip(runs) {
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
            (run.capacity, run.other),
            (0, 0),
            "{row}: no fill is refused. A walk of 410 slots a turn takes 0.4 s, the fixture's own: {run:?}"
        );
    }
}

fn whole((table, pass): (&Table, u64), run: &Turned, row: &str) {
    let commands = &run.commands;
    let counted = 1 + table.members.div_ceil(UNIT_ENTRIES);
    assert_eq!(pass, counted, "premise: the objects at 41 to a unit");
    assert!(
        commands.read >= u64::from(run.passes) * pass
            && commands.written.abs_diff(commands.read) <= 128
            && commands.read_under_write == 0,
        "{row}: each pass writes its {pass} units and reads each back behind its write: {run:?}"
    );
    assert!(
        commands.most_open <= 2,
        "{row}: a pass has two commands at the device at the most, each over a maintenance buffer: {run:?}"
    );
}

#[test]
fn an_owner_of_1_532_000_objects_whose_unit_commands_take_2_2_ms_each_refuses_no_fill_at_3_036_and_at_3_400_journal_blocks_a_second()
 {
    let rows: [Steps; 2] = [&[(0, 3_036)], &[(0, 3_400)]];
    let runs = super::on_threads(rows, |load| turned(&SLOW, &[(0, 20_000)], load));
    let runs = rows.map(|load| load[0].1).into_iter().zip(runs);
    let mut refused = Vec::new();
    for (rate, run) in runs {
        let row = format!("{rate} blocks a second");
        assert_eq!(run.exit, Exit::Stopped, "{row}: {run:?}");
        assert!(run.passes >= 6, "premise, {row}: {run:?}");
        whole((&SLOW, 37_367), &run, &row);
        assert!(
            run.blocks >= SPAN_US / 1_000_000 * rate - 16 && run.other == 0,
            "premise, {row}: the journal sealed the blocks of the rate: {run:?}"
        );
        refused.push((rate, run.capacity));
    }
    assert_eq!(
        refused,
        [(3_036, 0), (3_400, 0)],
        "the fills refused for the journal's room in 20 seconds. One command at a time, each 2 ms at the device and a \
         turn of the owner on either side, the 1,168 commands of a pass take 2.57 s, and the region of 16,387 \
         blocks carries some 2,900 a second under them"
    );
}

#[test]
fn an_owner_of_3_000_000_objects_on_a_volume_that_states_4_gb_a_second_refuses_no_fill_at_3_200_journal_blocks_a_second()
 {
    const RATE: u64 = 3_200;
    let table = Table {
        stated: Some((256_000, 4_194_304_000)),
        unit_us: Some(500),
        ..HUGE
    };
    let run = turned(&table, &[(0, 20_000)], &[(0, RATE)]);
    assert!(
        run.blocks >= SPAN_US / 1_000_000 * RATE - 16 && run.passes >= 4,
        "premise: the journal sealed the blocks of the rate: {run:?}"
    );
    whole((&table, 73_172), &run, "3,200 blocks a second");
    assert_eq!(
        (run.exit, run.capacity, run.other),
        (Exit::Stopped, 0, 0),
        "the fills of 20 seconds that are refused for the journal's room or otherwise. An eighth of the stated bytes \
         writes and reads back the 73,172 units in 1.2 s, and the 256 MiB of a volume that states none in 2.3 s"
    );
}

#[test]
fn an_owner_of_1_532_000_objects_starts_one_pass_for_each_half_of_its_region_at_2_400_journal_blocks_a_second_and_has_room_for_a_second_s_stall()
 {
    const RATE: u64 = 2_400;
    const STALL_US: u64 = 1_000_000;
    const STALLED: Table = Table {
        stall_us: Some(STALL_US),
        ..SLOW
    };
    let rows = [(&SLOW, 4_400..4_900), (&STALLED, 2_000..2_600)];
    let runs = super::on_threads(rows.each_ref(), |&(table, _)| {
        turned(table, &[(0, 20_000)], &[(0, RATE)])
    });
    for ((table, least), run) in rows.into_iter().zip(runs) {
        let row = format!("a stall of {:?} us", table.stall_us);
        whole((table, 37_367), &run, &row);
        let halves = SPAN_US / 1_000_000 * RATE / (REGION / 2);
        assert!(
            (halves..=halves + 1).contains(&(run.begun.len() as u64))
                && run.begun.iter().all(|(_, left)| *left <= REGION / 2),
            "{row}: a pass that its paced share lets in over half the region begins at that half. One that begins \
             with all that it lets in left follows the pass ahead of it at once, twice as many in the span: {run:?}"
        );
        assert_eq!((run.capacity, run.other), (0, 0), "{row}: {run:?}");
        assert!(
            least.contains(&run.least_left),
            "{row}: a pass of some 1.5 s begins with the 3.4 s of half the region, and a second's stall in one takes \
             2,400 blocks of what it leaves: {run:?}"
        );
    }
}

fn stepped(table: &'static Table, pass: u64, rate: u64) {
    const LASTS_US: u64 = 4_000_000;
    let steps_us = [18_090_000_u64, 18_290_000, 19_190_000];
    let refused = super::on_threads(steps_us, |at_us| {
        let load: Steps = Vec::leak(vec![(0, 900), (at_us, rate), (at_us + LASTS_US, 900)]);
        let table = Table {
            span_us: at_us + LASTS_US + 2_000_000,
            ..*table
        };
        let run = turned(&table, &[(0, 20_000)], load);
        let row = format!("a step to {rate} at {at_us} us");
        assert_eq!(run.exit, Exit::Stopped, "{row}: {run:?}");
        assert!(
            (run.begun.iter()).any(|(begun_us, left)| {
                begun_us.abs_diff(at_us) <= 1_200_000
                    && (REGION / 2 - 128..=REGION / 2).contains(left)
            }),
            "premise, {row}: it falls beside a pass that 900 blocks a second started: {run:?}"
        );
        whole((&table, pass), &run, &row);
        assert_eq!(run.other, 0, "{row}: {run:?}");
        assert!(
            run.capacity > 0 || run.blocks >= sum(load, table.span_us) - 16,
            "premise, {row}: the journal sealed the blocks of the rate: {run:?}"
        );
        (at_us, run.capacity)
    });
    assert_eq!(
        refused,
        steps_us.map(|at_us| (at_us, 0)),
        "the fills refused for the journal's room under {rate} blocks a second. A pass that leads by what 900 blocks a \
         second let in alone begins with some 5,500 blocks left, and {rate} a second fill those in {} ms, before it ends",
        5_500_000 / rate
    );
}

#[test]
fn a_step_from_900_to_3_960_journal_blocks_a_second_beside_a_pass_over_1_532_000_objects_refuses_no_fill()
 {
    stepped(&SLOW, 37_367, 3_960);
}

#[test]
fn a_step_from_900_to_6_000_journal_blocks_a_second_beside_a_pass_over_968_000_objects_refuses_no_fill()
 {
    const PAIRED: Table = Table {
        walk_slots: SLOW.walk_slots,
        unit_us: SLOW.unit_us,
        ..WHOLE
    };
    stepped(&PAIRED, 23_611, 6_000);
}

#[test]
fn an_owner_of_1_532_000_objects_starts_each_pass_with_half_its_region_left_at_900_journal_blocks_a_second_and_none_at_rest()
 {
    const HALF_A_MINUTE: Table = Table {
        span_us: MINUTE_US / 2,
        ..SLOW
    };
    let loads: [(&Table, Steps); 2] = [(&HALF_A_MINUTE, &[(0, 900)]), (&SLOW, &[(0, 0)])];
    let [run, rest] = super::on_threads(loads, |(table, load)| turned(table, &[(0, 20_000)], load));
    assert!(
        run.begun.len() == 3
            && run
                .begun
                .iter()
                .all(|(_, left)| (8_100..=REGION / 2).contains(left)),
        "three passes in half a minute, where the blocks that each lets in alone make two: {run:?}"
    );
    assert_eq!((run.capacity, run.other), (0, 0), "{run:?}");
    assert_eq!(
        (rest.passes, rest.blocks, rest.commands.most_open),
        (1, 0, 1),
        "the pass of the tenure's open, one command at a time: {rest:?}"
    );
}

#[test]
fn a_sizing_states_the_journal_blocks_a_second_that_a_pressed_pass_of_its_whole_slot_carries_on_each_kind()
 {
    let rows = [
        (960_920, UNITS, 16_387, [2_842 + 5_684, 67_767, 11_369]),
        (200_000, 5_052, 16_387, [13_283 + 26_566, 316_715, 53_135]),
        (2_000_000, 48_955, 65_539, [5_483 + 10_966, 32_684, 5_483]),
    ];
    let quarter = |region: u64| region / 4 * 1_000_000_000;
    let half = 65_539 / 2 * 1_000_000_000_u64;
    for (keys_max, units, region, journal) in rows {
        let slot = u64::from(units);
        let (kept, pressed) = (slot * 61_036, slot * 30_518);
        assert_eq!(
            [
                quarter(region) / kept + quarter(region) / pressed,
                half / (slot * 20_480),
                half / (slot * 122_071)
            ],
            journal,
            "{keys_max} keys, by hand: a quarter of the `ebs` region at 61,036 ns a unit and a quarter at 30,518, and \
             half of the region at 8,192 bytes at 400 MB and at 64 MiB a second"
        );
        let sizing =
            super::super::sizing::Sizing::of(16 << 30, keys_max, 1 << 10, 2 * ENGINE_BYTES, None);
        let sizing = sizing.expect("the sizing plans");
        assert_eq!(
            (sizing.layout.slot_units, sizing.delta_blocks),
            (units, region)
        );
        assert_eq!(
            sizing.journal.map(|(_, rate)| rate),
            journal,
            "{keys_max} keys"
        );
    }
}

/// What an owner holds stands apart from what it carries while uploads go on: on 60 GiB the first is the larger. By hand,
/// for one pass: 3,676,157 objects are 89,664 units at 15,625 ns and 840 ns each, 4.48897 s, and two such passes fill
/// 65,539 blocks at the 7,300 a second that the owner seals; 14,704,195 objects fill 262,147. On `nvme` a unit takes
/// 20,480 ns and an object 4,250, and 5,749,423 of them fill 262,147 blocks at 4,800. One object more takes each below its
/// rate. A block of 4,096 bytes holds 3,970 of records behind its header of 116 and 10 of its own. An upload writes 96 of
/// them for its own object and 73 for each that leaves, or 25 on `nvme`, and one of 253,888 bytes takes 63 units, which 11
/// of 2,500,000 equal objects hold on 60 GiB. A count that leaves the 10 to the records, drops the walk of the slots,
/// takes one pass for two, prices a local drive as a volume, lets uploads pass what the
/// owner seals or evicts one object for each upload gives other figures.
#[test]
fn a_sizing_counts_what_an_owner_holds_apart_from_what_it_carries_at_the_most_blocks_that_it_seals()
{
    let nvme = crate::bind::NvmeBinding::of_kind("nvme");
    let stated = Some((256_000, 4_194_304_000));
    let sizing = |keys, gib: u64, object, rates, kind| {
        let engine = 32 * ENGINE_BYTES;
        let sizing =
            super::super::sizing::Sizing::on_kind(gib << 30, keys, object, engine, rates, kind);
        let sizing = sizing.expect("the sizing plans");
        let past = sizing.rest > sizing.carried;
        (past, sizing.carried, sizing.blocks, sizing.uploads)
    };
    assert_eq!(
        sizing(12_000_000, 60, 1_000, stated, None),
        (true, 3_676_157, (2_236, 7_300), [52_526; 2])
    );
    assert_eq!(
        sizing(12_000_000, 64, 1_000, stated, None),
        (false, 14_704_195, (8_945, 7_300), [171_485; 2])
    );
    assert_eq!(
        sizing(2_500_000, 60, 253_888, stated, None),
        (false, 3_676_157, (10_734, 7_300), [171_485, 32_236])
    );
    assert_eq!(
        sizing(3_000_000, 64, 1_000, None, nvme.as_ref()),
        (false, 5_749_423, (9_199, 4_800), [157_487; 2])
    );
}

/// Where the keys outnumber the units of the payload, an upload of the largest object takes the place of no more objects
/// than it has units, since each holds one or more. 1,048,576 keys on 1 GiB are more than four for each unit. An object
/// of 1,000 bytes takes one unit and evicts one object, as a small upload does, and one of 9,000 takes three and evicts
/// three. The share of the keys alone would charge five and thirteen.
#[test]
fn an_upload_of_the_largest_object_evicts_no_more_objects_than_it_has_units() {
    for (object, units) in [(1_000, 1), (9_000, 3)] {
        let sizing =
            super::super::sizing::Sizing::of(1 << 30, 1_048_576, object, 32 * ENGINE_BYTES, None);
        let sizing = sizing.expect("the sizing plans");
        let most = sizing.blocks.0.min(sizing.blocks.1);
        let by_hand = [1, units].map(|evicted| most * 3_970 / (96 + 73 * evicted));
        assert_eq!(
            sizing.uploads, by_hand,
            "{object} bytes: {:?}",
            sizing.blocks
        );
    }
}

#[test]
fn a_new_volume_of_3_000_000_keys_turns_its_long_region_three_times_at_3_300_blocks_a_second_and_a_standing_one_is_refused_by_capacity()
 {
    const KEPT: Table = Table {
        unit_us: None,
        mib: 1_150,
        ..HUGE
    };
    const NEW: Table = Table {
        volume_bytes: 16 << 30,
        region: 65_539,
        mib: 860,
        span_us: MINUTE_US,
        ..KEPT
    };
    let runs = [&NEW, &KEPT].map(|table| {
        let run = std::thread::spawn(move || turned(table, &[(0, 20_000)], &[(0, 3_300)]));
        (table.region, run)
    });
    for (region, run) in runs {
        let run = run.join().expect("the tenure ends");
        let row = format!("{region} blocks");
        assert_eq!(run.exit, Exit::Stopped, "{row}: {run:?}");
        if region == REGION {
            assert!(run.capacity > 0, "{row}: {run:?}");
            continue;
        }
        assert!(
            run.blocks >= (3 * region).max(MINUTE_US / 1_000_000 * 3_300 - 16) && run.passes >= 3,
            "premise, {row}: the journal sealed the blocks of the rate, and its region turned three times under \
             passes of the whole table: {run:?}"
        );
        assert_eq!(
            (run.capacity, run.other),
            (0, 0),
            "{row}: no fill is refused, by the capacity or otherwise: {run:?}"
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
    let nvme = crate::bind::DeviceKind::Nvme;
    let local = [335_832, 1_437_356].map(|keys| {
        let plan = super::planned_on(&config(keys, 64 << 30), nvme).expect("the sizing plans");
        plan.region_line()
            .expect("a longer region than the kind's least")
    });
    for (line, rule) in local.iter().zip([
        "; the writes of one pass ask a region of 262144 blocks, and it holds that region",
        "; the volume's block rate asks a region of 262144 blocks, and it holds that region",
    ]) {
        assert!(line.ends_with(rule), "{line}");
    }
    let large = config(1_566_915, 16 << 30);
    let new = planned(&large).expect("the sizing plans");
    assert_eq!(
        new.region_line(),
        line("65539", "13199", "it holds that region")
    );
    let kept = standing(&large).expect("the record plans");
    assert_eq!(
        kept.region_line(),
        line(
            "16387",
            "3300",
            "it holds the shorter one, by its volume record"
        )
    );
    for below in [config(1_566_914, 16 << 30), config(1_566_915, 8 << 30)] {
        let below = planned(&below).expect("the sizing plans");
        assert_eq!(below.region_line(), None);
    }
    let fits = [
        (crate::bind::DeviceKind::Nvme, 1_437_355),
        (crate::bind::DeviceKind::Hdd, 1_475_426),
    ];
    for (kind, keys_max) in fits {
        let local = super::planned_on(&config(keys_max, 16 << 30), kind).expect("the sizing plans");
        assert_eq!(local.region_line(), None, "{kind}");
    }
}

#[test]
fn a_plan_whose_owner_can_seal_more_blocks_a_second_than_two_passes_leave_room_for_says_so_with_both_rates()
 {
    use crate::bind::DeviceKind;
    const STATED: (Option<u64>, Option<u64>) = (Some(256_000), Some(4_194_304_000));
    const UNSTATED: (Option<u64>, Option<u64>) = (None, None);
    let config = |keys_max, gib: u64, (volume_iops, volume_bytes_per_sec)| Config {
        keys_max,
        volume_bytes: gib << 30,
        object_bytes: 1_000,
        engine_bytes: 32 * ENGINE_BYTES,
        volume_iops,
        volume_bytes_per_sec,
        ..configured()
    };
    let line = |blocks: u64, keys: u64, carried: u64, rest: &str| {
        Some(format!(
            "the volume's delta region holds {blocks} blocks, which two capture passes of {keys} objects fill at \
             {carried} blocks a second; {rest}"
        ))
    };
    let past = |sealed: u64, rest: &str| {
        format!(
            "its owner seals up to {sealed}, and a PUT past the lesser rate can wait until a pass ends; {rest}"
        )
    };
    let longest = "no longer region is laid out for this volume";
    let asks = "the volume's block rate asks a region of 65536 blocks, and it holds";
    let holds = format!("{asks} that region");
    // A region of 262,144 blocks asks 64 GiB, so a volume of 60 GiB takes 65,536 at every count of keys.
    // By hand, one pass: 292,684 units at 15,625 ns and 12,000,000 objects at 840 ns are 14.653 s, and 3,676,157
    // objects 4.489 s. With no rate stated a unit takes 30,518 ns, 19.012 s. On `nvme` 3,000,000 objects take
    // 73,172 units at 20,480 ns and 4,250 ns each, 14.249 s, and on `hdd` as many at 122,071 ns and 840, 11.452 s.
    let rows = [
        (
            DeviceKind::Ebs,
            12_000_000,
            60,
            STATED,
            (65_539, 2_236),
            past(7_300, longest),
        ),
        (
            DeviceKind::Ebs,
            12_000_000,
            128,
            STATED,
            (262_147, 8_945),
            "the volume's block rate asks a region of 262144 blocks, and it holds that region"
                .to_owned(),
        ),
        (
            DeviceKind::Ebs,
            3_676_157,
            60,
            STATED,
            (65_539, 7_300),
            holds,
        ),
        (
            DeviceKind::Ebs,
            3_676_158,
            60,
            STATED,
            (65_539, 7_299),
            past(7_300, longest),
        ),
        (
            DeviceKind::Ebs,
            12_000_000,
            64,
            UNSTATED,
            (65_539, 1_723),
            past(3_300, longest),
        ),
        (
            DeviceKind::Nvme,
            3_000_000,
            32,
            UNSTATED,
            (65_539, 2_299),
            past(4_800, longest),
        ),
        (
            DeviceKind::Hdd,
            3_000_000,
            4_369,
            UNSTATED,
            (65_539, 2_861),
            past(5_818, longest),
        ),
        (
            DeviceKind::Hdd,
            3_000_000,
            12_800,
            UNSTATED,
            (262_147, 11_445),
            "the volume's block rate asks a region of 262144 blocks, and it holds that region"
                .to_owned(),
        ),
    ];
    for (kind, keys, gib, rates, (blocks, carried), rest) in rows {
        let plan = super::planned_on(&config(keys, gib, rates), kind).expect("the sizing plans");
        assert_eq!(
            plan.region_line(),
            line(blocks, keys, carried, &rest),
            "{keys} keys on {gib} GiB of {kind} at {rates:?}"
        );
    }
    let record = |keys: u64, most: u64| {
        let config = config(keys, 60, STATED);
        let plan = super::recorded_on(&config, None, &super::topped(keys, most));
        plan.expect("the record plans").region_line()
    };
    let standing = {
        let config = config(3_000_000, 12_800, UNSTATED);
        let recorded = super::topped(3_000_000, 65_536);
        let plan = super::recorded_on(&config, Some(DeviceKind::Hdd), &recorded);
        let plan = plan.expect("the record plans");
        assert_eq!(
            plan.layout(),
            recorded,
            "a rotating volume keeps its region"
        );
        plan.region_line()
    };
    let kept = "the volume's block rate asks a region of 262144 blocks, and it holds the shorter one, by its volume \
                record";
    assert_eq!(standing, line(65_539, 3_000_000, 2_861, &past(5_818, kept)));
    let shorter = format!("{asks} the shorter one, by its volume record");
    let longer = format!("{asks} a longer one, by its volume record");
    for (keys, most, (blocks, carried), rest) in [
        (12_000_000, 16_384, (16_387, 559), past(7_300, &shorter)),
        (12_000_000, 262_144, (262_147, 8_945), longer),
        (15_000_000, 262_144, (262_147, 7_156), past(7_300, longest)),
    ] {
        assert_eq!(
            record(keys, most),
            line(blocks, keys, carried, &rest),
            "{keys} keys over {most}"
        );
    }
}
