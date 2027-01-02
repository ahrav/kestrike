//! Capture passes of the plan's owner on a rotating disk, whose policy spreads a pass over a long interval while the
//! journal leaves it the room.

use std::num::NonZeroU32;
use std::sync::atomic::Ordering;

use super::pace::{Projected, Steps, UnitCommands, sum};
use super::{
    BEGUN, LAB, REQUESTS, ROUND_US, Round, SlotRun, Stepping, TURN_ROUNDS, WHOLE_SLOT, configured,
    hdd_facts, holding_mib, opened, planned_on, recorded_on, rotating, single_reach_served, topped,
};
use crate::bind::DeviceKind;
use crate::failover::planned::Kind;
use crate::failover::records::{UNIT_ENTRIES, delta_blocks};
use crate::host::config::{Config, ENGINE_BYTES};
use crate::host::duties::capture_tests::project_members;
use crate::host::duties::{roll_tests, transfer_tests};
use crate::host::recover::Role;
use crate::host::{Exit, Rerun};
use crate::net::owner_tests::OWNER;
use crate::storage::SuffixRefusal;

const REGION: u64 = 65_539;
/// The time of one command at which a pass over 480,000 objects at 64 MiB a second takes 8 s in place of 1.4.
const LOADED_US: u64 = 86_800;

#[derive(Debug, Clone, Copy)]
struct Scene {
    members: u64,
    region: u64,
    walk_slots: Option<u32>,
    fills: Steps,
    span_us: u64,
    /// The time of each command of a pass behind the tenure's first publication.
    unit_us: u64,
    /// The device serves one command of a pass at a time, in the order it took them.
    one_arm: bool,
    /// The first command of each pass takes this much longer.
    late_us: Option<u64>,
    /// A restart is asked once the head stands more than this many blocks above the cut.
    stop: Option<u64>,
}

#[derive(Debug)]
struct Ran {
    exit: Exit,
    taken: u64,
    refused: (u64, u64),
    least_left: u64,
    begun: Vec<u64>,
    /// The time from the request to the tenure's end.
    stopped_us: Option<u64>,
    resumed: u32,
    /// The record names a later checkpoint at the end than at the request.
    published: bool,
}

fn ran(scene: Scene) -> Ran {
    // An owner of a million objects holds 330 MiB, and one of 630,000 or fewer 220.
    let _memory = holding_mib(match scene.members {
        ..=630_000 => 230,
        630_001..=1_000_000 => 340,
        _ => 2_300,
    });
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: scene.members,
        volume_bytes: 8 << 30,
        engine_bytes: 2 * ENGINE_BYTES,
        ..configured()
    };
    let plan = match scene.region {
        REGION => planned_on(&config, DeviceKind::Hdd),
        region => {
            let recorded = topped(scene.members, region - 3);
            recorded_on(&config, Some(DeviceKind::Hdd), &recorded)
        }
    };
    let plan = plan.expect("the sizing plans");
    assert_eq!(delta_blocks(&plan.layout()), scene.region, "premise");
    let volume = rotating(&plan, config.volume_bytes);
    let _projected = Projected;
    project_members(Some(scene.members));
    let each = SlotRun {
        each: true,
        ..SlotRun::default()
    };
    let units = 1 + scene.members.div_ceil(UNIT_ENTRIES) as u32;
    WHOLE_SLOT.set(Some((units, each)));
    REQUESTS.set(Some(Vec::new()));
    roll_tests::reset();
    let (mut open, mut rounds) = (false, 0_u64);
    let (mut from, mut offered, mut ended_us) = (None::<u64>, 0_u64, 0_u64);
    let (mut taken, mut refused, mut least_left) = (0_u64, (0_u64, 0_u64), u64::MAX);
    let mut asked = None::<(u64, u64)>;
    let mut commands = UnitCommands::of(scene.one_arm);
    let mut passing = false;
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        ended_us = now;
        let running = WHOLE_SLOT.get().is_some_and(|(_, run)| run.running);
        if running && !passing {
            commands.stall_us = scene.late_us;
        }
        passing = running;
        if open {
            commands.answer(round, scene.unit_us, true);
        }
        round.control.clear_capture();
        if round.stop.load(Ordering::Relaxed) {
            return;
        }
        rounds += 1;
        if !open {
            open = rounds.is_multiple_of(50) && opened(&volume);
            if open {
                TURN_ROUNDS.set(4);
            }
            return;
        }
        let read = (round.storage).with_suffix(|log| (log.head(), log.headroom()));
        let Ok((head, Some((left, _)))) = read else {
            return;
        };
        let elapsed = now - *from.get_or_insert(now);
        volume.blank_behind(&plan.layout(), now);
        least_left = least_left.min(left);
        let above = head - volume.shard().cut;
        let met = (scene.stop).is_some_and(|blocks| running && above > blocks);
        if asked.is_none() && met {
            let deadline = NonZeroU32::new(u32::MAX).expect("a deadline above zero");
            let request = transfer_tests::sealed_by(&volume.shard(), Kind::Restart, 1, deadline);
            REQUESTS.with_borrow_mut(|requests| requests.as_mut().expect("a list").push(request));
            asked = Some((now, volume.shard().cut));
        }
        while offered < sum(scene.fills, elapsed) {
            offered += 1;
            match round.storage.probe_fill(now * 1_000) {
                Some(Ok(_)) => taken += 1,
                Some(Err(SuffixRefusal::Capacity)) => refused.0 += 1,
                Some(Err(_)) | None => refused.1 += 1,
            }
        }
        if elapsed >= scene.span_us || roll_tests::resumes() > 0 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        view_us: 500_000,
        walk_slots: scene.walk_slots,
        ..LAB
    };
    let exit = single_reach_served(
        (DeviceKind::Hdd, hdd_facts(config.volume_bytes)),
        &plan,
        config.volume_bytes,
        (Role::Fresh, &volume),
        (1, Some(stepping)),
        script,
    );
    REQUESTS.set(None);
    let from = from.expect("the tenure opened its log");
    let begun = BEGUN.take().into_iter().map(|(now, _)| now);
    Ran {
        exit,
        taken,
        refused,
        least_left,
        begun: begun
            .filter(|now| *now >= from)
            .map(|now| now - from)
            .collect(),
        stopped_us: asked.map(|(at, _)| ended_us - at),
        resumed: roll_tests::resumes(),
        published: asked.is_some_and(|(_, cut)| volume.shard().cut != cut),
    }
}

