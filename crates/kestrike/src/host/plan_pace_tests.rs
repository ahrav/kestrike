use std::sync::atomic::Ordering;

use super::{
    BEGUN, ENGINE_BYTES, LAB, LIMITS, Round, STORE_US, SlotRun, Stage, Stepping, TURN_ROUNDS,
    Volume, WHOLE_SLOT, configured, holding_mib, opened, planned, tenure_under,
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
    span_us: SPAN_US,
    mib: 480,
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
    span_us: SPAN_US,
    mib: 680,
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
    span_us: SPAN_US,
    mib: 680,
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
    span_us: SPAN_US,
    mib: 1_200,
};

#[derive(Debug, Default)]
pub(super) struct UnitCommands {
    stall_us: Option<u64>,
    open: Vec<(u64, bool, u64)>,
    most_open: usize,
    busy_us: u64,
    written: u64,
    read: u64,
    read_under_write: u32,
}

impl UnitCommands {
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
            let until = now - TURN_ROUNDS.get() * ROUND_US + unit_us + stall_us;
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
    let plan = planned(&config).expect("the sizing plans");
    let layout = plan.layout();
    assert_eq!(
        (layout.entries, layout.slot_units, delta_blocks(&layout)),
        (table.slots, table.units, REGION),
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
    let runs = stores.map(|store_us| (store_us[0].1, turned(&WHOLE, store_us, load)));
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
    let runs = rows.map(|(table, store_us, load, _)| turned(table, store_us, load));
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

#[test]
fn an_owner_of_1_500_000_objects_at_1_000_journal_blocks_a_second_starts_its_timed_passes_by_the_blocks_they_let_in()
 {
    const MINUTE: Table = Table {
        span_us: MINUTE_US,
        ..LARGE
    };
    let run = turned(&MINUTE, &[(0, 20_000)], &[(0, 1_000)]);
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
    let runs = rows.map(|load| turned(&SLOW, &[(0, 20_000)], load));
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
fn a_step_from_900_to_3_000_journal_blocks_a_second_beside_a_pass_over_1_532_000_objects_refuses_no_fill()
 {
    const LASTS_US: u64 = 4_000_000;
    let steps_us = [21_120_000_u64, 21_370_000, 22_370_000];
    let runs = steps_us.map(|at_us| {
        let load = vec![(0, 900), (at_us, 3_000), (at_us + LASTS_US, 900)];
        // Two seconds behind the load's fall, longer than a pass takes, the case has read all it asks.
        let table = Table {
            span_us: at_us + LASTS_US + 2_000_000,
            ..SLOW
        };
        turned(&table, &[(0, 20_000)], Vec::leak(load))
    });
    let mut refused = Vec::new();
    for (at_us, run) in steps_us.into_iter().zip(runs) {
        let row = format!("a step at {at_us} us");
        assert_eq!(run.exit, Exit::Stopped, "{row}: {run:?}");
        assert!(
            (run.begun.iter()).any(|(begun_us, left)| {
                begun_us.abs_diff(at_us) <= 1_200_000 && (5_000..6_000).contains(left)
            }),
            "premise, {row}: it falls beside a pass that 900 blocks a second started: {run:?}"
        );
        whole((&SLOW, 37_367), &run, &row);
        assert_eq!(run.other, 0, "{row}: {run:?}");
        refused.push((at_us, run.capacity));
    }
    assert_eq!(
        refused,
        steps_us.map(|at_us| (at_us, 0)),
        "the fills refused for the journal's room. At 900 blocks a second a pass begins with some 5,500 blocks left, \
         which 3,000 a second fill in 1.8 s, and one command at a time the pass takes 2.7 s"
    );
}

#[test]
fn an_owner_of_1_532_000_objects_starts_five_passes_in_a_minute_at_1_000_journal_blocks_a_second_and_one_at_rest()
 {
    const MINUTE: Table = Table {
        span_us: MINUTE_US,
        ..SLOW
    };
    let loaded = turned(&MINUTE, &[(0, 20_000)], &[(0, 1_000)]);
    let rest = turned(&SLOW, &[(0, 20_000)], &[(0, 0)]);
    whole((&MINUTE, 37_367), &loaded, "1,000 blocks a second");
    whole((&SLOW, 37_367), &rest, "at rest");
    let begun: Vec<u64> = loaded.begun.iter().map(|(_, left)| *left).collect();
    assert!(
        begun.len() == 5 && begun[1..].iter().all(|left| (5_900..6_050).contains(left)),
        "each pass behind the tenure's first begins with the blocks that it lets in at its paced share and the \
         margin left: {loaded:?}"
    );
    assert_eq!(
        (rest.passes, rest.blocks, rest.commands.most_open),
        (1, 0, 1),
        "the pass of the tenure's open, one command at a time: {rest:?}"
    );
    assert_eq!((loaded.capacity, loaded.other), (0, 0), "{loaded:?}");
}

#[test]
fn an_owner_of_3_000_000_objects_whose_unit_commands_take_2_2_ms_each_refuses_no_fill_at_2_000_journal_blocks_a_second()
 {
    const RATE: u64 = 2_000;
    let run = turned(&HUGE, &[(0, 20_000)], &[(0, RATE)]);
    assert!(
        run.blocks >= SPAN_US / 1_000_000 * RATE - 16 && run.passes >= 4,
        "premise: the journal sealed the blocks of the rate: {run:?}"
    );
    whole((&HUGE, 73_172), &run, "2,000 blocks a second");
    assert_eq!(
        (run.exit, run.capacity, run.other),
        (Exit::Stopped, 0, 0),
        "the fills of 20 seconds that are refused for the journal's room or otherwise. One command at a time, a \
         pass takes over 5 s, and the region of 16,387 blocks carries under 1,300 a second"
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
    let runs = rows
        .each_ref()
        .map(|&(table, _)| turned(table, &[(0, 20_000)], &[(0, RATE)]));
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

const STATED: Table = Table {
    mib: 680,
    stated: Some((256_000, 4_000_000_000)),
    engine_bytes: 2 * ENGINE_BYTES,
    ..SLOW
};

#[test]
fn a_step_from_900_to_3_960_journal_blocks_a_second_on_a_volume_that_states_its_rates_refuses_no_fill()
 {
    const LASTS_US: u64 = 4_000_000;
    // The last three meet a pass that begins with half the region left. The first meets the pass of an owner that counts
    // the load at hand alone, which begins later.
    let steps_us = [21_370_000_u64, 18_090_000, 18_290_000, 19_190_000];
    let refused = super::on_threads(steps_us, |at_us| {
        let load = vec![(0, 900), (at_us, 3_960), (at_us + LASTS_US, 900)];
        let table = Table {
            span_us: at_us + LASTS_US + 2_000_000,
            ..STATED
        };
        let run = turned(&table, &[(0, 20_000)], Vec::leak(load));
        let row = format!("a step at {at_us} us");
        assert_eq!(run.exit, Exit::Stopped, "{row}: {run:?}");
        whole((&STATED, 37_367), &run, &row);
        assert_eq!(run.other, 0, "{row}: {run:?}");
        (at_us, run.capacity)
    });
    assert_eq!(
        refused,
        steps_us.map(|at_us| (at_us, 0)),
        "the fills refused for the journal's room. A pass that leads by what 900 blocks a second let in alone begins \
         with some 5,500 blocks left, and 3,960 a second fill those in 1.4 s, under the pass's 1.5"
    );
}

#[test]
fn an_owner_on_a_volume_that_states_its_rates_starts_each_pass_with_half_its_region_left_at_900_journal_blocks_a_second_and_none_at_rest()
 {
    const MINUTE: Table = Table {
        span_us: MINUTE_US,
        ..STATED
    };
    let run = turned(&MINUTE, &[(0, 20_000)], &[(0, 900)]);
    assert!(
        run.begun.len() == 6
            && run
                .begun
                .iter()
                .all(|(_, left)| (8_100..=REGION / 2).contains(left)),
        "six passes in the minute, where the blocks that each lets in alone make five: {run:?}"
    );
    assert_eq!((run.capacity, run.other), (0, 0), "{run:?}");
    let rest = turned(&STATED, &[(0, 20_000)], &[(0, 0)]);
    assert_eq!(
        (rest.passes, rest.blocks),
        (1, 0),
        "the pass of the tenure's open: {rest:?}"
    );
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
    let half = 65_539 / 2 * 1_000_000_000_u64;
    assert_eq!(
        (half / (5_052 * 20_480), half / (5_052 * 122_071)),
        (316_715, 53_135)
    );
    for (kind, rate) in [
        (crate::bind::DeviceKind::Nvme, 316_715),
        (crate::bind::DeviceKind::Hdd, 53_135),
    ] {
        assert_eq!(
            pressed(200_000, Some(kind)),
            (65_539, 5_052, Some(rate)),
            "{kind}: half of the region over 5,052 units at the kind's pressed interval, 8,192 bytes at 400 MB and \
             at 64 MiB a second"
        );
    }
}