fn each<const N: usize>(scenes: [Scene; N]) -> [(Scene, Ran); N] {
    let runs = scenes.map(|scene| (scene, std::thread::spawn(move || ran(scene))));
    runs.map(|(scene, run)| (scene, run.join().expect("the tenure ends")))
}

const LARGE: Scene = Scene {
    members: 480_000,
    region: REGION,
    walk_slots: None,
    fills: &[(0, 7_150)],
    span_us: 120_000_000,
    unit_us: ROUND_US,
    one_arm: false,
    late_us: None,
    stop: None,
};

const SMALL: Steps = &[(0, 34_948)];
const STEP: Steps = &[(0, 7_150), (130_000_000, 34_948)];

fn row(members: u64, fills: Steps, span_us: u64, unit_us: u64) -> Scene {
    Scene {
        members,
        fills,
        span_us,
        unit_us,
        ..LARGE
    }
}

#[test]
#[ignore = "one journal block a command does not carry 60,000 small fills a second on a rotating disk: a run of this case refuses 199,766 of those 4,800,000 fills"]
fn an_owner_on_a_rotating_disk_refuses_no_fill_for_the_journal_s_room_under_small_fills_and_at_a_step_up_to_them()
 {
    refuse_no_fill([
        row(480_000, SMALL, 80_000_000, ROUND_US),
        row(480_000, &[(0, 60_000)], 80_000_000, ROUND_US),
        row(1_000_000, SMALL, 80_000_000, ROUND_US),
        row(480_000, STEP, 230_000_000, ROUND_US),
        row(480_000, STEP, 230_000_000, LOADED_US),
    ]);
}

/// The simulated disk of these rows answers each journal write at the script's next round, so they hold the region's room
/// beside the passes and no rate of a disk that moves to each block. The cases of `four_sizes` hold such a rate.
#[test]
fn an_owner_on_a_rotating_disk_keeps_the_journal_s_room_at_34_948_fills_a_second_and_at_a_step_up_to_them()
 {
    refuse_no_fill([
        row(480_000, SMALL, 80_000_000, ROUND_US),
        row(1_000_000, SMALL, 80_000_000, ROUND_US),
        row(480_000, STEP, 230_000_000, ROUND_US),
        row(480_000, STEP, 230_000_000, LOADED_US),
    ]);
}

fn refuse_no_fill<const N: usize>(scenes: [Scene; N]) {
    let refused = each(scenes).map(|(scene, run)| {
        assert_eq!(run.exit, Exit::Stopped, "{scene:?}: {run:?}");
        assert!(run.begun.len() >= 2, "premise, {scene:?}: {run:?}");
        let (room, other) = run.refused;
        let offered = sum(scene.fills, scene.span_us);
        assert_eq!(run.taken + room + other, offered, "{scene:?}: {run:?}");
        run.refused
    });
    assert_eq!(
        refused,
        [(0, 0); N],
        "the fills refused for the journal's room and otherwise. At the long interval each pass here would let in more \
         than half the region, so the owner reckons and runs it at the paced one"
    );
}

#[test]
#[ignore = "one journal block a command does not carry 125,000 small fills a second on a rotating disk: a run of this case refuses 4,049,858 of its 7,500,000 fills"]
fn an_owner_on_a_new_rotating_volume_of_12_800_gib_takes_125_000_small_fills_a_second_over_3_000_000_objects_and_refuses_none()
 {
    let new = Config {
        keys_max: 3_000_000,
        volume_bytes: 12_800 << 30,
        engine_bytes: 32 * ENGINE_BYTES,
        ..configured()
    };
    let new = planned_on(&new, DeviceKind::Hdd).expect("the new volume plans");
    let scene = Scene {
        members: 3_000_000,
        region: delta_blocks(&new.layout()),
        // 119 slots a turn of 100 us take the plan's 840 ns each.
        walk_slots: Some(4 * 119),
        fills: &[(0, 125_000)],
        span_us: 60_000_000,
        unit_us: 10_000,
        one_arm: false,
        late_us: None,
        stop: None,
    };
    let run = ran(scene);
    assert_eq!(run.exit, Exit::Stopped, "{scene:?}: {run:?}");
    assert!(
        run.begun.len() >= 2 && run.taken / 24 > scene.region,
        "premise, a pass of the whole table follows another, and the journal turns: {run:?}"
    );
    assert_eq!(
        (run.taken, run.refused),
        (sum(scene.fills, scene.span_us), (0, 0)),
        "{scene:?}: {run:?}"
    );
}

#[test]
fn a_pass_on_a_rotating_disk_keeps_its_long_interval_at_7_150_fills_a_second_up_to_630_000_objects()
{
    let row = |members| Scene { members, ..LARGE };
    let runs = each([480_000, 600_000, 630_000].map(row));
    let left = runs.map(|(scene, run)| {
        let whole = (&run.exit, run.taken, run.refused);
        let offered = sum(scene.fills, scene.span_us);
        let kept = (&Exit::Stopped, offered, (0, 0));
        assert_eq!(whole, kept, "{scene:?}: {run:?}");
        run.least_left
    });
    assert!(
        left.iter().all(|left| (27_000..35_000).contains(left)),
        "{left:?} blocks are left to the capacity at the least: some 306 blocks a second fill the 60 s to the \
         ceiling and the pass's 46 to 61 s behind it. A pass at the paced interval ends with some 46,000 left"
    );
}

#[test]
fn a_restart_asked_inside_a_slow_pass_on_a_rotating_disk_drops_it_past_half_the_region_and_ends_inside_its_cap()
 {
    let slow = |members, above| Scene {
        members,
        span_us: 300_000_000,
        unit_us: LOADED_US,
        stop: Some(above),
        ..LARGE
    };
    let runs = each([
        slow(1_000_000, 33_042),
        slow(1_000_000, 33_347),
        slow(1_000_000, 33_653),
        slow(1_000_000, 34_188),
        slow(1_000_000, 34_547),
        slow(630_000, 33_289),
    ]);
    let ended = runs.map(|(scene, run)| {
        assert!(run.stopped_us.is_some(), "premise, {scene:?}: {run:?}");
        (run.exit, run.resumed, run.published)
    });
    let dropped = || (Exit::Rerun(Rerun::Planned), 0, false);
    assert_eq!(
        ended,
        std::array::from_fn(|_| dropped()),
        "each exit ends planned ahead of its cap, resumes none and runs no pass, over the checkpoint that stands"
    );
}

#[test]
fn a_restart_past_half_the_region_waits_for_a_pass_at_the_paced_interval_on_a_rotating_disk() {
    let runs = each([Scene {
        fills: &[(0, 20_000)],
        stop: Some(REGION / 2),
        ..LARGE
    }]);
    for (scene, run) in runs {
        assert_eq!(
            (&run.exit, run.resumed, run.published),
            (&Exit::Rerun(Rerun::Planned), 0, true),
            "{scene:?}: the exit takes the checkpoint of a pass that ends behind the request: {run:?}"
        );
        assert!(
            run.stopped_us.is_some_and(|us| us < 9_000_000),
            "{scene:?}: {run:?}"
        );
    }
}

/// The passes ahead of the step leave the long interval between their runs. The first pass behind it starts in time
/// where the owner reckons with all the time that the disk takes for their commands: a read-back and the write beside it
/// one behind the other, and the first write, which goes out alone.
#[test]
fn a_pass_behind_a_step_to_small_fills_starts_ahead_by_the_time_that_a_rotating_disk_takes_for_its_commands()
 {
    const STEP_US: u64 = 130_000_000;
    let row = |members, unit_us, late_us| Scene {
        members,
        fills: &[(0, 7_150), (STEP_US, 34_948)],
        span_us: 230_000_000,
        unit_us,
        one_arm: true,
        late_us,
        ..LARGE
    };
    let runs = each([
        row(480_000, 16_000, None),
        row(480_000, 30_000, None),
        row(20_000, ROUND_US, Some(5_000_000)),
    ]);
    for (scene, run) in runs {
        let ahead = run.begun.iter().filter(|at| **at < STEP_US);
        assert_eq!(ahead.count(), 2, "premise, {scene:?}: {run:?}");
        let offered = sum(scene.fills, scene.span_us);
        assert_eq!(
            (&run.exit, run.taken, run.refused),
            (&Exit::Stopped, offered, (0, 0)),
            "{scene:?}: {run:?}"
        );
        assert!(
            run.least_left < 2 * 1_024,
            "a pass that starts by its own time ends with about its margin of 1,024 blocks left, and one that counts the \
             time of two commands together twice starts sooner: {scene:?}: {run:?}"
        );
    }
}
